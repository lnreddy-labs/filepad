use serde_json::{Map, Value};
use std::collections::HashSet;

/// Default node budget when flattening JSON for the interactive tree view.
pub const DEFAULT_JSON_MAX_NODES: usize = 5_000;

/// Line/column diagnostic for invalid JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl From<serde_json::Error> for JsonError {
    fn from(err: serde_json::Error) -> Self {
        Self {
            line: err.line(),
            column: err.column(),
            message: err.to_string(),
        }
    }
}

/// Summary statistics for a valid JSON document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonStats {
    pub objects: usize,
    pub arrays: usize,
    pub strings: usize,
    pub numbers: usize,
    pub bools: usize,
    pub nulls: usize,
    pub keys: usize,
    pub max_depth: usize,
}

/// Result of validating JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonValidation {
    pub is_valid: bool,
    pub error: Option<JsonError>,
    pub stats: JsonStats,
}

/// Type tag for flattened JSON tree rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonNodeKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

/// Segment in a JSONPath expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonPathSegment {
    Key(String),
    Index(usize),
}

/// One flattened row suitable for rendering an indented JSON tree in GPUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonTreeRow {
    pub depth: usize,
    pub key: Option<String>,
    pub kind: JsonNodeKind,
    pub preview: String,
    pub child_count: Option<usize>,
    /// Canonical JSONPath for this node (e.g. `$.items[0]`, `$["weird key"]`).
    pub path: String,
    /// Full, un-truncated value suitable for "Copy Value".
    pub raw_value: String,
}

/// Flattened JSON tree along with total node count and truncation metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlattenedJson {
    pub rows: Vec<JsonTreeRow>,
    pub total_nodes: usize,
    pub truncated: bool,
}

/// Tabular projection produced from a JSON array (e.g., for "View as Table").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTableLike {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub truncated: bool,
}

/// A single valid record in a JSONL / NDJSON file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonlRecord {
    /// 1-based source line number.
    pub line_number: usize,
    /// Original raw line text.
    pub raw: String,
    /// Pretty-printed JSON representation for inspecting the record.
    pub pretty: String,
    /// Flattened cell values aligned with `ParsedJsonl::headers`.
    pub cells: Vec<String>,
}

/// Diagnostic entry for an invalid line in a JSONL / NDJSON file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonlInvalidLine {
    /// 1-based source line number.
    pub line_number: usize,
    pub raw: String,
    pub error: String,
}

/// Parsed page of a JSONL / NDJSON document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedJsonl {
    pub headers: Vec<String>,
    pub records: Vec<JsonlRecord>,
    pub invalid_lines: Vec<JsonlInvalidLine>,
    /// Total non-empty lines encountered across the entire document.
    pub total_lines: usize,
    /// Total valid JSON lines across the entire document.
    pub valid_count: usize,
    pub page: usize,
    pub page_size: usize,
    pub truncated: bool,
}

/// Strip `//` line comments, `/* ... */` block comments, and trailing commas before `}` / `]`
/// from JSONC input while preserving string literals and line numbers.
pub fn strip_jsonc(input: &str) -> String {
    let clean = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let no_comments = strip_jsonc_comments(clean);
    strip_trailing_commas(&no_comments)
}

fn strip_jsonc_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;

    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }

        if ch == '/' {
            match chars.peek() {
                Some('/') => {
                    let _ = chars.next();
                    while let Some(&next_ch) = chars.peek() {
                        if next_ch == '\n' || next_ch == '\r' {
                            break;
                        }
                        let _ = chars.next();
                    }
                    continue;
                }
                Some('*') => {
                    let _ = chars.next();
                    out.push(' ');
                    out.push(' ');
                    while let Some(c) = chars.next() {
                        if c == '*' && chars.peek() == Some(&'/') {
                            let _ = chars.next();
                            out.push(' ');
                            out.push(' ');
                            break;
                        } else if c == '\n' || c == '\r' {
                            out.push(c);
                        } else {
                            out.push(' ');
                        }
                    }
                    continue;
                }
                _ => {}
            }
        }

        out.push(ch);
    }

    out
}

fn strip_trailing_commas(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;

    for (idx, ch) in input.char_indices() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        if ch == '"' {
            in_string = true;
            out.push(ch);
            continue;
        }

        if ch == ',' {
            let mut look = idx + 1;
            while look < bytes.len() && bytes[look].is_ascii_whitespace() {
                look += 1;
            }
            if look < bytes.len() && (bytes[look] == b'}' || bytes[look] == b']') {
                // Replace with space to keep line and column offsets intact.
                out.push(' ');
                continue;
            }
        }

        out.push(ch);
    }

    out
}

/// Format a child object key onto an existing JSONPath string.
/// Emits `$.key` for simple identifiers and `$["weird key"]` otherwise.
pub fn format_json_key_segment(parent: &str, key: &str) -> String {
    if is_simple_json_ident(key) {
        format!("{parent}.{key}")
    } else {
        let escaped = escape_json_path_key(key);
        format!("{parent}[\"{escaped}\"]")
    }
}

/// Format an array index onto an existing JSONPath string (`$.items[0]`, never `$.items.[0]`).
pub fn format_json_index_segment(parent: &str, index: usize) -> String {
    format!("{parent}[{index}]")
}

/// Build a canonical JSONPath string from a list of segments.
pub fn build_json_path(segments: &[JsonPathSegment]) -> String {
    let mut path = String::from("$");
    for seg in segments {
        path = match seg {
            JsonPathSegment::Key(k) => format_json_key_segment(&path, k),
            JsonPathSegment::Index(i) => format_json_index_segment(&path, *i),
        };
    }
    path
}

fn is_simple_json_ident(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

fn escape_json_path_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    for ch in key.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// Validate strict JSON text and gather structural stats if valid.
pub fn validate_json(text: &str) -> JsonValidation {
    validate_json_ex(text, false)
}

/// Validate JSONC (comments + trailing commas allowed) and gather structural stats if valid.
pub fn validate_jsonc(text: &str) -> JsonValidation {
    validate_json_ex(text, true)
}

/// Validate JSON or JSONC text depending on `allow_jsonc`.
pub fn validate_json_ex(text: &str, allow_jsonc: bool) -> JsonValidation {
    let normalized;
    let source = if allow_jsonc {
        normalized = strip_jsonc(text);
        normalized.as_str()
    } else {
        text.strip_prefix('\u{FEFF}').unwrap_or(text)
    };
    match serde_json::from_str::<Value>(source) {
        Ok(value) => {
            let mut stats = JsonStats::default();
            collect_stats(&value, 0, &mut stats);
            JsonValidation {
                is_valid: true,
                error: None,
                stats,
            }
        }
        Err(err) => JsonValidation {
            is_valid: false,
            error: Some(JsonError::from(err)),
            stats: JsonStats::default(),
        },
    }
}

/// Format JSON text with 2-space indentation.
pub fn pretty_print_json(text: &str) -> Result<String, JsonError> {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let value: Value = serde_json::from_str(clean)?;
    serde_json::to_string_pretty(&value).map_err(JsonError::from)
}

/// Format JSONC text (stripping comments/trailing commas) with 2-space indentation.
pub fn pretty_print_jsonc(text: &str) -> Result<String, JsonError> {
    let stripped = strip_jsonc(text);
    let value: Value = serde_json::from_str(&stripped)?;
    serde_json::to_string_pretty(&value).map_err(JsonError::from)
}

/// Minify JSON text to a single compact line.
pub fn minify_json(text: &str) -> Result<String, JsonError> {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let value: Value = serde_json::from_str(clean)?;
    serde_json::to_string(&value).map_err(JsonError::from)
}

/// Minify JSONC text (stripping comments/trailing commas) to a single compact line.
pub fn minify_jsonc(text: &str) -> Result<String, JsonError> {
    let stripped = strip_jsonc(text);
    let value: Value = serde_json::from_str(&stripped)?;
    serde_json::to_string(&value).map_err(JsonError::from)
}

/// Recursively sort all JSON object keys lexicographically and pretty-print for Semantic JSON Diff.
/// Supports both strict JSON and JSONC inputs.
pub fn canonicalize_json(text: &str) -> Result<String, String> {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let value: Value = match serde_json::from_str(clean) {
        Ok(v) => v,
        Err(strict_err) => {
            let stripped = strip_jsonc(clean);
            serde_json::from_str(&stripped).map_err(|_| strict_err.to_string())?
        }
    };
    let sorted = sort_json_value(value);
    serde_json::to_string_pretty(&sorted).map_err(|e| e.to_string())
}

fn sort_json_value(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut sorted_map = Map::with_capacity(entries.len());
            for (k, v) in entries {
                sorted_map.insert(k, sort_json_value(v));
            }
            Value::Object(sorted_map)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_json_value).collect()),
        other => other,
    }
}

/// Flatten parsed JSON into indented rows up to `max_nodes` to avoid UI blowups on huge files.
pub fn flatten_json(text: &str, max_nodes: usize) -> Result<Vec<JsonTreeRow>, JsonError> {
    flatten_json_ex(text, max_nodes, false).map(|f| f.rows)
}

/// Flatten parsed JSON with full `total_nodes` and `truncated` metadata.
pub fn flatten_json_with_meta(text: &str, max_nodes: usize) -> Result<FlattenedJson, JsonError> {
    flatten_json_ex(text, max_nodes, false)
}

/// Flatten parsed JSON or JSONC into indented rows up to `max_nodes`, returning total node count
/// and whether the tree was truncated.
pub fn flatten_json_ex(
    text: &str,
    max_nodes: usize,
    allow_jsonc: bool,
) -> Result<FlattenedJson, JsonError> {
    let normalized;
    let source = if allow_jsonc {
        normalized = strip_jsonc(text);
        normalized.as_str()
    } else {
        text.strip_prefix('\u{FEFF}').unwrap_or(text)
    };
    let value: Value = serde_json::from_str(source)?;
    let total_nodes = count_nodes(&value);
    let mut rows = Vec::with_capacity(total_nodes.min(max_nodes));
    flatten_value(&value, None, "$".to_string(), 0, max_nodes, &mut rows);
    let truncated = total_nodes > rows.len();
    Ok(FlattenedJson {
        rows,
        total_nodes,
        truncated,
    })
}

fn count_nodes(value: &Value) -> usize {
    match value {
        Value::Object(map) => 1 + map.values().map(count_nodes).sum::<usize>(),
        Value::Array(items) => 1 + items.iter().map(count_nodes).sum::<usize>(),
        _ => 1,
    }
}

fn collect_stats(value: &Value, depth: usize, stats: &mut JsonStats) {
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }
    match value {
        Value::Object(map) => {
            stats.objects += 1;
            stats.keys += map.len();
            for v in map.values() {
                collect_stats(v, depth + 1, stats);
            }
        }
        Value::Array(items) => {
            stats.arrays += 1;
            for v in items {
                collect_stats(v, depth + 1, stats);
            }
        }
        Value::String(_) => stats.strings += 1,
        Value::Number(_) => stats.numbers += 1,
        Value::Bool(_) => stats.bools += 1,
        Value::Null => stats.nulls += 1,
    }
}

fn flatten_value(
    value: &Value,
    key: Option<String>,
    path: String,
    depth: usize,
    max_nodes: usize,
    out: &mut Vec<JsonTreeRow>,
) {
    if out.len() >= max_nodes {
        return;
    }

    match value {
        Value::Object(map) => {
            let raw_value = serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string());
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Object,
                preview: format!(
                    "{{ {} {} }}",
                    map.len(),
                    if map.len() == 1 { "key" } else { "keys" }
                ),
                child_count: Some(map.len()),
                path: path.clone(),
                raw_value,
            });
            for (k, v) in map {
                if out.len() >= max_nodes {
                    break;
                }
                let child_path = format_json_key_segment(&path, k);
                flatten_value(v, Some(k.clone()), child_path, depth + 1, max_nodes, out);
            }
        }
        Value::Array(items) => {
            let raw_value = serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string());
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Array,
                preview: format!(
                    "[ {} {} ]",
                    items.len(),
                    if items.len() == 1 { "item" } else { "items" }
                ),
                child_count: Some(items.len()),
                path: path.clone(),
                raw_value,
            });
            for (idx, v) in items.iter().enumerate() {
                if out.len() >= max_nodes {
                    break;
                }
                let child_path = format_json_index_segment(&path, idx);
                flatten_value(
                    v,
                    Some(format!("[{idx}]")),
                    child_path,
                    depth + 1,
                    max_nodes,
                    out,
                );
            }
        }
        Value::String(s) => {
            let truncated = if s.chars().count() > 120 {
                let prefix: String = s.chars().take(120).collect();
                format!("\"{prefix}…\"")
            } else {
                format!("\"{s}\"")
            };
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::String,
                preview: truncated,
                child_count: None,
                path,
                raw_value: s.clone(),
            });
        }
        Value::Number(n) => {
            let text = n.to_string();
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Number,
                preview: text.clone(),
                child_count: None,
                path,
                raw_value: text,
            });
        }
        Value::Bool(b) => {
            let text = b.to_string();
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Bool,
                preview: text.clone(),
                child_count: None,
                path,
                raw_value: text,
            });
        }
        Value::Null => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Null,
                preview: "null".to_string(),
                child_count: None,
                path,
                raw_value: "null".to_string(),
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PathToken {
    Descendant,
    Key(String),
    AnyKey,
    Index(usize),
    AnyIndex,
}

/// Match a `JsonTreeRow` against a user query.
///
/// Supports:
/// - JSONPath expressions: `$.items[*].id`, `$.items[0]`, `$["weird key"]`, `..email`, `..items[*].id`, `items[0]`
/// - Plain case-insensitive substring search against key, preview, raw value, and path.
pub fn matches_json_query(node: &JsonTreeRow, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }

    let is_explicit_jsonpath = trimmed.starts_with('$') || trimmed.starts_with("..");
    if let Some((anchored, tokens)) = parse_query_tokens(trimmed) {
        if let Some(node_segments) = parse_node_path_segments(&node.path) {
            let matched = if anchored {
                match_tokens(&node_segments, &tokens, 0, 0)
            } else {
                // Relative path like `items[0]` or `items[*].id`: match as a descendant suffix.
                let mut rel_tokens = Vec::with_capacity(tokens.len() + 1);
                rel_tokens.push(PathToken::Descendant);
                rel_tokens.extend(tokens);
                match_tokens(&node_segments, &rel_tokens, 0, 0)
            };
            if matched {
                return true;
            }
        }
        if is_explicit_jsonpath {
            return false;
        }
    } else if is_explicit_jsonpath {
        return false;
    }

    let needle = trimmed.to_ascii_lowercase();
    if node
        .key
        .as_deref()
        .is_some_and(|k| k.to_ascii_lowercase().contains(&needle))
    {
        return true;
    }
    if node.preview.to_ascii_lowercase().contains(&needle) {
        return true;
    }
    if !matches!(node.kind, JsonNodeKind::Object | JsonNodeKind::Array)
        && node.raw_value.to_ascii_lowercase().contains(&needle)
    {
        return true;
    }
    node.path.to_ascii_lowercase().contains(&needle)
}

/// Filter flattened JSON rows using `matches_json_query`.
pub fn query_json_rows<'a>(rows: &'a [JsonTreeRow], query: &str) -> Vec<&'a JsonTreeRow> {
    rows.iter()
        .filter(|row| matches_json_query(row, query))
        .collect()
}

fn parse_node_path_segments(path: &str) -> Option<Vec<JsonPathSegment>> {
    let rest = path.strip_prefix('$')?;
    let mut segments = Vec::new();
    let mut chars = rest.chars().peekable();

    while let Some(&ch) = chars.peek() {
        if ch == '.' {
            let _ = chars.next();
            let mut key = String::new();
            while let Some(&c) = chars.peek() {
                if c == '.' || c == '[' {
                    break;
                }
                key.push(c);
                let _ = chars.next();
            }
            if key.is_empty() {
                return None;
            }
            segments.push(JsonPathSegment::Key(key));
        } else if ch == '[' {
            let _ = chars.next();
            match chars.peek() {
                Some(&'"') | Some(&'\'') => {
                    let quote = chars.next()?;
                    let mut key = String::new();
                    let mut closed = false;
                    while let Some(c) = chars.next() {
                        if c == '\\' {
                            if let Some(esc) = chars.next() {
                                match esc {
                                    'n' => key.push('\n'),
                                    'r' => key.push('\r'),
                                    't' => key.push('\t'),
                                    other => key.push(other),
                                }
                            }
                        } else if c == quote {
                            closed = true;
                            break;
                        } else {
                            key.push(c);
                        }
                    }
                    if !closed || chars.next() != Some(']') {
                        return None;
                    }
                    segments.push(JsonPathSegment::Key(key));
                }
                _ => {
                    let mut digits = String::new();
                    while let Some(&c) = chars.peek() {
                        if c == ']' {
                            break;
                        }
                        digits.push(c);
                        let _ = chars.next();
                    }
                    if chars.next() != Some(']') {
                        return None;
                    }
                    let idx = digits.parse::<usize>().ok()?;
                    segments.push(JsonPathSegment::Index(idx));
                }
            }
        } else {
            return None;
        }
    }

    Some(segments)
}

/// Parse a JSONPath query into `(anchored_to_root, tokens)`.
fn parse_query_tokens(query: &str) -> Option<(bool, Vec<PathToken>)> {
    let mut chars = query.chars().peekable();
    let anchored = if chars.peek() == Some(&'$') {
        let _ = chars.next();
        true
    } else if query.starts_with("..") {
        true
    } else {
        // Only treat bare strings as relative JSONPath if they contain path syntax (`.`, `[`, `*`)
        // or a clean identifier.
        false
    };

    let mut tokens = Vec::new();
    while let Some(&ch) = chars.peek() {
        if ch == '.' {
            let _ = chars.next();
            if chars.peek() == Some(&'.') {
                let _ = chars.next();
                tokens.push(PathToken::Descendant);
                if chars.peek() == Some(&'[') || chars.peek().is_none() {
                    continue;
                }
            }
            if chars.peek() == Some(&'*') {
                let _ = chars.next();
                tokens.push(PathToken::AnyKey);
                continue;
            }
            let mut key = String::new();
            while let Some(&c) = chars.peek() {
                if c == '.' || c == '[' {
                    break;
                }
                key.push(c);
                let _ = chars.next();
            }
            if key.is_empty() {
                return None;
            }
            tokens.push(PathToken::Key(key));
        } else if ch == '[' {
            let _ = chars.next();
            match chars.peek() {
                Some(&'*') => {
                    let _ = chars.next();
                    if chars.next() != Some(']') {
                        return None;
                    }
                    tokens.push(PathToken::AnyIndex);
                }
                Some(&'"') | Some(&'\'') => {
                    let quote = chars.next()?;
                    let mut key = String::new();
                    let mut closed = false;
                    while let Some(c) = chars.next() {
                        if c == '\\' {
                            if let Some(esc) = chars.next() {
                                key.push(esc);
                            }
                        } else if c == quote {
                            closed = true;
                            break;
                        } else {
                            key.push(c);
                        }
                    }
                    if !closed || chars.next() != Some(']') {
                        return None;
                    }
                    tokens.push(PathToken::Key(key));
                }
                _ => {
                    let mut digits = String::new();
                    while let Some(&c) = chars.peek() {
                        if c == ']' {
                            break;
                        }
                        digits.push(c);
                        let _ = chars.next();
                    }
                    if chars.next() != Some(']') {
                        return None;
                    }
                    let idx = digits.parse::<usize>().ok()?;
                    tokens.push(PathToken::Index(idx));
                }
            }
        } else if tokens.is_empty() && !anchored {
            if ch == '*' {
                let _ = chars.next();
                tokens.push(PathToken::AnyKey);
                continue;
            }
            let mut key = String::new();
            while let Some(&c) = chars.peek() {
                if c == '.' || c == '[' {
                    break;
                }
                key.push(c);
                let _ = chars.next();
            }
            if key.is_empty() {
                return None;
            }
            tokens.push(PathToken::Key(key));
        } else {
            return None;
        }
    }

    Some((anchored, tokens))
}

fn match_tokens(segments: &[JsonPathSegment], tokens: &[PathToken], si: usize, ti: usize) -> bool {
    if ti == tokens.len() {
        return si == segments.len();
    }
    match &tokens[ti] {
        PathToken::Descendant => {
            // Skip 0 or more segments until the rest of tokens match.
            for next_si in si..=segments.len() {
                if match_tokens(segments, tokens, next_si, ti + 1) {
                    return true;
                }
            }
            false
        }
        PathToken::Key(k) => {
            matches!(segments.get(si), Some(JsonPathSegment::Key(sk)) if sk == k)
                && match_tokens(segments, tokens, si + 1, ti + 1)
        }
        PathToken::AnyKey => {
            matches!(segments.get(si), Some(JsonPathSegment::Key(_)))
                && match_tokens(segments, tokens, si + 1, ti + 1)
        }
        PathToken::Index(idx) => {
            matches!(segments.get(si), Some(JsonPathSegment::Index(s_idx)) if s_idx == idx)
                && match_tokens(segments, tokens, si + 1, ti + 1)
        }
        PathToken::AnyIndex => {
            matches!(segments.get(si), Some(JsonPathSegment::Index(_)))
                && match_tokens(segments, tokens, si + 1, ti + 1)
        }
    }
}

/// Flatten a top-level JSON array of objects (or values) into columns + rows for "View as Table".
/// Returns `None` if the input is not a valid JSON/JSONC array or is empty.
pub fn json_array_to_table(text: &str, max_rows: usize) -> Option<ParsedTableLike> {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let value: Value = serde_json::from_str(clean)
        .or_else(|_| serde_json::from_str(&strip_jsonc(clean)))
        .ok()?;
    let Value::Array(items) = value else {
        return None;
    };
    if items.is_empty() {
        return None;
    }

    let total_rows = items.len();
    let limit = items.len().min(max_rows);
    let truncated = total_rows > limit;
    let slice = &items[..limit];

    let has_objects = slice.iter().any(|v| v.is_object());
    if has_objects {
        let mut headers = Vec::new();
        let mut seen = HashSet::new();
        let mut flattened_maps: Vec<Vec<(String, String)>> = Vec::with_capacity(slice.len());

        for item in slice {
            let mut pairs = Vec::new();
            match item {
                Value::Object(_) => flatten_object_for_table(item, "", 0, &mut pairs),
                other => pairs.push(("_value".to_string(), json_value_to_cell(other))),
            }
            for (k, _) in &pairs {
                if seen.insert(k.clone()) {
                    headers.push(k.clone());
                }
            }
            flattened_maps.push(pairs);
        }

        let mut rows = Vec::with_capacity(flattened_maps.len());
        for pairs in flattened_maps {
            let mut row = vec![String::new(); headers.len()];
            for (k, v) in pairs {
                if let Some(pos) = headers.iter().position(|h| h == &k) {
                    row[pos] = v;
                }
            }
            rows.push(row);
        }

        Some(ParsedTableLike {
            headers,
            rows,
            total_rows,
            truncated,
        })
    } else if slice.iter().all(|v| v.is_array()) {
        let max_cols = slice
            .iter()
            .filter_map(|v| v.as_array().map(Vec::len))
            .max()
            .unwrap_or(0);
        let headers: Vec<String> = (1..=max_cols).map(|i| format!("Col {i}")).collect();
        let mut rows = Vec::with_capacity(slice.len());
        for item in slice {
            let mut row = vec![String::new(); max_cols];
            if let Some(arr) = item.as_array() {
                for (i, cell) in arr.iter().enumerate() {
                    row[i] = json_value_to_cell(cell);
                }
            }
            rows.push(row);
        }
        Some(ParsedTableLike {
            headers,
            rows,
            total_rows,
            truncated,
        })
    } else {
        let headers = vec!["value".to_string()];
        let rows = slice.iter().map(|v| vec![json_value_to_cell(v)]).collect();
        Some(ParsedTableLike {
            headers,
            rows,
            total_rows,
            truncated,
        })
    }
}

const MAX_TABLE_FLATTEN_DEPTH: usize = 4;

fn flatten_object_for_table(
    value: &Value,
    prefix: &str,
    depth: usize,
    out: &mut Vec<(String, String)>,
) {
    if let Value::Object(map) = value {
        if map.is_empty() && !prefix.is_empty() {
            out.push((prefix.to_string(), "{}".to_string()));
            return;
        }
        for (k, v) in map {
            let full_key = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            if v.is_object() && depth < MAX_TABLE_FLATTEN_DEPTH {
                flatten_object_for_table(v, &full_key, depth + 1, out);
            } else {
                out.push((full_key, json_value_to_cell(v)));
            }
        }
    }
}

fn json_value_to_cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

/// Parse a JSONL / NDJSON document line-by-line with pagination, invalid-line tracking,
/// flattened table columns, and per-row pretty-printable JSON.
pub fn parse_jsonl(text: &str, page: usize, page_size: usize) -> ParsedJsonl {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let rpp = page_size.max(1);
    let skip = page.saturating_mul(rpp);

    let mut invalid_lines = Vec::new();
    let mut total_lines = 0usize;
    let mut valid_count = 0usize;
    let mut page_entries: Vec<(usize, String, Value)> = Vec::new();

    for (idx, raw_line) in crate::document::split_lines_cr_aware(clean)
        .into_iter()
        .enumerate()
    {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        total_lines += 1;
        let line_number = idx + 1;
        match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => {
                if valid_count >= skip && page_entries.len() < rpp {
                    page_entries.push((line_number, raw_line.to_string(), val));
                }
                valid_count += 1;
            }
            Err(err) => {
                invalid_lines.push(JsonlInvalidLine {
                    line_number,
                    raw: raw_line.to_string(),
                    error: err.to_string(),
                });
            }
        }
    }

    let mut headers = Vec::new();
    let mut seen = HashSet::new();
    type FlattenedJsonlRow = (usize, String, String, Vec<(String, String)>);
    let mut flattened_rows: Vec<FlattenedJsonlRow> = Vec::with_capacity(page_entries.len());

    for (line_number, raw, val) in page_entries {
        let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw.clone());
        let mut pairs = Vec::new();
        match &val {
            Value::Object(_) => flatten_object_for_table(&val, "", 0, &mut pairs),
            other => pairs.push(("value".to_string(), json_value_to_cell(other))),
        }
        for (k, _) in &pairs {
            if seen.insert(k.clone()) {
                headers.push(k.clone());
            }
        }
        flattened_rows.push((line_number, raw, pretty, pairs));
    }

    let mut records = Vec::with_capacity(flattened_rows.len());
    for (line_number, raw, pretty, pairs) in flattened_rows {
        let mut cells = vec![String::new(); headers.len()];
        for (k, v) in pairs {
            if let Some(pos) = headers.iter().position(|h| h == &k) {
                cells[pos] = v;
            }
        }
        records.push(JsonlRecord {
            line_number,
            raw,
            pretty,
            cells,
        });
    }

    let truncated = valid_count > records.len();

    ParsedJsonl {
        headers,
        records,
        invalid_lines,
        total_lines,
        valid_count,
        page,
        page_size: rpp,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_pretty_and_minifies_json() {
        let raw = r#"{"name":"Filepad","tags":["fast","rust"],"ok":true,"empty":null}"#;
        let val = validate_json(raw);
        assert!(val.is_valid);
        assert_eq!(val.stats.objects, 1);
        assert_eq!(val.stats.arrays, 1);
        assert_eq!(val.stats.strings, 3);
        assert_eq!(val.stats.bools, 1);
        assert_eq!(val.stats.nulls, 1);

        let pretty = pretty_print_json(raw).expect("pretty print");
        assert!(pretty.contains('\n'));
        let mini = minify_json(&pretty).expect("minify");
        assert!(!mini.contains('\n'));
    }

    #[test]
    fn reports_line_and_column_on_broken_json() {
        let broken = "{\n  \"a\": 1,\n  \"b\": \n}";
        let val = validate_json(broken);
        assert!(!val.is_valid);
        let err = val.error.expect("error info");
        assert!(err.line >= 3);
        assert!(err.column >= 1);
    }

    #[test]
    fn flatten_respects_max_nodes() {
        let raw = r#"{"a":[1,2,3,4,5],"b":{"c":"hello"}}"#;
        let rows = flatten_json(raw, 4).expect("flatten");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].kind, JsonNodeKind::Object);
    }

    #[test]
    fn handles_empty_input_without_panicking() {
        let val = validate_json("");
        assert!(!val.is_valid);
        assert!(val.error.is_some());
    }

    #[test]
    fn strips_jsonc_comments_and_trailing_commas_preserving_strings_and_lines() {
        let jsonc = r#"{
  // line comment
  "url": "https://example.com/*not a comment*/",
  "escaped": "quote\"//still string",
  /* multi-line
     block comment */
  "items": [
    1,
    2, // trailing comma in array
  ],
  "trailing": true,
}"#;
        let stripped = strip_jsonc(jsonc);
        assert_eq!(stripped.lines().count(), jsonc.lines().count());

        let val = validate_jsonc(jsonc);
        assert!(val.is_valid, "expected valid jsonc, got {:?}", val.error);
        let parsed: Value = serde_json::from_str(&stripped).expect("valid json after strip");
        assert_eq!(parsed["url"], "https://example.com/*not a comment*/");
        assert_eq!(parsed["escaped"], "quote\"//still string");
        assert_eq!(parsed["items"][1], 2);

        let pretty = pretty_print_jsonc(jsonc).expect("pretty jsonc");
        assert!(pretty.contains("\"trailing\": true"));
        let mini = minify_jsonc(jsonc).expect("minify jsonc");
        assert!(!mini.contains('\n'));
    }

    #[test]
    fn jsonc_error_preserves_line_number_after_block_comment() {
        let broken_jsonc = "{\n/* line 2\nline 3\nline 4 */\n\"a\": 1,\n\"b\": @\n}";
        let val = validate_jsonc(broken_jsonc);
        assert!(!val.is_valid);
        let err = val.error.expect("error");
        assert_eq!(err.line, 6);
    }

    #[test]
    fn builds_correct_jsonpath_syntax_and_full_raw_value() {
        let long_str = "x".repeat(200);
        let raw = format!(r#"{{"items":[{{"id":1,"weird key":"{long_str}"}}],"a.b":true}}"#);
        let flattened = flatten_json_with_meta(&raw, 100).expect("flatten");
        assert!(!flattened.truncated);
        assert_eq!(flattened.total_nodes, flattened.rows.len());

        let paths: Vec<&str> = flattened.rows.iter().map(|r| r.path.as_str()).collect();
        assert!(paths.contains(&"$"));
        assert!(paths.contains(&"$.items"));
        assert!(paths.contains(&"$.items[0]"));
        assert!(paths.contains(&"$.items[0].id"));
        assert!(paths.contains(&"$.items[0][\"weird key\"]"));
        assert!(paths.contains(&"$[\"a.b\"]"));
        assert!(!paths.iter().any(|p| p.contains(".[")));

        let long_row = flattened
            .rows
            .iter()
            .find(|r| r.path == "$.items[0][\"weird key\"]")
            .expect("weird key row");
        assert!(long_row.preview.contains('…'));
        assert_eq!(long_row.raw_value, long_str);
        assert_eq!(long_row.raw_value.len(), 200);
    }

    #[test]
    fn flatten_with_meta_reports_total_nodes_and_truncation() {
        let raw = r#"{"a":[1,2,3,4,5],"b":{"c":"hello"}}"#;
        let f = flatten_json_with_meta(raw, 4).expect("flatten");
        assert_eq!(f.rows.len(), 4);
        assert_eq!(f.total_nodes, 9);
        assert!(f.truncated);
    }

    #[test]
    fn matches_json_query_supports_jsonpath_and_substring() {
        let raw = r#"{
            "items": [
                {"id": 10, "contact": {"email": "alice@example.com"}},
                {"id": 20, "contact": {"email": "bob@example.com"}}
            ],
            "meta": {"email": "ops@example.com"}
        }"#;
        let rows = flatten_json(raw, 100).expect("flatten");

        let ids = query_json_rows(&rows, "$.items[*].id");
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0].raw_value, "10");
        assert_eq!(ids[1].raw_value, "20");

        let emails = query_json_rows(&rows, "..email");
        assert_eq!(emails.len(), 3);

        let first_item = query_json_rows(&rows, "items[0]");
        assert!(first_item.iter().any(|r| r.path == "$.items[0]"));

        let sub = query_json_rows(&rows, "ALICE@EXAMPLE");
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].path, "$.items[0].contact.email");
    }

    #[test]
    fn converts_json_array_of_objects_to_table() {
        let raw = r#"[
            {"id": 1, "user": {"name": "Alice"}, "active": true},
            {"id": 2, "user": {"name": "Bob", "role": "admin"}, "active": false},
            {"id": 3, "user": {"name": "Carol"}, "active": null}
        ]"#;
        let table = json_array_to_table(raw, 2).expect("table");
        assert_eq!(table.total_rows, 3);
        assert!(table.truncated);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(
            table.headers,
            vec!["id", "user.name", "active", "user.role"]
        );
        assert_eq!(table.rows[0], vec!["1", "Alice", "true", ""]);
        assert_eq!(table.rows[1], vec!["2", "Bob", "false", "admin"]);

        assert!(json_array_to_table(r#"{"not":"array"}"#, 10).is_none());
    }

    #[test]
    fn parses_jsonl_with_pagination_and_invalid_lines() {
        let ndjson = "\
{\"id\":1,\"user\":{\"name\":\"Alice\"}}\n\
not valid json\n\
\n\
{\"id\":2,\"user\":{\"name\":\"Bob\"},\"role\":\"eng\"}\n\
{\"id\":3,\"user\":{\"name\":\"Carol\"}}\n";

        let p0 = parse_jsonl(ndjson, 0, 2);
        assert_eq!(p0.total_lines, 4);
        assert_eq!(p0.valid_count, 3);
        assert_eq!(p0.invalid_lines.len(), 1);
        assert_eq!(p0.invalid_lines[0].line_number, 2);
        assert_eq!(p0.records.len(), 2);
        assert!(p0.truncated);
        assert_eq!(p0.headers, vec!["id", "user.name", "role"]);
        assert_eq!(p0.records[0].line_number, 1);
        assert_eq!(p0.records[0].cells, vec!["1", "Alice", ""]);
        assert_eq!(p0.records[1].line_number, 4);
        assert_eq!(p0.records[1].cells, vec!["2", "Bob", "eng"]);
        assert!(p0.records[1].pretty.contains('\n'));

        let p1 = parse_jsonl(ndjson, 1, 2);
        assert_eq!(p1.records.len(), 1);
        assert_eq!(p1.records[0].line_number, 5);
    }

    #[test]
    fn canonicalizes_json_recursively_sorting_keys() {
        let a = r#"{"z": 1, "a": {"d": 4, "b": 2}, "m": [{"y": true, "x": false}]}"#;
        let b = r#"{"a": {"b": 2, "d": 4}, "m": [{"x": false, "y": true}], "z": 1}"#;
        let ca = canonicalize_json(a).expect("canon a");
        let cb = canonicalize_json(b).expect("canon b");
        assert_eq!(ca, cb);
        let a_pos = ca.find("\"a\"").unwrap();
        let m_pos = ca.find("\"m\"").unwrap();
        let z_pos = ca.find("\"z\"").unwrap();
        assert!(a_pos < m_pos && m_pos < z_pos);
    }
}
