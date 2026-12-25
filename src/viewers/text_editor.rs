use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::{TokenKind, tokenize_line};
use crate::theme::Theme;
use gpui::{
    AnyElement, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, IntoElement,
    MouseButton, ParentElement, ScrollDelta, SharedString, Styled, TextRun, Window, div,
    prelude::*, px, rgba,
};
use std::rc::Rc;

const DEFAULT_EDITOR_FONT_SIZE: f32 = 13.5;
const ROW_PAD_LEFT: f32 = 12.0;
const ROW_GAP: f32 = 12.0;
const MAX_VISIBLE_LINES: usize = 200;

pub type EditorMouseDownFn =
    Rc<dyn Fn(usize, usize, bool, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseMoveFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseUpFn = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type EditorScrollWheelFn = Rc<dyn Fn(isize, &mut Window, &mut gpui::App)>;

pub struct TextEditorCallbacks {
    pub on_mouse_down: EditorMouseDownFn,
    pub on_mouse_move: EditorMouseMoveFn,
    pub on_mouse_up: EditorMouseUpFn,
    pub on_scroll_wheel: EditorScrollWheelFn,
}

#[derive(Debug, Clone, Copy)]
pub struct EditorOptions {
    pub word_wrap: bool,
    pub font_size: f32,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            word_wrap: false,
            font_size: DEFAULT_EDITOR_FONT_SIZE,
        }
    }
}

fn mono_font_family() -> &'static str {
    if cfg!(target_os = "windows") {
        "Consolas"
    } else if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        "DejaVu Sans Mono"
    }
}

fn editor_font() -> Font {
    Font {
        family: SharedString::from(mono_font_family()),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Consolas".to_string(),
            "Cascadia Mono".to_string(),
            "JetBrains Mono".to_string(),
            "SF Mono".to_string(),
            "Menlo".to_string(),
            "DejaVu Sans Mono".to_string(),
            "Liberation Mono".to_string(),
            "monospace".to_string(),
        ])),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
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

/// Measure monospace character advance width at the default editor font size.
pub fn measure_mono_char_width(window: &Window, theme: &Theme) -> f32 {
    measure_mono_char_width_at_size(window, theme, DEFAULT_EDITOR_FONT_SIZE)
}

/// Measure monospace character advance width using cross-platform fallbacks.
pub fn measure_mono_char_width_at_size(window: &Window, theme: &Theme, font_size: f32) -> f32 {
    let size = font_size.clamp(8.0, 48.0);
    let sample = SharedString::from("MMMMMMMMMM");
    let run = TextRun {
        len: sample.len(),
        font: editor_font(),
        color: theme.text_primary.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(sample, px(size), &[run], None);
    let w = f32::from(shaped.width) / 10.0;
    if w.is_finite() && w > 2.5 && w < 36.0 {
        w
    } else {
        (size * 0.56).max(4.0)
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

/// Find non-overlapping character-column ranges `(start_col, end_col)` matching `query`.
fn find_search_matches(line: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() || line.is_empty() {
        return Vec::new();
    }
    let query_chars = query.chars().count();
    if query_chars == 0 {
        return Vec::new();
    }

    let mut matches = Vec::new();
    if case_sensitive {
        let mut search_from = 0usize;
        while let Some(rel) = line[search_from..].find(query) {
            let byte_start = search_from + rel;
            let byte_end = byte_start + query.len();
            let start_col = line[..byte_start].chars().count();
            let end_col = start_col + query_chars;
            matches.push((start_col, end_col));
            search_from = byte_end;
        }
    } else {
        // Char-level case-folding keeps column indices accurate for Unicode text.
        let line_lower: Vec<char> = line.chars().flat_map(|c| c.to_lowercase()).collect();
        let query_lower: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
        if query_lower.is_empty() || query_lower.len() > line_lower.len() {
            return Vec::new();
        }
        let mut orig_col_map: Vec<usize> = Vec::with_capacity(line_lower.len() + 1);
        for (col, ch) in line.chars().enumerate() {
            for _ in ch.to_lowercase() {
                orig_col_map.push(col);
            }
        }
        orig_col_map.push(line.chars().count());

        let mut i = 0usize;
        while i + query_lower.len() <= line_lower.len() {
            if line_lower[i..i + query_lower.len()] == query_lower[..] {
                let start_col = orig_col_map[i];
                let end_col = orig_col_map[i + query_lower.len()];
                if end_col > start_col {
                    matches.push((start_col, end_col));
                }
                i += query_lower.len();
            } else {
                i += 1;
            }
        }
    }
    matches
}

struct StyledSpan {
    text: String,
    color: gpui::Rgba,
    bg: Option<gpui::Rgba>,
    is_search: bool,
}

fn char_in_ranges(col: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(s, e)| col >= s && col < e)
}

/// Produce syntax-colored spans with selection and search-match backgrounds layered underneath.
fn build_highlighted_spans(
    line_text: &str,
    lang: Option<&str>,
    sel_cols: Option<(usize, usize)>,
    search_matches: &[(usize, usize)],
    theme: &Theme,
) -> Vec<StyledSpan> {
    if line_text.is_empty() {
        return Vec::new();
    }

    let search_bg = rgba(0xe5b56744);
    let sel_range = sel_cols.filter(|(s, e)| s < e);

    let raw_tokens: Vec<(String, gpui::Rgba)> = if let Some(lang_name) = lang {
        tokenize_line(line_text, lang_name)
            .into_iter()
            .map(|tok| (tok.text, token_color(tok.kind, theme)))
            .collect()
    } else {
        vec![(line_text.to_string(), theme.text_primary)]
    };

    if sel_range.is_none() && search_matches.is_empty() {
        return raw_tokens
            .into_iter()
            .map(|(text, color)| StyledSpan {
                text,
                color,
                bg: None,
                is_search: false,
            })
            .collect();
    }

    let mut spans: Vec<StyledSpan> = Vec::with_capacity(raw_tokens.len());
    let mut col = 0usize;

    for (tok_text, color) in raw_tokens {
        let mut cur_buf = String::new();
        let mut cur_bg: Option<gpui::Rgba> = None;
        let mut cur_search = false;
        let mut first = true;

        for ch in tok_text.chars() {
            let is_search = char_in_ranges(col, search_matches);
            let is_sel = sel_range.is_some_and(|(s, e)| col >= s && col < e);
            // Keep search tint visible even on selected text or the active line.
            let bg = if is_search {
                Some(search_bg)
            } else if is_sel {
                Some(theme.bg_selection)
            } else {
                None
            };

            if first {
                cur_bg = bg;
                cur_search = is_search;
                cur_buf.push(ch);
                first = false;
            } else if bg == cur_bg && is_search == cur_search {
                cur_buf.push(ch);
            } else {
                spans.push(StyledSpan {
                    text: std::mem::take(&mut cur_buf),
                    color,
                    bg: cur_bg,
                    is_search: cur_search,
                });
                cur_bg = bg;
                cur_search = is_search;
                cur_buf.push(ch);
            }
            col += 1;
        }

        if !cur_buf.is_empty() {
            spans.push(StyledSpan {
                text: cur_buf,
                color,
                bg: cur_bg,
                is_search: cur_search,
            });
        }
    }

    spans
}

/// Scrollable, mouse-interactive text & syntax-highlighted code editor using default display options.
pub fn render_text_editor(
    doc: &Document,
    theme: &Theme,
    window: &Window,
    is_focused: bool,
    scroll_offset: usize,
    cb: TextEditorCallbacks,
) -> AnyElement {
    render_text_editor_with_options(
        doc,
        theme,
        window,
        is_focused,
        scroll_offset,
        EditorOptions::default(),
        cb,
    )
}

/// Scrollable, mouse-interactive text & syntax-highlighted code editor with configurable word wrap
/// and font size, syntax highlighting preserved on all lines, exact substring search highlights,
/// and a non-shifting absolutely positioned caret overlay.
pub fn render_text_editor_with_options(
    doc: &Document,
    theme: &Theme,
    window: &Window,
    is_focused: bool,
    scroll_offset: usize,
    options: EditorOptions,
    cb: TextEditorCallbacks,
) -> AnyElement {
    let font_size = options.font_size.clamp(8.0, 48.0);
    let line_height = (font_size * 1.55).round();
    let caret_h = font_size + 3.0;
    let caret_top = ((line_height - caret_h) / 2.0).max(0.0);

    let lines: Vec<&str> = if doc.text.is_empty() {
        vec![""]
    } else {
        split_lines_cr_aware(&doc.text)
    };

    let char_w = measure_mono_char_width_at_size(window, theme, font_size);
    let total_lines = lines.len();
    let start = scroll_offset.min(total_lines.saturating_sub(1));
    let end = (start + MAX_VISIBLE_LINES).min(total_lines);
    let gutter_digits = format!("{total_lines}").len().max(3);
    let gutter_px = (gutter_digits as f32 * char_w + 16.0).max(44.0);
    let content_origin_x = ROW_PAD_LEFT + gutter_px + ROW_GAP;
    let lang = token_lang(&doc.kind);
    let selection = doc.selection_range();

    let mut rows = div()
        .flex()
        .flex_col()
        .when(options.word_wrap, |el| el.w_full())
        .when(!options.word_wrap, |el| el.min_w_full())
        .flex_1()
        .py(px(6.0))
        .bg(theme.bg_surface)
        .font_family(mono_font_family())
        .text_size(px(font_size));

    for (idx, line_text) in lines.iter().enumerate().take(end).skip(start) {
        let line_chars = line_text.chars().count();
        let is_active = idx == doc.cursor_line;
        let show_caret = is_active && is_focused && !doc.read_only;
        let line_no = format!("{:>width$}", idx + 1, width = gutter_digits);
        let sel_cols = line_selection_cols(selection, idx, line_chars);
        let sel_trailing_empty = sel_cols.is_some_and(|(s, e)| s == e);
        let search_matches =
            find_search_matches(line_text, &doc.search_query, doc.search_case_sensitive);

        let spans = build_highlighted_spans(line_text, lang, sel_cols, &search_matches, theme);

        let mut text_row = div()
            .flex()
            .flex_row()
            .items_center()
            .when(options.word_wrap, |el| el.flex_wrap().w_full())
            .when(!options.word_wrap, |el| el.whitespace_nowrap());

        if spans.is_empty() {
            text_row = text_row.child(div().h(px(line_height)).child(" "));
        } else {
            for span in spans {
                let mut span_el = div()
                    .h(px(line_height))
                    .flex()
                    .items_center()
                    .text_color(span.color)
                    .when(!options.word_wrap, |el| el.whitespace_nowrap());
                if let Some(bg) = span.bg {
                    span_el = span_el.bg(bg);
                }
                if span.is_search {
                    span_el = span_el.rounded(px(2.0));
                }
                text_row = text_row.child(span_el.child(SharedString::from(span.text)));
            }
        }

        let mut line_content = div()
            .relative()
            .flex_1()
            .when(options.word_wrap, |el| el.min_w_0())
            .when(!options.word_wrap, |el| el.whitespace_nowrap())
            .child(text_row);

        if let Some((s_col, _)) = sel_cols.filter(|_| sel_trailing_empty) {
            line_content = line_content.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(s_col as f32 * char_w))
                    .w(px(6.0))
                    .h(px(line_height))
                    .bg(theme.bg_selection),
            );
        }

        if show_caret {
            let caret_col = doc.cursor_col.min(line_chars);
            line_content = line_content.child(
                div()
                    .absolute()
                    .left(px(caret_col as f32 * char_w))
                    .top(px(caret_top))
                    .w(px(2.0))
                    .h(px(caret_h))
                    .bg(theme.caret_color),
            );
        }

        let on_down = cb.on_mouse_down.clone();
        let on_move = cb.on_mouse_move.clone();
        let on_up = cb.on_mouse_up.clone();

        rows = rows.child(
            div()
                .id(SharedString::from(format!("ed-line-{idx}")))
                .flex()
                .flex_row()
                .when(options.word_wrap, |el| el.items_start().min_h(px(line_height)))
                .when(!options.word_wrap, |el| el.items_center().h(px(line_height)))
                .w_full()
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
                        .h(px(line_height))
                        .flex()
                        .items_center()
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(if is_active {
                            theme.text_secondary
                        } else {
                            theme.text_muted
                        })
                        .child(SharedString::from(line_no)),
                )
                .child(line_content),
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
                    "… showing lines {}–{} of {} (Scroll or PgUp/PgDn)",
                    start + 1,
                    end,
                    total_lines
                ))),
        );
    }

    let on_up_bg = cb.on_mouse_up;
    let on_scroll = cb.on_scroll_wheel;
    div()
        .id("text-editor-scroll")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .when(!options.word_wrap, |el| el.overflow_x_scroll())
        .bg(theme.bg_surface)
        .on_mouse_up(MouseButton::Left, move |_ev, window, cx| {
            on_up_bg(window, cx);
        })
        .on_scroll(move |ev, window, cx| {
            let delta_lines = match ev.delta {
                ScrollDelta::Lines(p) => {
                    let rounded = (-p.y).round() as isize;
                    if rounded == 0 && p.y.abs() > 0.01 {
                        if p.y < 0.0 { 1 } else { -1 }
                    } else {
                        rounded
                    }
                }
                ScrollDelta::Pixels(p) => {
                    let py = f32::from(p.y);
                    let rounded = (-py / line_height).round() as isize;
                    if rounded == 0 && py.abs() > 0.5 {
                        if py < 0.0 { 1 } else { -1 }
                    } else {
                        rounded
                    }
                }
            };
            if delta_lines != 0 {
                on_scroll(delta_lines, window, cx);
            }
        })
        .child(rows)
        .into_any_element()
}
