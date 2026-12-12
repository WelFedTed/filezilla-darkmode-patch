//! Single-colour toolbar icons, in the spirit of VS Code's monochrome icons.
//!
//! FileZilla's toolbar icons are colourful PNGs from its icon theme. wxWidgets
//! hands them to the toolbar as one strip bitmap, which we recolour just before
//! the toolbar copies it (see [`crate::userhooks`]); image lists given to a
//! toolbar are recoloured too. Each icon is redrawn in greys, keeping its
//! shading: the darkest parts of the original become [`ICON_DARK`], the
//! lightest [`ICON_LIGHT`], with the original transparency untouched. Disabled buttons get their own, darker image list.
//! Without one, Windows draws disabled icons embossed in the 3D highlight and
//! shadow colours, which in a dark theme makes them vanish.
//!
//! Recolouring is idempotent: an icon that is already grey is left alone (and
//! a disabled one that is already dim), so this can run again whenever the
//! toolbar is given new images.

use std::collections::HashMap;
use std::ffi::c_void;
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
use crate::palette::{ICON_DARK, ICON_DISABLED_DARK, ICON_DISABLED_LIGHT, ICON_LIGHT};

// Toolbar messages (commctrl.h).
pub const TB_ADDBITMAP: u32 = 0x0413;
pub const TB_REPLACEBITMAP: u32 = 0x042E;
pub const TB_SETIMAGELIST: u32 = 0x0430;
const TB_GETIMAGELIST: u32 = 0x0431;
pub const TB_SETHOTIMAGELIST: u32 = 0x0434;
const TB_GETHOTIMAGELIST: u32 = 0x0435;
pub const TB_SETDISABLEDIMAGELIST: u32 = 0x0436;
const TB_GETDISABLEDIMAGELIST: u32 = 0x0437;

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
        })
    }
}

const ILD_NORMAL: u32 = 0;

/// The grey range an image list's icons are drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Normal,
    Disabled,
}

impl Tone {
    fn range(self) -> (u8, u8) {
        match self {
            Tone::Normal => (ICON_DARK, ICON_LIGHT),
            Tone::Disabled => (ICON_DISABLED_DARK, ICON_DISABLED_LIGHT),
        }
    }
}

/// Recolour a toolbar's normal, hot and disabled image lists, creating the
/// disabled list from the normal one if the toolbar has none. Must run on the
/// toolbar's own thread (it is sent there as a message by [`crate::chrome`]).
pub unsafe fn recolor_toolbar(hwnd: HWND) {
    let Some(api) = Api::for_window(hwnd) else {
        return;
    };
    let get = |msg: u32| SendMessageW(hwnd, msg, Some(WPARAM(0)), Some(LPARAM(0))).0;
    let normal = get(TB_GETIMAGELIST);
    if normal == 0 {
        return;
    }
    let changed = recolor_list(&api, normal, Tone::Normal);
    let hot = get(TB_GETHOTIMAGELIST);
    if hot != 0 && hot != normal {
        recolor_list(&api, hot, Tone::Normal);
    }
    let disabled = get(TB_GETDISABLEDIMAGELIST);
    if disabled == 0 {
        let copy = (api.duplicate)(normal);
        if copy != 0 {
            recolor_list(&api, copy, Tone::Disabled);
            // Sent to ourselves: our handler recolours again, finding it done.
            let _ = SendMessageW(
                hwnd,
                TB_SETDISABLEDIMAGELIST,
                Some(WPARAM(0)),
                Some(LPARAM(copy)),
            );
            dlog!("toolbar {:#x}: made a disabled image list", hwnd.0 as isize);
        }
    } else if disabled != normal {
        recolor_list(&api, disabled, Tone::Disabled);
    }
    if changed > 0 {
        dlog!(
            "toolbar {:#x}: recoloured {changed} of {} icons",
            hwnd.0 as isize,
            (api.count)(normal)
        );
    }
}

/// The image lists toolbars were last given: (toolbar, which list) -> list.
/// FileZilla hands its toolbar empty image lists and only then adds the icons,
/// so recolouring a list when it is handed over is not enough: each icon is
/// recoloured as it is added (see [`crate::userhooks`]).
fn toolbar_lists() -> &'static Mutex<HashMap<(isize, u32), List>> {
    static L: OnceLock<Mutex<HashMap<(isize, u32), List>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Images `first..` of an image list were just added or replaced (`only_one`:
/// just `first`). If the list belongs to a toolbar, recolour them.
pub unsafe fn after_list_change(list: List, first: i32, only_one: bool) {
    if list == 0 || first < 0 {
        return;
    }
    let owner = toolbar_lists()
        .lock()
        .unwrap()
        .iter()
        .find(|(_, &l)| l == list)
        .map(|(&key, _)| key);
    let Some((hwnd, msg)) = owner else {
        return;
    };
    let Some(api) = Api::for_window(HWND(hwnd as *mut c_void)) else {
        return;
    };
    let tone = if msg == TB_SETDISABLEDIMAGELIST {
        Tone::Disabled
    } else {
        Tone::Normal
    };
    let end = if only_one {
        first + 1
    } else {
        (api.count)(list)
    };
    let hdc = GetDC(None);
    let mut changed = 0;
    for i in first..end {
        if recolor_image(&api, hdc, list, i, tone) {
            changed += 1;
        }
    }
    ReleaseDC(None, hdc);
    if changed > 0 {
        static LOGGED: [OnceLock<()>; 2] = [OnceLock::new(), OnceLock::new()];
        LOGGED[tone as usize].get_or_init(|| {
            dlog!("toolbar {hwnd:#x}: recolouring icons as they are added ({tone:?})")
        });
    }
}

/// Recolour every image of an image list. Returns how many were changed.
unsafe fn recolor_list(api: &Api, list: List, tone: Tone) -> usize {
    let count = (api.count)(list).max(0);
    let hdc = GetDC(None);
    let mut changed = 0;
    for i in 0..count {
        if recolor_image(api, hdc, list, i, tone) {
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

/// TBADDBITMAP: `hinst` 0 means `id` is a bitmap handle.
#[repr(C)]
struct TbAddBitmap {
    hinst: isize,
    id: usize,
}

/// TBREPLACEBITMAP.
#[repr(C)]
struct TbReplaceBitmap {
    hinst_old: isize,
    id_old: usize,
    hinst_new: isize,
    id_new: usize,
    buttons: i32,
}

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

/// Recolour the images a toolbar message is about to hand over, before the
/// toolbar takes its own copy of them: the strip bitmap of `TB_ADDBITMAP` /
/// `TB_REPLACEBITMAP` (how wxWidgets gives its toolbar the icons), or the image
/// list of `TB_SET*IMAGELIST`.
pub unsafe fn before_toolbar_message(hwnd: HWND, msg: u32, lparam: LPARAM) {
    dlog!(
        "toolbar {:#x}: message {msg:#x} lparam={:#x}",
        hwnd.0 as isize,
        lparam.0
    );
    match msg {
        TB_ADDBITMAP => {
            if let Some(add) = (lparam.0 as *const TbAddBitmap).as_ref() {
                if add.hinst == 0 && add.id != 0 {
                    recolor_bitmap(hwnd, HBITMAP(add.id as *mut c_void));
                }
            }
        }
        TB_REPLACEBITMAP => {
            if let Some(rep) = (lparam.0 as *const TbReplaceBitmap).as_ref() {
                if rep.hinst_new == 0 && rep.id_new != 0 {
                    recolor_bitmap(hwnd, HBITMAP(rep.id_new as *mut c_void));
                }
            }
        }
        TB_SETIMAGELIST | TB_SETHOTIMAGELIST | TB_SETDISABLEDIMAGELIST if lparam.0 == 0 => {
            toolbar_lists()
                .lock()
                .unwrap()
                .remove(&(hwnd.0 as isize, msg));
        }
        TB_SETIMAGELIST | TB_SETHOTIMAGELIST | TB_SETDISABLEDIMAGELIST if lparam.0 != 0 => {
            toolbar_lists()
                .lock()
                .unwrap()
                .insert((hwnd.0 as isize, msg), lparam.0);
            if let Some(api) = Api::for_window(hwnd) {
                let tone = if msg == TB_SETDISABLEDIMAGELIST {
                    Tone::Disabled
                } else {
                    Tone::Normal
                };
                recolor_list(&api, lparam.0, tone);
            }
        }
        _ => {}
    }
}

/// Recolour a 32-bit bitmap with alpha in place. Bitmaps without alpha are left
/// alone: their background is opaque, and greying it would show as squares.
unsafe fn recolor_bitmap(hwnd: HWND, bmp: HBITMAP) {
    let mut bm = BITMAP::default();
    let ok = GetObjectW(
        HGDIOBJ(bmp.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut _ as *mut c_void),
    ) != 0;
    if !ok || bm.bmBitsPixel != 32 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        dlog!(
            "toolbar {:#x}: strip not recoloured (found={ok}, {} bits, {}x{})",
            hwnd.0 as isize,
            bm.bmBitsPixel,
            bm.bmWidth,
            bm.bmHeight
        );
        return;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight);
    let hdc = GetDC(None);
    if let Some(mut px) = read_pixels(hdc, bmp, w, h) {
        let alpha = px.iter().any(|p| p >> 24 != 0);
        if recolor_pixels(&mut px, &[], Tone::Normal) {
            let info = dib_info(w, h);
            SetDIBits(
                Some(hdc),
                bmp,
                0,
                h as u32,
                px.as_ptr() as *const c_void,
                &info,
                DIB_RGB_COLORS,
            );
            dlog!(
                "toolbar {:#x}: recoloured its {w}x{h} icon strip",
                hwnd.0 as isize
            );
        } else {
            dlog!(
                "toolbar {:#x}: {w}x{h} strip left as is (alpha={alpha})",
                hwnd.0 as isize
            );
        }
    }
    ReleaseDC(None, hdc);
}

/// Recolour one image through an icon copy of it. Returns true if changed.
unsafe fn recolor_image(api: &Api, hdc: HDC, list: List, i: i32, tone: Tone) -> bool {
    let icon = (api.get_icon)(list, i, ILD_NORMAL);
    if icon.is_invalid() {
        return false;
    }
    let mut ii = ICONINFO::default();
    let ok = GetIconInfo(icon, &mut ii).is_ok();
    let _ = DestroyIcon(icon);
    if !ok {
        return false;
    }
    let mut changed = false;
    let mut bm = BITMAP::default();
    let have_size = !ii.hbmColor.is_invalid()
        && GetObjectW(
            HGDIOBJ(ii.hbmColor.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        ) != 0;
    if have_size {
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if let (Some(mut color), Some(mask)) = (
            read_pixels(hdc, ii.hbmColor, w, h),
            read_pixels(hdc, ii.hbmMask, w, h),
        ) {
            if recolor_pixels(&mut color, &mask, tone) {
                let info = dib_info(w, h);
                SetDIBits(
                    Some(hdc),
                    ii.hbmColor,
                    0,
                    h as u32,
                    color.as_ptr() as *const c_void,
                    &info,
                    DIB_RGB_COLORS,
                );
                if let Ok(new_icon) = CreateIconIndirect(&ii) {
                    changed = (api.replace_icon)(list, i, new_icon) >= 0;
                    let _ = DestroyIcon(new_icon);
                }
            }
        }
    }
    if !ii.hbmColor.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
    }
    if !ii.hbmMask.is_invalid() {
        let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
    }
    changed
}

/// Recolour BGRA pixels to greys in the tone's range, by their lightness.
/// Pixels are opaque where their alpha is set or, for icons without alpha,
/// where the mask is black; transparent ones are left exactly as they are.
/// Returns false, changing nothing, if the image is already in the tone.
fn recolor_pixels(color: &mut [u32], mask: &[u32], tone: Tone) -> bool {
    let has_alpha = color.iter().any(|p| p >> 24 != 0);
    let opaque = |i: usize, p: u32| {
        if has_alpha {
            p >> 24 != 0
        } else {
            mask.get(i).is_some_and(|m| m & 0x00ff_ffff == 0)
        }
    };
    let (dark, light) = tone.range();
    let channels = |p: u32| ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
    let done = color.iter().enumerate().all(|(i, &p)| {
        let (r, g, b) = channels(p);
        !opaque(i, p) || (r == g && g == b && (tone == Tone::Normal || r <= light as u32))
    });
    if done {
        return false;
    }
    for (i, p) in color.iter_mut().enumerate() {
        if !opaque(i, *p) {
            continue;
        }
        let (r, g, b) = channels(*p);
        let luma = (299 * r + 587 * g + 114 * b) / 1000; // 0..=255
        let v = dark as u32 + (light as u32 - dark as u32) * luma / 255;
        *p = (*p & 0xff00_0000) | (v << 16) | (v << 8) | v;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPAQUE: u32 = 0xff00_0000;

    #[test]
    fn colours_become_greys_in_range_keeping_alpha() {
        // Black, white, pure green, half-transparent red.
        let mut px = [
            OPAQUE,
            OPAQUE | 0xffffff,
            OPAQUE | 0x00ff00,
            0x8000_0000 | 0xff0000,
        ];
        assert!(recolor_pixels(&mut px, &[], Tone::Normal));
        let grey = |v: u8| OPAQUE | (v as u32) * 0x010101;
        assert_eq!(px[0], grey(ICON_DARK));
        assert_eq!(px[1], grey(ICON_LIGHT));
        assert_eq!(px[2] >> 24, 0xff);
        assert_eq!(px[3] >> 24, 0x80);
        for p in px {
            let (r, g, b) = ((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
            assert!(r == g && g == b, "{p:08x} is not grey");
            assert!((ICON_DARK as u32..=ICON_LIGHT as u32).contains(&r));
        }
    }

    #[test]
    fn recolouring_twice_changes_nothing() {
        let mut px = [OPAQUE | 0x3366cc, OPAQUE | 0xffcc00, 0];
        assert!(recolor_pixels(&mut px, &[], Tone::Normal));
        let once = px;
        assert!(!recolor_pixels(&mut px, &[], Tone::Normal));
        assert_eq!(px, once);
        // Disabled from an already-grey normal icon: dimmed once, then stable.
        assert!(recolor_pixels(&mut px, &[], Tone::Disabled));
        let dim = px;
        assert!(!recolor_pixels(&mut px, &[], Tone::Disabled));
        assert_eq!(px, dim);
    }

    #[test]
    fn masked_icons_keep_transparent_pixels() {
        // No alpha: the mask decides. White mask = transparent, keep black.
        let mut px = [0x0000_0000, 0x0012_3456];
        let mask = [0x00ff_ffff, 0x0000_0000];
        assert!(recolor_pixels(&mut px, &mask, Tone::Normal));
        assert_eq!(px[0], 0);
        assert_eq!(px[1] >> 24, 0);
        assert_ne!(px[1], 0x0012_3456);
    }
}
