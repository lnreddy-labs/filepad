use crate::document::Document;
use crate::formats::{DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, format_hex_page, inspect_bytes_at};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::rc::Rc;

fn inspector_cell(label: &str, value: String, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .min_w(px(76.0))
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .text_xs()
                .font_family("Consolas")
                .text_color(theme.text_primary)
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

pub fn render_hex_view<FPrev, FNext, FOffset>(
    doc: &Document,
    theme: &Theme,
    selected_offset: usize,
    stream_bytes: Option<&[u8]>,
    on_prev_page: FPrev,
    on_next_page: FNext,
    on_select_offset: FOffset,
) -> AnyElement
where
    FPrev: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FNext: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FOffset: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_select_offset = Rc::new(on_select_offset);
    let bytes_per_page = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;

    let (slice, page_base_offset, total_bytes, current_page, total_pages) = if doc.is_streaming {
        let total = doc.total_file_bytes as usize;
        let pages = total.div_ceil(bytes_per_page).max(1);
        let cur = doc.hex_page.min(pages.saturating_sub(1));
        let base = cur * bytes_per_page;
        (stream_bytes.unwrap_or(&[]), base, total, cur, pages)
    } else {
        let full_bytes: &[u8] = if doc.kind.is_binary() {
            &doc.raw_bytes
        } else {
            doc.text.as_bytes()
        };
        let pages = full_bytes.len().div_ceil(bytes_per_page).max(1);
        let cur = doc.hex_page.min(pages.saturating_sub(1));
        let base = cur * bytes_per_page;
        (full_bytes, base, full_bytes.len(), cur, pages)
    };

    let page = if doc.is_streaming {
        format_hex_page(slice, 0, DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE)
    } else {
        format_hex_page(slice, current_page, DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE)
    };

    let can_prev = current_page > 0;
    let can_next = current_page + 1 < total_pages;

    let range_text = if total_bytes == 0 || page.rows.is_empty() {
        "0 bytes".to_string()
    } else {
        let start = if doc.is_streaming {
            page_base_offset + page.rows[0].offset
        } else {
            page.rows[0].offset
        };
        let last_row = &page.rows[page.rows.len() - 1];
        let end = (if doc.is_streaming {
            page_base_offset + last_row.offset
        } else {
            last_row.offset
        }) + last_row.hex_bytes.len().saturating_sub(1);
        format!("0x{start:08X} – 0x{end:08X}")
    };

    let mut prev_btn = div()
        .id("hex-prev")
        .px(px(8.0))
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
    if can_prev {
        prev_btn = prev_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(on_prev_page);
    }

    let mut next_btn = div()
        .id("hex-next")
        .px(px(8.0))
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
    if can_next {
        next_btn = next_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(on_next_page);
    }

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
                    "Hex Inspector{}  ·  {range_text}  ·  {total_bytes} bytes  ·  Page {} / {}",
                    if doc.is_streaming { " (Streaming)" } else { "" },
                    current_page + 1,
                    total_pages
                ))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(prev_btn)
                .child(next_btn),
        );

    let mut rows = div()
        .flex()
        .flex_col()
        .w_full()
        .p(px(10.0))
        .gap(px(2.0))
        .font_family("Consolas");

    for (r_idx, row) in page.rows.iter().enumerate() {
        let mut hex_str = String::with_capacity(row.hex_bytes.len() * 3 + 2);
        for (i, byte_hex) in row.hex_bytes.iter().enumerate() {
            if i == 8 {
                hex_str.push(' ');
            }
            hex_str.push_str(byte_hex);
            hex_str.push(' ');
        }
        let abs_offset = if doc.is_streaming {
            page_base_offset + row.offset
        } else {
            row.offset
        };
        let row_end = abs_offset + row.hex_bytes.len();
        let is_selected = selected_offset >= abs_offset && selected_offset < row_end;
        let on_off = on_select_offset.clone();

        rows = rows.child(
            div()
                .id(SharedString::from(format!("hex-row-{r_idx}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(16.0))
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .text_xs()
                .bg(if is_selected {
                    theme.bg_selection
                } else {
                    theme.bg_surface
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    on_off(abs_offset, window, cx);
                })
                .child(
                    div()
                        .w(px(76.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!("{abs_offset:08X}"))),
                )
                .child(
                    div()
                        .w(px(410.0))
                        .flex_shrink_0()
                        .text_color(theme.syn_number)
                        .child(SharedString::from(hex_str)),
                )
                .child(
                    div()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(row.ascii.clone())),
                ),
        );
    }

    let inspect_rel = if doc.is_streaming {
        selected_offset.saturating_sub(page_base_offset)
    } else {
        selected_offset
    };

    let inspector = match inspect_bytes_at(slice, inspect_rel) {
        Some(info) => {
            let display_offset = if doc.is_streaming {
                page_base_offset + info.offset
            } else {
                info.offset
            };
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(14.0))
                .px(px(12.0))
                .py(px(8.0))
                .bg(theme.bg_elevated)
                .border_t_1()
                .border_color(theme.border_subtle)
                .child(inspector_cell(
                    "Offset",
                    format!("0x{display_offset:08X} ({display_offset})"),
                    theme,
                ))
                .child(inspector_cell("u8", info.u8_val.to_string(), theme))
                .child(inspector_cell("i8", info.i8_val.to_string(), theme))
                .child(inspector_cell(
                    "u16 LE",
                    info.u16_le.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                    theme,
                ))
                .child(inspector_cell(
                    "u16 BE",
                    info.u16_be.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                    theme,
                ))
                .child(inspector_cell(
                    "u32 LE",
                    info.u32_le.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                    theme,
                ))
                .child(inspector_cell(
                    "u32 BE",
                    info.u32_be.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                    theme,
                ))
                .child(inspector_cell(
                    "f32 LE",
                    info.f32_le
                        .map(|v| format!("{v:.4}"))
                        .unwrap_or_else(|| "—".into()),
                    theme,
                ))
                .child(inspector_cell(
                    "ASCII",
                    format!("'{}'", info.ascii_char),
                    theme,
                ))
        }
        None => div()
            .px(px(12.0))
            .py(px(8.0))
            .bg(theme.bg_elevated)
            .border_t_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .text_color(theme.text_muted)
            .child("Byte Inspector: no byte selected"),
    };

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
                .overflow_x_scroll()
                .child(rows),
        )
        .child(inspector)
        .into_any_element()
}
