use crate::document::Document;
use crate::formats::{JsonNodeKind, flatten_json, validate_json};
use crate::theme::Theme;
use crate::viewers::cache::CachedJson;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;

const JSON_MAX_NODES: usize = 500;

#[allow(clippy::too_many_arguments)]
pub fn render_json_view<FFormat, FMinify, FToggle, FCopyPath, FJump>(
    doc: &Document,
    cached: Option<&CachedJson>,
    theme: &Theme,
    collapsed: &HashSet<String>,
    json_query: &str,
    on_format: FFormat,
    on_minify: FMinify,
    on_toggle_path: FToggle,
    on_copy_path: FCopyPath,
    on_jump_to_error: FJump,
) -> AnyElement
where
    FFormat: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FMinify: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FToggle: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
    FCopyPath: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
    FJump: Fn(usize, usize, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_toggle_path = Rc::new(on_toggle_path);
    let on_copy_path = Rc::new(on_copy_path);
    let query_lower = json_query.trim().to_ascii_lowercase();
    let filtering = !query_lower.is_empty();

    let data: Cow<'_, CachedJson> = match cached {
        Some(c) => Cow::Borrowed(c),
        None => Cow::Owned(CachedJson {
            validation: validate_json(&doc.text),
            tree: flatten_json(&doc.text, JSON_MAX_NODES),
        }),
    };
    let validation = &data.validation;

    let status_text = if validation.is_valid {
        let s = &validation.stats;
        let key_word = if s.keys == 1 { "key" } else { "keys" };
        let obj_word = if s.objects == 1 { "object" } else { "objects" };
        let arr_word = if s.arrays == 1 { "array" } else { "arrays" };
        format!(
            "Valid JSON  ·  {} {}  ·  {} {}  ·  {} {}  ·  depth {}",
            s.keys, key_word, s.objects, obj_word, s.arrays, arr_word, s.max_depth
        )
    } else if let Some(err) = &validation.error {
        format!(
            "Invalid JSON (line {}, col {}): {} (click to jump)",
            err.line, err.column, err.message
        )
    } else {
        "Invalid JSON".to_string()
    };

    let mut status_el = div()
        .id("json-status-banner")
        .flex_1()
        .text_xs()
        .text_color(if validation.is_valid {
            theme.success
        } else {
            theme.error
        })
        .child(SharedString::from(status_text));

    if let Some(err) = &validation.error {
        let line = err.line;
        let col = err.column;
        status_el = status_el
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(move |_ev, window, cx| {
                on_jump_to_error(line, col, window, cx);
            });
    }

    let mut right_controls = div().flex().flex_row().items_center().gap(px(6.0)).flex_shrink_0();
    if filtering {
        right_controls = right_controls.child(
            div()
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_focus)
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!("Filter: \"{json_query}\""))),
        );
    }
    right_controls = right_controls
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
        );

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(8.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(status_el)
        .child(right_controls);

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(14.0))
        .font_family("Consolas");

    match &data.tree {
        Ok(rows) => {
            let truncated = rows.len() >= JSON_MAX_NODES;
            let mut path_stack: Vec<String> = Vec::new();
            let mut skip_depth: Option<usize> = None;
            let mut shown_count = 0usize;

            for (idx, row_data) in rows.iter().enumerate() {
                if !filtering
                    && let Some(sd) = skip_depth
                {
                    if row_data.depth > sd {
                        continue;
                    } else {
                        skip_depth = None;
                    }
                }

                // Build a stable JSONPath-like key for collapse tracking and copy-path.
                path_stack.truncate(row_data.depth);
                let seg = row_data.key.clone().unwrap_or_else(|| {
                    if row_data.depth == 0 {
                        "$".to_string()
                    } else {
                        format!("#{idx}")
                    }
                });
                path_stack.push(seg);
                let node_path = path_stack.join(".");

                if filtering {
                    let key_hit = row_data
                        .key
                        .as_deref()
                        .is_some_and(|k| k.to_ascii_lowercase().contains(&query_lower));
                    let val_hit = row_data.preview.to_ascii_lowercase().contains(&query_lower);
                    if !key_hit && !val_hit {
                        continue;
                    }
                }

                shown_count += 1;
                let is_container = matches!(row_data.kind, JsonNodeKind::Object | JsonNodeKind::Array)
                    && row_data.child_count.unwrap_or(0) > 0;
                let is_collapsed = !filtering && is_container && collapsed.contains(&node_path);

                let indent = px((row_data.depth as f32) * 16.0);
                let val_color = match row_data.kind {
                    JsonNodeKind::String => theme.syn_string,
                    JsonNodeKind::Number => theme.syn_number,
                    JsonNodeKind::Bool => theme.syn_bool,
                    JsonNodeKind::Null => theme.text_muted,
                    JsonNodeKind::Object | JsonNodeKind::Array => theme.syn_punctuation,
                };

                let mut row = div()
                    .id(SharedString::from(format!("json-row-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pl(indent)
                    .pr(px(6.0))
                    .py(px(1.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .hover(|s| s.bg(theme.hover_bg));

                if is_container && !filtering {
                    let indicator = if is_collapsed { "▸" } else { "▾" };
                    let toggle_cb = on_toggle_path.clone();
                    let toggle_path = node_path.clone();
                    row = row
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            toggle_cb(toggle_path.clone(), window, cx);
                        })
                        .child(
                            div()
                                .w(px(12.0))
                                .text_color(theme.text_muted)
                                .child(indicator),
                        );
                } else {
                    row = row.child(div().w(px(12.0)));
                }

                if let Some(k) = &row_data.key {
                    row = row.child(
                        div()
                            .text_color(theme.syn_key)
                            .child(SharedString::from(format!("\"{k}\":"))),
                    );
                }
                row = row.child(
                    div()
                        .text_color(val_color)
                        .child(SharedString::from(row_data.preview.clone())),
                );

                // Subtle copy-path chip.
                let copy_cb = on_copy_path.clone();
                let copy_path = node_path.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("json-cp-{idx}")))
                        .ml(px(6.0))
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_badge).text_color(theme.text_primary))
                        .on_click(move |_ev, window, cx| {
                            copy_cb(copy_path.clone(), window, cx);
                        })
                        .child("cp"),
                );

                body = body.child(row);

                if is_collapsed {
                    skip_depth = Some(row_data.depth);
                }
            }

            if filtering && shown_count == 0 {
                body = body.child(
                    div()
                        .px(px(6.0))
                        .py(px(8.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "No JSON nodes match \"{json_query}\"."
                        ))),
                );
            }

            if truncated {
                body = body.child(
                    div()
                        .mt(px(8.0))
                        .px(px(6.0))
                        .py(px(4.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Tree truncated: showing first {JSON_MAX_NODES} nodes — switch to Raw to view the full JSON."
                        ))),
                );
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
                .overflow_x_scroll()
                .child(body),
        )
        .into_any_element()
}
