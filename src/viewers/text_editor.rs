use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::{TokenKind, tokenize_line};
use crate::theme::{Theme, ThemeKind};
use gpui::{
    AnyElement, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, IntoElement,
    MouseButton, ParentElement, ScrollDelta, ShapedLine, SharedString, Styled, StyledText,
    TextRun, Window, div, prelude::*, px, rgba,
};
use std::rc::Rc;

const DEFAULT_EDITOR_FONT_SIZE: f32 = 13.5;
const DEFAULT_TAB_SIZE: usize = 4;
const ROW_PAD_LEFT: f32 = 12.0;
const ROW_GAP: f32 = 12.0;
const MAX_VISIBLE_LINES: usize = 200;

pub type EditorMouseDownFn =
    Rc<dyn Fn(usize, usize, bool, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseMoveFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseUpFn = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type EditorScrollWheelFn = Rc<dyn Fn(isize, &mut Window, &mut gpui::App)>;
pub type EditorContextMenuFn = Rc<dyn Fn(f32, f32, &mut Window, &mut gpui::App)>;
pub type EditorAltClickFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorColumnDragFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;

pub struct TextEditorCallbacks {
    pub on_mouse_down: EditorMouseDownFn,
    pub on_mouse_move: EditorMouseMoveFn,
    pub on_mouse_up: EditorMouseUpFn,
    pub on_scroll_wheel: EditorScrollWheelFn,
    pub on_context_menu: Option<EditorContextMenuFn>,
    pub on_alt_click: Option<EditorAltClickFn>,
    pub on_column_drag: Option<EditorColumnDragFn>,
}

#[derive(Debug, Clone)]
pub struct EditorOptions {
    pub word_wrap: bool,
    pub font_size: f32,
    pub tab_size: usize,
    pub font_family: Option<String>,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            word_wrap: false,
            font_size: DEFAULT_EDITOR_FONT_SIZE,
            tab_size: DEFAULT_TAB_SIZE,
            font_family: None,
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

fn resolve_font_family(override_family: Option<&str>) -> SharedString {
    if let Some(fam) = override_family.map(str::trim).filter(|s| !s.is_empty()) {
        SharedString::from(fam.to_string())
    } else {
        SharedString::from(mono_font_family())
    }
}

fn editor_font_with_family(override_family: Option<&str>) -> Font {
    Font {
        family: resolve_font_family(override_family),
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
        FileKind::Diff => Some("diff"),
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
    measure_mono_char_width_with_font(window, theme, font_size, None)
}

fn measure_mono_char_width_with_font(
    window: &Window,
    theme: &Theme,
    font_size: f32,
    font_family: Option<&str>,
) -> f32 {
    let size = font_size.clamp(8.0, 48.0);
    let sample = SharedString::from("MMMMMMMMMM");
    let run = TextRun {
        len: sample.len(),
        font: editor_font_with_family(font_family),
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

fn shape_editor_line(
    line_text: &str,
    font: &Font,
    font_size: f32,
    theme: &Theme,
    window: &Window,
) -> ShapedLine {
    let sample = SharedString::from(line_text.to_string());
    let run = TextRun {
        len: sample.len(),
        font: font.clone(),
        color: theme.text_primary.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(sample, px(font_size), &[run], None)
}

fn char_to_byte(s: &str, char_col: usize) -> usize {
    s.char_indices()
        .nth(char_col)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn byte_to_char(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    if s.is_char_boundary(clamped) {
        s[..clamped].chars().count()
    } else {
        s.char_indices()
            .take_while(|&(i, _)| i < clamped)
            .count()
    }
}

fn shaped_x_to_col(
    window_x: f32,
    content_origin_x: f32,
    shaped: Option<&ShapedLine>,
    line_text: &str,
) -> usize {
    let rel = window_x - content_origin_x;
    if rel <= 0.0 || line_text.is_empty() {
        return 0;
    }
    if let Some(s) = shaped {
        let byte_idx = s.closest_index_for_x(px(rel));
        byte_to_char(line_text, byte_idx)
    } else {
        0
    }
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

/// Find the matching `()` / `[]` / `{}` bracket pair adjacent to the cursor.
fn matching_bracket_pair(
    lines: &[&str],
    cursor_line: usize,
    cursor_col: usize,
) -> Option<((usize, usize), (usize, usize))> {
    let line = *lines.get(cursor_line)?;
    let chars: Vec<char> = line.chars().collect();

    // Check char immediately after cursor first, then immediately before cursor.
    let candidates: [Option<usize>; 2] = [
        (cursor_col < chars.len()).then_some(cursor_col),
        cursor_col.checked_sub(1).filter(|&c| c < chars.len()),
    ];

    for col in candidates.into_iter().flatten() {
        let ch = chars[col];
        let (target, forward) = match ch {
            '(' => (')', true),
            '[' => (']', true),
            '{' => ('}', true),
            ')' => ('(', false),
            ']' => ('[', false),
            '}' => ('{', false),
            _ => continue,
        };

        if let Some(match_pos) =
            scan_matching_bracket(lines, cursor_line, col, ch, target, forward)
        {
            return Some(((cursor_line, col), match_pos));
        }
    }
    None
}

fn scan_matching_bracket(
    lines: &[&str],
    start_line: usize,
    start_col: usize,
    open_ch: char,
    close_ch: char,
    forward: bool,
) -> Option<(usize, usize)> {
    const MAX_SCAN_LINES: usize = 500;
    const MAX_SCAN_CHARS: usize = 50_000;
    let mut depth = 0usize;
    let mut scanned_chars = 0usize;

    if forward {
        let end_line = (start_line + MAX_SCAN_LINES).min(lines.len());
        for (l_idx, line) in lines.iter().enumerate().take(end_line).skip(start_line) {
            let skip = if l_idx == start_line { start_col } else { 0 };
            for (c_idx, ch) in line.chars().enumerate().skip(skip) {
                scanned_chars += 1;
                if scanned_chars > MAX_SCAN_CHARS {
                    return None;
                }
                if ch == open_ch {
                    depth += 1;
                } else if ch == close_ch {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some((l_idx, c_idx));
                    }
                }
            }
        }
    } else {
        let min_line = start_line.saturating_sub(MAX_SCAN_LINES);
        for l_idx in (min_line..=start_line).rev() {
            let chars: Vec<char> = lines[l_idx].chars().collect();
            if chars.is_empty() {
                continue;
            }
            let end_col = if l_idx == start_line {
                start_col.min(chars.len() - 1)
            } else {
                chars.len() - 1
            };
            for c_idx in (0..=end_col).rev() {
                scanned_chars += 1;
                if scanned_chars > MAX_SCAN_CHARS {
                    return None;
                }
                let ch = chars[c_idx];
                if ch == open_ch {
                    depth += 1;
                } else if ch == close_ch {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some((l_idx, c_idx));
                    }
                }
            }
        }
    }
    None
}

struct StyledSpan {
    text: String,
    color: gpui::Rgba,
    bg: Option<gpui::Rgba>,
}

fn char_in_ranges(col: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(s, e)| col >= s && col < e)
}

/// Produce syntax-colored spans with selection, search-match (active vs normal),
/// and matching bracket backgrounds layered underneath.
#[allow(clippy::too_many_arguments)]
fn build_highlighted_spans(
    line_text: &str,
    lang: Option<&str>,
    sel_ranges: &[(usize, usize)],
    search_matches: &[(usize, usize)],
    active_search_match: Option<(usize, usize)>,
    bracket_cols: &[usize],
    theme: &Theme,
) -> Vec<StyledSpan> {
    if line_text.is_empty() {
        return Vec::new();
    }

    let search_bg = rgba(0xe5b56744);
    let active_search_bg = rgba(0xe5b56788);
    let bracket_bg = match theme.kind {
        ThemeKind::Dark => rgba(0x69a7f833),
        ThemeKind::Light => rgba(0x0969da24),
    };

    let raw_tokens: Vec<(String, gpui::Rgba)> = if let Some(lang_name) = lang {
        tokenize_line(line_text, lang_name)
            .into_iter()
            .map(|tok| (tok.text, token_color(tok.kind, theme)))
            .collect()
    } else {
        vec![(line_text.to_string(), theme.text_primary)]
    };

    if sel_ranges.is_empty() && search_matches.is_empty() && bracket_cols.is_empty() {
        return raw_tokens
            .into_iter()
            .map(|(text, color)| StyledSpan {
                text,
                color,
                bg: None,
            })
            .collect();
    }

    let mut spans: Vec<StyledSpan> = Vec::with_capacity(raw_tokens.len());
    let mut col = 0usize;

    for (tok_text, color) in raw_tokens {
        let mut cur_buf = String::new();
        let mut cur_bg: Option<gpui::Rgba> = None;
        let mut first = true;

        for ch in tok_text.chars() {
            let is_active_search =
                active_search_match.is_some_and(|(s, e)| col >= s && col < e);
            let is_search = is_active_search || char_in_ranges(col, search_matches);
            let is_sel = char_in_ranges(col, sel_ranges);
            let is_bracket = bracket_cols.contains(&col);

            // Keep search tint visible even on selected text or the active line.
            let bg = if is_active_search {
                Some(active_search_bg)
            } else if is_search {
                Some(search_bg)
            } else if is_sel {
                Some(theme.bg_selection)
            } else if is_bracket {
                Some(bracket_bg)
            } else {
                None
            };

            if first {
                cur_bg = bg;
                cur_buf.push(ch);
                first = false;
            } else if bg == cur_bg {
                cur_buf.push(ch);
            } else {
                spans.push(StyledSpan {
                    text: std::mem::take(&mut cur_buf),
                    color,
                    bg: cur_bg,
                });
                cur_bg = bg;
                cur_buf.push(ch);
            }
            col += 1;
        }

        if !cur_buf.is_empty() {
            spans.push(StyledSpan {
                text: cur_buf,
                color,
                bg: cur_bg,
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

/// Scrollable, mouse-interactive text & syntax-highlighted code editor with configurable word wrap,
/// font size, font family, and tab size; syntax highlighting preserved on all lines; exact substring
/// search highlights; bracket pair highlighting; and ShapedLine-accurate caret & click hit-testing.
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
    let _tab_size = options.tab_size.clamp(1, 16);
    let line_height = (font_size * 1.55).round();
    let caret_h = font_size + 3.0;
    let caret_top = ((line_height - caret_h) / 2.0).max(0.0);
    let font_override = options.font_family.as_deref();
    let font_family_name = resolve_font_family(font_override);
    let editor_font = editor_font_with_family(font_override);

    let lines: Vec<&str> = if doc.text.is_empty() {
        vec![""]
    } else {
        split_lines_cr_aware(&doc.text)
    };

    let char_w = measure_mono_char_width_with_font(window, theme, font_size, font_override);
    let total_lines = lines.len();
    let start = scroll_offset.min(total_lines.saturating_sub(1));
    let end = (start + MAX_VISIBLE_LINES).min(total_lines);
    let gutter_digits = format!("{total_lines}").len().max(3);
    let gutter_px = (gutter_digits as f32 * char_w + 16.0).max(44.0);
    let content_origin_x = ROW_PAD_LEFT + gutter_px + ROW_GAP;
    let lang = token_lang(&doc.kind);
    let selection = doc.selection_range();
    let bracket_pair = matching_bracket_pair(&lines, doc.cursor_line, doc.cursor_col);

    let mut rows = div()
        .flex()
        .flex_col()
        .when(options.word_wrap, |el| el.w_full())
        .when(!options.word_wrap, |el| el.min_w_full())
        .flex_1()
        .py(px(6.0))
        .bg(theme.bg_surface)
        .font_family(font_family_name)
        .text_size(px(font_size));

    for (idx, line_text) in lines.iter().enumerate().take(end).skip(start) {
        let line_chars = line_text.chars().count();
        let is_active = idx == doc.cursor_line;
        let show_caret = is_active && is_focused && !doc.read_only;
        let show_extra_carets = is_focused && !doc.read_only;
        let line_no = format!("{:>width$}", idx + 1, width = gutter_digits);

        let mut sel_ranges: Vec<(usize, usize)> = Vec::new();
        let mut trailing_markers: Vec<usize> = Vec::new();
        if let Some((s, e)) = line_selection_cols(selection, idx, line_chars) {
            if s < e {
                sel_ranges.push((s, e));
            } else {
                trailing_markers.push(s);
            }
        }
        for &extra_sel in &doc.extra_selections {
            if let Some((s, e)) = line_selection_cols(Some(extra_sel), idx, line_chars) {
                if s < e {
                    sel_ranges.push((s, e));
                } else {
                    trailing_markers.push(s);
                }
            }
        }

        let search_matches =
            find_search_matches(line_text, &doc.search_query, doc.search_case_sensitive);
        let active_search_match = if is_active {
            search_matches
                .iter()
                .copied()
                .find(|&(s, e)| doc.cursor_col >= s && doc.cursor_col <= e)
        } else {
            None
        };

        let mut bracket_cols: Vec<usize> = Vec::new();
        if let Some(((bl1, bc1), (bl2, bc2))) = bracket_pair {
            if bl1 == idx {
                bracket_cols.push(bc1);
            }
            if bl2 == idx && bc2 != bc1 {
                bracket_cols.push(bc2);
            }
        }

        // Shape visible non-empty lines for pixel-exact caret X and mouse hit-testing.
        let shaped_line: Option<ShapedLine> = if line_text.is_empty() {
            None
        } else {
            Some(shape_editor_line(
                line_text,
                &editor_font,
                font_size,
                theme,
                window,
            ))
        };

        let spans = build_highlighted_spans(
            line_text,
            lang,
            &sel_ranges,
            &search_matches,
            active_search_match,
            &bracket_cols,
            theme,
        );

        let text_row = if line_text.is_empty() || spans.is_empty() {
            div().h(px(line_height)).child(" ")
        } else {
            let runs: Vec<TextRun> = spans
                .into_iter()
                .filter(|s| !s.text.is_empty())
                .map(|span| TextRun {
                    len: span.text.len(),
                    font: editor_font.clone(),
                    color: span.color.into(),
                    background_color: span.bg.map(Into::into),
                    underline: None,
                    strikethrough: None,
                })
                .collect();
            div()
                .h(px(line_height))
                .flex()
                .flex_row()
                .items_center()
                .when(options.word_wrap, |el| el.w_full())
                .when(!options.word_wrap, |el| el.whitespace_nowrap())
                .child(StyledText::new(SharedString::from((*line_text).to_string())).with_runs(runs))
        };

        let mut line_content = div()
            .relative()
            .flex_1()
            .when(options.word_wrap, |el| el.min_w_0())
            .when(!options.word_wrap, |el| el.whitespace_nowrap())
            .child(text_row);

        for s_col in trailing_markers {
            let marker_x = match &shaped_line {
                Some(s) => f32::from(s.x_for_index(char_to_byte(line_text, s_col))),
                None => 0.0,
            };
            line_content = line_content.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(marker_x))
                    .w(px(6.0))
                    .h(px(line_height))
                    .bg(theme.bg_selection),
            );
        }

        if show_caret {
            let caret_col = doc.cursor_col.min(line_chars);
            let caret_x = match &shaped_line {
                Some(s) => f32::from(s.x_for_index(char_to_byte(line_text, caret_col))),
                None => 0.0,
            };
            line_content = line_content.child(
                div()
                    .absolute()
                    .left(px(caret_x))
                    .top(px(caret_top))
                    .w(px(2.0))
                    .h(px(caret_h))
                    .bg(theme.caret_color),
            );
        }

        if show_extra_carets {
            for &(el_line, el_col) in &doc.extra_cursors {
                if el_line == idx {
                    let caret_col = el_col.min(line_chars);
                    let caret_x = match &shaped_line {
                        Some(s) => f32::from(s.x_for_index(char_to_byte(line_text, caret_col))),
                        None => 0.0,
                    };
                    line_content = line_content.child(
                        div()
                            .absolute()
                            .left(px(caret_x))
                            .top(px(caret_top))
                            .w(px(2.0))
                            .h(px(caret_h))
                            .bg(theme.caret_color),
                    );
                }
            }
        }

        let on_down = cb.on_mouse_down.clone();
        let on_move = cb.on_mouse_move.clone();
        let on_up = cb.on_mouse_up.clone();
        let on_alt_click = cb.on_alt_click.clone();
        let on_col_drag = cb.on_column_drag.clone();
        let shaped_for_down = shaped_line.clone();
        let line_for_down = (*line_text).to_string();
        let shaped_for_move = shaped_line;
        let line_for_move = (*line_text).to_string();

        rows = rows.child(
            div()
                .id(SharedString::from(format!("ed-line-{idx}")))
                .flex()
                .flex_row()
                .when(options.word_wrap, |el| {
                    el.items_start().min_h(px(line_height))
                })
                .when(!options.word_wrap, |el| {
                    el.items_center().h(px(line_height))
                })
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
                    let col = shaped_x_to_col(
                        f32::from(ev.position.x),
                        content_origin_x,
                        shaped_for_down.as_ref(),
                        &line_for_down,
                    );
                    if ev.modifiers.alt
                        && let Some(ref handler) = on_alt_click
                    {
                        handler(idx, col, window, cx);
                    } else {
                        on_down(idx, col, ev.modifiers.shift, ev.click_count, window, cx);
                    }
                })
                .on_mouse_move(move |ev, window, cx| {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let col = shaped_x_to_col(
                            f32::from(ev.position.x),
                            content_origin_x,
                            shaped_for_move.as_ref(),
                            &line_for_move,
                        );
                        if ev.modifiers.alt
                            && ev.modifiers.shift
                            && let Some(ref handler) = on_col_drag
                        {
                            handler(idx, col, window, cx);
                        } else {
                            on_move(idx, col, window, cx);
                        }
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
    let on_ctx = cb.on_context_menu;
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
        .when_some(on_ctx, |el, handler| {
            el.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                handler(f32::from(ev.position.x), f32::from(ev.position.y), window, cx);
            })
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
