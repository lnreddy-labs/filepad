use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::{
    StructuredValidation, TokenKind, tokenize_line, validate_toml, validate_xml, validate_yaml,
};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;

const MAX_PREVIEW_LINES: usize = 500;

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

fn lang_for_kind(kind: &FileKind) -> &'static str {
    match kind {
        FileKind::Yaml => "yaml",
        FileKind::Toml => "toml",
        FileKind::Xml => "xml",
        _ => "text",
    }
}

/// Structured validation & syntax-highlighted line-numbered preview for YAML, TOML, and XML.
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
    let validation: Cow<'_, StructuredValidation> = match cached {
        Some(v) => Cow::Borrowed(v),
        None => Cow::Owned(match doc.kind {
            FileKind::Yaml => validate_yaml(&doc.text),
            FileKind::Toml => validate_toml(&doc.text),
            FileKind::Xml => validate_xml(&doc.text),
            _ => validate_yaml(&doc.text),
        }),
    };

    let status_text = if validation.is_valid {
        validation.summary.clone()
    } else if let Some(err) = &validation.error {
        format!(
            "{}: {} (click to jump)",
            validation.summary, err.message
        )
    } else {
        validation.summary.clone()
    };

    let mut status_el = div()
        .id("structured-status-banner")
        .flex_1()
        .text_xs()
        .text_color(if validation.is_valid {
            theme.success
        } else {
            theme.error
        })
        .overflow_hidden()
        .whitespace_nowrap()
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
        .child(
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
                .on_click(on_pretty_format)
                .child("Pretty Format"),
        );

    let lang = lang_for_kind(&doc.kind);
    let all_lines = split_lines_cr_aware(&doc.text);
    let total_lines = all_lines.len();
    let truncated = total_lines > MAX_PREVIEW_LINES;

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .p(px(12.0))
        .font_family("Consolas");

    for (idx, line) in all_lines.into_iter().take(MAX_PREVIEW_LINES).enumerate() {
        let line_no = idx + 1;
        let tokens = tokenize_line(line, lang);

        let mut content = div().flex().flex_row().whitespace_nowrap().text_xs();
        if tokens.is_empty() {
            content = content.child(div().text_color(theme.text_primary).child(" "));
        } else {
            for tok in tokens {
                let color = token_color(tok.kind, theme);
                content = content.child(
                    div()
                        .text_color(color)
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
                .py(px(1.0))
                .child(
                    div()
                        .w(px(42.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(line_no.to_string())),
                )
                .child(content),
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
                    "Preview truncated: showing first {MAX_PREVIEW_LINES} of {total_lines} lines — switch to Raw to view the full file."
                ))),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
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
