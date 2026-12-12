//! Command-line interface. Running with no arguments opens the GUI instead.

use crate::engine::{self, compat::CompatList, Error};
use clap::{Parser, Subcommand};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "filezilla-darkmode-patcher",
    version,
    about = "Adds a dark mode option to the FileZilla FTP client.",
    long_about = "Adds a dark mode option to the FileZilla FTP client.\n\n\
        Run without arguments to open the patcher window.",
    after_help = "Exit codes: 0 ok, 1 error, 2 bad arguments, 3 FileZilla not found, \
        4 untested version (use --force), 5 FileZilla running, 6 no write access (run as administrator), \
        7 add-on not available in this build"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Open the patcher window (the default when run without arguments)
    Gui,
    /// Show the detected FileZilla install and whether it is patched
    Status {
        /// FileZilla folder (or filezilla.exe) to use instead of the detected install
        #[arg(long, value_name = "PATH")]
        path: Option<PathBuf>,
        /// Print machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Install the dark mode add-on into FileZilla
    Patch {
        /// FileZilla folder (or filezilla.exe) to use instead of the detected install
        #[arg(long, value_name = "PATH")]
        path: Option<PathBuf>,
        /// Patch even if this FileZilla version has not been tested
        #[arg(long)]
        force: bool,
    },
    /// Remove the dark mode add-on from FileZilla
    Unpatch {
        /// FileZilla folder (or filezilla.exe) to use instead of the detected install
        #[arg(long, value_name = "PATH")]
        path: Option<PathBuf>,
    },
    /// Show or choose the appearance FileZilla starts in (applies from its next start)
    Theme {
        /// auto follows Windows' app mode; leave out to show the current choice
        #[arg(value_enum)]
        look: Option<crate::look::Look>,
    },
    /// Update the patcher itself to the latest GitHub release
    Update {
        /// Only report whether an update is available; do not install it
        #[arg(long)]
        check: bool,
    },
}

/// What `main` should do after parsing the arguments.
pub enum Outcome {
    Exit(u8),
    OpenGui,
}

pub fn run(args: Vec<OsString>) -> Outcome {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(e) => {
            // --help and --version land here too, with exit code 0.
            let _ = e.print();
            return Outcome::Exit(e.exit_code() as u8);
        }
    };
    let list = CompatList::embedded();
    let result = match cli.command {
        Command::Gui => return Outcome::OpenGui,
        Command::Status { path, json } => status(path, json, &list),
        Command::Patch { path, force } => patch(path, force, &list),
        Command::Unpatch { path } => unpatch(path),
        Command::Update { check } => update(check),
        Command::Theme { look } => theme(look),
    };
    match result {
        Ok(()) => Outcome::Exit(0),
        Err(e) => {
            eprintln!("error: {e}");
            Outcome::Exit(e.exit_code())
        }
    }
}

fn theme(look: Option<crate::look::Look>) -> Result<(), Error> {
    match look {
        None => println!("Theme: {}", crate::look::get().key()),
        Some(look) => {
            crate::look::set(look)?;
            println!(
                "Theme set to {}. It applies the next time FileZilla starts.",
                look.key()
            );
        }
    }
    Ok(())
}

fn status(path: Option<PathBuf>, json: bool, list: &CompatList) -> Result<(), Error> {
    let install = engine::locate(path.as_deref())?;
    let st = engine::status(&install, list);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&st).expect("status serializes")
        );
        return Ok(());
    }
    let compat = match (st.compat, &st.compat_detail) {
        ("tested", _) => "tested".to_string(),
        ("known_issues", Some(d)) => format!("known issues: {d}"),
        _ => "NOT TESTED with this patch".to_string(),
    };
    println!("FileZilla folder : {}", st.dir.display());
    println!(
        "FileZilla version: {} ({compat})",
        st.version.as_deref().unwrap_or("unknown")
    );
    println!(
        "Dark mode patch  : {}",
        if st.replaced {
            "not loaded: FileZilla was updated and put its own zlib1.dll back; run `patch` to install it again"
        } else if st.outdated {
            "installed (outdated; run `patch` to update it)"
        } else if st.patched {
            "installed"
        } else {
            "not installed"
        }
    );
    println!(
        "FileZilla running: {}",
        if st.running { "yes" } else { "no" }
    );
    println!(
        "Write access     : {}",
        if st.writable {
            "yes"
        } else {
            "no (patching needs an administrator terminal)"
        }
    );
    Ok(())
}

fn patch(path: Option<PathBuf>, force: bool, list: &CompatList) -> Result<(), Error> {
    let install = engine::locate(path.as_deref())?;
    if force && engine::status(&install, list).compat != "tested" {
        eprintln!(
            "warning: FileZilla {} has not been tested with this patch; continuing because of --force",
            install.version.as_deref().unwrap_or("(unknown version)")
        );
    }
    engine::patch(&install, list, force)?;
    println!("Dark mode patch installed in {}", install.dir.display());
    Ok(())
}

fn update(check_only: bool) -> Result<(), Error> {
    match crate::update::check()? {
        None => {
            println!(
                "Already up to date (version {}).",
                env!("CARGO_PKG_VERSION")
            );
        }
        Some(upd) => {
            println!("Update available: {} -> {}", upd.current, upd.version);
            if check_only {
                println!(
                    "Run `filezilla-darkmode-patcher update` to install it, or see {}",
                    upd.page
                );
                return Ok(());
            }
            println!("Downloading and verifying...");
            crate::update::apply(&upd)?;
            println!(
                "Updated to {}. The new version is in place and runs next time you start the patcher.",
                upd.version
            );
        }
    }
    Ok(())
}

fn unpatch(path: Option<PathBuf>) -> Result<(), Error> {
    let install = engine::locate(path.as_deref())?;
    match engine::unpatch(&install)? {
        None => println!("Not patched; nothing to remove."),
        Some(removed) => {
            println!("Dark mode patch removed from {}", install.dir.display());
            for f in removed {
                println!("  {f}");
            }
        }
    }
    Ok(())
}
