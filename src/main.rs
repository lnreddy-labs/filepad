#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod document;
pub mod formats;
pub mod session;
pub mod theme;
pub mod ui;
pub mod viewers;

use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;
use std::path::PathBuf;
use ui::FilepadApp;

fn main() {
    let initial_paths: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1200.0), px(780.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Filepad".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let paths = initial_paths.clone();
        cx.open_window(options, move |_window, cx| {
            cx.new(|cx| FilepadApp::new(paths, cx))
        })
        .detach_and_log_err(cx);
    });
}
