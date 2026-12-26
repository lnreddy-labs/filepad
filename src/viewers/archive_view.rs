use crate::document::Document;
use crate::formats::list_zip_entries;
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::rc::Rc;

const MAX_ARCHIVE_ENTRIES: usize = 500;

/// Read-only ZIP archive listing view; clicking a file entry calls `on_open_entry`.
pub fn render_archive_view<FOpen>(
    doc: &Document,
    theme: &Theme,
    on_open_entry: FOpen,
) -> AnyElement
where
    FOpen: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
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
            .child("No archive path available.")
            .into_any_element();
    };

    let entries = match list_zip_entries(path, MAX_ARCHIVE_ENTRIES) {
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
                .child(SharedString::from(format!("Failed to read archive: {err}")))
                .into_any_element();
        }
    };

    let total_compressed: u64 = entries.iter().map(|e| e.compressed_size).sum();
    let total_uncompressed: u64 = entries.iter().map(|e| e.uncompressed_size).sum();
    let overall_ratio = if total_uncompressed > 0 {
        format!(
            "{:.0}%",
            (total_compressed as f64 / total_uncompressed as f64) * 100.0
        )
    } else {
        "—".to_string()
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .text_xs()
        .child(
            div()
                .text_color(theme.text_primary)
                .child("ZIP Archive"),
        )
        .child(
            div()
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!("{} entries", entries.len()))),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "{} → {} ({overall_ratio})",
                    Document::format_size(total_uncompressed as usize),
                    Document::format_size(total_compressed as usize),
                ))),
        );

    let col_header = div()
        .flex()
        .flex_row()
        .items_center()
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.text_muted)
        .child(div().flex_1().child("Entry"))
        .child(div().w(px(100.0)).flex_shrink_0().child("Uncompressed"))
        .child(div().w(px(100.0)).flex_shrink_0().child("Compressed"))
        .child(div().w(px(64.0)).flex_shrink_0().child("Ratio"));

    let on_open_entry = Rc::new(on_open_entry);
    let mut body = div().flex().flex_col().w_full();

    for (idx, entry) in entries.into_iter().enumerate() {
        let ratio = if !entry.is_dir && entry.uncompressed_size > 0 {
            format!(
                "{:.0}%",
                (entry.compressed_size as f64 / entry.uncompressed_size as f64) * 100.0
            )
        } else {
            "—".to_string()
        };

        let bg = if idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };

        let mut row = div()
            .id(SharedString::from(format!("zip-entry-{idx}")))
            .flex()
            .flex_row()
            .items_center()
            .px(px(12.0))
            .py(px(5.0))
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(if entry.is_dir {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    })
                    .child(SharedString::from(entry.name.clone())),
            )
            .child(
                div()
                    .w(px(100.0))
                    .flex_shrink_0()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(if entry.is_dir {
                        "—".to_string()
                    } else {
                        Document::format_size(entry.uncompressed_size as usize)
                    })),
            )
            .child(
                div()
                    .w(px(100.0))
                    .flex_shrink_0()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(if entry.is_dir {
                        "—".to_string()
                    } else {
                        Document::format_size(entry.compressed_size as usize)
                    })),
            )
            .child(
                div()
                    .w(px(64.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(ratio)),
            );

        if !entry.is_dir {
            let open_cb = on_open_entry.clone();
            let entry_name = entry.name.clone();
            row = row
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    open_cb(entry_name.clone(), window, cx);
                });
        }

        body = body.child(row);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(col_header)
        .child(
            div()
                .id("archive-entries-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(body),
        )
        .into_any_element()
}
