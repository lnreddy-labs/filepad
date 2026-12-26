use crate::document::{Document, split_lines_cr_aware};
use crate::formats::{MarkdownBlock, TokenKind, parse_markdown, tokenize_line};
use crate::theme::Theme;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Rgba, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;
use std::rc::Rc;

type OpenUrlFn = Rc<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum InlineSpan {
    Plain(String),
    Bold(String),
    Italic(String),
    Strike(String),
    Code(String),
    Image {
        alt: String,
        #[allow(dead_code)]
        src: String,
    },
    Link {
        label: String,
        url: String,
    },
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

fn render_inline(
    text: &str,
    base_color: Rgba,
    theme: &Theme,
    on_open_url: &OpenUrlFn,
    next_link_id: &mut usize,
) -> AnyElement {
    let spans = parse_inline_spans(text);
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
                        .font_family("Consolas")
                        .px(px(3.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_app)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(s)),
                );
            }
            InlineSpan::Image { alt, src: _ } => {
                let label = if alt.trim().is_empty() {
                    "🖼 image".to_string()
                } else {
                    format!("🖼 {alt}")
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

fn parse_task_item(item: &str) -> Option<(bool, &str)> {
    if let Some(rest) = item.strip_prefix("[ ] ") {
        Some((false, rest))
    } else if let Some(rest) = item.strip_prefix("[x] ").or_else(|| item.strip_prefix("[X] ")) {
        Some((true, rest))
    } else if item == "[ ]" {
        Some((false, ""))
    } else if item == "[x]" || item == "[X]" {
        Some((true, ""))
    } else {
        None
    }
}

/// Rendered Markdown preview backed by `crate::formats::parse_markdown` (uses per-revision cache when available).
pub fn render_markdown_view<FOpenUrl>(
    doc: &Document,
    cached: Option<&[MarkdownBlock]>,
    theme: &Theme,
    on_open_url: FOpenUrl,
) -> AnyElement
where
    FOpenUrl: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_open_url: OpenUrlFn = Rc::new(on_open_url);
    let mut next_link_id = 0usize;

    let blocks: Cow<'_, [MarkdownBlock]> = match cached {
        Some(slice) => Cow::Borrowed(slice),
        None => Cow::Owned(parse_markdown(&doc.text)),
    };

    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .p(px(24.0))
        .bg(theme.bg_surface);

    for block in blocks.iter().cloned() {
        let el = match block {
            MarkdownBlock::Heading { level, text } => {
                let (mut h, base_color) = match level {
                    1 => (
                        div().text_2xl().pb(px(6.0)).border_b_1().border_color(theme.border),
                        theme.text_primary,
                    ),
                    2 => (
                        div()
                            .text_lg()
                            .mt(px(8.0))
                            .pb(px(4.0))
                            .border_b_1()
                            .border_color(theme.border_subtle),
                        theme.text_primary,
                    ),
                    3 => (div().text_base().mt(px(6.0)), theme.text_primary),
                    _ => (div().text_sm().mt(px(4.0)), theme.text_secondary),
                };
                h = h.text_color(base_color);
                h.child(render_inline(
                    &text,
                    base_color,
                    theme,
                    &on_open_url,
                    &mut next_link_id,
                ))
                .into_any_element()
            }
            MarkdownBlock::Paragraph { text } => div()
                .text_sm()
                .child(render_inline(
                    &text,
                    theme.text_primary,
                    theme,
                    &on_open_url,
                    &mut next_link_id,
                ))
                .into_any_element(),
            MarkdownBlock::BulletList { items } => {
                let mut list = div().flex().flex_col().gap(px(4.0)).pl(px(12.0));
                for item in items {
                    if let Some((checked, content)) = parse_task_item(&item) {
                        let checkbox = div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(14.0))
                            .h(px(14.0))
                            .mt(px(2.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if checked {
                                theme.accent
                            } else {
                                theme.border
                            })
                            .bg(if checked {
                                theme.accent
                            } else {
                                theme.bg_input
                            })
                            .text_xs()
                            .text_color(theme.text_inverse)
                            .child(if checked { "✓" } else { "" });
                        let text_color = if checked {
                            theme.text_muted
                        } else {
                            theme.text_primary
                        };
                        list = list.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_start()
                                .gap(px(8.0))
                                .text_sm()
                                .child(checkbox)
                                .child(render_inline(
                                    content,
                                    text_color,
                                    theme,
                                    &on_open_url,
                                    &mut next_link_id,
                                )),
                        );
                    } else {
                        list = list.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_start()
                                .gap(px(8.0))
                                .text_sm()
                                .child(div().text_color(theme.accent).child("•"))
                                .child(render_inline(
                                    &item,
                                    theme.text_primary,
                                    theme,
                                    &on_open_url,
                                    &mut next_link_id,
                                )),
                        );
                    }
                }
                list.into_any_element()
            }
            MarkdownBlock::OrderedList { start, items } => {
                let mut list = div().flex().flex_col().gap(px(4.0)).pl(px(12.0));
                for (offset, item) in items.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(8.0))
                            .text_sm()
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(SharedString::from(format!("{}.", start + offset))),
                            )
                            .child(render_inline(
                                &item,
                                theme.text_primary,
                                theme,
                                &on_open_url,
                                &mut next_link_id,
                            )),
                    );
                }
                list.into_any_element()
            }
            MarkdownBlock::CodeBlock { lang, code } => {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(6.0))
                    .bg(theme.bg_app)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .font_family("Consolas");
                if let Some(ref l) = lang {
                    block = block.child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .mb(px(4.0))
                            .child(SharedString::from(l.clone())),
                    );
                }
                if let Some(ref l) = lang {
                    let mut code_col = div().flex().flex_col().gap(px(1.0));
                    for line in split_lines_cr_aware(&code) {
                        let tokens = tokenize_line(line, l);
                        let mut line_row = div().flex().flex_row().whitespace_nowrap().text_sm();
                        if tokens.is_empty() {
                            line_row = line_row.child(" ");
                        } else {
                            for tok in tokens {
                                let color = token_color(tok.kind, theme);
                                line_row = line_row.child(
                                    div()
                                        .text_color(color)
                                        .whitespace_nowrap()
                                        .child(SharedString::from(tok.text)),
                                );
                            }
                        }
                        code_col = code_col.child(line_row);
                    }
                    block.child(code_col).into_any_element()
                } else {
                    block
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.syn_string)
                                .child(SharedString::from(code)),
                        )
                        .into_any_element()
                }
            }
            MarkdownBlock::Blockquote { lines } => {
                let mut bq = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .pl(px(12.0))
                    .py(px(6.0))
                    .border_l_2()
                    .border_color(theme.accent)
                    .bg(theme.bg_elevated)
                    .text_sm();
                for line in lines {
                    bq = bq.child(render_inline(
                        &line,
                        theme.text_secondary,
                        theme,
                        &on_open_url,
                        &mut next_link_id,
                    ));
                }
                bq.into_any_element()
            }
            MarkdownBlock::Table { headers, rows } => {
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
                for h in headers {
                    header_row = header_row.child(
                        div()
                            .flex_1()
                            .px(px(10.0))
                            .py(px(6.0))
                            .text_xs()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(h)),
                    );
                }
                table_el = table_el.child(header_row);

                for (r_idx, row) in rows.into_iter().enumerate() {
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
                    for cell in row {
                        row_el = row_el.child(
                            div()
                                .flex_1()
                                .px(px(10.0))
                                .py(px(5.0))
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .child(SharedString::from(cell)),
                        );
                    }
                    table_el = table_el.child(row_el);
                }
                table_el.into_any_element()
            }
            MarkdownBlock::HorizontalRule => div()
                .w_full()
                .h(px(1.0))
                .my(px(4.0))
                .bg(theme.border)
                .into_any_element(),
        };
        container = container.child(el);
    }

    div()
        .id("markdown-preview-scroll")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .bg(theme.bg_surface)
        .child(container)
        .into_any_element()
}
