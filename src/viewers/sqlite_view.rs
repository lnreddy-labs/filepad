use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window,
    div, prelude::*, px,
};

use crate::document::Document;
use crate::formats::sqlite::{
    SqliteFilteredTablePage, SqliteQueryResult, SqliteSchemaInfo, SqliteTableQuery,
    inspect_sqlite_schema, query_sqlite_table_filtered, sqlite_result_to_csv,
    sqlite_result_to_json, sqlite_result_to_markdown,
};
use crate::theme::{Theme, font_family_fallback};

pub const SQLITE_ROWS_PER_PAGE: usize = 100;

pub type SqliteClickCb = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type SqliteStringCb = Box<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type SqliteUsizeCb = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type SqliteSortCb = Box<dyn Fn(Option<(String, bool)>, &mut Window, &mut gpui::App)>;
pub type SqliteCellSelectCb = Box<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
/// `(table_name, global_row_offset, col_name)`
pub type SqliteBlobHexCb = Box<dyn Fn(String, usize, String, &mut Window, &mut gpui::App)>;

/// Which input box currently holds keyboard focus in [`render_sqlite_view_ex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqliteInputFocus {
    SqlQuery,
    TableFilter,
}

/// View options for [`render_sqlite_view_ex`].
#[derive(Debug, Clone)]
pub struct SqliteViewOptions<'a> {
    pub selected_table: Option<&'a str>,
    pub sqlite_page: usize,
    pub rows_per_page: usize,
    pub table_query: SqliteTableQuery,
    pub sql_query_text: &'a str,
    pub input_focus: Option<SqliteInputFocus>,
    pub input_cursor: usize,
    pub show_schema: bool,
    pub show_query_results: bool,
    pub selected_cell: Option<(usize, usize)>,
    pub font_family: Option<&'a str>,
}

impl Default for SqliteViewOptions<'static> {
    fn default() -> Self {
        Self {
            selected_table: None,
            sqlite_page: 0,
            rows_per_page: SQLITE_ROWS_PER_PAGE,
            table_query: SqliteTableQuery::default(),
            sql_query_text: "",
            input_focus: None,
            input_cursor: 0,
            show_schema: false,
            show_query_results: false,
            selected_cell: None,
            font_family: None,
        }
    }
}

/// Interactive callbacks for [`render_sqlite_view_ex`].
#[derive(Default)]
pub struct SqliteViewCallbacks {
    pub on_select_table: Option<SqliteStringCb>,
    pub on_page: Option<SqliteUsizeCb>,
    pub on_sort: Option<SqliteSortCb>,
    pub on_focus_filter: Option<SqliteClickCb>,
    pub on_clear_filter: Option<SqliteClickCb>,
    pub on_toggle_fast_count: Option<SqliteClickCb>,
    pub on_toggle_schema: Option<SqliteClickCb>,
    pub on_focus_sql_query: Option<SqliteClickCb>,
    pub on_run_sql_query: Option<SqliteClickCb>,
    pub on_clear_sql_query: Option<SqliteClickCb>,
    pub on_select_cell: Option<SqliteCellSelectCb>,
    pub on_copy_cell: Option<SqliteStringCb>,
    pub on_open_blob_hex: Option<SqliteBlobHexCb>,
    pub on_export_csv: Option<SqliteClickCb>,
    pub on_export_json: Option<SqliteClickCb>,
    pub on_export_markdown: Option<SqliteClickCb>,
}

/// Export format enum for [`export_sqlite_grid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SqliteExportFormat {
    Csv,
    Json,
    Markdown,
}

/// Serialize either active SQL query results or the current table page for 1-click Export.
pub fn export_sqlite_grid(
    columns: &[String],
    rows: &[Vec<String>],
    format: SqliteExportFormat,
) -> String {
    match format {
        SqliteExportFormat::Csv => sqlite_result_to_csv(columns, rows),
        SqliteExportFormat::Json => sqlite_result_to_json(columns, rows),
        SqliteExportFormat::Markdown => sqlite_result_to_markdown(columns, rows),
    }
}

/// Returns `true` if a formatted cell value represents a SQLite BLOB placeholder (`<blob N B>`).
pub fn is_blob_placeholder(cell: &str) -> bool {
    cell.starts_with("<blob ") && cell.ends_with(" B>")
}

fn chip_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .px(px(7.0))
        .py(px(2.5))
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

fn render_input_text(
    text: &str,
    placeholder: &str,
    focused: bool,
    cursor: usize,
    theme: &Theme,
) -> AnyElement {
    if text.is_empty() && !focused {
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
            .child(SharedString::from(text.to_string()))
            .into_any_element();
    }
    let chars: Vec<char> = text.chars().collect();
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

/// Backwards-compatible SQLite viewer entry point.
///
/// Wave 4 (`workspace-integrator`) should call [`render_sqlite_view_ex`] with cached
/// schema/page/query results from `ViewCache` so zero `rusqlite` calls run inside `render()`.
pub fn render_sqlite_view<FTable, FPage>(
    doc: &Document,
    theme: &Theme,
    selected_table: Option<&str>,
    sqlite_page: usize,
    on_select_table: FTable,
    on_page: FPage,
) -> AnyElement
where
    FTable: Fn(String, &mut Window, &mut gpui::App) + 'static,
    FPage: Fn(usize, &mut Window, &mut gpui::App) + 'static,
{
    let Some(path) = doc.path.as_deref() else {
        return render_sqlite_view_ex(
            doc,
            None,
            None,
            None,
            theme,
            SqliteViewOptions::default(),
            SqliteViewCallbacks::default(),
        );
    };

    let schema_res = inspect_sqlite_schema(path).map_err(|e| e.to_string());
    let active_table = schema_res.as_ref().ok().and_then(|schema| {
        selected_table
            .filter(|name| {
                schema.tables.iter().any(|t| t.name == *name)
                    || schema.views.iter().any(|v| v.name == *name)
            })
            .map(ToOwned::to_owned)
            .or_else(|| schema.tables.first().map(|t| t.name.clone()))
            .or_else(|| schema.views.first().map(|v| v.name.clone()))
    });

    let query = SqliteTableQuery::default();
    let page_res = active_table.as_deref().map(|tbl| {
        query_sqlite_table_filtered(path, tbl, &query, sqlite_page, SQLITE_ROWS_PER_PAGE)
            .map_err(|e| e.to_string())
    });

    let opts = SqliteViewOptions {
        selected_table: active_table.as_deref(),
        sqlite_page,
        rows_per_page: SQLITE_ROWS_PER_PAGE,
        table_query: query,
        ..SqliteViewOptions::default()
    };
    let cb = SqliteViewCallbacks {
        on_select_table: Some(Box::new(on_select_table)),
        on_page: Some(Box::new(on_page)),
        ..SqliteViewCallbacks::default()
    };

    render_sqlite_view_ex(
        doc,
        Some(&schema_res),
        page_res.as_ref(),
        None,
        theme,
        opts,
        cb,
    )
}

/// Zero-I/O SQLite viewer reading strictly from `ViewCache`-populated schema, page, and
/// ad-hoc SQL query results.
///
/// Includes: interactive SQL Query Runner bar (with elapsed ms, error banner, results grid),
/// Schema / DDL / Views / Indexes / Foreign Keys inspector toggle, column sort & filter bar,
/// full-cell inspector with "Open BLOB in Hex", and 1-click Export CSV / JSON / Markdown.
pub fn render_sqlite_view_ex(
    doc: &Document,
    cached_schema: Option<&Result<SqliteSchemaInfo, String>>,
    cached_page: Option<&Result<SqliteFilteredTablePage, String>>,
    cached_query_result: Option<&SqliteQueryResult>,
    theme: &Theme,
    options: SqliteViewOptions<'_>,
    mut cb: SqliteViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(options.font_family.unwrap_or("")));

    if doc.path.is_none() {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("No SQLite database path available.")
            .into_any_element();
    }

    let schema = match cached_schema {
        Some(Ok(s)) => s,
        Some(Err(err)) => {
            return div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .p(px(20.0))
                .bg(theme.bg_surface)
                .text_sm()
                .text_color(theme.error)
                .child(SharedString::from(format!(
                    "Failed to open SQLite DB: {err}"
                )))
                .into_any_element();
        }
        None => {
            return div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .bg(theme.bg_surface)
                .text_sm()
                .text_color(theme.text_muted)
                .child("Loading SQLite schema...")
                .into_any_element();
        }
    };

    if schema.tables.is_empty() && schema.views.is_empty() {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("SQLite database has no tables or views.")
            .into_any_element();
    }

    let active_table = options
        .selected_table
        .filter(|name| {
            schema.tables.iter().any(|t| t.name == *name)
                || schema.views.iter().any(|v| v.name == *name)
        })
        .or_else(|| schema.tables.first().map(|t| t.name.as_str()))
        .or_else(|| schema.views.first().map(|v| v.name.as_str()))
        .unwrap_or("");

    // Left sidebar: Tables + Views + Schema object counts.
    let on_select_table = cb.on_select_table.take().map(Rc::new);
    let mut sidebar = div()
        .id("sqlite-tables-scroll")
        .flex()
        .flex_col()
        .w(px(216.0))
        .h_full()
        .flex_shrink_0()
        .bg(theme.bg_elevated)
        .border_r_1()
        .border_color(theme.border_subtle)
        .overflow_y_scroll()
        .child(
            div()
                .px(px(10.0))
                .py(px(7.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(SharedString::from(format!(
                    "Tables ({})",
                    schema.tables.len()
                ))),
        );

    for (idx, tbl) in schema.tables.iter().enumerate() {
        let is_active = tbl.name == active_table;
        let mut item = div()
            .id(SharedString::from(format!("sqlite-tbl-{idx}")))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .text_xs()
            .bg(if is_active {
                theme.bg_selection
            } else {
                theme.bg_elevated
            })
            .text_color(if is_active {
                theme.text_accent
            } else {
                theme.text_primary
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover_bg))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(tbl.name.clone())),
            )
            .child(
                div()
                    .text_color(theme.text_muted)
                    .flex_shrink_0()
                    .child(SharedString::from(format!("{}c", tbl.columns.len()))),
            );
        if let Some(on_sel) = on_select_table.clone() {
            let name = tbl.name.clone();
            item = item.on_click(move |_ev, window, cx| on_sel(name.clone(), window, cx));
        }
        sidebar = sidebar.child(item);
    }

    if !schema.views.is_empty() {
        sidebar = sidebar.child(
            div()
                .mt(px(4.0))
                .px(px(10.0))
                .py(px(6.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .border_t_1()
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(SharedString::from(format!(
                    "Views ({})",
                    schema.views.len()
                ))),
        );
        for (idx, view) in schema.views.iter().enumerate() {
            let is_active = view.name == active_table;
            let mut item = div()
                .id(SharedString::from(format!("sqlite-view-{idx}")))
                .px(px(10.0))
                .py(px(6.0))
                .text_xs()
                .bg(if is_active {
                    theme.bg_selection
                } else {
                    theme.bg_elevated
                })
                .text_color(if is_active {
                    theme.text_accent
                } else {
                    theme.text_secondary
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .child(SharedString::from(view.name.clone()));
            if let Some(on_sel) = on_select_table.clone() {
                let name = view.name.clone();
                item = item.on_click(move |_ev, window, cx| on_sel(name.clone(), window, cx));
            }
            sidebar = sidebar.child(item);
        }
    }

    sidebar = sidebar.child(
        div()
            .mt(px(8.0))
            .px(px(10.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .text_color(theme.text_muted)
            .child(SharedString::from(format!(
                "{} indexes · {} triggers",
                schema.indexes.len(),
                schema.triggers.len()
            ))),
    );

    // Interactive SQL Query Runner bar (top of right pane).
    let sql_focused = options.input_focus == Some(SqliteInputFocus::SqlQuery);
    let mut sql_input = div()
        .id("sqlite-sql-input")
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .h(px(26.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if sql_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_input_text(
            options.sql_query_text,
            "SQL (read-only): SELECT * FROM ... LIMIT 100",
            sql_focused,
            options.input_cursor,
            theme,
        ));
    if let Some(on_focus_sql) = cb.on_focus_sql_query.take() {
        sql_input = sql_input.cursor_text().on_click(on_focus_sql);
    }

    let mut sql_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_accent)
                .flex_shrink_0()
                .child("SQL:"),
        )
        .child(sql_input);

    if let Some(on_run) = cb.on_run_sql_query.take() {
        sql_bar = sql_bar.child(chip_btn("sqlite-run-sql", "Run", false, theme).on_click(on_run));
    }
    if (!options.sql_query_text.is_empty() || cached_query_result.is_some())
        && let Some(on_clear) = cb.on_clear_sql_query.take()
    {
        sql_bar =
            sql_bar.child(chip_btn("sqlite-clear-sql", "Clear", false, theme).on_click(on_clear));
    }
    if let Some(on_toggle_schema) = cb.on_toggle_schema.take() {
        sql_bar = sql_bar.child(
            chip_btn(
                "sqlite-schema-toggle",
                if options.show_schema {
                    "Data Grid"
                } else {
                    "Schema / DDL"
                },
                options.show_schema,
                theme,
            )
            .on_click(on_toggle_schema),
        );
    }

    // Main content of right pane: Schema Inspector OR SQL Query Results OR Table Data Grid.
    let main_right = if options.show_schema {
        render_schema_inspector(schema, active_table, theme, &mono_font)
    } else if options.show_query_results
        && let Some(qres) = cached_query_result
    {
        render_query_result_pane(
            qres,
            theme,
            &mono_font,
            options.selected_cell,
            cb.on_select_cell.take(),
            cb.on_copy_cell.take(),
            cb.on_export_csv.take(),
            cb.on_export_json.take(),
            cb.on_export_markdown.take(),
        )
    } else {
        render_table_grid_pane(active_table, cached_page, theme, &mono_font, &options, cb)
    };

    let right_pane = div()
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .overflow_hidden()
        .child(sql_bar)
        .child(main_right);

    div()
        .flex()
        .flex_row()
        .size_full()
        .bg(theme.bg_surface)
        .child(sidebar)
        .child(right_pane)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_query_result_pane(
    result: &SqliteQueryResult,
    theme: &Theme,
    mono_font: &SharedString,
    selected_cell: Option<(usize, usize)>,
    on_select_cell: Option<SqliteCellSelectCb>,
    on_copy_cell: Option<SqliteStringCb>,
    on_export_csv: Option<SqliteClickCb>,
    on_export_json: Option<SqliteClickCb>,
    on_export_markdown: Option<SqliteClickCb>,
) -> AnyElement {
    let mut status_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle);

    let left_status = if let Some(err) = &result.error {
        div()
            .text_xs()
            .text_color(theme.error)
            .child(SharedString::from(format!(
                "Query error ({} ms): {err}",
                result.elapsed_ms
            )))
    } else {
        let trunc = if result.truncated { " (truncated)" } else { "" };
        div()
            .text_xs()
            .text_color(theme.success)
            .child(SharedString::from(format!(
                "Query OK  ·  {} rows{trunc}  ·  {} ms",
                result.total_returned, result.elapsed_ms
            )))
    };

    let mut export_group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0();
    if result.error.is_none() {
        if let Some(on_csv) = on_export_csv {
            export_group = export_group
                .child(chip_btn("sqlite-q-csv", "Export CSV", false, theme).on_click(on_csv));
        }
        if let Some(on_json) = on_export_json {
            export_group = export_group
                .child(chip_btn("sqlite-q-json", "Export JSON", false, theme).on_click(on_json));
        }
        if let Some(on_md) = on_export_markdown {
            export_group = export_group
                .child(chip_btn("sqlite-q-md", "Export MD", false, theme).on_click(on_md));
        }
    }

    status_bar = status_bar.child(left_status).child(export_group);

    if let Some(err) = &result.error {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .overflow_hidden()
            .child(status_bar)
            .child(
                div()
                    .p(px(16.0))
                    .text_xs()
                    .font_family(mono_font.clone())
                    .text_color(theme.error)
                    .child(SharedString::from(err.clone())),
            )
            .into_any_element();
    }

    render_data_grid(
        status_bar.into_any_element(),
        None,
        &result.columns,
        &result.rows,
        0,
        None,
        selected_cell,
        theme,
        mono_font,
        None,
        on_select_cell,
        on_copy_cell,
        None,
    )
}

fn render_table_grid_pane(
    active_table: &str,
    cached_page: Option<&Result<SqliteFilteredTablePage, String>>,
    theme: &Theme,
    mono_font: &SharedString,
    options: &SqliteViewOptions<'_>,
    cb: SqliteViewCallbacks,
) -> AnyElement {
    let page_data = match cached_page {
        Some(Ok(p)) => p,
        Some(Err(err)) => {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .text_sm()
                .text_color(theme.error)
                .child(SharedString::from(format!(
                    "Failed to query \"{active_table}\": {err}"
                )))
                .into_any_element();
        }
        None => {
            return div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .text_sm()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Loading table \"{active_table}\"..."
                )))
                .into_any_element();
        }
    };

    let rpp = page_data.rows_per_page.max(1);
    let current_page = page_data.page;
    let row_offset = current_page * rpp;
    let total_pages = page_data.total_rows.map(|t| t.div_ceil(rpp).max(1));
    let can_prev = current_page > 0;
    let can_next = match total_pages {
        Some(tp) => current_page + 1 < tp,
        None => page_data.has_more,
    };

    let on_page = cb.on_page.map(Rc::new);

    let rows_count_label = match page_data.total_rows {
        Some(total) => format!("{total} rows"),
        None => format!("{}+ rows (fast)", row_offset + page_data.rows.len()),
    };
    let page_label = match total_pages {
        Some(tp) => format!("Page {} / {tp}", current_page + 1),
        None => format!("Page {}", current_page + 1),
    };

    let mut prev_btn = div()
        .id("sqlite-page-prev")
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
    if can_prev && let Some(ref on_p) = on_page {
        let p_cb = on_p.clone();
        let target = current_page.saturating_sub(1);
        prev_btn = prev_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(move |_ev, window, cx| p_cb(target, window, cx));
    }

    let mut next_btn = div()
        .id("sqlite-page-next")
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
    if can_next && let Some(ref on_p) = on_page {
        let p_cb = on_p.clone();
        let target = current_page + 1;
        next_btn = next_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(move |_ev, window, cx| p_cb(target, window, cx));
    }

    let filter_focused = options.input_focus == Some(SqliteInputFocus::TableFilter);
    let mut filter_input = div()
        .id("sqlite-filter-input")
        .flex()
        .flex_row()
        .items_center()
        .w(px(190.0))
        .h(px(22.0))
        .px(px(7.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if filter_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_input_text(
            &options.table_query.filter_text,
            "Filter rows...",
            filter_focused,
            options.input_cursor,
            theme,
        ));
    if let Some(on_ff) = cb.on_focus_filter {
        filter_input = filter_input.cursor_text().on_click(on_ff);
    }

    let mut left_hdr = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(SharedString::from(page_data.table_name.clone())),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(rows_count_label)),
        )
        .child(filter_input);

    if !options.table_query.filter_text.is_empty()
        && let Some(on_cf) = cb.on_clear_filter
    {
        left_hdr =
            left_hdr.child(chip_btn("sqlite-flt-clear", "Clear", false, theme).on_click(on_cf));
    }

    if let Some(on_fast) = cb.on_toggle_fast_count {
        left_hdr = left_hdr.child(
            chip_btn(
                "sqlite-fast-count",
                "Fast Paging",
                options.table_query.skip_exact_count,
                theme,
            )
            .on_click(on_fast),
        );
    }

    let mut right_hdr = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0();

    if let Some(on_csv) = cb.on_export_csv {
        right_hdr =
            right_hdr.child(chip_btn("sqlite-exp-csv", "CSV", false, theme).on_click(on_csv));
    }
    if let Some(on_json) = cb.on_export_json {
        right_hdr =
            right_hdr.child(chip_btn("sqlite-exp-json", "JSON", false, theme).on_click(on_json));
    }
    if let Some(on_md) = cb.on_export_markdown {
        right_hdr = right_hdr.child(chip_btn("sqlite-exp-md", "MD", false, theme).on_click(on_md));
    }

    right_hdr = right_hdr
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(page_label)),
        )
        .child(prev_btn)
        .child(next_btn);

    let grid_header_bar = div()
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
        .child(left_hdr)
        .child(right_hdr)
        .into_any_element();

    let current_sort = options
        .table_query
        .sort_col
        .as_deref()
        .map(|col| (col, options.table_query.sort_asc));

    render_data_grid(
        grid_header_bar,
        Some(active_table),
        &page_data.columns,
        &page_data.rows,
        row_offset,
        current_sort,
        options.selected_cell,
        theme,
        mono_font,
        cb.on_sort,
        cb.on_select_cell,
        cb.on_copy_cell,
        cb.on_open_blob_hex,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_data_grid(
    header_bar: AnyElement,
    table_name_for_blob: Option<&str>,
    columns: &[String],
    rows: &[Vec<String>],
    row_offset: usize,
    sort: Option<(&str, bool)>,
    selected_cell: Option<(usize, usize)>,
    theme: &Theme,
    mono_font: &SharedString,
    on_sort: Option<SqliteSortCb>,
    on_select_cell: Option<SqliteCellSelectCb>,
    on_copy_cell: Option<SqliteStringCb>,
    on_open_blob_hex: Option<SqliteBlobHexCb>,
) -> AnyElement {
    let on_sort = on_sort.map(Rc::new);
    let on_select_cell = on_select_cell.map(Rc::new);

    // Sticky pinned column header row.
    let mut col_row = div()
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

    for (c_idx, col) in columns.iter().enumerate() {
        let sort_ind = match sort {
            Some((s_col, true)) if s_col == col => " ▲",
            Some((s_col, false)) if s_col == col => " ▼",
            _ => "",
        };
        let next_sort = match sort {
            Some((s_col, true)) if s_col == col => Some((col.clone(), false)),
            Some((s_col, false)) if s_col == col => None,
            _ => Some((col.clone(), true)),
        };
        let is_sorted = sort.is_some_and(|(s_col, _)| s_col == col);

        let mut hdr = div()
            .id(SharedString::from(format!("sqlite-col-hdr-{c_idx}")))
            .w(px(160.0))
            .flex_shrink_0()
            .px(px(8.0))
            .py(px(6.0))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if is_sorted {
                theme.text_accent
            } else {
                theme.text_primary
            })
            .border_r_1()
            .border_color(theme.border_subtle)
            .overflow_hidden()
            .whitespace_nowrap()
            .child(SharedString::from(format!("{col}{sort_ind}")));

        if let Some(ref s_cb) = on_sort {
            let cb_clone = s_cb.clone();
            hdr = hdr
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| cb_clone(next_sort.clone(), window, cx));
        }
        col_row = col_row.child(hdr);
    }

    // Vertically scrollable rows body.
    let mut body = div()
        .id("sqlite-rows-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .font_family(mono_font.clone());

    if rows.is_empty() {
        body = body.child(
            div()
                .px(px(14.0))
                .py(px(16.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No rows returned."),
        );
    } else {
        for (r_idx, row) in rows.iter().enumerate() {
            let global_r = row_offset + r_idx;
            let bg = if r_idx % 2 == 0 {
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
                        .child(SharedString::from((global_r + 1).to_string())),
                );

            for c in 0..columns.len() {
                let cell = row.get(c).map(String::as_str).unwrap_or("");
                let is_selected = selected_cell == Some((r_idx, c));
                let is_null = cell == "NULL";
                let is_blob = is_blob_placeholder(cell);

                let mut cell_el = div()
                    .id(SharedString::from(format!("sqlite-cell-{r_idx}-{c}")))
                    .w(px(160.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(5.0))
                    .text_xs()
                    .bg(if is_selected { theme.bg_selection } else { bg })
                    .text_color(if is_null {
                        theme.text_muted
                    } else if is_blob {
                        theme.warning
                    } else {
                        theme.text_primary
                    })
                    .border_r_1()
                    .border_color(if is_selected {
                        theme.border_focus
                    } else {
                        theme.border_subtle
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(cell.to_string()));

                if let Some(ref sel_cb) = on_select_cell {
                    let cb_clone = sel_cb.clone();
                    cell_el = cell_el
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .on_click(move |_ev, window, cx| cb_clone(r_idx, c, window, cx));
                }
                row_el = row_el.child(cell_el);
            }
            body = body.child(row_el);
        }
    }

    // Full-cell inspector + "Open BLOB in Hex" bottom bar.
    let cell_inspector = selected_cell.and_then(|(sel_r, sel_c)| {
        let cell_val = rows.get(sel_r)?.get(sel_c)?;
        let col_name = columns.get(sel_c)?;
        let is_blob = is_blob_placeholder(cell_val);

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
                            .child(SharedString::from(format!(
                                "R{} · {col_name}:",
                                row_offset + sel_r + 1
                            ))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_family(mono_font.clone())
                            .text_color(theme.text_primary)
                            .child(SharedString::from(cell_val.clone())),
                    ),
            );

        let mut btns = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0();
        if let Some(copy_cb) = on_copy_cell {
            let v = cell_val.clone();
            btns = btns.child(
                chip_btn("sqlite-copy-cell", "Copy Value", false, theme)
                    .on_click(move |_ev, window, cx| copy_cb(v.clone(), window, cx)),
            );
        }
        if is_blob
            && let Some(tbl_name) = table_name_for_blob
            && let Some(blob_cb) = on_open_blob_hex
        {
            let tbl = tbl_name.to_string();
            let col = col_name.clone();
            let global_offset = row_offset + sel_r;
            btns = btns.child(
                chip_btn("sqlite-open-blob-hex", "Open BLOB in Hex", true, theme).on_click(
                    move |_ev, window, cx| {
                        blob_cb(tbl.clone(), global_offset, col.clone(), window, cx);
                    },
                ),
            );
        }

        bar = bar.child(btns);
        Some(bar)
    });

    let mut container = div()
        .flex()
        .flex_col()
        .flex_1()
        .overflow_hidden()
        .child(header_bar)
        .child(
            div()
                .id("sqlite-grid-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_x_scroll()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .h_full()
                        .min_w_full()
                        .child(col_row)
                        .child(body),
                ),
        );

    if let Some(inspector) = cell_inspector {
        container = container.child(inspector);
    }

    container.into_any_element()
}

fn render_schema_inspector(
    schema: &SqliteSchemaInfo,
    active_table: &str,
    theme: &Theme,
    mono_font: &SharedString,
) -> AnyElement {
    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .p(px(14.0))
        .font_family(mono_font.clone());

    if let Some(tbl) = schema.tables.iter().find(|t| t.name == active_table) {
        content = content.child(
            div()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(theme.text_primary)
                .child(SharedString::from(format!("Table: {}", tbl.name))),
        );

        // Columns (`PRAGMA table_info`).
        let mut col_table = div()
            .flex()
            .flex_col()
            .rounded(px(4.0))
            .border_1()
            .border_color(theme.border_subtle)
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .bg(theme.bg_toolbar)
                    .px(px(10.0))
                    .py(px(5.0))
                    .border_b_1()
                    .border_color(theme.border)
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_secondary)
                    .child(div().w(px(36.0)).child("#"))
                    .child(div().w(px(170.0)).child("Column"))
                    .child(div().w(px(110.0)).child("Type"))
                    .child(div().w(px(80.0)).child("Flags"))
                    .child(div().flex_1().child("Default")),
            );

        for c in &tbl.columns {
            let mut flags = Vec::new();
            if c.pk > 0 {
                flags.push("PK");
            }
            if c.not_null {
                flags.push("NOT NULL");
            }
            col_table =
                col_table.child(
                    div()
                        .flex()
                        .flex_row()
                        .px(px(10.0))
                        .py(px(4.0))
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .child(
                            div()
                                .w(px(36.0))
                                .text_color(theme.text_muted)
                                .child(SharedString::from(c.cid.to_string())),
                        )
                        .child(
                            div()
                                .w(px(170.0))
                                .text_color(theme.text_primary)
                                .child(SharedString::from(c.name.clone())),
                        )
                        .child(
                            div()
                                .w(px(110.0))
                                .text_color(theme.syn_type)
                                .child(SharedString::from(c.col_type.clone())),
                        )
                        .child(
                            div()
                                .w(px(80.0))
                                .text_color(if c.pk > 0 {
                                    theme.warning
                                } else {
                                    theme.text_secondary
                                })
                                .child(SharedString::from(flags.join(" "))),
                        )
                        .child(div().flex_1().text_color(theme.text_muted).child(
                            SharedString::from(
                                c.default_value.clone().unwrap_or_else(|| "—".to_string()),
                            ),
                        )),
                );
        }
        content = content.child(col_table);

        // Foreign keys (`PRAGMA foreign_key_list`).
        if !tbl.foreign_keys.is_empty() {
            let mut fk_box = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(10.0))
                .rounded(px(4.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_accent)
                        .child(SharedString::from(format!(
                            "Foreign Keys ({})",
                            tbl.foreign_keys.len()
                        ))),
                );
            for fk in &tbl.foreign_keys {
                fk_box = fk_box.child(div().text_xs().text_color(theme.text_primary).child(
                    SharedString::from(format!(
                        "{} -> {}.{}  (ON DELETE {}, ON UPDATE {})",
                        fk.from_col, fk.target_table, fk.to_col, fk.on_delete, fk.on_update
                    )),
                ));
            }
            content = content.child(fk_box);
        }

        // Table DDL.
        if let Some(ddl) = &tbl.sql {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(10.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_muted)
                            .child("CREATE TABLE DDL"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(ddl.clone())),
                    ),
            );
        }
    }

    // Views, Indexes, and Triggers across the database.
    for (section_title, items) in [
        ("Views", &schema.views),
        ("Indexes", &schema.indexes),
        ("Triggers", &schema.triggers),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(4.0))
            .bg(theme.bg_elevated)
            .border_1()
            .border_color(theme.border_subtle)
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_accent)
                    .child(SharedString::from(format!(
                        "{section_title} ({})",
                        items.len()
                    ))),
            );
        for obj in items {
            sec = sec.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(theme.border_subtle)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(SharedString::from(format!(
                                "{}  (on {})",
                                obj.name, obj.table_name
                            ))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(
                                obj.sql
                                    .clone()
                                    .unwrap_or_else(|| "/* auto-generated */".to_string()),
                            )),
                    ),
            );
        }
        content = content.child(sec);
    }

    div()
        .id("sqlite-schema-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .overflow_x_scroll()
        .child(content)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_blob_placeholders_and_exports_all_formats() {
        assert!(is_blob_placeholder("<blob 64 B>"));
        assert!(!is_blob_placeholder("hello"));
        assert!(!is_blob_placeholder("NULL"));

        let cols = vec!["id".to_string(), "name".to_string()];
        let rows = vec![vec!["1".to_string(), "Alice".to_string()]];
        assert!(export_sqlite_grid(&cols, &rows, SqliteExportFormat::Csv).contains("id,name"));
        assert!(export_sqlite_grid(&cols, &rows, SqliteExportFormat::Json).contains("\"Alice\""));
        assert!(
            export_sqlite_grid(&cols, &rows, SqliteExportFormat::Markdown)
                .contains("| id | name |")
        );
    }
}
