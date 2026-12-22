use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub struct FindBarState<'a> {
    pub query: &'a str,
    pub case_sensitive: bool,
    pub match_index: usize,
    pub match_count: usize,
    pub theme: &'a Theme,
}

pub struct FindBarCallbacks {
    pub on_toggle_case: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_prev: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_next: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_close: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_clear: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
}

pub fn render_find_bar(state: FindBarState<'_>, cb: FindBarCallbacks) -> AnyElement {
    let theme = state.theme;
    let query_display = if state.query.is_empty() {
        SharedString::from("Type to search…")
    } else {
        SharedString::from(state.query.to_string())
    };
    let query_color = if state.query.is_empty() {
        theme.text_muted
    } else {
        theme.text_primary
    };

    let count_label = if state.query.is_empty() {
        "0 / 0".to_string()
    } else if state.match_count == 0 {
        "No results".to_string()
    } else {
        format!("{} / {}", state.match_index + 1, state.match_count)
    };

    let on_toggle_case = cb.on_toggle_case;
    let on_prev = cb.on_prev;
    let on_next = cb.on_next;
    let on_close = cb.on_close;
    let on_clear = cb.on_clear;

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(36.0))
        .w_full()
        .px(px(10.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Find:"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .max_w(px(380.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_focus)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_xs()
                .text_color(query_color)
                .child(query_display),
        )
        .child(
            div()
                .id("find-case")
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if state.case_sensitive {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if state.case_sensitive {
                    theme.accent
                } else {
                    theme.bg_input
                })
                .text_color(if state.case_sensitive {
                    theme.text_inverse
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |ev, window, cx| on_toggle_case(ev, window, cx))
                .child("Aa"),
        )
        .child(
            div()
                .min_w(px(64.0))
                .text_xs()
                .text_color(if !state.query.is_empty() && state.match_count == 0 {
                    theme.error
                } else {
                    theme.text_secondary
                })
                .child(SharedString::from(count_label)),
        )
        .child(
            div()
                .id("find-prev")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| on_prev(ev, window, cx))
                .child("↑"),
        )
        .child(
            div()
                .id("find-next")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| on_next(ev, window, cx))
                .child("↓"),
        )
        .child(
            div()
                .id("find-clear")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_clear(ev, window, cx))
                .child("Clear"),
        )
        .child(
            div()
                .id("find-close")
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_close(ev, window, cx))
                .child("×"),
        )
        .into_any_element()
}
