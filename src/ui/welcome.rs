use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use std::path::PathBuf;
use std::rc::Rc;

fn primary_mod_prefix() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Cmd"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "Ctrl"
    }
}

pub fn render_welcome<FNew, FOpen, FRecent>(
    theme: &Theme,
    recent_files: &[PathBuf],
    recovered_count: usize,
    on_new: FNew,
    on_open: FOpen,
    on_open_recent: FRecent,
) -> AnyElement
where
    FNew: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FOpen: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FRecent: Fn(PathBuf, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let m = primary_mod_prefix();
    let shortcuts = [
        ("New Scratchpad", format!("{m}+N")),
        ("Open File", format!("{m}+O")),
        ("Quick Open (:line)", format!("{m}+P")),
        ("Find & Replace", format!("{m}+F")),
        ("Command Palette", format!("{m}+Shift+P")),
        ("Cycle Theme", format!("{m}+Shift+T")),
    ];

    let capabilities = [
        ("100% Offline", "Zero AI bloat, zero telemetry"),
        ("Scratchpads", "Auto-saved & auto-titled notes"),
        ("Built-in Diff", "Text & semantic JSON/YAML/TOML"),
        ("Data Viewers", "JSONL · Parquet · XLSX · SQLite"),
        ("Dev Tools", "JWT · Base64 · X.509 · SHA-256"),
        ("Huge Files", "GB-scale streaming & hex view"),
    ];

    let mut cap_grid = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_center()
        .gap(px(8.0))
        .max_w(px(540.0));

    for (title, desc) in capabilities {
        cap_grid = cap_grid.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .w(px(172.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .bg(theme.bg_surface)
                .border_1()
                .border_color(theme.border_subtle)
                .child(div().text_xs().text_color(theme.text_accent).child(title))
                .child(div().text_xs().text_color(theme.text_muted).child(desc)),
        );
    }

    let mut shortcut_list = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w(px(300.0))
        .pt(px(12.0))
        .border_t_1()
        .border_color(theme.border_subtle);

    for (label, key) in shortcuts {
        shortcut_list = shortcut_list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(label)),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(key)),
                ),
        );
    }

    let mut root = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .size_full()
        .gap(px(18.0))
        .px(px(24.0))
        .bg(theme.bg_app)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_2xl()
                        .text_color(theme.text_primary)
                        .child("Filepad"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child("Fast, 100% offline multi-format editor — zero AI bloat."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child("Drop any file here, open a folder, or start a scratchpad."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(
                    div()
                        .id("welcome-open")
                        .px(px(16.0))
                        .py(px(7.0))
                        .rounded(px(5.0))
                        .bg(theme.accent)
                        .text_xs()
                        .text_color(theme.text_inverse)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.accent_hover))
                        .on_click(on_open)
                        .child("Open File"),
                )
                .child(
                    div()
                        .id("welcome-new")
                        .px(px(16.0))
                        .py(px(7.0))
                        .rounded(px(5.0))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_elevated))
                        .on_click(on_new)
                        .child("New Scratchpad"),
                ),
        )
        .child(cap_grid);

    if recovered_count > 0 {
        let label = if recovered_count == 1 {
            "1 unsaved buffer recovered from last session.".to_string()
        } else {
            format!("{recovered_count} unsaved buffers recovered from last session.")
        };
        root = root.child(
            div()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(4.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.warning)
                .text_xs()
                .text_color(theme.warning)
                .child(SharedString::from(label)),
        );
    }

    if !recent_files.is_empty() {
        let on_open_recent = Rc::new(on_open_recent);
        let mut recent_list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w(px(380.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .pb(px(4.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("Recent Files"),
            );

        for (idx, path) in recent_files.iter().take(6).enumerate() {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let parent = path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let path_clone = path.clone();
            let handler = on_open_recent.clone();

            recent_list = recent_list.child(
                div()
                    .id(SharedString::from(format!("welcome-recent-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_elevated))
                    .on_click(move |_ev, window, cx| {
                        handler(path_clone.clone(), window, cx);
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(parent)),
                    ),
            );
        }

        root = root.child(recent_list);
    }

    root.child(shortcut_list).into_any_element()
}
