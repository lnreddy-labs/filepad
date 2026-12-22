use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::{TokenKind, tokenize_line};
use crate::theme::Theme;
use gpui::{
    AnyElement, Font, FontFeatures, FontStyle, FontWeight, IntoElement, MouseButton,
    ParentElement, SharedString, Styled, TextRun, Window, div, prelude::*, px,
};
use std::rc::Rc;

const EDITOR_FONT_SIZE: f32 = 13.5;
const EDITOR_LINE_HEIGHT: f32 = 21.0;
const ROW_PAD_LEFT: f32 = 12.0;
const ROW_GAP: f32 = 12.0;

pub type EditorMouseDownFn =
    Rc<dyn Fn(usize, usize, bool, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseMoveFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseUpFn = Rc<dyn Fn(&mut Window, &mut gpui::App)>;

pub struct TextEditorCallbacks {
    pub on_mouse_down: EditorMouseDownFn,
    pub on_mouse_move: EditorMouseMoveFn,
    pub on_mouse_up: EditorMouseUpFn,
}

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

/// Measure monospace character advance width for Consolas using GPUI's text system.
pub fn measure_mono_char_width(window: &Window, theme: &Theme) -> f32 {
    let sample = SharedString::from("MMMMMMMMMM");
    let run = TextRun {
        len: sample.len(),
        font: Font {
            family: SharedString::from("Consolas"),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        },
        color: theme.text_primary.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(sample, px(EDITOR_FONT_SIZE), &[run], None);
    let w = f32::from(shaped.width) / 10.0;
    if w.is_finite() && w > 3.0 && w < 24.0 {
        w
    } else {
        7.5
    }
}

fn x_to_col(window_x: f32, content_origin_x: f32, char_w: f32, line_chars: usize) -> usize {
    let rel = window_x - content_origin_x;
    if rel <= 0.0 || char_w <= 0.0 {
        return 0;
    }
    let col = (rel / char_w).round() as usize;
    col.min(line_chars)
}

fn char_to_byte(s: &str, char_col: usize) -> usize {
    s.char_indices()
        .nth(char_col)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn line_selection_cols(
    selection: Option<((usize, usize), (usize, usize))>,
    line_idx: usize,
    line_chars: usize,
) -> Option<(usize, usize)> {
    let ((sl, sc), (el, ec)) = selection?;
    if line_idx < sl || line_idx > el {
        return None;
    }
    let start = if line_idx == sl { sc.min(line_chars) } else { 0 };
    let end = if line_idx == el {
        ec.min(line_chars)
    } else {
        line_chars
    };
    if start < end {
        Some((start, end))
    } else if line_idx < el {
        // Highlight a tiny trailing marker on empty/newline-selected lines
        Some((start, start))
    } else {
        None
    }
}

fn render_text_with_caret(
    text: &str,
    caret_col: Option<usize>,
    text_color: gpui::Rgba,
    caret_color: gpui::Rgba,
    bg_color: Option<gpui::Rgba>,
) -> AnyElement {
    let mut container = div().flex().flex_row().items_center().text_color(text_color);
    if let Some(bg) = bg_color {
        container = container.bg(bg);
    }

    if let Some(col) = caret_col {
        let len = text.chars().count();
        let split = char_to_byte(text, col.min(len));
        let before = text[..split].to_string();
        let after = text[split..].to_string();
        container
            .when(!before.is_empty(), |el| el.child(SharedString::from(before)))
            .child(
                div()
                    .w(px(2.0))
                    .h(px(EDITOR_FONT_SIZE + 3.0))
                    .bg(caret_color),
            )
            .when(!after.is_empty(), |el| el.child(SharedString::from(after)))
            .into_any_element()
    } else if text.is_empty() {
        container.into_any_element()
    } else {
        container.child(SharedString::from(text.to_string())).into_any_element()
    }
}

/// Scrollable, mouse-interactive text & syntax-highlighted code editor with exact caret
/// placement, inline character-level selection highlighting, and pure-CR line splitting.
pub fn render_text_editor(
    doc: &Document,
    theme: &Theme,
    window: &Window,
    is_focused: bool,
    scroll_offset: usize,
    cb: TextEditorCallbacks,
) -> AnyElement {
    let lines: Vec<&str> = if doc.text.is_empty() {
        vec![""]
    } else {
        split_lines_cr_aware(&doc.text)
    };

    let char_w = measure_mono_char_width(window, theme);
    let total_lines = lines.len();
    let start = scroll_offset.min(total_lines.saturating_sub(1));
    let max_visible = 200usize;
    let end = (start + max_visible).min(total_lines);
    let gutter_digits = format!("{total_lines}").len().max(3);
    let gutter_px = (gutter_digits as f32 * char_w + 16.0).max(44.0);
    let content_origin_x = ROW_PAD_LEFT + gutter_px + ROW_GAP;
    let lang = token_lang(&doc.kind);
    let selection = doc.selection_range();

    let mut rows = div()
        .flex()
        .flex_col()
        .w_full()
        .flex_1()
        .py(px(6.0))
        .bg(theme.bg_surface)
        .font_family("Consolas")
        .text_size(px(EDITOR_FONT_SIZE));

    for (idx, line_text) in lines.iter().enumerate().take(end).skip(start) {
        let line_chars = line_text.chars().count();
        let is_active = idx == doc.cursor_line;
        let show_caret = is_active && is_focused && !doc.read_only;
        let line_no = format!("{:>width$}", idx + 1, width = gutter_digits);
        let sel_cols = line_selection_cols(selection, idx, line_chars);

        let is_search_hit = !doc.search_query.is_empty() && {
            if doc.search_case_sensitive {
                line_text.contains(&doc.search_query)
            } else {
                line_text
                    .to_lowercase()
                    .contains(&doc.search_query.to_lowercase())
            }
        };

        let content_el: AnyElement = if let Some((s_col, e_col)) = sel_cols {
            let s_byte = char_to_byte(line_text, s_col);
            let e_byte = char_to_byte(line_text, e_col);
            let before = &line_text[..s_byte];
            let selected = &line_text[s_byte..e_byte];
            let after = &line_text[e_byte..];

            let c_in_before = show_caret && doc.cursor_col <= s_col;
            let c_in_selected = show_caret && doc.cursor_col > s_col && doc.cursor_col <= e_col;
            let c_in_after = show_caret && doc.cursor_col > e_col;

            let sel_trailing_empty = selected.is_empty() && s_col == e_col;

            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .child(render_text_with_caret(
                    before,
                    c_in_before.then_some(doc.cursor_col),
                    theme.text_primary,
                    theme.caret_color,
                    None,
                ))
                .child(if sel_trailing_empty {
                    div()
                        .w(px(6.0))
                        .h(px(EDITOR_LINE_HEIGHT))
                        .bg(theme.bg_selection)
                        .into_any_element()
                } else {
                    render_text_with_caret(
                        selected,
                        c_in_selected.then_some(doc.cursor_col.saturating_sub(s_col)),
                        theme.text_primary,
                        theme.caret_color,
                        Some(theme.bg_selection),
                    )
                })
                .child(render_text_with_caret(
                    after,
                    c_in_after.then_some(doc.cursor_col.saturating_sub(e_col)),
                    theme.text_primary,
                    theme.caret_color,
                    None,
                ))
                .into_any_element()
        } else if show_caret {
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .child(render_text_with_caret(
                    line_text,
                    Some(doc.cursor_col.min(line_chars)),
                    theme.text_primary,
                    theme.caret_color,
                    None,
                ))
                .into_any_element()
        } else if is_search_hit {
            div()
                .flex_1()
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
                div().flex_1().child(" ").into_any_element()
            } else {
                let mut line_div = div().flex().flex_row().flex_1();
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
                .text_color(theme.text_primary)
                .child(SharedString::from(if line_text.is_empty() {
                    " ".to_string()
                } else {
                    (*line_text).to_string()
                }))
                .into_any_element()
        };

        let on_down = cb.on_mouse_down.clone();
        let on_move = cb.on_mouse_move.clone();
        let on_up = cb.on_mouse_up.clone();

        rows = rows.child(
            div()
                .id(SharedString::from(format!("ed-line-{idx}")))
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .h(px(EDITOR_LINE_HEIGHT))
                .pl(px(ROW_PAD_LEFT))
                .pr(px(12.0))
                .gap(px(ROW_GAP))
                .cursor_text()
                .bg(if is_active {
                    theme.bg_active_line
                } else {
                    theme.bg_surface
                })
                .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                    let col = x_to_col(f32::from(ev.position.x), content_origin_x, char_w, line_chars);
                    on_down(idx, col, ev.modifiers.shift, ev.click_count, window, cx);
                })
                .on_mouse_move(move |ev, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let col =
                            x_to_col(f32::from(ev.position.x), content_origin_x, char_w, line_chars);
                        on_move(idx, col, window, cx);
                    }
                })
                .on_mouse_up(MouseButton::Left, move |_ev, window, cx| {
                    on_up(window, cx);
                })
                .child(
                    div()
                        .w(px(gutter_px))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(if is_active {
                            theme.text_secondary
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
                    "… showing lines {}–{} of {} (PgUp/PgDn to scroll)",
                    start + 1,
                    end,
                    total_lines
                ))),
        );
    }

    let on_up_bg = cb.on_mouse_up;
    div()
        .id("text-editor-scroll")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .bg(theme.bg_surface)
        .on_mouse_up(MouseButton::Left, move |_ev, window, cx| {
            on_up_bg(window, cx);
        })
        .child(rows)
        .into_any_element()
}
