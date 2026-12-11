//! FileZilla Dark Mode Patcher: one exe that is both a GUI (no arguments) and
//! a CLI (any arguments). See console.rs for how one exe serves both.

mod cli;
mod console;
mod embedded;
mod engine;
mod gui;
mod update;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Remove the previous exe left behind by a self-update, if any.
    update::cleanup();

    let args: Vec<_> = std::env::args_os().collect();

    if args.len() <= 1 {
        console::prepare_gui();
        gui::run();
        return ExitCode::SUCCESS;
    }

    let opened_console = console::prepare_cli();
    match cli::run(args) {
        cli::Outcome::OpenGui => {
            gui::run();
            ExitCode::SUCCESS
        }
        cli::Outcome::Exit(code) => {
            if opened_console {
                console::pause();
            }
            ExitCode::from(code)
        }
    }
}
