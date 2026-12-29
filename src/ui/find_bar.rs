use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, Bounds, ClickEvent, Font, FontFeatures, FontStyle, FontWeight, IntoElement,
    MouseButton, ParentElement, Pixels, SharedString, Styled, TextRun, canvas, div, prelude::*, px,
};
use std::cell::Cell;
use std::rc::Rc;

pub type FindBarAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type FindBarFocusAction = Box<dyn Fn(Option<usize>, &mut gpui::Window, &mut gpui::App)>;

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

/// Optional extended state for Phase 0–3 Find/Replace capabilities.
#[derive(Debug, Clone, Default)]
pub struct FindBarExtra<'a> {
    pub regex_error: Option<&'a str>,
    pub truncated: bool,
    pub find_in_selection: bool,
    pub preserve_case: bool,
    pub search_all_tabs: bool,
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

/// Optional extended callbacks for clickable inputs, selection scope, preserve case,
/// bookmarking all matches, and searching all open tabs.
#[derive(Default)]
pub struct FindBarExtraCallbacks {
    pub on_focus_find: Option<FindBarFocusAction>,
    pub on_focus_replace: Option<FindBarFocusAction>,
    pub on_toggle_in_selection: Option<FindBarAction>,
    pub on_toggle_preserve_case: Option<FindBarAction>,
    pub on_mark_all_matches: Option<FindBarAction>,
    pub on_toggle_all_tabs: Option<FindBarAction>,
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    let before: String = chars[..idx].iter().collect();
    let after: String = chars[idx..].iter().collect();
    (before, after)
}

fn byte_to_char(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    if s.is_char_boundary(clamped) {
        s[..clamped].chars().count()
    } else {
        s.char_indices().take_while(|&(i, _)| i < clamped).count()
    }
}

fn click_x_to_cursor_col(
    ev_x: f32,
    bounds: Option<Bounds<Pixels>>,
    text: &str,
    theme: &Theme,
    window: &gpui::Window,
) -> usize {
    if text.is_empty() {
        return 0;
    }
    let Some(b) = bounds else {
        return text.chars().count();
    };
    let rel_x = ev_x - f32::from(b.origin.x) - 8.0;
    if rel_x <= 0.0 {
        return 0;
    }
    let font = Font {
        family: SharedString::from(font_family_fallback("")),
        features: FontFeatures::default(),
        fallbacks: None,
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let sample = SharedString::from(text.to_string());
    let run = TextRun {
        len: sample.len(),
        font,
        color: theme.text_primary.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(sample, px(12.0), &[run], None);
    let byte_idx = shaped.closest_index_for_x(px(rel_x));
    byte_to_char(text, byte_idx)
}

/// Format match count badge, handling empty query, zero hits, and the 50,000+ truncation cap.
pub fn format_match_count_label(
    query: &str,
    match_index: usize,
    match_count: usize,
    truncated: bool,
) -> String {
    if query.is_empty() {
        "0 / 0".to_string()
    } else if match_count == 0 {
        "No results".to_string()
    } else if truncated {
        format!("{} / 50,000+", match_index + 1)
    } else {
        format!("{} / {}", match_index + 1, match_count)
    }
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
        .whitespace_nowrap()
        .on_click(move |ev, window, cx| handler(ev, window, cx))
        .child(label)
        .into_any_element()
}

fn optional_toggle_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    theme: &Theme,
    handler: Option<FindBarAction>,
) -> AnyElement {
    let base = div()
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
        .whitespace_nowrap();
    if let Some(cb) = handler {
        base.cursor_pointer()
            .hover(|s| {
                if active {
                    s
                } else {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                }
            })
            .on_click(move |ev, window, cx| cb(ev, window, cx))
            .child(label)
            .into_any_element()
    } else {
        base.opacity(0.65).child(label).into_any_element()
    }
}

/// Backwards-compatible Find/Replace bar entry point.
pub fn render_find_bar(state: FindBarState<'_>, cb: FindBarCallbacks) -> AnyElement {
    render_find_bar_ex(
        state,
        FindBarExtra::default(),
        cb,
        FindBarExtraCallbacks::default(),
    )
}

/// Full-featured Find/Replace bar with clickable inputs + exact cursor placement,
/// regex syntax error banner, `50,000+` truncation display, Find in Selection,
/// Preserve Case, Mark All Matches, and All Open Tabs toggles.
pub fn render_find_bar_ex(
    state: FindBarState<'_>,
    extra: FindBarExtra<'_>,
    cb: FindBarCallbacks,
    extra_cb: FindBarExtraCallbacks,
) -> AnyElement {
    let theme = state.theme;

    // Detect regex syntax error automatically if caller enabled regex without passing `extra.regex_error`.
    let computed_regex_err: Option<String> = if extra.regex_error.is_some() {
        None
    } else if state.use_regex && !state.query.is_empty() {
        regex::Regex::new(state.query).err().map(|e| e.to_string())
    } else {
        None
    };
    let active_regex_err: Option<&str> = extra.regex_error.or(computed_regex_err.as_deref());

    let count_label = if active_regex_err.is_some() {
        "Invalid regex".to_string()
    } else {
        format_match_count_label(
            state.query,
            state.match_index,
            state.match_count,
            extra.truncated,
        )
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

    // Clickable Find input with painted bounds probe for accurate cursor positioning
    let find_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let fb_canvas = find_bounds.clone();
    let find_probe = canvas(
        move |bounds, _w, _cx| fb_canvas.set(Some(bounds)),
        |_b, (), _w, _cx| {},
    )
    .absolute()
    .inset_0();
    let find_text_owned = state.query.to_string();
    let theme_copy = *theme;
    let on_focus_find = extra_cb.on_focus_find;

    let find_input = div()
        .id("find-query-input")
        .relative()
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .max_w(px(340.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if active_regex_err.is_some() {
            theme.error
        } else if find_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .overflow_hidden()
        .cursor_text()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            if let Some(ref handler) = on_focus_find {
                let col = click_x_to_cursor_col(
                    f32::from(ev.position.x),
                    find_bounds.get(),
                    &find_text_owned,
                    &theme_copy,
                    window,
                );
                handler(Some(col), window, cx);
            }
        })
        .child(find_probe)
        .child(render_input_content(
            state.query,
            state.query_cursor,
            "Type to search…",
            find_focused,
            theme,
        ));

    let find_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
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
                .w(px(40.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("Find:"),
        )
        .child(find_input)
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
        .child(optional_toggle_chip(
            "find-in-selection",
            "In Sel",
            extra.find_in_selection,
            theme,
            extra_cb.on_toggle_in_selection,
        ))
        .child(optional_toggle_chip(
            "find-all-tabs",
            "All Tabs",
            extra.search_all_tabs,
            theme,
            extra_cb.on_toggle_all_tabs,
        ))
        .child(
            div()
                .min_w(px(64.0))
                .px(px(2.0))
                .text_xs()
                .whitespace_nowrap()
                .text_color(
                    if active_regex_err.is_some()
                        || (!state.query.is_empty() && state.match_count == 0)
                    {
                        theme.error
                    } else if extra.truncated {
                        theme.warning
                    } else {
                        theme.text_secondary
                    },
                )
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
        .child(optional_toggle_chip(
            "find-mark-all",
            "Mark All",
            false,
            theme,
            extra_cb.on_mark_all_matches,
        ))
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
                .hover(|s| {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                })
                .on_click(move |ev, window, cx| on_open_find_in_files(ev, window, cx))
                .child("In Files"),
        )
        .child(
            div()
                .id("find-clear")
                .px(px(6.0))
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
        let repl_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let rb_canvas = repl_bounds.clone();
        let repl_probe = canvas(
            move |bounds, _w, _cx| rb_canvas.set(Some(bounds)),
            |_b, (), _w, _cx| {},
        )
        .absolute()
        .inset_0();
        let repl_text_owned = state.replace_text.to_string();
        let on_focus_replace = extra_cb.on_focus_replace;

        let replace_input = div()
            .id("find-replace-input")
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .max_w(px(340.0))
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
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                cx.stop_propagation();
                if let Some(ref handler) = on_focus_replace {
                    let col = click_x_to_cursor_col(
                        f32::from(ev.position.x),
                        repl_bounds.get(),
                        &repl_text_owned,
                        &theme_copy,
                        window,
                    );
                    handler(Some(col), window, cx);
                }
            })
            .child(repl_probe)
            .child(render_input_content(
                state.replace_text,
                state.replace_cursor,
                "Replace with…",
                replace_focused,
                theme,
            ));

        let replace_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(32.0))
            .w_full()
            .px(px(10.0))
            .pb(px(2.0))
            .child(div().w(px(18.0)))
            .child(
                div()
                    .w(px(40.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("Repl:"),
            )
            .child(replace_input)
            .child(optional_toggle_chip(
                "find-preserve-case",
                "Preserve Case",
                extra.preserve_case,
                theme,
                extra_cb.on_toggle_preserve_case,
            ))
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
                    .hover(|s| {
                        s.border_color(theme.border_focus)
                            .text_color(theme.text_primary)
                    })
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
                    .hover(|s| {
                        s.border_color(theme.border_focus)
                            .text_color(theme.text_primary)
                    })
                    .on_click(move |ev, window, cx| on_replace_all(ev, window, cx))
                    .child("All"),
            );
        container = container.child(replace_row);
    }

    if let Some(err_msg) = active_regex_err {
        let single_line_err = err_msg
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        container = container.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .w_full()
                .px(px(14.0))
                .py(px(4.0))
                .bg(theme.bg_input)
                .border_t_1()
                .border_color(theme.error)
                .text_xs()
                .text_color(theme.error)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(format!(
                    "Regex error: {single_line_err}"
                ))),
        );
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_count_label_handles_empty_zero_normal_and_truncated() {
        assert_eq!(format_match_count_label("", 0, 0, false), "0 / 0");
        assert_eq!(format_match_count_label("foo", 0, 0, false), "No results");
        assert_eq!(format_match_count_label("foo", 2, 10, false), "3 / 10");
        assert_eq!(
            format_match_count_label("a", 0, 50_000, true),
            "1 / 50,000+"
        );
    }
}
