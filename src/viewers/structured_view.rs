use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::code::{TokenKind, tokenize_line};
use crate::formats::structured::{
    DEFAULT_STRUCTURED_MAX_NODES, FlattenedStructuredTree, StructuredError, StructuredNodeKind,
    StructuredValidation, filter_structured_tree, flatten_structured_tree, validate_toml,
    validate_xml, validate_yaml,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, FontWeight, IntoElement, ParentElement, SharedString,
    Styled, div, prelude::*, px, rgba,
};
use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

const FALLBACK_ERROR_PREVIEW_LINES: usize = 300;

fn empty_collapsed_set() -> &'static HashSet<String> {
    static EMPTY: OnceLock<HashSet<String>> = OnceLock::new();
    EMPTY.get_or_init(HashSet::new)
}

/// Options for [`render_structured_view_ex`].
#[derive(Debug, Clone)]
pub struct StructuredViewOptions<'a> {
    pub collapsed: &'a HashSet<String>,
    pub query: &'a str,
    pub max_nodes: usize,
    pub font_family: Option<&'a str>,
}

impl Default for StructuredViewOptions<'static> {
    fn default() -> Self {
        Self {
            collapsed: empty_collapsed_set(),
            query: "",
            max_nodes: DEFAULT_STRUCTURED_MAX_NODES,
            font_family: None,
        }
    }
}

pub type StructuredClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type StructuredJumpCb = Box<dyn Fn(usize, usize, &mut gpui::Window, &mut gpui::App)>;
pub type StructuredStringCb = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;
pub type StructuredPathsCb = Box<dyn Fn(Vec<String>, &mut gpui::Window, &mut gpui::App)>;
pub type StructuredConvertCb = Box<dyn Fn(FileKind, &mut gpui::Window, &mut gpui::App)>;

/// Interactive callbacks for [`render_structured_view_ex`].
pub struct StructuredViewCallbacks {
    pub on_pretty_format: StructuredClickCb,
    pub on_jump_to_error: StructuredJumpCb,
    pub on_toggle_path: StructuredStringCb,
    pub on_expand_all: StructuredClickCb,
    pub on_collapse_all: StructuredPathsCb,
    pub on_copy_path: StructuredStringCb,
    pub on_copy_value: StructuredStringCb,
    pub on_focus_filter: StructuredClickCb,
    pub on_clear_filter: StructuredClickCb,
    pub on_convert_format: StructuredConvertCb,
}

impl Default for StructuredViewCallbacks {
    fn default() -> Self {
        Self {
            on_pretty_format: Box::new(|_, _, _| {}),
            on_jump_to_error: Box::new(|_, _, _, _| {}),
            on_toggle_path: Box::new(|_, _, _| {}),
            on_expand_all: Box::new(|_, _, _| {}),
            on_collapse_all: Box::new(|_, _, _| {}),
            on_copy_path: Box::new(|path, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }),
            on_copy_value: Box::new(|val, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(val));
            }),
            on_focus_filter: Box::new(|_, _, _| {}),
            on_clear_filter: Box::new(|_, _, _| {}),
            on_convert_format: Box::new(|_, _, _| {}),
        }
    }
}

fn token_color(kind: TokenKind, theme: &Theme) -> gpui::Rgba {
    match kind {
        TokenKind::Keyword => theme.syn_keyword,
        TokenKind::String => theme.syn_string,
        TokenKind::Comment => theme.syn_comment,
        TokenKind::Number => theme.syn_number,
        TokenKind::Type => theme.syn_type,
        TokenKind::Operator => theme.syn_operator,
        TokenKind::Punctuation => theme.syn_punctuation,
        TokenKind::Attribute => theme.syn_attribute,
        TokenKind::Key => theme.syn_key,
        TokenKind::Bool => theme.syn_bool,
        TokenKind::Plain => theme.text_primary,
    }
}

fn node_value_color(kind: StructuredNodeKind, theme: &Theme) -> gpui::Rgba {
    match kind {
        StructuredNodeKind::String | StructuredNodeKind::Text => theme.syn_string,
        StructuredNodeKind::Number => theme.syn_number,
        StructuredNodeKind::Bool => theme.syn_bool,
        StructuredNodeKind::Datetime => theme.syn_type,
        StructuredNodeKind::Null | StructuredNodeKind::Comment => theme.text_muted,
        StructuredNodeKind::Attribute => theme.syn_attribute,
        StructuredNodeKind::Element => theme.syn_keyword,
        StructuredNodeKind::Mapping | StructuredNodeKind::Sequence => theme.syn_punctuation,
    }
}

fn lang_for_kind(kind: &FileKind) -> &'static str {
    match kind {
        FileKind::Yaml => "yaml",
        FileKind::Toml => "toml",
        FileKind::Xml => "xml",
        FileKind::Json => "json",
        _ => "text",
    }
}

fn convert_targets_for(kind: &FileKind) -> &'static [(FileKind, &'static str)] {
    match kind {
        FileKind::Yaml => &[(FileKind::Json, "→ JSON"), (FileKind::Toml, "→ TOML")],
        FileKind::Toml => &[(FileKind::Json, "→ JSON"), (FileKind::Yaml, "→ YAML")],
        FileKind::Json => &[(FileKind::Yaml, "→ YAML"), (FileKind::Toml, "→ TOML")],
        _ => &[],
    }
}

/// Backwards-compatible structured preview entry point for YAML, TOML, and XML.
/// Delegates directly to the unified collapsible tree explorer.
pub fn render_structured_view<FPretty, FJump>(
    doc: &Document,
    cached: Option<&StructuredValidation>,
    theme: &Theme,
    on_pretty_format: FPretty,
    on_jump_to_error: FJump,
) -> AnyElement
where
    FPretty: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FJump: Fn(usize, usize, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let cb = StructuredViewCallbacks {
        on_pretty_format: Box::new(on_pretty_format),
        on_jump_to_error: Box::new(on_jump_to_error),
        ..Default::default()
    };
    render_structured_view_ex(
        doc,
        cached,
        None,
        theme,
        StructuredViewOptions::default(),
        cb,
    )
}

/// Unified collapsible tree explorer for YAML, TOML, and XML with filter bar,
/// Expand/Collapse All, Copy Path/Value, error jump banner, and Convert to JSON/YAML/TOML actions.
pub fn render_structured_view_ex(
    doc: &Document,
    cached_validation: Option<&StructuredValidation>,
    cached_tree: Option<&Result<FlattenedStructuredTree, StructuredError>>,
    theme: &Theme,
    opts: StructuredViewOptions<'_>,
    cb: StructuredViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_toggle_path = Rc::new(cb.on_toggle_path);
    let on_copy_path = Rc::new(cb.on_copy_path);
    let on_copy_value = Rc::new(cb.on_copy_value);
    let on_convert = Rc::new(cb.on_convert_format);

    let validation: Cow<'_, StructuredValidation> = match cached_validation {
        Some(v) => Cow::Borrowed(v),
        None => Cow::Owned(match doc.kind {
            FileKind::Yaml => validate_yaml(&doc.text),
            FileKind::Toml => validate_toml(&doc.text),
            FileKind::Xml => validate_xml(&doc.text),
            _ => validate_yaml(&doc.text),
        }),
    };

    let tree_res: Cow<'_, Result<FlattenedStructuredTree, StructuredError>> = match cached_tree {
        Some(t) => Cow::Borrowed(t),
        None => Cow::Owned(flatten_structured_tree(
            &doc.kind,
            &doc.text,
            opts.max_nodes,
        )),
    };

    let active_error = validation
        .error
        .as_ref()
        .or_else(|| tree_res.as_ref().as_ref().err());

    let status_text = if let Some(err) = active_error {
        format!(
            "Invalid {} (Ln {}, Col {}): {} — click to jump",
            doc.kind.label(),
            err.line,
            err.column,
            err.message
        )
    } else if let Ok(tree) = tree_res.as_ref() {
        format!("{}  ·  {} nodes", validation.summary, tree.total_nodes)
    } else {
        validation.summary.clone()
    };

    let mut status_el = div()
        .id("structured-status-banner")
        .flex_1()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active_error.is_none() {
            theme.success
        } else {
            theme.error
        })
        .overflow_hidden()
        .whitespace_nowrap()
        .child(SharedString::from(status_text));

    if let Some(err) = active_error {
        let line = err.line;
        let col = err.column;
        let jump_cb = cb.on_jump_to_error;
        status_el = status_el
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(move |_ev, window, cx| {
                jump_cb(line, col, window, cx);
            });
    }

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0();

    for (target_kind, label) in convert_targets_for(&doc.kind) {
        let convert_cb = on_convert.clone();
        let target = target_kind.clone();
        actions = actions.child(
            div()
                .id(SharedString::from(format!("structured-convert-{label}")))
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                })
                .on_click(move |_ev, window, cx| {
                    convert_cb(target.clone(), window, cx);
                })
                .child(*label),
        );
    }

    actions = actions.child(
        div()
            .id("structured-pretty-btn")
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
            .on_click(cb.on_pretty_format)
            .child("Pretty Format"),
    );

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
        .child(status_el)
        .child(actions);

    let filtering = !opts.query.trim().is_empty();
    let all_container_paths: Vec<String> = tree_res
        .as_ref()
        .as_ref()
        .map(|t| {
            t.nodes
                .iter()
                .filter(|n| n.is_container)
                .map(|n| n.path.clone())
                .collect()
        })
        .unwrap_or_default();

    let mut filter_pill = div()
        .id("structured-filter-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .max_w(px(360.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if filtering {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .text_xs()
        .cursor_pointer()
        .on_click(cb.on_focus_filter)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if filtering {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .child(SharedString::from(if filtering {
                    format!("Filter: {}", opts.query)
                } else {
                    "Filter keys, paths, or values...".to_string()
                })),
        );

    if filtering {
        filter_pill = filter_pill.child(
            div()
                .id("structured-filter-clear")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_color(theme.text_muted)
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_primary))
                .on_click(cb.on_clear_filter)
                .child("×"),
        );
    }

    let on_collapse_all = cb.on_collapse_all;
    let subtoolbar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(filter_pill)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("structured-expand-all")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(|s| {
                            s.border_color(theme.border_focus)
                                .text_color(theme.text_primary)
                        })
                        .on_click(cb.on_expand_all)
                        .child("Expand All"),
                )
                .child(
                    div()
                        .id("structured-collapse-all")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(|s| {
                            s.border_color(theme.border_focus)
                                .text_color(theme.text_primary)
                        })
                        .on_click(move |_ev, window, cx| {
                            on_collapse_all(all_container_paths.clone(), window, cx);
                        })
                        .child("Collapse All"),
                ),
        );

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .p(px(12.0))
        .font_family(mono_font);

    match tree_res.as_ref() {
        Ok(tree) => {
            let visible_nodes = if filtering {
                Cow::Owned(filter_structured_tree(&tree.nodes, opts.query))
            } else {
                Cow::Borrowed(tree.nodes.as_slice())
            };

            let mut skip_depth: Option<usize> = None;
            let mut shown = 0usize;

            for (idx, node) in visible_nodes.iter().enumerate() {
                if !filtering && let Some(sd) = skip_depth {
                    if node.depth > sd {
                        continue;
                    } else {
                        skip_depth = None;
                    }
                }

                shown += 1;
                let is_collapsed =
                    !filtering && node.is_container && opts.collapsed.contains(&node.path);
                let indent = px((node.depth as f32) * 16.0);
                let val_color = node_value_color(node.kind, theme);

                let mut row = div()
                    .id(SharedString::from(format!("struct-row-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pl(indent)
                    .pr(px(6.0))
                    .py(px(2.0))
                    .rounded(px(3.0))
                    .text_xs()
                    .hover(|s| s.bg(theme.hover_bg));

                if node.is_container && !filtering {
                    let toggle_cb = on_toggle_path.clone();
                    let toggle_path = node.path.clone();
                    let glyph = if is_collapsed { "▸" } else { "▾" };
                    row = row
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            toggle_cb(toggle_path.clone(), window, cx);
                        })
                        .child(
                            div()
                                .w(px(12.0))
                                .flex_shrink_0()
                                .text_color(theme.text_muted)
                                .child(glyph),
                        );
                } else {
                    row = row.child(div().w(px(12.0)).flex_shrink_0());
                }

                if let Some(ref k) = node.key {
                    let key_color = match node.kind {
                        StructuredNodeKind::Attribute => theme.syn_attribute,
                        StructuredNodeKind::Element => theme.syn_keyword,
                        _ => theme.syn_key,
                    };
                    let key_text = match node.kind {
                        StructuredNodeKind::Element => format!("<{k}>"),
                        StructuredNodeKind::Attribute => format!("{k}="),
                        _ => format!("{k}:"),
                    };
                    row = row.child(
                        div()
                            .font_weight(if node.is_container {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(key_color)
                            .child(SharedString::from(key_text)),
                    );
                }

                if !node.value_preview.is_empty() {
                    row = row.child(
                        div()
                            .text_color(val_color)
                            .child(SharedString::from(node.value_preview.clone())),
                    );
                }

                if node.is_container {
                    row = row.child(
                        div()
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .bg(theme.bg_badge)
                            .text_color(theme.text_muted)
                            .child(SharedString::from(format!("{}", node.child_count))),
                    );
                }

                // Copy Path chip
                let cp_path_cb = on_copy_path.clone();
                let cp_path = node.path.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("struct-cp-path-{idx}")))
                        .ml(px(6.0))
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_badge).text_color(theme.text_primary))
                        .on_click(move |_ev, window, cx| {
                            cp_path_cb(cp_path.clone(), window, cx);
                        })
                        .child("path"),
                );

                // Copy Value chip
                if !node.raw_value.is_empty() {
                    let cp_val_cb = on_copy_value.clone();
                    let cp_val = node.raw_value.clone();
                    row = row.child(
                        div()
                            .id(SharedString::from(format!("struct-cp-val-{idx}")))
                            .px(px(4.0))
                            .rounded(px(3.0))
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_badge).text_color(theme.text_primary))
                            .on_click(move |_ev, window, cx| {
                                cp_val_cb(cp_val.clone(), window, cx);
                            })
                            .child("val"),
                    );
                }

                body = body.child(row);

                if is_collapsed {
                    skip_depth = Some(node.depth);
                }
            }

            if filtering && shown == 0 {
                body = body.child(
                    div()
                        .px(px(6.0))
                        .py(px(10.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "No {} nodes match \"{}\".",
                            doc.kind.label(),
                            opts.query
                        ))),
                );
            }

            if tree.truncated {
                body = body.child(
                    div()
                        .mt(px(8.0))
                        .px(px(6.0))
                        .py(px(4.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Tree truncated: showing first {} of {} nodes — switch to Raw to inspect the entire file.",
                            tree.nodes.len(),
                            tree.total_nodes
                        ))),
                );
            }
        }
        Err(err) => {
            let lang = lang_for_kind(&doc.kind);
            let error_line = err.line;
            let all_lines = split_lines_cr_aware(&doc.text);
            for (idx, line) in all_lines
                .into_iter()
                .take(FALLBACK_ERROR_PREVIEW_LINES)
                .enumerate()
            {
                let line_no = idx + 1;
                let is_err_line = line_no == error_line;
                let tokens = tokenize_line(line, lang);

                let mut content = div().flex().flex_row().whitespace_nowrap().text_xs();
                if tokens.is_empty() {
                    content = content.child(div().text_color(theme.text_primary).child(" "));
                } else {
                    for tok in tokens {
                        content = content.child(
                            div()
                                .text_color(token_color(tok.kind, theme))
                                .whitespace_nowrap()
                                .child(SharedString::from(tok.text)),
                        );
                    }
                }

                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(if is_err_line {
                            rgba(0xef444428)
                        } else {
                            theme.bg_surface
                        })
                        .child(
                            div()
                                .w(px(42.0))
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(if is_err_line {
                                    theme.error
                                } else {
                                    theme.text_muted
                                })
                                .child(SharedString::from(line_no.to_string())),
                        )
                        .child(content),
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
        .child(subtoolbar)
        .child(
            div()
                .id("structured-preview-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(body),
        )
        .into_any_element()
}
