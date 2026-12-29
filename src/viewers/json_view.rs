use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

use gpui::{
    AnyElement, ClickEvent, FontWeight, IntoElement, ParentElement, SharedString, Styled, Window,
    div, prelude::*, px,
};

use crate::document::Document;
use crate::formats::json::{
    DEFAULT_JSON_MAX_NODES, JsonNodeKind, JsonTreeRow, ParsedJsonl, ParsedTableLike,
    json_array_to_table, matches_json_query, parse_jsonl,
};
use crate::theme::{Theme, font_family_fallback};
use crate::viewers::cache::{CachedJson, DEFAULT_JSONL_PAGE_SIZE};

/// Maximum bytes cloned for the raw fallback preview when JSON is invalid.
pub const INVALID_JSON_PREVIEW_MAX_BYTES: usize = 16 * 1024;

pub type JsonClickCb = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type JsonStringCb = Box<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type JsonJumpCb = Box<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type JsonUsizeCb = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;

fn empty_collapsed_set() -> &'static HashSet<String> {
    static EMPTY: OnceLock<HashSet<String>> = OnceLock::new();
    EMPTY.get_or_init(HashSet::new)
}

/// View options for [`render_json_view_ex`].
#[derive(Debug, Clone)]
pub struct JsonViewOptions<'a> {
    pub collapsed: &'a HashSet<String>,
    pub json_query: &'a str,
    pub query_focused: bool,
    pub query_cursor: usize,
    pub view_as_table: bool,
    pub jsonl_mode: bool,
    pub jsonl_page: usize,
    pub jsonl_expanded_line: Option<usize>,
    pub max_nodes: usize,
    pub font_family: Option<&'a str>,
}

impl Default for JsonViewOptions<'static> {
    fn default() -> Self {
        Self {
            collapsed: empty_collapsed_set(),
            json_query: "",
            query_focused: false,
            query_cursor: 0,
            view_as_table: false,
            jsonl_mode: false,
            jsonl_page: 0,
            jsonl_expanded_line: None,
            max_nodes: DEFAULT_JSON_MAX_NODES,
            font_family: None,
        }
    }
}

/// Optional interactive callbacks for [`render_json_view_ex`].
#[derive(Default)]
pub struct JsonViewCallbacks {
    pub on_format: Option<JsonClickCb>,
    pub on_minify: Option<JsonClickCb>,
    pub on_sort_keys: Option<JsonClickCb>,
    pub on_toggle_path: Option<JsonStringCb>,
    pub on_copy_path: Option<JsonStringCb>,
    pub on_copy_value: Option<JsonStringCb>,
    pub on_jump_to_error: Option<JsonJumpCb>,
    pub on_focus_query: Option<JsonClickCb>,
    pub on_clear_query: Option<JsonClickCb>,
    pub on_expand_all: Option<JsonClickCb>,
    pub on_collapse_all: Option<JsonClickCb>,
    pub on_toggle_table_view: Option<JsonClickCb>,
    pub on_toggle_jsonl_mode: Option<JsonClickCb>,
    pub on_jsonl_page: Option<JsonUsizeCb>,
    pub on_jsonl_toggle_record: Option<JsonUsizeCb>,
    pub on_load_more: Option<JsonUsizeCb>,
}

/// Collect all collapsible container paths from flattened JSON rows (helper for "Collapse All").
pub fn collect_collapsible_paths(rows: &[JsonTreeRow]) -> HashSet<String> {
    rows.iter()
        .filter(|row| {
            matches!(row.kind, JsonNodeKind::Object | JsonNodeKind::Array)
                && row.child_count.unwrap_or(0) > 0
        })
        .map(|row| row.path.clone())
        .collect()
}

/// Clip an arbitrary text string to at most `max_bytes` on a UTF-8 char boundary.
pub fn clip_preview_text(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

/// Returns `true` if the document path suggests JSONL / NDJSON.
pub fn is_jsonl_path(doc: &Document) -> bool {
    doc.path
        .as_deref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl") || ext.eq_ignore_ascii_case("ndjson"))
}

fn render_text_with_cursor(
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

fn toolbar_chip(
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

/// Backwards-compatible JSON viewer entry point (delegates to [`render_json_view_ex`]).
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
    FFormat: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    FMinify: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    FToggle: Fn(String, &mut Window, &mut gpui::App) + 'static,
    FCopyPath: Fn(String, &mut Window, &mut gpui::App) + 'static,
    FJump: Fn(usize, usize, &mut Window, &mut gpui::App) + 'static,
{
    let opts = JsonViewOptions {
        collapsed,
        json_query,
        jsonl_mode: is_jsonl_path(doc),
        ..JsonViewOptions::default()
    };
    let cb = JsonViewCallbacks {
        on_format: Some(Box::new(on_format)),
        on_minify: Some(Box::new(on_minify)),
        on_toggle_path: Some(Box::new(on_toggle_path)),
        on_copy_path: Some(Box::new(on_copy_path)),
        on_jump_to_error: Some(Box::new(on_jump_to_error)),
        ..JsonViewCallbacks::default()
    };
    render_json_view_ex(doc, cached, None, theme, opts, cb)
}

/// Full-featured JSON / JSONC / JSONL viewer with JSONPath filtering, View-as-Table,
/// JSONL record inspection, Copy Path/Value, Sort Keys, Expand/Collapse All, and Load More.
pub fn render_json_view_ex(
    doc: &Document,
    cached: Option<&CachedJson>,
    cached_jsonl: Option<&ParsedJsonl>,
    theme: &Theme,
    options: JsonViewOptions<'_>,
    cb: JsonViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(options.font_family.unwrap_or("")));
    let use_jsonl = options.jsonl_mode || is_jsonl_path(doc);

    if use_jsonl {
        return render_jsonl_body(doc, cached_jsonl, theme, &mono_font, options, cb);
    }

    let on_toggle_path = cb.on_toggle_path.map(Rc::new);
    let on_copy_path = cb.on_copy_path.map(Rc::new);
    let on_copy_value = cb.on_copy_value.map(Rc::new);
    let query_trimmed = options.json_query.trim();
    let filtering = !query_trimmed.is_empty();
    let max_nodes = options.max_nodes.max(1);

    let data: Cow<'_, CachedJson> = match cached {
        Some(c) => Cow::Borrowed(c),
        None => Cow::Owned(CachedJson::build(&doc.text, max_nodes)),
    };
    let validation = &data.validation;

    let status_text = if validation.is_valid {
        let s = &validation.stats;
        let kind_label = if data.is_jsonc {
            "Valid JSONC"
        } else {
            "Valid JSON"
        };
        let key_word = if s.keys == 1 { "key" } else { "keys" };
        let obj_word = if s.objects == 1 { "object" } else { "objects" };
        let arr_word = if s.arrays == 1 { "array" } else { "arrays" };
        format!(
            "{kind_label}  ·  {} {}  ·  {} {}  ·  {} {}  ·  depth {}",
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

    let mut status_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .flex_1()
        .overflow_hidden();

    if data.is_jsonc {
        status_row = status_row.child(
            div()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.warning)
                .text_color(theme.warning)
                .flex_shrink_0()
                .child("JSONC"),
        );
    }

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

    if let Some(err) = &validation.error
        && let Some(on_jump) = cb.on_jump_to_error
    {
        let line = err.line;
        let col = err.column;
        status_el = status_el
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(move |_ev, window, cx| {
                on_jump(line, col, window, cx);
            });
    }
    status_row = status_row.child(status_el);

    let mut right_controls = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0();

    if data.is_array_table_eligible
        && let Some(on_toggle_table) = cb.on_toggle_table_view
    {
        right_controls = right_controls.child(
            toolbar_chip(
                "json-table-toggle",
                if options.view_as_table {
                    "Tree View"
                } else {
                    "View as Table"
                },
                options.view_as_table,
                theme,
            )
            .on_click(on_toggle_table),
        );
    }

    if let Some(on_toggle_jsonl) = cb.on_toggle_jsonl_mode {
        right_controls = right_controls.child(
            toolbar_chip("json-jsonl-toggle", "JSONL", false, theme).on_click(on_toggle_jsonl),
        );
    }

    if !options.view_as_table && validation.is_valid {
        if let Some(on_expand) = cb.on_expand_all {
            right_controls = right_controls.child(
                toolbar_chip("json-expand-all", "Expand All", false, theme).on_click(on_expand),
            );
        }
        if let Some(on_collapse) = cb.on_collapse_all {
            right_controls = right_controls.child(
                toolbar_chip("json-collapse-all", "Collapse All", false, theme)
                    .on_click(on_collapse),
            );
        }
    }

    if let Some(on_sort) = cb.on_sort_keys {
        right_controls = right_controls
            .child(toolbar_chip("json-sort-keys", "Sort Keys", false, theme).on_click(on_sort));
    }

    if let Some(on_format) = cb.on_format {
        right_controls = right_controls.child(
            toolbar_chip("json-format-btn", "Pretty Format", false, theme).on_click(on_format),
        );
    }

    if let Some(on_minify) = cb.on_minify {
        right_controls = right_controls
            .child(toolbar_chip("json-minify-btn", "Minify", false, theme).on_click(on_minify));
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(status_row)
        .child(right_controls);

    // Interactive JSONPath / substring filter bar.
    let mut filter_input = div()
        .id("json-query-input")
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if options.query_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_text_with_cursor(
            options.json_query,
            "Filter JSONPath ($.items[*].id, ..email) or text...",
            options.query_focused,
            options.query_cursor,
            theme,
        ));

    if let Some(on_focus) = cb.on_focus_query {
        filter_input = filter_input.cursor_text().on_click(on_focus);
    }

    let mut filter_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .flex_shrink_0()
                .child("Query:"),
        )
        .child(filter_input);

    if filtering && let Some(on_clear) = cb.on_clear_query {
        filter_bar = filter_bar
            .child(toolbar_chip("json-query-clear", "Clear", false, theme).on_click(on_clear));
    }

    // "View as Table" mode for JSON arrays.
    if options.view_as_table && data.is_array_table_eligible {
        let table_cow: Option<Cow<'_, ParsedTableLike>> = match &data.array_table {
            Some(t) => Some(Cow::Borrowed(t)),
            None => json_array_to_table(&doc.text, 1_000).map(Cow::Owned),
        };
        if let Some(table) = table_cow {
            let content = render_json_array_table(
                &table,
                query_trimmed,
                theme,
                &mono_font,
                on_copy_value.clone(),
            );
            return div()
                .flex()
                .flex_col()
                .size_full()
                .bg(theme.bg_surface)
                .child(header)
                .child(filter_bar)
                .child(content)
                .into_any_element();
        }
    }

    // Tree view body.
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(14.0))
        .font_family(mono_font);

    match &data.tree {
        Ok(rows) => {
            let mut skip_depth: Option<usize> = None;
            let mut shown_count = 0usize;

            for (idx, row_data) in rows.iter().enumerate() {
                if !filtering && let Some(sd) = skip_depth {
                    if row_data.depth > sd {
                        continue;
                    } else {
                        skip_depth = None;
                    }
                }

                if filtering && !matches_json_query(row_data, query_trimmed) {
                    continue;
                }

                shown_count += 1;
                let node_path = &row_data.path;
                let is_container =
                    matches!(row_data.kind, JsonNodeKind::Object | JsonNodeKind::Array)
                        && row_data.child_count.unwrap_or(0) > 0;
                let is_collapsed =
                    !filtering && is_container && options.collapsed.contains(node_path.as_str());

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
                    .py(px(1.5))
                    .rounded(px(3.0))
                    .text_xs()
                    .hover(|s| s.bg(theme.hover_bg));

                if is_container && !filtering {
                    let indicator = if is_collapsed { "▸" } else { "▾" };
                    if let Some(toggle_cb) = on_toggle_path.clone() {
                        let toggle_path = node_path.clone();
                        row = row.cursor_pointer().on_click(move |_ev, window, cx| {
                            toggle_cb(toggle_path.clone(), window, cx);
                        });
                    }
                    row = row.child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .text_color(theme.text_muted)
                            .child(indicator),
                    );
                } else {
                    row = row.child(div().w(px(12.0)).flex_shrink_0());
                }

                if filtering {
                    row = row.child(
                        div()
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .child(SharedString::from(node_path.clone())),
                    );
                } else if let Some(k) = &row_data.key {
                    let label = if k.starts_with('[') && k.ends_with(']') {
                        format!("{k}:")
                    } else {
                        format!("\"{k}\":")
                    };
                    row = row.child(
                        div()
                            .text_color(theme.syn_key)
                            .whitespace_nowrap()
                            .child(SharedString::from(label)),
                    );
                }

                row = row.child(
                    div()
                        .text_color(val_color)
                        .whitespace_nowrap()
                        .child(SharedString::from(row_data.preview.clone())),
                );

                // Copy canonical JSONPath (`$.items[0]`).
                if let Some(copy_cb) = on_copy_path.clone() {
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
                            .on_click(move |ev, window, cx| {
                                cx.stop_propagation();
                                let _ = ev;
                                copy_cb(copy_path.clone(), window, cx);
                            })
                            .child("Path"),
                    );
                }

                // Copy full un-truncated raw value.
                if let Some(copy_val_cb) = on_copy_value.clone() {
                    let raw_val = row_data.raw_value.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("json-cv-{idx}")))
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .text_xs()
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_badge).text_color(theme.text_primary))
                            .on_click(move |_ev, window, cx| {
                                cx.stop_propagation();
                                copy_val_cb(raw_val.clone(), window, cx);
                            })
                            .child("Value"),
                    );
                }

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
                            "No JSON nodes match \"{query_trimmed}\"."
                        ))),
                );
            }

            if data.truncated {
                let next_limit = (data.max_nodes.max(DEFAULT_JSON_MAX_NODES))
                    .saturating_add(DEFAULT_JSON_MAX_NODES);
                let mut banner = div()
                    .mt(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(format!(
                        "Showing {} of {} nodes (tree truncated to keep UI fast).",
                        rows.len(),
                        data.total_nodes
                    )));

                if let Some(on_load_more) = cb.on_load_more {
                    banner = banner.child(
                        toolbar_chip(
                            "json-load-more",
                            format!("Load More (+{DEFAULT_JSON_MAX_NODES})"),
                            false,
                            theme,
                        )
                        .on_click(move |_ev, window, cx| {
                            on_load_more(next_limit, window, cx);
                        }),
                    );
                }
                body = body.child(banner);
            }
        }
        Err(_) => {
            let (clipped, was_clipped) =
                clip_preview_text(&doc.text, INVALID_JSON_PREVIEW_MAX_BYTES);
            body = body.child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(clipped)),
            );
            if was_clipped {
                body = body.child(
                    div()
                        .mt(px(8.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Preview clipped to {} KB — switch to Raw view to inspect or edit the full file.",
                            INVALID_JSON_PREVIEW_MAX_BYTES / 1024
                        ))),
                );
            }
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(filter_bar)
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

fn render_json_array_table(
    table: &ParsedTableLike,
    query: &str,
    theme: &Theme,
    mono_font: &SharedString,
    on_copy_value: Option<Rc<JsonStringCb>>,
) -> AnyElement {
    let needle = query.to_ascii_lowercase();
    let filtered_rows: Vec<(usize, &Vec<String>)> = table
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            needle.is_empty()
                || row
                    .iter()
                    .any(|cell| cell.to_ascii_lowercase().contains(&needle))
        })
        .collect();

    let mut header_row = div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(48.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .border_r_1()
                .border_color(theme.border_subtle)
                .child("#"),
        );

    for h in &table.headers {
        header_row = header_row.child(
            div()
                .w(px(160.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .border_r_1()
                .border_color(theme.border_subtle)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(h.clone())),
        );
    }

    let mut body = div()
        .id("json-table-rows-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .font_family(mono_font.clone());

    for (display_idx, (src_idx, row)) in filtered_rows.iter().enumerate() {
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
                    .w(px(48.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(5.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .border_r_1()
                    .border_color(theme.border_subtle)
                    .child(SharedString::from(src_idx.to_string())),
            );
        for c in 0..table.headers.len() {
            let val = row.get(c).map(String::as_str).unwrap_or("");
            let mut cell = div()
                .id(SharedString::from(format!("json-tbl-{src_idx}-{c}")))
                .w(px(160.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(5.0))
                .text_xs()
                .text_color(theme.text_primary)
                .border_r_1()
                .border_color(theme.border_subtle)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(val.to_string()));
            if let Some(copy_cb) = on_copy_value.clone() {
                let copy_val = val.to_string();
                cell = cell
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover_bg))
                    .on_click(move |_ev, window, cx| {
                        copy_cb(copy_val.clone(), window, cx);
                    });
            }
            row_el = row_el.child(cell);
        }
        body = body.child(row_el);
    }

    if table.truncated {
        body = body.child(
            div()
                .px(px(12.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Showing first {} of {} array items.",
                    table.rows.len(),
                    table.total_rows
                ))),
        );
    }

    div()
        .id("json-table-hscroll")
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
                .child(header_row)
                .child(body),
        )
        .into_any_element()
}

fn render_jsonl_body(
    doc: &Document,
    cached_jsonl: Option<&ParsedJsonl>,
    theme: &Theme,
    mono_font: &SharedString,
    options: JsonViewOptions<'_>,
    cb: JsonViewCallbacks,
) -> AnyElement {
    let parsed: Cow<'_, ParsedJsonl> = match cached_jsonl {
        Some(p) if p.page == options.jsonl_page => Cow::Borrowed(p),
        _ => Cow::Owned(parse_jsonl(
            &doc.text,
            options.jsonl_page,
            DEFAULT_JSONL_PAGE_SIZE,
        )),
    };

    let total_pages = parsed.valid_count.div_ceil(parsed.page_size.max(1)).max(1);
    let current_page = parsed.page.min(total_pages.saturating_sub(1));
    let query_lower = options.json_query.trim().to_ascii_lowercase();

    let mut left_info = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .text_xs()
        .child(
            div()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.accent)
                .text_color(theme.text_accent)
                .font_weight(FontWeight::SEMIBOLD)
                .child("JSONL"),
        )
        .child(
            div()
                .text_color(theme.success)
                .child(SharedString::from(format!(
                    "{} valid records",
                    parsed.valid_count
                ))),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "{} columns",
                    parsed.headers.len()
                ))),
        );

    if !parsed.invalid_lines.is_empty() {
        left_info = left_info.child(div().text_color(theme.error).child(SharedString::from(
            format!("{} invalid line(s)", parsed.invalid_lines.len()),
        )));
    }

    let mut right_actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    if let Some(on_toggle_jsonl) = cb.on_toggle_jsonl_mode {
        right_actions = right_actions.child(
            toolbar_chip("jsonl-to-json", "JSON Tree", false, theme).on_click(on_toggle_jsonl),
        );
    }

    if total_pages > 1 {
        let on_page = cb.on_jsonl_page.map(Rc::new);
        let can_prev = current_page > 0;
        let can_next = current_page + 1 < total_pages;

        let mut prev_btn = toolbar_chip("jsonl-prev", "Prev", false, theme);
        if can_prev && let Some(p_cb) = on_page.clone() {
            let target = current_page.saturating_sub(1);
            prev_btn = prev_btn.on_click(move |_ev, window, cx| p_cb(target, window, cx));
        }

        let mut next_btn = toolbar_chip("jsonl-next", "Next", false, theme);
        if can_next && let Some(p_cb) = on_page {
            let target = current_page + 1;
            next_btn = next_btn.on_click(move |_ev, window, cx| p_cb(target, window, cx));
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

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(left_info)
        .child(right_actions);

    let mut filter_input = div()
        .id("jsonl-query-input")
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if options.query_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_text_with_cursor(
            options.json_query,
            "Filter JSONL records...",
            options.query_focused,
            options.query_cursor,
            theme,
        ));
    if let Some(on_focus) = cb.on_focus_query {
        filter_input = filter_input.cursor_text().on_click(on_focus);
    }

    let mut filter_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Filter:"),
        )
        .child(filter_input);
    if !query_lower.is_empty()
        && let Some(on_clear) = cb.on_clear_query
    {
        filter_bar = filter_bar
            .child(toolbar_chip("jsonl-query-clear", "Clear", false, theme).on_click(on_clear));
    }

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(filter_bar);

    // Invalid lines banner (up to 5 clickable jump pills).
    if !parsed.invalid_lines.is_empty() {
        let on_jump = cb.on_jump_to_error.map(Rc::new);
        let mut inv_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(5.0))
            .bg(theme.bg_elevated)
            .border_b_1()
            .border_color(theme.error)
            .text_xs()
            .text_color(theme.error)
            .child("Invalid JSONL lines:");

        for (i, inv) in parsed.invalid_lines.iter().take(5).enumerate() {
            let mut chip = div()
                .id(SharedString::from(format!("jsonl-inv-{i}")))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.error)
                .text_color(theme.error)
                .child(SharedString::from(format!(
                    "Line {}: {}",
                    inv.line_number,
                    clip_preview_text(&inv.error, 48).0
                )));
            if let Some(j_cb) = on_jump.clone() {
                let ln = inv.line_number;
                chip = chip.cursor_pointer().on_click(move |_ev, window, cx| {
                    j_cb(ln, 1, window, cx);
                });
            }
            inv_row = inv_row.child(chip);
        }
        if parsed.invalid_lines.len() > 5 {
            inv_row = inv_row.child(SharedString::from(format!(
                "+{} more",
                parsed.invalid_lines.len() - 5
            )));
        }
        root = root.child(inv_row);
    }

    // Sticky column header row.
    let mut header_row = div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .w(px(60.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .border_r_1()
                .border_color(theme.border_subtle)
                .child("Line"),
        );

    for h in &parsed.headers {
        header_row = header_row.child(
            div()
                .w(px(160.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .border_r_1()
                .border_color(theme.border_subtle)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(h.clone())),
        );
    }

    let on_toggle_rec = cb.on_jsonl_toggle_record.map(Rc::new);
    let on_copy_val = cb.on_copy_value.map(Rc::new);

    let mut rows_body = div()
        .id("jsonl-rows-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .font_family(mono_font.clone());

    for (r_idx, rec) in parsed.records.iter().enumerate() {
        if !query_lower.is_empty() && !rec.raw.to_ascii_lowercase().contains(&query_lower) {
            continue;
        }
        let is_expanded = options.jsonl_expanded_line == Some(rec.line_number);
        let bg = if is_expanded {
            theme.bg_active_line
        } else if r_idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };

        let mut row_el = div()
            .id(SharedString::from(format!("jsonl-rec-{}", rec.line_number)))
            .flex()
            .flex_row()
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .hover(|s| s.bg(theme.hover_bg));

        if let Some(tog) = on_toggle_rec.clone() {
            let ln = rec.line_number;
            row_el = row_el.cursor_pointer().on_click(move |_ev, window, cx| {
                tog(ln, window, cx);
            });
        }

        let marker = if is_expanded { "▾ " } else { "▸ " };
        row_el = row_el.child(
            div()
                .w(px(60.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(5.0))
                .text_xs()
                .text_color(theme.text_muted)
                .border_r_1()
                .border_color(theme.border_subtle)
                .child(SharedString::from(format!("{marker}{}", rec.line_number))),
        );

        for c in 0..parsed.headers.len() {
            let cell = rec.cells.get(c).map(String::as_str).unwrap_or("");
            row_el = row_el.child(
                div()
                    .w(px(160.0))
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

        rows_body = rows_body.child(row_el);

        if is_expanded {
            let (pretty_clipped, _) = clip_preview_text(&rec.pretty, 8 * 1024);
            let mut detail = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(14.0))
                .py(px(8.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(theme.border);

            let mut detail_hdr = div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_xs()
                .text_color(theme.text_accent)
                .child(SharedString::from(format!(
                    "Record at line {}",
                    rec.line_number
                )));
            if let Some(copy_cb) = on_copy_val.clone() {
                let full_pretty = rec.pretty.clone();
                detail_hdr = detail_hdr.child(
                    toolbar_chip(
                        format!("jsonl-copy-{}", rec.line_number),
                        "Copy JSON",
                        false,
                        theme,
                    )
                    .on_click(move |_ev, window, cx| {
                        copy_cb(full_pretty.clone(), window, cx);
                    }),
                );
            }
            detail = detail.child(detail_hdr).child(
                div()
                    .text_xs()
                    .text_color(theme.text_primary)
                    .child(SharedString::from(pretty_clipped)),
            );
            rows_body = rows_body.child(detail);
        }
    }

    root.child(
        div()
            .id("jsonl-hscroll")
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
                    .child(header_row)
                    .child(rows_body),
            ),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_preview_respects_utf8_boundaries() {
        let s = "héllo 🌍 world";
        let (clipped, was_clipped) = clip_preview_text(s, 7);
        assert!(was_clipped);
        assert!(clipped.len() <= 7);
        assert!(s.starts_with(&clipped));

        let (full, not_clipped) = clip_preview_text(s, 100);
        assert!(!not_clipped);
        assert_eq!(full, s);
    }

    #[test]
    fn collect_collapsible_paths_uses_canonical_paths() {
        let cached = CachedJson::build(r#"{"items": [{"id": 1}, {"id": 2}], "empty": {}}"#, 100);
        let rows = cached.tree.unwrap();
        let paths = collect_collapsible_paths(&rows);
        assert!(paths.contains("$"));
        assert!(paths.contains("$.items"));
        assert!(paths.contains("$.items[0]"));
        assert!(paths.contains("$.items[1]"));
        assert!(!paths.contains("$.empty"));
    }
}
