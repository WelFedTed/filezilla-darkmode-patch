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
//! [`crate::edges`], for the classic 3D edges user32 colours internally, and
//! (in FileZilla's own modules and the common controls only) the theme-API
//! imports at [`crate::themehooks`]. In FileZilla's own modules it also
//! points class registration and `SendMessageW` at [`crate::userhooks`].
//!
//! This only ever rewrites import-table slots in the process this DLL is loaded
//! into, and only for these drawing calls; it changes nothing on disk and
//! nothing in any other process.

use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::core::{s, BOOL, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, RedrawWindow, HBRUSH, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE,
    RDW_UPDATENOW,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleA, GetModuleHandleExW, GetProcAddress,
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
};
use windows::Win32::System::Memory::{
    VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_IMAGE, PAGE_EXECUTE,
    PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_PROTECTION_FLAGS,
    PAGE_READWRITE,
};
use windows::Win32::System::ProcessStatus::EnumProcessModules;
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, SendMessageW, WM_SYSCOLORCHANGE, WM_THEMECHANGED,
};

const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D;
const IMAGE_ORDINAL_FLAG64: u64 = 0x8000_0000_0000_0000;
const IMAGE_NT_SIGNATURE: u32 = 0x0000_4550; // "PE\0\0"
const IMAGE_NT_OPTIONAL_HDR64_MAGIC: u16 = 0x20b;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_FILE_MACHINE_ARM64: u16 = 0xaa64;
/// Offset of the .NET runtime (COM descriptor) data-directory entry inside the
/// NT headers (PE32+): DataDirectory (24 + 112) + entry 14 (8 bytes each).
/// Managed images are skipped: Windows gives the 32-bit-format ones a 64-bit
/// header in a 64-bit process but leaves their 4-byte import entries as they
/// are, and they never import the drawing calls we hook anyway.
const CLR_DIR_RVA_OFFSET: isize = 24 + 112 + 14 * 8;
/// Offset of SizeOfImage inside the NT headers (PE32+): signature (4) + file
/// header (20) + its offset in the optional header (56).
const SIZE_OF_IMAGE_OFFSET: isize = 80;
/// Offset of the import data-directory's VirtualAddress inside the NT headers
/// (PE32+): signature (4) + file header (20) + optional-header offset of
/// DataDirectory (112) + export entry (8).
const IMPORT_DIR_RVA_OFFSET: isize = 144;
/// The same for the delay-load import directory (data-directory entry 13).
const DELAY_IMPORT_DIR_RVA_OFFSET: isize = 24 + 112 + 13 * 8;

/// Real `GetSysColor` / `GetSysColorBrush`, resolved once from user32.
static REAL_GET_SYS_COLOR: AtomicUsize = AtomicUsize::new(0);
static REAL_GET_SYS_COLOR_BRUSH: AtomicUsize = AtomicUsize::new(0);

type GetSysColorFn = unsafe extern "system" fn(i32) -> u32;
type GetSysColorBrushFn = unsafe extern "system" fn(i32) -> HBRUSH;

/// The dark value for a system-color index, or `None` to leave it untouched
/// (the desktop, captions and the like keep their real colors). Colours are
/// from [`crate::palette`]; the 3D shades are chosen so classic edges come out
/// as flat one-pixel outlines, as in VS Code.
pub(crate) fn dark_color(index: i32) -> Option<u32> {
    use crate::palette::*;
    // Indices are the COLOR_* constants from winuser.h.
    Some(
        match index {
            0 => PANEL,           // SCROLLBAR
            4 => MENU,            // MENU
            5 => EDITOR,          // WINDOW
            6 => BORDER,          // WINDOWFRAME
            7 => TEXT,            // MENUTEXT
            8 => TEXT,            // WINDOWTEXT
            10 | 11 => PANEL,     // ACTIVEBORDER, INACTIVEBORDER
            12 => EDITOR,         // APPWORKSPACE
            13 => SELECTION,      // HIGHLIGHT
            14 => TEXT_BRIGHT,    // HIGHLIGHTTEXT
            15 => PANEL,          // BTNFACE / 3DFACE
            16 => BORDER,         // BTNSHADOW
            17 => TEXT_DISABLED,  // GRAYTEXT
            18 => TEXT,           // BTNTEXT
            20 => BORDER,         // BTNHIGHLIGHT / 3DHIGHLIGHT
            21 => PANEL,          // 3DDKSHADOW
            22 => PANEL,          // 3DLIGHT
            23 => TEXT,           // INFOTEXT (tooltip)
            24 => MENU,           // INFOBK (tooltip)
            26 => LINK,           // HOTLIGHT (hyperlinks)
            29 => MENU_SELECTION, // MENUHILIGHT
            30 => PANEL,          // MENUBAR
            _ => return None,
        }
        .0,
    )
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
    // DrawEdge and the theme functions are optional: without them, those
    // parts simply stay as they are.
    let _ = crate::edges::resolve_real();
    let _ = crate::themehooks::resolve_reals();
    crate::userhooks::resolve_reals();
    true
}

unsafe fn read<T: Copy>(p: *const u8) -> T {
    (p as *const T).read_unaligned()
}

/// Overwrite one IAT slot (pointer-sized) with `value`, making it writable
/// first and restoring the original protection after. Returns true if it
/// changed. A page that is also executable stays executable while it is
/// written: in some images the import table shares a page with code that
/// other threads may be running.
unsafe fn write_slot(slot: *mut usize, value: usize) -> bool {
    if *slot == value {
        return false;
    }
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    if VirtualQuery(
        Some(slot as *const c_void),
        &mut mbi,
        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
    ) == 0
    {
        return false;
    }
    let executable = mbi.Protect.0
        & (PAGE_EXECUTE.0
            | PAGE_EXECUTE_READ.0
            | PAGE_EXECUTE_READWRITE.0
            | PAGE_EXECUTE_WRITECOPY.0)
        != 0;
    let writable = if executable {
        PAGE_EXECUTE_READWRITE
    } else {
        PAGE_READWRITE
    };
    let mut old = PAGE_PROTECTION_FLAGS(0);
    if VirtualProtect(
        slot as *const c_void,
        std::mem::size_of::<usize>(),
        writable,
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
        return true;
    }
    false
}

/// Which hooks a module gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Scope {
    /// FileZilla and its own libraries (wxWidgets): every hook.
    App,
    /// The Windows common controls: the colour, edge and theme-drawing hooks,
    /// but not the theme colour lookups, which they already get right in dark
    /// mode.
    CommonControls,
    /// Any other Windows library (shell, file dialogs, ...): only the system
    /// colour and edge hooks, as before.
    System,
    /// uxtheme itself and this add-on: left alone.
    Skip,
}

/// This add-on's own module, whatever its file is called.
fn own_module() -> HMODULE {
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    let mut module = HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let here = own_module as *const () as *const u16;
    unsafe {
        let _ = GetModuleHandleExW(flags, windows::core::PCWSTR(here), &mut module);
    }
    module
}

/// Classify a loaded module by its file path.
unsafe fn scope_of(module: HMODULE, windows_dir: &str) -> (Scope, String) {
    let mut buf = [0u16; 520];
    let n = GetModuleFileNameW(Some(module), &mut buf) as usize;
    let path = String::from_utf16_lossy(&buf[..n]).to_ascii_lowercase();
    let file = path.rsplit('\\').next().unwrap_or("").to_string();
    let scope = if file == "uxtheme.dll" || module == own_module() {
        Scope::Skip
    } else if file == "comctl32.dll" {
        Scope::CommonControls
    } else if !windows_dir.is_empty() && path.starts_with(windows_dir) {
        Scope::System
    } else {
        Scope::App
    };
    (scope, file)
}

/// The hook to put in place of one imported function, if any, for a module of
/// the given scope.
fn replacement(name: &str, scope: Scope) -> Option<usize> {
    match name {
        "GetSysColor" => Some(hook_get_sys_color as GetSysColorFn as usize),
        "GetSysColorBrush" => Some(hook_get_sys_color_brush as GetSysColorBrushFn as usize),
        "DrawEdge" => Some(crate::edges::hook_draw_edge as crate::edges::DrawEdgeFn as usize),
        _ => match scope {
            Scope::App => crate::userhooks::replacement(name)
                .or_else(|| crate::themehooks::replacement(name, true)),
            Scope::CommonControls => crate::themehooks::replacement(name, false),
            Scope::System | Scope::Skip => None,
        },
    }
}

/// Whether `base` starts a region Windows mapped as an executable image.
unsafe fn is_loaded_image(base: *const u8) -> bool {
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let n = VirtualQuery(
        Some(base as *const c_void),
        &mut mbi,
        std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
    );
    n != 0 && mbi.Type == MEM_IMAGE && mbi.AllocationBase as *const u8 == base
}

/// Patch the hooked imports in one loaded module.
unsafe fn patch_module(base: *const u8, scope: Scope, file: &str) {
    if scope == Scope::Skip {
        return;
    }
    if crate::log::enabled() {
        static LOGGED: OnceLock<Mutex<std::collections::HashSet<usize>>> = OnceLock::new();
        let logged = LOGGED.get_or_init(Default::default);
        if logged.lock().unwrap().insert(base as usize) {
            crate::log::dlog!("module {file} at {:#x}: {scope:?}", base as usize);
        }
    }
    // Only well-formed native 64-bit (PE32+) images that Windows loaded as
    // images, and never read outside one. A process can also list .NET
    // assemblies (see CLR_DIR_RVA_OFFSET) and files that are merely mapped.
    if !is_loaded_image(base) || read::<u16>(base) != IMAGE_DOS_SIGNATURE {
        return;
    }
    let e_lfanew = read::<i32>(base.offset(0x3c)) as isize;
    if !(0x40..0x1000).contains(&e_lfanew) {
        return;
    }
    let nt = base.offset(e_lfanew);
    let machine = read::<u16>(nt.offset(4));
    if read::<u32>(nt) != IMAGE_NT_SIGNATURE
        || read::<u16>(nt.offset(24)) != IMAGE_NT_OPTIONAL_HDR64_MAGIC
        || !(machine == IMAGE_FILE_MACHINE_AMD64 || machine == IMAGE_FILE_MACHINE_ARM64)
        || read::<u32>(nt.offset(CLR_DIR_RVA_OFFSET)) != 0
    {
        return;
    }
    let size = read::<u32>(nt.offset(SIZE_OF_IMAGE_OFFSET)) as isize;
    let image = Image { base, size };

    // Ordinary imports: IMAGE_IMPORT_DESCRIPTOR { OriginalFirstThunk (INT),
    // ..., FirstThunk (IAT) at 16 }, 20 bytes each, ending with a zero one.
    let mut desc = read::<u32>(nt.offset(IMPORT_DIR_RVA_OFFSET)) as isize;
    while image.inside(desc, 20) {
        let int = read::<u32>(base.offset(desc)) as isize;
        let iat = read::<u32>(base.offset(desc + 16)) as isize;
        if int == 0 && iat == 0 {
            break;
        }
        // Names come from the INT when present, else the IAT itself.
        image.patch_thunks(if int != 0 { int } else { iat }, iat, scope, file);
        desc += 20;
    }

    // Delay-load imports (the common controls take uxtheme this way):
    // ImgDelayDescr { Attributes, DllName, Hmod, IAT at 12, INT at 16, ... },
    // 32 bytes each, RVA-based when bit 0 of Attributes is set. Patching a
    // slot that has not been resolved yet simply means it never needs to be.
    let mut desc = read::<u32>(nt.offset(DELAY_IMPORT_DIR_RVA_OFFSET)) as isize;
    while image.inside(desc, 32) {
        let attrs = read::<u32>(base.offset(desc));
        let name = read::<u32>(base.offset(desc + 4));
        if name == 0 || attrs & 1 == 0 {
            break;
        }
        let iat = read::<u32>(base.offset(desc + 12)) as isize;
        let int = read::<u32>(base.offset(desc + 16)) as isize;
        image.patch_thunks(int, iat, scope, file);
        desc += 32;
    }
}

/// A loaded image and its size, for bounds-checked reads.
struct Image {
    base: *const u8,
    size: isize,
}

impl Image {
    /// Whether `len` bytes at `rva` lie inside the image.
    fn inside(&self, rva: isize, len: isize) -> bool {
        rva > 0 && rva + len <= self.size
    }

    /// Walk one import name table (64-bit thunks) and its address table side
    /// by side, pointing the slots of the functions we hook at our hooks.
    unsafe fn patch_thunks(&self, names: isize, slots: isize, scope: Scope, file: &str) {
        let mut i: isize = 0;
        while self.inside(names + i * 8, 8) && self.inside(slots + i * 8, 8) {
            let thunk = read::<u64>(self.base.offset(names + i * 8));
            if thunk == 0 {
                break;
            }
            if thunk & IMAGE_ORDINAL_FLAG64 == 0 && self.inside(thunk as isize, 3) {
                // Imported by name: IMAGE_IMPORT_BY_NAME = { hint:u16, name:cstr }.
                let name_ptr = self.base.offset(thunk as isize + 2) as *const i8;
                if let Ok(name) = CStr::from_ptr(name_ptr).to_str() {
                    if let Some(repl) = replacement(name, scope) {
                        let slot = self.base.offset(slots + i * 8) as *mut usize;
                        let original = *slot;
                        if original != repl && !crate::userhooks::accept_original(name, original) {
                            crate::log::dlog!("left {name} in {file}: bound elsewhere");
                        } else if write_slot(slot, repl) {
                            crate::log::dlog!("hooked {name} in {file}");
                        }
                    }
                }
            }
            i += 1;
        }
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
        let mut dir = [0u16; 260];
        let n = GetWindowsDirectoryW(Some(&mut dir)) as usize;
        let mut windows_dir =
            String::from_utf16_lossy(&dir[..n.min(dir.len())]).to_ascii_lowercase();
        if !windows_dir.is_empty() && !windows_dir.ends_with('\\') {
            windows_dir.push('\\');
        }
        for m in modules {
            if m.0.is_null() {
                continue;
            }
            // The list is only a snapshot: another thread may unload a DLL
            // (a file dialog's shell extension, say) while it is read. Hold it
            // loaded meanwhile, and skip any that is already gone.
            let mut pinned = HMODULE::default();
            if GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                PCWSTR(m.0 as *const u16),
                &mut pinned,
            )
            .is_err()
                || pinned != m
            {
                if !pinned.is_invalid() {
                    let _ = FreeLibrary(pinned);
                }
                continue;
            }
            let (scope, file) = scope_of(m, &windows_dir);
            patch_module(m.0 as *const u8, scope, &file);
            let _ = FreeLibrary(pinned);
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
