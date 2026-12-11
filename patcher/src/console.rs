//! One exe for both CLI and GUI.
//!
//! The exe is a console program, so a terminal waits for it and its output and
//! exit code reach the terminal like any CLI tool. The manifest's
//! `consoleAllocationPolicy=detached` (Windows 11 24H2+) stops Windows from
//! creating a console window when it is double-clicked in Explorer.
//!
//! These helpers cover the remaining cases:
//! - older Windows, double-clicked: Windows created a console just for us, so
//!   the GUI drops it (it may flash briefly);
//! - CLI arguments but no console at all (e.g. a shortcut with arguments on
//!   24H2+): open one so the output can be read, and pause before closing.

use windows::Win32::System::Console::{
    AllocConsole, FreeConsole, GetConsoleProcessList, GetConsoleWindow,
};

/// Call before showing the GUI.
pub fn prepare_gui() {
    unsafe {
        let mut ids = [0u32; 2];
        // Only this process is attached: the console was made for us, not
        // inherited from a terminal, so it is just an empty window. Drop it.
        if GetConsoleProcessList(&mut ids) == 1 {
            let _ = FreeConsole();
        }
    }
}

/// Call before running a CLI command. Returns true if a console had to be
/// opened, in which case the caller should pause before exiting so the
/// output stays visible.
pub fn prepare_cli() -> bool {
    unsafe {
        if GetConsoleWindow().is_invalid() {
            return AllocConsole().is_ok();
        }
    }
    false
}

/// Wait for Enter (used when we opened the console ourselves).
pub fn pause() {
    eprint!("\nPress Enter to close...");
    let _ = std::io::stdin().read_line(&mut String::new());
}
