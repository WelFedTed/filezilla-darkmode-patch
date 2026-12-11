//! The patch receipt: a small JSON file written into the FileZilla folder that
//! records exactly which files the patcher installed. Its presence means
//! "patched"; unpatching removes the listed files and then the receipt, so
//! nothing the patcher did not install is ever touched.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "fz-darkmode-patch.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Receipt {
    /// Version of the patcher that installed the patch.
    pub patcher_version: String,
    /// FileZilla version the patch was installed against.
    pub filezilla_version: Option<String>,
    /// File names (relative to the FileZilla folder) installed by the patcher.
    pub files: Vec<String>,
    /// A FileZilla file the patcher renamed out of the way and must restore on
    /// unpatch (e.g. the original zlib1.dll saved as zlib1_fzdark.dll).
    #[serde(default)]
    pub backups: Vec<Backup>,
}

/// One renamed-aside original file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Backup {
    /// The original file name to restore (e.g. "zlib1.dll").
    pub original: String,
    /// The name it was renamed to (e.g. "zlib1_fzdark.dll").
    pub saved_as: String,
}

pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE_NAME)
}

/// Read the receipt from a FileZilla folder, if the folder is patched.
pub fn read(dir: &Path) -> Option<Receipt> {
    let text = std::fs::read_to_string(path_in(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write(dir: &Path, receipt: &Receipt) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(receipt).expect("receipt serializes");
    std::fs::write(path_in(dir), text)
}

/// A receipt entry must be a bare file name: never a path that could reach
/// outside the FileZilla folder, and never FileZilla's own files.
pub fn is_safe_entry(name: &str) -> bool {
    let p = Path::new(name);
    let bare = p.components().count() == 1 && p.file_name().is_some_and(|f| f == name);
    bare && !name.eq_ignore_ascii_case("filezilla.exe") && !name.eq_ignore_ascii_case(FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_paths_and_host_files() {
        assert!(is_safe_entry("fz-darkmode.dll"));
        assert!(!is_safe_entry("..\\evil.dll"));
        assert!(!is_safe_entry("sub/file.dll"));
        assert!(!is_safe_entry("C:\\Windows\\x.dll"));
        assert!(!is_safe_entry("FileZilla.exe"));
        assert!(!is_safe_entry(FILE_NAME));
    }
}
