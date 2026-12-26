use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};

pub type FindBarAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;

pub struct FindBarState<'a> {
    pub query: &'a str,
    pub query_cursor: usize,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
    pub replace_open: bool,
    pub replace_text: &'a str,
    pub replace_cursor: usize,
    pub active_input_is_replace: bool,
    pub match_index: usize,
    pub match_count: usize,
    pub theme: &'a Theme,
}

pub struct FindBarCallbacks {
    pub on_toggle_case: FindBarAction,
    pub on_toggle_whole_word: FindBarAction,
    pub on_toggle_regex: FindBarAction,
    pub on_toggle_replace: FindBarAction,
    pub on_replace_one: FindBarAction,
    pub on_replace_all: FindBarAction,
    pub on_prev: FindBarAction,
    pub on_next: FindBarAction,
    pub on_open_find_in_files: FindBarAction,
    pub on_close: FindBarAction,
    pub on_clear: FindBarAction,
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    let before: String = chars[..idx].iter().collect();
    let after: String = chars[idx..].iter().collect();
    (before, after)
}

fn render_input_content(
    text: &str,
    cursor: usize,
    placeholder: &'static str,
    show_caret: bool,
    theme: &Theme,
) -> AnyElement {
    let caret = || {
        div()
            .w(px(1.5))
            .h(px(14.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };

    if text.is_empty() {
        let mut row = div().flex().flex_row().items_center();
        if show_caret {
            row = row.child(caret());
        }
        return row
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(placeholder),
            )
            .into_any_element();
    }

    let (before, after) = split_at_char(text, cursor);
    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .whitespace_nowrap()
        .text_xs()
        .text_color(theme.text_primary);
    if !before.is_empty() {
        row = row.child(SharedString::from(before));
    }
    if show_caret {
        row = row.child(caret());
    }
    if !after.is_empty() {
        row = row.child(SharedString::from(after));
    }
    row.into_any_element()
}

fn toggle_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    theme: &Theme,
    handler: FindBarAction,
) -> AnyElement {
    div()
        .id(id)
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .border_1()
        .border_color(if active {
            theme.accent
        } else {
            theme.border_subtle
        })
        .bg(if active { theme.accent } else { theme.bg_input })
        .text_color(if active {
            theme.text_inverse
        } else {
            theme.text_secondary
        })
        .cursor_pointer()
        .on_click(move |ev, window, cx| handler(ev, window, cx))
        .child(label)
        .into_any_element()
}

pub fn render_find_bar(state: FindBarState<'_>, cb: FindBarCallbacks) -> AnyElement {
    let theme = state.theme;

    let count_label = if state.query.is_empty() {
        "0 / 0".to_string()
    } else if state.match_count == 0 {
        "No results".to_string()
    } else {
        format!("{} / {}", state.match_index + 1, state.match_count)
    };

    let on_toggle_case = cb.on_toggle_case;
    let on_toggle_whole_word = cb.on_toggle_whole_word;
    let on_toggle_regex = cb.on_toggle_regex;
    let on_toggle_replace = cb.on_toggle_replace;
    let on_replace_one = cb.on_replace_one;
    let on_replace_all = cb.on_replace_all;
    let on_prev = cb.on_prev;
    let on_next = cb.on_next;
    let on_open_find_in_files = cb.on_open_find_in_files;
    let on_close = cb.on_close;
    let on_clear = cb.on_clear;

    let find_focused = !state.active_input_is_replace;
    let replace_focused = state.active_input_is_replace;

    let find_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(34.0))
        .w_full()
        .px(px(10.0))
        .child(
            div()
                .id("find-toggle-replace")
                .flex()
                .items_center()
                .justify_center()
                .w(px(18.0))
                .h(px(22.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_toggle_replace(ev, window, cx))
                .child(if state.replace_open { "▾" } else { "▸" }),
        )
        .child(
            div()
                .w(px(44.0))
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
                .max_w(px(360.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(if find_focused {
                    theme.border_focus
                } else {
                    theme.border_subtle
                })
                .overflow_hidden()
                .child(render_input_content(
                    state.query,
                    state.query_cursor,
                    "Type to search…",
                    find_focused,
                    theme,
                )),
        )
        .child(toggle_chip(
            "find-case",
            "Aa",
            state.case_sensitive,
            theme,
            on_toggle_case,
        ))
        .child(toggle_chip(
            "find-whole-word",
            "ab",
            state.whole_word,
            theme,
            on_toggle_whole_word,
        ))
        .child(toggle_chip(
            "find-regex",
            ".*",
            state.use_regex,
            theme,
            on_toggle_regex,
        ))
        .child(
            div()
                .min_w(px(60.0))
                .px(px(2.0))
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
                .id("find-in-files")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(theme.border_subtle)
                .bg(theme.bg_input)
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .whitespace_nowrap()
                .hover(|s| s.border_color(theme.border_focus).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| on_open_find_in_files(ev, window, cx))
                .child("In Files"),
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
        );

    let mut container = div()
        .flex()
        .flex_col()
        .w_full()
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border)
        .child(find_row);

    if state.replace_open {
        let replace_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(32.0))
            .w_full()
            .px(px(10.0))
            .pb(px(2.0))
            .child(div().w(px(18.0)))
            .child(
                div()
                    .w(px(44.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("Repl:"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .max_w(px(360.0))
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_input)
                    .border_1()
                    .border_color(if replace_focused {
                        theme.border_focus
                    } else {
                        theme.border_subtle
                    })
                    .overflow_hidden()
                    .child(render_input_content(
                        state.replace_text,
                        state.replace_cursor,
                        "Replace with…",
                        replace_focused,
                        theme,
                    )),
            )
            .child(
                div()
                    .id("find-replace-one")
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .text_xs()
                    .bg(theme.bg_input)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme.border_focus).text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_replace_one(ev, window, cx))
                    .child("Replace"),
            )
            .child(
                div()
                    .id("find-replace-all")
                    .px(px(8.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .text_xs()
                    .bg(theme.bg_input)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .text_color(theme.text_secondary)
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme.border_focus).text_color(theme.text_primary))
                    .on_click(move |ev, window, cx| on_replace_all(ev, window, cx))
                    .child("All"),
            );
        container = container.child(replace_row);
    }

    container.into_any_element()
}
