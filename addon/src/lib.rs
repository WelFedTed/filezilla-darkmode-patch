//! FileZilla dark-mode add-on.
//!
//! # How it loads
//!
//! FileZilla has no plugin interface, so the patcher installs a small
//! `zlib1.dll` proxy next to FileZilla (the original is renamed to
//! `zlib1_filezilla_darkmode.dll`). That proxy forwards most zlib calls straight to the
//! renamed original, but routes the checksum entry points (`crc32`, `adler32`)
//! through this DLL. Resolving one of those at start-up makes the loader load
//! this DLL — running [`DllMain`], which starts the theming — and our [`shim`]
//! wrappers then hand the call to the real zlib, so FileZilla behaves exactly as
//! before. The patcher reverses everything by renaming the original back;
//! filezilla.exe itself is never modified.
//!
//! # What it does
//!
//! On load it starts one background thread. Unless the look chosen in the
//! patcher is light (see [`settings`]), that thread applies Windows dark-mode
//! theming to FileZilla's windows (see [`theme`]) and keeps watching for windows
//! opened later, such as dialogs and the Settings window. The colours follow
//! VS Code's Dark 2026 theme (see [`palette`]). Everything it changes is in
//! the memory of the FileZilla process it is loaded into: its own windows, and
//! the import tables of its own modules (see [`syscolor`]).
//!
//! Setting the environment variable `FILEZILLA_DARKMODE_LOG=1` before starting
//! FileZilla writes a diagnostic log to `%TEMP%\\filezilla-darkmode.log`
//! (see [`log`]).

mod chrome;
mod edges;
mod icons;
mod log;
mod palette;
mod settings;
mod shim;
mod syscolor;
mod theme;
mod themehooks;
mod userhooks;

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
    log::watch_crashes();
    log::dlog!(
        "filezilla-darkmode add-on {} loaded",
        env!("CARGO_PKG_VERSION")
    );
    // The look chosen in the patcher. For Light, leave FileZilla exactly as it
    // is: no hooks, no theming. (The zlib calls still pass through, see shim.)
    let (choice, dark) = settings::use_dark();
    if !dark {
        log::dlog!("appearance: {choice:?}, so light: leaving FileZilla as it is");
        return 0;
    }
    log::dlog!("appearance: {choice:?}, so dark");
    // Put the process into dark app mode and redirect the system colors before
    // wxWidgets builds and paints its windows, so they come up dark from the
    // start with little or no flashing.
    theme::enable_app_dark_mode();
    log::dlog!("dark app mode set");
    syscolor::install();
    log::dlog!("system colours installed");
    let mut seen = theme::Seen::new();
    let mut passes: u32 = 0;

    loop {
        // Catch modules (dialog DLLs) loaded since the last pass, then theme any
        // windows opened later; both skip work already done, so this is cheap.
        syscolor::install();
        theme::scan_windows(&mut seen);
        // Repaint over the first few seconds: the main window and its toolbars
        // are built just after start-up, and some wx controls cache their
        // background colour as they are created, so a one-shot repaint can miss
        // them. Re-broadcasting a handful of times catches those, then stops so
        // there is no ongoing flicker.
        if passes < 8 {
            syscolor::refresh_windows();
            passes += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
}
