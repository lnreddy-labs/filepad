use crate::document::{Document, FileKind};
use crate::formats::{TableData, parse_table_page, sniff_delimiter};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::rc::Rc;

const TABLE_ROWS_PER_PAGE: usize = 300;

fn compare_cells(a: &str, b: &str) -> Ordering {
    let a_trim = a.trim();
    let b_trim = b.trim();
    if let (Ok(na), Ok(nb)) = (a_trim.parse::<f64>(), b_trim.parse::<f64>())
        && let Some(ord) = na.partial_cmp(&nb)
    {
        return ord;
    }
    a_trim.to_ascii_lowercase().cmp(&b_trim.to_ascii_lowercase())
}

#[allow(clippy::too_many_arguments)]
pub fn render_table_view<FDelim, FSort, FPage, FCopyJson, FCopyMd, FEditCell>(
    doc: &Document,
    cached: Option<&TableData>,
    theme: &Theme,
    delimiter_override: Option<char>,
    sort: Option<(usize, bool)>,
    table_page: usize,
    editing_cell: Option<(usize, usize)>,
    editing_text: &str,
    on_delimiter: FDelim,
    on_sort: FSort,
    on_page: FPage,
    on_copy_json: FCopyJson,
    on_copy_markdown: FCopyMd,
    on_edit_cell: FEditCell,
) -> AnyElement
where
    FDelim: Fn(Option<char>, &mut gpui::Window, &mut gpui::App) + 'static,
    FSort: Fn(Option<(usize, bool)>, &mut gpui::Window, &mut gpui::App) + 'static,
    FPage: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
    FCopyJson: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FCopyMd: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FEditCell: Fn(usize, usize, String, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_delimiter = Rc::new(on_delimiter);
    let on_sort = Rc::new(on_sort);
    let on_page = Rc::new(on_page);
    let on_edit_cell = Rc::new(on_edit_cell);

    let effective_delim = delimiter_override.unwrap_or_else(|| {
        if doc.kind == FileKind::Tsv {
            '\t'
        } else {
            sniff_delimiter(&doc.text)
        }
    });

    let table: Cow<'_, TableData> = match cached {
        Some(t) if table_page == 0 && t.delimiter == effective_delim => Cow::Borrowed(t),
        _ => Cow::Owned(parse_table_page(
            &doc.text,
            Some(effective_delim),
            table_page,
            TABLE_ROWS_PER_PAGE,
        )),
    };

    if table.headers.is_empty() && table.rows.is_empty() {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("Empty table")
            .into_any_element();
    }

    let total_pages = table.total_rows.div_ceil(TABLE_ROWS_PER_PAGE).max(1);
    let current_page = table_page.min(total_pages.saturating_sub(1));
    let row_offset = current_page * TABLE_ROWS_PER_PAGE;

    let delim_chips: [(&str, char); 4] = [
        ("Comma", ','),
        ("TAB", '\t'),
        ("Semicolon", ';'),
        ("Pipe", '|'),
    ];

    let mut left_stats = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(12.0))
        .text_xs()
        .text_color(theme.text_secondary)
        .child(SharedString::from(format!("{} rows", table.total_rows)))
        .child(SharedString::from(format!("{} columns", table.headers.len())));

    let mut chip_row = div().flex().flex_row().items_center().gap(px(4.0));
    chip_row = chip_row.child(
        div()
            .text_xs()
            .text_color(theme.text_muted)
            .mr(px(2.0))
            .child("Delimiter:"),
    );
    for (label, ch) in delim_chips {
        let is_active = table.delimiter == ch;
        let on_d = on_delimiter.clone();
        chip_row = chip_row.child(
            div()
                .id(SharedString::from(format!("table-delim-{label}")))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    on_d(Some(ch), window, cx);
                })
                .child(label),
        );
    }
    left_stats = left_stats.child(chip_row);

    if table.ragged_rows > 0 {
        left_stats = left_stats.child(
            div()
                .text_color(theme.warning)
                .child(SharedString::from(format!("{} ragged", table.ragged_rows))),
        );
    }

    let mut right_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(
            div()
                .id("table-copy-json")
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
                .on_click(on_copy_json)
                .child("Copy JSON"),
        )
        .child(
            div()
                .id("table-copy-md")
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
                .on_click(on_copy_markdown)
                .child("Copy Markdown"),
        );

    if total_pages > 1 {
        let can_prev = current_page > 0;
        let can_next = current_page + 1 < total_pages;

        let mut prev_btn = div()
            .id("table-page-prev")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_prev { theme.bg_input } else { theme.bg_elevated })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_prev { theme.text_primary } else { theme.text_muted })
            .child("Prev");
        if can_prev {
            let on_p = on_page.clone();
            let target = current_page.saturating_sub(1);
            prev_btn = prev_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| {
                    on_p(target, window, cx);
                });
        }

        let mut next_btn = div()
            .id("table-page-next")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_next { theme.bg_input } else { theme.bg_elevated })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_next { theme.text_primary } else { theme.text_muted })
            .child("Next");
        if can_next {
            let on_p = on_page.clone();
            let target = current_page + 1;
            next_btn = next_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| {
                    on_p(target, window, cx);
                });
        }

        right_actions = right_actions
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!(
                        "Page {} / {}",
                        current_page + 1,
                        total_pages
                    ))),
            )
            .child(prev_btn)
            .child(next_btn);
    }

    let stats_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(left_stats)
        .child(right_actions);

    let mut header_row = div()
        .flex()
        .flex_row()
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(52.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .border_r_1()
                .border_color(theme.border_subtle)
                .child("#"),
        );

    for (c, name) in table.headers.iter().enumerate() {
        let type_hint = table
            .stats
            .get(c)
            .map(|s| format!(" ({})", s.kind.label()))
            .unwrap_or_default();
        let sort_indicator = match sort {
            Some((col, true)) if col == c => " ▲",
            Some((col, false)) if col == c => " ▼",
            _ => "",
        };
        let next_sort = match sort {
            Some((col, true)) if col == c => Some((c, false)),
            Some((col, false)) if col == c => None,
            _ => Some((c, true)),
        };
        let on_s = on_sort.clone();
        header_row = header_row.child(
            div()
                .id(SharedString::from(format!("table-col-hdr-{c}")))
                .min_w(px(140.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(if sort.is_some_and(|(col, _)| col == c) {
                    theme.text_accent
                } else {
                    theme.text_primary
                })
                .border_r_1()
                .border_color(theme.border_subtle)
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    on_s(next_sort, window, cx);
                })
                .child(SharedString::from(format!("{name}{type_hint}{sort_indicator}"))),
        );
    }

    // Build sorted view indices without cloning row vectors.
    let mut row_indices: Vec<usize> = (0..table.rows.len()).collect();
    if let Some((col, ascending)) = sort
        && col < table.headers.len()
    {
        row_indices.sort_by(|&a_idx, &b_idx| {
            let a = table.rows[a_idx].get(col).map(|s| s.as_str()).unwrap_or("");
            let b = table.rows[b_idx].get(col).map(|s| s.as_str()).unwrap_or("");
            let ord = compare_cells(a, b);
            if ascending { ord } else { ord.reverse() }
        });
    }

    let mut body = div().flex().flex_col();
    for (display_idx, &src_idx) in row_indices.iter().enumerate() {
        let global_row_idx = row_offset + src_idx;
        let row = &table.rows[src_idx];
        let bg = if display_idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };
        let mut row_el = div()
            .flex()
            .flex_row()
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .w(px(52.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(5.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .border_r_1()
                    .border_color(theme.border_subtle)
                    .child(SharedString::from((global_row_idx + 1).to_string())),
            );
        for c in 0..table.headers.len() {
            let cell = row.get(c).map(|s| s.as_str()).unwrap_or("");
            let is_editing = editing_cell == Some((global_row_idx, c));
            if is_editing {
                row_el = row_el.child(
                    div()
                        .id(SharedString::from(format!("table-cell-{global_row_idx}-{c}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .min_w(px(140.0))
                        .flex_shrink_0()
                        .px(px(7.0))
                        .py(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(editing_text.to_string()))
                        .child(div().w(px(1.5)).h(px(13.0)).bg(theme.caret_color)),
                );
            } else {
                let on_edit = on_edit_cell.clone();
                let current_val = cell.to_string();
                row_el = row_el.child(
                    div()
                        .id(SharedString::from(format!("table-cell-{global_row_idx}-{c}")))
                        .min_w(px(140.0))
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .text_xs()
                        .text_color(theme.text_primary)
                        .border_r_1()
                        .border_color(theme.border_subtle)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .on_click(move |_ev, window, cx| {
                            on_edit(global_row_idx, c, current_val.clone(), window, cx);
                        })
                        .child(SharedString::from(cell.to_string())),
                );
            }
        }
        body = body.child(row_el);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(stats_bar)
        .child(
            div()
                .id("table-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_full()
                        .child(header_row)
                        .child(body),
                ),
        )
        .into_any_element()
}
