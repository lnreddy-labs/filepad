#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

pub mod document;
pub mod formats;
pub mod session;
pub mod theme;
pub mod ui;
pub mod viewers;
pub mod watcher;

use document::Document;
use gpui::{App, Bounds, Window, WindowBounds, WindowOptions, point, prelude::*, px, size};
use gpui_platform::application;
use session::{
    CliArgs, FileOpenTarget, IpcListenerHandle, IpcMessage, format_cli_help, has_portable_marker,
    load_session, parse_cli_args, set_portable_mode, start_ipc_listener,
    try_send_to_running_instance,
};
use std::io::Read;
use std::path::PathBuf;
use std::sync::mpsc;
use ui::{FilepadApp, LaunchConfig};

const MAX_STDIN_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_WINDOW_WIDTH: f32 = 1200.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 780.0;

fn restore_or_default_bounds(cx: &App) -> Bounds<gpui::Pixels> {
    let session = load_session();
    if let Some([x, y, w, h]) = session.window_bounds
        && w.is_finite()
        && h.is_finite()
        && x.is_finite()
        && y.is_finite()
        && w >= 480.0
        && h >= 320.0
        && w <= 16_384.0
        && h <= 16_384.0
    {
        return Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
    }
    Bounds::centered(
        None,
        size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
        cx,
    )
}

fn wire_window_close_guard(window: &Window, entity: gpui::Entity<FilepadApp>, cx: &App) {
    window.on_window_should_close(cx, move |window, cx| {
        let bounds = window.bounds();
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        entity.update(cx, |app, cx| app.handle_window_should_close(rect, cx))
    });
}

/// Open a new FilePad GPUI window, optionally seeded with pre-existing `Document`s
/// (used by "New Window" and "Move Tab to New Window").
pub fn open_filepad_window(cx: &mut App, initial_docs: Vec<Document>) {
    let bounds = Bounds::centered(
        None,
        size(px(DEFAULT_WINDOW_WIDTH), px(DEFAULT_WINDOW_HEIGHT)),
        cx,
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("Filepad".into()),
            ..Default::default()
        }),
        ..Default::default()
    };

    cx.open_window(options, move |window, cx| {
        let entity = cx.new(|cx| FilepadApp::new_secondary_window(initial_docs, cx));
        wire_window_close_guard(window, entity.clone(), cx);
        entity
    })
    .detach_and_log_err(cx);
}

fn parse_file_url_to_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
    {
        let decoded =
            crate::formats::text_nav::url_decode(rest).unwrap_or_else(|_| rest.to_string());
        #[cfg(target_os = "windows")]
        let normalized = decoded.strip_prefix('/').unwrap_or(&decoded).to_string();
        #[cfg(not(target_os = "windows"))]
        let normalized = decoded;
        if normalized.is_empty() {
            None
        } else {
            Some(PathBuf::from(normalized))
        }
    } else {
        Some(PathBuf::from(trimmed))
    }
}

fn read_stdin_buffer() -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut handle = std::io::stdin().take(MAX_STDIN_BYTES);
    match handle.read_to_end(&mut buf) {
        Ok(_) => Some(buf),
        Err(_) => None,
    }
}

fn main() {
    let cli: CliArgs = match parse_cli_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(err) => {
            eprintln!(
                "Error: {err}\n\n{}",
                format_cli_help(env!("CARGO_PKG_VERSION"))
            );
            std::process::exit(2);
        }
    };

    if cli.show_help {
        println!("{}", format_cli_help(env!("CARGO_PKG_VERSION")));
        return;
    }

    if cli.show_version {
        println!("filepad {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    // Activate portable mode when `--portable` is passed OR a portable marker file sits next to the exe.
    let marker_portable = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(has_portable_marker))
        .unwrap_or(false);
    if cli.portable || marker_portable {
        set_portable_mode(true);
    }

    // Read stdin if explicit `-` was provided.
    let stdin_bytes = if cli.read_stdin {
        read_stdin_buffer()
    } else {
        None
    };

    // Single-Instance IPC handoff unless `--new-window` or stdin piping is requested.
    if !cli.new_window && stdin_bytes.is_none() {
        let forwarded = if let Some((ref left, ref right)) = cli.diff_pair {
            try_send_to_running_instance(&IpcMessage::OpenDiff {
                left: left.clone(),
                right: right.clone(),
            })
        } else if !cli.targets.is_empty() {
            try_send_to_running_instance(&IpcMessage::OpenFiles {
                targets: cli.targets.clone(),
                read_only: cli.read_only,
            })
        } else {
            false
        };
        if forwarded {
            return;
        }
    }

    let (ipc_tx, ipc_rx) = mpsc::channel::<IpcMessage>();

    // Start single-instance listener when running as primary window (keep handle alive until exit).
    let _ipc_guard: Option<IpcListenerHandle> = if !cli.new_window {
        let tx = ipc_tx.clone();
        start_ipc_listener(move |msg| {
            let _ = tx.send(msg);
        })
        .ok()
    } else {
        None
    };

    let url_tx = ipc_tx;
    let app = application();
    app.on_open_urls(move |urls| {
        let targets: Vec<FileOpenTarget> = urls
            .into_iter()
            .filter_map(|u| parse_file_url_to_path(&u))
            .map(|path| FileOpenTarget {
                path,
                line: None,
                col: None,
            })
            .collect();
        if !targets.is_empty() {
            let _ = url_tx.send(IpcMessage::OpenFiles {
                targets,
                read_only: false,
            });
        }
    });

    let launch = LaunchConfig {
        targets: cli.targets,
        diff_pair: cli.diff_pair,
        read_only: cli.read_only,
        stdin_bytes,
        ipc_rx: Some(ipc_rx),
        restore_session: true,
    };

    let mut launch_opt = Some(launch);
    app.run(move |cx: &mut App| {
        let bounds = restore_or_default_bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some("Filepad".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        let cfg = launch_opt.take().unwrap_or_default();
        cx.open_window(options, move |window, cx| {
            let entity = cx.new(|cx| FilepadApp::new_with_launch(cfg, cx));
            wire_window_close_guard(window, entity.clone(), cx);
            entity
        })
        .detach_and_log_err(cx);
    });
}
