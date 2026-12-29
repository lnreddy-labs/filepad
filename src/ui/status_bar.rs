use crate::document::Document;
use crate::session::is_portable_mode;
use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};

pub type StatusBarAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;

pub struct StatusBarCallbacks {
    pub on_cycle_encoding: StatusBarAction,
    pub on_cycle_line_ending: StatusBarAction,
    pub on_cycle_kind: StatusBarAction,
    pub on_toggle_theme: StatusBarAction,
    pub on_toggle_find: StatusBarAction,
    pub on_reload_disk: StatusBarAction,
}

/// Optional Phase 0–3 status indicators (watch/live-reload, dev tools drawer, macro recording, portable override).
#[derive(Debug, Clone, Default)]
pub struct StatusBarExtra {
    pub watching_disk: bool,
    pub dev_drawer_open: bool,
    pub macro_recording: bool,
    pub portable_override: Option<bool>,
}

/// Optional Phase 0–3 status bar callbacks (Settings gear, Dev Drawer toggle, Live-Reload/Watch toggle).
#[derive(Default)]
pub struct StatusBarExtraCallbacks {
    pub on_open_settings: Option<StatusBarAction>,
    pub on_toggle_dev_drawer: Option<StatusBarAction>,
    pub on_toggle_watch: Option<StatusBarAction>,
}

/// Format document size/line/word metrics cleanly, distinguishing streaming windows from full files.
pub fn format_document_metrics(doc: &Document) -> String {
    let lines = doc.line_count();
    let line_label = if lines == 1 { "line" } else { "lines" };
    if doc.is_streaming {
        let total_size = Document::format_size_u64(doc.total_file_bytes);
        format!("Window: {lines} {line_label} | Total: {total_size}")
    } else {
        let words = doc.word_count();
        let word_label = if words == 1 { "word" } else { "words" };
        let size = Document::format_size_u64(doc.byte_len_u64());
        format!("{lines} {line_label} · {words} {word_label} · {size}")
    }
}

/// Backwards-compatible status bar entry point.
pub fn render_status_bar(
    doc: Option<&Document>,
    theme: &Theme,
    selection_chars: usize,
    externally_changed: bool,
    status_message: Option<&str>,
    cb: StatusBarCallbacks,
) -> AnyElement {
    render_status_bar_ex(
        doc,
        theme,
        selection_chars,
        externally_changed,
        status_message,
        StatusBarExtra::default(),
        cb,
        StatusBarExtraCallbacks::default(),
    )
}

/// Full Phase 0–3 status bar with O(1) line/word counts, 64-bit file sizes, explicit streaming
/// window vs total file label, Portable badge, Live-Reload/Watch pill, Dev Drawer toggle, and Settings gear.
#[allow(clippy::too_many_arguments)]
pub fn render_status_bar_ex(
    doc: Option<&Document>,
    theme: &Theme,
    selection_chars: usize,
    externally_changed: bool,
    status_message: Option<&str>,
    extra: StatusBarExtra,
    cb: StatusBarCallbacks,
    extra_cb: StatusBarExtraCallbacks,
) -> AnyElement {
    let on_cycle_encoding = cb.on_cycle_encoding;
    let on_cycle_line_ending = cb.on_cycle_line_ending;
    let on_cycle_kind = cb.on_cycle_kind;
    let on_toggle_theme = cb.on_toggle_theme;
    let on_toggle_find = cb.on_toggle_find;
    let on_reload_disk = cb.on_reload_disk;

    let portable = extra.portable_override.unwrap_or_else(is_portable_mode);
    let sep = || div().text_xs().text_color(theme.border).child("·");

    let mut left = div().flex().flex_row().items_center().gap(px(8.0));

    if portable {
        left = left.child(
            div()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.accent)
                .text_xs()
                .text_color(theme.text_accent)
                .child("Portable"),
        );
    }

    if extra.macro_recording {
        left = left.child(
            div()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.error)
                .text_xs()
                .text_color(theme.error)
                .child("● REC"),
        );
    }

    if let Some(doc) = doc {
        let mut pos = format!("Ln {}, Col {}", doc.cursor_line + 1, doc.cursor_col + 1);
        let cursors = doc.cursor_count();
        if cursors > 1 {
            pos.push_str(&format!(" · {cursors} cursors"));
        }
        if selection_chars > 0 {
            pos.push_str(&format!(" · {selection_chars} sel"));
        }
        let bookmark_count = doc.bookmarks.len();
        if bookmark_count > 0 {
            pos.push_str(&format!(" · {bookmark_count} ★"));
        }
        let meta = format_document_metrics(doc);

        left = left
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .child(SharedString::from(pos)),
            )
            .child(sep())
            .child(
                div()
                    .text_xs()
                    .text_color(if doc.is_streaming {
                        theme.text_secondary
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .child(SharedString::from(meta)),
            );
    }

    let center = if externally_changed {
        Some(
            div()
                .id("sb-reload-disk")
                .px(px(8.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme.warning)
                .bg(theme.bg_elevated)
                .text_xs()
                .text_color(theme.warning)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_tab_hover))
                .on_click(move |ev, window, cx| on_reload_disk(ev, window, cx))
                .child("Modified on disk · Reload")
                .into_any_element(),
        )
    } else {
        status_message.filter(|m| !m.is_empty()).map(|msg| {
            div()
                .text_xs()
                .text_color(theme.text_secondary)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(msg.to_string()))
                .into_any_element()
        })
    };

    let mut right = div().flex().flex_row().items_center().gap(px(6.0));

    // Live-Reload / Watch status pill
    if extra.watching_disk || extra_cb.on_toggle_watch.is_some() {
        let watch_label = if extra.watching_disk {
            "● Watch"
        } else {
            "Watch"
        };
        let watch_pill = div()
            .id("sb-watch")
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(3.0))
            .text_xs()
            .whitespace_nowrap()
            .bg(if extra.watching_disk {
                theme.bg_elevated
            } else {
                theme.bg_status_bar
            })
            .text_color(if extra.watching_disk {
                theme.success
            } else {
                theme.text_muted
            });
        let watch_pill = if let Some(handler) = extra_cb.on_toggle_watch {
            watch_pill
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
        } else {
            watch_pill
        };
        right = right.child(watch_pill.child(watch_label)).child(sep());
    }

    if let Some(doc) = doc {
        right = right
            .child(
                div()
                    .id("sb-encoding")
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(theme.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_encoding(ev, window, cx))
                    .child(SharedString::from(doc.encoding.label())),
            )
            .child(sep())
            .child(
                div()
                    .id("sb-eol")
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(theme.text_muted)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_line_ending(ev, window, cx))
                    .child(SharedString::from(doc.line_ending.label())),
            )
            .child(sep())
            .child(
                div()
                    .id("sb-kind")
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .whitespace_nowrap()
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_kind(ev, window, cx))
                    .child(SharedString::from(doc.kind.label())),
            )
            .child(sep());
    }

    // Dev Drawer toggle pill
    let dev_pill = {
        let base = div()
            .id("sb-dev-drawer")
            .px(px(5.0))
            .py(px(1.0))
            .rounded(px(3.0))
            .text_xs()
            .whitespace_nowrap()
            .when(extra.dev_drawer_open, |el| el.bg(theme.bg_elevated))
            .text_color(if extra.dev_drawer_open {
                theme.text_accent
            } else {
                theme.text_muted
            });
        if let Some(handler) = extra_cb.on_toggle_dev_drawer {
            base.cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child("Dev Tools")
        } else {
            base.opacity(0.65).child("Dev Tools")
        }
    };

    // Clickable Settings gear button
    let settings_gear = {
        let base = div()
            .id("sb-settings")
            .px(px(4.0))
            .rounded(px(3.0))
            .text_xs()
            .text_color(theme.text_muted);
        if let Some(handler) = extra_cb.on_open_settings {
            base.cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child("⚙")
        } else {
            base.opacity(0.65).child("⚙")
        }
    };

    right = right
        .child(dev_pill)
        .child(sep())
        .child(
            div()
                .id("sb-find")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_find(ev, window, cx))
                .child("Find"),
        )
        .child(sep())
        .child(
            div()
                .id("sb-theme")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_xs()
                .whitespace_nowrap()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_theme(ev, window, cx))
                .child(SharedString::from(theme.kind.label())),
        )
        .child(sep())
        .child(settings_gear);

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(24.0))
        .w_full()
        .px(px(12.0))
        .bg(theme.bg_status_bar)
        .border_t_1()
        .border_color(theme.border_subtle)
        .child(left);

    if let Some(c) = center {
        bar = bar.child(c);
    }

    bar.child(right).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Encoding, FileKind, LineEnding};
    use std::path::PathBuf;

    #[test]
    fn streaming_metrics_show_window_and_total_size_clearly() {
        let doc = Document::from_streaming(
            1,
            PathBuf::from("huge.log"),
            2_147_483_648, // 2.0 GiB
            "line1\nline2\nline3".to_string(),
            17,
            FileKind::Log,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        let label = format_document_metrics(&doc);
        assert!(
            label.starts_with("Window: 3 lines | Total: "),
            "got: {label}"
        );
        assert!(label.contains("GB"), "got: {label}");
    }

    #[test]
    fn normal_metrics_use_o1_counts_and_u64_size() {
        let mut doc = Document::new_untitled(1);
        doc.set_text("hello world\nsecond line".to_string());
        let label = format_document_metrics(&doc);
        assert_eq!(label, "2 lines · 4 words · 23 B");
    }
}
