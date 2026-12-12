//! Opt-in diagnostic log.
//!
//! Set the environment variable `FILEZILLA_DARKMODE_LOG=1` before starting
//! FileZilla and the add-on writes what it sees (windows, theme parts drawn,
//! toolbar buttons) to `%TEMP%\filezilla-darkmode.log`, replacing any previous
//! log. Without the variable nothing is written and logging costs one cached
//! check. Used to find which parts of FileZilla are still light, and why.

use std::fs::File;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var_os("FILEZILLA_DARKMODE_LOG").is_some_and(|v| !v.is_empty() && v != "0")
    })
}

pub fn write(line: &str) {
    static FILE: OnceLock<Mutex<Option<(File, Instant)>>> = OnceLock::new();
    let file = FILE.get_or_init(|| {
        let path = std::env::temp_dir().join("filezilla-darkmode.log");
        Mutex::new(File::create(path).ok().map(|f| (f, Instant::now())))
    });
    if let Ok(mut guard) = file.lock() {
        if let Some((f, start)) = guard.as_mut() {
            let _ = writeln!(f, "{:9.3} {line}", start.elapsed().as_secs_f64());
        }
    }
}

/// Log a formatted line, only when logging is enabled.
macro_rules! dlog {
    ($($arg:tt)*) => {
        if $crate::log::enabled() {
            $crate::log::write(&format!($($arg)*));
        }
    };
}
pub(crate) use dlog;

/// With logging on, record panics, and exceptions raised inside this add-on (with
/// their offset in it, to find the faulting code in a build's symbols). The
/// handler only looks: every exception continues to whatever handles it.
pub fn watch_crashes() {
    use windows::Win32::System::Diagnostics::Debug::AddVectoredExceptionHandler;
    if enabled() {
        std::panic::set_hook(Box::new(|info| write(&format!("PANIC: {info}"))));
        unsafe {
            AddVectoredExceptionHandler(1, Some(on_exception));
        }
    }
}

unsafe extern "system" fn on_exception(
    info: *mut windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS,
) -> i32 {
    use windows::Win32::System::LibraryLoader::{
        GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    };
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    const ACCESS_VIOLATION: i32 = 0xC000_0005_u32 as i32;
    let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) else {
        return EXCEPTION_CONTINUE_SEARCH;
    };
    let addr = rec.ExceptionAddress as usize;
    let ours = watch_crashes as *const () as usize;
    let mut module = windows::Win32::Foundation::HMODULE::default();
    let mut mine = windows::Win32::Foundation::HMODULE::default();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    let _ = GetModuleHandleExW(
        flags,
        windows::core::PCWSTR(addr as *const u16),
        &mut module,
    );
    let _ = GetModuleHandleExW(flags, windows::core::PCWSTR(ours as *const u16), &mut mine);
    if !module.is_invalid() && module == mine {
        let target = if rec.NumberParameters >= 2 {
            rec.ExceptionInformation[1]
        } else {
            0
        };
        let what = if rec.ExceptionCode.0 == ACCESS_VIOLATION {
            format!("ACCESS VIOLATION reading/writing {target:#x}")
        } else {
            format!("EXCEPTION {:#x}", rec.ExceptionCode.0 as u32)
        };
        write(&format!(
            "{what} in add-on at +{:#x}",
            addr - module.0 as usize
        ));
    }
    EXCEPTION_CONTINUE_SEARCH
}
