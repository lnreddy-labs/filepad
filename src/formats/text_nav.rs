//! Unicode-safe text navigation, selection helpers, and line/encoding text transforms.

use std::cmp::Ordering;

use crate::document::split_lines_cr_aware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Whitespace,
    Word,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch.is_whitespace() {
        CharClass::Whitespace
    } else if ch.is_alphanumeric() || ch == '_' {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

/// Returns `(start_char_col, end_char_col)` for the word/token at `col_chars`.
/// Safe on empty lines and out-of-range column indices.
pub fn word_bounds_at(line: &str, col_chars: usize) -> (usize, usize) {
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return (0, 0);
    }

    let idx = col_chars.min(chars.len());
    let anchor = if idx == chars.len()
        || (char_class(chars[idx]) == CharClass::Whitespace
            && idx > 0
            && char_class(chars[idx - 1]) == CharClass::Word)
    {
        idx - 1
    } else {
        idx
    };

    let target = char_class(chars[anchor]);
    let mut start = anchor;
    while start > 0 && char_class(chars[start - 1]) == target {
        start -= 1;
    }
    let mut end = anchor + 1;
    while end < chars.len() && char_class(chars[end]) == target {
        end += 1;
    }

    (start, end)
}

/// Returns the previous word boundary column (in characters) for `Ctrl+Left`.
/// Safe on empty lines and out-of-range column indices.
pub fn prev_word_col(line: &str, col_chars: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let mut i = col_chars.min(chars.len());
    if i == 0 {
        return 0;
    }

    while i > 0 && char_class(chars[i - 1]) == CharClass::Whitespace {
        i -= 1;
    }
    if i == 0 {
        return 0;
    }

    let target = char_class(chars[i - 1]);
    while i > 0 && char_class(chars[i - 1]) == target {
        i -= 1;
    }
    i
}

/// Returns the next word boundary column (in characters) for `Ctrl+Right`.
/// Safe on empty lines and out-of-range column indices.
pub fn next_word_col(line: &str, col_chars: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut i = col_chars.min(len);
    if i >= len {
        return len;
    }

    let target = char_class(chars[i]);
    if target != CharClass::Whitespace {
        while i < len && char_class(chars[i]) == target {
            i += 1;
        }
    }
    while i < len && char_class(chars[i]) == CharClass::Whitespace {
        i += 1;
    }
    i
}

/// Cross-line `Ctrl+Left`: moves to the previous word boundary on the current line,
/// or wraps to the end of the previous line when at column 0.
pub fn word_left_multiline(text: &str, line: usize, col: usize) -> (usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0);
    }
    let l = line.min(lines.len() - 1);
    let line_len = lines[l].chars().count();
    let c = col.min(line_len);

    if c > 0 {
        (l, prev_word_col(lines[l], c))
    } else if l > 0 {
        (l - 1, lines[l - 1].chars().count())
    } else {
        (0, 0)
    }
}

/// Cross-line `Ctrl+Right`: moves to the next word boundary on the current line,
/// or wraps to column 0 of the next line when already at the end of the line.
pub fn word_right_multiline(text: &str, line: usize, col: usize) -> (usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0);
    }
    let l = line.min(lines.len() - 1);
    let line_len = lines[l].chars().count();
    let c = col.min(line_len);

    if c < line_len {
        (l, next_word_col(lines[l], c))
    } else if l + 1 < lines.len() {
        (l + 1, 0)
    } else {
        (l, line_len)
    }
}

/// Smart `Home` column: toggles between the first non-whitespace character on `line`
/// and column 0.
pub fn smart_home_col(line: &str, current_col: usize) -> usize {
    let first_non_ws = line.chars().position(|c| !c.is_whitespace()).unwrap_or(0);
    if current_col == first_non_ws {
        0
    } else {
        first_non_ws
    }
}

/// Move cursor one character left, wrapping to the end of the previous line at column 0.
pub fn move_left_wrapping(text: &str, line: usize, col: usize) -> (usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0);
    }
    let l = line.min(lines.len() - 1);
    let line_len = lines[l].chars().count();
    let c = col.min(line_len);

    if c > 0 {
        (l, c - 1)
    } else if l > 0 {
        (l - 1, lines[l - 1].chars().count())
    } else {
        (0, 0)
    }
}

/// Move cursor one character right, wrapping to column 0 of the next line at end-of-line.
pub fn move_right_wrapping(text: &str, line: usize, col: usize) -> (usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0);
    }
    let l = line.min(lines.len() - 1);
    let line_len = lines[l].chars().count();
    let c = col.min(line_len);

    if c < line_len {
        (l, c + 1)
    } else if l + 1 < lines.len() {
        (l + 1, 0)
    } else {
        (l, line_len)
    }
}

/// Clamp a desired sticky column to a line's character length.
pub fn clamp_col_to_line(line: &str, sticky_col: usize) -> usize {
    sticky_col.min(line.chars().count())
}

/// Move cursor up one line while preserving the desired sticky column across shorter lines.
/// Returns `(new_line, new_col, sticky_col)`.
pub fn move_up_sticky(
    text: &str,
    line: usize,
    current_col: usize,
    sticky_col: Option<usize>,
) -> (usize, usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0, 0);
    }
    let l = line.min(lines.len() - 1);
    let desired = sticky_col.unwrap_or(current_col);
    if l == 0 {
        let clamped = clamp_col_to_line(lines[0], current_col);
        (0, clamped, desired)
    } else {
        let new_l = l - 1;
        let new_c = clamp_col_to_line(lines[new_l], desired);
        (new_l, new_c, desired)
    }
}

/// Move cursor down one line while preserving the desired sticky column across shorter lines.
/// Returns `(new_line, new_col, sticky_col)`.
pub fn move_down_sticky(
    text: &str,
    line: usize,
    current_col: usize,
    sticky_col: Option<usize>,
) -> (usize, usize, usize) {
    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return (0, 0, 0);
    }
    let last_l = lines.len() - 1;
    let l = line.min(last_l);
    let desired = sticky_col.unwrap_or(current_col);
    if l >= last_l {
        let clamped = clamp_col_to_line(lines[last_l], current_col);
        (last_l, clamped, desired)
    } else {
        let new_l = l + 1;
        let new_c = clamp_col_to_line(lines[new_l], desired);
        (new_l, new_c, desired)
    }
}

/// Counts selected characters across lines, handling CRLF, pure CR, LF,
/// reversed anchors, and out-of-range line/column coordinates safely.
pub fn selection_char_count(text: &str, start: (usize, usize), end: (usize, usize)) -> usize {
    if text.is_empty() || start == end {
        return 0;
    }

    let ((s_line, s_col), (e_line, e_col)) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };

    let lines = split_lines_cr_aware(text);
    if lines.is_empty() {
        return 0;
    }

    let last_idx = lines.len() - 1;
    let s_l = s_line.min(last_idx);
    let e_l = e_line.min(last_idx);

    if s_l == e_l {
        let len = lines[s_l].chars().count();
        let c0 = s_col.min(len);
        let c1 = e_col.min(len);
        return c1.saturating_sub(c0);
    }

    let first_len = lines[s_l].chars().count();
    let mut count = first_len.saturating_sub(s_col.min(first_len)) + 1;

    for line in &lines[(s_l + 1)..e_l] {
        count += line.chars().count() + 1;
    }

    let last_len = lines[e_l].chars().count();
    count += e_col.min(last_len);
    count
}

/// Options for `sort_lines_ext`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SortLinesOptions {
    pub descending: bool,
    pub case_insensitive: bool,
    pub numeric: bool,
    pub natural: bool,
    pub deduplicate: bool,
}

fn detect_eol(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else if text.contains('\r') && !text.contains('\n') {
        "\r"
    } else {
        "\n"
    }
}

fn split_lines_raw(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            lines.push(&text[start..i]);
            i += if bytes.get(i + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            start = i;
        } else if bytes[i] == b'\n' {
            lines.push(&text[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(&text[start..]);
    lines
}

fn split_lines_preserving_trailing(text: &str) -> (Vec<&str>, &'static str, bool) {
    let eol = detect_eol(text);
    if text.is_empty() {
        return (Vec::new(), eol, false);
    }
    let (body, has_trailing) = if let Some(s) = text.strip_suffix("\r\n") {
        (s, true)
    } else if let Some(s) = text.strip_suffix('\n') {
        (s, true)
    } else if let Some(s) = text.strip_suffix('\r') {
        (s, true)
    } else {
        (text, false)
    };
    (split_lines_raw(body), eol, has_trailing)
}

fn join_lines_preserving_trailing(lines: &[&str], eol: &str, has_trailing: bool) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join(eol);
    if has_trailing {
        out.push_str(eol);
    }
    out
}

/// Sort lines with support for descending, case-insensitive, numeric, natural, and deduplicating sorts.
pub fn sort_lines_ext(text: &str, opts: SortLinesOptions) -> String {
    let (mut lines, eol, has_trailing) = split_lines_preserving_trailing(text);
    if lines.is_empty() {
        return String::new();
    }

    lines.sort_by(|a, b| {
        let ord = if opts.numeric {
            compare_numeric(a, b, opts.case_insensitive)
        } else if opts.natural {
            compare_natural(a, b, opts.case_insensitive)
        } else if opts.case_insensitive {
            a.to_lowercase().cmp(&b.to_lowercase())
        } else {
            a.cmp(b)
        };
        if opts.descending { ord.reverse() } else { ord }
    });

    if opts.deduplicate {
        if opts.case_insensitive {
            lines.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        } else {
            lines.dedup();
        }
    }

    join_lines_preserving_trailing(&lines, eol, has_trailing)
}

fn parse_leading_number(s: &str) -> Option<f64> {
    let trimmed = s.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    if matches!(bytes[0], b'+' | b'-') {
        i += 1;
    }
    let mut saw_digit = false;
    let mut saw_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            saw_digit = true;
            i += 1;
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    if !saw_digit {
        return None;
    }
    trimmed[..i].parse::<f64>().ok().filter(|v| v.is_finite())
}

fn compare_numeric(a: &str, b: &str, case_insensitive: bool) -> Ordering {
    match (parse_leading_number(a), parse_leading_number(b)) {
        (Some(na), Some(nb)) => na
            .partial_cmp(&nb)
            .unwrap_or(Ordering::Equal)
            .then_with(|| {
                if case_insensitive {
                    a.to_lowercase().cmp(&b.to_lowercase())
                } else {
                    a.cmp(b)
                }
            }),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => {
            if case_insensitive {
                a.to_lowercase()
                    .cmp(&b.to_lowercase())
                    .then_with(|| a.cmp(b))
            } else {
                a.cmp(b)
            }
        }
    }
}

fn compare_natural(a: &str, b: &str, case_insensitive: bool) -> Ordering {
    let mut ia = 0usize;
    let mut ib = 0usize;
    let ba = a.as_bytes();
    let bb = b.as_bytes();

    while ia < ba.len() && ib < bb.len() {
        if ba[ia].is_ascii_digit() && bb[ib].is_ascii_digit() {
            let start_a = ia;
            while ia < ba.len() && ba[ia].is_ascii_digit() {
                ia += 1;
            }
            let start_b = ib;
            while ib < bb.len() && bb[ib].is_ascii_digit() {
                ib += 1;
            }
            let da = &a[start_a..ia];
            let db = &b[start_b..ib];
            let trimmed_a = da.trim_start_matches('0');
            let trimmed_b = db.trim_start_matches('0');
            let num_ord = trimmed_a
                .len()
                .cmp(&trimmed_b.len())
                .then_with(|| trimmed_a.cmp(trimmed_b))
                .then_with(|| da.len().cmp(&db.len()));
            if num_ord != Ordering::Equal {
                return num_ord;
            }
        } else {
            let ca = a[ia..].chars().next().unwrap();
            let cb = b[ib..].chars().next().unwrap();
            let ord = if case_insensitive {
                ca.to_lowercase().cmp(cb.to_lowercase())
            } else {
                ca.cmp(&cb)
            };
            if ord != Ordering::Equal {
                return ord;
            }
            ia += ca.len_utf8();
            ib += cb.len_utf8();
        }
    }

    ba.len().cmp(&bb.len()).then_with(|| a.cmp(b))
}

/// Remove completely empty lines (`""`), preserving whitespace-only lines.
pub fn remove_empty_lines(text: &str) -> String {
    let (lines, eol, has_trailing) = split_lines_preserving_trailing(text);
    let kept: Vec<&str> = lines.into_iter().filter(|l| !l.is_empty()).collect();
    join_lines_preserving_trailing(&kept, eol, has_trailing)
}

/// Remove lines that are empty or contain only whitespace.
pub fn remove_whitespace_lines(text: &str) -> String {
    let (lines, eol, has_trailing) = split_lines_preserving_trailing(text);
    let kept: Vec<&str> = lines.into_iter().filter(|l| !l.trim().is_empty()).collect();
    join_lines_preserving_trailing(&kept, eol, has_trailing)
}

/// Join non-empty lines with `separator` (preserving indentation on the first line and
/// trimming leading/trailing whitespace on subsequent lines).
pub fn join_lines(text: &str, separator: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let lines = split_lines_cr_aware(text);
    let mut parts = Vec::new();
    for line in lines {
        if parts.is_empty() {
            let trimmed_end = line.trim_end();
            if !trimmed_end.is_empty() {
                parts.push(trimmed_end);
            }
        } else {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
    }
    parts.join(separator)
}

/// Reverse the order of lines in `text`, preserving line endings and trailing newline.
pub fn reverse_lines(text: &str) -> String {
    let (mut lines, eol, has_trailing) = split_lines_preserving_trailing(text);
    lines.reverse();
    join_lines_preserving_trailing(&lines, eol, has_trailing)
}

/// Encode a UTF-8 string to standard RFC 4648 Base64.
pub fn base64_encode_str(input: &str) -> String {
    crate::formats::hex::format_as_base64(input.as_bytes())
}

/// Decode a standard or URL-safe Base64 string (ignoring ASCII whitespace) into a UTF-8 `String`.
pub fn base64_decode_str(input: &str) -> Result<String, String> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Ok(String::new());
    }

    let mut out = Vec::with_capacity((cleaned.len() * 3) / 4);
    let mut buf = [0u8; 4];
    let mut buf_len = 0usize;
    let mut seen_pad = false;

    for &b in &cleaned {
        if b == b'=' {
            seen_pad = true;
            continue;
        }
        if seen_pad {
            return Err("Invalid Base64: unexpected character after '=' padding".to_string());
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err(format!("Invalid Base64 character: '{}'", b as char)),
        };
        buf[buf_len] = val;
        buf_len += 1;
        if buf_len == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            buf_len = 0;
        }
    }

    match buf_len {
        0 => {}
        1 => return Err("Invalid Base64 length".to_string()),
        2 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
        }
        3 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
        }
        _ => unreachable!(),
    }

    String::from_utf8(out).map_err(|e| format!("Decoded Base64 is not valid UTF-8: {e}"))
}

/// Percent-encode a string per RFC 3986 (leaving unreserved `A-Z a-z 0-9 - _ . ~` intact).
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-decode a URL-encoded string into UTF-8.
pub fn url_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err("Incomplete percent-encoding sequence".to_string());
            }
            let h1 = hex_val(bytes[i + 1])
                .ok_or_else(|| "Invalid hex digit in percent-encoding".to_string())?;
            let h2 = hex_val(bytes[i + 2])
                .ok_or_else(|| "Invalid hex digit in percent-encoding".to_string())?;
            out.push((h1 << 4) | h2);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| format!("Decoded URL bytes are not valid UTF-8: {e}"))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Escape text as the inner contents of a JSON string literal (without surrounding quotes).
pub fn json_escape(input: &str) -> String {
    let quoted = serde_json::to_string(input).unwrap_or_else(|_| "\"\"".to_string());
    quoted
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(&quoted)
        .to_string()
}

/// Unescape JSON-escaped text (accepts either bare escaped text or a quoted JSON string literal).
pub fn json_unescape(input: &str) -> Result<String, String> {
    let wrapped = format!("\"{input}\"");
    if let Ok(decoded) = serde_json::from_str::<String>(&wrapped) {
        return Ok(decoded);
    }
    if input.starts_with('"') && input.ends_with('"') && input.len() >= 2 {
        return serde_json::from_str::<String>(input).map_err(|e| e.to_string());
    }
    serde_json::from_str::<String>(&wrapped).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_bounds_handles_empty_ascii_unicode_and_punct() {
        assert_eq!(word_bounds_at("", 0), (0, 0));
        assert_eq!(word_bounds_at("", 5), (0, 0));

        let line = "let café_id = 42;";
        assert_eq!(word_bounds_at(line, 0), (0, 3));
        assert_eq!(word_bounds_at(line, 5), (4, 11));
        assert_eq!(word_bounds_at(line, 11), (4, 11));
        assert_eq!(word_bounds_at(line, 12), (12, 13));
        assert_eq!(word_bounds_at(line, 16), (16, 17));
        assert_eq!(word_bounds_at(line, 99), (16, 17));
    }

    #[test]
    fn prev_and_next_word_col_navigate_boundaries() {
        let line = "foo_bar  baz(123)";
        assert_eq!(next_word_col(line, 0), 9);
        assert_eq!(next_word_col(line, 9), 12);
        assert_eq!(next_word_col(line, 12), 13);
        assert_eq!(next_word_col(line, 13), 16);
        assert_eq!(next_word_col(line, 16), 17);
        assert_eq!(next_word_col(line, 99), 17);

        assert_eq!(prev_word_col(line, 17), 16);
        assert_eq!(prev_word_col(line, 16), 13);
        assert_eq!(prev_word_col(line, 13), 12);
        assert_eq!(prev_word_col(line, 12), 9);
        assert_eq!(prev_word_col(line, 9), 0);
        assert_eq!(prev_word_col(line, 0), 0);

        assert_eq!(prev_word_col("", 5), 0);
        assert_eq!(next_word_col("", 5), 0);
    }

    #[test]
    fn selection_char_count_handles_crlf_cr_unicode_and_reversed() {
        assert_eq!(selection_char_count("", (0, 0), (1, 2)), 0);
        assert_eq!(selection_char_count("abc", (0, 2), (0, 2)), 0);

        let crlf = "café\r\nlatte\r\nend";
        assert_eq!(selection_char_count(crlf, (0, 1), (0, 4)), 3);
        assert_eq!(selection_char_count(crlf, (0, 4), (0, 1)), 3);
        assert_eq!(selection_char_count(crlf, (0, 2), (1, 3)), 2 + 1 + 3);
        assert_eq!(
            selection_char_count(crlf, (2, 1), (0, 2)),
            2 + 1 + 5 + 1 + 1
        );

        let pure_cr = "ab\rcde\rf";
        assert_eq!(
            selection_char_count(pure_cr, (0, 1), (2, 1)),
            1 + 1 + 3 + 1 + 1
        );

        assert_eq!(
            selection_char_count("hi\nthere", (0, 0), (99, 99)),
            2 + 1 + 5
        );
    }

    #[test]
    fn multiline_word_smart_home_wrapping_and_sticky_col_navigation() {
        let text = "hello world\n  indented\nshort\nvery long line here";
        assert_eq!(word_right_multiline(text, 0, 11), (1, 0));
        assert_eq!(word_left_multiline(text, 1, 0), (0, 11));
        assert_eq!(word_left_multiline(text, 0, 0), (0, 0));

        assert_eq!(smart_home_col("    let x = 1;", 8), 4);
        assert_eq!(smart_home_col("    let x = 1;", 4), 0);
        assert_eq!(smart_home_col("    let x = 1;", 0), 4);
        assert_eq!(smart_home_col("   ", 2), 0);

        assert_eq!(move_left_wrapping(text, 1, 0), (0, 11));
        assert_eq!(move_right_wrapping(text, 0, 11), (1, 0));

        // Sticky column preserved moving up through shorter line
        let (l1, c1, s1) = move_up_sticky(text, 3, 15, None);
        assert_eq!((l1, c1, s1), (2, 5, 15));
        let (l2, c2, s2) = move_up_sticky(text, l1, c1, Some(s1));
        assert_eq!((l2, c2, s2), (1, 10, 15));
        let (l3, c3, s3) = move_down_sticky(text, l2, c2, Some(s2));
        assert_eq!((l3, c3, s3), (2, 5, 15));
        let (l4, c4, s4) = move_down_sticky(text, l3, c3, Some(s3));
        assert_eq!((l4, c4, s4), (3, 15, 15));
    }

    #[test]
    fn sorts_cleans_joins_reverses_and_encodes_text() {
        // Natural sort
        let nat = "item10\nitem2\nitem1\nitem20\n";
        assert_eq!(
            sort_lines_ext(
                nat,
                SortLinesOptions {
                    natural: true,
                    ..Default::default()
                }
            ),
            "item1\nitem2\nitem10\nitem20\n"
        );

        // Numeric descending sort
        let nums = "10 apples\n-2 pears\n3.5 oranges\ntext\n";
        assert_eq!(
            sort_lines_ext(
                nums,
                SortLinesOptions {
                    numeric: true,
                    descending: true,
                    ..Default::default()
                }
            ),
            "text\n10 apples\n3.5 oranges\n-2 pears\n"
        );

        // Case-insensitive deduplicate
        assert_eq!(
            sort_lines_ext(
                "Beta\nalpha\nALPHA",
                SortLinesOptions {
                    case_insensitive: true,
                    deduplicate: true,
                    ..Default::default()
                }
            ),
            "alpha\nBeta"
        );

        // Empty & whitespace line removal
        assert_eq!(remove_empty_lines("a\n\n  \nb\n"), "a\n  \nb\n");
        assert_eq!(remove_whitespace_lines("a\n\n  \nb\n"), "a\nb\n");

        // Join & reverse
        assert_eq!(
            join_lines("  hello\n  world\n\n  !\n", " "),
            "  hello world !"
        );
        assert_eq!(reverse_lines("one\ntwo\nthree\n"), "three\ntwo\none\n");

        // Base64 round-trip (including unicode)
        let b64 = base64_encode_str("Hello café 🌍!");
        assert_eq!(base64_decode_str(&b64).unwrap(), "Hello café 🌍!");
        assert!(base64_decode_str("@@@").is_err());

        // URL encode / decode round-trip
        let url_in = "a+b c/d?x=café";
        let encoded = url_encode(url_in);
        assert_eq!(encoded, "a%2Bb%20c%2Fd%3Fx%3Dcaf%C3%A9");
        assert_eq!(url_decode(&encoded).unwrap(), url_in);
        assert!(url_decode("%ZZ").is_err());

        // JSON escape / unescape round-trip
        let raw = "line1\n\"quoted\"\t\\slash";
        let esc = json_escape(raw);
        assert_eq!(esc, r#"line1\n\"quoted\"\t\\slash"#);
        assert_eq!(json_unescape(&esc).unwrap(), raw);
        assert_eq!(json_unescape(&format!("\"{esc}\"")).unwrap(), raw);
    }
}
