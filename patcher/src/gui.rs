//! The patcher window. A status card at the top says what state FileZilla is
//! in and offers the one action that fits it (install, update, or start
//! FileZilla). Below it are the installation details (folder, with Change… for
//! portable copies; version; add-on; whether FileZilla is running), the
//! Appearance choice (Auto, Light or Dark), and a footer with Check for updates
//! and Remove dark mode. A newer patcher shows as a banner across the top.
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
    div, px, relative, rgb, size, transparent_black, Animation, AnimationExt, App, Application,
    Bounds, ClickEvent, Div, FontWeight, PathPromptOptions, SharedString, Stateful,
    TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

// The colours of VS Code's "Dark 2026" theme, which the add-on also follows.
const BG: u32 = 0x1f1f1f;
const SURFACE: u32 = 0x181818;
const BORDER: u32 = 0x2b2b2b;
const CONTROL: u32 = 0x2a2a2a;
const CONTROL_BORDER: u32 = 0x3c3c3c;
const TEXT: u32 = 0xcccccc;
const STRONG: u32 = 0xe7e7e7;
const MUTED: u32 = 0x9d9d9d;
const ACCENT: u32 = 0x0078d4;
const ACCENT_HOVER: u32 = 0x1a86d9;
const LINK: u32 = 0x4daafc;
const GREEN: u32 = 0x89d185;
const GREEN_BG: u32 = 0x183a2e;
const AMBER: u32 = 0xe2c08d;
const AMBER_TEXT: u32 = 0xf0dcb4;
const AMBER_BG: u32 = 0x352a05;
const AMBER_BORDER: u32 = 0x5c4a0b;
const RED: u32 = 0xf48771;
const RED_BG: u32 = 0x3a1d1d;
const INFO_BG: u32 = 0x0b2a42;
const INFO_BORDER: u32 = 0x12406a;
const IDLE: u32 = 0x6e6e6e;

// Icons come from the Windows icon font, present on Windows 10 and 11.
const ICON_FONT: &str = "Segoe MDL2 Assets";
const MOON: char = '\u{E708}';
const SUN: char = '\u{E706}';
const CHECK: char = '\u{E73E}';
const WARNING: char = '\u{E7BA}';
const ERROR: char = '\u{E783}';
const DOWNLOAD: char = '\u{E896}';
const PLAY: char = '\u{E768}';
const SYNC: char = '\u{E895}';

#[derive(Clone, Copy)]
enum Action {
    Patch { force: bool },
    Unpatch,
}

struct PatcherWindow {
    status: Result<Status, String>,
    update: Option<update::Available>,
    /// What is running right now (title, detail), shown in the status card.
    busy: Option<(&'static str, &'static str)>,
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

fn icon(glyph: char, color: u32, size: f32) -> Div {
    div()
        .flex_none()
        .font_family(ICON_FONT)
        .text_size(px(size))
        .text_color(rgb(color))
        .child(glyph.to_string())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// The one main action, in the status card.
    Primary,
    /// An amber main action: installing on an untested FileZilla version, or
    /// closing FileZilla.
    Warning,
    /// A small primary button (the update banner).
    PrimarySmall,
    /// A small ordinary button.
    Secondary,
    /// Remove dark mode.
    Danger,
    /// Text only.
    Link,
}

fn button(id: &'static str, label: impl Into<SharedString>, kind: Kind) -> Stateful<Div> {
    let b = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .rounded(px(4.))
        .cursor_pointer();
    let b = match kind {
        Kind::Primary | Kind::Warning => b.h(px(36.)).px(px(18.)).font_weight(FontWeight::SEMIBOLD),
        Kind::PrimarySmall | Kind::Secondary => b.h(px(26.)).px(px(10.)).text_size(px(12.)),
        Kind::Danger => b.h(px(28.)).px(px(12.)).text_size(px(12.)),
        Kind::Link => b.text_size(px(12.)),
    };
    let b = match kind {
        Kind::Primary => b
            .bg(rgb(ACCENT))
            .text_color(rgb(0xffffff))
            .hover(|s| s.bg(rgb(ACCENT_HOVER))),
        Kind::PrimarySmall => b
            .bg(rgb(ACCENT))
            .text_color(rgb(0xffffff))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(|s| s.bg(rgb(ACCENT_HOVER))),
        Kind::Warning => b
            .bg(rgb(0x3d3206))
            .border_1()
            .border_color(rgb(AMBER_BORDER))
            .text_color(rgb(AMBER_TEXT))
            .hover(|s| s.bg(rgb(0x4a3d08))),
        Kind::Secondary => b
            .bg(rgb(CONTROL))
            .border_1()
            .border_color(rgb(CONTROL_BORDER))
            .text_color(rgb(TEXT))
            .hover(|s| s.bg(rgb(0x333333))),
        Kind::Danger => b
            .border_1()
            .border_color(rgb(CONTROL_BORDER))
            .text_color(rgb(RED))
            .hover(|s| s.bg(rgb(CONTROL))),
        Kind::Link => b
            .text_color(rgb(LINK))
            .hover(|s| s.text_color(rgb(0x7cc0ff))),
    };
    b.child(label.into())
}

/// One row of the Installation list, with its label; the caller adds the value.
fn detail_row(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .h(px(36.))
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .w(px(130.))
                .flex_none()
                .text_color(rgb(MUTED))
                .child(label),
        )
}

fn dot(color: u32) -> Div {
    div().size(px(8.)).flex_none().rounded_full().bg(rgb(color))
}

fn badge(text: &'static str, fg: u32, bg: u32) -> Div {
    div()
        .px(px(8.))
        .rounded(px(10.))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(text)
}

/// The top of the status card: an icon tile, a title and a line under it.
fn heading(glyph: char, color: u32, tile: u32, title: SharedString, detail: SharedString) -> Div {
    div()
        .flex()
        .items_center()
        .gap_4()
        .child(
            div()
                .size(px(52.))
                .flex_none()
                .rounded(px(12.))
                .bg(rgb(tile))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, color, 24.)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(STRONG))
                        .child(title),
                )
                .child(div().text_color(rgb(MUTED)).child(detail)),
        )
}

/// A bar that keeps moving while work runs, since its length is unknown.
fn busy_bar() -> Div {
    div()
        .relative()
        .h(px(4.))
        .w_full()
        .rounded(px(2.))
        .bg(rgb(BORDER))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.3))
                .rounded(px(2.))
                .bg(rgb(ACCENT))
                .with_animation(
                    "busy",
                    Animation::new(Duration::from_millis(1400)).repeat(),
                    |bar, t| bar.left(relative(t * 1.3 - 0.3)),
                ),
        )
}

/// Install or remove dark mode in `dir`, asking for administrator rights only
/// if the folder is not writable. Runs on a background thread.
fn perform(action: Action, dir: &Path) -> Result<String, String> {
    let install = engine::locate(Some(dir)).map_err(|e| e.to_string())?;
    let list = CompatList::embedded();
    let done = match action {
        Action::Patch { .. } if look::get() == Look::Light => {
            "Dark mode installed. Appearance is Light, so FileZilla keeps its normal \
             look until you choose Auto or Dark."
        }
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
            Action::Patch { .. } => (
                "Installing dark mode…",
                "Approve the Windows prompt if it appears.",
            ),
            Action::Unpatch => (
                "Removing dark mode…",
                "Approve the Windows prompt if it appears.",
            ),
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

    /// Ask the FileZilla shown to close, as its own close button would. It may
    /// still ask about queued transfers; the status updates once it has gone.
    fn close_filezilla(&mut self, cx: &mut Context<Self>) {
        let Ok(st) = &self.status else { return };
        if self.busy.is_some() {
            return;
        }
        self.message = Some(if engine::process::request_close(&st.exe) > 0 {
            Ok(
                "Asked FileZilla to close. If it asks about queued transfers, answer it there."
                    .to_string(),
            )
        } else {
            Err(
                "Couldn't reach FileZilla's window. Close FileZilla yourself, then try again."
                    .to_string(),
            )
        });
        cx.notify();
    }

    fn close_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("close-filezilla", "Close FileZilla", Kind::Warning)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_filezilla(cx)))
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
        self.busy = Some((
            "Checking for updates…",
            "Asking GitHub whether a newer patcher is out.",
        ));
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
        self.busy = Some((
            "Updating the patcher…",
            "Downloading and verifying the new version.",
        ));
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
                        cx.update(|cx| cx.quit());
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

    /// The card at the top: the state FileZilla is in and the action that fits.
    fn status_card(&self, cx: &mut Context<Self>) -> Div {
        let card = div()
            .flex()
            .flex_col()
            .gap_4()
            .p(px(20.))
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded(px(8.));

        if let Some((title, detail)) = self.busy {
            return card
                .child(heading(SYNC, LINK, INFO_BG, title.into(), detail.into()))
                .child(busy_bar());
        }

        let st = match &self.status {
            Ok(st) => st,
            Err(msg) => {
                return card.child(
                    heading(
                        ERROR,
                        RED,
                        RED_BG,
                        "FileZilla wasn't found".into(),
                        msg.clone().into(),
                    )
                    .child(
                        button("browse-main", "Choose folder…", Kind::Primary)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse(cx))),
                    ),
                );
            }
        };

        let fz = match &st.version {
            Some(v) => format!("FileZilla {v}"),
            None => "FileZilla".to_string(),
        };
        let tested = st.compat == "tested";

        // Not installed, or an older add-on in place: offer to install.
        if !st.patched || st.outdated {
            let (glyph, color, tile, title, detail, label) = if st.replaced {
                (
                    DOWNLOAD,
                    LINK,
                    INFO_BG,
                    "Dark mode needs installing again",
                    format!("{fz} was updated and put its own files back."),
                    if tested {
                        "Install dark mode"
                    } else {
                        "Install anyway"
                    },
                )
            } else if st.patched {
                (
                    DOWNLOAD,
                    LINK,
                    INFO_BG,
                    "A dark mode update is ready",
                    format!("This patcher brings a newer add-on for {fz}."),
                    if tested {
                        "Update dark mode"
                    } else {
                        "Update anyway"
                    },
                )
            } else {
                (
                    SUN,
                    MUTED,
                    CONTROL,
                    "Dark mode is not installed",
                    format!("Found {fz}. Installing keeps a copy of the original files."),
                    if tested {
                        "Install dark mode"
                    } else {
                        "Install anyway"
                    },
                )
            };
            let detail = if st.running {
                format!("{fz} is open. Close it before installing.")
            } else {
                detail
            };
            let head = heading(glyph, color, tile, title.into(), detail.into());
            let action = if st.running {
                self.close_button(cx)
            } else {
                let kind = if tested { Kind::Primary } else { Kind::Warning };
                button("patch", label, kind).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.start(Action::Patch { force: !tested }, cx)
                    },
                ))
            };
            if tested {
                return card.child(head.child(action));
            }
            // Untested: the warning first, then the button under it.
            let version = st.version.as_deref().unwrap_or("");
            let (title, body) = match st.compat {
                "known_issues" => (
                    format!("Known issues with FileZilla {version}"),
                    st.compat_detail.clone().unwrap_or_default(),
                ),
                _ if st.version.is_none() => (
                    "FileZilla's version couldn't be read".to_string(),
                    "It will probably work. If anything looks wrong, Remove dark mode puts \
                     FileZilla back exactly."
                        .to_string(),
                ),
                _ => (
                    format!("FileZilla {version} hasn't been tested with this patch"),
                    "It will probably work. If anything looks wrong, Remove dark mode puts \
                     FileZilla back exactly."
                        .to_string(),
                ),
            };
            let callout = div()
                .flex()
                .gap_3()
                .px(px(14.))
                .py(px(12.))
                .bg(rgb(AMBER_BG))
                .border_1()
                .border_color(rgb(AMBER_BORDER))
                .rounded(px(6.))
                .child(icon(WARNING, AMBER, 14.).mt(px(2.)))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(AMBER_TEXT))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(0xd8c49c))
                                .child(body),
                        ),
                );
            return card
                .child(head)
                .child(callout)
                .child(div().flex().child(action));
        }

        // Installed and current: the look decides what FileZilla does next.
        let (glyph, color, tile, title, detail) = match self.look {
            Look::Dark => (
                MOON,
                LINK,
                INFO_BG,
                "Dark mode is on",
                format!("{fz} starts dark."),
            ),
            Look::Auto => (
                MOON,
                LINK,
                INFO_BG,
                "Dark mode is on",
                format!("{fz} follows Windows' light or dark app mode."),
            ),
            Look::Light => (
                SUN,
                MUTED,
                CONTROL,
                "Dark mode is installed",
                format!("Appearance is Light, so {fz} keeps its normal look."),
            ),
        };
        let detail = if st.running {
            format!("{detail} It's open now: a new look applies when it restarts.")
        } else {
            detail
        };
        let action = if st.running {
            self.close_button(cx)
        } else {
            button("launch", "Start FileZilla", Kind::Primary)
                .child(icon(PLAY, 0xffffff, 11.))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.launch(cx)))
        };
        card.child(heading(glyph, color, tile, title.into(), detail.into()).child(action))
    }

    /// Folder, version, add-on and whether FileZilla is running.
    fn installation(&self, st: &Status, cx: &mut Context<Self>) -> Div {
        let version = st.version.clone().unwrap_or_else(|| "unknown".into());
        let compat = match st.compat {
            "tested" => badge("Tested", GREEN, GREEN_BG),
            "known_issues" => badge("Known issues", AMBER, AMBER_BG),
            _ => badge("Untested", AMBER, AMBER_BG),
        };
        let (addon_dot, addon) = match (st.patched, st.outdated) {
            _ if st.replaced => (LINK, "Not loaded, FileZilla was updated"),
            (true, false) => (GREEN, "Installed, up to date"),
            (true, true) => (LINK, "Installed, update available"),
            _ => (IDLE, "Not installed"),
        };
        let (running_dot, running) = if st.running {
            (GREEN, "Running")
        } else {
            (IDLE, "Not running")
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(6.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(MUTED))
                    .child("INSTALLATION"),
            )
            .child(
                detail_row("Folder")
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .child(st.dir.display().to_string()),
                    )
                    .child(
                        button("browse", "Change…", Kind::Secondary)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.browse(cx))),
                    ),
            )
            .child(
                detail_row("FileZilla version")
                    .child(div().child(version))
                    .child(compat),
            )
            .child(
                detail_row("Dark mode add-on")
                    .child(dot(addon_dot))
                    .child(div().child(addon)),
            )
            .child(
                detail_row("FileZilla")
                    .child(dot(running_dot))
                    .child(div().child(running)),
            )
    }

    /// Auto, Light or Dark, as a three-way switch.
    fn appearance(&self, cx: &mut Context<Self>) -> Div {
        let hint = match self.look {
            Look::Auto => "Follows Windows' app mode. Applies when FileZilla next starts.",
            Look::Light => "FileZilla keeps its normal look. Applies when it next starts.",
            Look::Dark => "FileZilla always starts dark. Applies when it next starts.",
        };
        let segments = Look::ALL.map(|choice| {
            let id = match choice {
                Look::Auto => "look-auto",
                Look::Light => "look-light",
                Look::Dark => "look-dark",
            };
            let swatch = div()
                .size(px(12.))
                .flex_none()
                .flex()
                .rounded(px(3.))
                .border_1()
                .border_color(rgb(0x5a5a5a))
                .overflow_hidden();
            let swatch = match choice {
                Look::Auto => swatch
                    .child(div().w_1_2().h_full().bg(rgb(0xf3f3f3)))
                    .child(div().w_1_2().h_full().bg(rgb(BG))),
                Look::Light => swatch.bg(rgb(0xf3f3f3)),
                Look::Dark => swatch.bg(rgb(BG)),
            };
            let on = choice == self.look;
            let segment = div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .px(px(12.))
                .rounded(px(4.))
                .border_1()
                .cursor_pointer()
                .text_size(px(12.))
                .child(swatch)
                .child(choice.label());
            let segment = if on {
                segment
                    .bg(rgb(0x2f2f2f))
                    .border_color(rgb(ACCENT))
                    .text_color(rgb(0xffffff))
            } else {
                segment
                    .border_color(transparent_black())
                    .text_color(rgb(MUTED))
                    .hover(|s| s.bg(rgb(0x262626)).text_color(rgb(TEXT)))
            };
            segment.on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_look(choice, cx)),
            )
        });
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(STRONG))
                            .child("Appearance"),
                    )
                    .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(hint)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(2.))
                    .p(px(3.))
                    .bg(rgb(SURFACE))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(6.))
                    .children(segments),
            )
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let idle = self.busy.is_none();
        let check = (idle && self.update.is_none()).then(|| {
            button("check-updates", "Check for updates", Kind::Link)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.check_updates(cx)))
        });
        let patched = matches!(&self.status, Ok(st) if st.patched);
        let remove = (idle && patched).then(|| {
            button("unpatch", "Remove dark mode", Kind::Danger).on_click(
                cx.listener(|this, _: &ClickEvent, _, cx| this.start(Action::Unpatch, cx)),
            )
        });
        div()
            .h(px(48.))
            .flex_none()
            .flex()
            .items_center()
            .gap_4()
            .px(px(28.))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child(format!("Patcher v{}", engine::PATCHER_VERSION)),
            )
            .children(check)
            .child(div().flex_1())
            .children(remove)
    }
}

impl Render for PatcherWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banner = self.update.as_ref().map(|u| {
            let text = format!(
                "Patcher {} is available. You have {}.",
                u.version, u.current
            );
            let idle = self.busy.is_none();
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .px(px(28.))
                .py(px(8.))
                .bg(rgb(INFO_BG))
                .border_b_1()
                .border_color(rgb(INFO_BORDER))
                .child(icon(DOWNLOAD, LINK, 13.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(rgb(0xd6e9fb))
                        .child(text),
                )
                .children(idle.then(|| {
                    button("update", "Update patcher", Kind::PrimarySmall)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.start_update(cx)))
                }))
        });
        let message = self.message.as_ref().map(|m| {
            let (glyph, color, text) = match m {
                Ok(text) => (CHECK, GREEN, text.clone()),
                Err(text) => (ERROR, RED, text.clone()),
            };
            div()
                .flex()
                .gap_2()
                .text_size(px(12.))
                .text_color(rgb(color))
                .child(icon(glyph, color, 12.).mt(px(2.)))
                .child(div().flex_1().child(text))
        });
        let status_card = self.status_card(cx);
        let installation = match &self.status {
            Ok(st) => Some(self.installation(st, cx)),
            Err(_) => None,
        };
        let appearance = self.appearance(cx);
        let footer = self.footer(cx);

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(BG))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .children(banner)
            .child(
                // The window keeps one size. Usually all of this fits; when it
                // doesn't (an untested FileZilla's warning plus a message and
                // the update banner), it scrolls rather than slipping under
                // the footer.
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(20.))
                    .px(px(28.))
                    .pt(px(24.))
                    .pb(px(20.))
                    .child(status_card)
                    .children(message)
                    .children(installation)
                    .child(appearance),
            )
            .child(footer)
    }
}

pub fn run() {
    let status = load_status(None);
    // Quick, best-effort check so the window can offer a newer release.
    let update = update::check_quiet();

    let platform = gpui_platform_windows::WindowsPlatform::new(false)
        .expect("failed to initialize the Windows platform");
    Application::with_platform(Rc::new(platform)).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.), px(560.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("FileZilla Dark Mode Patcher".into()),
                    ..Default::default()
                }),
                // The layout is made for this one size: no resize border and
                // no Maximise button.
                is_resizable: false,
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
