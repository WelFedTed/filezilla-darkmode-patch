//! FileZilla Dark Mode Patcher: one exe that is both a GUI (no arguments) and
//! a CLI (any arguments). See console.rs for how one exe serves both.

mod cli;
mod console;
mod elevate;
mod embedded;
mod engine;
mod gui;
mod look;
mod update;

use std::process::ExitCode;

fn main() -> ExitCode {
    // Remove the previous exe left behind by a self-update, if any.
    update::cleanup();

    let mut args: Vec<_> = std::env::args_os().collect();

    // The hidden, elevated copy the window starts for a change in Program Files
    // (see elevate.rs): run the command with no console and no pause; the
    // window reads the exit code.
    if args.get(1).is_some_and(|a| a == elevate::CHILD_FLAG) {
        args.remove(1);
        return match cli::run(args) {
            cli::Outcome::Exit(code) => ExitCode::from(code),
            cli::Outcome::OpenGui => ExitCode::from(2),
        };
    }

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
