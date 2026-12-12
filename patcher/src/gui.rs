//! The patcher window: shows the detected FileZilla and its patch state, with
//! buttons to install or remove dark mode, start FileZilla, pick another
//! FileZilla folder (portable copies), check GitHub for a newer patcher, and
//! update to it. An Appearance row chooses whether FileZilla starts dark, light, or
//! following Windows' app mode (Auto).
//!
//! The window runs unelevated. A change to a folder it cannot write (FileZilla
//! under Program Files) is handed to an elevated helper through the UAC prompt;
//! see elevate.rs. Work runs off the UI thread so the window stays responsive.

use crate::elevate;
use crate::engine::{self, compat::CompatList, Error, Status};
use crate::look::{self, Look};
use crate::update;
use gpui::prelude::*;
use gpui::{
    div, px, rgb, size, App, Application, Bounds, ClickEvent, Div, PathPromptOptions, SharedString,
    Stateful, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

const GREEN: u32 = 0x4ec9b0;
const RED: u32 = 0xff8080;
const MUTED: u32 = 0x9a9a9a;

#[derive(Clone, Copy)]
enum Action {
    Patch { force: bool },
    Unpatch,
}

struct PatcherWindow {
    status: Result<Status, String>,
    update: Option<update::Available>,
    /// What is running right now, shown instead of the buttons.
    busy: Option<&'static str>,
    /// The result of the last action: Ok(message) or Err(message).
    message: Option<Result<String, String>>,
    /// The look FileZilla starts in.
    look: Look,
}

fn load_status(dir: Option<&Path>) -> Result<Status, String> {
    engine::locate(dir)
        .map(|install| engine::status(&install, &CompatList::embedded()))
        .map_err(|e| e.to_string())
}

fn row(label: &'static str, value: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .gap_3()
        .child(div().w(px(150.)).text_color(rgb(MUTED)).child(label))
        .child(div().child(value.into()))
}

fn button(id: &'static str, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    let (bg, hover) = if primary {
        (0x0e639c, 0x1177bb)
    } else {
        (0x3a3a3a, 0x4a4a4a)
    };
    div()
        .id(id)
        .px_4()
        .py_2()
        .rounded(px(4.))
        .cursor_pointer()
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .child(label.into())
}

/// Install or remove dark mode in `dir`, asking for administrator rights only
/// if the folder is not writable. Runs on a background thread.
fn perform(action: Action, dir: &Path) -> Result<String, String> {
    let install = engine::locate(Some(dir)).map_err(|e| e.to_string())?;
    let list = CompatList::embedded();
    let done = match action {
        Action::Patch { .. } => "Dark mode installed. Click Start FileZilla to see it.",
        Action::Unpatch => "Dark mode removed. FileZilla is back to its original files.",
    };
    let result = match action {
        Action::Patch { force } => engine::patch(&install, &list, force),
        Action::Unpatch => engine::unpatch(&install).map(|_| ()),
    };
    match result {
        Ok(()) => Ok(done.to_string()),
        Err(Error::NotWritable(_)) => perform_elevated(action, dir).map(|()| done.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

fn perform_elevated(action: Action, dir: &Path) -> Result<(), String> {
    let path = elevate::path_arg(dir);
    let mut args = match action {
        Action::Patch { .. } => vec!["patch", "--path", path.as_str()],
        Action::Unpatch => vec!["unpatch", "--path", path.as_str()],
    };
    if let Action::Patch { force: true } = action {
        args.push("--force");
    }
    // Exit codes as documented by the CLI.
    match elevate::run(&args)? {
        0 => Ok(()),
        3 => Err(Error::NotFound(Some(dir.to_path_buf())).to_string()),
        5 => Err(Error::Running.to_string()),
        6 => {
            Err("Even with administrator rights the FileZilla folder could not be changed.".into())
        }
        7 => Err(Error::AddonUnavailable.to_string()),
        code => Err(format!("The change failed (exit code {code}).")),
    }
}

impl PatcherWindow {
    fn start(&mut self, action: Action, cx: &mut Context<Self>) {
        let Ok(st) = &self.status else { return };
        if self.busy.is_some() {
            return;
        }
        let dir: PathBuf = st.dir.clone();
        self.busy = Some(match action {
            Action::Patch { .. } => "Installing dark mode... (approve the Windows prompt if asked)",
            Action::Unpatch => "Removing dark mode... (approve the Windows prompt if asked)",
        });
        self.message = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let bg_dir = dir.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move { perform(action, &bg_dir) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.message = Some(outcome);
                this.status = load_status(Some(&dir));
                cx.notify();
            });
        })
        .detach();
    }

    /// Save the look FileZilla starts in. It is read when FileZilla starts, so
    /// a FileZilla that is already open keeps its current look until restarted.
    fn choose_look(&mut self, choice: Look, cx: &mut Context<Self>) {
        if self.busy.is_some() || choice == self.look {
            return;
        }
        self.message = Some(match look::set(choice) {
            Ok(()) => {
                self.look = choice;
                let (patched, running) = match &self.status {
                    Ok(st) => (st.patched, st.running),
                    Err(_) => (false, false),
                };
                let what = match choice {
                    Look::Auto => "follow Windows' light or dark app mode".to_string(),
                    other => format!("start {}", other.label().to_ascii_lowercase()),
                };
                Ok(if !patched {
                    format!("Saved. Once dark mode is installed, FileZilla will {what}.")
                } else if running {
                    format!("Saved. Restart FileZilla and it will {what}.")
                } else {
                    format!("Saved. FileZilla will {what} from now on.")
                })
            }
            Err(e) => Err(format!("Could not save the appearance: {e}")),
        });
        cx.notify();
    }

    /// Start FileZilla from the folder shown, as the user running this window
    /// (not elevated), so it can be tried straight after patching.
    fn launch(&mut self, cx: &mut Context<Self>) {
        let Ok(st) = &self.status else { return };
        if self.busy.is_some() {
            return;
        }
        self.message = Some(
            std::process::Command::new(&st.exe)
                .current_dir(&st.dir)
                .spawn()
                .map(|_| "FileZilla started.".to_string())
                .map_err(|e| format!("Could not start FileZilla: {e}")),
        );
        cx.notify();
    }

    /// Keep the status current (FileZilla started or closed, a change made from
    /// a terminal) by reading it again every couple of seconds while idle.
    fn watch_status(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let Ok(dir) = this.update(cx, |this, _| match (&this.status, this.busy) {
                (Ok(st), None) => Some(st.dir.clone()),
                _ => None,
            }) else {
                return; // the window is gone
            };
            let Some(dir) = dir else { continue };
            let fresh = cx
                .background_executor()
                .spawn(async move { load_status(Some(&dir)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // Only if nothing started meanwhile and the folder is the same.
                let same = matches!((&this.status, &fresh), (Ok(a), Ok(b)) if a.dir == b.dir);
                if this.busy.is_none() && same {
                    this.status = fresh;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Ask GitHub whether a newer patcher has been released. If so, the
    /// "Update patcher" button appears; the new patcher also brings the newest
    /// dark mode, which it then offers to install.
    fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Checking GitHub for a newer patcher...");
        self.message = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::check().map_err(|e| e.to_string()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.message = Some(match result {
                    Ok(Some(avail)) => {
                        let text = format!(
                            "Patcher {} is available. Click Update patcher to install it.",
                            avail.version
                        );
                        this.update = Some(avail);
                        Ok(text)
                    }
                    Ok(None) => Ok(format!(
                        "You have the latest patcher (v{}).",
                        engine::PATCHER_VERSION
                    )),
                    Err(e) => Err(format!("Could not check for updates: {e}")),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn start_update(&mut self, cx: &mut Context<Self>) {
        let Some(avail) = self.update.clone() else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        self.busy = Some("Downloading and verifying the update...");
        self.message = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let version = avail.version.clone();
            let result = cx
                .background_executor()
                .spawn(async move { update::apply(&avail).map_err(|e| e.to_string()) })
                .await;
            match result {
                Ok(()) => {
                    // The new exe is in place; start it and close this one.
                    let restarted = std::env::current_exe()
                        .and_then(|exe| std::process::Command::new(exe).spawn())
                        .is_ok();
                    if restarted {
                        let _ = cx.update(|cx| cx.quit());
                    } else {
                        let _ = this.update(cx, |this, cx| {
                            this.busy = None;
                            this.update = None;
                            this.message = Some(Ok(format!(
                                "Updated to {version}. Restart the patcher to use it."
                            )));
                            cx.notify();
                        });
                    }
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.busy = None;
                        this.message = Some(Err(format!("Update failed: {e}")));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Let the user pick a FileZilla folder (e.g. a portable copy) instead of
    /// the detected install.
    fn browse(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the FileZilla folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.status = load_status(Some(&dir));
                this.message = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn actions(&self, cx: &mut Context<Self>) -> Div {
        if let Some(text) = self.busy {
            return div().text_color(rgb(MUTED)).child(text);
        }
        let mut bar = div().flex().flex_wrap().gap_3();

        if let Ok(st) = &self.status {
            let tested = st.compat == "tested";
            // Install when not patched; update when an older add-on is in place.
            if !st.patched || st.outdated {
                let label = match (st.patched, tested) {
                    (false, true) => "Install dark mode",
                    (false, false) => "Install anyway (untested)",
                    (true, true) => "Update dark mode",
                    (true, false) => "Update anyway (untested)",
                };
                bar = bar.child(button("patch", label, tested).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.start(Action::Patch { force: !tested }, cx)
                    },
                )));
            }
            if st.patched {
                bar = bar.child(button("unpatch", "Remove dark mode", false).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.start(Action::Unpatch, cx)),
                ));
            }
            if !st.running {
                // The main action once dark mode is in place and up to date.
                let ready = st.patched && !st.outdated;
                bar = bar.child(
                    button("launch", "Start FileZilla", ready)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.launch(cx))),
                );
            }
        }
        bar = bar.child(
            button("browse", "Browse…", false)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse(cx))),
        );
        if let Some(u) = &self.update {
            bar = bar.child(
                button("update", format!("Update patcher to {}", u.version), true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_update(cx))),
            );
        } else {
            bar = bar.child(
                button("check-updates", "Check for updates", false)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_updates(cx))),
            );
        }
        bar
    }
}

impl Render for PatcherWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.status {
            Err(msg) => div().text_color(rgb(RED)).child(msg.clone()),
            Ok(st) => {
                let compat = match st.compat {
                    "tested" => "tested".to_string(),
                    "known_issues" => format!(
                        "known issues: {}",
                        st.compat_detail.as_deref().unwrap_or("")
                    ),
                    _ => "not tested with this patch".to_string(),
                };
                let version = format!("{} ({compat})", st.version.as_deref().unwrap_or("unknown"));
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(row("FileZilla folder", st.dir.display().to_string()))
                    .child(row("Version", version))
                    .child(row(
                        "Dark mode patch",
                        if st.outdated {
                            "installed (an update is available)"
                        } else if st.patched {
                            "installed"
                        } else {
                            "not installed"
                        },
                    ))
                    .child(row(
                        "FileZilla running",
                        if st.running {
                            "yes (close it before installing or removing)"
                        } else {
                            "no"
                        },
                    ))
            }
        };
        let notice = self.update.as_ref().map(|u| {
            div().text_color(rgb(GREEN)).child(format!(
                "A newer patcher is available: {} (you have {}).",
                u.version, u.current
            ))
        });
        let message = self.message.as_ref().map(|m| match m {
            Ok(text) => div().text_color(rgb(GREEN)).child(text.clone()),
            Err(text) => div().text_color(rgb(RED)).child(text.clone()),
        });
        let actions = self.actions(cx);
        let look_row = div()
            .flex()
            .gap_3()
            .items_center()
            .child(div().w(px(150.)).text_color(rgb(MUTED)).child("Appearance"))
            .child(div().flex().gap_2().children(Look::ALL.map(|choice| {
                let id = match choice {
                    Look::Auto => "look-auto",
                    Look::Light => "look-light",
                    Look::Dark => "look-dark",
                };
                button(id, choice.label(), choice == self.look).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_look(choice, cx)),
                )
            })));

        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .size_full()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xe0e0e0))
            .child(div().text_xl().child("FileZilla Dark Mode Patcher"))
            .child(body)
            .child(look_row)
            .children(notice)
            .child(actions)
            .children(message)
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x7a7a7a))
                    .child(format!("Patcher v{}", engine::PATCHER_VERSION)),
            )
    }
}

pub fn run() {
    let status = load_status(None);
    // Quick, best-effort check so the window can offer a newer release.
    let update = update::check_quiet();

    let platform = gpui_platform_windows::WindowsPlatform::new(false)
        .expect("failed to initialize the Windows platform");
    Application::with_platform(Rc::new(platform)).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.), px(470.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("FileZilla Dark Mode Patcher".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|cx| {
                    PatcherWindow::watch_status(cx);
                    PatcherWindow {
                        status,
                        update,
                        busy: None,
                        message: None,
                        look: look::get(),
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
