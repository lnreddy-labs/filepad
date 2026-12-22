use crate::document::{Document, FileKind};
use crate::formats::{TableData, parse_table, sniff_delimiter};
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;

pub fn render_table_view(
    doc: &Document,
    cached: Option<&TableData>,
    theme: &Theme,
) -> AnyElement {
    let table: Cow<'_, TableData> = match cached {
        Some(t) => Cow::Borrowed(t),
        None => {
            let delim = if doc.kind == FileKind::Tsv {
                '\t'
            } else {
                sniff_delimiter(&doc.text)
            };
            Cow::Owned(parse_table(&doc.text, Some(delim), 300))
        }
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

    let delim_label = match table.delimiter {
        '\t' => "TAB",
        ';' => "Semicolon",
        '|' => "Pipe",
        _ => "Comma",
    };

    let mut stats_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .text_xs()
        .text_color(theme.text_secondary)
        .child(SharedString::from(format!("{} rows", table.total_rows)))
        .child(SharedString::from(format!("{} columns", table.headers.len())))
        .child(SharedString::from(format!("Delimiter: {delim_label}")));

    if table.ragged_rows > 0 {
        stats_bar = stats_bar.child(
            div()
                .text_color(theme.warning)
                .child(SharedString::from(format!("{} ragged", table.ragged_rows))),
        );
    }
    if table.truncated {
        stats_bar = stats_bar.child(
            div()
                .text_color(theme.text_muted)
                .child("showing first 300 rows"),
        );
    }

    let mut header_row = div()
        .flex()
        .flex_row()
        .w_full()
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(46.0))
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
        header_row = header_row.child(
            div()
                .min_w(px(110.0))
                .flex_1()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_primary)
                .border_r_1()
                .border_color(theme.border_subtle)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(format!("{name}{type_hint}"))),
        );
    }

    let mut body = div().flex().flex_col().w_full();
    for (r_idx, row) in table.rows.iter().enumerate() {
        let bg = if r_idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };
        let mut row_el = div()
            .flex()
            .flex_row()
            .w_full()
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .w(px(46.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .border_r_1()
                    .border_color(theme.border_subtle)
                    .child(SharedString::from((r_idx + 1).to_string())),
            );
        for c in 0..table.headers.len() {
            let cell = row.get(c).map(|s| s.as_str()).unwrap_or("");
            row_el = row_el.child(
                div()
                    .min_w(px(110.0))
                    .flex_1()
                    .px(px(8.0))
                    .py(px(5.0))
                    .text_xs()
                    .text_color(theme.text_primary)
                    .border_r_1()
                    .border_color(theme.border_subtle)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(cell.to_string())),
            );
        }
        body = body.child(row_el);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(stats_bar)
        .child(header_row)
        .child(
            div()
                .id("table-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}
