//! The parts of FileZilla's chrome that the system-color hook alone can't reach:
//! wxWidgets panel backgrounds (which are erased with the window *class* brush,
//! not a live colour lookup), static-text labels, the native toolbar, and the
//! classic menu bar (painted inside user32).
//!
//! For each window we:
//!   - swap the class background brush of wxWidgets-registered classes to a dark
//!     one, so panels such as the Quickconnect bar erase dark;
//!   - strip the visual style from the native toolbar and status bars so they
//!     fall back to the (now dark) system button-face colour;
//!   - give column headers, text boxes and combo boxes the system's dark
//!     variants of their themes;
//!   - subclass the window so we can recolour static labels via WM_CTLCOLORSTATIC,
//!     text boxes and lists via WM_CTLCOLOREDIT / WM_CTLCOLORLISTBOX (their
//!     default white brush comes from inside user32, out of the hook's reach),
//!     and, on top-level windows, owner-paint the menu bar via the undocumented
//!     WM_UAHDRAWMENU / WM_UAHDRAWMENUITEM messages;
//!   - keep rich-edit controls (FileZilla's message log) dark: they ignore all of
//!     the above and are coloured by explicit messages, so we force their
//!     background dark and lighten the dark text colours FileZilla gives them.
//!
//! All of this only touches windows and classes this process owns.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DrawTextW, FillRect, GetObjectW, RedrawWindow, SetBkColor, SetBkMode,
    SetTextColor, BS_SOLID, DT_CENTER, DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, HGDIOBJ, LOGBRUSH,
    RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, TRANSPARENT,
};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, DrawMenuBar, GetClassNameW, GetMenu, GetMenuBarInfo,
    GetMenuItemInfoW, GetWindowLongPtrW, GetWindowRect, SendMessageW, SetClassLongPtrW,
    SetWindowLongPtrW, GCLP_HBRBACKGROUND, GWLP_WNDPROC, GWL_STYLE, MENUBARINFO, MENUITEMINFOW,
    MIIM_STRING, OBJECT_IDENTIFIER, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT,
    WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_NCDESTROY, WS_CHILD,
};

// Palette (COLORREF is 0x00BBGGRR).
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}
const PANEL: COLORREF = rgb(0x2b, 0x2b, 0x2b);
/// Text boxes, lists and the message log: matches the hooked COLOR_WINDOW.
const FIELD: COLORREF = rgb(0x1e, 0x1e, 0x1e);
const TEXT: COLORREF = rgb(0xe0, 0xe0, 0xe0);

// Rich-edit messages and CHARFORMAT2W layout (richedit.h).
const EM_SETBKGNDCOLOR: u32 = 0x0443;
const EM_SETCHARFORMAT: u32 = 0x0444;
const SCF_DEFAULT: usize = 0x0000;
const CFM_COLOR: u32 = 0x4000_0000;
const CFE_AUTOCOLOR: u32 = 0x4000_0000;
const CFM_BACKCOLOR: u32 = 0x0400_0000;
const CFE_AUTOBACKCOLOR: u32 = 0x0400_0000;
const CF_MASK: usize = 4;
const CF_EFFECTS: usize = 8;
const CF_TEXT_COLOR: usize = 20;
const CF_BACK_COLOR: usize = 96;
const CHARFORMAT2W_SIZE: usize = 116;
const MENU_BG: COLORREF = rgb(0x2b, 0x2b, 0x2b);
const MENU_HOT: COLORREF = rgb(0x3e, 0x3e, 0x3e);
const MENU_PRESSED: COLORREF = rgb(0x4a, 0x4a, 0x4a);
const MENU_LINE: COLORREF = rgb(0x1a, 0x1a, 0x1a);

// Undocumented menu-bar owner-draw messages.
const WM_UAHDRAWMENU: u32 = 0x0091;
const WM_UAHDRAWMENUITEM: u32 = 0x0092;
const OBJID_MENU: i32 = -3;
const ODS_SELECTED: u32 = 0x0001;
const ODS_HOTLIGHT: u32 = 0x0040;

fn brush(color: COLORREF) -> HBRUSH {
    static CACHE: OnceLock<Mutex<HashMap<u32, isize>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = cache.lock().unwrap();
    let h = *map
        .entry(color.0)
        .or_insert_with(|| unsafe { CreateSolidBrush(color).0 as isize });
    HBRUSH(h as *mut c_void)
}

/// Original window procedures of the windows we subclassed, keyed by handle.
fn orig_procs() -> &'static Mutex<HashMap<isize, isize>> {
    static P: OnceLock<Mutex<HashMap<isize, isize>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Classes whose background brush we have already darkened.
fn done_classes() -> &'static Mutex<HashSet<String>> {
    static C: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Rich-edit controls we keep dark, keyed by handle.
fn rich_edits() -> &'static Mutex<HashSet<isize>> {
    static R: OnceLock<Mutex<HashSet<isize>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashSet::new()))
}

fn is_rich_edit(hwnd: HWND) -> bool {
    rich_edits().lock().unwrap().contains(&(hwnd.0 as isize))
}

type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

unsafe fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..n as usize])
}

fn is_child(hwnd: HWND) -> bool {
    unsafe { (GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CHILD.0) != 0 }
}

/// Apply the chrome fixes to one freshly seen window.
pub fn apply(hwnd: HWND) {
    unsafe {
        let class = class_name(hwnd);

        // wxWidgets panels erase with their class background brush; darken it
        // once per class so every panel of that class comes up dark.
        if class.starts_with("wx") {
            let mut done = done_classes().lock().unwrap();
            if done.insert(class.clone()) {
                SetClassLongPtrW(hwnd, GCLP_HBRBACKGROUND, brush(PANEL).0 as isize);
            }
        }

        let lower = class.to_ascii_lowercase();
        match lower.as_str() {
            // Themed light; without a visual style they fall back to the system
            // button-face colour, which our GetSysColor hook returns dark.
            "toolbarwindow32" | "msctls_statusbar32" => {
                let _ = SetWindowTheme(hwnd, w!(""), w!(""));
                repaint(hwnd);
            }
            // List column headers: the dark "items view" theme Explorer uses.
            "sysheader32" => {
                let _ = SetWindowTheme(hwnd, w!("DarkMode_ItemsView"), PCWSTR::null());
                repaint(hwnd);
            }
            // Text and combo boxes: dark borders and drop-down buttons. Their
            // background comes from WM_CTLCOLOREDIT, handled in subclass_proc.
            "edit" | "combobox" => {
                let _ = SetWindowTheme(hwnd, w!("DarkMode_CFD"), PCWSTR::null());
                repaint(hwnd);
            }
            _ => {}
        }

        subclass(hwnd);

        if lower.starts_with("richedit") {
            rich_edits().lock().unwrap().insert(hwnd.0 as isize);
            // Now that it is subclassed, these pass through our overrides too.
            let _ = SendMessageW(
                hwnd,
                EM_SETBKGNDCOLOR,
                Some(WPARAM(0)),
                Some(LPARAM(FIELD.0 as isize)),
            );
            let mut cf = [0u8; CHARFORMAT2W_SIZE];
            put_u32(&mut cf, 0, CHARFORMAT2W_SIZE as u32);
            put_u32(&mut cf, CF_MASK, CFM_COLOR);
            put_u32(&mut cf, CF_TEXT_COLOR, TEXT.0);
            let _ = SendMessageW(
                hwnd,
                EM_SETCHARFORMAT,
                Some(WPARAM(SCF_DEFAULT)),
                Some(LPARAM(cf.as_mut_ptr() as isize)),
            );
            repaint(hwnd);
        }

        // Make a top-level window redraw its menu bar through our hook.
        if !is_child(hwnd) && !GetMenu(hwnd).is_invalid() {
            let _ = DrawMenuBar(hwnd);
        }
    }
}

unsafe fn subclass(hwnd: HWND) {
    let key = hwnd.0 as isize;
    let mut map = orig_procs().lock().unwrap();
    if map.contains_key(&key) {
        return;
    }
    let orig = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
    if orig == 0 {
        return;
    }
    map.insert(key, orig);
    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclass_proc as WndProc as isize);
}

unsafe fn call_orig(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let orig = orig_procs()
        .lock()
        .unwrap()
        .get(&(hwnd.0 as isize))
        .copied();
    match orig {
        Some(p) => {
            let f: WndProc = std::mem::transmute(p);
            CallWindowProcW(Some(f), hwnd, msg, wparam, lparam)
        }
        None => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Recolour static labels (and plain panels/buttons) that are drawn with
        // the parent's control-colour message.
        WM_CTLCOLORSTATIC | WM_CTLCOLORDLG | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            SetTextColor(hdc, TEXT);
            SetBkColor(hdc, PANEL);
            return LRESULT(brush(PANEL).0 as isize);
        }
        // Text boxes and list boxes. Let the window answer first: if it chose a
        // real colour of its own (e.g. a highlighted field) keep it; if it fell
        // back to the default white, answer dark instead.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            if is_default_light(HBRUSH(result.0 as *mut c_void)) {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetTextColor(hdc, TEXT);
                SetBkColor(hdc, FIELD);
                return LRESULT(brush(FIELD).0 as isize);
            }
            return result;
        }
        // Rich edit (the message log): always a dark background...
        EM_SETBKGNDCOLOR if is_rich_edit(hwnd) => {
            return call_orig(hwnd, msg, WPARAM(0), LPARAM(FIELD.0 as isize));
        }
        // ...and text colours made readable on it.
        EM_SETCHARFORMAT if lparam.0 != 0 && is_rich_edit(hwnd) => {
            let src = lparam.0 as *const u8;
            let size = (*(src as *const u32) as usize).min(CHARFORMAT2W_SIZE);
            let mut cf = [0u8; CHARFORMAT2W_SIZE];
            std::ptr::copy_nonoverlapping(src, cf.as_mut_ptr(), size);
            darken_char_format(&mut cf[..size]);
            return call_orig(hwnd, msg, wparam, LPARAM(cf.as_mut_ptr() as isize));
        }
        WM_UAHDRAWMENU if !is_child(hwnd) => {
            draw_menu_bar(hwnd, lparam);
            return LRESULT(1);
        }
        WM_UAHDRAWMENUITEM if !is_child(hwnd) => {
            draw_menu_item(hwnd, lparam);
            return LRESULT(1);
        }
        WM_NCDESTROY => {
            // Restore the original proc and forget this window.
            rich_edits().lock().unwrap().remove(&(hwnd.0 as isize));
            if let Some(p) = orig_procs().lock().unwrap().remove(&(hwnd.0 as isize)) {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, p);
            }
            return call_orig(hwnd, msg, wparam, lparam);
        }
        _ => {}
    }
    call_orig(hwnd, msg, wparam, lparam)
}

unsafe fn repaint(hwnd: HWND) {
    let _ = RedrawWindow(
        Some(hwnd),
        None,
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_FRAME,
    );
}

/// Whether a control-colour brush is the default light one (or none at all):
/// solid, light and nearly grey. A coloured brush means the window chose it.
unsafe fn is_default_light(b: HBRUSH) -> bool {
    if b.is_invalid() {
        return true;
    }
    let mut lb = LOGBRUSH::default();
    let n = GetObjectW(
        HGDIOBJ(b.0),
        std::mem::size_of::<LOGBRUSH>() as i32,
        Some(&mut lb as *mut _ as *mut c_void),
    );
    if n == 0 || lb.lbStyle != BS_SOLID {
        return false;
    }
    let c = lb.lbColor.0;
    let (r, g, b) = (c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff);
    let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
    lo >= 0xc8 && hi - lo <= 0x18
}

fn get_u32(buf: &[u8], at: usize) -> Option<u32> {
    buf.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}

fn put_u32(buf: &mut [u8], at: usize, v: u32) {
    if let Some(s) = buf.get_mut(at..at + 4) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

/// Adjust a CHARFORMAT(2)W for a dark background: automatic or dark text
/// becomes light (keeping its hue), and a white highlight becomes the field
/// colour.
fn darken_char_format(cf: &mut [u8]) {
    let (Some(mask), Some(effects)) = (get_u32(cf, CF_MASK), get_u32(cf, CF_EFFECTS)) else {
        return;
    };
    let mut effects = effects;
    if mask & CFM_COLOR != 0 {
        if effects & CFE_AUTOCOLOR != 0 {
            effects &= !CFE_AUTOCOLOR;
            put_u32(cf, CF_TEXT_COLOR, TEXT.0);
        } else if let Some(c) = get_u32(cf, CF_TEXT_COLOR) {
            put_u32(cf, CF_TEXT_COLOR, lighten(c));
        }
    }
    if mask & CFM_BACKCOLOR != 0 && effects & CFE_AUTOBACKCOLOR == 0 {
        if let Some(c) = get_u32(cf, CF_BACK_COLOR) {
            let (r, g, b) = (c & 0xff, (c >> 8) & 0xff, (c >> 16) & 0xff);
            if r.min(g).min(b) >= 0xc8 {
                put_u32(cf, CF_BACK_COLOR, FIELD.0);
            }
        }
    }
    put_u32(cf, CF_EFFECTS, effects);
}

/// Make a dark text colour readable on a dark background: mirror its HSL
/// lightness (black -> light grey, navy -> light blue) and keep its hue.
/// Colours that are already light are returned unchanged.
fn lighten(c: u32) -> u32 {
    let f = |v: u32| v as f32 / 255.0;
    let (r, g, b) = (f(c & 0xff), f((c >> 8) & 0xff), f((c >> 16) & 0xff));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    if l >= 0.6 {
        return c;
    }
    let d = max - min;
    let (h, s) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h, s)
    };
    let l2 = (1.0 - l).clamp(0.6, 0.88);
    let chroma = (1.0 - (2.0 * l2 - 1.0).abs()) * s;
    let x = chroma * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let m = l2 - chroma / 2.0;
    let (r1, g1, b1) = match h as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let to8 = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    to8(r1) | (to8(g1) << 8) | (to8(b1) << 16)
}

// ---- Menu bar owner-draw (undocumented UAH messages) ----

#[repr(C)]
struct UahMenu {
    hmenu: isize,
    hdc: isize,
    dw_flags: u32,
}

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: isize,
    hdc: isize,
    rc_item: RECT,
    item_data: usize,
}

#[repr(C)]
struct UahMenuItem {
    i_position: i32,
    umim: [u32; 8],
    umpm: [u32; 5],
}

#[repr(C)]
struct UahDrawMenuItem {
    dis: DrawItemStruct,
    um: UahMenu,
    umi: UahMenuItem,
}

/// Fill the whole menu-bar background dark.
unsafe fn draw_menu_bar(hwnd: HWND, lparam: LPARAM) {
    let um = &*(lparam.0 as *const UahMenu);
    let hdc = HDC(um.hdc as *mut c_void);
    if let Some(rc) = menu_bar_rect(hwnd) {
        FillRect(hdc, &rc, brush(MENU_BG));
        // Cover the light separator the system draws just below the bar.
        let line = RECT {
            top: rc.bottom,
            bottom: rc.bottom + 1,
            ..rc
        };
        FillRect(hdc, &line, brush(MENU_LINE));
    }
}

/// Paint one menu-bar item: dark (or highlighted) background, light text.
unsafe fn draw_menu_item(hwnd: HWND, lparam: LPARAM) {
    let udmi = &*(lparam.0 as *const UahDrawMenuItem);
    let hdc = HDC(udmi.um.hdc as *mut c_void);
    let mut rc = udmi.dis.rc_item;
    let state = udmi.dis.item_state;

    let bg = if state & ODS_SELECTED != 0 {
        MENU_PRESSED
    } else if state & ODS_HOTLIGHT != 0 {
        MENU_HOT
    } else {
        MENU_BG
    };
    FillRect(hdc, &rc, brush(bg));

    let hmenu = GetMenu(hwnd);
    let mut buf = [0u16; 128];
    let mut mii = MENUITEMINFOW {
        cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_STRING,
        dwTypeData: PWSTR(buf.as_mut_ptr()),
        cch: (buf.len() - 1) as u32,
        ..Default::default()
    };
    if GetMenuItemInfoW(hmenu, udmi.umi.i_position as u32, true, &mut mii).is_ok() && mii.cch > 0 {
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, TEXT);
        let text = &mut buf[..mii.cch as usize];
        DrawTextW(hdc, text, &mut rc, DT_CENTER | DT_SINGLELINE | DT_VCENTER);
    }
}

/// The menu bar's rectangle, in the window-DC coordinates the UAH messages use
/// (relative to the top-left of the whole window, non-client included).
unsafe fn menu_bar_rect(hwnd: HWND) -> Option<RECT> {
    let mut mbi = MENUBARINFO {
        cbSize: std::mem::size_of::<MENUBARINFO>() as u32,
        ..Default::default()
    };
    if GetMenuBarInfo(hwnd, OBJECT_IDENTIFIER(OBJID_MENU), 0, &mut mbi).is_err() {
        return None;
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() {
        return None;
    }
    let bar = mbi.rcBar;
    Some(RECT {
        left: bar.left - wr.left,
        top: bar.top - wr.top,
        right: bar.right - wr.left,
        bottom: bar.bottom - wr.top,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Equal within 1 per channel (float rounding).
    fn assert_near(a: u32, b: u32) {
        for shift in [0, 8, 16] {
            let (x, y) = ((a >> shift) & 0xff, (b >> shift) & 0xff);
            assert!(x.abs_diff(y) <= 1, "{a:06x} vs {b:06x}");
        }
    }

    fn c(r: u32, g: u32, b: u32) -> u32 {
        r | (g << 8) | (b << 16)
    }

    #[test]
    fn lighten_keeps_hue_and_skips_light_colours() {
        assert_near(lighten(c(0, 0, 0)), c(224, 224, 224)); // black -> light grey
        assert_near(lighten(c(0, 0, 128)), c(128, 128, 255)); // navy -> light blue
        assert_near(lighten(c(0, 128, 0)), c(128, 255, 128)); // green -> light green
        assert_near(lighten(c(255, 255, 255)), c(255, 255, 255)); // already light
        assert_near(lighten(c(224, 224, 224)), c(224, 224, 224));
    }

    #[test]
    fn char_format_auto_colour_becomes_light_text() {
        let mut cf = [0u8; CHARFORMAT2W_SIZE];
        put_u32(&mut cf, 0, CHARFORMAT2W_SIZE as u32);
        put_u32(&mut cf, CF_MASK, CFM_COLOR | CFM_BACKCOLOR);
        put_u32(&mut cf, CF_EFFECTS, CFE_AUTOCOLOR);
        put_u32(&mut cf, CF_BACK_COLOR, c(255, 255, 255));
        darken_char_format(&mut cf);
        assert_eq!(get_u32(&cf, CF_TEXT_COLOR), Some(TEXT.0));
        assert_eq!(get_u32(&cf, CF_EFFECTS), Some(0));
        assert_eq!(get_u32(&cf, CF_BACK_COLOR), Some(FIELD.0));
    }

    #[test]
    fn short_char_format_is_left_alone_past_its_end() {
        // A CHARFORMATW (no back colour field) must not be written past its size.
        let mut cf = [0u8; 92];
        put_u32(&mut cf, CF_MASK, CFM_COLOR | CFM_BACKCOLOR);
        put_u32(&mut cf, CF_TEXT_COLOR, c(0, 0, 0));
        darken_char_format(&mut cf);
        assert_eq!(get_u32(&cf, CF_TEXT_COLOR), Some(c(224, 224, 224)));
    }
}
