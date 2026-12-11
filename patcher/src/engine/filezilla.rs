//! Locating an installed FileZilla and reading its version.

use std::path::{Path, PathBuf};

/// A located FileZilla installation.
#[derive(Debug, Clone)]
pub struct Install {
    /// The program directory containing `filezilla.exe`.
    pub dir: PathBuf,
    /// Full path to `filezilla.exe`.
    pub exe: PathBuf,
    /// Version string such as "3.72.1", if it could be read.
    pub version: Option<String>,
}

impl Install {
    /// Build an `Install` from a program directory, if it contains filezilla.exe.
    pub fn from_dir(dir: impl AsRef<Path>) -> Option<Install> {
        let dir = dir.as_ref().to_path_buf();
        let exe = dir.join("filezilla.exe");
        if exe.is_file() {
            let version = read_file_version(&exe);
            Some(Install { dir, exe, version })
        } else {
            None
        }
    }
}

/// Find an installed FileZilla, trying the registry first, then common
/// default locations. Returns the first match.
pub fn find_install() -> Option<Install> {
    for dir in candidate_dirs() {
        if let Some(install) = Install::from_dir(&dir) {
            return Some(install);
        }
    }
    None
}

/// Default install directories to probe, after the registry.
fn default_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Ok(base) = std::env::var(var) {
            dirs.push(PathBuf::from(base).join("FileZilla FTP Client"));
        }
    }
    dirs
}

/// Candidate directories: registry install locations first, then defaults,
/// de-duplicated (case-insensitively, as Windows paths are) in that order.
fn candidate_dirs() -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    registry::install_locations()
        .into_iter()
        .chain(default_dirs())
        .filter(|d| seen.insert(d.to_string_lossy().to_lowercase()))
        .collect()
}

/// Read the file version (e.g. "3.72.1") from a Windows version resource.
pub fn read_file_version(path: &Path) -> Option<String> {
    windows_ver::read(path)
}

// --- Windows version-resource reading -------------------------------------

#[cfg(windows)]
mod windows_ver {
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };

    fn wide(s: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        s.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub fn read(path: &Path) -> Option<String> {
        let wpath = wide(path);
        unsafe {
            let size = GetFileVersionInfoSizeW(PCWSTR(wpath.as_ptr()), None);
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            GetFileVersionInfoW(
                PCWSTR(wpath.as_ptr()),
                None,
                size,
                buf.as_mut_ptr() as *mut _,
            )
            .ok()?;

            let mut value: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut len: u32 = 0;
            let root: Vec<u16> = "\\\0".encode_utf16().collect();
            let ok = VerQueryValueW(
                buf.as_ptr() as *const _,
                PCWSTR(root.as_ptr()),
                &mut value,
                &mut len,
            );
            if !ok.as_bool()
                || value.is_null()
                || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
            {
                return None;
            }
            let info = &*(value as *const VS_FIXEDFILEINFO);
            let ms = info.dwFileVersionMS;
            let ls = info.dwFileVersionLS;
            let major = ms >> 16;
            let minor = ms & 0xFFFF;
            let patch = ls >> 16;
            // FileZilla uses three-part versions (e.g. 3.72.1); the fourth
            // field is always 0, so we drop it.
            Some(format!("{major}.{minor}.{patch}"))
        }
    }
}

#[cfg(not(windows))]
mod windows_ver {
    use std::path::Path;
    pub fn read(_path: &Path) -> Option<String> {
        None
    }
}

// --- Registry lookup of install locations ---------------------------------

#[cfg(windows)]
mod registry {
    use std::path::PathBuf;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_SAM_FLAGS, RRF_RT_REG_SZ,
    };

    const SUBKEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\FileZilla Client";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Read InstallLocation from every applicable registry view.
    pub fn install_locations() -> Vec<PathBuf> {
        let mut out = Vec::new();
        let roots = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER];
        let views = [KEY_WOW64_64KEY, KEY_WOW64_32KEY];
        for root in roots {
            for view in views {
                if let Some(loc) = read_install_location(root, view) {
                    let p = PathBuf::from(loc.trim_end_matches(['\\', '/']));
                    if !p.as_os_str().is_empty() {
                        out.push(p);
                    }
                }
            }
        }
        out
    }

    fn read_install_location(root: HKEY, view: REG_SAM_FLAGS) -> Option<String> {
        unsafe {
            let subkey = wide(SUBKEY);
            let mut hkey = HKEY::default();
            let status = RegOpenKeyExW(
                root,
                PCWSTR(subkey.as_ptr()),
                Some(0),
                KEY_READ | view,
                &mut hkey,
            );
            if status != ERROR_SUCCESS {
                return None;
            }
            let value = read_sz(hkey, "InstallLocation");
            let _ = RegCloseKey(hkey);
            value
        }
    }

    unsafe fn read_sz(hkey: HKEY, name: &str) -> Option<String> {
        let wname = wide(name);
        let mut size: u32 = 0;
        // First call: get required size in bytes.
        let status = RegGetValueW(
            hkey,
            PCWSTR::null(),
            PCWSTR(wname.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize) / 2 + 1];
        let mut size2 = (buf.len() * 2) as u32;
        let status = RegGetValueW(
            hkey,
            PCWSTR::null(),
            PCWSTR(wname.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size2),
        );
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

#[cfg(not(windows))]
mod registry {
    use std::path::PathBuf;
    pub fn install_locations() -> Vec<PathBuf> {
        Vec::new()
    }
}
