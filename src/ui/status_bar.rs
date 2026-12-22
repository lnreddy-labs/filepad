use crate::document::Document;
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub struct StatusBarCallbacks {
    pub on_cycle_encoding: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_cycle_line_ending: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_toggle_theme: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_toggle_find: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
}

pub fn render_status_bar(
    doc: Option<&Document>,
    theme: &Theme,
    status_message: Option<&str>,
    cb: StatusBarCallbacks,
) -> AnyElement {
    let on_cycle_encoding = cb.on_cycle_encoding;
    let on_cycle_line_ending = cb.on_cycle_line_ending;
    let on_toggle_theme = cb.on_toggle_theme;
    let on_toggle_find = cb.on_toggle_find;

    let left = if let Some(doc) = doc {
        let badge_color = theme.badge_color(&doc.kind);
        let pos = format!("Ln {}, Col {}", doc.cursor_line + 1, doc.cursor_col + 1);
        let counts = if doc.kind.is_binary() {
            format!("{} bytes (read-only)", doc.raw_bytes.len())
        } else {
            format!("{} lines  ·  {} words", doc.line_count(), doc.word_count())
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .text_xs()
                    .text_color(badge_color)
                    .child(SharedString::from(doc.kind.label())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(pos)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(counts)),
            )
    } else {
        div().flex().flex_row().items_center().child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Ready"),
        )
    };

    let center = status_message.map(|msg| {
        div()
            .text_xs()
            .text_color(theme.text_accent)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(SharedString::from(msg.to_string()))
    });

    let mut right = div().flex().flex_row().items_center().gap(px(10.0));

    if let Some(doc) = doc {
        let size_str = Document::format_size(doc.byte_len());
        right = right
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(size_str)),
            )
            .child(
                div()
                    .id("sb-encoding")
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_encoding(ev, window, cx))
                    .child(SharedString::from(doc.encoding.label())),
            )
            .child(
                div()
                    .id("sb-eol")
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_cycle_line_ending(ev, window, cx))
                    .child(SharedString::from(doc.line_ending.label())),
            );
    }

    right = right
        .child(
            div()
                .id("sb-find")
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .text_xs()
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_find(ev, window, cx))
                .child("Find"),
        )
        .child(
            div()
                .id("sb-theme")
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .text_xs()
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_theme(ev, window, cx))
                .child(SharedString::from(format!("Theme: {}", theme.kind.label()))),
        );

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(26.0))
        .w_full()
        .px(px(10.0))
        .bg(theme.bg_status_bar)
        .border_t_1()
        .border_color(theme.border)
        .child(left);

    if let Some(c) = center {
        bar = bar.child(c);
    }

    bar.child(right).into_any_element()
}
