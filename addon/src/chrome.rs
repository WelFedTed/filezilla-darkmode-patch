//! The parts of FileZilla's chrome that the system-color hook alone can't reach:
//! wxWidgets panel backgrounds (which are erased with the window *class* brush,
//! not a live colour lookup), static-text labels, the native toolbar, and the
//! classic menu bar (painted inside user32).
//!
//! For each window we:
//!   - swap the class background brush of wxWidgets-registered classes to a dark
//!     one, so panels such as the Quickconnect bar erase dark;
//!   - strip the visual style from the native toolbar so it falls back to the
//!     (now dark) system button-face colour;
//!   - subclass the window so we can recolour static labels via WM_CTLCOLORSTATIC
//!     and, on top-level windows, owner-paint the menu bar via the undocumented
//!     WM_UAHDRAWMENU / WM_UAHDRAWMENUITEM messages.
//!
//! All of this only touches windows and classes this process owns.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows::core::{w, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DrawTextW, FillRect, SetBkColor, SetBkMode, SetTextColor, DT_CENTER,
    DT_SINGLELINE, DT_VCENTER, HBRUSH, HDC, TRANSPARENT,
};
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, DrawMenuBar, GetClassNameW, GetMenu, GetMenuBarInfo,
    GetMenuItemInfoW, GetWindowLongPtrW, GetWindowRect, SetClassLongPtrW, SetWindowLongPtrW,
    GCLP_HBRBACKGROUND, GWLP_WNDPROC, GWL_STYLE, MENUBARINFO, MENUITEMINFOW, MIIM_STRING,
    OBJECT_IDENTIFIER, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLORSTATIC, WM_NCDESTROY, WS_CHILD,
};

// Palette (COLORREF is 0x00BBGGRR).
const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}
const PANEL: COLORREF = rgb(0x2b, 0x2b, 0x2b);
const TEXT: COLORREF = rgb(0xe0, 0xe0, 0xe0);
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

        // The native toolbar is themed light; stripping its visual style makes
        // it fall back to the system button-face colour, which our GetSysColor
        // hook now returns dark.
        if class.eq_ignore_ascii_case("ToolbarWindow32") {
            let _ = SetWindowTheme(hwnd, w!(""), w!(""));
        }

        subclass(hwnd);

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
            if let Some(p) = orig_procs().lock().unwrap().remove(&(hwnd.0 as isize)) {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, p);
            }
            return call_orig(hwnd, msg, wparam, lparam);
        }
        _ => {}
    }
    call_orig(hwnd, msg, wparam, lparam)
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
