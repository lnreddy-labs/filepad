use crate::document::Document;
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

pub fn render_status_bar(
    doc: Option<&Document>,
    theme: &Theme,
    selection_chars: usize,
    externally_changed: bool,
    status_message: Option<&str>,
    cb: StatusBarCallbacks,
) -> AnyElement {
    let on_cycle_encoding = cb.on_cycle_encoding;
    let on_cycle_line_ending = cb.on_cycle_line_ending;
    let on_cycle_kind = cb.on_cycle_kind;
    let on_toggle_theme = cb.on_toggle_theme;
    let on_toggle_find = cb.on_toggle_find;
    let on_reload_disk = cb.on_reload_disk;

    let sep = || div().text_xs().text_color(theme.border).child("·");

    let left = if let Some(doc) = doc {
        let mut pos = format!("Ln {}, Col {}", doc.cursor_line + 1, doc.cursor_col + 1);
        let cursors = doc.cursor_count();
        if cursors > 1 {
            pos.push_str(&format!(" · {cursors} cursors"));
        }
        if selection_chars > 0 {
            pos.push_str(&format!(" · {selection_chars} sel"));
        }
        let lines = doc.line_count();
        let line_label = if lines == 1 { "line" } else { "lines" };
        let words = doc.word_count();
        let word_label = if words == 1 { "word" } else { "words" };
        let size = Document::format_size(doc.byte_len());
        let meta = format!("{lines} {line_label} · {words} {word_label} · {size}");

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(pos)),
            )
            .child(sep())
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(meta)),
            )
    } else {
        div()
    };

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

    let mut right = div().flex().flex_row().items_center().gap(px(8.0));

    if let Some(doc) = doc {
        right = right
            .child(
                div()
                    .id("sb-encoding")
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .text_xs()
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
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_kind(ev, window, cx))
                    .child(SharedString::from(doc.kind.label())),
            )
            .child(sep());
    }

    right = right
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
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_theme(ev, window, cx))
                .child(SharedString::from(theme.kind.label())),
        );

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
