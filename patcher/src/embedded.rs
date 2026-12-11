//! The add-on DLLs, embedded into the patcher so it is a single self-contained
//! exe. scripts/build.ps1 stages the real DLLs into `embedded/` before building
//! a release; a plain `cargo build` embeds empty placeholders (build.rs), in
//! which case [`available`] is false and patching reports the add-on missing.

/// The dark-mode code DLL, installed as `filezilla_darkmode.dll`.
pub const FILEZILLA_DARKMODE_DLL: &[u8] = include_bytes!("../embedded/filezilla_darkmode.dll");

/// The zlib proxy, installed as `zlib1.dll` (the original is renamed aside).
pub const ZLIB1_PROXY_DLL: &[u8] = include_bytes!("../embedded/zlib1.dll");

/// Name the proxy replaces, and the name FileZilla's original is renamed to.
pub const PROXY_NAME: &str = "zlib1.dll";
pub const ORIGINAL_BACKUP_NAME: &str = "zlib1_filezilla_darkmode.dll";
pub const CODE_DLL_NAME: &str = "filezilla_darkmode.dll";

/// Whether this build actually carries the add-on (real DLLs, not placeholders).
pub fn available() -> bool {
    !FILEZILLA_DARKMODE_DLL.is_empty() && !ZLIB1_PROXY_DLL.is_empty()
}
