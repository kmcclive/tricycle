//! Tricycle desktop front-end built on GPUI.
//!
//! Module layout:
//! - `app`     root view, state and event handlers
//! - `views`   composed sections (source, settings, queue, header/status bar)
//! - `widgets` small reusable widgets (buttons, chips, sliders, toggles)
//! - `model`   UI domain types (later bridged to `tricycle-core`)
//! - `theme`   dark palette
//! - `i18n`    English/French strings

mod app;
mod ffmpeg;
mod i18n;
mod source_input;
mod theme;
mod views;
mod widgets;

use app::TricycleApp;
use gpui::{App, Bounds, WindowBounds, WindowOptions, px, size, prelude::*};
use gpui_platform::application;

fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1180.0), px(780.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Tricycle".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(940.0), px(600.0))),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| TricycleApp::new(window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
