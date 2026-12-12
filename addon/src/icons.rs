//! Visible disabled toolbar buttons.
//!
//! Toolbar icons keep their own colours. Disabled buttons need help, though: a
//! toolbar without a disabled image list draws them embossed in the 3D
//! highlight and shadow colours, which in a dark theme makes them vanish. Such
//! a toolbar is given a disabled list made from its normal icons. Disabled
//! icons, ours or the application's own (FileZilla's are full-brightness grey
//! copies), are dimmed to a darker grey range ([`ICON_DISABLED_DARK`] to
//! [`ICON_DISABLED_LIGHT`]) so they read as disabled on a dark background,
//! keeping each icon's shading and transparency.
//!
//! FileZilla hands its toolbar empty image lists and only then adds the icons,
//! so disabled icons are dimmed as they are added (see [`crate::userhooks`]).
//! Dimming is idempotent: an icon already in the dim range is left alone.
//!
//! With logging on, each time a toolbar gets new images the next paint logs
//! every button: its state, style and image, and how much of that image is
//! visible in the normal and disabled lists.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::s;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, SetDIBits, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetClassLongPtrW, GetClassNameW, GetIconInfo, SendMessageW,
    GCLP_HMODULE, HICON, ICONINFO,
};

use crate::log::dlog;
use crate::palette::{ICON_DISABLED_DARK, ICON_DISABLED_LIGHT};

// Toolbar messages (commctrl.h).
pub const TB_ADDBITMAP: u32 = 0x0413;
pub const TB_REPLACEBITMAP: u32 = 0x042E;
pub const TB_SETIMAGELIST: u32 = 0x0430;
const TB_GETIMAGELIST: u32 = 0x0431;
pub const TB_SETHOTIMAGELIST: u32 = 0x0434;
pub const TB_SETDISABLEDIMAGELIST: u32 = 0x0436;
const TB_GETDISABLEDIMAGELIST: u32 = 0x0437;
const TB_GETBUTTON: u32 = 0x0417;
const TB_BUTTONCOUNT: u32 = 0x0418;

/// An image-list handle (HIMAGELIST).
type List = isize;
type FarProc = unsafe extern "system" fn() -> isize;

/// The image-list functions of the common-controls library that owns the
/// toolbar. FileZilla uses version 6 of comctl32; linking these statically
/// could bind to the old version 5 instead, whose functions must never see a
/// version 6 image list, so they are looked up in the module that registered
/// the toolbar's window class.
struct Api {
    count: unsafe extern "system" fn(List) -> i32,
    get_icon: unsafe extern "system" fn(List, i32, u32) -> HICON,
    replace_icon: unsafe extern "system" fn(List, i32, HICON) -> i32,
    duplicate: unsafe extern "system" fn(List) -> List,
    destroy: unsafe extern "system" fn(List) -> i32,
}

impl Api {
    unsafe fn for_window(hwnd: HWND) -> Option<Api> {
        let module = HMODULE(GetClassLongPtrW(hwnd, GCLP_HMODULE) as *mut c_void);
        if module.is_invalid() {
            return None;
        }
        Some(Api {
            count: std::mem::transmute::<FarProc, unsafe extern "system" fn(List) -> i32>(
                GetProcAddress(module, s!("ImageList_GetImageCount"))?,
            ),
            get_icon: std::mem::transmute::<
                FarProc,
                unsafe extern "system" fn(List, i32, u32) -> HICON,
            >(GetProcAddress(module, s!("ImageList_GetIcon"))?),
            replace_icon: std::mem::transmute::<
                FarProc,
                unsafe extern "system" fn(List, i32, HICON) -> i32,
            >(GetProcAddress(module, s!("ImageList_ReplaceIcon"))?),
            duplicate: std::mem::transmute::<FarProc, unsafe extern "system" fn(List) -> List>(
                GetProcAddress(module, s!("ImageList_Duplicate"))?,
            ),
            destroy: std::mem::transmute::<FarProc, unsafe extern "system" fn(List) -> i32>(
                GetProcAddress(module, s!("ImageList_Destroy"))?,
            ),
        })
    }
}

const ILD_NORMAL: u32 = 0;

/// Whether a message hands a toolbar new images.
pub fn is_toolbar_image_message(msg: u32) -> bool {
    matches!(
        msg,
        TB_ADDBITMAP
            | TB_REPLACEBITMAP
            | TB_SETIMAGELIST
            | TB_SETHOTIMAGELIST
            | TB_SETDISABLEDIMAGELIST
    )
}

/// Whether a window is a common-controls toolbar.
pub unsafe fn is_toolbar(hwnd: HWND) -> bool {
    let mut buf = [0u16; 32];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    String::from_utf16_lossy(&buf[..n]).eq_ignore_ascii_case("ToolbarWindow32")
}

/// The disabled image list each toolbar was last given: toolbar -> list.
fn disabled_lists() -> &'static Mutex<HashMap<isize, List>> {
    static L: OnceLock<Mutex<HashMap<isize, List>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The disabled image lists this add-on made (see [`fix_disabled_icons`]):
/// toolbar -> (list, its ImageList_Destroy). Each is destroyed once its
/// toolbar no longer uses it, or the toolbar goes.
fn our_lists() -> &'static Mutex<HashMap<isize, (List, usize)>> {
    static L: OnceLock<Mutex<HashMap<isize, (List, usize)>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Destroy the disabled list we made for `hwnd` unless it is still in use
/// (`in_use`: the toolbar's disabled list now; None when the toolbar goes).
unsafe fn release_ours(hwnd: HWND, in_use: Option<List>) {
    let mut ours = our_lists().lock().unwrap();
    let Some(&(list, destroy)) = ours.get(&(hwnd.0 as isize)) else {
        return;
    };
    if in_use == Some(list) {
        return;
    }
    ours.remove(&(hwnd.0 as isize));
    drop(ours);
    let destroy: unsafe extern "system" fn(List) -> i32 = std::mem::transmute(destroy);
    destroy(list);
    dlog!(
        "toolbar {:#x}: freed a disabled image list it no longer uses",
        hwnd.0 as isize
    );
}

/// A toolbar is being destroyed: free what we made for it.
pub unsafe fn forget_toolbar(hwnd: HWND) {
    disabled_lists().lock().unwrap().remove(&(hwnd.0 as isize));
    release_ours(hwnd, None);
}

/// After a toolbar took new images. TB_ADDBITMAP and TB_REPLACEBITMAP come in
/// the middle of wxWidgets rebuilding a toolbar, when the disabled list the
/// toolbar still holds may already be destroyed, so nothing is touched then:
/// wxWidgets sets the disabled list straight after, and that is handled.
pub unsafe fn after_toolbar_message(hwnd: HWND, msg: u32) {
    if matches!(msg, TB_ADDBITMAP | TB_REPLACEBITMAP) {
        return;
    }
    fix_disabled_icons(hwnd);
}

/// Before a toolbar takes new images: note and dim a disabled image list it is
/// being given, and (when logging) ask for its buttons to be logged.
pub unsafe fn before_toolbar_message(hwnd: HWND, msg: u32, lparam: LPARAM) {
    dlog!(
        "toolbar {:#x}: message {msg:#x} lparam={:#x}",
        hwnd.0 as isize,
        lparam.0
    );
    request_dump(hwnd);
    if msg != TB_SETDISABLEDIMAGELIST {
        return;
    }
    let mut lists = disabled_lists().lock().unwrap();
    if lparam.0 == 0 {
        lists.remove(&(hwnd.0 as isize));
        return;
    }
    lists.insert(hwnd.0 as isize, lparam.0);
    drop(lists);
    if let Some(api) = Api::for_window(hwnd) {
        dim_list(&api, lparam.0);
    }
}

/// Make sure a toolbar's disabled buttons are visible: give it a dimmed
/// disabled image list if it has none, or dim the one it has. Must run on the
/// toolbar's own thread (it is sent there as a message by [`crate::chrome`]).
pub unsafe fn fix_disabled_icons(hwnd: HWND) {
    let Some(api) = Api::for_window(hwnd) else {
        return;
    };
    let get = |msg: u32| SendMessageW(hwnd, msg, Some(WPARAM(0)), Some(LPARAM(0))).0;
    let normal = get(TB_GETIMAGELIST);
    if normal == 0 {
        return;
    }
    let disabled = get(TB_GETDISABLEDIMAGELIST);
    // A list we made earlier that has since been replaced is ours to free.
    release_ours(hwnd, Some(disabled));
    if disabled == 0 {
        let copy = (api.duplicate)(normal);
        if copy != 0 {
            our_lists()
                .lock()
                .unwrap()
                .insert(hwnd.0 as isize, (copy, api.destroy as usize));
            dim_list(&api, copy);
            // Sent to ourselves: our handler dims it again, finding it done.
            let _ = SendMessageW(
                hwnd,
                TB_SETDISABLEDIMAGELIST,
                Some(WPARAM(0)),
                Some(LPARAM(copy)),
            );
            dlog!("toolbar {:#x}: made a disabled image list", hwnd.0 as isize);
        }
    } else if disabled != normal {
        let dimmed = dim_list(&api, disabled);
        if dimmed > 0 {
            dlog!(
                "toolbar {:#x}: dimmed {dimmed} disabled icons",
                hwnd.0 as isize
            );
        }
    }
}

/// Images `first..` of an image list were just added or replaced (`only_one`:
/// just `first`). If it is a toolbar's disabled list, dim them.
pub unsafe fn after_list_change(list: List, first: i32, only_one: bool) {
    if list == 0 || first < 0 {
        return;
    }
    let owner = disabled_lists()
        .lock()
        .unwrap()
        .iter()
        .find(|(_, &l)| l == list)
        .map(|(&hwnd, _)| hwnd);
    let Some(hwnd) = owner else {
        return;
    };
    let Some(api) = Api::for_window(HWND(hwnd as *mut c_void)) else {
        return;
    };
    let end = if only_one {
        first + 1
    } else {
        (api.count)(list)
    };
    let hdc = GetDC(None);
    let mut dimmed = 0;
    for i in first..end {
        if dim_image(&api, hdc, list, i) {
            dimmed += 1;
        }
    }
    ReleaseDC(None, hdc);
    if dimmed > 0 {
        static LOGGED: OnceLock<()> = OnceLock::new();
        LOGGED.get_or_init(|| dlog!("toolbar {hwnd:#x}: dimming disabled icons as they are added"));
    }
}

/// Dim every image of an image list. Returns how many were changed.
unsafe fn dim_list(api: &Api, list: List) -> usize {
    let count = (api.count)(list).max(0);
    let hdc = GetDC(None);
    let mut changed = 0;
    for i in 0..count {
        if dim_image(api, hdc, list, i) {
            changed += 1;
        }
    }
    ReleaseDC(None, hdc);
    changed
}

/// A 32-bit top-down DIB header for a `w` x `h` bitmap.
fn dib_info(w: i32, h: i32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Read a bitmap as 32-bit BGRA pixels, top row first.
unsafe fn read_pixels(hdc: HDC, bmp: HBITMAP, w: i32, h: i32) -> Option<Vec<u32>> {
    let mut px = vec![0u32; (w * h) as usize];
    let mut info = dib_info(w, h);
    let lines = GetDIBits(
        hdc,
        bmp,
        0,
        h as u32,
        Some(px.as_mut_ptr() as *mut c_void),
        &mut info,
        DIB_RGB_COLORS,
    );
    (lines == h).then_some(px)
}

/// One image of a list, as an icon's colour and mask pixels. Owns the icon's
/// bitmaps and frees them when dropped.
struct Image {
    ii: ICONINFO,
    w: i32,
    h: i32,
    color: Vec<u32>,
    mask: Vec<u32>,
}

impl Image {
    unsafe fn read(api: &Api, hdc: HDC, list: List, i: i32) -> Option<Image> {
        let icon = (api.get_icon)(list, i, ILD_NORMAL);
        if icon.is_invalid() {
            return None;
        }
        let mut ii = ICONINFO::default();
        let ok = GetIconInfo(icon, &mut ii).is_ok();
        let _ = DestroyIcon(icon);
        if !ok {
            return None;
        }
        let mut image = Image {
            ii,
            w: 0,
            h: 0,
            color: Vec::new(),
            mask: Vec::new(),
        };
        let mut bm = BITMAP::default();
        if ii.hbmColor.is_invalid()
            || GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut c_void),
            ) == 0
        {
            return None;
        }
        image.w = bm.bmWidth;
        image.h = bm.bmHeight;
        image.color = read_pixels(hdc, ii.hbmColor, bm.bmWidth, bm.bmHeight)?;
        image.mask = read_pixels(hdc, ii.hbmMask, bm.bmWidth, bm.bmHeight)?;
        Some(image)
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            if !self.ii.hbmColor.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.ii.hbmColor.0));
            }
            if !self.ii.hbmMask.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.ii.hbmMask.0));
            }
        }
    }
}

/// Dim one image through an icon copy of it. Returns true if changed.
unsafe fn dim_image(api: &Api, hdc: HDC, list: List, i: i32) -> bool {
    let Some(mut image) = Image::read(api, hdc, list, i) else {
        return false;
    };
    if !dim_pixels(&mut image.color, &image.mask) {
        return false;
    }
    let info = dib_info(image.w, image.h);
    SetDIBits(
        Some(hdc),
        image.ii.hbmColor,
        0,
        image.h as u32,
        image.color.as_ptr() as *const c_void,
        &info,
        DIB_RGB_COLORS,
    );
    let mut changed = false;
    if let Ok(new_icon) = CreateIconIndirect(&image.ii) {
        changed = (api.replace_icon)(list, i, new_icon) >= 0;
        let _ = DestroyIcon(new_icon);
    }
    changed
}

/// Whether pixel `i` is drawn: by its alpha or, for icons without alpha, where
/// the mask is black.
fn is_opaque(has_alpha: bool, mask: &[u32], i: usize, p: u32) -> bool {
    if has_alpha {
        p >> 24 != 0
    } else {
        mask.get(i).is_some_and(|m| m & 0x00ff_ffff == 0)
    }
}

fn luma(p: u32) -> u32 {
    let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
    (299 * r + 587 * g + 114 * b) / 1000 // 0..=255
}

/// Recolour BGRA pixels to greys in the disabled range, by their lightness.
/// Transparent pixels are left exactly as they are. Returns false, changing
/// nothing, if the image is already dim grey.
fn dim_pixels(color: &mut [u32], mask: &[u32]) -> bool {
    let has_alpha = color.iter().any(|p| p >> 24 != 0);
    let (dark, light) = (ICON_DISABLED_DARK as u32, ICON_DISABLED_LIGHT as u32);
    let channels = |p: u32| ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
    let done = color.iter().enumerate().all(|(i, &p)| {
        let (r, g, b) = channels(p);
        !is_opaque(has_alpha, mask, i, p) || (r == g && g == b && r <= light)
    });
    if done {
        return false;
    }
    for (i, p) in color.iter_mut().enumerate() {
        if !is_opaque(has_alpha, mask, i, *p) {
            continue;
        }
        let v = dark + (light - dark) * luma(*p) / 255;
        *p = (*p & 0xff00_0000) | (v << 16) | (v << 8) | v;
    }
    true
}

// ---- Diagnostics ----

/// TBBUTTON (64-bit layout).
#[repr(C)]
#[derive(Default)]
struct TbButton {
    image: i32,
    id: i32,
    state: u8,
    style: u8,
    reserved: [u8; 6],
    data: usize,
    string: isize,
}

const BTNS_SEP: u8 = 0x01;

fn dump_requests() -> &'static Mutex<HashSet<isize>> {
    static R: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashSet::new()))
}

/// How many dumps are left to log: enough for start-up and a few changes.
static DUMPS_LEFT: AtomicU32 = AtomicU32::new(8);

fn request_dump(hwnd: HWND) {
    if crate::log::enabled() && DUMPS_LEFT.load(Ordering::Relaxed) > 0 {
        dump_requests().lock().unwrap().insert(hwnd.0 as isize);
    }
}

/// Called as a toolbar paints: log its buttons if it was handed new images
/// since the last paint.
pub unsafe fn dump_if_requested(hwnd: HWND) {
    if !dump_requests().lock().unwrap().remove(&(hwnd.0 as isize)) {
        return;
    }
    if DUMPS_LEFT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
        .is_err()
    {
        return;
    }
    let Some(api) = Api::for_window(hwnd) else {
        return;
    };
    let get = |msg: u32| SendMessageW(hwnd, msg, Some(WPARAM(0)), Some(LPARAM(0))).0;
    let normal = get(TB_GETIMAGELIST);
    let disabled = get(TB_GETDISABLEDIMAGELIST);
    let count_of = |l: List| if l == 0 { -1 } else { (api.count)(l) };
    let buttons = get(TB_BUTTONCOUNT);
    dlog!(
        "toolbar {:#x}: {buttons} buttons, normal list {normal:#x} ({} images), disabled list {disabled:#x} ({} images)",
        hwnd.0 as isize,
        count_of(normal),
        count_of(disabled)
    );
    let hdc = GetDC(None);
    for pos in 0..buttons {
        let mut b = TbButton::default();
        let ok = SendMessageW(
            hwnd,
            TB_GETBUTTON,
            Some(WPARAM(pos as usize)),
            Some(LPARAM(&mut b as *mut _ as isize)),
        )
        .0 != 0;
        if !ok || b.style & BTNS_SEP != 0 {
            continue;
        }
        dlog!(
            "  button {pos}: id={} state={:#x} style={:#x} image={} | normal: {} | disabled: {}",
            b.id,
            b.state,
            b.style,
            b.image,
            describe(&api, hdc, normal, b.image),
            describe(&api, hdc, disabled, b.image)
        );
    }
    ReleaseDC(None, hdc);
}

/// How much of one image shows: its size, drawn pixels and their brightness.
unsafe fn describe(api: &Api, hdc: HDC, list: List, i: i32) -> String {
    if list == 0 {
        return "no list".into();
    }
    if i < 0 || i >= (api.count)(list) {
        return "no image".into();
    }
    let Some(image) = Image::read(api, hdc, list, i) else {
        return "unreadable".into();
    };
    let has_alpha = image.color.iter().any(|p| p >> 24 != 0);
    let (mut drawn, mut sum, mut max) = (0u32, 0u32, 0u32);
    for (k, &p) in image.color.iter().enumerate() {
        if is_opaque(has_alpha, &image.mask, k, p) {
            drawn += 1;
            sum += luma(p);
            max = max.max(luma(p));
        }
    }
    format!(
        "{}x{} alpha={has_alpha} drawn={drawn} mean={} max={max}",
        image.w,
        image.h,
        sum.checked_div(drawn).unwrap_or(0)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPAQUE: u32 = 0xff00_0000;

    #[test]
    fn colours_become_dim_greys_keeping_alpha() {
        // Black, white, pure green, half-transparent red.
        let mut px = [
            OPAQUE,
            OPAQUE | 0xffffff,
            OPAQUE | 0x00ff00,
            0x8000_0000 | 0xff0000,
        ];
        assert!(dim_pixels(&mut px, &[]));
        let grey = |v: u8| OPAQUE | ((v as u32) * 0x010101);
        assert_eq!(px[0], grey(ICON_DISABLED_DARK));
        assert_eq!(px[1], grey(ICON_DISABLED_LIGHT));
        assert_eq!(px[2] >> 24, 0xff);
        assert_eq!(px[3] >> 24, 0x80);
        for p in px {
            let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
            assert!(r == g && g == b, "{p:08x} is not grey");
            assert!((ICON_DISABLED_DARK as u32..=ICON_DISABLED_LIGHT as u32).contains(&r));
        }
    }

    #[test]
    fn dimming_twice_changes_nothing() {
        let mut px = [OPAQUE | 0x3366cc, OPAQUE | 0xffcc00, 0];
        assert!(dim_pixels(&mut px, &[]));
        let once = px;
        assert!(!dim_pixels(&mut px, &[]));
        assert_eq!(px, once);
    }

    #[test]
    fn masked_icons_keep_transparent_pixels() {
        // No alpha: the mask decides. White mask = transparent, keep black.
        let mut px = [0x0000_0000, 0x0012_3456];
        let mask = [0x00ff_ffff, 0x0000_0000];
        assert!(dim_pixels(&mut px, &mask));
        assert_eq!(px[0], 0);
        assert_eq!(px[1] >> 24, 0);
        assert_ne!(px[1], 0x0012_3456);
    }
}
