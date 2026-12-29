use crate::document::TabState;
use crate::theme::Theme;
use gpui::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const VISIBLE_QUICK_OPEN_ROWS: usize = 11;

/// Unified candidate entry in Quick Open: either an already-open tab/scratchpad or a disk file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickOpenEntry {
    OpenTab {
        tab_index: usize,
        title: String,
        subtitle: String,
        is_scratchpad: bool,
    },
    File(PathBuf),
}

/// Split a Quick Open query like `"workspace.rs:142"` or `":42"` into `(file_query, Some(142))`,
/// preserving Windows drive prefixes like `"C:\\src\\main.rs:10"`.
pub fn parse_quick_open_query(raw: &str) -> (&str, Option<usize>) {
    let trimmed = raw.trim();
    if let Some(colon_idx) = trimmed.rfind(':') {
        // Avoid treating a Windows drive letter colon (`C:` or `C:\...`) as a line separator.
        let is_drive_colon = colon_idx == 1
            && trimmed
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic);
        if !is_drive_colon {
            let suffix = &trimmed[colon_idx + 1..];
            if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(line_no) = suffix.parse::<usize>()
                    && line_no > 0
                {
                    return (trimmed[..colon_idx].trim(), Some(line_no));
                }
            } else if suffix.is_empty() && colon_idx > 0 {
                // User just typed trailing `:` (about to type line number)
                return (trimmed[..colon_idx].trim(), None);
            }
        }
    }
    (trimmed, None)
}

fn relative_display(path: &Path, root: Option<&Path>) -> String {
    if let Some(root) = root
        && let Ok(rel) = path.strip_prefix(root)
    {
        return rel.display().to_string();
    }
    path.display().to_string()
}

fn fuzzy_score_positions(haystack: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    let h_lower = haystack.to_ascii_lowercase();
    let h_chars: Vec<char> = h_lower.chars().collect();
    let q_chars: Vec<char> = query.chars().collect();
    if q_chars.is_empty() {
        return Some((0, Vec::new()));
    }

    let mut score = 0i32;
    let mut qi = 0usize;
    let mut prev: Option<usize> = None;
    let mut positions = Vec::with_capacity(q_chars.len());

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
            positions.push(i);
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
    Some((score, positions))
}

/// Filter disk file paths (supports `:line` suffix automatically).
pub fn filter_quick_open_files(
    files: &[PathBuf],
    root: Option<&Path>,
    query: &str,
) -> Vec<PathBuf> {
    let (file_q, _) = parse_quick_open_query(query);
    let q = file_q.trim().to_ascii_lowercase();
    if q.is_empty() {
        return files.iter().take(60).cloned().collect();
    }

    let mut scored: Vec<(i32, usize, PathBuf)> = files
        .iter()
        .enumerate()
        .filter_map(|(idx, path)| {
            let rel = relative_display(path, root);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(&rel);
            let name_score = fuzzy_score_positions(name, &q).map(|(s, _)| s + 20);
            let path_score = fuzzy_score_positions(&rel, &q).map(|(s, _)| s);
            name_score.or(path_score).map(|s| (s, idx, path.clone()))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(60).map(|(_, _, p)| p).collect()
}

/// Filter combined open tabs/scratchpads + workspace files, boosting open tabs and deduplicating paths.
pub fn filter_quick_open_entries(
    open_tabs: &[TabState],
    files: &[PathBuf],
    root: Option<&Path>,
    query: &str,
) -> Vec<QuickOpenEntry> {
    let (file_q, _) = parse_quick_open_query(query);
    let q = file_q.trim().to_ascii_lowercase();

    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut scored: Vec<(i32, usize, QuickOpenEntry)> = Vec::new();
    let mut order = 0usize;

    for (tab_idx, tab) in open_tabs.iter().enumerate() {
        let title = tab.document.display_title();
        let is_scratchpad = tab.document.path.is_none();
        let subtitle = match &tab.document.path {
            Some(p) => {
                seen_paths.insert(p.clone());
                format!("Open · {}", relative_display(p, root))
            }
            None => "Open Scratchpad".to_string(),
        };

        let matched_score = if q.is_empty() {
            Some(30)
        } else {
            let s1 = fuzzy_score_positions(&title, &q).map(|(s, _)| s + 35);
            let s2 = fuzzy_score_positions(&subtitle, &q).map(|(s, _)| s + 10);
            s1.or(s2)
        };
        if let Some(s) = matched_score {
            scored.push((
                s,
                order,
                QuickOpenEntry::OpenTab {
                    tab_index: tab_idx,
                    title,
                    subtitle,
                    is_scratchpad,
                },
            ));
            order += 1;
        }
    }

    for path in files {
        if seen_paths.contains(path) {
            continue;
        }
        let rel = relative_display(path, root);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or(&rel);
        let matched_score = if q.is_empty() {
            Some(0)
        } else {
            let name_score = fuzzy_score_positions(name, &q).map(|(s, _)| s + 20);
            let path_score = fuzzy_score_positions(&rel, &q).map(|(s, _)| s);
            name_score.or(path_score)
        };
        if let Some(s) = matched_score {
            scored.push((s, order, QuickOpenEntry::File(path.clone())));
            order += 1;
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(60).map(|(_, _, e)| e).collect()
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    (chars[..idx].iter().collect(), chars[idx..].iter().collect())
}

fn scroll_window(total: usize, active_idx: usize, max_rows: usize) -> (usize, usize) {
    if total <= max_rows {
        return (0, total);
    }
    let start = if active_idx < max_rows / 2 {
        0
    } else if active_idx + max_rows / 2 >= total {
        total - max_rows
    } else {
        active_idx - max_rows / 2
    };
    (start, (start + max_rows).min(total))
}

fn render_highlighted_name(
    text: &str,
    query: &str,
    is_selected: bool,
    theme: &Theme,
) -> AnyElement {
    let q = query.trim().to_ascii_lowercase();
    let positions = if q.is_empty() {
        Vec::new()
    } else {
        fuzzy_score_positions(text, &q)
            .map(|(_, pos)| pos)
            .unwrap_or_default()
    };
    if positions.is_empty() {
        return div()
            .flex_shrink_0()
            .text_xs()
            .text_color(if is_selected {
                theme.text_inverse
            } else {
                theme.text_primary
            })
            .child(SharedString::from(text.to_string()))
            .into_any_element();
    }

    let pos_set: HashSet<usize> = positions.into_iter().collect();
    let normal_color = if is_selected {
        theme.text_inverse
    } else {
        theme.text_primary
    };
    let match_color = if is_selected {
        theme.warning
    } else {
        theme.text_accent
    };

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .text_xs();
    let mut buf = String::new();
    let mut cur_matched = false;
    let mut first = true;
    for (idx, ch) in text.chars().enumerate() {
        let m = pos_set.contains(&idx);
        if first {
            cur_matched = m;
            buf.push(ch);
            first = false;
        } else if m == cur_matched {
            buf.push(ch);
        } else {
            let chunk = std::mem::take(&mut buf);
            row = row.child(
                div()
                    .text_color(if cur_matched {
                        match_color
                    } else {
                        normal_color
                    })
                    .when(cur_matched, |d| d.font_weight(gpui::FontWeight::BOLD))
                    .child(SharedString::from(chunk)),
            );
            cur_matched = m;
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        row = row.child(
            div()
                .text_color(if cur_matched {
                    match_color
                } else {
                    normal_color
                })
                .when(cur_matched, |d| d.font_weight(gpui::FontWeight::BOLD))
                .child(SharedString::from(buf)),
        );
    }
    row.into_any_element()
}

/// Backwards-compatible Quick Open entry point used by `workspace.rs`.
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
    let cursor = query.chars().count();
    let on_select = Rc::new(on_select);
    render_quick_open_ex(
        query,
        cursor,
        &[],
        files,
        root,
        selected_index,
        theme,
        move |entry, _line, window, cx| {
            if let QuickOpenEntry::File(path) = entry {
                on_select(path, window, cx);
            }
        },
        on_close,
    )
}

/// Full Phase 0–3 Quick Open overlay with exact `quick_open_cursor` rendering, open scratchpads/tabs,
/// relative paths, `:line` jump hint, matched-char highlights, and scroll-into-view windowing.
#[allow(clippy::too_many_arguments)]
pub fn render_quick_open_ex<FSelect, FClose>(
    query: &str,
    cursor: usize,
    open_tabs: &[TabState],
    files: &[PathBuf],
    root: Option<&Path>,
    selected_index: usize,
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(QuickOpenEntry, Option<usize>, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let (file_q, target_line) = parse_quick_open_query(query);
    let items = filter_quick_open_entries(open_tabs, files, root, query);
    let active_idx = if items.is_empty() {
        0
    } else {
        selected_index.min(items.len() - 1)
    };
    let on_select = Rc::new(on_select);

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
                    .child("Search files or tabs… (append :line to jump)"),
            )
    } else {
        let (before, after) = split_at_char(query, cursor);
        let mut r = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .text_color(theme.text_primary);
        if !before.is_empty() {
            r = r.child(SharedString::from(before));
        }
        r = r.child(caret());
        if !after.is_empty() {
            r = r.child(SharedString::from(after));
        }
        r
    };

    let mut list = div()
        .id("quick-open-list")
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(360.0))
        .overflow_y_scroll()
        .py(px(4.0));

    if items.is_empty() {
        list = list.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching files or open tabs"),
        );
    } else {
        let (win_start, win_end) = scroll_window(items.len(), active_idx, VISIBLE_QUICK_OPEN_ROWS);
        if win_start > 0 {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(2.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!("↑ {win_start} more above"))),
            );
        }

        for (idx, entry) in items.iter().enumerate().take(win_end).skip(win_start) {
            let is_selected = idx == active_idx;
            let (name, subtitle, badge) = match entry {
                QuickOpenEntry::OpenTab {
                    title,
                    subtitle,
                    is_scratchpad,
                    ..
                } => (
                    title.clone(),
                    subtitle.clone(),
                    Some(if *is_scratchpad { "Scratch" } else { "Open" }),
                ),
                QuickOpenEntry::File(path) => {
                    let fname = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(ToOwned::to_owned)
                        .unwrap_or_else(|| path.display().to_string());
                    let rel = relative_display(path, root);
                    (fname, rel, None)
                }
            };

            let entry_clone = entry.clone();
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
                        handler(entry_clone.clone(), target_line, window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(render_highlighted_name(&name, file_q, is_selected, theme))
                            .when_some(badge, |el, b| {
                                el.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(1.0))
                                        .rounded(px(3.0))
                                        .bg(if is_selected {
                                            theme.accent_hover
                                        } else {
                                            theme.bg_badge
                                        })
                                        .text_xs()
                                        .text_color(if is_selected {
                                            theme.text_inverse
                                        } else {
                                            theme.text_accent
                                        })
                                        .child(b),
                                )
                            }),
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
                            .child(SharedString::from(subtitle)),
                    ),
            );
        }

        let below = items.len().saturating_sub(win_end);
        if below > 0 {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(2.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!("↓ {below} more below"))),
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
                .w(px(560.0))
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
                        .child(div().text_xs().text_color(theme.text_accent).child("Open"))
                        .child(query_box)
                        .when_some(target_line, |el, line_no| {
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(theme.bg_badge)
                                    .border_1()
                                    .border_color(theme.accent)
                                    .text_xs()
                                    .text_color(theme.text_accent)
                                    .whitespace_nowrap()
                                    .child(SharedString::from(format!("→ Ln {line_no}"))),
                            )
                        }),
                )
                .child(list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    #[test]
    fn parses_line_jump_suffix_and_preserves_windows_drive_letters() {
        assert_eq!(parse_quick_open_query("main.rs:42"), ("main.rs", Some(42)));
        assert_eq!(parse_quick_open_query(":120"), ("", Some(120)));
        assert_eq!(
            parse_quick_open_query(r"C:\proj\main.rs:88"),
            (r"C:\proj\main.rs", Some(88))
        );
        assert_eq!(
            parse_quick_open_query(r"C:\proj\main.rs"),
            (r"C:\proj\main.rs", None)
        );
    }

    #[test]
    fn quick_open_entries_include_open_scratchpads_and_deduplicate_files() {
        let mut scratch = Document::new_untitled(1);
        scratch.auto_title = Some("Release Checklist".to_string());
        let tabs = vec![TabState::new(scratch)];
        let files = vec![PathBuf::from("/proj/src/main.rs")];
        let entries = filter_quick_open_entries(&tabs, &files, Some(Path::new("/proj")), "check");
        assert_eq!(entries.len(), 1);
        assert!(matches!(
            entries[0],
            QuickOpenEntry::OpenTab {
                is_scratchpad: true,
                ..
            }
        ));
    }
}
