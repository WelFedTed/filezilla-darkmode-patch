//! Self-update from GitHub releases.
//!
//! The patcher keeps itself current the same way other small Windows tools do:
//! it asks the GitHub Releases API for the latest published version of its own
//! repository, and if that is newer than the running build it downloads the new
//! `filezilla-darkmode-patcher.exe`, checks it against the SHA-256 that `release.ps1`
//! published next to it, and swaps it into place.
//!
//! The swap is the usual Windows dance: a running exe cannot be overwritten, but
//! it can be renamed, so the current exe is renamed to `*.old`, the verified
//! download is moved into its place, and the stale `*.old` is deleted on the
//! next launch ([`cleanup`]). Nothing else on the system is touched, and the
//! download is refused unless its hash matches the published one.

use crate::engine::{Error, PATCHER_VERSION};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The repository whose releases we update from.
const OWNER_REPO: &str = "WelFedTed/filezilla-darkmode-patch";
/// The release asset that is this program, and the file holding its checksum.
const ASSET: &str = "filezilla-darkmode-patcher.exe";
const ASSET_SHA256: &str = "filezilla-darkmode-patcher.exe.sha256";

/// A newer release than the one running.
#[derive(Clone)]
pub struct Available {
    pub version: String,
    pub current: String,
    /// Where a human can read about / download it.
    pub page: String,
    download_url: String,
    sha256_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

fn err(msg: impl Into<String>) -> Error {
    Error::Update(msg.into())
}

/// Ask GitHub for the latest release and report it if it is newer than this
/// build. `Ok(None)` means we are already current.
pub fn check() -> Result<Option<Available>, Error> {
    let Some(body) = http::get_json(
        "api.github.com",
        &format!("/repos/{OWNER_REPO}/releases/latest"),
    )?
    else {
        // No published releases yet: nothing to update to.
        return Ok(None);
    };
    let release: Release = serde_json::from_slice(&body)
        .map_err(|e| err(format!("could not read the release list from GitHub: {e}")))?;

    let latest = release.tag_name.trim_start_matches('v').to_string();
    if !is_newer(&latest, PATCHER_VERSION) {
        return Ok(None);
    }

    let find = |name: &str| {
        release
            .assets
            .iter()
            .find(|a| a.name == name)
            .map(|a| a.browser_download_url.clone())
    };
    let (Some(download_url), Some(sha256_url)) = (find(ASSET), find(ASSET_SHA256)) else {
        return Err(err(format!(
            "release {} has no {ASSET} to download",
            release.tag_name
        )));
    };

    Ok(Some(Available {
        version: latest,
        current: PATCHER_VERSION.to_string(),
        page: release.html_url,
        download_url,
        sha256_url,
    }))
}

/// Like [`check`], but swallow any error and return `None`. For startup checks
/// (the GUI) where a failed or offline check should simply show nothing.
pub fn check_quiet() -> Option<Available> {
    check().ok().flatten()
}

/// Download the new exe, verify its checksum, and replace the running exe with
/// it. The new version takes effect the next time the program is started.
pub fn apply(update: &Available) -> Result<(), Error> {
    let exe = std::env::current_exe()
        .map_err(|e| err(format!("cannot find this program's own path: {e}")))?;

    // Fetch the new exe and the checksum published beside it.
    let new_bytes = http::get_binary(&update.download_url)?;
    let published = parse_sha256(&String::from_utf8_lossy(&http::get_binary(
        &update.sha256_url,
    )?));
    let actual = sha256_hex(&new_bytes)?;
    match published {
        Some(p) if p.eq_ignore_ascii_case(&actual) => {}
        Some(p) => {
            return Err(err(format!(
                "the download did not match its published checksum (expected {p}, got {actual}); not installing it"
            )))
        }
        None => return Err(err("the release did not publish a usable checksum; not installing it")),
    }

    // Write the verified download alongside the current exe, then swap it in by
    // renaming the running exe aside (Windows allows that) and moving the new one
    // into place. If any step fails, put the original back.
    let new_path = sibling(&exe, "new");
    let old_path = sibling(&exe, "old");
    let _ = std::fs::remove_file(&old_path);
    std::fs::write(&new_path, &new_bytes)
        .map_err(|e| err(format!("cannot save the update: {e}")))?;

    if let Err(e) = std::fs::rename(&exe, &old_path) {
        let _ = std::fs::remove_file(&new_path);
        return Err(err(format!("cannot move the current program aside: {e}")));
    }
    if let Err(e) = std::fs::rename(&new_path, &exe) {
        // Roll back: restore the original exe.
        let _ = std::fs::rename(&old_path, &exe);
        let _ = std::fs::remove_file(&new_path);
        return Err(err(format!("cannot put the updated program in place: {e}")));
    }
    // The old exe is still running from the renamed file; it is removed on the
    // next launch by cleanup().
    Ok(())
}

/// Delete the `*.old` file left by a previous update. Best-effort and silent:
/// if the old version is still running the delete fails and is retried next time.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(sibling(&exe, "old"));
    }
}

/// `foo.exe` -> `foo.exe.<ext>` (e.g. `foo.exe.old`), kept next to the original.
fn sibling(exe: &Path, ext: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(ext);
    exe.with_file_name(name)
}

/// A `.sha256` file is `<hex>  <filename>`; take the leading hex token.
fn parse_sha256(text: &str) -> Option<String> {
    let tok = text.split_whitespace().next()?;
    (tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit())).then(|| tok.to_string())
}

/// Compare dotted versions numerically: is `candidate` newer than `current`?
fn is_newer(candidate: &str, current: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split('.')
            .map(|p| p.trim().parse().unwrap_or(0))
            .collect()
    };
    let (a, b) = (parts(candidate), parts(current));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (
            a.get(i).copied().unwrap_or(0),
            b.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// SHA-256 of some bytes, as lowercase hex, via the OS crypto library.
fn sha256_hex(data: &[u8]) -> Result<String, Error> {
    use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
    let mut out = [0u8; 32];
    unsafe {
        BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out)
            .ok()
            .map_err(|e| err(format!("could not hash the download: {e}")))?;
    }
    Ok(out.iter().map(|b| format!("{b:02x}")).collect())
}

/// Minimal HTTPS GET over WinHTTP, which uses the OS TLS stack and certificate
/// store, so no bundled certificates or third-party HTTP crate are needed.
mod http {
    use super::{err, Error};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    const AGENT: PCWSTR = w!("filezilla-darkmode-patcher");

    /// GET a GitHub API resource. `Ok(None)` means 404 — e.g. the repository has
    /// no releases yet, which we treat as "nothing newer".
    pub fn get_json(host: &str, path: &str) -> Result<Option<Vec<u8>>, Error> {
        get(host, path, Some("Accept: application/vnd.github+json"))
    }

    /// GET a full `https://host/path` URL (used for release-asset downloads,
    /// which GitHub serves via a redirect WinHTTP follows automatically).
    pub fn get_binary(url: &str) -> Result<Vec<u8>, Error> {
        let (host, path) = split_url(url)?;
        get(&host, &path, None)?.ok_or_else(|| err(format!("{url} was not found")))
    }

    fn split_url(url: &str) -> Result<(String, String), Error> {
        let rest = url
            .strip_prefix("https://")
            .ok_or_else(|| err(format!("not an https URL: {url}")))?;
        match rest.find('/') {
            Some(i) => Ok((rest[..i].to_string(), rest[i..].to_string())),
            None => Ok((rest.to_string(), "/".to_string())),
        }
    }

    /// UTF-16, null-terminated (for PCWSTR arguments).
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// UTF-16, no terminator (for the length-counted header slice).
    fn wide_bare(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// A WinHTTP handle that closes itself when dropped.
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn get(host: &str, path: &str, extra_headers: Option<&str>) -> Result<Option<Vec<u8>>, Error> {
        unsafe {
            let session = Handle(WinHttpOpen(
                AGENT,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ));
            if session.0.is_null() {
                return Err(err("cannot start a network session"));
            }
            // Keep the check snappy and never let it hang (e.g. when offline).
            let _ = WinHttpSetTimeouts(session.0, 3000, 3000, 3000, 5000);

            let host_w = wide(host);
            let conn = Handle(WinHttpConnect(session.0, PCWSTR(host_w.as_ptr()), 443, 0));
            if conn.0.is_null() {
                return Err(err(format!("cannot connect to {host}")));
            }

            let path_w = wide(path);
            let request = Handle(WinHttpOpenRequest(
                conn.0,
                w!("GET"),
                PCWSTR(path_w.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null_mut(),
                WINHTTP_FLAG_SECURE,
            ));
            if request.0.is_null() {
                return Err(err("cannot create the request"));
            }

            let header_buf = extra_headers.map(wide_bare);
            WinHttpSendRequest(request.0, header_buf.as_deref(), None, 0, 0, 0)
                .map_err(|e| err(format!("request failed: {e}")))?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .map_err(|e| err(format!("no response from {host}: {e}")))?;

            let status = status_code(request.0)?;
            if status == 404 {
                return Ok(None);
            }
            if !(200..300).contains(&status) {
                return Err(err(format!("{host} returned HTTP {status}")));
            }

            let mut body = Vec::new();
            loop {
                let mut available = 0u32;
                WinHttpQueryDataAvailable(request.0, &mut available)
                    .map_err(|e| err(format!("download failed: {e}")))?;
                if available == 0 {
                    break;
                }
                let mut buf = vec![0u8; available as usize];
                let mut read = 0u32;
                WinHttpReadData(
                    request.0,
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    available,
                    &mut read,
                )
                .map_err(|e| err(format!("download failed: {e}")))?;
                buf.truncate(read as usize);
                body.extend_from_slice(&buf);
            }
            Ok(Some(body))
        }
    }

    /// Read the numeric HTTP status code of a completed request.
    unsafe fn status_code(request: *mut core::ffi::c_void) -> Result<u32, Error> {
        let mut status = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut _ as *mut core::ffi::c_void),
            &mut size,
            std::ptr::null_mut(),
        )
        .map_err(|e| err(format!("cannot read the response status: {e}")))?;
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_newer, parse_sha256};

    #[test]
    fn version_ordering() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(is_newer("0.10.0", "0.9.0")); // numeric, not lexicographic
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("1.2.3", "1.2.3"));
    }

    #[test]
    fn checksum_token() {
        let hex = "a".repeat(64);
        assert_eq!(
            parse_sha256(&format!("{hex}  filezilla-darkmode-patcher.exe")),
            Some(hex.clone())
        );
        assert_eq!(parse_sha256(&hex), Some(hex));
        assert_eq!(parse_sha256("not-a-hash file.exe"), None);
        assert_eq!(parse_sha256(""), None);
        assert_eq!(parse_sha256(&"a".repeat(63)), None); // wrong length
    }
}
