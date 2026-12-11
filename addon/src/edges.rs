//! A dark `DrawEdge`.
//!
//! Classic 3D edges (the etched line along the toolbar, the sunken frames of
//! status-bar fields, wxWidgets' classic borders and sashes) are drawn by
//! user32's `DrawEdge`, which picks its light and shadow colours internally,
//! out of reach of the `GetSysColor` hook. [`crate::syscolor`] points the
//! `DrawEdge` imports of the process's modules at [`hook_draw_edge`], which
//! draws the same edges with the dark system colours. Diagonal edges (rare,
//! used by some scroll-bar arrows) go to the real function unchanged.

use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::{s, BOOL};
use windows::Win32::Foundation::{RECT, TRUE};
use windows::Win32::Graphics::Gdi::{FillRect, HDC};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

use crate::syscolor::dark_brush;

pub type DrawEdgeFn = unsafe extern "system" fn(HDC, *mut RECT, u32, u32) -> BOOL;

static REAL_DRAW_EDGE: AtomicUsize = AtomicUsize::new(0);

// Edge types and flags (winuser.h).
const BDR_RAISEDOUTER: u32 = 0x1;
const BDR_SUNKENOUTER: u32 = 0x2;
const BDR_RAISEDINNER: u32 = 0x4;
const BDR_SUNKENINNER: u32 = 0x8;
const BF_LEFT: u32 = 0x1;
const BF_TOP: u32 = 0x2;
const BF_RIGHT: u32 = 0x4;
const BF_BOTTOM: u32 = 0x8;
const BF_DIAGONAL: u32 = 0x10;
const BF_MIDDLE: u32 = 0x800;
const BF_ADJUST: u32 = 0x2000;
const BF_FLAT: u32 = 0x4000;
const BF_MONO: u32 = 0x8000;

// System-colour indices.
const COLOR_BTNFACE: i32 = 15;
const COLOR_BTNSHADOW: i32 = 16;
const COLOR_BTNHIGHLIGHT: i32 = 20;
const COLOR_3DDKSHADOW: i32 = 21;
const COLOR_3DLIGHT: i32 = 22;
const COLOR_WINDOWFRAME: i32 = 6;

/// Resolve the real `DrawEdge` once (for diagonal edges).
pub unsafe fn resolve_real() -> bool {
    if REAL_DRAW_EDGE.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Ok(user32) = GetModuleHandleA(s!("user32.dll")) else {
        return false;
    };
    match GetProcAddress(user32, s!("DrawEdge")) {
        Some(p) => {
            REAL_DRAW_EDGE.store(p as usize, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// Draw one 1-pixel layer on the chosen sides, then shrink `rc` past it.
unsafe fn layer(hdc: HDC, rc: &mut RECT, flags: u32, top_left: i32, bottom_right: i32) {
    let (tl, br) = (dark_brush(top_left), dark_brush(bottom_right));
    if flags & BF_LEFT != 0 {
        FillRect(
            hdc,
            &RECT {
                right: rc.left + 1,
                ..*rc
            },
            tl,
        );
    }
    if flags & BF_TOP != 0 {
        FillRect(
            hdc,
            &RECT {
                bottom: rc.top + 1,
                ..*rc
            },
            tl,
        );
    }
    if flags & BF_RIGHT != 0 {
        FillRect(
            hdc,
            &RECT {
                left: rc.right - 1,
                ..*rc
            },
            br,
        );
    }
    if flags & BF_BOTTOM != 0 {
        FillRect(
            hdc,
            &RECT {
                top: rc.bottom - 1,
                ..*rc
            },
            br,
        );
    }
    if flags & BF_LEFT != 0 {
        rc.left += 1;
    }
    if flags & BF_TOP != 0 {
        rc.top += 1;
    }
    if flags & BF_RIGHT != 0 {
        rc.right -= 1;
    }
    if flags & BF_BOTTOM != 0 {
        rc.bottom -= 1;
    }
}

pub unsafe extern "system" fn hook_draw_edge(
    hdc: HDC,
    qrc: *mut RECT,
    edge: u32,
    flags: u32,
) -> BOOL {
    if qrc.is_null() || flags & BF_DIAGONAL != 0 {
        let real = REAL_DRAW_EDGE.load(Ordering::Relaxed);
        if real == 0 {
            return TRUE;
        }
        let real: DrawEdgeFn = std::mem::transmute(real);
        return real(hdc, qrc, edge, flags);
    }
    let mut rc = *qrc;
    let flat = flags & (BF_FLAT | BF_MONO) != 0;

    // Outer layer, then inner, with Windows' own colour pairing for each kind.
    if edge & (BDR_RAISEDOUTER | BDR_SUNKENOUTER) != 0 {
        let (tl, br) = if flat {
            (COLOR_WINDOWFRAME, COLOR_WINDOWFRAME)
        } else if edge & BDR_RAISEDOUTER != 0 {
            (COLOR_3DLIGHT, COLOR_3DDKSHADOW)
        } else {
            (COLOR_BTNSHADOW, COLOR_BTNHIGHLIGHT)
        };
        layer(hdc, &mut rc, flags, tl, br);
    }
    if edge & (BDR_RAISEDINNER | BDR_SUNKENINNER) != 0 {
        let (tl, br) = if flat {
            (COLOR_BTNFACE, COLOR_BTNFACE)
        } else if edge & BDR_RAISEDINNER != 0 {
            (COLOR_BTNHIGHLIGHT, COLOR_BTNSHADOW)
        } else {
            (COLOR_3DDKSHADOW, COLOR_3DLIGHT)
        };
        layer(hdc, &mut rc, flags, tl, br);
    }
    if flags & BF_MIDDLE != 0 && rc.right > rc.left && rc.bottom > rc.top {
        FillRect(hdc, &rc, dark_brush(COLOR_BTNFACE));
    }
    if flags & BF_ADJUST != 0 {
        *qrc = rc;
    }
    TRUE
}
