//! Real zlib wrappers for the handful of symbols the `zlib1.dll` proxy routes
//! through this DLL (instead of straight to the renamed original).
//!
//! Routing a symbol here is what makes FileZilla load this DLL at start-up: the
//! loader, resolving FileZilla's import of e.g. `crc32`, follows the proxy's
//! forwarder to `filezilla_darkmode.crc32`, loads this DLL (running [`crate::DllMain`],
//! which starts the theming), and binds to the wrapper below. The wrapper then
//! calls the real zlib (`zlib1_filezilla_darkmode.dll`, the renamed original) so FileZilla's
//! behaviour is unchanged.
//!
//! These are the two checksum entry points every zlib user calls, so one of
//! them is sure to be imported; both share the same signature.

use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{s, w, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// `uLong fn(uLong, const Bytef*, uInt)` — crc32 and adler32 share this shape.
type ChecksumFn = unsafe extern "C" fn(u32, *const u8, u32) -> u32;

/// Handle to the real zlib (the renamed original), loaded once.
fn real_zlib() -> HMODULE {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    let v = *HANDLE.get_or_init(|| unsafe {
        LoadLibraryW(w!("zlib1_filezilla_darkmode.dll"))
            .map(|h| h.0 as usize)
            .unwrap_or(0)
    });
    HMODULE(v as *mut c_void)
}

/// Resolve a function in the real zlib, or 0 if unavailable.
fn resolve(name: PCSTR) -> usize {
    let h = real_zlib();
    if h.0.is_null() {
        return 0;
    }
    unsafe { GetProcAddress(h, name).map(|f| f as usize).unwrap_or(0) }
}

#[no_mangle]
pub unsafe extern "C" fn crc32(crc: u32, buf: *const u8, len: u32) -> u32 {
    static F: OnceLock<usize> = OnceLock::new();
    let p = *F.get_or_init(|| resolve(s!("crc32")));
    if p == 0 {
        return crc;
    }
    let f: ChecksumFn = std::mem::transmute(p);
    f(crc, buf, len)
}

#[no_mangle]
pub unsafe extern "C" fn adler32(adler: u32, buf: *const u8, len: u32) -> u32 {
    static F: OnceLock<usize> = OnceLock::new();
    let p = *F.get_or_init(|| resolve(s!("adler32")));
    if p == 0 {
        return adler;
    }
    let f: ChecksumFn = std::mem::transmute(p);
    f(adler, buf, len)
}
