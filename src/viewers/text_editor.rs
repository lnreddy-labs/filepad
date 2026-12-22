use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::{TokenKind, tokenize_line};
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

fn token_lang(kind: &FileKind) -> Option<&str> {
    match kind {
        FileKind::Code(lang) => Some(lang.as_str()),
        FileKind::Json => Some("json"),
        FileKind::Toml => Some("toml"),
        FileKind::Yaml => Some("yaml"),
        FileKind::Xml => Some("xml"),
        FileKind::Markdown => Some("markdown"),
        _ => None,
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

/// Scrollable text & syntax-highlighted code editor view with line numbers,
/// active-line highlight, selection highlight, and pure-CR line splitting.
pub fn render_text_editor(
    doc: &Document,
    theme: &Theme,
    is_focused: bool,
    scroll_offset: usize,
) -> AnyElement {
    let lines: Vec<&str> = if doc.text.is_empty() {
        vec![""]
    } else {
        split_lines_cr_aware(&doc.text)
    };

    let total_lines = lines.len();
    let start = scroll_offset.min(total_lines.saturating_sub(1));
    let max_visible = 200usize;
    let end = (start + max_visible).min(total_lines);
    let gutter_width = format!("{}", total_lines).len().max(3);
    let lang = token_lang(&doc.kind);
    let selection = doc.selection_range();

    let mut rows = div()
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .bg(theme.bg_surface)
        .font_family("Consolas");

    for (idx, line_text) in lines.iter().enumerate().take(end).skip(start) {
        let is_active = idx == doc.cursor_line;
        let line_no = format!("{:>width$}", idx + 1, width = gutter_width);

        let is_selected = selection.is_some_and(|((sl, _), (el, _))| idx >= sl && idx <= el);

        let is_search_hit = !doc.search_query.is_empty() && {
            if doc.search_case_sensitive {
                line_text.contains(&doc.search_query)
            } else {
                line_text
                    .to_lowercase()
                    .contains(&doc.search_query.to_lowercase())
            }
        };

        let content_el = if is_active && is_focused && !doc.read_only {
            let col_chars = doc.cursor_col.min(line_text.chars().count());
            let split_byte = line_text
                .char_indices()
                .nth(col_chars)
                .map(|(i, _)| i)
                .unwrap_or(line_text.len());
            let before = line_text[..split_byte].to_string();
            let after = line_text[split_byte..].to_string();
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .text_sm()
                .bg(if is_selected {
                    theme.bg_selection
                } else {
                    theme.bg_active_line
                })
                .text_color(theme.text_primary)
                .child(SharedString::from(before))
                .child(div().w(px(2.0)).h(px(16.0)).bg(theme.accent))
                .child(SharedString::from(after))
                .into_any_element()
        } else if is_selected || is_search_hit {
            div()
                .flex_1()
                .text_sm()
                .bg(theme.bg_selection)
                .text_color(theme.text_primary)
                .child(SharedString::from(if line_text.is_empty() {
                    " ".to_string()
                } else {
                    (*line_text).to_string()
                }))
                .into_any_element()
        } else if let Some(lang_name) = lang {
            if line_text.is_empty() {
                div().flex_1().text_sm().child(" ").into_any_element()
            } else {
                let mut line_div = div().flex().flex_row().flex_1().text_sm();
                for tok in tokenize_line(line_text, lang_name) {
                    line_div = line_div.child(
                        div()
                            .text_color(token_color(tok.kind, theme))
                            .child(SharedString::from(tok.text)),
                    );
                }
                line_div.into_any_element()
            }
        } else {
            div()
                .flex_1()
                .text_sm()
                .text_color(theme.text_primary)
                .child(SharedString::from(if line_text.is_empty() {
                    " ".to_string()
                } else {
                    (*line_text).to_string()
                }))
                .into_any_element()
        };

        rows = rows.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .min_h(px(20.0))
                .px(px(8.0))
                .gap(px(12.0))
                .bg(if is_active {
                    theme.bg_active_line
                } else {
                    theme.bg_surface
                })
                .child(
                    div()
                        .w(px((gutter_width as f32 * 8.5 + 10.0).max(36.0)))
                        .text_xs()
                        .text_color(if is_active {
                            theme.text_primary
                        } else {
                            theme.text_muted
                        })
                        .child(SharedString::from(line_no)),
                )
                .child(content_el),
        );
    }

    if end < total_lines {
        rows = rows.child(
            div()
                .px(px(12.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "… showing lines {}–{} of {} (use PgUp/PgDn or arrow keys to scroll)",
                    start + 1,
                    end,
                    total_lines
                ))),
        );
    }

    div()
        .id("text-editor-scroll")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .bg(theme.bg_surface)
        .child(rows)
        .into_any_element()
}
