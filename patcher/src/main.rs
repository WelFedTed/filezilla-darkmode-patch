use gpui::prelude::*;
use gpui::{div, px, rgb, size, App, Bounds, Window, WindowBounds, WindowOptions};
use gpui_platform::application;

struct Patcher;

impl Render for Patcher {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .size_full()
            .justify_center()
            .items_center()
            .text_color(rgb(0xe0e0e0))
            .child("FileZilla Dark Mode Patcher")
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(640.), px(420.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| cx.new(|_| Patcher),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
