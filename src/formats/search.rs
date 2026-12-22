/// A single search hit inside a text buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchMatch {
    pub byte_start: usize,
    pub byte_end: usize,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column (character offset within the line).
    pub col: usize,
    pub line_text: String,
}

/// Find all occurrences of `query` inside `text` (capped at a safe default of 5,000 hits).
pub fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<SearchMatch> {
    find_matches_limited(text, query, case_sensitive, 5_000)
}

/// Find up to `max_matches` occurrences of `query` inside `text`.
pub fn find_matches_limited(
    text: &str,
    query: &str,
    case_sensitive: bool,
    max_matches: usize,
) -> Vec<SearchMatch> {
    if query.is_empty() || text.is_empty() || max_matches == 0 {
        return Vec::new();
    }

    let mut matches = Vec::new();
    let mut line_start_offset = 0usize;
    let bytes = text.as_bytes();
    let mut line_idx = 0usize;

    loop {
        if matches.len() >= max_matches {
            break;
        }
        let line_end_offset = bytes[line_start_offset..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .map_or(bytes.len(), |rel| line_start_offset + rel);
        let line = &text[line_start_offset..line_end_offset];

        if case_sensitive {
            let mut search_from = 0usize;
            while search_from <= line.len() && matches.len() < max_matches {
                let Some(rel) = line[search_from..].find(query) else {
                    break;
                };
                let byte_in_line = search_from + rel;
                let byte_start = line_start_offset + byte_in_line;
                let byte_end = byte_start + query.len();
                let col = line[..byte_in_line].chars().count() + 1;
                matches.push(SearchMatch {
                    byte_start,
                    byte_end,
                    line: line_idx + 1,
                    col,
                    line_text: line.to_string(),
                });
                search_from = byte_in_line + query.len().max(1);
            }
        } else {
            let lower_query = query.to_lowercase();
            let lower_line = line.to_lowercase();
            let mut search_from = 0usize;
            while search_from <= lower_line.len() && matches.len() < max_matches {
                let Some(rel) = lower_line[search_from..].find(&lower_query) else {
                    break;
                };
                let lower_pos = search_from + rel;
                let char_col_zero = lower_line[..lower_pos].chars().count();
                let query_chars = lower_query.chars().count();
                let byte_in_line = char_to_byte_offset(line, char_col_zero);
                let byte_end_in_line = char_to_byte_offset(line, char_col_zero + query_chars);
                matches.push(SearchMatch {
                    byte_start: line_start_offset + byte_in_line,
                    byte_end: line_start_offset + byte_end_in_line,
                    line: line_idx + 1,
                    col: char_col_zero + 1,
                    line_text: line.to_string(),
                });
                search_from = lower_pos + lower_query.len().max(1);
            }
        }

        if line_end_offset >= bytes.len() {
            break;
        }
        line_start_offset = if bytes[line_end_offset] == b'\r'
            && bytes.get(line_end_offset + 1) == Some(&b'\n')
        {
            line_end_offset + 2
        } else {
            line_end_offset + 1
        };
        line_idx += 1;
    }

    matches
}

/// Safely advance to the next match index with wrap-around.
pub fn next_match_index(current: usize, total: usize) -> usize {
    if total == 0 {
        0
    } else {
        (current + 1) % total
    }
}

/// Safely step back to the previous match index with wrap-around.
pub fn prev_match_index(current: usize, total: usize) -> usize {
    if total == 0 {
        0
    } else if current == 0 || current >= total {
        total - 1
    } else {
        current - 1
    }
}

fn char_to_byte_offset(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(byte_idx, _)| byte_idx)
        .unwrap_or(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_case_sensitive_and_insensitive_matches() {
        let text = "Hello world\nhello RUST\nSay HeLLo!";
        let cs = find_matches(text, "Hello", true);
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].line, 1);
        assert_eq!(cs[0].col, 1);

        let ci = find_matches(text, "hello", false);
        assert_eq!(ci.len(), 3);
        assert_eq!(ci[1].line, 2);
        assert_eq!(ci[2].col, 5);
    }

    #[test]
    fn handles_unicode_and_crlf_line_offsets() {
        let text = "café latte\r\nLatte macchiato\r\n";
        let hits = find_matches(text, "latte", false);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].line, 1);
        assert_eq!(hits[0].col, 6);
        assert_eq!(&text[hits[0].byte_start..hits[0].byte_end], "latte");
        assert_eq!(hits[1].line, 2);
        assert_eq!(&text[hits[1].byte_start..hits[1].byte_end], "Latte");
    }

    #[test]
    fn navigation_wraps_safely() {
        assert_eq!(next_match_index(0, 0), 0);
        assert_eq!(next_match_index(2, 3), 0);
        assert_eq!(prev_match_index(0, 3), 2);
        assert_eq!(prev_match_index(0, 0), 0);
    }

    #[test]
    fn handles_pure_cr_line_endings() {
        let text = "alpha\rbeta\rBeta gamma";
        let hits = find_matches(text, "beta", false);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].col, 1);
        assert_eq!(&text[hits[0].byte_start..hits[0].byte_end], "beta");
        assert_eq!(hits[1].line, 3);
        assert_eq!(hits[1].col, 1);
        assert_eq!(&text[hits[1].byte_start..hits[1].byte_end], "Beta");
    }
}
