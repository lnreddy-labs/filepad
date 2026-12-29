use crate::document::{Document, FileKind, split_lines_cr_aware};
use crate::formats::code::{
    LexerState, TokenKind, TokenSpan, compute_fold_ranges, find_matching_bracket_aware,
    tokenize_line_stateful,
};
use crate::formats::search::SearchMatch;
use crate::theme::{Theme, ThemeKind, font_family_fallback};
use gpui::{
    AnyElement, Bounds, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, IntoElement,
    MouseButton, ParentElement, Pixels, ScrollDelta, ShapedLine, SharedString, Styled, StyledText,
    TextRun, Window, canvas, div, prelude::*, px, rgba,
};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const DEFAULT_EDITOR_FONT_SIZE: f32 = 13.5;
const DEFAULT_LINE_HEIGHT_MULT: f32 = 1.45;
const DEFAULT_TAB_SIZE: usize = 4;
const ROW_PAD_LEFT: f32 = 8.0;
const ROW_GAP: f32 = 10.0;
const BOOKMARK_COL_WIDTH: f32 = 12.0;
const FOLD_COL_WIDTH: f32 = 14.0;
const SCROLLBAR_WIDTH: f32 = 12.0;
const MAX_VISIBLE_LINES: usize = 200;
const MAX_AWARE_BRACKET_BYTES: usize = 512 * 1024;
const MAX_FOLD_COMPUTE_LINES: usize = 20_000;
const MAX_LEXER_BACKSCAN_LINES: usize = 2_000;

pub type EditorMouseDownFn = Rc<dyn Fn(usize, usize, bool, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseMoveFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorMouseUpFn = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
pub type EditorScrollWheelFn = Rc<dyn Fn(isize, &mut Window, &mut gpui::App)>;
pub type EditorContextMenuFn = Rc<dyn Fn(f32, f32, &mut Window, &mut gpui::App)>;
pub type EditorAltClickFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorColumnDragFn = Rc<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type EditorLineActionFn = Rc<dyn Fn(usize, &mut Window, &mut gpui::App)>;

pub struct TextEditorCallbacks {
    pub on_mouse_down: EditorMouseDownFn,
    pub on_mouse_move: EditorMouseMoveFn,
    pub on_mouse_up: EditorMouseUpFn,
    pub on_scroll_wheel: EditorScrollWheelFn,
    pub on_context_menu: Option<EditorContextMenuFn>,
    pub on_alt_click: Option<EditorAltClickFn>,
    pub on_column_drag: Option<EditorColumnDragFn>,
}

/// Extended callbacks for Wave 4 wiring (bookmarks, code folding, proportional scrollbar jumps).
pub struct TextEditorCallbacksEx {
    pub base: TextEditorCallbacks,
    pub on_toggle_bookmark: Option<EditorLineActionFn>,
    pub on_toggle_fold: Option<EditorLineActionFn>,
    pub on_scroll_to_line: Option<EditorLineActionFn>,
}

impl From<TextEditorCallbacks> for TextEditorCallbacksEx {
    fn from(base: TextEditorCallbacks) -> Self {
        Self {
            base,
            on_toggle_bookmark: None,
            on_toggle_fold: None,
            on_scroll_to_line: None,
        }
    }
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

/// Extended editor display and highlighting options (all optional fields have safe defaults).
#[derive(Debug, Clone)]
pub struct EditorOptionsEx<'a> {
    pub word_wrap: bool,
    pub font_size: f32,
    pub line_height_multiplier: f32,
    pub tab_size: usize,
    pub font_family: Option<String>,
    pub show_whitespace: bool,
    pub show_indent_guides: bool,
    /// Optional override for the text column origin X in window coordinates.
    /// When `None`, real painted bounds captured via GPUI `canvas` are used automatically.
    pub content_origin_x_override: Option<f32>,
    /// Optional viewport width override in pixels for soft word-wrapping calculations.
    pub viewport_width_override: Option<f32>,
    /// Pre-computed search matches (e.g. from cached `find_matches_checked` respecting regex & whole-word).
    pub search_matches: Option<&'a [SearchMatch]>,
    /// Index of the currently active match inside `search_matches` for distinct bright highlight.
    pub active_match_index: Option<usize>,
    /// Optional token to smart-highlight across all visible occurrences (e.g. selected word).
    /// `None` auto-highlights a single selected identifier word; `Some("")` disables smart highlight.
    pub smart_highlight_token: Option<&'a str>,
}

impl Default for EditorOptionsEx<'_> {
    fn default() -> Self {
        Self {
            word_wrap: false,
            font_size: DEFAULT_EDITOR_FONT_SIZE,
            line_height_multiplier: DEFAULT_LINE_HEIGHT_MULT,
            tab_size: DEFAULT_TAB_SIZE,
            font_family: None,
            show_whitespace: false,
            show_indent_guides: false,
            content_origin_x_override: None,
            viewport_width_override: None,
            search_matches: None,
            active_match_index: None,
            smart_highlight_token: None,
        }
    }
}

impl From<EditorOptions> for EditorOptionsEx<'static> {
    fn from(opts: EditorOptions) -> Self {
        Self {
            word_wrap: opts.word_wrap,
            font_size: opts.font_size,
            tab_size: opts.tab_size,
            font_family: opts.font_family,
            ..Self::default()
        }
    }
}

fn resolve_font_family(override_family: Option<&str>) -> SharedString {
    SharedString::from(font_family_fallback(override_family.unwrap_or("")))
}

fn editor_font_with_family(override_family: Option<&str>) -> Font {
    let primary = font_family_fallback(override_family.unwrap_or(""));
    let default_platform = font_family_fallback("");
    let mut fallbacks = vec![
        default_platform,
        "JetBrains Mono".to_string(),
        "Cascadia Mono".to_string(),
        "SF Mono".to_string(),
        "Menlo".to_string(),
        "DejaVu Sans Mono".to_string(),
        "Liberation Mono".to_string(),
        "monospace".to_string(),
    ];
    fallbacks.retain(|f| !f.eq_ignore_ascii_case(&primary));
    fallbacks.dedup();
    Font {
        family: SharedString::from(primary),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(fallbacks)),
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
        s.char_indices().take_while(|&(i, _)| i < clamped).count()
    }
}

/// Visual representation of a logical source line with tabs expanded to `tab_size` stops
/// and optional whitespace glyphs (`·` for space, `→` for tab), keeping bidirectional
/// mappings between original character columns and visual character columns.
#[derive(Debug, Clone)]
pub struct VisualLine {
    pub text: String,
    /// `orig_to_vis_col[orig_col]` gives the visual char column where `orig_col` starts (`len == orig_char_len + 1`).
    pub orig_to_vis_col: Vec<usize>,
    /// `vis_to_orig_col[vis_col]` gives the original char column corresponding to `vis_col` (`len == vis_char_len + 1`).
    pub vis_to_orig_col: Vec<usize>,
    /// True at visual column `v` if that visual cell is a whitespace marker (`·` / `→` / tab fill) when `show_whitespace` is enabled.
    pub is_ws_marker: Vec<bool>,
    pub orig_char_len: usize,
    pub vis_char_len: usize,
    /// Leading indentation width in visual columns (for indent guides).
    pub leading_indent_cols: usize,
}

impl VisualLine {
    pub fn orig_to_vis(&self, orig_col: usize) -> usize {
        self.orig_to_vis_col
            .get(orig_col.min(self.orig_char_len))
            .copied()
            .unwrap_or(self.vis_char_len)
    }

    pub fn vis_to_orig(&self, vis_col: usize) -> usize {
        self.vis_to_orig_col
            .get(vis_col.min(self.vis_char_len))
            .copied()
            .unwrap_or(self.orig_char_len)
    }
}

/// Expand `\t` characters to `tab_size` column tab-stops and optionally render visible whitespace glyphs.
pub fn expand_visual_line(line: &str, tab_size: usize, show_whitespace: bool) -> VisualLine {
    let tab_size = tab_size.clamp(1, 16);
    let mut text = String::with_capacity(line.len());
    let mut orig_to_vis_col = Vec::with_capacity(line.len() + 1);
    let mut vis_to_orig_col = Vec::with_capacity(line.len() + 1);
    let mut is_ws_marker = Vec::with_capacity(line.len());

    let mut vis_col = 0usize;
    let mut orig_col = 0usize;
    let mut in_leading_ws = true;
    let mut leading_indent_cols = 0usize;

    for ch in line.chars() {
        orig_to_vis_col.push(vis_col);
        match ch {
            '\t' => {
                let width = tab_size - (vis_col % tab_size);
                if in_leading_ws {
                    leading_indent_cols += width;
                }
                let midpoint = width.div_ceil(2);
                for k in 0..width {
                    if show_whitespace && k == 0 {
                        text.push('→');
                        is_ws_marker.push(true);
                    } else {
                        text.push(' ');
                        is_ws_marker.push(show_whitespace);
                    }
                    // Clicking in the left half of a tab places cursor before the tab;
                    // clicking in the right half places cursor after the tab.
                    let mapped_orig = if k < midpoint { orig_col } else { orig_col + 1 };
                    vis_to_orig_col.push(mapped_orig);
                }
                vis_col += width;
            }
            ' ' => {
                if in_leading_ws {
                    leading_indent_cols += 1;
                }
                if show_whitespace {
                    text.push('·');
                    is_ws_marker.push(true);
                } else {
                    text.push(' ');
                    is_ws_marker.push(false);
                }
                vis_to_orig_col.push(orig_col);
                vis_col += 1;
            }
            other => {
                in_leading_ws = false;
                text.push(other);
                is_ws_marker.push(false);
                vis_to_orig_col.push(orig_col);
                vis_col += 1;
            }
        }
        orig_col += 1;
    }

    orig_to_vis_col.push(vis_col);
    vis_to_orig_col.push(orig_col);

    VisualLine {
        text,
        orig_to_vis_col,
        vis_to_orig_col,
        is_ws_marker,
        orig_char_len: orig_col,
        vis_char_len: vis_col,
        leading_indent_cols,
    }
}

/// Split a visual line into soft-wrapped visual segments `(vis_start_col, vis_end_col)`.
/// Prefers breaking at spaces/punctuation when possible, falling back to hard column breaks.
pub fn wrap_visual_line_segments(vis_text: &str, max_cols: usize) -> Vec<(usize, usize)> {
    let chars: Vec<char> = vis_text.chars().collect();
    let total = chars.len();
    let max_cols = max_cols.max(8);
    if total == 0 {
        return vec![(0, 0)];
    }
    if total <= max_cols {
        return vec![(0, total)];
    }

    let mut segments = Vec::new();
    let mut start = 0usize;
    while start < total {
        let remaining = total - start;
        if remaining <= max_cols {
            segments.push((start, total));
            break;
        }
        let hard_end = start + max_cols;
        // Look backwards up to 40% of line width for a clean wrap boundary.
        let min_break = start + (max_cols * 3) / 5;
        let mut break_at = None;
        for i in (min_break..hard_end).rev() {
            let ch = chars[i];
            if matches!(ch, ' ' | '·' | '→' | '-' | '/' | ',' | ';' | ':' | ')') {
                break_at = Some(i + 1);
                break;
            }
        }
        let end = break_at.unwrap_or(hard_end);
        segments.push((start, end));
        start = end;
    }
    segments
}

fn slice_chars(s: &str, start_col: usize, end_col: usize) -> &str {
    let b_start = char_to_byte(s, start_col);
    let b_end = char_to_byte(s, end_col);
    &s[b_start..b_end]
}

fn shaped_x_to_vis_col(
    window_x: f32,
    content_origin_x: f32,
    shaped: Option<&ShapedLine>,
    seg_text: &str,
    seg_vis_start: usize,
) -> usize {
    let rel = window_x - content_origin_x;
    if rel <= 0.0 || seg_text.is_empty() {
        return seg_vis_start;
    }
    if let Some(s) = shaped {
        let byte_idx = s.closest_index_for_x(px(rel));
        seg_vis_start + byte_to_char(seg_text, byte_idx)
    } else {
        seg_vis_start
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
    let start = if line_idx == sl {
        sc.min(line_chars)
    } else {
        0
    };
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

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Find whole-word occurrences of `token` in `line`, returning original char column ranges.
fn find_smart_highlight_matches(line: &str, token: &str) -> Vec<(usize, usize)> {
    if token.len() < 2 || line.is_empty() {
        return Vec::new();
    }
    let token_chars = token.chars().count();
    let line_chars: Vec<char> = line.chars().collect();
    if token_chars > line_chars.len() {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = line[search_from..].find(token) {
        let byte_start = search_from + rel;
        let byte_end = byte_start + token.len();
        let start_col = line[..byte_start].chars().count();
        let end_col = start_col + token_chars;
        let left_ok = start_col == 0 || !is_ident_char(line_chars[start_col - 1]);
        let right_ok = end_col >= line_chars.len() || !is_ident_char(line_chars[end_col]);
        if left_ok && right_ok {
            ranges.push((start_col, end_col));
        }
        search_from = byte_end;
    }
    ranges
}

/// Derive an automatic smart-highlight word from a single-line identifier selection.
fn derive_auto_smart_token<'a>(
    lines: &'a [&'a str],
    selection: Option<((usize, usize), (usize, usize))>,
) -> Option<&'a str> {
    let ((sl, sc), (el, ec)) = selection?;
    if sl != el || ec <= sc || ec - sc < 2 || ec - sc > 64 {
        return None;
    }
    let line = *lines.get(sl)?;
    let b_start = char_to_byte(line, sc);
    let b_end = char_to_byte(line, ec);
    let slice = line.get(b_start..b_end)?;
    if slice.chars().all(is_ident_char) && slice.chars().any(|c| c.is_alphabetic()) {
        Some(slice)
    } else {
        None
    }
}

/// Compute line start byte offsets matching `split_lines_cr_aware(text)`.
fn compute_line_byte_starts(text: &str) -> Vec<usize> {
    if text.is_empty() {
        return vec![0];
    }
    let bytes = text.as_bytes();
    let mut starts = vec![0usize];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            starts.push(i);
        } else if bytes[i] == b'\n' {
            i += 1;
            starts.push(i);
        } else {
            i += 1;
        }
    }
    starts
}

fn byte_offset_to_line_col(
    text: &str,
    line_starts: &[usize],
    byte_offset: usize,
) -> Option<(usize, usize)> {
    let clamped = byte_offset.min(text.len());
    let line_idx = match line_starts.binary_search(&clamped) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line_start = *line_starts.get(line_idx)?;
    if clamped < line_start || clamped > text.len() || !text.is_char_boundary(clamped) {
        return None;
    }
    let col = text[line_start..clamped].chars().count();
    Some((line_idx, col))
}

/// Find the matching `()` / `[]` / `{}` bracket pair adjacent to the cursor.
/// Uses string/comment-aware matching via `code::find_matching_bracket_aware` when within size bounds.
pub fn matching_bracket_pair_aware(
    text: &str,
    lines: &[&str],
    cursor_line: usize,
    cursor_col: usize,
    lang: Option<&str>,
) -> Option<((usize, usize), (usize, usize))> {
    if text.len() <= MAX_AWARE_BRACKET_BYTES
        && let Some(line) = lines.get(cursor_line)
    {
        let chars: Vec<char> = line.chars().collect();
        let candidates: [Option<usize>; 2] = [
            (cursor_col < chars.len()).then_some(cursor_col),
            cursor_col.checked_sub(1).filter(|&c| c < chars.len()),
        ];
        let has_bracket = candidates
            .iter()
            .flatten()
            .any(|&c| matches!(chars[c], '(' | '[' | '{' | ')' | ']' | '}'));
        if has_bracket {
            let line_starts = compute_line_byte_starts(text);
            if let Some(&line_byte_start) = line_starts.get(cursor_line) {
                let lang_name = lang.unwrap_or("plain");
                for col in candidates.into_iter().flatten() {
                    if !matches!(chars[col], '(' | '[' | '{' | ')' | ']' | '}') {
                        continue;
                    }
                    let byte_off = line_byte_start + char_to_byte(line, col);
                    if let Some(matched_byte) =
                        find_matching_bracket_aware(text, byte_off, lang_name)
                        && let Some(matched_pos) =
                            byte_offset_to_line_col(text, &line_starts, matched_byte)
                    {
                        return Some(((cursor_line, col), matched_pos));
                    }
                }
            }
        }
        return None;
    }

    matching_bracket_pair_fallback(lines, cursor_line, cursor_col)
}

/// Bounded fallback bracket scanner for very large files (> 512 KB).
fn matching_bracket_pair_fallback(
    lines: &[&str],
    cursor_line: usize,
    cursor_col: usize,
) -> Option<((usize, usize), (usize, usize))> {
    let line = *lines.get(cursor_line)?;
    let chars: Vec<char> = line.chars().collect();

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

        if let Some(match_pos) = scan_matching_bracket(lines, cursor_line, col, ch, target, forward)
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

/// Collect bracket columns for `line_idx` without dropping cross-line same-column matches.
pub fn bracket_cols_for_line(
    bracket_pair: Option<((usize, usize), (usize, usize))>,
    line_idx: usize,
) -> Vec<usize> {
    let mut cols = Vec::new();
    if let Some(((bl1, bc1), (bl2, bc2))) = bracket_pair {
        if bl1 == line_idx {
            cols.push(bc1);
        }
        if bl2 == line_idx && !(bl1 == bl2 && bc1 == bc2) {
            cols.push(bc2);
        }
    }
    cols
}

struct StyledSpan {
    text: String,
    color: gpui::Rgba,
    bg: Option<gpui::Rgba>,
}

fn char_in_ranges(col: usize, ranges: &[(usize, usize)]) -> bool {
    ranges.iter().any(|&(s, e)| col >= s && col < e)
}

/// Map original char-column ranges `(s, e)` to visual char-column ranges using `VisualLine`.
fn map_ranges_to_visual(vis: &VisualLine, ranges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    ranges
        .iter()
        .filter_map(|&(s, e)| {
            let vs = vis.orig_to_vis(s);
            let ve = vis.orig_to_vis(e);
            (ve > vs).then_some((vs, ve))
        })
        .collect()
}

/// Expand per-original-line syntax token spans into per-visual-character foreground colors.
fn build_visual_char_colors(
    line_text: &str,
    token_spans: &[TokenSpan],
    vis: &VisualLine,
    theme: &Theme,
) -> Vec<gpui::Rgba> {
    let mut orig_colors = vec![theme.text_primary; vis.orig_char_len];
    if !token_spans.is_empty() {
        let mut orig_col = 0usize;
        for span in token_spans {
            let color = token_color(span.kind, theme);
            let slice = &line_text[span.start.min(line_text.len())..span.end.min(line_text.len())];
            for _ in slice.chars() {
                if orig_col < orig_colors.len() {
                    orig_colors[orig_col] = color;
                }
                orig_col += 1;
            }
        }
    }

    let mut vis_colors = Vec::with_capacity(vis.vis_char_len);
    for orig_col in 0..vis.orig_char_len {
        let vs = vis.orig_to_vis_col[orig_col];
        let ve = vis.orig_to_vis_col[orig_col + 1];
        let color = orig_colors[orig_col];
        for v in vs..ve {
            let c = if vis.is_ws_marker.get(v).copied().unwrap_or(false) {
                theme.text_muted
            } else {
                color
            };
            vis_colors.push(c);
        }
    }
    vis_colors
}

/// Produce styled spans for a single visual segment `[seg_start..seg_end]` of a `VisualLine`,
/// layering active search, search matches, smart-word highlights, selections, and bracket matches.
#[allow(clippy::too_many_arguments)]
fn build_segment_styled_spans(
    vis: &VisualLine,
    vis_colors: &[gpui::Rgba],
    seg_start: usize,
    seg_end: usize,
    vis_sel_ranges: &[(usize, usize)],
    vis_search_matches: &[(usize, usize)],
    vis_active_search: Option<(usize, usize)>,
    vis_smart_matches: &[(usize, usize)],
    vis_bracket_ranges: &[(usize, usize)],
    theme: &Theme,
) -> Vec<StyledSpan> {
    if seg_start >= seg_end {
        return Vec::new();
    }

    let is_hc = theme.kind == ThemeKind::HighContrast;
    let is_dark = theme.kind.is_dark();

    let search_bg = if is_hc {
        rgba(0xffff0055)
    } else {
        rgba(0xe5b56744)
    };
    let active_search_bg = if is_hc {
        rgba(0xff9900aa)
    } else {
        rgba(0xf59e0b99)
    };
    let smart_bg = if is_hc {
        rgba(0x00ff6644)
    } else if is_dark {
        rgba(0x69a7f826)
    } else {
        rgba(0x0969da1e)
    };
    let bracket_bg = if is_hc {
        rgba(0x00ffff55)
    } else if is_dark {
        rgba(0x69a7f838)
    } else {
        rgba(0x0969da28)
    };

    let seg_slice = slice_chars(&vis.text, seg_start, seg_end);
    let mut spans: Vec<StyledSpan> = Vec::new();
    let mut cur_buf = String::new();
    let mut cur_fg = theme.text_primary;
    let mut cur_bg: Option<gpui::Rgba> = None;
    let mut first = true;

    for (offset, ch) in seg_slice.chars().enumerate() {
        let vcol = seg_start + offset;
        let fg = vis_colors.get(vcol).copied().unwrap_or(theme.text_primary);
        let is_active_search = vis_active_search.is_some_and(|(s, e)| vcol >= s && vcol < e);
        let is_search = is_active_search || char_in_ranges(vcol, vis_search_matches);
        let is_sel = char_in_ranges(vcol, vis_sel_ranges);
        let is_bracket = char_in_ranges(vcol, vis_bracket_ranges);
        let is_smart = char_in_ranges(vcol, vis_smart_matches);

        let bg = if is_active_search {
            Some(active_search_bg)
        } else if is_search {
            Some(search_bg)
        } else if is_sel {
            Some(theme.bg_selection)
        } else if is_bracket {
            Some(bracket_bg)
        } else if is_smart {
            Some(smart_bg)
        } else {
            None
        };

        if first {
            cur_fg = fg;
            cur_bg = bg;
            cur_buf.push(ch);
            first = false;
        } else if fg == cur_fg && bg == cur_bg {
            cur_buf.push(ch);
        } else {
            spans.push(StyledSpan {
                text: std::mem::take(&mut cur_buf),
                color: cur_fg,
                bg: cur_bg,
            });
            cur_fg = fg;
            cur_bg = bg;
            cur_buf.push(ch);
        }
    }

    if !cur_buf.is_empty() {
        spans.push(StyledSpan {
            text: cur_buf,
            color: cur_fg,
            bg: cur_bg,
        });
    }

    spans
}

/// Index pre-computed `SearchMatch` entries by 0-based line number for O(1) lookup per visible line.
/// Each entry is `(start_orig_col, end_orig_col, is_active)`.
fn index_search_matches_by_line(
    text: &str,
    lines: &[&str],
    matches: &[SearchMatch],
    active_index: Option<usize>,
) -> HashMap<usize, Vec<(usize, usize, bool)>> {
    let mut map: HashMap<usize, Vec<(usize, usize, bool)>> = HashMap::new();
    if matches.is_empty() {
        return map;
    }

    let line_starts = compute_line_byte_starts(text);
    for (idx, m) in matches.iter().enumerate() {
        let is_active = active_index == Some(idx);
        let start_line = m.line.saturating_sub(1);
        let Some(&line_byte_start) = line_starts.get(start_line) else {
            continue;
        };
        let Some(line_str) = lines.get(start_line) else {
            continue;
        };
        let line_byte_end = line_byte_start + line_str.len();

        // Single-line match (common fast path)
        if m.byte_end <= line_byte_end {
            let start_col = m.col.saturating_sub(1);
            let rel_end = m
                .byte_end
                .saturating_sub(line_byte_start)
                .min(line_str.len());
            let end_col = byte_to_char(line_str, rel_end).max(start_col);
            if end_col > start_col {
                map.entry(start_line)
                    .or_default()
                    .push((start_col, end_col, is_active));
            }
        } else {
            // Multi-line regex match: project onto each spanned line.
            let end_pos = byte_offset_to_line_col(text, &line_starts, m.byte_end)
                .unwrap_or((lines.len().saturating_sub(1), 0));
            let end_line = end_pos.0.min(lines.len().saturating_sub(1));
            for (l, line_str) in lines.iter().enumerate().take(end_line + 1).skip(start_line) {
                let l_chars = line_str.chars().count();
                let sc = if l == start_line {
                    m.col.saturating_sub(1).min(l_chars)
                } else {
                    0
                };
                let ec = if l == end_line {
                    end_pos.1.min(l_chars)
                } else {
                    l_chars
                };
                if ec > sc {
                    map.entry(l).or_default().push((sc, ec, is_active));
                }
            }
        }
    }
    map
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

/// Backwards-compatible text editor entry point used by `viewers/mod.rs`.
/// Delegates to [`render_text_editor_ex`] so all core improvements apply automatically.
pub fn render_text_editor_with_options(
    doc: &Document,
    theme: &Theme,
    window: &Window,
    is_focused: bool,
    scroll_offset: usize,
    options: EditorOptions,
    cb: TextEditorCallbacks,
) -> AnyElement {
    render_text_editor_ex(
        doc,
        theme,
        window,
        is_focused,
        scroll_offset,
        EditorOptionsEx::from(options),
        TextEditorCallbacksEx::from(cb),
    )
}

/// Full-featured Phase 0–3 text editor with real painted bounds hit-testing, soft word wrap,
/// tab-stop visual mapping, stateful multi-line syntax highlighting, code folding, bookmarks,
/// whitespace/indent guides, unified search + smart word highlights, and proportional scrollbar.
pub fn render_text_editor_ex(
    doc: &Document,
    theme: &Theme,
    window: &Window,
    is_focused: bool,
    scroll_offset: usize,
    options: EditorOptionsEx<'_>,
    cb_ex: TextEditorCallbacksEx,
) -> AnyElement {
    let font_size = options.font_size.clamp(8.0, 48.0);
    let line_height_mult = options.line_height_multiplier.clamp(1.1, 2.5);
    let tab_size = options.tab_size.clamp(1, 16);
    let line_height = (font_size * line_height_mult).round().max(font_size + 4.0);
    let caret_h = (font_size + 3.0).min(line_height);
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
    let gutter_digits = format!("{total_lines}").len().max(3);
    let line_num_px = (gutter_digits as f32 * char_w + 10.0).max(34.0);
    let gutter_total_px = BOOKMARK_COL_WIDTH + line_num_px + FOLD_COL_WIDTH;
    let fallback_content_origin_x = ROW_PAD_LEFT + gutter_total_px + ROW_GAP;
    let lang = token_lang(&doc.kind);
    let selection = doc.selection_range();

    let bracket_pair =
        matching_bracket_pair_aware(&doc.text, &lines, doc.cursor_line, doc.cursor_col, lang);

    // Compute fold ranges (0-based inclusive) when document size is reasonable.
    let fold_ranges: HashMap<usize, usize> = if total_lines <= MAX_FOLD_COMPUTE_LINES {
        let mut map = HashMap::new();
        for (fs, fe) in compute_fold_ranges(&lines, lang.unwrap_or("plain")) {
            map.entry(fs)
                .and_modify(|existing: &mut usize| *existing = (*existing).max(fe))
                .or_insert(fe);
        }
        map
    } else {
        HashMap::new()
    };

    // Build set of hidden lines inside folded ranges.
    let mut hidden_lines: HashSet<usize> = HashSet::new();
    for (&fold_start, &fold_end) in &fold_ranges {
        if doc.folded_lines.contains(&fold_start) {
            for hidden in (fold_start + 1)..=fold_end.min(total_lines.saturating_sub(1)) {
                hidden_lines.insert(hidden);
            }
        }
    }

    // Pre-index external search matches if supplied by caller.
    let external_search_map = options.search_matches.map(|matches| {
        index_search_matches_by_line(&doc.text, &lines, matches, options.active_match_index)
    });

    // Smart highlight token (explicit override or auto-derived from single-word selection).
    let smart_token: Option<&str> = match options.smart_highlight_token {
        Some("") => None,
        Some(tok) => Some(tok),
        None => derive_auto_smart_token(&lines, selection),
    };

    // Compute soft-wrap column budget when word wrap is enabled.
    let viewport_w = options
        .viewport_width_override
        .unwrap_or_else(|| f32::from(window.viewport_size().width));
    let avail_text_w =
        (viewport_w - gutter_total_px - ROW_PAD_LEFT - ROW_GAP - SCROLLBAR_WIDTH - 24.0).max(120.0);
    let wrap_max_cols = ((avail_text_w / char_w).floor() as usize).max(16);

    // Advance stateful lexer up to `start` line so multi-line comments/strings highlight accurately.
    let mut lexer_state = LexerState::Normal;
    if let Some(lang_name) = lang
        && start > 0
    {
        let scan_from = if doc.text.len() > 1_000_000 {
            start.saturating_sub(MAX_LEXER_BACKSCAN_LINES)
        } else {
            0
        };
        for &prev_line in &lines[scan_from..start] {
            let (_, next_state) = tokenize_line_stateful(prev_line, lang_name, lexer_state);
            lexer_state = next_state;
        }
    }

    let cb = cb_ex.base;
    let on_toggle_bookmark = cb_ex.on_toggle_bookmark;
    let on_toggle_fold = cb_ex.on_toggle_fold;
    let on_scroll_to_line = cb_ex.on_scroll_to_line;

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

    let mut emitted_rows = 0usize;
    let mut last_rendered_line = start;

    for (idx, &line_text) in lines.iter().enumerate().skip(start) {
        // Always advance lexer state even across folded interior lines!
        let token_spans: Vec<TokenSpan> = if let Some(lang_name) = lang {
            let (spans, next_state) = tokenize_line_stateful(line_text, lang_name, lexer_state);
            lexer_state = next_state;
            spans
        } else {
            Vec::new()
        };

        if hidden_lines.contains(&idx) {
            continue;
        }
        if emitted_rows >= MAX_VISIBLE_LINES {
            break;
        }
        emitted_rows += 1;
        last_rendered_line = idx;

        let vis = expand_visual_line(line_text, tab_size, options.show_whitespace);
        let line_chars = vis.orig_char_len;
        let is_active = idx == doc.cursor_line;
        let is_bookmarked = doc.bookmarks.contains(&idx);
        let fold_end_opt = fold_ranges.get(&idx).copied();
        let is_folded = fold_end_opt.is_some() && doc.folded_lines.contains(&idx);
        let folded_hidden_count = fold_end_opt
            .filter(|_| is_folded)
            .map(|fe| fe.saturating_sub(idx))
            .unwrap_or(0);
        let show_caret = is_active && is_focused && !doc.read_only;
        let show_extra_carets = is_focused && !doc.read_only;
        let line_no = format!("{:>width$}", idx + 1, width = gutter_digits);

        // Selection ranges in original columns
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

        // Unified search matches (external pre-computed OR fallback substring search)
        let (search_ranges, active_search_range) = if let Some(ref ext_map) = external_search_map {
            let mut all = Vec::new();
            let mut active = None;
            if let Some(entries) = ext_map.get(&idx) {
                for &(s, e, is_act) in entries {
                    all.push((s, e));
                    if is_act {
                        active = Some((s, e));
                    }
                }
            }
            (all, active)
        } else {
            let all = find_search_matches(line_text, &doc.search_query, doc.search_case_sensitive);
            let active = if is_active {
                all.iter()
                    .copied()
                    .find(|&(s, e)| doc.cursor_col >= s && doc.cursor_col <= e)
            } else {
                None
            };
            (all, active)
        };

        let smart_ranges = smart_token
            .map(|tok| find_smart_highlight_matches(line_text, tok))
            .unwrap_or_default();

        let bracket_cols = bracket_cols_for_line(bracket_pair, idx);
        let bracket_ranges: Vec<(usize, usize)> = bracket_cols
            .iter()
            .map(|&c| (c, (c + 1).min(line_chars)))
            .collect();

        // Map all highlight ranges from original char cols -> visual char cols
        let vis_sel_ranges = map_ranges_to_visual(&vis, &sel_ranges);
        let vis_search_ranges = map_ranges_to_visual(&vis, &search_ranges);
        let vis_active_search = active_search_range.and_then(|(s, e)| {
            let vs = vis.orig_to_vis(s);
            let ve = vis.orig_to_vis(e);
            (ve > vs).then_some((vs, ve))
        });
        let vis_smart_ranges = map_ranges_to_visual(&vis, &smart_ranges);
        let vis_bracket_ranges = map_ranges_to_visual(&vis, &bracket_ranges);

        let vis_colors = build_visual_char_colors(line_text, &token_spans, &vis, theme);

        // Compute visual segments (1 segment when wrap is off; 1..N segments when wrap is on)
        let segments: Vec<(usize, usize)> = if options.word_wrap {
            wrap_visual_line_segments(&vis.text, wrap_max_cols)
        } else {
            vec![(0, vis.vis_char_len)]
        };

        // Shape each segment for pixel-exact caret X and mouse hit-testing
        let shaped_segments: Vec<(usize, usize, String, Option<ShapedLine>)> = segments
            .iter()
            .map(|&(seg_s, seg_e)| {
                let seg_str = slice_chars(&vis.text, seg_s, seg_e).to_string();
                let shaped = if seg_str.is_empty() {
                    None
                } else {
                    Some(shape_editor_line(
                        &seg_str,
                        &editor_font,
                        font_size,
                        theme,
                        window,
                    ))
                };
                (seg_s, seg_e, seg_str, shaped)
            })
            .collect();

        // Capture real painted Bounds<Pixels> of `line_content` during GPUI prepaint.
        let captured_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let bounds_for_canvas = captured_bounds.clone();
        let bounds_probe = canvas(
            move |bounds, _window, _cx| {
                bounds_for_canvas.set(Some(bounds));
            },
            |_bounds, (), _window, _cx| {},
        )
        .absolute()
        .inset_0();

        // Build stacked visual segment rows (fixes vertical clipping under word wrap!)
        let mut segments_col = div().flex().flex_col().w_full();

        for (seg_idx, (seg_s, seg_e, seg_str, seg_shaped)) in shaped_segments.iter().enumerate() {
            let is_last_seg = seg_idx + 1 == shaped_segments.len();
            let spans = build_segment_styled_spans(
                &vis,
                &vis_colors,
                *seg_s,
                *seg_e,
                &vis_sel_ranges,
                &vis_search_ranges,
                vis_active_search,
                &vis_smart_ranges,
                &vis_bracket_ranges,
                theme,
            );

            let mut seg_row = div()
                .relative()
                .h(px(line_height))
                .flex()
                .flex_row()
                .items_center()
                .when(options.word_wrap, |el| el.w_full())
                .when(!options.word_wrap, |el| el.whitespace_nowrap());

            // Indent guides on the first visual segment (at each tab_size stop within leading indent)
            if options.show_indent_guides && seg_idx == 0 && vis.leading_indent_cols >= tab_size {
                let mut guide_col = tab_size;
                while guide_col <= vis.leading_indent_cols {
                    if guide_col <= *seg_e {
                        let gx = match seg_shaped {
                            Some(s) => f32::from(s.x_for_index(char_to_byte(
                                seg_str,
                                guide_col.saturating_sub(*seg_s),
                            ))),
                            None => guide_col as f32 * char_w,
                        };
                        seg_row = seg_row.child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(gx))
                                .w(px(1.0))
                                .h(px(line_height))
                                .bg(theme.border_subtle),
                        );
                    }
                    guide_col += tab_size;
                }
            }

            if seg_str.is_empty() || spans.is_empty() {
                seg_row = seg_row.child(" ");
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
                seg_row = seg_row
                    .child(StyledText::new(SharedString::from(seg_str.clone())).with_runs(runs));
            }

            // Show clickable `… N lines` fold summary pill at end of folded header line
            if is_folded && is_last_seg && folded_hidden_count > 0 {
                let on_unfold = on_toggle_fold.clone();
                let fold_label = if folded_hidden_count == 1 {
                    "… 1 line".to_string()
                } else {
                    format!("… {folded_hidden_count} lines")
                };
                seg_row = seg_row.child(
                    div()
                        .id(SharedString::from(format!("ed-fold-pill-{idx}")))
                        .ml(px(8.0))
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.text_accent)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                            cx.stop_propagation();
                            if let Some(ref handler) = on_unfold {
                                handler(idx, window, cx);
                            }
                        })
                        .child(SharedString::from(fold_label)),
                );
            }

            // Trailing newline selection marker on last segment
            if is_last_seg {
                for &s_col in &trailing_markers {
                    let vis_col = vis.orig_to_vis(s_col);
                    if vis_col >= *seg_s && vis_col <= *seg_e {
                        let marker_x = match seg_shaped {
                            Some(s) => {
                                f32::from(s.x_for_index(char_to_byte(seg_str, vis_col - *seg_s)))
                            }
                            None => 0.0,
                        };
                        seg_row = seg_row.child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(marker_x))
                                .w(px(6.0))
                                .h(px(line_height))
                                .bg(theme.bg_selection),
                        );
                    }
                }
            }

            // Helper to check if a visual column belongs to this segment
            let col_in_seg = |vis_col: usize| -> bool {
                if is_last_seg {
                    vis_col >= *seg_s && vis_col <= *seg_e
                } else {
                    vis_col >= *seg_s && vis_col < *seg_e
                }
            };

            // Primary caret
            if show_caret {
                let caret_vis = vis.orig_to_vis(doc.cursor_col.min(line_chars));
                if col_in_seg(caret_vis) {
                    let caret_x = match seg_shaped {
                        Some(s) => {
                            f32::from(s.x_for_index(char_to_byte(seg_str, caret_vis - *seg_s)))
                        }
                        None => 0.0,
                    };
                    seg_row = seg_row.child(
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

            // Extra carets
            if show_extra_carets {
                for &(el_line, el_col) in &doc.extra_cursors {
                    if el_line == idx {
                        let caret_vis = vis.orig_to_vis(el_col.min(line_chars));
                        if col_in_seg(caret_vis) {
                            let caret_x = match seg_shaped {
                                Some(s) => f32::from(
                                    s.x_for_index(char_to_byte(seg_str, caret_vis - *seg_s)),
                                ),
                                None => 0.0,
                            };
                            seg_row = seg_row.child(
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
            }

            segments_col = segments_col.child(seg_row);
        }

        let line_content = div()
            .relative()
            .flex_1()
            .when(options.word_wrap, |el| el.min_w_0())
            .when(!options.word_wrap, |el| el.whitespace_nowrap())
            .child(bounds_probe)
            .child(segments_col);

        // Shared hit-test data for mouse down and mouse move
        let hit_segments = Rc::new(shaped_segments);
        let vis_to_orig = Rc::new(vis.vis_to_orig_col);
        let origin_x_override = options.content_origin_x_override;
        let bounds_for_down = captured_bounds.clone();
        let bounds_for_move = captured_bounds;
        let segs_for_down = hit_segments.clone();
        let segs_for_move = hit_segments;
        let v2o_for_down = vis_to_orig.clone();
        let v2o_for_move = vis_to_orig;

        let resolve_hit_col = move |ev_x: f32,
                                    ev_y: f32,
                                    bounds_cell: &Cell<Option<Bounds<Pixels>>>,
                                    segs: &[(usize, usize, String, Option<ShapedLine>)],
                                    v2o: &[usize]|
              -> usize {
            let painted = bounds_cell.get();
            let origin_x = origin_x_override
                .or_else(|| painted.map(|b| f32::from(b.origin.x)))
                .unwrap_or(fallback_content_origin_x);
            let seg_idx = if segs.len() <= 1 {
                0
            } else if let Some(b) = painted {
                let rel_y = (ev_y - f32::from(b.origin.y)).max(0.0);
                ((rel_y / line_height).floor() as usize).min(segs.len() - 1)
            } else {
                0
            };
            let (seg_s, _seg_e, seg_str, seg_shaped) = &segs[seg_idx];
            let vis_col = shaped_x_to_vis_col(ev_x, origin_x, seg_shaped.as_ref(), seg_str, *seg_s);
            v2o.get(vis_col)
                .copied()
                .or_else(|| v2o.last().copied())
                .unwrap_or(0)
        };

        let on_down = cb.on_mouse_down.clone();
        let on_move = cb.on_mouse_move.clone();
        let on_up = cb.on_mouse_up.clone();
        let on_alt_click = cb.on_alt_click.clone();
        let on_col_drag = cb.on_column_drag.clone();
        let on_bm_click = on_toggle_bookmark.clone();
        let on_fold_click = on_toggle_fold.clone();

        let total_row_height = line_height * (segments.len().max(1) as f32);

        // Gutter: [Bookmark Dot] [Line Number] [Fold Chevron]
        let bookmark_cell = div()
            .id(SharedString::from(format!("ed-bm-{idx}")))
            .w(px(BOOKMARK_COL_WIDTH))
            .h(px(line_height))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                cx.stop_propagation();
                if let Some(ref handler) = on_bm_click {
                    handler(idx, window, cx);
                }
            })
            .when(is_bookmarked, |el| {
                el.child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(theme.accent))
            });

        let line_num_cell = div()
            .w(px(line_num_px))
            .h(px(line_height))
            .flex()
            .items_center()
            .justify_end()
            .pr(px(4.0))
            .flex_shrink_0()
            .text_xs()
            .text_color(if is_active {
                theme.text_primary
            } else if is_bookmarked {
                theme.text_accent
            } else {
                theme.text_muted
            })
            .child(SharedString::from(line_no));

        let fold_cell = if fold_end_opt.is_some() {
            div()
                .id(SharedString::from(format!("ed-fold-{idx}")))
                .w(px(FOLD_COL_WIDTH))
                .h(px(line_height))
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .text_xs()
                .text_color(if is_folded {
                    theme.text_accent
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                    cx.stop_propagation();
                    if let Some(ref handler) = on_fold_click {
                        handler(idx, window, cx);
                    }
                })
                .child(if is_folded { "▸" } else { "▾" })
                .into_any_element()
        } else {
            div()
                .w(px(FOLD_COL_WIDTH))
                .h(px(line_height))
                .flex_shrink_0()
                .into_any_element()
        };

        let gutter = div()
            .flex()
            .flex_row()
            .items_start()
            .flex_shrink_0()
            .w(px(gutter_total_px))
            .h(px(total_row_height))
            .child(bookmark_cell)
            .child(line_num_cell)
            .child(fold_cell);

        rows = rows.child(
            div()
                .id(SharedString::from(format!("ed-line-{idx}")))
                .flex()
                .flex_row()
                .items_start()
                .min_h(px(total_row_height))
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
                    let col = resolve_hit_col(
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        &bounds_for_down,
                        &segs_for_down,
                        &v2o_for_down,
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
                        let col = resolve_hit_col(
                            f32::from(ev.position.x),
                            f32::from(ev.position.y),
                            &bounds_for_move,
                            &segs_for_move,
                            &v2o_for_move,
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
                .child(gutter)
                .child(line_content),
        );
    }

    if last_rendered_line + 1 < total_lines {
        rows = rows.child(
            div()
                .px(px(12.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "… showing lines {}–{} of {} (Scroll or PgUp/PgDn)",
                    start + 1,
                    last_rendered_line + 1,
                    total_lines
                ))),
        );
    }

    // Build proportional virtual scrollbar track + thumb on the right edge.
    let viewport_h = f32::from(window.viewport_size().height).max(200.0);
    let visible_lines_est = ((viewport_h - 110.0).max(120.0) / line_height)
        .floor()
        .max(1.0);
    let total_f = (total_lines.max(1)) as f32;
    let thumb_frac = (visible_lines_est / total_f).clamp(0.05, 1.0);
    let max_scroll = total_lines.saturating_sub(1);
    let scroll_frac = if max_scroll == 0 {
        0.0
    } else {
        (start as f32 / max_scroll as f32).clamp(0.0, 1.0)
    };
    let track_h_est = (viewport_h - 110.0).max(120.0);
    let thumb_h = (track_h_est * thumb_frac).clamp(24.0, track_h_est);
    let thumb_top = ((track_h_est - thumb_h) * scroll_frac).max(0.0);

    let track_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let tb_for_canvas = track_bounds.clone();
    let track_probe = canvas(
        move |bounds, _window, _cx| {
            tb_for_canvas.set(Some(bounds));
        },
        |_bounds, (), _window, _cx| {},
    )
    .absolute()
    .inset_0();

    let tb_for_down = track_bounds.clone();
    let tb_for_drag = track_bounds;
    let on_jump_down = on_scroll_to_line.clone();
    let on_jump_drag = on_scroll_to_line;
    let on_wheel_down = cb.on_scroll_wheel.clone();
    let on_wheel_drag = cb.on_scroll_wheel.clone();

    let jump_to_y = move |ev_y: f32,
                          bounds_cell: &Cell<Option<Bounds<Pixels>>>,
                          jump_cb: &Option<EditorLineActionFn>,
                          wheel_cb: &EditorScrollWheelFn,
                          window: &mut Window,
                          cx: &mut gpui::App| {
        if max_scroll == 0 {
            return;
        }
        let ratio = if let Some(b) = bounds_cell.get() {
            let h = f32::from(b.size.height).max(1.0);
            ((ev_y - f32::from(b.origin.y)) / h).clamp(0.0, 1.0)
        } else {
            ((ev_y - 80.0) / track_h_est).clamp(0.0, 1.0)
        };
        let target_line = (ratio * max_scroll as f32).round() as usize;
        if let Some(handler) = jump_cb {
            handler(target_line, window, cx);
        } else {
            let delta = target_line as isize - start as isize;
            if delta != 0 {
                wheel_cb(delta, window, cx);
            }
        }
    };

    let scrollbar = div()
        .id("text-editor-scrollbar")
        .relative()
        .w(px(SCROLLBAR_WIDTH))
        .h_full()
        .flex_shrink_0()
        .bg(theme.bg_gutter)
        .border_l_1()
        .border_color(theme.border_subtle)
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            cx.stop_propagation();
            jump_to_y(
                f32::from(ev.position.y),
                &tb_for_down,
                &on_jump_down,
                &on_wheel_down,
                window,
                cx,
            );
        })
        .on_mouse_move(move |ev, window, cx| {
            if ev.pressed_button == Some(MouseButton::Left) {
                jump_to_y(
                    f32::from(ev.position.y),
                    &tb_for_drag,
                    &on_jump_drag,
                    &on_wheel_drag,
                    window,
                    cx,
                );
            }
        })
        .child(track_probe)
        .when(total_lines > 1, |el| {
            el.child(
                div()
                    .absolute()
                    .left(px(2.0))
                    .right(px(2.0))
                    .top(px(thumb_top))
                    .h(px(thumb_h))
                    .rounded(px(4.0))
                    .bg(theme.border)
                    .hover(|s| s.bg(theme.text_muted)),
            )
        });

    let on_up_bg = cb.on_mouse_up;
    let on_scroll = cb.on_scroll_wheel;
    let on_ctx = cb.on_context_menu;

    let scroll_area = div()
        .id("text-editor-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .when(!options.word_wrap, |el| el.overflow_x_scroll())
        .bg(theme.bg_surface)
        .on_mouse_up(MouseButton::Left, move |_ev, window, cx| {
            on_up_bg(window, cx);
        })
        .when_some(on_ctx, |el, handler| {
            el.on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                handler(
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    window,
                    cx,
                );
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
        .child(rows);

    div()
        .flex()
        .flex_row()
        .size_full()
        .bg(theme.bg_surface)
        .child(scroll_area)
        .child(scrollbar)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_expansion_and_bidirectional_column_mapping() {
        let vis = expand_visual_line("\tab\tc", 4, false);
        assert_eq!(vis.text, "    ab  c");
        assert_eq!(vis.orig_char_len, 5);
        assert_eq!(vis.vis_char_len, 9);
        assert_eq!(vis.leading_indent_cols, 4);
        assert_eq!(vis.orig_to_vis(0), 0); // \t starts at 0
        assert_eq!(vis.orig_to_vis(1), 4); // 'a' at 4
        assert_eq!(vis.orig_to_vis(2), 5); // 'b' at 5
        assert_eq!(vis.orig_to_vis(3), 6); // second \t at 6 (width 2 -> col 8)
        assert_eq!(vis.orig_to_vis(4), 8); // 'c' at 8
        assert_eq!(vis.orig_to_vis(5), 9); // end
        assert_eq!(vis.vis_to_orig(0), 0);
        assert_eq!(vis.vis_to_orig(1), 0);
        assert_eq!(vis.vis_to_orig(2), 1); // right half of tab snaps to after tab
        assert_eq!(vis.vis_to_orig(4), 1);
        assert_eq!(vis.vis_to_orig(8), 4);
        assert_eq!(vis.vis_to_orig(9), 5);

        let vis_ws = expand_visual_line("\t a", 4, true);
        assert_eq!(vis_ws.text, "→   ·a");
        assert_eq!(vis_ws.leading_indent_cols, 5);
        assert!(vis_ws.is_ws_marker[0]);
        assert!(vis_ws.is_ws_marker[4]);
        assert!(!vis_ws.is_ws_marker[5]);
    }

    #[test]
    fn cross_line_same_column_bracket_is_highlighted() {
        let pair = Some(((2, 0), (8, 0)));
        assert_eq!(bracket_cols_for_line(pair, 2), vec![0]);
        assert_eq!(bracket_cols_for_line(pair, 8), vec![0]);

        let same_line = Some(((3, 1), (3, 9)));
        assert_eq!(bracket_cols_for_line(same_line, 3), vec![1, 9]);
    }

    #[test]
    fn aware_bracket_matcher_ignores_strings_and_comments() {
        let src = "fn main() {\n    let s = \"}\"; // }\n}\n";
        let lines = split_lines_cr_aware(src);
        let pair = matching_bracket_pair_aware(src, &lines, 0, 10, Some("rust"));
        assert_eq!(pair, Some(((0, 10), (2, 0))));
    }

    #[test]
    fn soft_word_wrap_produces_non_overlapping_full_coverage_segments() {
        let text = "hello world this is a fairly long line that needs wrapping cleanly";
        let segs = wrap_visual_line_segments(text, 20);
        assert!(segs.len() >= 3);
        let mut rebuilt = String::new();
        let mut expected_start = 0;
        for (s, e) in segs {
            assert_eq!(s, expected_start);
            assert!(e > s);
            assert!(e - s <= 20);
            rebuilt.push_str(slice_chars(text, s, e));
            expected_start = e;
        }
        assert_eq!(rebuilt, text);
    }
}
