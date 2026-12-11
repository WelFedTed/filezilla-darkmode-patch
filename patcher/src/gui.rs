//! The patcher window. For now it shows the same status as `status`; the
//! Patch / Unpatch buttons arrive with the add-on.

use crate::engine::{self, compat::CompatList, Status};
use crate::update;
use gpui::prelude::*;
use gpui::{
    div, px, rgb, size, App, Application, Bounds, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions,
};
use std::rc::Rc;

struct PatcherWindow {
    status: Result<Status, String>,
    update: Option<update::Available>,
}

fn row(label: &'static str, value: impl Into<SharedString>) -> impl IntoElement {
    div()
        .flex()
        .gap_3()
        .child(div().w(px(150.)).text_color(rgb(0x9a9a9a)).child(label))
        .child(div().child(value.into()))
}

impl Render for PatcherWindow {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.status {
            Err(msg) => div().text_color(rgb(0xff8080)).child(msg.clone()),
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
                        if st.patched {
                            "installed"
                        } else {
                            "not installed"
                        },
                    ))
                    .child(row(
                        "FileZilla running",
                        if st.running { "yes" } else { "no" },
                    ))
            }
        };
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
            .children(self.update.as_ref().map(|u| {
                div().text_color(rgb(0x4ec9b0)).child(format!(
                    "Update available: {} (you have {}). Run  filezilla-darkmode-patcher update  to install it.",
                    u.version, u.current
                ))
            }))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x7a7a7a))
                    .child(format!("Patcher v{}", engine::PATCHER_VERSION)),
            )
    }
}

pub fn run() {
    let list = CompatList::embedded();
    let status = engine::locate(None)
        .map(|install| engine::status(&install, &list))
        .map_err(|e| e.to_string());
    // Quick, best-effort check so the window can note a newer release.
    let update = update::check_quiet();

    let platform = gpui_platform_windows::WindowsPlatform::new(false)
        .expect("failed to initialize the Windows platform");
    Application::with_platform(Rc::new(platform)).run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.), px(360.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("FileZilla Dark Mode Patcher".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| PatcherWindow { status, update }),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
