use crate::document::Document;
use crate::formats::{DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, format_hex_page};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub fn render_hex_view<FPrev, FNext>(
    doc: &Document,
    theme: &Theme,
    on_prev_page: FPrev,
    on_next_page: FNext,
) -> AnyElement
where
    FPrev: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FNext: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let bytes: &[u8] = if doc.kind.is_binary() {
        &doc.raw_bytes
    } else {
        doc.text.as_bytes()
    };

    let page = format_hex_page(bytes, doc.hex_page, DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE);

    let toolbar = div()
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
                .text_xs()
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!(
                    "Hex Inspector  ·  {} bytes  ·  Page {} / {}",
                    page.total_bytes,
                    page.page + 1,
                    page.total_pages
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .id("hex-prev")
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .on_click(on_prev_page)
                        .child("Prev"),
                )
                .child(
                    div()
                        .id("hex-next")
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .on_click(on_next_page)
                        .child("Next"),
                ),
        );

    let mut rows = div()
        .flex()
        .flex_col()
        .w_full()
        .p(px(10.0))
        .gap(px(2.0))
        .font_family("Consolas");

    for row in page.rows {
        let mut hex_str = String::with_capacity(row.hex_bytes.len() * 3 + 2);
        for (i, byte_hex) in row.hex_bytes.iter().enumerate() {
            if i == 8 {
                hex_str.push(' ');
            }
            hex_str.push_str(byte_hex);
            hex_str.push(' ');
        }
        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(16.0))
                .text_xs()
                .child(
                    div()
                        .w(px(76.0))
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!("{:08X}", row.offset))),
                )
                .child(
                    div()
                        .w(px(410.0))
                        .text_color(theme.syn_number)
                        .child(SharedString::from(hex_str)),
                )
                .child(
                    div()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(row.ascii)),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(toolbar)
        .child(
            div()
                .id("hex-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(rows),
        )
        .into_any_element()
}
