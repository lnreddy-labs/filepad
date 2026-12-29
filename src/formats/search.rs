use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use regex::{Captures, Regex, RegexBuilder};

use crate::document::Encoding;
use crate::formats::detect::{detect_encoding, is_binary_bytes};

const MAX_DEFAULT_MATCHES: usize = 5_000;
/// Raised match cap used by `find_matches_checked`.
pub const MAX_CHECKED_MATCHES: usize = 50_000;
const MAX_FOLDER_SEARCH_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Default raised hit cap for `FolderSearchOptions`.
pub const DEFAULT_FOLDER_SEARCH_MAX_HITS: usize = 10_000;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules"];

/// Options controlling regex, whole-word, and case sensitivity for search and replace.
#[derive(Debug, Clone, Copy, Default)]
pub struct SearchOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

/// Extended options for folder-wide search (`search_in_folder_with_options`).
#[derive(Debug, Clone)]
pub struct FolderSearchOptions {
    pub search: SearchOptions,
    pub include_globs: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub respect_gitignore: bool,
    pub max_file_size: u64,
    pub max_hits: usize,
    pub relative_paths: bool,
}

impl Default for FolderSearchOptions {
    fn default() -> Self {
        Self {
            search: SearchOptions::default(),
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            respect_gitignore: true,
            max_file_size: MAX_FOLDER_SEARCH_FILE_BYTES,
            max_hits: DEFAULT_FOLDER_SEARCH_MAX_HITS,
            relative_paths: false,
        }
    }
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
    find_matches_with_regex(text, &re, MAX_DEFAULT_MATCHES).0
}

/// Find matches using full `SearchOptions`, returning real regex syntax errors in `Err(String)`
/// and `truncated == true` when the raised cap (`MAX_CHECKED_MATCHES` = 50,000) is exceeded.
pub fn find_matches_checked(
    text: &str,
    query: &str,
    opts: SearchOptions,
) -> Result<(Vec<SearchMatch>, bool), String> {
    find_matches_checked_limited(text, query, opts, MAX_CHECKED_MATCHES)
}

/// Same as `find_matches_checked`, with an explicit `max_matches` cap.
pub fn find_matches_checked_limited(
    text: &str,
    query: &str,
    opts: SearchOptions,
    max_matches: usize,
) -> Result<(Vec<SearchMatch>, bool), String> {
    if query.is_empty() {
        return Ok((Vec::new(), false));
    }
    let re = build_regex_checked(query, opts)?;
    if text.is_empty() || max_matches == 0 {
        return Ok((Vec::new(), false));
    }
    Ok(find_matches_with_regex(text, &re, max_matches))
}

/// Find matches restricted to the byte range `sel_start..sel_end` inside `text`,
/// returning matches whose `byte_start`, `byte_end`, `line`, `col`, and `line_text`
/// are mapped back to full-document coordinates.
pub fn find_in_selection(
    text: &str,
    sel_start: usize,
    sel_end: usize,
    query: &str,
    opts: SearchOptions,
) -> Result<(Vec<SearchMatch>, bool), String> {
    if query.is_empty() {
        return Ok((Vec::new(), false));
    }
    let re = build_regex_checked(query, opts)?;
    if text.is_empty() {
        return Ok((Vec::new(), false));
    }
    let (raw_a, raw_b) = if sel_start <= sel_end {
        (sel_start, sel_end)
    } else {
        (sel_end, sel_start)
    };
    let start = clamp_char_boundary(text, raw_a);
    let end = clamp_char_boundary(text, raw_b);
    if start >= end {
        return Ok((Vec::new(), false));
    }

    let (mut matches, truncated) =
        find_matches_with_regex(&text[start..end], &re, MAX_CHECKED_MATCHES);
    if matches.is_empty() {
        return Ok((matches, truncated));
    }

    let (base_line_idx, base_line_start) = line_info_at_byte(text, start);
    let bytes = text.as_bytes();
    for m in &mut matches {
        let abs_start = start + m.byte_start;
        let abs_end = start + m.byte_end;
        m.byte_start = abs_start;
        m.byte_end = abs_end;

        if m.line == 1 {
            m.line = base_line_idx + 1;
            let line_end = bytes[base_line_start..]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(bytes.len(), |rel| base_line_start + rel);
            m.col = text[base_line_start..abs_start].chars().count() + 1;
            m.line_text = text[base_line_start..line_end].to_string();
        } else {
            m.line += base_line_idx;
            let (_, cur_line_start) = line_info_at_byte(text, abs_start);
            let line_end = bytes[cur_line_start..]
                .iter()
                .position(|&b| b == b'\n' || b == b'\r')
                .map_or(bytes.len(), |rel| cur_line_start + rel);
            m.col = text[cur_line_start..abs_start].chars().count() + 1;
            m.line_text = text[cur_line_start..line_end].to_string();
        }
    }

    Ok((matches, truncated))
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

/// Replace the single match at `[byte_start..byte_end]` in `text`, supporting:
/// - regex capture expansion (`$1`, `${name}`, etc.) when `opts.use_regex` is true
/// - escape sequence decoding (`\n`, `\r`, `\t`, `\\`)
/// - optional case preservation (`UPPER` / `Title` / `lower`) when `preserve_case` is true
///
/// Returns `Some((updated_text, new_end_byte_offset))`, or `None` if the byte range is invalid
/// or the query regex is invalid.
pub fn replace_match_at(
    text: &str,
    byte_start: usize,
    byte_end: usize,
    replacement: &str,
    query: &str,
    opts: SearchOptions,
    preserve_case: bool,
) -> Option<(String, usize)> {
    if byte_start > byte_end
        || byte_end > text.len()
        || !text.is_char_boundary(byte_start)
        || !text.is_char_boundary(byte_end)
    {
        return None;
    }

    let matched = &text[byte_start..byte_end];
    let decoded_rep = decode_escape_sequences(replacement);

    let expanded = if opts.use_regex {
        let re = build_regex(query, opts)?;
        if let Some(caps) = re.captures_at(text, byte_start)
            && caps
                .get(0)
                .is_some_and(|m| m.start() == byte_start && m.end() == byte_end)
        {
            let mut out = String::new();
            caps.expand(&decoded_rep, &mut out);
            out
        } else {
            let caps = re.captures(matched)?;
            let mut out = String::new();
            caps.expand(&decoded_rep, &mut out);
            out
        }
    } else {
        decoded_rep
    };

    let final_rep = if preserve_case {
        apply_preserve_case(matched, &expanded)
    } else {
        expanded
    };

    let mut result = String::with_capacity(text.len() - (byte_end - byte_start) + final_rep.len());
    result.push_str(&text[..byte_start]);
    result.push_str(&final_rep);
    result.push_str(&text[byte_end..]);
    let new_end = byte_start + final_rep.len();
    Some((result, new_end))
}

/// Decode common replacement escape sequences (`\n`, `\r`, `\t`, `\\`).
/// Unknown escapes like `\d` are preserved verbatim.
pub fn decode_escape_sequences(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\'
            && let Some(&next) = chars.peek()
        {
            match next {
                'n' => {
                    chars.next();
                    out.push('\n');
                    continue;
                }
                'r' => {
                    chars.next();
                    out.push('\r');
                    continue;
                }
                't' => {
                    chars.next();
                    out.push('\t');
                    continue;
                }
                '\\' => {
                    chars.next();
                    out.push('\\');
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
    }
    out
}

/// Adapt `replacement` casing to match `original` (`ALL UPPER`, `Title`, or `all lower`).
pub fn apply_preserve_case(original: &str, replacement: &str) -> String {
    let mut alpha_iter = original.chars().filter(|c| c.is_alphabetic());
    let Some(first_alpha) = alpha_iter.next() else {
        return replacement.to_string();
    };
    let rest: Vec<char> = alpha_iter.collect();

    let all_upper = first_alpha.is_uppercase() && rest.iter().all(|c| c.is_uppercase());
    if all_upper && (!rest.is_empty() || replacement.chars().count() == 1) {
        return replacement.to_uppercase();
    }

    let all_lower = first_alpha.is_lowercase() && rest.iter().all(|c| c.is_lowercase());
    if all_lower {
        return replacement.to_lowercase();
    }

    let is_title = first_alpha.is_uppercase() && rest.iter().all(|c| c.is_lowercase());
    if is_title {
        let mut out = String::with_capacity(replacement.len());
        let mut saw_alpha = false;
        for ch in replacement.chars() {
            if !saw_alpha && ch.is_alphabetic() {
                saw_alpha = true;
                for up in ch.to_uppercase() {
                    out.push(up);
                }
            } else {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
        }
        return out;
    }

    replacement.to_string()
}

/// Recursively search text files under `root`, skipping `.git`, `target`, `node_modules`,
/// binary files, and files larger than 2 MB. Stops once `max_hits` matches are collected.
pub fn search_in_folder(
    root: &Path,
    query: &str,
    opts: SearchOptions,
    max_hits: usize,
) -> Vec<FolderSearchHit> {
    let folder_opts = FolderSearchOptions {
        search: opts,
        include_globs: Vec::new(),
        exclude_globs: Vec::new(),
        respect_gitignore: false,
        max_file_size: MAX_FOLDER_SEARCH_FILE_BYTES,
        max_hits,
        relative_paths: false,
    };
    search_in_folder_with_options(root, query, &folder_opts, None)
        .map(|(hits, _)| hits)
        .unwrap_or_default()
}

/// Recursively search text files under `root` with full `FolderSearchOptions`
/// (include/exclude globs, `.gitignore` rules, file size limit, relative paths, cancellation).
/// Returns `Ok((hits, truncated))` or `Err(regex_error)`.
pub fn search_in_folder_with_options(
    root: &Path,
    query: &str,
    opts: &FolderSearchOptions,
    cancel: Option<&AtomicBool>,
) -> Result<(Vec<FolderSearchHit>, bool), String> {
    if query.is_empty() || opts.max_hits == 0 || !root.exists() {
        return Ok((Vec::new(), false));
    }
    let re = build_regex_checked(query, opts.search)?;

    let mut hits = Vec::new();
    let mut truncated = false;
    let initial_rules = if opts.respect_gitignore {
        load_gitignore_rules(root, root)
    } else {
        Vec::new()
    };

    let mut stack: Vec<(PathBuf, Vec<GitignoreRule>)> = vec![(root.to_path_buf(), initial_rules)];

    while let Some((dir, mut rules)) = stack.pop() {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        if hits.len() >= opts.max_hits {
            truncated = true;
            break;
        }
        if opts.respect_gitignore && dir != root {
            rules.extend(load_gitignore_rules(&dir, root));
        }

        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());

        let mut subdirs = Vec::new();
        for entry in entries {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                break;
            }
            if hits.len() >= opts.max_hits {
                truncated = true;
                break;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let rel_path = path.strip_prefix(root).unwrap_or(&path);
            let rel_str = path_to_slash_str(rel_path);
            let name = entry.file_name();
            let name_str = name.to_string_lossy();

            if file_type.is_dir() {
                if SKIP_DIRS.contains(&name_str.as_ref()) {
                    continue;
                }
                if opts.respect_gitignore && is_gitignored(&rel_str, &name_str, true, &rules) {
                    continue;
                }
                if matches_any_glob(&opts.exclude_globs, &rel_str, &name_str) {
                    continue;
                }
                subdirs.push((path, rules.clone()));
                continue;
            }

            if !file_type.is_file() {
                continue;
            }
            if opts.respect_gitignore && is_gitignored(&rel_str, &name_str, false, &rules) {
                continue;
            }
            if !opts.include_globs.is_empty()
                && !matches_any_glob(&opts.include_globs, &rel_str, &name_str)
            {
                continue;
            }
            if matches_any_glob(&opts.exclude_globs, &rel_str, &name_str) {
                continue;
            }

            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() > opts.max_file_size {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            if is_binary_bytes(&bytes) {
                continue;
            }
            let decoded_owned;
            let content: &str = match std::str::from_utf8(&bytes) {
                Ok(s) => s,
                Err(_) => {
                    let enc = detect_encoding(&bytes);
                    decoded_owned = Encoding::decode(&bytes, enc).0;
                    &decoded_owned
                }
            };

            let remaining = opts.max_hits - hits.len();
            let (file_matches, file_trunc) = find_matches_with_regex(content, &re, remaining);
            if file_trunc {
                truncated = true;
            }
            let display_path = if opts.relative_paths {
                rel_path.to_path_buf()
            } else {
                path
            };
            for m in file_matches {
                let preview = truncate_preview(&m.line_text, 200);
                hits.push(FolderSearchHit {
                    path: display_path.clone(),
                    line: m.line,
                    col: m.col,
                    preview,
                });
            }
        }

        // Push subdirectories in reverse sorted order so stack pops them in sorted order.
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
    }

    Ok((hits, truncated))
}

/// Search across multiple in-memory open buffers `(path_or_label, text)`.
/// Returns `Ok((hits, truncated))` or `Err(regex_error)`.
pub fn search_open_buffers(
    buffers: &[(PathBuf, &str)],
    query: &str,
    opts: SearchOptions,
    max_hits: usize,
) -> Result<(Vec<FolderSearchHit>, bool), String> {
    if query.is_empty() || max_hits == 0 {
        return Ok((Vec::new(), false));
    }
    let re = build_regex_checked(query, opts)?;
    let mut hits = Vec::new();
    let mut truncated = false;

    for (path, content) in buffers {
        if hits.len() >= max_hits {
            truncated = true;
            break;
        }
        let remaining = max_hits - hits.len();
        let (matches, file_trunc) = find_matches_with_regex(content, &re, remaining);
        if file_trunc {
            truncated = true;
        }
        for m in matches {
            hits.push(FolderSearchHit {
                path: path.clone(),
                line: m.line,
                col: m.col,
                preview: truncate_preview(&m.line_text, 200),
            });
        }
    }

    Ok((hits, truncated))
}

#[derive(Debug, Clone)]
struct GitignoreRule {
    base_rel: String,
    pattern: String,
    negated: bool,
    dir_only: bool,
    anchored: bool,
}

fn load_gitignore_rules(dir: &Path, root: &Path) -> Vec<GitignoreRule> {
    let Ok(content) = fs::read_to_string(dir.join(".gitignore")) else {
        return Vec::new();
    };
    let base_rel = dir
        .strip_prefix(root)
        .map(path_to_slash_str)
        .unwrap_or_default();

    let mut rules = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (negated, rest) = if let Some(stripped) = line.strip_prefix('!') {
            (true, stripped)
        } else {
            (false, line)
        };
        let (dir_only, rest) = if let Some(stripped) = rest.strip_suffix('/') {
            (true, stripped)
        } else {
            (false, rest)
        };
        let (anchored, pat) = if let Some(stripped) = rest.strip_prefix('/') {
            (true, stripped)
        } else {
            (rest.contains('/'), rest)
        };
        if pat.is_empty() {
            continue;
        }
        rules.push(GitignoreRule {
            base_rel: base_rel.clone(),
            pattern: pat.to_string(),
            negated,
            dir_only,
            anchored,
        });
    }
    rules
}

fn is_gitignored(rel_path: &str, basename: &str, is_dir: bool, rules: &[GitignoreRule]) -> bool {
    let mut ignored = false;
    for rule in rules {
        if rule.dir_only && !is_dir {
            continue;
        }
        let scoped_rel = if rule.base_rel.is_empty() {
            rel_path
        } else if let Some(s) = rel_path
            .strip_prefix(&rule.base_rel)
            .and_then(|s| s.strip_prefix('/'))
        {
            s
        } else {
            continue;
        };

        let matched = if rule.anchored {
            glob_match(&rule.pattern, scoped_rel)
        } else {
            glob_match(&rule.pattern, basename) || glob_match(&rule.pattern, scoped_rel)
        };
        if matched {
            ignored = !rule.negated;
        }
    }
    ignored
}

fn matches_any_glob(globs: &[String], rel_path: &str, basename: &str) -> bool {
    for glob in globs {
        let g = glob.trim();
        if g.is_empty() {
            continue;
        }
        if g.contains('/') {
            if glob_match(g, rel_path) {
                return true;
            }
        } else if glob_match(g, basename) || glob_match(g, rel_path) {
            return true;
        }
    }
    false
}

fn path_to_slash_str(path: &Path) -> String {
    let s = path.to_string_lossy();
    if std::path::MAIN_SEPARATOR == '\\' {
        s.replace('\\', "/")
    } else {
        s.into_owned()
    }
}

/// Simple pure-std glob matcher supporting `*` (within segment), `**` (across `/`), and `?`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_slice(&p, &t)
}

fn glob_match_slice(p: &[char], t: &[char]) -> bool {
    if p.is_empty() {
        return t.is_empty();
    }
    if p.len() >= 2 && p[0] == '*' && p[1] == '*' {
        // Collapse consecutive `*` and optional following `/`.
        let mut next_p = 2;
        while next_p < p.len() && p[next_p] == '*' {
            next_p += 1;
        }
        if next_p < p.len() && p[next_p] == '/' {
            // `**/` matches zero or more leading directories.
            if glob_match_slice(&p[next_p + 1..], t) {
                return true;
            }
            for i in 0..t.len() {
                if t[i] == '/' && glob_match_slice(&p[next_p + 1..], &t[i + 1..]) {
                    return true;
                }
            }
            return false;
        }
        // Trailing `**` or `**foo` matches any sequence including `/`.
        for i in 0..=t.len() {
            if glob_match_slice(&p[next_p..], &t[i..]) {
                return true;
            }
        }
        return false;
    }

    match p[0] {
        '*' => {
            // Single `*` matches zero or more non-`/` characters.
            for i in 0..=t.len() {
                if glob_match_slice(&p[1..], &t[i..]) {
                    return true;
                }
                if i < t.len() && t[i] == '/' {
                    break;
                }
            }
            false
        }
        '?' => !t.is_empty() && t[0] != '/' && glob_match_slice(&p[1..], &t[1..]),
        ch => !t.is_empty() && t[0] == ch && glob_match_slice(&p[1..], &t[1..]),
    }
}

fn build_regex_checked(query: &str, opts: SearchOptions) -> Result<Regex, String> {
    if query.is_empty() {
        return Err("Empty search query".to_string());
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
        .map_err(|e| e.to_string())
}

fn build_regex(query: &str, opts: SearchOptions) -> Option<Regex> {
    build_regex_checked(query, opts).ok()
}

fn find_matches_with_regex(text: &str, re: &Regex, max_matches: usize) -> (Vec<SearchMatch>, bool) {
    if text.is_empty() || max_matches == 0 {
        return (Vec::new(), false);
    }
    let bytes = text.as_bytes();
    let mut matches = Vec::new();
    let mut truncated = false;
    let mut line_idx = 0usize;
    let mut line_start = 0usize;
    let mut scan_pos = 0usize;

    for m in re.find_iter(text) {
        if matches.len() >= max_matches {
            truncated = true;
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

    (matches, truncated)
}

fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn line_info_at_byte(text: &str, byte_pos: usize) -> (usize, usize) {
    let bytes = text.as_bytes();
    let limit = byte_pos.min(bytes.len());
    let mut line_idx = 0usize;
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i < limit {
        match bytes[i] {
            b'\r' => {
                line_idx += 1;
                i += if bytes.get(i + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                line_start = i;
            }
            b'\n' => {
                line_idx += 1;
                i += 1;
                line_start = i;
            }
            _ => i += 1,
        }
    }
    (line_idx, line_start.min(limit))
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
        line_start_offset =
            if bytes[line_end_offset] == b'\r' && bytes.get(line_end_offset + 1) == Some(&b'\n') {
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
    if total == 0 { 0 } else { (current + 1) % total }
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

        assert!(find_matches_ex(text, "[unclosed", rx).is_empty());
        let (unchanged, zero) = replace_matches(text, "[unclosed", "x", rx, true);
        assert_eq!(zero, 0);
        assert_eq!(unchanged, text);
    }

    #[test]
    fn checked_search_reports_regex_errors_and_truncation() {
        let rx = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
        };
        let err = find_matches_checked("hello", "[unclosed", rx).unwrap_err();
        assert!(!err.is_empty());

        let (hits, truncated) =
            find_matches_checked_limited("a a a a a", "a", SearchOptions::default(), 3).unwrap();
        assert_eq!(hits.len(), 3);
        assert!(truncated);

        let (all_hits, not_trunc) =
            find_matches_checked_limited("a a a", "a", SearchOptions::default(), 3).unwrap();
        assert_eq!(all_hits.len(), 3);
        assert!(!not_trunc);
    }

    #[test]
    fn replaces_specific_match_with_preserve_case_escapes_and_regex() {
        let text = "foo Foo FOO foo";
        let hits = find_matches_ex(text, "foo", SearchOptions::default());
        assert_eq!(hits.len(), 4);

        // Replace ONLY match #2 ("Foo") preserving Title case
        let (out1, end1) = replace_match_at(
            text,
            hits[1].byte_start,
            hits[1].byte_end,
            "bar",
            "foo",
            SearchOptions::default(),
            true,
        )
        .unwrap();
        assert_eq!(out1, "foo Bar FOO foo");
        assert_eq!(end1, 7);

        // Replace match #3 ("FOO") preserving UPPER case
        let (out2, _) = replace_match_at(
            text,
            hits[2].byte_start,
            hits[2].byte_end,
            "bar",
            "foo",
            SearchOptions::default(),
            true,
        )
        .unwrap();
        assert_eq!(out2, "foo Foo BAR foo");

        // Escape sequence decoding + regex capture groups
        let rx = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
        };
        let src = "id=10 id=20";
        let (out3, _) =
            replace_match_at(src, 6, 11, "$1\\n\\t\\\\ok", r"id=(\d+)", rx, false).unwrap();
        assert_eq!(out3, "id=10 20\n\t\\ok");
    }

    #[test]
    fn finds_in_selection_with_full_document_coordinates() {
        let text = "alpha beta\ngamma beta delta\nepsilon beta";
        let sel_start = text.find("gamma").unwrap();
        let sel_end = text.find("epsilon").unwrap();
        let (hits, truncated) =
            find_in_selection(text, sel_start, sel_end, "beta", SearchOptions::default()).unwrap();
        assert!(!truncated);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 2);
        assert_eq!(hits[0].col, 7);
        assert_eq!(&text[hits[0].byte_start..hits[0].byte_end], "beta");
        assert_eq!(hits[0].line_text, "gamma beta delta");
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
        assert!(
            hits.iter()
                .any(|h| h.path.ends_with("a.txt") && h.line == 2 && h.col == 1)
        );
        assert!(
            hits.iter()
                .any(|h| h.path.ends_with("b.rs") && h.line == 1 && h.col == 12)
        );
    }

    #[test]
    fn folder_search_with_options_respects_globs_gitignore_relative_paths_and_cancel() {
        let dir =
            std::env::temp_dir().join(format!("filepad_search_opts_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::create_dir_all(dir.join("ignored_dir")).unwrap();
        fs::write(dir.join(".gitignore"), "*.log\nignored_dir/\n!keep.log\n").unwrap();
        fs::write(dir.join("src/main.rs"), "needle in rust\n").unwrap();
        fs::write(dir.join("src/lib.txt"), "needle in txt\n").unwrap();
        fs::write(dir.join("app.log"), "needle in ignored log\n").unwrap();
        fs::write(dir.join("keep.log"), "needle in negated log\n").unwrap();
        fs::write(dir.join("ignored_dir/file.rs"), "needle in ignored dir\n").unwrap();

        let opts = FolderSearchOptions {
            search: SearchOptions::default(),
            include_globs: vec!["*.rs".to_string(), "*.log".to_string()],
            exclude_globs: vec![],
            respect_gitignore: true,
            max_file_size: 1024 * 1024,
            max_hits: 100,
            relative_paths: true,
        };
        let (hits, truncated) = search_in_folder_with_options(&dir, "needle", &opts, None).unwrap();
        assert!(!truncated);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.path == Path::new("src/main.rs")));
        assert!(hits.iter().any(|h| h.path == Path::new("keep.log")));

        let cancel = AtomicBool::new(true);
        let (cancelled_hits, _) =
            search_in_folder_with_options(&dir, "needle", &opts, Some(&cancel)).unwrap();
        assert!(cancelled_hits.is_empty());

        let _ = fs::remove_dir_all(&dir);

        // Multi-buffer search
        let buffers = vec![
            (PathBuf::from("tab1.rs"), "let needle = 1;\n"),
            (PathBuf::from("tab2.rs"), "no match here\nNEEDLE\n"),
        ];
        let (buf_hits, buf_trunc) =
            search_open_buffers(&buffers, "needle", SearchOptions::default(), 10).unwrap();
        assert!(!buf_trunc);
        assert_eq!(buf_hits.len(), 2);
        assert_eq!(buf_hits[0].path, PathBuf::from("tab1.rs"));
        assert_eq!(buf_hits[1].line, 2);
    }
}
