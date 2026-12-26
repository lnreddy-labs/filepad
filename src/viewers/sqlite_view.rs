use crate::document::Document;
use crate::formats::{list_sqlite_tables, query_sqlite_table_page};
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::rc::Rc;

const SQLITE_ROWS_PER_PAGE: usize = 100;

/// Read-only SQLite viewer with left table list and right paginated data grid.
pub fn render_sqlite_view<FTable, FPage>(
    doc: &Document,
    theme: &Theme,
    selected_table: Option<&str>,
    sqlite_page: usize,
    on_select_table: FTable,
    on_page: FPage,
) -> AnyElement
where
    FTable: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
    FPage: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let Some(path) = doc.path.as_deref() else {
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
    };

    let tables = match list_sqlite_tables(path) {
        Ok(list) => list,
        Err(err) => {
            return div()
                .flex()
                .items_center()
                .justify_center()
                .size_full()
                .p(px(20.0))
                .bg(theme.bg_surface)
                .text_sm()
                .text_color(theme.error)
                .child(SharedString::from(format!("Failed to open SQLite DB: {err}")))
                .into_any_element();
        }
    };

    if tables.is_empty() {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("SQLite database has no tables.")
            .into_any_element();
    }

    let active_table = selected_table
        .filter(|name| tables.iter().any(|t| t == name))
        .unwrap_or(tables[0].as_str());

    let on_select_table = Rc::new(on_select_table);
    let mut table_list = div()
        .id("sqlite-tables-scroll")
        .flex()
        .flex_col()
        .w(px(200.0))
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
                .text_color(theme.text_muted)
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(SharedString::from(format!("Tables ({})", tables.len()))),
        );

    for (idx, table_name) in tables.iter().enumerate() {
        let is_active = table_name == active_table;
        let on_sel = on_select_table.clone();
        let name = table_name.clone();
        table_list = table_list.child(
            div()
                .id(SharedString::from(format!("sqlite-tbl-{idx}")))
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
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    on_sel(name.clone(), window, cx);
                })
                .child(SharedString::from(table_name.clone())),
        );
    }

    let right_pane = match query_sqlite_table_page(path, active_table, sqlite_page, SQLITE_ROWS_PER_PAGE) {
        Ok(page_data) => {
            let total_pages = page_data.total_rows.div_ceil(SQLITE_ROWS_PER_PAGE).max(1);
            let current_page = page_data.page.min(total_pages.saturating_sub(1));
            let row_offset = current_page * SQLITE_ROWS_PER_PAGE;
            let can_prev = current_page > 0;
            let can_next = current_page + 1 < total_pages;
            let on_page = Rc::new(on_page);

            let mut prev_btn = div()
                .id("sqlite-page-prev")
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
                .id("sqlite-page-next")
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

            let grid_header_bar = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(6.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .text_xs()
                        .child(
                            div()
                                .text_color(theme.text_primary)
                                .child(SharedString::from(page_data.table_name.clone())),
                        )
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(format!("{} rows", page_data.total_rows))),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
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
                        .child(next_btn),
                );

            let mut col_row = div()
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

            for col in &page_data.columns {
                col_row = col_row.child(
                    div()
                        .min_w(px(140.0))
                        .flex_shrink_0()
                        .px(px(8.0))
                        .py(px(6.0))
                        .text_xs()
                        .text_color(theme.text_primary)
                        .border_r_1()
                        .border_color(theme.border_subtle)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(col.clone())),
                );
            }

            let mut body = div().flex().flex_col();
            for (r_idx, row) in page_data.rows.iter().enumerate() {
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
                            .w(px(52.0))
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(5.0))
                            .text_xs()
                            .text_color(theme.text_muted)
                            .border_r_1()
                            .border_color(theme.border_subtle)
                            .child(SharedString::from((row_offset + r_idx + 1).to_string())),
                    );
                for c in 0..page_data.columns.len() {
                    let cell = row.get(c).map(|s| s.as_str()).unwrap_or("");
                    row_el = row_el.child(
                        div()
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
                            .child(SharedString::from(cell.to_string())),
                    );
                }
                body = body.child(row_el);
            }

            div()
                .flex()
                .flex_col()
                .flex_1()
                .h_full()
                .overflow_hidden()
                .child(grid_header_bar)
                .child(
                    div()
                        .id("sqlite-grid-scroll")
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
                                .child(col_row)
                                .child(body),
                        ),
                )
                .into_any_element()
        }
        Err(err) => div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(20.0))
            .text_sm()
            .text_color(theme.error)
            .child(SharedString::from(format!(
                "Failed to query table \"{active_table}\": {err}"
            )))
            .into_any_element(),
    };

    div()
        .flex()
        .flex_row()
        .size_full()
        .bg(theme.bg_surface)
        .child(table_list)
        .child(right_pane)
        .into_any_element()
}
