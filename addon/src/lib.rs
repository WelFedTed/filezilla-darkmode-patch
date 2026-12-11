//! FileZilla dark-mode add-on.
//!
//! # How it loads
//!
//! FileZilla has no plugin interface, so the patcher installs a small
//! `zlib1.dll` proxy next to FileZilla (the original is renamed to
//! `zlib1_fzdark.dll`). That proxy forwards most zlib calls straight to the
//! renamed original, but routes the checksum entry points (`crc32`, `adler32`)
//! through this DLL. Resolving one of those at start-up makes the loader load
//! this DLL — running [`DllMain`], which starts the theming — and our [`shim`]
//! wrappers then hand the call to the real zlib, so FileZilla behaves exactly as
//! before. The patcher reverses everything by renaming the original back;
//! filezilla.exe itself is never modified.
//!
//! # What it does
//!
//! On load it starts one background thread that applies Windows dark-mode
//! theming to FileZilla's windows (see [`theme`]) and keeps watching for windows
//! opened later, such as dialogs and the Settings window. It only calls
//! documented Windows theming APIs on the host process's own windows.

mod shim;
mod theme;

use std::ffi::c_void;
use windows::core::BOOL;
use windows::Win32::Foundation::{HMODULE, TRUE};
use windows::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
use windows::Win32::System::Threading::{CreateThread, THREAD_CREATION_FLAGS};

const DLL_PROCESS_ATTACH: u32 = 1;

/// Entry point called by Windows when the library is loaded or unloaded.
///
/// # Safety
/// Called by the Windows loader with the loader lock held, so the only work
/// done here is starting a thread (allowed) that does the real work once the
/// lock is released.
#[no_mangle]
pub unsafe extern "system" fn DllMain(
    module: HMODULE,
    reason: u32,
    _reserved: *mut c_void,
) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        // We do not care about per-thread attach/detach callbacks.
        let _ = DisableThreadLibraryCalls(module);
        let _ = CreateThread(None, 0, Some(worker), None, THREAD_CREATION_FLAGS(0), None);
    }
    TRUE
}

/// Applies theming, then rescans periodically so late-created windows are
/// themed too. Runs for the life of the process.
unsafe extern "system" fn worker(_param: *mut c_void) -> u32 {
    // Put the process into dark app mode once; rescanning only walks windows.
    theme::enable_app_dark_mode();
    let mut seen = theme::Seen::new();

    loop {
        theme::scan_windows(&mut seen);
        // Rescan a few times a second so windows opened later are themed
        // promptly; each scan skips windows already done, so this is cheap.
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}
