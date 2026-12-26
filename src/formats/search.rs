use std::fs;
use std::path::{Path, PathBuf};

use regex::{Captures, Regex, RegexBuilder};

const MAX_DEFAULT_MATCHES: usize = 5_000;
const MAX_FOLDER_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules"];

/// Options controlling regex, whole-word, and case sensitivity for search and replace.
#[derive(Debug, Clone, Copy, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

/// A single search hit inside a folder-wide search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSearchHit {
    pub path: PathBuf,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column (character offset within the line).
    pub col: usize,
    pub preview: String,
}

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
    find_matches_limited(text, query, case_sensitive, MAX_DEFAULT_MATCHES)
}

/// Find matches using full `SearchOptions` (regex, whole-word `\b`, case sensitivity).
/// Invalid regular expressions safely return an empty `Vec` without panicking.
pub fn find_matches_ex(text: &str, query: &str, opts: SearchOptions) -> Vec<SearchMatch> {
    if text.is_empty() || query.is_empty() {
        return Vec::new();
    }
    let Some(re) = build_regex(query, opts) else {
        return Vec::new();
    };
    find_matches_with_regex(text, &re, MAX_DEFAULT_MATCHES)
}

/// Replace either the first match or all matches of `query` with `replacement`.
/// When `opts.use_regex` is true, capture group syntax like `$1` is expanded.
/// Invalid regular expressions safely return `(text.to_string(), 0)`.
pub fn replace_matches(
    text: &str,
    query: &str,
    replacement: &str,
    opts: SearchOptions,
    replace_all: bool,
) -> (String, usize) {
    let Some(re) = build_regex(query, opts) else {
        return (text.to_string(), 0);
    };
    let mut count = 0usize;
    let replacer = |caps: &Captures<'_>| {
        count += 1;
        if opts.use_regex {
            let mut out = String::new();
            caps.expand(replacement, &mut out);
            out
        } else {
            replacement.to_string()
        }
    };
    let replaced = if replace_all {
        re.replace_all(text, replacer)
    } else {
        re.replace(text, replacer)
    };
    (replaced.into_owned(), count)
}

/// Recursively search text files under `root`, skipping `.git`, `target`, `node_modules`,
/// binary files, and files larger than 2 MB. Stops once `max_hits` matches are collected.
pub fn search_in_folder(
    root: &Path,
    query: &str,
    opts: SearchOptions,
    max_hits: usize,
) -> Vec<FolderSearchHit> {
    if query.is_empty() || max_hits == 0 || !root.exists() {
        return Vec::new();
    }
    let Some(re) = build_regex(query, opts) else {
        return Vec::new();
    };

    let mut hits = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if hits.len() >= max_hits {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            if hits.len() >= max_hits {
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if SKIP_DIRS.contains(&name_str.as_ref()) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > MAX_FOLDER_SEARCH_FILE_BYTES {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if crate::formats::detect::is_binary_bytes(&bytes) {
                continue;
            }
            let Ok(content) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let remaining = max_hits - hits.len();
            for m in find_matches_with_regex(content, &re, remaining) {
                let preview = truncate_preview(&m.line_text, 200);
                hits.push(FolderSearchHit {
                    path: path.clone(),
                    line: m.line,
                    col: m.col,
                    preview,
                });
            }
        }
    }

    hits
}

fn build_regex(query: &str, opts: SearchOptions) -> Option<Regex> {
    if query.is_empty() {
        return None;
    }
    let base = if opts.use_regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let pattern = if opts.whole_word {
        format!(r"\b(?:{base})\b")
    } else {
        base
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .build()
        .ok()
}

fn find_matches_with_regex(text: &str, re: &Regex, max_matches: usize) -> Vec<SearchMatch> {
    if text.is_empty() || max_matches == 0 {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut matches = Vec::new();
    let mut line_idx = 0usize;
    let mut line_start = 0usize;
    let mut scan_pos = 0usize;

    for m in re.find_iter(text) {
        if matches.len() >= max_matches {
            break;
        }
        let m_start = m.start();
        while scan_pos < m_start {
            match bytes[scan_pos] {
                b'\r' => {
                    line_idx += 1;
                    scan_pos += if bytes.get(scan_pos + 1) == Some(&b'\n') {
                        2
                    } else {
                        1
                    };
                    line_start = scan_pos;
                }
                b'\n' => {
                    line_idx += 1;
                    scan_pos += 1;
                    line_start = scan_pos;
                }
                _ => scan_pos += 1,
            }
        }
        let line_end = bytes[line_start..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .map_or(bytes.len(), |rel| line_start + rel);
        let line_text = text[line_start..line_end].to_string();
        let col = text[line_start..m_start].chars().count() + 1;
        matches.push(SearchMatch {
            byte_start: m_start,
            byte_end: m.end(),
            line: line_idx + 1,
            col,
            line_text,
        });
    }

    matches
}

fn truncate_preview(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars).collect();
        out.push('…');
        out
    }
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

    #[test]
    fn finds_and_replaces_with_regex_and_whole_word() {
        let text = "cat catalog scatter CAT\nuser_1=foo\nuser_2=bar";
        let whole = SearchOptions {
            case_sensitive: false,
            whole_word: true,
            use_regex: false,
        };
        let hits = find_matches_ex(text, "cat", whole);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].col, 1);
        assert_eq!(hits[1].col, 21);

        let rx = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
        };
        let (replaced, count) = replace_matches(text, r"user_(\d+)=(\w+)", "$2:$1", rx, true);
        assert_eq!(count, 2);
        assert!(replaced.contains("foo:1"));
        assert!(replaced.contains("bar:2"));

        let (first_only, first_count) = replace_matches(text, r"user_(\d+)", "id$1", rx, false);
        assert_eq!(first_count, 1);
        assert!(first_only.contains("id1=foo"));
        assert!(first_only.contains("user_2=bar"));

        // Invalid regex safely returns empty / unchanged.
        assert!(find_matches_ex(text, "[unclosed", rx).is_empty());
        let (unchanged, zero) = replace_matches(text, "[unclosed", "x", rx, true);
        assert_eq!(zero, 0);
        assert_eq!(unchanged, text);
    }

    #[test]
    fn searches_folder_skipping_ignored_dirs_and_binary_files() {
        let dir = std::env::temp_dir().join(format!("filepad_search_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), "hello world\nneedle here\n").unwrap();
        fs::write(dir.join("sub/b.rs"), "// another NEEDLE\n").unwrap();
        fs::write(dir.join(".git/config"), "needle in git\n").unwrap();
        fs::write(dir.join("target/out.txt"), "needle in target\n").unwrap();
        fs::write(dir.join("bin.dat"), b"needle\x00binary").unwrap();

        let opts = SearchOptions {
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
        };
        let hits = search_in_folder(&dir, "needle", opts, 10);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.path.ends_with("a.txt") && h.line == 2 && h.col == 1));
        assert!(hits.iter().any(|h| h.path.ends_with("b.rs") && h.line == 1 && h.col == 12));
    }
}
