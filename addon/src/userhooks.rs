//! Hooks for two user32 calls that FileZilla's own modules (wxWidgets) make,
//! patched in their import tables by [`crate::syscolor`]:
//!   - `RegisterClassW` / `RegisterClassExW`: wxWidgets registers its window
//!     classes with the light system button-face colour as their background
//!     brush, which Windows resolves internally (our GetSysColorBrush hook never
//!     sees it). We swap in the dark brush at registration, so every wx panel
//!     and dialog is dark from its very first paint.
//!   - `SendMessageW`: wxWidgets hands its toolbar the icons as one strip bitmap
//!     (`TB_ADDBITMAP`, `TB_REPLACEBITMAP`), and the toolbar draws from its own
//!     copy of that bitmap. We recolour the strip just before it is handed over
//!     (see [`crate::icons`]), so the toolbar never has a colour copy to show.
//!
//! Every other call passes straight through to the real function.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::s;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::UI::WindowsAndMessaging::{WNDCLASSEXW, WNDCLASSW};

use crate::icons;
use crate::syscolor::{dark_brush, dark_color};

static REAL_REGISTER: AtomicUsize = AtomicUsize::new(0);
static REAL_REGISTER_EX: AtomicUsize = AtomicUsize::new(0);
static REAL_SEND: AtomicUsize = AtomicUsize::new(0);

type RegisterFn = unsafe extern "system" fn(*const WNDCLASSW) -> u16;
type RegisterExFn = unsafe extern "system" fn(*const WNDCLASSEXW) -> u16;
type SendFn = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// Resolve the real functions once. Hooks are only installed for the ones found.
pub unsafe fn resolve_reals() {
    if REAL_SEND.load(Ordering::Relaxed) != 0 {
        return;
    }
    let Ok(user32) = GetModuleHandleA(s!("user32.dll")) else {
        return;
    };
    let set = |slot: &AtomicUsize, p: Option<unsafe extern "system" fn() -> isize>| {
        if let Some(p) = p {
            slot.store(p as usize, Ordering::Relaxed);
        }
    };
    set(&REAL_REGISTER, GetProcAddress(user32, s!("RegisterClassW")));
    set(
        &REAL_REGISTER_EX,
        GetProcAddress(user32, s!("RegisterClassExW")),
    );
    set(&REAL_SEND, GetProcAddress(user32, s!("SendMessageW")));
}

/// The hook for one of these imports, in FileZilla's own modules.
pub fn replacement(name: &str) -> Option<usize> {
    let (real, hook) = match name {
        "RegisterClassW" => (&REAL_REGISTER, hook_register as RegisterFn as usize),
        "RegisterClassExW" => (&REAL_REGISTER_EX, hook_register_ex as RegisterExFn as usize),
        "SendMessageW" => (&REAL_SEND, hook_send as SendFn as usize),
        _ => return None,
    };
    (real.load(Ordering::Relaxed) != 0).then_some(hook)
}

/// A class background given as a system colour (`COLOR_xxx + 1`, the Windows
/// convention) becomes our dark brush for that colour; anything else is kept.
fn dark_class_brush(brush: HBRUSH) -> HBRUSH {
    let v = brush.0 as isize;
    if (1..=31).contains(&v) && dark_color(v as i32 - 1).is_some() {
        unsafe { dark_brush(v as i32 - 1) }
    } else {
        brush
    }
}

unsafe extern "system" fn hook_register(wc: *const WNDCLASSW) -> u16 {
    let real: RegisterFn = std::mem::transmute(REAL_REGISTER.load(Ordering::Relaxed));
    let Some(given) = wc.as_ref() else {
        return real(wc);
    };
    let mut copy = *given;
    copy.hbrBackground = dark_class_brush(copy.hbrBackground);
    real(&copy)
}

unsafe extern "system" fn hook_register_ex(wc: *const WNDCLASSEXW) -> u16 {
    let real: RegisterExFn = std::mem::transmute(REAL_REGISTER_EX.load(Ordering::Relaxed));
    let Some(given) = wc.as_ref() else {
        return real(wc);
    };
    let mut copy = *given;
    copy.hbrBackground = dark_class_brush(copy.hbrBackground);
    real(&copy)
}

unsafe extern "system" fn hook_send(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let real: SendFn = std::mem::transmute(REAL_SEND.load(Ordering::Relaxed));
    if !icons::is_toolbar_image_message(msg) || !icons::is_toolbar(hwnd) {
        return real(hwnd, msg, wparam, lparam);
    }
    icons::before_toolbar_message(hwnd, msg, lparam);
    let result = real(hwnd, msg, wparam, lparam);
    icons::recolor_toolbar(hwnd);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    #[test]
    fn only_system_colour_class_brushes_are_replaced() {
        // COLOR_BTNFACE + 1 is darkened; a real brush handle and "no brush" stay.
        let face = HBRUSH((15 + 1) as *mut c_void);
        assert_ne!(dark_class_brush(face).0, face.0);
        let none = HBRUSH(std::ptr::null_mut());
        assert_eq!(dark_class_brush(none).0, none.0);
        let real = HBRUSH(0x1234_5678 as *mut c_void);
        assert_eq!(dark_class_brush(real).0, real.0);
        // COLOR_DESKTOP (1) is not one we change.
        let desktop = HBRUSH((1 + 1) as *mut c_void);
        assert_eq!(dark_class_brush(desktop).0, desktop.0);
    }
}
