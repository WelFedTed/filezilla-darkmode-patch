//! The parts of FileZilla's chrome that the system-color hook alone can't reach:
//! wxWidgets panel backgrounds (which are erased with the window *class* brush,
//! not a live colour lookup), static-text labels, the native toolbar, and the
//! classic menu bar (painted inside user32).
//!
//! For each window we:
//!   - swap the class background brush of wxWidgets-registered classes to a dark
//!     one, so panels such as the Quickconnect bar erase dark;
//!   - strip the visual style from the native toolbar so it falls back to the
//!     (now dark) system button-face colour, and keep its disabled icons
//!     visible (see [`crate::icons`]); paint status bars entirely ourselves;
//!   - give column headers, text boxes and combo boxes the system's dark
//!     variants of their themes;
//!   - subclass the window so we can recolour static labels via WM_CTLCOLORSTATIC,
//!     give popup menus the menu colour via WM_INITMENUPOPUP,
//!     text boxes and lists via WM_CTLCOLOREDIT / WM_CTLCOLORLISTBOX (their
//!     default white brush comes from inside user32, out of the hook's reach),
//!     and, on top-level windows, owner-paint the menu bar via the undocumented
//!     WM_UAHDRAWMENU / WM_UAHDRAWMENUITEM messages;
//!   - keep rich-edit controls (FileZilla's message log) dark: they ignore all of
//!     the above and are coloured by explicit messages, so we force their
//!     background dark and lighten the dark text colours FileZilla gives them.
//!
//! Colours come from [`crate::palette`] (VS Code's Dark 2026 theme). All of
//! this only touches windows and classes this process owns.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DrawTextW, EndPaint, ExcludeClipRect, FillRect, FrameRect,
    GetDeviceCaps, GetObjectW, GetTextColor, GetWindowDC, InvalidateRect, MapWindowPoints,
    RedrawWindow, ReleaseDC, SelectObject, SetBkColor, SetBkMode, SetTextColor, BS_SOLID,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, HBRUSH,
    HDC, HGDIOBJ, LOGBRUSH, LOGPIXELSX, PAINTSTRUCT, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    CloseThemeData, OpenThemeData, SetWindowTheme, DRAWITEMSTRUCT, ODA_DRAWENTIRE,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, DrawMenuBar, GetClassNameW, GetClientRect, GetDlgCtrlID,
    GetMenu, GetMenuBarInfo, GetMenuItemInfoW, GetParent, GetSystemMetrics, GetWindowLongPtrW,
    GetWindowRect, RegisterWindowMessageW, SendMessageW, SetClassLongPtrW, SetMenuInfo,
    SetWindowLongPtrW, GCLP_HBRBACKGROUND, GWLP_WNDPROC, GWL_EXSTYLE, GWL_STYLE, HMENU,
    MENUBARINFO, MENUINFO, MENUITEMINFOW, MIIM_STRING, MIM_BACKGROUND, OBJECT_IDENTIFIER,
    SM_CXBORDER, SM_CXEDGE, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX,
    WM_CTLCOLORSTATIC, WM_DRAWITEM, WM_ERASEBKGND, WM_GETFONT, WM_INITMENUPOPUP, WM_KILLFOCUS,
    WM_NCACTIVATE, WM_NCDESTROY, WM_NCPAINT, WM_PAINT, WM_PRINTCLIENT, WM_SETFOCUS, WM_SIZE,
    WM_SYSCOLORCHANGE, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_CLIENTEDGE, WS_EX_STATICEDGE,
};

use crate::icons;
use crate::log::dlog;
use crate::palette::*;

// Status-bar messages (commctrl.h).
const SB_GETTEXTW: u32 = 0x040D;
const SB_GETTEXTLENGTHW: u32 = 0x040C;
const SB_SETTEXTW: u32 = 0x040B;
const SB_SETPARTS: u32 = 0x0404;
const SB_GETPARTS: u32 = 0x0406;
const SB_GETRECT: u32 = 0x040A;
const SBT_OWNERDRAW: u32 = 0x1000;
const TVM_SETLINECOLOR: u32 = 0x1128;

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

/// Asks a toolbar, on its own thread, to fix its disabled icons (see [`icons`]).
fn recolor_message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("FileZillaDarkModeRecolorToolbar")) })
}

// Undocumented menu-bar owner-draw messages.
const WM_UAHDRAWMENU: u32 = 0x0091;
const WM_UAHDRAWMENUITEM: u32 = 0x0092;
const OBJID_MENU: i32 = -3;
const ODS_SELECTED: u32 = 0x0001;
const ODS_HOTLIGHT: u32 = 0x0040;

/// A shared solid brush of one colour, created on first use and kept for the
/// life of the process (callers must not delete it).
pub(crate) fn brush(color: COLORREF) -> HBRUSH {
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

/// Windows that need special handling in [`subclass_proc`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The message log: forced dark background, readable text colours.
    RichEdit,
    /// Painted entirely by us (dark fill, separators, light text).
    StatusBar,
    /// A text box: its border brightens while it has the focus.
    Edit,
    /// The toolbar: its disabled icons are kept visible whenever it gets new ones.
    Toolbar,
}

fn kinds() -> &'static Mutex<HashMap<isize, Kind>> {
    static K: OnceLock<Mutex<HashMap<isize, Kind>>> = OnceLock::new();
    K.get_or_init(|| Mutex::new(HashMap::new()))
}

fn kind(hwnd: HWND) -> Option<Kind> {
    kinds().lock().unwrap().get(&(hwnd.0 as isize)).copied()
}

fn is_rich_edit(hwnd: HWND) -> bool {
    kind(hwnd) == Some(Kind::RichEdit)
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
        dlog!(
            "window {:#x} {class} style={:#x} ex={:#x} parent={:#x} {}",
            hwnd.0 as isize,
            GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            GetParent(hwnd).map(|p| p.0 as isize).unwrap_or(0),
            GetParent(hwnd).map(|p| class_name(p)).unwrap_or_default()
        );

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
            // Themed light; without a visual style it falls back to the system
            // button-face colour, which our GetSysColor hook returns dark.
            "toolbarwindow32" => {
                let _ = SetWindowTheme(hwnd, w!(""), w!(""));
                kinds()
                    .lock()
                    .unwrap()
                    .insert(hwnd.0 as isize, Kind::Toolbar);
                repaint(hwnd);
            }
            // Status bars are painted entirely by us (see paint_status_bar):
            // their field frames come from inside user32 either way.
            "msctls_statusbar32" => {
                kinds()
                    .lock()
                    .unwrap()
                    .insert(hwnd.0 as isize, Kind::StatusBar);
            }
            // Tree connector lines, quiet like VS Code's indent guides.
            "systreeview32" => {
                let _ = SendMessageW(
                    hwnd,
                    TVM_SETLINECOLOR,
                    Some(WPARAM(0)),
                    Some(LPARAM(TREE_LINE.0 as isize)),
                );
            }
            // List boxes (the language list in Settings): Explorer's dark theme has
            // no list-box style, so its selection came out white. Use the newer
            // dark theme where Windows has one, or else none (the system colours).
            "listbox" => {
                if has_dark_theme_listbox() {
                    let _ = SetWindowTheme(hwnd, w!("DarkMode_DarkTheme"), PCWSTR::null());
                } else {
                    let _ = SetWindowTheme(hwnd, w!(""), w!(""));
                }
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
                if lower == "edit" {
                    kinds().lock().unwrap().insert(hwnd.0 as isize, Kind::Edit);
                }
                repaint(hwnd);
            }
            _ => {}
        }

        subclass(hwnd);

        // Fix the disabled icons the toolbar already has, on its own thread.
        if kind(hwnd) == Some(Kind::Toolbar) {
            let _ = SendMessageW(hwnd, recolor_message(), Some(WPARAM(0)), Some(LPARAM(0)));
            repaint(hwnd);
        }

        // Repaint now so the border paint-over (WM_NCPAINT) and status-bar
        // painting take effect on windows that were already on screen.
        if is_child(hwnd) && (border_width(hwnd) > 0 || kind(hwnd) == Some(Kind::StatusBar)) {
            repaint(hwnd);
        }

        if lower.starts_with("richedit") {
            kinds()
                .lock()
                .unwrap()
                .insert(hwnd.0 as isize, Kind::RichEdit);
            // Now that it is subclassed, these pass through our overrides too.
            let _ = SendMessageW(
                hwnd,
                EM_SETBKGNDCOLOR,
                Some(WPARAM(0)),
                Some(LPARAM(EDITOR.0 as isize)),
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
    SetWindowLongPtrW(
        hwnd,
        GWLP_WNDPROC,
        subclass_proc as WndProc as usize as isize,
    );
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
        // Static labels. Let the window answer first: wxWidgets hands back the
        // background its label sits on (a notebook page's, a panel's). Keep
        // that unless it is the default light one, and draw the text without
        // a box of its own so it blends with whatever is behind it.
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let result = call_orig(hwnd, msg, wparam, lparam);
            let given = HBRUSH(result.0 as *mut c_void);
            SetTextColor(hdc, COLORREF(lighten(GetTextColor(hdc).0)));
            SetBkMode(hdc, TRANSPARENT);
            if is_default_light(given) {
                SetBkColor(hdc, PANEL);
                return LRESULT(brush(PANEL).0 as isize);
            }
            if let Some(c) = solid_color(given) {
                SetBkColor(hdc, COLORREF(c));
            }
            return result;
        }
        // Plain dialog backgrounds and button faces.
        WM_CTLCOLORDLG | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut c_void);
            SetTextColor(hdc, TEXT);
            SetBkColor(hdc, PANEL);
            return LRESULT(brush(PANEL).0 as isize);
        }
        // Text boxes and list boxes. Let the window answer first: if it chose a
        // real colour of its own (e.g. a highlighted field) keep it; if it fell
        // back to the default white or wxWidgets' list colour, answer with the
        // input colour, as VS Code draws its inputs.
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            let given = HBRUSH(result.0 as *mut c_void);
            if is_default_light(given) || solid_color(given) == Some(EDITOR.0) {
                let hdc = HDC(wparam.0 as *mut c_void);
                SetTextColor(hdc, TEXT);
                SetBkColor(hdc, INPUT);
                return LRESULT(brush(INPUT).0 as isize);
            }
            return result;
        }
        // Popup menus: the VS Code menu colour behind every item, including
        // the ones wxWidgets draws itself (see crate::themehooks).
        WM_INITMENUPOPUP => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            let info = MENUINFO {
                cbSize: std::mem::size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND,
                hbrBack: brush(MENU),
                ..Default::default()
            };
            let _ = SetMenuInfo(HMENU(wparam.0 as *mut c_void), &info);
            return result;
        }
        // The toolbar: fix its disabled icons, now and whenever it gets new ones.
        _ if msg == recolor_message() && kind(hwnd) == Some(Kind::Toolbar) => {
            icons::fix_disabled_icons(hwnd);
            return LRESULT(0);
        }
        WM_PAINT if kind(hwnd) == Some(Kind::Toolbar) => {
            icons::dump_if_requested(hwnd);
        }
        // wxWidgets rebuilds its toolbar on every system-colour change, and
        // FileZilla's toolbar comes out of any rebuild after the first with
        // its icons mixed up (Synchronized browsing pointing past the end of
        // its icon list, so it is not drawn). Our start-up refreshes send that
        // message several times; the toolbar's colours do not depend on it.
        WM_SYSCOLORCHANGE if kind(hwnd) == Some(Kind::Toolbar) => {
            return LRESULT(0);
        }
        icons::TB_SETIMAGELIST
        | icons::TB_ADDBITMAP
        | icons::TB_REPLACEBITMAP
        | icons::TB_SETHOTIMAGELIST
        | icons::TB_SETDISABLEDIMAGELIST
            if kind(hwnd) == Some(Kind::Toolbar) =>
        {
            icons::before_toolbar_message(hwnd, msg, lparam);
            let result = call_orig(hwnd, msg, wparam, lparam);
            icons::after_toolbar_message(hwnd, msg);
            return result;
        }
        // Rich edit (the message log): always a dark background...
        EM_SETBKGNDCOLOR if is_rich_edit(hwnd) => {
            return call_orig(hwnd, msg, WPARAM(0), LPARAM(EDITOR.0 as isize));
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
        // Borders (client edge, static edge, WS_BORDER) are drawn in the
        // non-client area with light colours, by user32 or by wxWidgets through
        // the theme. Let them draw, then paint the border ring over, dark.
        WM_NCPAINT if is_child(hwnd) => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            paint_border(hwnd);
            return result;
        }
        // A text box's border brightens with the focus: redraw it on change.
        WM_SETFOCUS | WM_KILLFOCUS if kind(hwnd) == Some(Kind::Edit) => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            let _ = RedrawWindow(Some(hwnd), None, None, RDW_FRAME | RDW_INVALIDATE);
            return result;
        }
        // Status bars: painted entirely by us.
        WM_ERASEBKGND if kind(hwnd) == Some(Kind::StatusBar) => return LRESULT(1),
        WM_PAINT if kind(hwnd) == Some(Kind::StatusBar) => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            paint_status_bar(hwnd, hdc);
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_PRINTCLIENT if kind(hwnd) == Some(Kind::StatusBar) => {
            paint_status_bar(hwnd, HDC(wparam.0 as *mut c_void));
            return LRESULT(0);
        }
        SB_SETTEXTW | SB_SETPARTS | WM_SIZE if kind(hwnd) == Some(Kind::StatusBar) => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            let _ = InvalidateRect(Some(hwnd), None, false);
            return result;
        }
        // Windows draws a light line under the menu bar as part of the frame,
        // after the menu bar itself: paint it over each time.
        WM_NCPAINT | WM_NCACTIVATE if !is_child(hwnd) => {
            let result = call_orig(hwnd, msg, wparam, lparam);
            paint_menu_bar_line(hwnd);
            return result;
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
            // Forget this window, put its original procedure back, and let that
            // procedure see this last message (controls free their data here).
            let was = kinds().lock().unwrap().remove(&(hwnd.0 as isize));
            let orig = orig_procs().lock().unwrap().remove(&(hwnd.0 as isize));
            let result = if let Some(p) = orig {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, p);
                let f: WndProc = std::mem::transmute(p);
                CallWindowProcW(Some(f), hwnd, msg, wparam, lparam)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            };
            // Once the toolbar is done with them, free the image lists we made.
            if was == Some(Kind::Toolbar) {
                icons::forget_toolbar(hwnd);
            }
            return result;
        }
        _ => {}
    }
    call_orig(hwnd, msg, wparam, lparam)
}

/// Width of a child window's border in the non-client area, 0 if it has none.
fn border_width(hwnd: HWND) -> i32 {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        // A caption is a dialog frame, not a plain border: leave those alone.
        if style & WS_CAPTION.0 == WS_CAPTION.0 {
            return 0;
        }
        let mut w = 0;
        if ex & WS_EX_CLIENTEDGE.0 != 0 {
            w += GetSystemMetrics(SM_CXEDGE);
        }
        if ex & WS_EX_STATICEDGE.0 != 0 {
            w += GetSystemMetrics(SM_CXBORDER);
        }
        if style & WS_BORDER.0 != 0 {
            w += GetSystemMetrics(SM_CXBORDER);
        }
        w
    }
}

/// Paint a child window's border ring dark with a quiet 1px outline (brighter
/// on the focused text box), leaving the client area and scroll bars alone.
unsafe fn paint_border(hwnd: HWND) {
    let width = border_width(hwnd);
    if width == 0 {
        return;
    }
    let mut wr = RECT::default();
    if GetWindowRect(hwnd, &mut wr).is_err() {
        return;
    }
    let hdc = GetWindowDC(Some(hwnd));
    if hdc.is_invalid() {
        return;
    }
    let outer = RECT {
        left: 0,
        top: 0,
        right: wr.right - wr.left,
        bottom: wr.bottom - wr.top,
    };
    let _ = ExcludeClipRect(hdc, width, width, outer.right - width, outer.bottom - width);
    // Fill the ring with the control's own background, then outline it:
    // inputs as VS Code outlines them (accent when focused), anything else
    // with the quiet divider colour.
    let class = class_name(hwnd).to_ascii_lowercase();
    let is_input = kind(hwnd) == Some(Kind::Edit) || class == "combobox";
    let is_content = ["syslistview32", "systreeview32", "listbox"].contains(&class.as_str())
        || class.starts_with("richedit");
    let ring = if is_input {
        INPUT
    } else if is_content {
        EDITOR
    } else {
        PANEL
    };
    FillRect(hdc, &outer, brush(ring));
    let line = if is_input && GetFocus() == hwnd {
        FOCUS
    } else if is_input {
        INPUT_BORDER
    } else {
        BORDER
    };
    FrameRect(hdc, &outer, brush(line));
    ReleaseDC(Some(hwnd), hdc);
}

/// Paint a whole status bar: dark fill, a top line, a separator between
/// fields, and each field's text (light, aligned as the field asks).
unsafe fn paint_status_bar(hwnd: HWND, hdc: HDC) {
    let mut rc = RECT::default();
    if GetClientRect(hwnd, &mut rc).is_err() {
        return;
    }
    FillRect(hdc, &rc, brush(PANEL));
    FillRect(
        hdc,
        &RECT {
            bottom: rc.top + 1,
            ..rc
        },
        brush(BORDER),
    );

    let font = SendMessageW(hwnd, WM_GETFONT, Some(WPARAM(0)), Some(LPARAM(0)));
    let old_font = (font.0 != 0).then(|| SelectObject(hdc, HGDIOBJ(font.0 as *mut c_void)));
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, TEXT_MUTED);
    let scale = |px: i32| px * GetDeviceCaps(Some(hdc), LOGPIXELSX).max(96) / 96;

    let parts = SendMessageW(hwnd, SB_GETPARTS, Some(WPARAM(0)), Some(LPARAM(0))).0;
    let parts = parts.clamp(0, 256) as usize;
    for i in 0..parts {
        let mut pr = RECT::default();
        let _ = SendMessageW(
            hwnd,
            SB_GETRECT,
            Some(WPARAM(i)),
            Some(LPARAM(&mut pr as *mut RECT as isize)),
        );
        let info = SendMessageW(hwnd, SB_GETTEXTLENGTHW, Some(WPARAM(i)), Some(LPARAM(0))).0 as u32;
        let (len, flags) = ((info & 0xffff) as usize, info >> 16);

        if flags & SBT_OWNERDRAW != 0 {
            // The owner draws this field, as it would for the control itself.
            let data = SendMessageW(hwnd, SB_GETTEXTW, Some(WPARAM(i)), Some(LPARAM(0))).0;
            let id = GetDlgCtrlID(hwnd);
            let dis = DRAWITEMSTRUCT {
                CtlID: id as u32,
                itemID: i as u32,
                itemAction: ODA_DRAWENTIRE,
                hwndItem: hwnd,
                hDC: hdc,
                rcItem: pr,
                itemData: data as usize,
                ..Default::default()
            };
            if let Ok(parent) = GetParent(hwnd) {
                let _ = SendMessageW(
                    parent,
                    WM_DRAWITEM,
                    Some(WPARAM(id as usize)),
                    Some(LPARAM(&dis as *const DRAWITEMSTRUCT as isize)),
                );
            }
        } else if len > 0 {
            let mut buf = vec![0u16; len + 1];
            let _ = SendMessageW(
                hwnd,
                SB_GETTEXTW,
                Some(WPARAM(i)),
                Some(LPARAM(buf.as_mut_ptr() as isize)),
            );
            buf.truncate(len);
            // A leading tab centres the text, two right-align it.
            let mut align = DT_LEFT;
            let mut text: &[u16] = &buf;
            if text.first() == Some(&9) {
                text = &text[1..];
                align = DT_CENTER;
                if text.first() == Some(&9) {
                    text = &text[1..];
                    align = DT_RIGHT;
                }
            }
            let mut text = text.to_vec();
            let mut tr = RECT {
                left: pr.left + scale(4),
                right: pr.right - scale(4),
                ..pr
            };
            DrawTextW(
                hdc,
                &mut text,
                &mut tr,
                align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
        }

        if i + 1 < parts {
            let sep = RECT {
                left: pr.right - 1,
                right: pr.right,
                top: pr.top + scale(3),
                bottom: pr.bottom - scale(3),
            };
            FillRect(hdc, &sep, brush(BORDER));
        }
    }
    if let Some(old) = old_font {
        SelectObject(hdc, old);
    }
}

unsafe fn repaint(hwnd: HWND) {
    let _ = RedrawWindow(
        Some(hwnd),
        None,
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_FRAME,
    );
}

/// The colour of a solid brush, if it is one.
unsafe fn solid_color(b: HBRUSH) -> Option<u32> {
    if b.is_invalid() {
        return None;
    }
    let mut lb = LOGBRUSH::default();
    let n = GetObjectW(
        HGDIOBJ(b.0),
        std::mem::size_of::<LOGBRUSH>() as i32,
        Some(&mut lb as *mut _ as *mut c_void),
    );
    (n != 0 && lb.lbStyle == BS_SOLID).then_some(lb.lbColor.0)
}

/// Whether this Windows has the newer dark theme's list-box style (Windows 11
/// 24H2 and later).
fn has_dark_theme_listbox() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    *HAS.get_or_init(|| unsafe {
        let theme = OpenThemeData(None, w!("DarkMode_DarkTheme::Listbox"));
        let has = !theme.is_invalid();
        if has {
            let _ = CloseThemeData(theme);
        }
        dlog!("dark-theme list box style: {has}");
        has
    })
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
                put_u32(cf, CF_BACK_COLOR, EDITOR.0);
            }
        }
    }
    put_u32(cf, CF_EFFECTS, effects);
}

/// Make a dark text colour readable on a dark background: mirror its HSL
/// lightness (black -> light grey, navy -> light blue) and keep its hue.
/// Colours that are already light are returned unchanged; the lightest result
/// is the palette's text colour, so black text becomes exactly [`TEXT`].
pub(crate) fn lighten(c: u32) -> u32 {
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
    let l2 = (1.0 - l).clamp(0.6, 0.75);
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
        FillRect(hdc, &rc, brush(PANEL));
        // Cover the light separator the system draws just below the bar, so
        // the menu bar and toolbar read as one header, as in VS Code.
        let line = RECT {
            top: rc.bottom,
            bottom: rc.bottom + 1,
            ..rc
        };
        FillRect(hdc, &line, brush(PANEL));
    }
}

/// Cover the one-pixel line between the menu bar and the client area.
unsafe fn paint_menu_bar_line(hwnd: HWND) {
    if GetMenu(hwnd).is_invalid() {
        return;
    }
    let mut client = RECT::default();
    let mut window = RECT::default();
    if GetClientRect(hwnd, &mut client).is_err() || GetWindowRect(hwnd, &mut window).is_err() {
        return;
    }
    let mut corners = [
        windows::Win32::Foundation::POINT {
            x: client.left,
            y: client.top,
        },
        windows::Win32::Foundation::POINT {
            x: client.right,
            y: client.bottom,
        },
    ];
    MapWindowPoints(Some(hwnd), None, &mut corners);
    let line = RECT {
        left: corners[0].x - window.left,
        right: corners[1].x - window.left,
        top: corners[0].y - window.top - 1,
        bottom: corners[0].y - window.top,
    };
    let hdc = GetWindowDC(Some(hwnd));
    if !hdc.is_invalid() {
        FillRect(hdc, &line, brush(PANEL));
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// Paint one menu-bar item: dark (or highlighted) background, light text.
unsafe fn draw_menu_item(hwnd: HWND, lparam: LPARAM) {
    let udmi = &*(lparam.0 as *const UahDrawMenuItem);
    let hdc = HDC(udmi.um.hdc as *mut c_void);
    let mut rc = udmi.dis.rc_item;
    let state = udmi.dis.item_state;

    let bg = if state & ODS_SELECTED != 0 {
        PRESSED
    } else if state & ODS_HOTLIGHT != 0 {
        MENUBAR_HOT
    } else {
        PANEL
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
        assert_near(lighten(c(0, 0, 0)), TEXT.0); // black -> the text colour
        assert_near(lighten(c(0, 0, 128)), c(128, 128, 255)); // navy -> light blue
        assert_near(lighten(c(0, 128, 0)), c(128, 255, 128)); // green -> light green
        assert_near(lighten(c(255, 255, 255)), c(255, 255, 255)); // already light
        assert_near(lighten(c(224, 224, 224)), c(224, 224, 224));
        assert_near(lighten(c(0x80, 0x80, 0x80)), c(153, 153, 153)); // mid grey -> lifted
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
        assert_eq!(get_u32(&cf, CF_BACK_COLOR), Some(EDITOR.0));
    }

    #[test]
    fn short_char_format_is_left_alone_past_its_end() {
        // A CHARFORMATW (no back colour field) must not be written past its size.
        let mut cf = [0u8; 92];
        put_u32(&mut cf, CF_MASK, CFM_COLOR | CFM_BACKCOLOR);
        put_u32(&mut cf, CF_TEXT_COLOR, c(0, 0, 0));
        darken_char_format(&mut cf);
        assert_eq!(get_u32(&cf, CF_TEXT_COLOR), Some(TEXT.0));
    }
}
