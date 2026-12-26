use crate::theme::Theme;
use gpui::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba,
};
use std::path::{Path, PathBuf};

fn relative_display(path: &Path, root: Option<&Path>) -> String {
    if let Some(root) = root {
        if let Ok(rel) = path.strip_prefix(root) {
            return rel.display().to_string();
        }
    }
    path.display().to_string()
}

fn fuzzy_score(haystack: &str, query: &str) -> Option<i32> {
    let h_lower = haystack.to_ascii_lowercase();
    let h_chars: Vec<char> = h_lower.chars().collect();
    let q_chars: Vec<char> = query.chars().collect();
    if q_chars.is_empty() {
        return Some(0);
    }

    let mut score = 0i32;
    let mut qi = 0usize;
    let mut prev: Option<usize> = None;

    for (i, &hc) in h_chars.iter().enumerate() {
        if qi < q_chars.len() && hc == q_chars[qi] {
            score += 10;
            if i == 0 || matches!(h_chars[i - 1], '/' | '\\' | '_' | '-' | '.' | ' ') {
                score += 15;
            }
            if prev == Some(i.wrapping_sub(1)) {
                score += 12;
            }
            prev = Some(i);
            qi += 1;
        }
    }

    if qi != q_chars.len() {
        return None;
    }
    if h_lower.contains(query) {
        score += 40;
    }
    score -= (h_chars.len() as i32) / 4;
    Some(score)
}

pub fn filter_quick_open_files(files: &[PathBuf], root: Option<&Path>, query: &str) -> Vec<PathBuf> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return files.iter().take(60).cloned().collect();
    }

    let mut scored: Vec<(i32, usize, PathBuf)> = files
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| {
            let rel = relative_display(path, root);
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&rel);
            let name_score = fuzzy_score(name, &q).map(|s| s + 20);
            let path_score = fuzzy_score(&rel, &q);
            name_score.or(path_score).map(|s| (s, idx, path.clone()))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(60).map(|(_, _, p)| p).collect()
}

pub fn render_quick_open<FSelect, FClose>(
    query: &str,
    files: &[PathBuf],
    root: Option<&Path>,
    selected_index: usize,
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(PathBuf, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let items = filter_quick_open_files(files, root, query);
    let active_idx = if items.is_empty() {
        0
    } else {
        selected_index.min(items.len() - 1)
    };
    let on_select = std::rc::Rc::new(on_select);

    let caret = || {
        div()
            .w(px(1.5))
            .h(px(16.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };

    let query_box = if query.is_empty() {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .child(caret())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_muted)
                    .child("Search files by name…"),
            )
    } else {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .text_color(theme.text_primary)
            .child(SharedString::from(query.to_string()))
            .child(caret())
    };

    let mut list = div()
        .id("quick-open-list")
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(340.0))
        .overflow_y_scroll()
        .py(px(4.0));

    if items.is_empty() {
        list = list.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching files"),
        );
    } else {
        for (idx, path) in items.into_iter().enumerate() {
            let is_selected = idx == active_idx;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let parent = relative_display(&path, root);
            let path_clone = path.clone();
            let handler = on_select.clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("quick-open-item-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .w_full()
                    .px(px(14.0))
                    .py(px(7.0))
                    .bg(if is_selected {
                        theme.accent
                    } else {
                        theme.bg_elevated
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        if is_selected {
                            s.bg(theme.accent_hover)
                        } else {
                            s.bg(theme.bg_tab_hover)
                        }
                    })
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        handler(path_clone.clone(), window, cx);
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(if is_selected {
                                theme.text_inverse
                            } else {
                                theme.text_primary
                            })
                            .child(SharedString::from(name)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(if is_selected {
                                theme.text_inverse
                            } else {
                                theme.text_muted
                            })
                            .child(SharedString::from(parent)),
                    ),
            );
        }
    }

    div()
        .id("quick-open-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(56.0))
        .bg(rgba(0x00000066))
        .on_click(on_close)
        .child(
            div()
                .id("quick-open-panel")
                .flex()
                .flex_col()
                .w(px(540.0))
                .rounded(px(8.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_focus)
                .overflow_hidden()
                .on_click(|_ev, _w, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(10.0))
                        .bg(theme.bg_input)
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_accent)
                                .child("Open"),
                        )
                        .child(query_box),
                )
                .child(list),
        )
        .into_any_element()
}
