use crate::document::Document;
use crate::formats::{JsonNodeKind, flatten_json, validate_json};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub fn render_json_view<FFormat, FMinify>(
    doc: &Document,
    theme: &Theme,
    on_format: FFormat,
    on_minify: FMinify,
) -> AnyElement
where
    FFormat: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FMinify: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let validation = validate_json(&doc.text);

    let status_text = if validation.is_valid {
        let s = &validation.stats;
        format!(
            "Valid JSON  ·  {} keys  ·  {} objects  ·  {} arrays  ·  depth {}",
            s.keys, s.objects, s.arrays, s.max_depth
        )
    } else if let Some(err) = &validation.error {
        format!(
            "Invalid JSON (line {}, col {}): {}",
            err.line, err.column, err.message
        )
    } else {
        "Invalid JSON".to_string()
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(12.0))
        .py(px(8.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .text_color(if validation.is_valid {
                    theme.success
                } else {
                    theme.error
                })
                .child(SharedString::from(status_text)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .id("json-format-btn")
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_click(on_format)
                        .child("Pretty Format"),
                )
                .child(
                    div()
                        .id("json-minify-btn")
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_click(on_minify)
                        .child("Minify"),
                ),
        );

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(14.0))
        .font_family("Consolas");

    match flatten_json(&doc.text, 500) {
        Ok(rows) => {
            for row_data in rows {
                let indent = px((row_data.depth as f32) * 16.0);
                let val_color = match row_data.kind {
                    JsonNodeKind::String => theme.syn_string,
                    JsonNodeKind::Number => theme.syn_number,
                    JsonNodeKind::Bool => theme.syn_bool,
                    JsonNodeKind::Null => theme.text_muted,
                    JsonNodeKind::Object | JsonNodeKind::Array => theme.syn_punctuation,
                };
                let mut row = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pl(indent)
                    .text_xs();
                if let Some(k) = row_data.key {
                    row = row.child(
                        div()
                            .text_color(theme.syn_key)
                            .child(SharedString::from(format!("\"{k}\":"))),
                    );
                }
                row = row.child(
                    div()
                        .text_color(val_color)
                        .child(SharedString::from(row_data.preview)),
                );
                body = body.child(row);
            }
        }
        Err(_) => {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(doc.text.clone())),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("json-tree-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}
