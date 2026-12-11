//! Dark Windows *system colors* for FileZilla's wxWidgets chrome.
//!
//! The standard-control theming in [`crate::theme`] darkens list views, trees,
//! edit fields and the title bar, but FileZilla's toolbar, menu bar, status bar,
//! notebook tabs and plain panel backgrounds are painted by wxWidgets itself
//! using the Windows system colors (`GetSysColor`/`GetSysColorBrush`), which
//! stay light.
//!
//! wxWidgets on Windows reads those colors live rather than caching them, so we
//! redirect the lookups: [`install`] walks the import table of every module in
//! our own (host) process and repoints its `GetSysColor`/`GetSysColorBrush`
//! imports at the hooks below. The hooks return dark values for the handful of
//! indices wx paints with and pass everything else straight through to the real
//! functions. [`refresh_windows`] then makes the windows repaint.
//!
//! The same walk also points `DrawEdge` imports at the dark version in
//! [`crate::edges`], for the classic 3D edges user32 colours internally.
//!
//! This only ever rewrites import-table slots in the process this DLL is loaded
//! into, and only for these three drawing calls; it changes nothing on disk and
//! nothing in any other process.

use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{s, BOOL};
use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, RedrawWindow, HBRUSH, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
    RDW_UPDATENOW,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::System::Memory::{VirtualProtect, PAGE_PROTECTION_FLAGS, PAGE_READWRITE};
use windows::Win32::System::ProcessStatus::EnumProcessModules;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, SendMessageW, WM_SYSCOLORCHANGE, WM_THEMECHANGED,
};

const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D;
const IMAGE_ORDINAL_FLAG64: u64 = 0x8000_0000_0000_0000;
/// Offset of the import data-directory's VirtualAddress inside the NT headers
/// (PE32+): signature (4) + file header (20) + optional-header offset of
/// DataDirectory (112) + export entry (8).
const IMPORT_DIR_RVA_OFFSET: isize = 144;

/// Real `GetSysColor` / `GetSysColorBrush`, resolved once from user32.
static REAL_GET_SYS_COLOR: AtomicUsize = AtomicUsize::new(0);
static REAL_GET_SYS_COLOR_BRUSH: AtomicUsize = AtomicUsize::new(0);

type GetSysColorFn = unsafe extern "system" fn(i32) -> u32;
type GetSysColorBrushFn = unsafe extern "system" fn(i32) -> HBRUSH;

/// Build a COLORREF (0x00BBGGRR) from RGB components.
const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// The dark value for a system-color index, or `None` to leave it untouched
/// (so selection highlight, hyperlinks and the desktop keep their real colors).
fn dark_color(index: i32) -> Option<u32> {
    // Indices are the COLOR_* constants from winuser.h.
    Some(match index {
        0 => rgb(0x2b, 0x2b, 0x2b),  // SCROLLBAR
        4 => rgb(0x2b, 0x2b, 0x2b),  // MENU
        5 => rgb(0x1e, 0x1e, 0x1e),  // WINDOW
        6 => rgb(0x10, 0x10, 0x10),  // WINDOWFRAME
        7 => rgb(0xe0, 0xe0, 0xe0),  // MENUTEXT
        8 => rgb(0xe0, 0xe0, 0xe0),  // WINDOWTEXT
        12 => rgb(0x1e, 0x1e, 0x1e), // APPWORKSPACE
        15 => rgb(0x2b, 0x2b, 0x2b), // BTNFACE / 3DFACE
        16 => rgb(0x20, 0x20, 0x20), // BTNSHADOW
        17 => rgb(0x8c, 0x8c, 0x8c), // GRAYTEXT
        18 => rgb(0xe0, 0xe0, 0xe0), // BTNTEXT
        20 => rgb(0x3a, 0x3a, 0x3a), // BTNHIGHLIGHT / 3DHIGHLIGHT
        21 => rgb(0x15, 0x15, 0x15), // 3DDKSHADOW
        22 => rgb(0x35, 0x35, 0x35), // 3DLIGHT
        23 => rgb(0xe0, 0xe0, 0xe0), // INFOTEXT (tooltip)
        24 => rgb(0x2b, 0x2b, 0x2b), // INFOBK (tooltip)
        27 => rgb(0x2b, 0x2b, 0x2b), // MENUBAR
        _ => return None,
    })
}

/// Cached solid brushes for the overridden colors, created on first use. The
/// returned brushes live for the process's lifetime; callers of
/// GetSysColorBrush never delete system brushes, so sharing them is safe.
fn brush_cache() -> &'static Mutex<HashMap<i32, isize>> {
    static CACHE: OnceLock<Mutex<HashMap<i32, isize>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn hook_get_sys_color(index: i32) -> u32 {
    if let Some(c) = dark_color(index) {
        return c;
    }
    let real: GetSysColorFn = std::mem::transmute(REAL_GET_SYS_COLOR.load(Ordering::Relaxed));
    real(index)
}

/// The brush for a system-colour index as the hooked process sees it: dark for
/// the overridden indices, the real system brush otherwise.
pub(crate) unsafe fn dark_brush(index: i32) -> HBRUSH {
    hook_get_sys_color_brush(index)
}

unsafe extern "system" fn hook_get_sys_color_brush(index: i32) -> HBRUSH {
    if let Some(c) = dark_color(index) {
        if let Ok(mut cache) = brush_cache().lock() {
            let h = *cache.entry(index).or_insert_with(|| {
                CreateSolidBrush(windows::Win32::Foundation::COLORREF(c)).0 as isize
            });
            return HBRUSH(h as *mut c_void);
        }
    }
    let real: GetSysColorBrushFn =
        std::mem::transmute(REAL_GET_SYS_COLOR_BRUSH.load(Ordering::Relaxed));
    real(index)
}

/// Resolve the real functions once. Returns false if user32 is somehow missing.
unsafe fn resolve_reals() -> bool {
    if REAL_GET_SYS_COLOR.load(Ordering::Relaxed) != 0 {
        return true;
    }
    let Ok(user32) = GetModuleHandleA(s!("user32.dll")) else {
        return false;
    };
    let (Some(gsc), Some(gscb)) = (
        GetProcAddress(user32, s!("GetSysColor")),
        GetProcAddress(user32, s!("GetSysColorBrush")),
    ) else {
        return false;
    };
    REAL_GET_SYS_COLOR.store(gsc as usize, Ordering::Relaxed);
    REAL_GET_SYS_COLOR_BRUSH.store(gscb as usize, Ordering::Relaxed);
    // DrawEdge is optional: without it, edges simply stay as they are.
    let _ = crate::edges::resolve_real();
    true
}

unsafe fn read<T: Copy>(p: *const u8) -> T {
    (p as *const T).read_unaligned()
}

/// Overwrite one IAT slot (pointer-sized) with `value`, making it writable
/// first and restoring the original protection after.
unsafe fn write_slot(slot: *mut usize, value: usize) {
    if *slot == value {
        return;
    }
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if VirtualProtect(
        slot as *const c_void,
        std::mem::size_of::<usize>(),
        PAGE_READWRITE,
        &mut old,
    )
    .is_ok()
    {
        *slot = value;
        let mut tmp = PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtect(
            slot as *const c_void,
            std::mem::size_of::<usize>(),
            old,
            &mut tmp,
        );
    }
}

/// Patch GetSysColor / GetSysColorBrush / DrawEdge imports in one loaded module.
unsafe fn patch_module(base: *const u8) {
    if read::<u16>(base) != IMAGE_DOS_SIGNATURE {
        return;
    }
    let e_lfanew = read::<i32>(base.offset(0x3c)) as isize;
    let nt = base.offset(e_lfanew);
    let import_rva = read::<u32>(nt.offset(IMPORT_DIR_RVA_OFFSET)) as isize;
    if import_rva == 0 {
        return;
    }

    let gsc = hook_get_sys_color as GetSysColorFn as usize;
    let gscb = hook_get_sys_color_brush as GetSysColorBrushFn as usize;
    let edge = crate::edges::hook_draw_edge as crate::edges::DrawEdgeFn as usize;

    let mut desc = base.offset(import_rva);
    loop {
        let original_first_thunk = read::<u32>(desc) as isize;
        let first_thunk = read::<u32>(desc.offset(16)) as isize;
        if original_first_thunk == 0 && first_thunk == 0 {
            break; // null terminator
        }
        // Names come from the INT when present, else the IAT itself.
        let names_rva = if original_first_thunk != 0 {
            original_first_thunk
        } else {
            first_thunk
        };
        let mut i: isize = 0;
        loop {
            let thunk = read::<u64>(base.offset(names_rva + i * 8));
            if thunk == 0 {
                break;
            }
            if thunk & IMAGE_ORDINAL_FLAG64 == 0 {
                // Imported by name: IMAGE_IMPORT_BY_NAME = { hint:u16, name:cstr }.
                let name_ptr = base.offset(thunk as isize + 2) as *const i8;
                if let Ok(name) = CStr::from_ptr(name_ptr).to_str() {
                    let repl = match name {
                        "GetSysColor" => Some(gsc),
                        "GetSysColorBrush" => Some(gscb),
                        "DrawEdge" => Some(edge),
                        _ => None,
                    };
                    if let Some(repl) = repl {
                        let slot = base.offset(first_thunk + i * 8) as *mut usize;
                        write_slot(slot, repl);
                    }
                }
            }
            i += 1;
        }
        desc = desc.offset(20); // sizeof(IMAGE_IMPORT_DESCRIPTOR)
    }
}

/// Install the dark system colors across every currently loaded module.
/// Idempotent: slots already pointing at our hooks are left alone, so this is
/// cheap to call repeatedly as new modules (dialog DLLs) load.
pub fn install() {
    unsafe {
        if !resolve_reals() {
            return;
        }
        let process = GetCurrentProcess();
        // Query the module count, then read them all.
        let mut needed = 0u32;
        if EnumProcessModules(process, std::ptr::null_mut(), 0, &mut needed).is_err() || needed == 0
        {
            return;
        }
        let count = needed as usize / std::mem::size_of::<HMODULE>();
        let mut modules = vec![HMODULE::default(); count];
        let cb = (modules.len() * std::mem::size_of::<HMODULE>()) as u32;
        if EnumProcessModules(process, modules.as_mut_ptr(), cb, &mut needed).is_err() {
            return;
        }
        for m in modules {
            if !m.0.is_null() {
                patch_module(m.0 as *const u8);
            }
        }
    }
}

/// Make the host's windows repaint so the new system colors take effect.
pub fn refresh_windows() {
    unsafe {
        let _ = EnumWindows(Some(refresh_proc), LPARAM(0));
    }
}

unsafe extern "system" fn refresh_proc(hwnd: HWND, _lparam: LPARAM) -> BOOL {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == windows::Win32::System::Threading::GetCurrentProcessId() {
        SendMessageW(hwnd, WM_SYSCOLORCHANGE, Some(WPARAM(0)), Some(LPARAM(0)));
        SendMessageW(hwnd, WM_THEMECHANGED, Some(WPARAM(0)), Some(LPARAM(0)));
        let _ = RedrawWindow(
            Some(hwnd),
            None,
            None,
            RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
        );
    }
    TRUE
}
