//! Unicode-safe text navigation and selection helpers for editor interactions.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_bounds_handles_empty_ascii_unicode_and_punct() {
        assert_eq!(word_bounds_at("", 0), (0, 0));
        assert_eq!(word_bounds_at("", 5), (0, 0));

        let line = "let café_id = 42;";
        assert_eq!(word_bounds_at(line, 0), (0, 3)); // "let"
        assert_eq!(word_bounds_at(line, 5), (4, 11)); // "café_id"
        assert_eq!(word_bounds_at(line, 11), (4, 11)); // end of word before space
        assert_eq!(word_bounds_at(line, 12), (12, 13)); // "="
        assert_eq!(word_bounds_at(line, 16), (16, 17)); // ";"
        assert_eq!(word_bounds_at(line, 99), (16, 17)); // clamped to last char
    }

    #[test]
    fn prev_and_next_word_col_navigate_boundaries() {
        let line = "foo_bar  baz(123)";
        assert_eq!(next_word_col(line, 0), 9); // start of "baz"
        assert_eq!(next_word_col(line, 9), 12); // "("
        assert_eq!(next_word_col(line, 12), 13); // "123"
        assert_eq!(next_word_col(line, 13), 16); // ")"
        assert_eq!(next_word_col(line, 16), 17); // end
        assert_eq!(next_word_col(line, 99), 17);

        assert_eq!(prev_word_col(line, 17), 16); // ")"
        assert_eq!(prev_word_col(line, 16), 13); // "123"
        assert_eq!(prev_word_col(line, 13), 12); // "("
        assert_eq!(prev_word_col(line, 12), 9); // "baz"
        assert_eq!(prev_word_col(line, 9), 0); // "foo_bar"
        assert_eq!(prev_word_col(line, 0), 0);

        assert_eq!(prev_word_col("", 5), 0);
        assert_eq!(next_word_col("", 5), 0);
    }

    #[test]
    fn selection_char_count_handles_crlf_cr_unicode_and_reversed() {
        assert_eq!(selection_char_count("", (0, 0), (1, 2)), 0);
        assert_eq!(selection_char_count("abc", (0, 2), (0, 2)), 0);

        let crlf = "café\r\nlatte\r\nend";
        assert_eq!(selection_char_count(crlf, (0, 1), (0, 4)), 3); // "afé"
        assert_eq!(selection_char_count(crlf, (0, 4), (0, 1)), 3); // reversed
        assert_eq!(selection_char_count(crlf, (0, 2), (1, 3)), 2 + 1 + 3); // "fé\nlat"
        assert_eq!(selection_char_count(crlf, (2, 1), (0, 2)), 2 + 1 + 5 + 1 + 1); // reversed multi-line

        let pure_cr = "ab\rcde\rf";
        assert_eq!(selection_char_count(pure_cr, (0, 1), (2, 1)), 1 + 1 + 3 + 1 + 1);

        // Out-of-range clamping.
        assert_eq!(selection_char_count("hi\nthere", (0, 0), (99, 99)), 2 + 1 + 5);
    }
}
