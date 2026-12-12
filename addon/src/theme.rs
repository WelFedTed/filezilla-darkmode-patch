//! The dark-mode theming itself: standard Windows theming APIs applied to the
//! windows of the process this library is loaded into.
//!
//! This is the same mechanism a Windows application uses to opt into dark mode:
//!   - put the process into dark "app mode" (uxtheme);
//!   - give each top-level window a dark title bar (DWM);
//!   - apply the system dark control theme to every window and child control
//!     (`SetWindowTheme` with "DarkMode_Explorer"), then tell them to refresh.
//!
//! FileZilla is built on wxWidgets 3.2, which predates wxWidgets' own Windows
//! dark mode, so it never does any of this for itself.
//!
//! Each window is themed only once (tracked in [`Seen`]); the worker in lib.rs
//! calls [`apply_to_process`] periodically, so windows opened after start-up
//! (dialogs, the Settings window) are picked up without re-theming — and so
//! re-flashing — the ones already done.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{w, BOOL, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetWindowThreadProcessId, SendMessageW,
    WM_THEMECHANGED,
};

// Two spellings of the DWM "dark title bar" attribute: 20 on Windows 10 20H1
// and later, 19 on the first 10 builds that had it. Setting the wrong one is a
// harmless no-op, so we try both.
const DWMWA_USE_IMMERSIVE_DARK_MODE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
const DWMWA_USE_IMMERSIVE_DARK_MODE_PRE20H1: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(19);
// Windows 11: the window outline, title bar and title text colours. Older
// versions reject them, which is harmless.
const DWMWA_BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
const DWMWA_CAPTION_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(35);
const DWMWA_TEXT_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(36);

/// uxtheme's `SetPreferredAppMode` (export ordinal 135, Windows 10 1903+).
type SetPreferredAppModeFn = unsafe extern "system" fn(i32) -> i32;
/// uxtheme's `FlushMenuThemes` (export ordinal 136).
type FlushMenuThemesFn = unsafe extern "system" fn();

// PreferredAppMode::AllowDark: follow the app's choice of dark controls.
const APPMODE_ALLOW_DARK: i32 = 1;

/// The set of windows already themed, keyed by handle.
pub type Seen = HashSet<isize>;

/// Put the whole process into dark app mode. Idempotent; safe to call again.
pub fn enable_app_dark_mode() {
    unsafe {
        let Ok(uxtheme) = LoadLibraryW(w!("uxtheme.dll")) else {
            return;
        };
        // These exports have no public names, only ordinals, which is how every
        // Windows dark-mode implementation reaches them.
        if let Some(p) = GetProcAddress(uxtheme, PCSTR(135 as *const u8)) {
            let set_mode: SetPreferredAppModeFn = std::mem::transmute(p);
            set_mode(APPMODE_ALLOW_DARK);
        }
        if let Some(p) = GetProcAddress(uxtheme, PCSTR(136 as *const u8)) {
            let flush: FlushMenuThemesFn = std::mem::transmute(p);
            flush();
        }
    }
}

/// Apply the dark control theme to one window and ask it to repaint.
/// uxtheme's `AllowDarkModeForWindow` (export ordinal 133): lets a window's
/// own scroll bars follow the dark app mode.
type AllowDarkModeForWindowFn = unsafe extern "system" fn(HWND, BOOL) -> BOOL;

fn allow_dark_for_window(hwnd: HWND) {
    static FN: OnceLock<usize> = OnceLock::new();
    let f = *FN.get_or_init(|| unsafe {
        LoadLibraryW(w!("uxtheme.dll"))
            .ok()
            .and_then(|ux| GetProcAddress(ux, PCSTR(133 as *const u8)))
            .map_or(0, |p| p as usize)
    });
    if f != 0 {
        unsafe {
            let allow: AllowDarkModeForWindowFn = std::mem::transmute(f);
            let _ = allow(hwnd, TRUE);
        }
    }
}

/// A popup menu's own window. Windows draws it from the menu's theme; touching
/// its window theme makes every item that repaints (on hover) come out blank.
fn is_menu_window(hwnd: HWND) -> bool {
    let mut buf = [0u16; 16];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n]) == "#32768"
}

fn theme_one(hwnd: HWND) {
    unsafe {
        allow_dark_for_window(hwnd);
        let _ = SetWindowTheme(hwnd, w!("DarkMode_Explorer"), PCWSTR::null());
        let _ = SendMessageW(hwnd, WM_THEMECHANGED, Some(WPARAM(0)), Some(LPARAM(0)));
    }
}

/// Give a top-level window a dark title bar, coloured like the rest of the
/// window chrome on Windows 11.
fn dark_titlebar(hwnd: HWND) {
    let on: BOOL = TRUE;
    let ptr = &on as *const _ as *const c_void;
    let size = std::mem::size_of::<BOOL>() as u32;
    unsafe {
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, ptr, size).is_err() {
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE_PRE20H1, ptr, size);
        }
        for (attr, color) in [
            (DWMWA_CAPTION_COLOR, crate::palette::PANEL),
            (DWMWA_BORDER_COLOR, crate::palette::BORDER),
            (DWMWA_TEXT_COLOR, crate::palette::TEXT),
        ] {
            let _ = DwmSetWindowAttribute(
                hwnd,
                attr,
                &color as *const _ as *const c_void,
                std::mem::size_of_val(&color) as u32,
            );
        }
    }
}

/// Theme a top-level window and every descendant control not yet seen.
fn theme_tree(hwnd: HWND, seen: &mut Seen) {
    if is_menu_window(hwnd) {
        return;
    }
    let new = seen.insert(hwnd.0 as isize);
    if new {
        dark_titlebar(hwnd);
        theme_one(hwnd);
        crate::chrome::apply(hwnd);
    }
    unsafe {
        let _ = EnumChildWindows(
            Some(hwnd),
            Some(enum_child_proc),
            LPARAM(seen as *mut _ as isize),
        );
        // A dialog may have painted itself (light) before we got to it: paint
        // the whole window again now that it and its controls are dark.
        if new {
            let _ = RedrawWindow(
                Some(hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN,
            );
        }
    }
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let seen = &mut *(lparam.0 as *mut Seen);
    if seen.insert(hwnd.0 as isize) {
        theme_one(hwnd);
        crate::chrome::apply(hwnd);
    }
    TRUE
}

unsafe extern "system" fn enum_top_level_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == GetCurrentProcessId() {
        let seen = &mut *(lparam.0 as *mut Seen);
        theme_tree(hwnd, seen);
    }
    TRUE
}

/// Theme every window this process currently owns that has not been themed yet.
/// `seen` persists across calls so each window is themed exactly once. Cheap to
/// call repeatedly: it only walks window handles and skips the ones already done.
pub fn scan_windows(seen: &mut Seen) {
    unsafe {
        let _ = EnumWindows(Some(enum_top_level_proc), LPARAM(seen as *mut _ as isize));
    }
}
