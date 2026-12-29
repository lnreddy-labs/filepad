use crate::document::{Document, split_lines_cr_aware};
use crate::formats::code::{TokenKind, tokenize_lines_stateful};
use crate::formats::markdown::{
    CalloutKind, Frontmatter, MarkdownBlock, MarkdownListItem, ParsedMarkdown, RichMarkdownBlock,
    TableAlignment, TocEntry, parse_markdown_document,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, FontWeight, IntoElement, ObjectFit, ParentElement, Rgba,
    SharedString, Styled, div, img, prelude::*, px, rgba,
};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type MarkdownClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type MarkdownStringCb = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;
pub type MarkdownLineCb = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;

type OpenUrlFn = Rc<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;
type ToggleTaskFn = Rc<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;
type JumpLineFn = Rc<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;
type CopyCodeFn = Rc<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;

/// Rendering options for [`render_markdown_view_ex`].
#[derive(Debug, Clone, Default)]
pub struct MarkdownViewOptions<'a> {
    /// Whether the Table of Contents outline sidebar/drawer is expanded.
    pub show_toc: bool,
    /// Whether YAML frontmatter metadata entries are expanded beyond the summary pill banner.
    pub frontmatter_expanded: bool,
    /// Optional configured monospace font family (resolved via `theme::font_family_fallback`).
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_markdown_view_ex`].
pub struct MarkdownViewCallbacks {
    pub on_open_url: MarkdownStringCb,
    pub on_toggle_task: MarkdownLineCb,
    pub on_jump_to_line: MarkdownLineCb,
    pub on_copy_code: MarkdownStringCb,
    pub on_export_html: MarkdownClickCb,
    pub on_toggle_toc: MarkdownClickCb,
    pub on_toggle_frontmatter: MarkdownClickCb,
}

impl Default for MarkdownViewCallbacks {
    fn default() -> Self {
        Self {
            on_open_url: Box::new(|_, _, _| {}),
            on_toggle_task: Box::new(|_, _, _| {}),
            on_jump_to_line: Box::new(|_, _, _| {}),
            on_copy_code: Box::new(|code, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code));
            }),
            on_export_html: Box::new(|_, _, _| {}),
            on_toggle_toc: Box::new(|_, _, _| {}),
            on_toggle_frontmatter: Box::new(|_, _, _| {}),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Code(String),
    Image { alt: String, src: String },
    Link { label: String, url: String },
}

fn token_color(kind: TokenKind, theme: &Theme) -> Rgba {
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

/// Resolve a Markdown image `src` to an existing local file path relative to the document's
/// parent directory. Rejects remote/unsafe URI schemes (`http:`, `https:`, `data:`, `javascript:`).
pub fn resolve_local_image_path(doc_path: Option<&Path>, src: &str) -> Option<PathBuf> {
    let trimmed = src.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = trimmed
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(trimmed);
    // Strip optional query/fragment suffix for local filesystem lookup.
    let without_frag = clean.split('#').next().unwrap_or(clean);
    let path_part = without_frag.split('?').next().unwrap_or(without_frag);
    if path_part.is_empty() {
        return None;
    }
    let lower = path_part.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("mailto:")
        || lower.starts_with("//")
    {
        return None;
    }

    let raw_path = Path::new(path_part);
    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else if let Some(parent) = doc_path.and_then(|p| p.parent()) {
        parent.join(raw_path)
    } else {
        raw_path.to_path_buf()
    };

    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

fn parse_inline_spans(input: &str) -> Vec<InlineSpan> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        // Inline code: `...`
        if chars[i] == '`'
            && let Some(end) = chars[i + 1..].iter().position(|&c| c == '`')
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let code: String = chars[i + 1..i + 1 + end].iter().collect();
            spans.push(InlineSpan::Code(code));
            i += end + 2;
            continue;
        }
        // Image: ![alt](src)
        if chars[i] == '!'
            && i + 1 < chars.len()
            && chars[i + 1] == '['
            && let Some(close_bracket) = chars[i + 2..].iter().position(|&c| c == ']')
            && i + 2 + close_bracket + 1 < chars.len()
            && chars[i + 2 + close_bracket + 1] == '('
            && let Some(close_paren) = chars[i + 2 + close_bracket + 2..]
                .iter()
                .position(|&c| c == ')')
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let alt_end = i + 2 + close_bracket;
            let src_start = alt_end + 2;
            let src_end = src_start + close_paren;
            let alt: String = chars[i + 2..alt_end].iter().collect();
            let src: String = chars[src_start..src_end].iter().collect();
            spans.push(InlineSpan::Image { alt, src });
            i = src_end + 1;
            continue;
        }
        // Link: [label](url)
        if chars[i] == '['
            && let Some(close_bracket) = chars[i + 1..].iter().position(|&c| c == ']')
            && i + 1 + close_bracket + 1 < chars.len()
            && chars[i + 1 + close_bracket + 1] == '('
            && let Some(close_paren) = chars[i + 1 + close_bracket + 2..]
                .iter()
                .position(|&c| c == ')')
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let label_end = i + 1 + close_bracket;
            let url_start = label_end + 2;
            let url_end = url_start + close_paren;
            let label: String = chars[i + 1..label_end].iter().collect();
            let url: String = chars[url_start..url_end].iter().collect();
            spans.push(InlineSpan::Link { label, url });
            i = url_end + 1;
            continue;
        }
        // Strikethrough: ~~...~~
        if chars[i] == '~'
            && i + 1 < chars.len()
            && chars[i + 1] == '~'
            && let Some(end) = chars[i + 2..]
                .windows(2)
                .position(|w| w[0] == '~' && w[1] == '~')
            && end > 0
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let strike: String = chars[i + 2..i + 2 + end].iter().collect();
            spans.push(InlineSpan::Strike(strike));
            i += end + 4;
            continue;
        }
        // Bold: **...**
        if chars[i] == '*'
            && i + 1 < chars.len()
            && chars[i + 1] == '*'
            && let Some(end) = chars[i + 2..]
                .windows(2)
                .position(|w| w[0] == '*' && w[1] == '*')
            && end > 0
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let bold: String = chars[i + 2..i + 2 + end].iter().collect();
            spans.push(InlineSpan::Bold(bold));
            i += end + 4;
            continue;
        }
        // Italic: *...*
        if chars[i] == '*'
            && let Some(end) = chars[i + 1..].iter().position(|&c| c == '*')
            && end > 0
        {
            if !buf.is_empty() {
                spans.push(InlineSpan::Plain(std::mem::take(&mut buf)));
            }
            let italic: String = chars[i + 1..i + 1 + end].iter().collect();
            spans.push(InlineSpan::Italic(italic));
            i += end + 2;
            continue;
        }
        buf.push(chars[i]);
        i += 1;
    }

    if !buf.is_empty() {
        spans.push(InlineSpan::Plain(buf));
    }
    spans
}

#[allow(clippy::too_many_arguments)]
fn render_inline(
    text: &str,
    base_color: Rgba,
    theme: &Theme,
    mono_font: &SharedString,
    doc_path: Option<&Path>,
    on_open_url: &OpenUrlFn,
    next_link_id: &mut usize,
) -> AnyElement {
    let spans = parse_inline_spans(text);
    if spans.is_empty() {
        return div().text_color(base_color).child(" ").into_any_element();
    }
    if spans.len() == 1
        && let InlineSpan::Plain(plain) = &spans[0]
    {
        return div()
            .text_color(base_color)
            .child(SharedString::from(plain.clone()))
            .into_any_element();
    }

    let mut row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .text_color(base_color);
    for span in spans {
        match span {
            InlineSpan::Plain(s) => {
                row = row.child(div().text_color(base_color).child(SharedString::from(s)));
            }
            InlineSpan::Bold(s) => {
                row = row.child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(s)),
                );
            }
            InlineSpan::Italic(s) => {
                row = row.child(
                    div()
                        .italic()
                        .text_color(base_color)
                        .child(SharedString::from(s)),
                );
            }
            InlineSpan::Strike(s) => {
                row = row.child(
                    div()
                        .line_through()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(s)),
                );
            }
            InlineSpan::Code(s) => {
                row = row.child(
                    div()
                        .font_family(mono_font.clone())
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_app)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(s)),
                );
            }
            InlineSpan::Image { alt, src } => {
                if let Some(resolved) = resolve_local_image_path(doc_path, &src) {
                    row = row.child(
                        div()
                            .flex()
                            .items_center()
                            .p(px(2.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(theme.border_subtle)
                            .bg(theme.bg_app)
                            .child(
                                img(resolved)
                                    .max_h(px(180.0))
                                    .max_w(px(320.0))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    );
                } else {
                    let label = if alt.trim().is_empty() {
                        format!("IMG {src}")
                    } else {
                        format!("IMG {alt}")
                    };
                    row = row.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(theme.bg_elevated)
                            .border_1()
                            .border_color(theme.border_subtle)
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(label)),
                    );
                }
            }
            InlineSpan::Link { label, url } => {
                let id = *next_link_id;
                *next_link_id += 1;
                let open_cb = on_open_url.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!("md-link-{id}")))
                        .text_color(theme.accent)
                        .underline()
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme.accent_hover))
                        .on_click(move |_ev, window, cx| {
                            open_cb(url.clone(), window, cx);
                        })
                        .child(SharedString::from(label)),
                );
            }
        }
    }
    row.into_any_element()
}

fn callout_style(kind: CalloutKind, theme: &Theme) -> (&'static str, Rgba, Rgba) {
    match kind {
        CalloutKind::Note => ("i", theme.info, rgba(0x3b82f618)),
        CalloutKind::Tip => ("*", theme.success, rgba(0x22c55e18)),
        CalloutKind::Important => ("!", theme.syn_keyword, rgba(0xa855f718)),
        CalloutKind::Warning => ("!", theme.warning, rgba(0xeab30818)),
        CalloutKind::Caution => ("x", theme.error, rgba(0xef444418)),
    }
}

fn render_frontmatter_banner(
    fm: &Frontmatter,
    expanded: bool,
    theme: &Theme,
    mono_font: &SharedString,
    on_toggle: MarkdownClickCb,
) -> AnyElement {
    let toggle_glyph = if expanded { "▾" } else { "▸" };
    let mut header = div()
        .id("md-frontmatter-toggle")
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme.hover_bg))
        .on_click(on_toggle)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_accent)
                .child(SharedString::from(format!(
                    "{toggle_glyph} Frontmatter ({} fields)",
                    fm.entries.len()
                ))),
        );

    if !expanded {
        for (k, v) in fm.entries.iter().take(4) {
            let short_v = if v.chars().count() > 28 {
                let mut s: String = v.chars().take(27).collect();
                s.push('…');
                s
            } else {
                v.clone()
            };
            header = header.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_badge)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .text_xs()
                    .font_family(mono_font.clone())
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(format!("{k}: {short_v}"))),
            );
        }
    }

    let mut card = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(6.0))
        .bg(theme.bg_elevated)
        .border_1()
        .border_color(theme.border_subtle)
        .overflow_hidden()
        .child(header);

    if expanded {
        let mut table = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(theme.border_subtle)
            .font_family(mono_font.clone());

        if fm.entries.is_empty() {
            table = table.child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(fm.raw.clone())),
            );
        } else {
            for (k, v) in &fm.entries {
                table = table.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_shrink_0()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.syn_key)
                                .child(SharedString::from(k.clone())),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_color(theme.text_primary)
                                .child(SharedString::from(v.clone())),
                        ),
                );
            }
        }
        card = card.child(table);
    }

    card.into_any_element()
}

fn render_toc_drawer(toc: &[TocEntry], theme: &Theme, on_jump_to_line: &JumpLineFn) -> AnyElement {
    let mut drawer = div()
        .id("md-toc-drawer")
        .flex()
        .flex_col()
        .w(px(220.0))
        .flex_shrink_0()
        .h_full()
        .bg(theme.bg_elevated)
        .border_r_1()
        .border_color(theme.border_subtle)
        .overflow_y_scroll()
        .p(px(10.0))
        .gap(px(3.0))
        .child(
            div()
                .pb(px(6.0))
                .mb(px(4.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!("Outline ({})", toc.len()))),
        );

    for (idx, entry) in toc.iter().enumerate() {
        let indent = px((entry.level.saturating_sub(1) as f32) * 10.0);
        let jump_cb = on_jump_to_line.clone();
        let line = entry.source_line;
        drawer = drawer.child(
            div()
                .id(SharedString::from(format!("md-toc-item-{idx}")))
                .pl(indent + px(4.0))
                .pr(px(4.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(if entry.level <= 2 {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_accent))
                .on_click(move |_ev, window, cx| {
                    jump_cb(line, window, cx);
                })
                .child(SharedString::from(entry.text.clone())),
        );
    }

    drawer.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_list_item(
    item: &MarkdownListItem,
    list_idx: usize,
    item_idx: usize,
    theme: &Theme,
    mono_font: &SharedString,
    doc_path: Option<&Path>,
    on_open_url: &OpenUrlFn,
    on_toggle_task: &ToggleTaskFn,
    next_link_id: &mut usize,
) -> AnyElement {
    let indent = px(12.0 + (item.depth as f32) * 18.0);

    if let Some(checked) = item.checked {
        let toggle_cb = on_toggle_task.clone();
        let source_line = item.source_line;
        let checkbox = div()
            .id(SharedString::from(format!("md-task-{list_idx}-{item_idx}")))
            .flex()
            .items_center()
            .justify_center()
            .w(px(15.0))
            .h(px(15.0))
            .mt(px(2.0))
            .flex_shrink_0()
            .rounded(px(3.0))
            .border_1()
            .border_color(if checked { theme.accent } else { theme.border })
            .bg(if checked {
                theme.accent
            } else {
                theme.bg_input
            })
            .text_xs()
            .font_weight(FontWeight::BOLD)
            .text_color(theme.text_inverse)
            .cursor_pointer()
            .hover(|s| s.border_color(theme.accent_hover))
            .on_click(move |_ev, window, cx| {
                toggle_cb(source_line, window, cx);
            })
            .child(if checked { "✓" } else { "" });

        let text_color = if checked {
            theme.text_muted
        } else {
            theme.text_primary
        };
        let mut label_wrap = div().flex_1();
        if checked {
            label_wrap = label_wrap.line_through();
        }
        label_wrap = label_wrap.child(render_inline(
            &item.text,
            text_color,
            theme,
            mono_font,
            doc_path,
            on_open_url,
            next_link_id,
        ));

        return div()
            .flex()
            .flex_row()
            .items_start()
            .pl(indent)
            .gap(px(8.0))
            .text_sm()
            .child(checkbox)
            .child(label_wrap)
            .into_any_element();
    }

    let marker = if let Some(ord) = item.ordered_index {
        div()
            .min_w(px(18.0))
            .flex_shrink_0()
            .text_color(theme.text_muted)
            .child(SharedString::from(format!("{ord}.")))
    } else {
        let glyph = match item.depth % 3 {
            0 => "•",
            1 => "◦",
            _ => "▪",
        };
        div()
            .w(px(12.0))
            .flex_shrink_0()
            .text_color(theme.accent)
            .child(glyph)
    };

    div()
        .flex()
        .flex_row()
        .items_start()
        .pl(indent)
        .gap(px(8.0))
        .text_sm()
        .child(marker)
        .child(div().flex_1().child(render_inline(
            &item.text,
            theme.text_primary,
            theme,
            mono_font,
            doc_path,
            on_open_url,
            next_link_id,
        )))
        .into_any_element()
}

/// Legacy backwards-compatible Markdown preview entry point.
/// Upgrades automatically to the `pulldown-cmark` rich renderer.
pub fn render_markdown_view<FOpenUrl>(
    doc: &Document,
    _cached: Option<&[MarkdownBlock]>,
    theme: &Theme,
    on_open_url: FOpenUrl,
) -> AnyElement
where
    FOpenUrl: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let cb = MarkdownViewCallbacks {
        on_open_url: Box::new(on_open_url),
        ..Default::default()
    };
    render_markdown_view_ex(doc, None, theme, MarkdownViewOptions::default(), cb)
}

/// Full-featured `pulldown-cmark` Markdown preview with nested lists, clickable task checkboxes,
/// aligned GFM tables with inline formatting, collapsible YAML frontmatter banner, GitHub callouts,
/// native local `img(...)` rendering, code-block Copy buttons, collapsible TOC outline, and Export HTML.
pub fn render_markdown_view_ex(
    doc: &Document,
    cached: Option<&ParsedMarkdown>,
    theme: &Theme,
    opts: MarkdownViewOptions<'_>,
    cb: MarkdownViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let doc_path = doc.path.as_deref();

    let on_open_url: OpenUrlFn = Rc::new(cb.on_open_url);
    let on_toggle_task: ToggleTaskFn = Rc::new(cb.on_toggle_task);
    let on_jump_to_line: JumpLineFn = Rc::new(cb.on_jump_to_line);
    let on_copy_code: CopyCodeFn = Rc::new(cb.on_copy_code);
    let mut next_link_id = 0usize;

    let parsed: Cow<'_, ParsedMarkdown> = match cached {
        Some(p) => Cow::Borrowed(p),
        None => Cow::Owned(parse_markdown_document(&doc.text)),
    };

    let toc_count = parsed.toc.len();
    let mut toolbar_left = div().flex().flex_row().items_center().gap(px(8.0));

    if toc_count > 0 {
        toolbar_left = toolbar_left.child(
            div()
                .id("md-toggle-toc-btn")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if opts.show_toc {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if opts.show_toc {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if opts.show_toc {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_toggle_toc)
                .child(SharedString::from(format!("Outline ({toc_count})"))),
        );
    }

    toolbar_left = toolbar_left.child(div().text_xs().text_color(theme.text_muted).child(
        SharedString::from(format!("{} blocks", parsed.blocks.len())),
    ));

    let toolbar = div()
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
        .child(toolbar_left)
        .child(
            div()
                .id("md-export-html-btn")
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
                .on_click(cb.on_export_html)
                .child("Export HTML"),
        );

    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .p(px(22.0))
        .bg(theme.bg_surface);

    if let Some(fm) = &parsed.frontmatter {
        container = container.child(render_frontmatter_banner(
            fm,
            opts.frontmatter_expanded,
            theme,
            &mono_font,
            cb.on_toggle_frontmatter,
        ));
    }

    for (block_idx, block) in parsed.blocks.iter().enumerate() {
        let el = match block {
            RichMarkdownBlock::Heading {
                level,
                text,
                id: _,
                source_line: _,
            } => {
                let (mut h, base_color) = match level {
                    1 => (
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .pb(px(6.0))
                            .border_b_1()
                            .border_color(theme.border),
                        theme.text_primary,
                    ),
                    2 => (
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .mt(px(8.0))
                            .pb(px(4.0))
                            .border_b_1()
                            .border_color(theme.border_subtle),
                        theme.text_primary,
                    ),
                    3 => (
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .mt(px(6.0)),
                        theme.text_primary,
                    ),
                    _ => (
                        div().text_sm().font_weight(FontWeight::MEDIUM).mt(px(4.0)),
                        theme.text_secondary,
                    ),
                };
                h = h.text_color(base_color);
                h.child(render_inline(
                    text,
                    base_color,
                    theme,
                    &mono_font,
                    doc_path,
                    &on_open_url,
                    &mut next_link_id,
                ))
                .into_any_element()
            }
            RichMarkdownBlock::Paragraph { text, .. } => div()
                .text_sm()
                .child(render_inline(
                    text,
                    theme.text_primary,
                    theme,
                    &mono_font,
                    doc_path,
                    &on_open_url,
                    &mut next_link_id,
                ))
                .into_any_element(),
            RichMarkdownBlock::List { items, .. } => {
                let mut list = div().flex().flex_col().gap(px(4.0));
                for (item_idx, item) in items.iter().enumerate() {
                    list = list.child(render_list_item(
                        item,
                        block_idx,
                        item_idx,
                        theme,
                        &mono_font,
                        doc_path,
                        &on_open_url,
                        &on_toggle_task,
                        &mut next_link_id,
                    ));
                }
                list.into_any_element()
            }
            RichMarkdownBlock::CodeBlock { lang, code, .. } => {
                let copy_cb = on_copy_code.clone();
                let code_to_copy = code.clone();
                let lang_label = lang.clone().unwrap_or_else(|| "text".to_string());

                let code_header = div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(5.0))
                    .bg(theme.bg_elevated)
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(lang_label)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("md-copy-code-{block_idx}")))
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
                                copy_cb(code_to_copy.clone(), window, cx);
                            })
                            .child("Copy"),
                    );

                let code_body = if let Some(l) = lang.as_deref() {
                    let lines = split_lines_cr_aware(code);
                    let tokenized = tokenize_lines_stateful(&lines, l);
                    let mut code_col = div()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .p(px(12.0))
                        .font_family(mono_font.clone());
                    for (line, (spans, _)) in lines.iter().zip(tokenized.iter()) {
                        let mut line_row = div().flex().flex_row().whitespace_nowrap().text_xs();
                        if spans.is_empty() {
                            line_row = line_row.child(" ");
                        } else {
                            for span in spans {
                                let color = token_color(span.kind, theme);
                                line_row = line_row.child(
                                    div()
                                        .text_color(color)
                                        .whitespace_nowrap()
                                        .child(SharedString::from(span.text(line).to_string())),
                                );
                            }
                        }
                        code_col = code_col.child(line_row);
                    }
                    code_col.into_any_element()
                } else {
                    div()
                        .p(px(12.0))
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(code.clone()))
                        .into_any_element()
                };

                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(6.0))
                    .bg(theme.bg_app)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .overflow_hidden()
                    .child(code_header)
                    .child(
                        div()
                            .id(SharedString::from(format!("md-code-scroll-{block_idx}")))
                            .overflow_x_scroll()
                            .child(code_body),
                    )
                    .into_any_element()
            }
            RichMarkdownBlock::Blockquote { lines, .. } => {
                let mut bq = div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .pl(px(12.0))
                    .pr(px(10.0))
                    .py(px(6.0))
                    .border_l_2()
                    .border_color(theme.accent)
                    .bg(theme.bg_elevated)
                    .rounded_r(px(4.0))
                    .text_sm();
                for line in lines {
                    bq = bq.child(render_inline(
                        line,
                        theme.text_secondary,
                        theme,
                        &mono_font,
                        doc_path,
                        &on_open_url,
                        &mut next_link_id,
                    ));
                }
                bq.into_any_element()
            }
            RichMarkdownBlock::Callout {
                kind, title, lines, ..
            } => {
                let (badge_glyph, accent_color, bg_tint) = callout_style(*kind, theme);
                let heading_text = if title.trim().is_empty() {
                    kind.label().to_string()
                } else {
                    title.clone()
                };

                let mut box_el = div()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .pl(px(12.0))
                    .pr(px(12.0))
                    .py(px(8.0))
                    .border_l_2()
                    .border_color(accent_color)
                    .rounded_r(px(6.0))
                    .bg(bg_tint)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(16.0))
                                    .h(px(16.0))
                                    .rounded(px(8.0))
                                    .bg(accent_color)
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.text_inverse)
                                    .child(badge_glyph),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(accent_color)
                                    .child(SharedString::from(heading_text)),
                            ),
                    );

                for line in lines {
                    box_el = box_el.child(div().text_sm().child(render_inline(
                        line,
                        theme.text_primary,
                        theme,
                        &mono_font,
                        doc_path,
                        &on_open_url,
                        &mut next_link_id,
                    )));
                }
                box_el.into_any_element()
            }
            RichMarkdownBlock::Table {
                headers,
                alignments,
                rows,
                ..
            } => {
                let mut table_el = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_1()
                    .border_color(theme.border_subtle)
                    .rounded(px(4.0))
                    .overflow_hidden();

                let mut header_row = div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .bg(theme.bg_elevated)
                    .border_b_1()
                    .border_color(theme.border);
                for (c_idx, h) in headers.iter().enumerate() {
                    let align = alignments
                        .get(c_idx)
                        .copied()
                        .unwrap_or(TableAlignment::None);
                    let mut cell = div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .px(px(10.0))
                        .py(px(6.0))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD);
                    cell = match align {
                        TableAlignment::Center => cell.justify_center(),
                        TableAlignment::Right => cell.justify_end(),
                        TableAlignment::Left | TableAlignment::None => cell.justify_start(),
                    };
                    header_row = header_row.child(cell.child(render_inline(
                        h,
                        theme.text_primary,
                        theme,
                        &mono_font,
                        doc_path,
                        &on_open_url,
                        &mut next_link_id,
                    )));
                }
                table_el = table_el.child(header_row);

                for (r_idx, row) in rows.iter().enumerate() {
                    let mut row_el = div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .bg(if r_idx % 2 == 0 {
                            theme.bg_surface
                        } else {
                            theme.bg_app
                        })
                        .border_b_1()
                        .border_color(theme.border_subtle);
                    for (c_idx, cell_text) in row.iter().enumerate() {
                        let align = alignments
                            .get(c_idx)
                            .copied()
                            .unwrap_or(TableAlignment::None);
                        let mut cell = div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .px(px(10.0))
                            .py(px(5.0))
                            .text_xs();
                        cell = match align {
                            TableAlignment::Center => cell.justify_center(),
                            TableAlignment::Right => cell.justify_end(),
                            TableAlignment::Left | TableAlignment::None => cell.justify_start(),
                        };
                        row_el = row_el.child(cell.child(render_inline(
                            cell_text,
                            theme.text_secondary,
                            theme,
                            &mono_font,
                            doc_path,
                            &on_open_url,
                            &mut next_link_id,
                        )));
                    }
                    table_el = table_el.child(row_el);
                }
                table_el.into_any_element()
            }
            RichMarkdownBlock::Image {
                alt, src, title, ..
            } => {
                if let Some(resolved) = resolve_local_image_path(doc_path, src) {
                    let mut fig = div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(theme.bg_app)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .child(
                            img(resolved)
                                .max_w_full()
                                .max_h(px(420.0))
                                .object_fit(ObjectFit::Contain),
                        );
                    let caption = if !title.trim().is_empty() {
                        title.as_str()
                    } else {
                        alt.as_str()
                    };
                    if !caption.trim().is_empty() {
                        fig = fig.child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(caption.to_string())),
                        );
                    }
                    fig.into_any_element()
                } else {
                    let label = if alt.trim().is_empty() {
                        format!("IMG {src} (not found locally)")
                    } else {
                        format!("IMG {alt} ({src})")
                    };
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(label))
                        .into_any_element()
                }
            }
            RichMarkdownBlock::FootnoteDefinition { label, text, .. } => div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .pt(px(6.0))
                .border_t_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_badge)
                        .font_family(mono_font.clone())
                        .text_color(theme.text_accent)
                        .child(SharedString::from(format!("[^{label}]"))),
                )
                .child(div().flex_1().child(render_inline(
                    text,
                    theme.text_secondary,
                    theme,
                    &mono_font,
                    doc_path,
                    &on_open_url,
                    &mut next_link_id,
                )))
                .into_any_element(),
            RichMarkdownBlock::HorizontalRule => div()
                .w_full()
                .h(px(1.0))
                .my(px(4.0))
                .bg(theme.border)
                .into_any_element(),
        };
        container = container.child(el);
    }

    let scroll_pane = div()
        .id("markdown-preview-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .bg(theme.bg_surface)
        .child(container);

    let mut content_row = div().flex().flex_row().flex_1().w_full().overflow_hidden();

    if opts.show_toc && !parsed.toc.is_empty() {
        content_row = content_row.child(render_toc_drawer(&parsed.toc, theme, &on_jump_to_line));
    }
    content_row = content_row.child(scroll_pane);

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(toolbar)
        .child(content_row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_local_image_rejects_remote_and_finds_existing_relative() {
        let dir = std::env::temp_dir().join(format!("filepad_md_img_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let img_path = dir.join("diagram.png");
        let md_path = dir.join("readme.md");
        std::fs::write(&img_path, b"png").unwrap();

        assert!(resolve_local_image_path(Some(&md_path), "https://example.com/a.png").is_none());
        assert!(resolve_local_image_path(Some(&md_path), "javascript:alert(1)").is_none());
        assert!(resolve_local_image_path(Some(&md_path), "missing.png").is_none());
        assert_eq!(
            resolve_local_image_path(Some(&md_path), "./diagram.png?v=1"),
            Some(dir.join("./diagram.png"))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
