//! Everything the patcher does, independent of how it is driven. The CLI and
//! the GUI both call into this module, so they behave identically.

pub mod compat;
pub mod filezilla;
pub mod process;
pub mod receipt;

use compat::{Compat, CompatList};
use filezilla::Install;
use serde::Serialize;
use std::fmt;
use std::path::{Path, PathBuf};

pub const PATCHER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Why an operation could not be completed. Each kind has a stable process
/// exit code so the CLI can be scripted.
#[derive(Debug)]
pub enum Error {
    /// No FileZilla install was found (or the given path holds none).
    NotFound(Option<PathBuf>),
    /// The installed version is not on the tested list; pass `force` to proceed.
    Untested {
        version: Option<String>,
        detail: Option<String>,
    },
    /// FileZilla is running and must be closed first.
    Running,
    /// The FileZilla folder cannot be written (usually: needs administrator).
    NotWritable(PathBuf),
    /// The dark-mode add-on is not part of this build yet.
    AddonUnavailable,
    /// A self-update could not be checked for or applied.
    Update(String),
    Io(std::io::Error),
}

impl Error {
    pub fn exit_code(&self) -> u8 {
        match self {
            Error::Io(_) => 1,
            Error::Update(_) => 1,
            Error::NotFound(_) => 3,
            Error::Untested { .. } => 4,
            Error::Running => 5,
            Error::NotWritable(_) => 6,
            Error::AddonUnavailable => 7,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotFound(None) => write!(f, "no FileZilla installation found; use --path to point at one"),
            Error::NotFound(Some(p)) => write!(f, "no filezilla.exe found at {}", p.display()),
            Error::Untested { version, detail } => {
                let v = version.as_deref().unwrap_or("unknown");
                match detail {
                    Some(d) => write!(f, "FileZilla {v} has known issues ({d}); use --force to patch anyway"),
                    None => write!(f, "FileZilla {v} has not been tested with this patch; use --force to patch anyway"),
                }
            }
            Error::Running => write!(f, "FileZilla is running; close it and try again"),
            Error::NotWritable(p) => write!(
                f,
                "cannot write to {}; run from an administrator terminal (or right-click > Run as administrator)",
                p.display()
            ),
            Error::AddonUnavailable => write!(f, "the dark mode add-on is not included in this build yet"),
            Error::Update(m) => write!(f, "{m}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Find FileZilla: at `path` if given (a folder or filezilla.exe itself),
/// otherwise wherever it is installed.
pub fn locate(path: Option<&Path>) -> Result<Install, Error> {
    match path {
        None => filezilla::find_install().ok_or(Error::NotFound(None)),
        Some(p) => {
            let dir = if p.is_file() {
                p.parent().unwrap_or(p)
            } else {
                p
            };
            Install::from_dir(dir).ok_or_else(|| Error::NotFound(Some(p.to_path_buf())))
        }
    }
}

/// A snapshot of one FileZilla install, as shown by `status` and the GUI.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub version: Option<String>,
    /// "tested", "known_issues" or "untested".
    pub compat: &'static str,
    pub compat_detail: Option<String>,
    pub patched: bool,
    /// Patched, but with a different add-on than this patcher carries (e.g.
    /// installed by an older version): `patch` will replace it.
    pub outdated: bool,
    pub receipt: Option<receipt::Receipt>,
    pub running: bool,
    pub writable: bool,
    pub patcher_version: &'static str,
}

pub fn status(install: &Install, list: &CompatList) -> Status {
    let (compat, compat_detail) = match install.version.as_deref().map(|v| list.classify(v)) {
        Some(Compat::Ok) => ("tested", None),
        Some(Compat::Known(d)) => ("known_issues", Some(d)),
        Some(Compat::Untested) | None => ("untested", None),
    };
    let receipt = receipt::read(&install.dir);
    let outdated = receipt.is_some() && !installed_addon_is_current(&install.dir);
    Status {
        dir: install.dir.clone(),
        exe: install.exe.clone(),
        version: install.version.clone(),
        compat,
        compat_detail,
        patched: receipt.is_some(),
        outdated,
        receipt,
        running: process::is_running(&install.exe),
        writable: is_writable(&install.dir),
        patcher_version: PATCHER_VERSION,
    }
}

/// Whether the add-on files in `dir` are byte-for-byte the ones this patcher
/// carries. A build without the add-on embedded can't tell, so says yes.
fn installed_addon_is_current(dir: &Path) -> bool {
    use crate::embedded;
    if !embedded::available() {
        return true;
    }
    let same = |name: &str, bytes: &[u8]| std::fs::read(dir.join(name)).is_ok_and(|b| b == bytes);
    same(embedded::CODE_DLL_NAME, embedded::FILEZILLA_DARKMODE_DLL)
        && same(embedded::PROXY_NAME, embedded::ZLIB1_PROXY_DLL)
}

/// Install the dark-mode add-on into `install`, or replace an outdated one.
pub fn patch(install: &Install, list: &CompatList, force: bool) -> Result<(), Error> {
    use crate::embedded;

    let st = status(install, list);
    if st.patched && !st.outdated {
        // Already patched with this add-on: nothing to do (idempotent).
        return Ok(());
    }
    if st.compat != "tested" && !force {
        return Err(Error::Untested {
            version: st.version,
            detail: st.compat_detail,
        });
    }
    if st.running {
        return Err(Error::Running);
    }
    if !embedded::available() {
        return Err(Error::AddonUnavailable);
    }
    if !st.writable {
        return Err(Error::NotWritable(st.dir));
    }
    if st.patched {
        // An older add-on is installed: take it out, which restores
        // FileZilla's own files, then install this one as on a clean copy.
        unpatch(install)?;
    }

    let dir = &install.dir;
    let proxy = dir.join(embedded::PROXY_NAME);
    let backup = dir.join(embedded::ORIGINAL_BACKUP_NAME);
    let code = dir.join(embedded::CODE_DLL_NAME);

    // We expect FileZilla's own zlib1.dll to be present and no stale backup.
    if !proxy.is_file() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!(
                "{} not found; is this really FileZilla?",
                embedded::PROXY_NAME
            ),
        )));
    }
    if backup.exists() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!(
                "{} already exists; a previous patch may be half-installed — unpatch first",
                embedded::ORIGINAL_BACKUP_NAME
            ),
        )));
    }

    // Each step records how to undo it, so a mid-way failure leaves FileZilla
    // exactly as it was rather than with a broken zlib.
    std::fs::rename(&proxy, &backup)?; // original zlib1.dll -> zlib1_filezilla_darkmode.dll
    let undo_rename = || {
        let _ = std::fs::rename(&backup, &proxy);
    };
    if let Err(e) = std::fs::write(&code, embedded::FILEZILLA_DARKMODE_DLL) {
        undo_rename();
        return Err(e.into());
    }
    if let Err(e) = std::fs::write(&proxy, embedded::ZLIB1_PROXY_DLL) {
        let _ = std::fs::remove_file(&code);
        undo_rename();
        return Err(e.into());
    }

    let receipt = receipt::Receipt {
        patcher_version: PATCHER_VERSION.to_string(),
        filezilla_version: install.version.clone(),
        files: vec![
            embedded::PROXY_NAME.to_string(),
            embedded::CODE_DLL_NAME.to_string(),
        ],
        backups: vec![receipt::Backup {
            original: embedded::PROXY_NAME.to_string(),
            saved_as: embedded::ORIGINAL_BACKUP_NAME.to_string(),
        }],
    };
    if let Err(e) = receipt::write(dir, &receipt) {
        let _ = std::fs::remove_file(&proxy);
        let _ = std::fs::remove_file(&code);
        undo_rename();
        return Err(e.into());
    }
    Ok(())
}

/// Remove everything a previous patch installed. Not being patched is not an
/// error: there is simply nothing to do, and `Ok(None)` says so.
pub fn unpatch(install: &Install) -> Result<Option<Vec<String>>, Error> {
    let Some(rec) = receipt::read(&install.dir) else {
        return Ok(None);
    };
    if process::is_running(&install.exe) {
        return Err(Error::Running);
    }
    if !is_writable(&install.dir) {
        return Err(Error::NotWritable(install.dir.clone()));
    }
    let mut removed = Vec::new();
    // Delete the files we installed (our proxy zlib1.dll and the code DLL)...
    for name in rec.files.iter().filter(|n| receipt::is_safe_entry(n)) {
        match std::fs::remove_file(install.dir.join(name)) {
            Ok(()) => removed.push(format!("deleted {name}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    // ...then restore each renamed-aside original (zlib1_filezilla_darkmode.dll -> zlib1.dll).
    for b in &rec.backups {
        if !receipt::is_safe_entry(&b.original) || !receipt::is_safe_entry(&b.saved_as) {
            continue;
        }
        let saved = install.dir.join(&b.saved_as);
        if saved.is_file() {
            std::fs::rename(saved, install.dir.join(&b.original))?;
            removed.push(format!("restored {}", b.original));
        }
    }
    std::fs::remove_file(receipt::path_in(&install.dir))?;
    Ok(Some(removed))
}

/// Whether we can create files in `dir` (checked by actually trying, which
/// also covers portable installs outside Program Files).
fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(
        ".filezilla-darkmode-write-test-{}",
        std::process::id()
    ));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
