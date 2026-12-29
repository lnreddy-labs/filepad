use std::borrow::Cow;
use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window,
    div, prelude::*, px,
};

use crate::document::{Document, FileKind};
use crate::formats::table::{ColumnStats, TableData, TableQuery, query_table, sniff_delimiter};
use crate::theme::{Theme, font_family_fallback};
use crate::viewers::cache::DEFAULT_TABLE_PAGE_SIZE;

pub const TABLE_ROWS_PER_PAGE: usize = DEFAULT_TABLE_PAGE_SIZE;
const MIN_COL_WIDTH: f32 = 100.0;
const MAX_COL_WIDTH: f32 = 420.0;
const COL_RESIZE_STEP: f32 = 40.0;

pub type TableClickCb = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type TableDelimCb = Box<dyn Fn(Option<char>, &mut Window, &mut gpui::App)>;
pub type TableSortCb = Box<dyn Fn(Option<(usize, bool)>, &mut Window, &mut gpui::App)>;
pub type TableUsizeCb = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type TableStringCb = Box<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type TableCellCb = Box<dyn Fn(usize, usize, String, &mut Window, &mut gpui::App)>;
pub type TableResizeCb = Box<dyn Fn(usize, f32, &mut Window, &mut gpui::App)>;

/// Which filter input currently holds keyboard focus in [`render_table_view_ex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableFilterFocus {
    Global,
    Column(usize),
}

/// Full configuration options for [`render_table_view_ex`].
#[derive(Debug, Clone)]
pub struct TableViewOptions<'a> {
    pub delimiter_override: Option<char>,
    pub query: TableQuery,
    pub table_page: usize,
    pub rows_per_page: usize,
    pub editing_cell: Option<(usize, usize)>,
    pub editing_text: &'a str,
    pub selected_cell: Option<(usize, usize)>,
    pub inspected_column: Option<usize>,
    pub filter_focus: Option<TableFilterFocus>,
    pub filter_cursor: usize,
    pub column_widths: &'a [f32],
    pub show_column_filters: bool,
    pub font_family: Option<&'a str>,
}

impl Default for TableViewOptions<'static> {
    fn default() -> Self {
        Self {
            delimiter_override: None,
            query: TableQuery::default(),
            table_page: 0,
            rows_per_page: TABLE_ROWS_PER_PAGE,
            editing_cell: None,
            editing_text: "",
            selected_cell: None,
            inspected_column: None,
            filter_focus: None,
            filter_cursor: 0,
            column_widths: &[],
            show_column_filters: true,
            font_family: None,
        }
    }
}

/// Interactive callbacks for [`render_table_view_ex`].
#[derive(Default)]
pub struct TableViewCallbacks {
    pub on_delimiter: Option<TableDelimCb>,
    pub on_sort: Option<TableSortCb>,
    pub on_page: Option<TableUsizeCb>,
    pub on_copy_json: Option<TableClickCb>,
    pub on_copy_markdown: Option<TableClickCb>,
    pub on_export_csv: Option<TableClickCb>,
    pub on_edit_cell: Option<TableCellCb>,
    pub on_select_cell: Option<TableCellCb>,
    pub on_copy_cell: Option<TableStringCb>,
    pub on_toggle_header: Option<TableClickCb>,
    pub on_focus_global_filter: Option<TableClickCb>,
    pub on_focus_col_filter: Option<TableUsizeCb>,
    pub on_clear_filters: Option<TableClickCb>,
    pub on_add_row: Option<TableClickCb>,
    pub on_delete_row: Option<TableUsizeCb>,
    pub on_add_column: Option<TableClickCb>,
    pub on_resize_column: Option<TableResizeCb>,
    pub on_select_stats_col: Option<TableUsizeCb>,
}

/// Compute comfortable default pixel widths for columns from headers and visible sample rows.
pub fn compute_default_column_widths(table: &TableData) -> Vec<f32> {
    table
        .headers
        .iter()
        .enumerate()
        .map(|(c, header)| {
            let mut max_chars = header.chars().count().saturating_add(6);
            for row in table.rows.iter().take(40) {
                if let Some(cell) = row.get(c) {
                    max_chars = max_chars.max(cell.chars().count());
                }
            }
            ((max_chars as f32) * 7.6 + 24.0).clamp(130.0, 280.0)
        })
        .collect()
}

/// Format a concise full-dataset summary string for a [`ColumnStats`] entry.
pub fn format_column_stats_summary(stats: &ColumnStats) -> String {
    let mut parts = vec![
        format!("Col \"{}\" ({})", stats.name, stats.kind.label()),
        format!("non-empty: {}", stats.non_empty),
        format!("null: {:.1}%", stats.null_pct),
        format!("distinct: {}", stats.distinct_count),
    ];
    if let Some(min) = stats.min_num {
        parts.push(format!("min: {}", format_stat_num(min)));
    }
    if let Some(max) = stats.max_num {
        parts.push(format!("max: {}", format_stat_num(max)));
    }
    if let Some(sum) = stats.sum_num {
        parts.push(format!("sum: {}", format_stat_num(sum)));
    }
    if let Some(avg) = stats.avg_num {
        parts.push(format!("avg: {}", format_stat_num(avg)));
    }
    parts.join("  ·  ")
}

fn format_stat_num(v: f64) -> String {
    if (v.fract()).abs() < 1e-9 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        format!("{v:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

fn action_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(if active {
            theme.bg_badge
        } else {
            theme.bg_input
        })
        .border_1()
        .border_color(if active {
            theme.accent
        } else {
            theme.border_subtle
        })
        .text_color(if active {
            theme.text_accent
        } else {
            theme.text_primary
        })
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|s| s.border_color(theme.border_focus))
        .child(label.into())
}

fn render_filter_box_text(
    value: &str,
    placeholder: &str,
    focused: bool,
    cursor: usize,
    theme: &Theme,
) -> AnyElement {
    if value.is_empty() && !focused {
        return div()
            .text_xs()
            .text_color(theme.text_muted)
            .child(SharedString::from(placeholder.to_string()))
            .into_any_element();
    }
    if !focused {
        return div()
            .text_xs()
            .text_color(theme.text_primary)
            .child(SharedString::from(value.to_string()))
            .into_any_element();
    }
    let chars: Vec<char> = value.chars().collect();
    let pos = cursor.min(chars.len());
    let before: String = chars[..pos].iter().collect();
    let after: String = chars[pos..].iter().collect();
    let mut row = div().flex().flex_row().items_center().text_xs();
    if !before.is_empty() {
        row = row.child(
            div()
                .text_color(theme.text_primary)
                .child(SharedString::from(before)),
        );
    }
    row = row.child(div().w(px(1.5)).h(px(12.0)).bg(theme.caret_color));
    if !after.is_empty() {
        row = row.child(
            div()
                .text_color(theme.text_primary)
                .child(SharedString::from(after)),
        );
    }
    row.into_any_element()
}

/// Backwards-compatible CSV/TSV table viewer entry point (delegates to [`render_table_view_ex`]).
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
    FDelim: Fn(Option<char>, &mut Window, &mut gpui::App) + 'static,
    FSort: Fn(Option<(usize, bool)>, &mut Window, &mut gpui::App) + 'static,
    FPage: Fn(usize, &mut Window, &mut gpui::App) + 'static,
    FCopyJson: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    FCopyMd: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    FEditCell: Fn(usize, usize, String, &mut Window, &mut gpui::App) + 'static,
{
    let effective_delim = delimiter_override.unwrap_or_else(|| {
        if doc.kind == FileKind::Tsv {
            '\t'
        } else {
            sniff_delimiter(&doc.text)
        }
    });
    // In the legacy call site, `cached` is always the default page-0 unfiltered/unsorted table.
    let usable_cached = cached.filter(|t| {
        table_page == 0 && t.delimiter == effective_delim && sort.is_none() && t.has_header
    });

    let opts = TableViewOptions {
        delimiter_override,
        query: TableQuery {
            sort,
            ..TableQuery::default()
        },
        table_page,
        rows_per_page: TABLE_ROWS_PER_PAGE,
        editing_cell,
        editing_text,
        show_column_filters: false,
        ..TableViewOptions::default()
    };
    let cb = TableViewCallbacks {
        on_delimiter: Some(Box::new(on_delimiter)),
        on_sort: Some(Box::new(on_sort)),
        on_page: Some(Box::new(on_page)),
        on_copy_json: Some(Box::new(on_copy_json)),
        on_copy_markdown: Some(Box::new(on_copy_markdown)),
        on_edit_cell: Some(Box::new(on_edit_cell)),
        ..TableViewCallbacks::default()
    };
    render_table_view_ex(doc, usable_cached, theme, opts, cb)
}

/// Full-featured CSV/TSV table viewer backed by `ViewCache::get_or_load_table`.
///
/// Features global sort & filters via [`TableQuery`], sticky pinned column headers,
/// resizable columns, full-dataset [`ColumnStats`] bar, full-cell inspector, row/column
/// CRUD actions, and CSV / typed JSON / Markdown export callbacks.
pub fn render_table_view_ex(
    doc: &Document,
    cached: Option<&TableData>,
    theme: &Theme,
    options: TableViewOptions<'_>,
    cb: TableViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(options.font_family.unwrap_or("")));
    let on_delimiter = cb.on_delimiter.map(Rc::new);
    let on_sort = cb.on_sort.map(Rc::new);
    let on_page = cb.on_page.map(Rc::new);
    let on_edit_cell = cb.on_edit_cell.map(Rc::new);
    let on_select_cell = cb.on_select_cell.map(Rc::new);
    let on_focus_col_filter = cb.on_focus_col_filter.map(Rc::new);
    let on_resize_column = cb.on_resize_column.map(Rc::new);
    let on_select_stats_col = cb.on_select_stats_col.map(Rc::new);

    let rpp = options.rows_per_page.max(1);
    let effective_delim = options.delimiter_override.unwrap_or_else(|| {
        if doc.kind == FileKind::Tsv {
            '\t'
        } else {
            sniff_delimiter(&doc.text)
        }
    });

    // Never bypass `cached` on `page > 0` or delimiter override: trust query-keyed `ViewCache`!
    let table: Cow<'_, TableData> = match cached {
        Some(t) => Cow::Borrowed(t),
        None => Cow::Owned(query_table(
            &doc.text,
            Some(effective_delim),
            &options.query,
            options.table_page,
            Some(rpp),
        )),
    };

    if table.headers.is_empty() && table.rows.is_empty() && table.total_rows == 0 {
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

    let total_matching = table.filtered_rows;
    let total_pages = total_matching.div_ceil(rpp).max(1);
    let current_page = options.table_page.min(total_pages.saturating_sub(1));
    let row_offset = current_page * rpp;

    let default_widths = compute_default_column_widths(&table);
    let col_widths: Vec<f32> = (0..table.headers.len())
        .map(|c| {
            options
                .column_widths
                .get(c)
                .copied()
                .filter(|w| *w >= MIN_COL_WIDTH)
                .unwrap_or_else(|| default_widths.get(c).copied().unwrap_or(160.0))
                .clamp(MIN_COL_WIDTH, MAX_COL_WIDTH)
        })
        .collect();

    let delim_chips: [(&str, char); 4] = [
        ("Comma", ','),
        ("TAB", '\t'),
        ("Semicolon", ';'),
        ("Pipe", '|'),
    ];

    let rows_label = if table.filtered_rows != table.total_rows {
        format!("{} / {} rows", table.filtered_rows, table.total_rows)
    } else {
        format!("{} rows", table.total_rows)
    };

    let mut left_stats = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(10.0))
        .text_xs()
        .text_color(theme.text_secondary)
        .child(SharedString::from(rows_label))
        .child(SharedString::from(format!("{} cols", table.headers.len())));

    let mut chip_row = div().flex().flex_row().items_center().gap(px(4.0));
    chip_row = chip_row.child(
        div()
            .text_xs()
            .text_color(theme.text_muted)
            .mr(px(2.0))
            .child("Delim:"),
    );
    for (label, ch) in delim_chips {
        let is_active = table.delimiter == ch;
        let mut chip = action_chip(format!("table-delim-{label}"), label, is_active, theme);
        if let Some(on_d) = on_delimiter.clone() {
            chip = chip.on_click(move |_ev, window, cx| {
                on_d(Some(ch), window, cx);
            });
        }
        chip_row = chip_row.child(chip);
    }
    left_stats = left_stats.child(chip_row);

    // "No header" toggle (`has_header`).
    if let Some(on_toggle_hdr) = cb.on_toggle_header {
        left_stats = left_stats.child(
            action_chip(
                "table-header-toggle",
                if options.query.has_header {
                    "Header: On"
                } else {
                    "No Header"
                },
                !options.query.has_header,
                theme,
            )
            .on_click(on_toggle_hdr),
        );
    }

    if table.ragged_rows > 0 {
        left_stats = left_stats.child(
            div()
                .text_color(theme.warning)
                .child(SharedString::from(format!("{} ragged", table.ragged_rows))),
        );
    }

    // Right toolbar actions: CRUD + Export + Pagination.
    let mut right_actions = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0();

    if let Some(on_add_row) = cb.on_add_row {
        right_actions = right_actions
            .child(action_chip("table-add-row", "+ Row", false, theme).on_click(on_add_row));
    }
    if let Some(on_delete_row) = cb.on_delete_row
        && let Some((sel_r, _)) = options.selected_cell
    {
        right_actions = right_actions.child(
            action_chip("table-del-row", "- Row", false, theme).on_click(move |_ev, window, cx| {
                on_delete_row(sel_r, window, cx);
            }),
        );
    }
    if let Some(on_add_col) = cb.on_add_column {
        right_actions = right_actions
            .child(action_chip("table-add-col", "+ Col", false, theme).on_click(on_add_col));
    }
    if let Some(on_export_csv) = cb.on_export_csv {
        right_actions = right_actions.child(
            action_chip("table-export-csv", "Export CSV", false, theme).on_click(on_export_csv),
        );
    }
    if let Some(on_copy_json) = cb.on_copy_json {
        right_actions = right_actions.child(
            action_chip("table-copy-json", "Copy JSON", false, theme).on_click(on_copy_json),
        );
    }
    if let Some(on_copy_md) = cb.on_copy_markdown {
        right_actions = right_actions
            .child(action_chip("table-copy-md", "Copy MD", false, theme).on_click(on_copy_md));
    }

    if total_pages > 1 {
        let can_prev = current_page > 0;
        let can_next = current_page + 1 < total_pages;

        let mut prev_btn = div()
            .id("table-page-prev")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_prev {
                theme.bg_input
            } else {
                theme.bg_elevated
            })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_prev {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child("Prev");
        if can_prev && let Some(on_p) = on_page.clone() {
            let target = current_page.saturating_sub(1);
            prev_btn = prev_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| on_p(target, window, cx));
        }

        let mut next_btn = div()
            .id("table-page-next")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_next {
                theme.bg_input
            } else {
                theme.bg_elevated
            })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_next {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child("Next");
        if can_next && let Some(on_p) = on_page {
            let target = current_page + 1;
            next_btn = next_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| on_p(target, window, cx));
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

    let top_toolbar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(left_stats)
        .child(right_actions);

    // Global filter + active column stats bar.
    let has_active_filter = !options.query.global_filter.trim().is_empty()
        || options
            .query
            .column_filters
            .iter()
            .any(|(_, v)| !v.trim().is_empty());

    let global_focused = options.filter_focus == Some(TableFilterFocus::Global);
    let mut global_filter_input = div()
        .id("table-global-filter")
        .flex()
        .flex_row()
        .items_center()
        .w(px(240.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if global_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_filter_box_text(
            &options.query.global_filter,
            "Filter all columns...",
            global_focused,
            options.filter_cursor,
            theme,
        ));
    if let Some(on_fg) = cb.on_focus_global_filter {
        global_filter_input = global_filter_input.cursor_text().on_click(on_fg);
    }

    // Active column stats bar (full dataset!).
    let active_stats_col = options
        .inspected_column
        .or_else(|| options.selected_cell.map(|(_, c)| c))
        .or_else(|| options.query.sort.map(|(c, _)| c))
        .unwrap_or(0)
        .min(table.stats.len().saturating_sub(1));

    let mut stats_summary = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .overflow_hidden();

    if let Some(col_stat) = table.stats.get(active_stats_col) {
        stats_summary = stats_summary.child(
            div()
                .text_xs()
                .text_color(theme.text_secondary)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(format_column_stats_summary(col_stat))),
        );
        if let Some(on_resize) = on_resize_column.clone() {
            let cur_w = col_widths.get(active_stats_col).copied().unwrap_or(160.0);
            let wider = (cur_w + COL_RESIZE_STEP).min(MAX_COL_WIDTH);
            let narrower = (cur_w - COL_RESIZE_STEP).max(MIN_COL_WIDTH);
            let on_w = on_resize.clone();
            stats_summary = stats_summary
                .child(
                    action_chip("table-col-narrow", "W-", false, theme).on_click(
                        move |_ev, window, cx| on_resize(active_stats_col, narrower, window, cx),
                    ),
                )
                .child(
                    action_chip("table-col-widen", "W+", false, theme)
                        .on_click(move |_ev, window, cx| on_w(active_stats_col, wider, window, cx)),
                );
        }
    }

    let mut filter_and_stats_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(global_filter_input);

    if has_active_filter && let Some(on_clear) = cb.on_clear_filters {
        filter_and_stats_bar = filter_and_stats_bar
            .child(action_chip("table-clear-filters", "Clear", false, theme).on_click(on_clear));
    }

    filter_and_stats_bar = filter_and_stats_bar.child(stats_summary);

    // Sticky pinned column header row (sits ABOVE the vertically scrollable row container).
    let mut header_row = div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(54.0))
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
        let col_w = col_widths[c];
        let type_hint = table
            .stats
            .get(c)
            .map(|s| format!(" ({})", s.kind.label()))
            .unwrap_or_default();
        let sort_indicator = match options.query.sort {
            Some((col, true)) if col == c => " ▲",
            Some((col, false)) if col == c => " ▼",
            _ => "",
        };
        let next_sort = match options.query.sort {
            Some((col, true)) if col == c => Some((c, false)),
            Some((col, false)) if col == c => None,
            _ => Some((c, true)),
        };
        let is_sorted = options.query.sort.is_some_and(|(col, _)| col == c);
        let is_inspected = c == active_stats_col;

        let mut hdr_cell = div()
            .id(SharedString::from(format!("table-col-hdr-{c}")))
            .w(px(col_w))
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(6.0))
            .text_xs()
            .font_weight(if is_sorted || is_inspected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if is_sorted {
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
            .child(SharedString::from(format!(
                "{name}{type_hint}{sort_indicator}"
            )));

        let on_s = on_sort.clone();
        let on_stat = on_select_stats_col.clone();
        if on_s.is_some() || on_stat.is_some() {
            hdr_cell = hdr_cell.on_click(move |_ev, window, cx| {
                if let Some(ref stat_cb) = on_stat {
                    stat_cb(c, window, cx);
                }
                if let Some(ref sort_cb) = on_s {
                    sort_cb(next_sort, window, cx);
                }
            });
        }
        header_row = header_row.child(hdr_cell);
    }

    // Optional pinned per-column filter row right beneath sticky headers.
    let col_filter_row = if options.show_column_filters && on_focus_col_filter.is_some() {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_shrink_0()
            .bg(theme.bg_elevated)
            .border_b_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .w(px(54.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .border_r_1()
                    .border_color(theme.border_subtle)
                    .child("flt"),
            );
        for (c, &col_w) in col_widths.iter().enumerate() {
            let current_val = options
                .query
                .column_filters
                .iter()
                .find(|(idx, _)| *idx == c)
                .map(|(_, s)| s.as_str())
                .unwrap_or("");
            let is_focused = options.filter_focus == Some(TableFilterFocus::Column(c));
            let mut input_cell = div()
                .id(SharedString::from(format!("table-col-flt-{c}")))
                .w(px(col_w))
                .flex_shrink_0()
                .px(px(6.0))
                .py(px(3.0))
                .bg(if is_focused {
                    theme.bg_input
                } else {
                    theme.bg_elevated
                })
                .border_r_1()
                .border_color(if is_focused {
                    theme.border_focus
                } else {
                    theme.border_subtle
                })
                .font_family(mono_font.clone())
                .overflow_hidden()
                .whitespace_nowrap()
                .child(render_filter_box_text(
                    current_val,
                    "filter...",
                    is_focused,
                    options.filter_cursor,
                    theme,
                ));
            if let Some(on_cf) = on_focus_col_filter.clone() {
                input_cell = input_cell.cursor_text().on_click(move |_ev, window, cx| {
                    on_cf(c, window, cx);
                });
            }
            row = row.child(input_cell);
        }
        Some(row)
    } else {
        None
    };

    // Vertically scrollable rows body (already globally filtered & sorted by `query_table`!).
    let mut rows_body = div()
        .id("table-rows-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll();

    if table.rows.is_empty() {
        rows_body = rows_body.child(
            div()
                .px(px(14.0))
                .py(px(16.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No rows match the active filter."),
        );
    } else {
        for (display_idx, row) in table.rows.iter().enumerate() {
            let global_row_idx = row_offset + display_idx;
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
                        .w(px(54.0))
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .border_r_1()
                        .border_color(theme.border_subtle)
                        .child(SharedString::from((global_row_idx + 1).to_string())),
                );

            for (c, &col_w) in col_widths.iter().enumerate() {
                let cell = row.get(c).map(String::as_str).unwrap_or("");
                let is_editing = options.editing_cell == Some((global_row_idx, c));
                let is_selected = options.selected_cell == Some((global_row_idx, c));

                if is_editing {
                    row_el = row_el.child(
                        div()
                            .id(SharedString::from(format!(
                                "table-cell-{global_row_idx}-{c}"
                            )))
                            .flex()
                            .flex_row()
                            .items_center()
                            .w(px(col_w))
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
                            .child(SharedString::from(options.editing_text.to_string()))
                            .child(div().w(px(1.5)).h(px(13.0)).bg(theme.caret_color)),
                    );
                } else {
                    let on_sel = on_select_cell.clone();
                    let on_edit = on_edit_cell.clone();
                    let current_val = cell.to_string();
                    let mut cell_el = div()
                        .id(SharedString::from(format!(
                            "table-cell-{global_row_idx}-{c}"
                        )))
                        .w(px(col_w))
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .text_xs()
                        .bg(if is_selected { theme.bg_selection } else { bg })
                        .text_color(theme.text_primary)
                        .border_r_1()
                        .border_color(if is_selected {
                            theme.border_focus
                        } else {
                            theme.border_subtle
                        })
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .child(SharedString::from(cell.to_string()));

                    if on_sel.is_some() || on_edit.is_some() {
                        cell_el = cell_el.on_click(move |_ev, window, cx| {
                            if let Some(ref sel_cb) = on_sel {
                                sel_cb(global_row_idx, c, current_val.clone(), window, cx);
                            } else if let Some(ref edit_cb) = on_edit {
                                edit_cb(global_row_idx, c, current_val.clone(), window, cx);
                            }
                        });
                    }
                    row_el = row_el.child(cell_el);
                }
            }
            rows_body = rows_body.child(row_el);
        }
    }

    // Full-cell inspector bar pinned at the bottom when a cell is selected.
    let cell_inspector = options.selected_cell.and_then(|(sel_r, sel_c)| {
        let local_r = sel_r.checked_sub(row_offset)?;
        let val = table.rows.get(local_r)?.get(sel_c)?;
        let hdr = table
            .headers
            .get(sel_c)
            .map(String::as_str)
            .unwrap_or("Column");
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(theme.bg_elevated)
            .border_t_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .flex_1()
                    .overflow_hidden()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_accent)
                            .flex_shrink_0()
                            .child(SharedString::from(format!("R{} · {hdr}:", sel_r + 1))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_family(mono_font.clone())
                            .text_color(theme.text_primary)
                            .child(SharedString::from(val.clone())),
                    ),
            );

        let mut btns = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0();
        if let Some(copy_cb) = cb.on_copy_cell {
            let v = val.clone();
            btns = btns.child(
                action_chip("table-insp-copy", "Copy Cell", false, theme)
                    .on_click(move |_ev, window, cx| copy_cb(v.clone(), window, cx)),
            );
        }
        if let Some(edit_cb) = on_edit_cell {
            let v = val.clone();
            btns = btns.child(
                action_chip("table-insp-edit", "Edit Cell", false, theme)
                    .on_click(move |_ev, window, cx| edit_cb(sel_r, sel_c, v.clone(), window, cx)),
            );
        }
        bar = bar.child(btns);
        Some(bar)
    });

    let mut grid_inner = div()
        .flex()
        .flex_col()
        .h_full()
        .min_w_full()
        .child(header_row);
    if let Some(flt_row) = col_filter_row {
        grid_inner = grid_inner.child(flt_row);
    }
    grid_inner = grid_inner.child(rows_body);

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(top_toolbar)
        .child(filter_and_stats_bar)
        .child(
            div()
                .id("table-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_x_scroll()
                .child(grid_inner),
        );

    if let Some(inspector) = cell_inspector {
        root = root.child(inspector);
    }

    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::table::parse_table;

    #[test]
    fn formats_full_dataset_column_stats() {
        let csv = "name,score\nAlice,10\nBob,20\nCarol,\n";
        let tbl = parse_table(csv, Some(','), 100);
        let summary = format_column_stats_summary(&tbl.stats[1]);
        assert!(summary.contains("score"));
        assert!(summary.contains("non-empty: 2"));
        assert!(summary.contains("min: 10"));
        assert!(summary.contains("max: 20"));
        assert!(summary.contains("sum: 30"));
        assert!(summary.contains("avg: 15"));
    }

    #[test]
    fn computes_bounded_default_widths() {
        let csv = "a,very_long_header_column_name\n1,hello world this is a fairly long value\n";
        let tbl = parse_table(csv, Some(','), 100);
        let widths = compute_default_column_widths(&tbl);
        assert_eq!(widths.len(), 2);
        assert!(widths[0] >= 130.0 && widths[0] <= 280.0);
        assert!(widths[1] > widths[0]);
    }
}
