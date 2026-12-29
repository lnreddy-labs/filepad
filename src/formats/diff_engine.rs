//! High-performance text diff engine and unified patch parser powered by `similar`.
//!
//! Provides:
//! - [`compute_text_diff`]: line-level diff with inline character/word change spans,
//!   dual old/new line numbers, both unified and aligned side-by-side layouts, hunk navigation
//!   indices, and optional semantic JSON/YAML canonicalization (sorted keys).
//! - [`parse_unified_patch`]: complete unified `.diff`/`.patch` parser with NO artificial
//!   line truncation and accurate dual old/new line numbers parsed from `@@ -a,b +c,d @@` headers.

use std::collections::BTreeMap;

use similar::{Algorithm, ChangeTag, TextDiff};

/// Classification of a diff row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLineKind {
    Header,
    Hunk,
    Context,
    Add,
    Remove,
}

/// Inline highlight segment within a diff row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSpan {
    pub text: String,
    pub emphasized: bool,
}

/// A single row in the unified diff view with dual old/new line numbers (1-indexed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
    pub spans: Vec<DiffSpan>,
}

/// One side (left or right) of an aligned side-by-side diff row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideCell {
    pub kind: DiffLineKind,
    pub line_no: Option<usize>,
    pub text: String,
    pub spans: Vec<DiffSpan>,
}

/// An aligned side-by-side row pairing left (old) and right (new) lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideBySideRow {
    pub left: Option<SideBySideCell>,
    pub right: Option<SideBySideCell>,
    pub is_hunk_header: bool,
    pub hunk_header: Option<String>,
}

/// Complete diff representation supporting both unified and side-by-side rendering
/// as well as hunk navigation and summary statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffDocument {
    pub left_label: String,
    pub right_label: String,
    pub semantic_mode: bool,
    pub unified_rows: Vec<DiffRow>,
    pub side_by_side_rows: Vec<SideBySideRow>,
    /// Row indices in `unified_rows` where each change hunk starts.
    pub hunk_indices: Vec<usize>,
    /// Row indices in `side_by_side_rows` where each change hunk starts.
    pub side_by_side_hunk_indices: Vec<usize>,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub equal_lines: usize,
    pub changed_hunks: usize,
}

impl DiffDocument {
    /// Returns true if there are no added or removed lines.
    pub fn is_identical(&self) -> bool {
        self.added_lines == 0 && self.removed_lines == 0
    }

    /// Returns the next hunk start row index strictly after `current_row`, wrapping around.
    pub fn next_hunk(&self, current_row: usize) -> Option<usize> {
        if self.hunk_indices.is_empty() {
            return None;
        }
        self.hunk_indices
            .iter()
            .copied()
            .find(|&idx| idx > current_row)
            .or_else(|| self.hunk_indices.first().copied())
    }

    /// Returns the previous hunk start row index strictly before `current_row`, wrapping around.
    pub fn prev_hunk(&self, current_row: usize) -> Option<usize> {
        if self.hunk_indices.is_empty() {
            return None;
        }
        self.hunk_indices
            .iter()
            .rev()
            .copied()
            .find(|&idx| idx < current_row)
            .or_else(|| self.hunk_indices.last().copied())
    }

    /// Returns the next side-by-side hunk start row index after `current_row`, wrapping around.
    pub fn next_side_by_side_hunk(&self, current_row: usize) -> Option<usize> {
        if self.side_by_side_hunk_indices.is_empty() {
            return None;
        }
        self.side_by_side_hunk_indices
            .iter()
            .copied()
            .find(|&idx| idx > current_row)
            .or_else(|| self.side_by_side_hunk_indices.first().copied())
    }

    /// Returns the previous side-by-side hunk start row index before `current_row`, wrapping around.
    pub fn prev_side_by_side_hunk(&self, current_row: usize) -> Option<usize> {
        if self.side_by_side_hunk_indices.is_empty() {
            return None;
        }
        self.side_by_side_hunk_indices
            .iter()
            .rev()
            .copied()
            .find(|&idx| idx < current_row)
            .or_else(|| self.side_by_side_hunk_indices.last().copied())
    }

    /// Export the diff as a standard unified patch string.
    pub fn to_unified_patch(&self) -> String {
        let mut out = String::new();
        let has_headers = self
            .unified_rows
            .iter()
            .any(|r| r.kind == DiffLineKind::Header);
        if !has_headers {
            out.push_str(&format!(
                "--- {}\n+++ {}\n",
                self.left_label, self.right_label
            ));
        }
        for row in &self.unified_rows {
            match row.kind {
                DiffLineKind::Header | DiffLineKind::Hunk => {
                    out.push_str(&row.text);
                    out.push('\n');
                }
                DiffLineKind::Context => {
                    out.push(' ');
                    out.push_str(&row.text);
                    out.push('\n');
                }
                DiffLineKind::Add => {
                    out.push('+');
                    out.push_str(&row.text);
                    out.push('\n');
                }
                DiffLineKind::Remove => {
                    out.push('-');
                    out.push_str(&row.text);
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// Canonicalize JSON (recursive key sorting + pretty print) or YAML (recursive key sorting)
/// when `semantic_json_yaml` is enabled. Falls back to the original text if parsing fails.
fn maybe_canonicalize(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Try JSON first (if it starts like JSON or parses cleanly as JSON).
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        let sorted = sort_json_value(val);
        if let Ok(pretty) = serde_json::to_string_pretty(&sorted) {
            return Some(pretty);
        }
    }

    // 2. Try YAML via serde_yaml_ng when it looks structured (avoid canonicalizing plain prose).
    if (trimmed.contains(':') || trimmed.starts_with("---") || trimmed.starts_with("- "))
        && let Ok(yaml_val) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(trimmed)
        && matches!(
            yaml_val,
            serde_yaml_ng::Value::Mapping(_) | serde_yaml_ng::Value::Sequence(_)
        )
    {
        let sorted = sort_yaml_value(yaml_val);
        if let Ok(canonical) = serde_yaml_ng::to_string(&sorted) {
            return Some(canonical);
        }
    }

    None
}

fn sort_json_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: BTreeMap<String, serde_json::Value> = map
                .into_iter()
                .map(|(k, v)| (k, sort_json_value(v)))
                .collect();
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sort_json_value).collect())
        }
        other => other,
    }
}

fn sort_yaml_value(value: serde_yaml_ng::Value) -> serde_yaml_ng::Value {
    match value {
        serde_yaml_ng::Value::Mapping(map) => {
            let mut entries: Vec<(String, serde_yaml_ng::Value, serde_yaml_ng::Value)> = map
                .into_iter()
                .map(|(k, v)| {
                    let sort_key = yaml_key_sort_string(&k);
                    (sort_key, sort_yaml_value(k), sort_yaml_value(v))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut out = serde_yaml_ng::Mapping::with_capacity(entries.len());
            for (_, k, v) in entries {
                out.insert(k, v);
            }
            serde_yaml_ng::Value::Mapping(out)
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            serde_yaml_ng::Value::Sequence(seq.into_iter().map(sort_yaml_value).collect())
        }
        other => other,
    }
}

fn yaml_key_sort_string(key: &serde_yaml_ng::Value) -> String {
    match key {
        serde_yaml_ng::Value::String(s) => s.clone(),
        serde_yaml_ng::Value::Number(n) => n.to_string(),
        serde_yaml_ng::Value::Bool(b) => b.to_string(),
        serde_yaml_ng::Value::Null => "null".to_string(),
        other => format!("{other:?}"),
    }
}

fn strip_line_ending(s: &str) -> &str {
    s.strip_suffix("\r\n")
        .or_else(|| s.strip_suffix('\n'))
        .or_else(|| s.strip_suffix('\r'))
        .unwrap_or(s)
}

fn spans_from_inline(values: &[(bool, &str)]) -> (String, Vec<DiffSpan>) {
    let mut full = String::new();
    let mut spans: Vec<DiffSpan> = Vec::with_capacity(values.len());
    for &(emphasized, chunk) in values {
        let cleaned = strip_line_ending(chunk);
        if cleaned.is_empty() {
            continue;
        }
        full.push_str(cleaned);
        if let Some(last) = spans.last_mut()
            && last.emphasized == emphasized
        {
            last.text.push_str(cleaned);
        } else {
            spans.push(DiffSpan {
                text: cleaned.to_string(),
                emphasized,
            });
        }
    }
    (full, spans)
}

fn flush_sbs_pair_block(
    removed: &mut Vec<SideBySideCell>,
    added: &mut Vec<SideBySideCell>,
    out: &mut Vec<SideBySideRow>,
) {
    let n = removed.len().max(added.len());
    for i in 0..n {
        let left = if i < removed.len() {
            Some(removed[i].clone())
        } else {
            None
        };
        let right = if i < added.len() {
            Some(added[i].clone())
        } else {
            None
        };
        out.push(SideBySideRow {
            left,
            right,
            is_hunk_header: false,
            hunk_header: None,
        });
    }
    removed.clear();
    added.clear();
}

/// Compute a rich line + inline word/char diff between `left` and `right`.
///
/// When `semantic_json_yaml` is `true`, valid JSON or YAML inputs are canonicalized
/// (recursively sorted object/map keys and normalized formatting) before diffing so
/// key-order or whitespace-only differences disappear.
pub fn compute_text_diff(
    left_label: &str,
    left: &str,
    right_label: &str,
    right: &str,
    semantic_json_yaml: bool,
) -> DiffDocument {
    let (left_buf, right_buf, used_semantic) = if semantic_json_yaml {
        match (maybe_canonicalize(left), maybe_canonicalize(right)) {
            (Some(l), Some(r)) => (l, r, true),
            _ => (left.to_string(), right.to_string(), false),
        }
    } else {
        (left.to_string(), right.to_string(), false)
    };

    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .diff_lines(&left_buf, &right_buf);

    let mut unified_rows: Vec<DiffRow> = Vec::new();
    let mut side_by_side_rows: Vec<SideBySideRow> = Vec::new();
    let mut hunk_indices: Vec<usize> = Vec::new();
    let mut side_by_side_hunk_indices: Vec<usize> = Vec::new();

    let mut added_lines = 0usize;
    let mut removed_lines = 0usize;
    let mut equal_lines = 0usize;
    let mut changed_hunks = 0usize;

    let mut pending_removed: Vec<SideBySideCell> = Vec::new();
    let mut pending_added: Vec<SideBySideCell> = Vec::new();

    let grouped = diff.grouped_ops(3);
    if grouped.is_empty() {
        // Identical files: emit equal lines so viewers can still render full context.
        for (idx, line) in left_buf.lines().enumerate() {
            let line_no = idx + 1;
            let text = strip_line_ending(line).to_string();
            let spans = if text.is_empty() {
                Vec::new()
            } else {
                vec![DiffSpan {
                    text: text.clone(),
                    emphasized: false,
                }]
            };
            equal_lines += 1;
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Context,
                old_line: Some(line_no),
                new_line: Some(line_no),
                text: text.clone(),
                spans: spans.clone(),
            });
            side_by_side_rows.push(SideBySideRow {
                left: Some(SideBySideCell {
                    kind: DiffLineKind::Context,
                    line_no: Some(line_no),
                    text: text.clone(),
                    spans: spans.clone(),
                }),
                right: Some(SideBySideCell {
                    kind: DiffLineKind::Context,
                    line_no: Some(line_no),
                    text,
                    spans,
                }),
                is_hunk_header: false,
                hunk_header: None,
            });
        }
    } else {
        for group in &grouped {
            let first_op = &group[0];
            let last_op = &group[group.len() - 1];
            let old_start = first_op.old_range().start;
            let old_len = last_op.old_range().end - old_start;
            let new_start = first_op.new_range().start;
            let new_len = last_op.new_range().end - new_start;

            let hunk_header = format!(
                "@@ -{},{} +{},{} @@",
                if old_len == 0 {
                    old_start
                } else {
                    old_start + 1
                },
                old_len,
                if new_len == 0 {
                    new_start
                } else {
                    new_start + 1
                },
                new_len
            );

            changed_hunks += 1;
            hunk_indices.push(unified_rows.len());
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Hunk,
                old_line: None,
                new_line: None,
                text: hunk_header.clone(),
                spans: vec![DiffSpan {
                    text: hunk_header.clone(),
                    emphasized: false,
                }],
            });

            side_by_side_hunk_indices.push(side_by_side_rows.len());
            side_by_side_rows.push(SideBySideRow {
                left: None,
                right: None,
                is_hunk_header: true,
                hunk_header: Some(hunk_header),
            });

            for op in group {
                for change in diff.iter_inline_changes(op) {
                    let (text, spans) = spans_from_inline(change.values());
                    let old_line = change.old_index().map(|i| i + 1);
                    let new_line = change.new_index().map(|i| i + 1);

                    match change.tag() {
                        ChangeTag::Equal => {
                            flush_sbs_pair_block(
                                &mut pending_removed,
                                &mut pending_added,
                                &mut side_by_side_rows,
                            );
                            equal_lines += 1;
                            unified_rows.push(DiffRow {
                                kind: DiffLineKind::Context,
                                old_line,
                                new_line,
                                text: text.clone(),
                                spans: spans.clone(),
                            });
                            side_by_side_rows.push(SideBySideRow {
                                left: Some(SideBySideCell {
                                    kind: DiffLineKind::Context,
                                    line_no: old_line,
                                    text: text.clone(),
                                    spans: spans.clone(),
                                }),
                                right: Some(SideBySideCell {
                                    kind: DiffLineKind::Context,
                                    line_no: new_line,
                                    text,
                                    spans,
                                }),
                                is_hunk_header: false,
                                hunk_header: None,
                            });
                        }
                        ChangeTag::Delete => {
                            removed_lines += 1;
                            unified_rows.push(DiffRow {
                                kind: DiffLineKind::Remove,
                                old_line,
                                new_line: None,
                                text: text.clone(),
                                spans: spans.clone(),
                            });
                            pending_removed.push(SideBySideCell {
                                kind: DiffLineKind::Remove,
                                line_no: old_line,
                                text,
                                spans,
                            });
                        }
                        ChangeTag::Insert => {
                            added_lines += 1;
                            unified_rows.push(DiffRow {
                                kind: DiffLineKind::Add,
                                old_line: None,
                                new_line,
                                text: text.clone(),
                                spans: spans.clone(),
                            });
                            pending_added.push(SideBySideCell {
                                kind: DiffLineKind::Add,
                                line_no: new_line,
                                text,
                                spans,
                            });
                        }
                    }
                }
            }
            flush_sbs_pair_block(
                &mut pending_removed,
                &mut pending_added,
                &mut side_by_side_rows,
            );
        }
    }

    DiffDocument {
        left_label: left_label.to_string(),
        right_label: right_label.to_string(),
        semantic_mode: used_semantic,
        unified_rows,
        side_by_side_rows,
        hunk_indices,
        side_by_side_hunk_indices,
        added_lines,
        removed_lines,
        equal_lines,
        changed_hunks,
    }
}

/// Parse a hunk header like `@@ -10,6 +12,8 @@ optional context` into `(old_start, new_start)`.
fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@")?;
    let end = rest.find("@@")?;
    let body = rest[..end].trim();
    let mut old_start: Option<usize> = None;
    let mut new_start: Option<usize> = None;

    for token in body.split_whitespace() {
        if let Some(stripped) = token.strip_prefix('-') {
            let num_str = stripped.split(',').next().unwrap_or(stripped);
            old_start = num_str.parse::<usize>().ok();
        } else if let Some(stripped) = token.strip_prefix('+') {
            let num_str = stripped.split(',').next().unwrap_or(stripped);
            new_start = num_str.parse::<usize>().ok();
        }
    }

    Some((old_start?, new_start?))
}

/// Compute inline highlight spans for a paired removed/added line in a parsed unified patch.
fn compute_pair_inline_spans(old_text: &str, new_text: &str) -> (Vec<DiffSpan>, Vec<DiffSpan>) {
    let diff = TextDiff::from_words(old_text, new_text);
    let mut left_spans: Vec<DiffSpan> = Vec::new();
    let mut right_spans: Vec<DiffSpan> = Vec::new();

    for change in diff.iter_all_changes() {
        let val = change.value();
        if val.is_empty() {
            continue;
        }
        match change.tag() {
            ChangeTag::Equal => {
                push_span(&mut left_spans, val, false);
                push_span(&mut right_spans, val, false);
            }
            ChangeTag::Delete => {
                push_span(&mut left_spans, val, true);
            }
            ChangeTag::Insert => {
                push_span(&mut right_spans, val, true);
            }
        }
    }

    (left_spans, right_spans)
}

fn push_span(spans: &mut Vec<DiffSpan>, text: &str, emphasized: bool) {
    if let Some(last) = spans.last_mut()
        && last.emphasized == emphasized
    {
        last.text.push_str(text);
    } else {
        spans.push(DiffSpan {
            text: text.to_string(),
            emphasized,
        });
    }
}

fn flush_patch_pair_block(
    removed: &mut Vec<(usize, SideBySideCell)>,
    added: &mut Vec<(usize, SideBySideCell)>,
    unified_rows: &mut [DiffRow],
    sbs_rows: &mut Vec<SideBySideRow>,
) {
    let pair_count = removed.len().min(added.len());
    for i in 0..pair_count {
        let (l_spans, r_spans) = compute_pair_inline_spans(&removed[i].1.text, &added[i].1.text);
        removed[i].1.spans = l_spans.clone();
        added[i].1.spans = r_spans.clone();
        if let Some(row) = unified_rows.get_mut(removed[i].0) {
            row.spans = l_spans;
        }
        if let Some(row) = unified_rows.get_mut(added[i].0) {
            row.spans = r_spans;
        }
    }

    let n = removed.len().max(added.len());
    for i in 0..n {
        let left = if i < removed.len() {
            Some(removed[i].1.clone())
        } else {
            None
        };
        let right = if i < added.len() {
            Some(added[i].1.clone())
        } else {
            None
        };
        sbs_rows.push(SideBySideRow {
            left,
            right,
            is_hunk_header: false,
            hunk_header: None,
        });
    }
    removed.clear();
    added.clear();
}

/// Parse an entire unified `.diff` / `.patch` document with NO 1,000-line truncation
/// and accurate dual old/new line numbers derived from `@@ -a,b +c,d @@` hunk headers.
pub fn parse_unified_patch(text: &str) -> DiffDocument {
    let mut left_label = String::from("a");
    let mut right_label = String::from("b");
    let mut seen_left = false;
    let mut seen_right = false;

    let mut unified_rows: Vec<DiffRow> = Vec::new();
    let mut side_by_side_rows: Vec<SideBySideRow> = Vec::new();
    let mut hunk_indices: Vec<usize> = Vec::new();
    let mut side_by_side_hunk_indices: Vec<usize> = Vec::new();

    let mut added_lines = 0usize;
    let mut removed_lines = 0usize;
    let mut equal_lines = 0usize;
    let mut changed_hunks = 0usize;

    let mut in_hunk = false;
    let mut cur_old: usize = 1;
    let mut cur_new: usize = 1;

    let mut pending_removed: Vec<(usize, SideBySideCell)> = Vec::new();
    let mut pending_added: Vec<(usize, SideBySideCell)> = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if line.starts_with("@@") {
            flush_patch_pair_block(
                &mut pending_removed,
                &mut pending_added,
                &mut unified_rows,
                &mut side_by_side_rows,
            );
            if let Some((old_s, new_s)) = parse_hunk_header(line) {
                cur_old = old_s;
                cur_new = new_s;
            }
            in_hunk = true;
            changed_hunks += 1;
            hunk_indices.push(unified_rows.len());
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Hunk,
                old_line: None,
                new_line: None,
                text: line.to_string(),
                spans: vec![DiffSpan {
                    text: line.to_string(),
                    emphasized: false,
                }],
            });
            side_by_side_hunk_indices.push(side_by_side_rows.len());
            side_by_side_rows.push(SideBySideRow {
                left: None,
                right: None,
                is_hunk_header: true,
                hunk_header: Some(line.to_string()),
            });
            continue;
        }

        let is_file_header = line.starts_with("diff --git ")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
            || line.starts_with("new file mode")
            || line.starts_with("deleted file mode")
            || line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("rename from ")
            || line.starts_with("rename to ")
            || line.starts_with("copy from ")
            || line.starts_with("copy to ")
            || line.starts_with("similarity index")
            || line.starts_with("Binary files ");

        if is_file_header {
            flush_patch_pair_block(
                &mut pending_removed,
                &mut pending_added,
                &mut unified_rows,
                &mut side_by_side_rows,
            );
            if let Some(path) = line.strip_prefix("--- ")
                && !seen_left
            {
                left_label = path.trim().to_string();
                seen_left = true;
            } else if let Some(path) = line.strip_prefix("+++ ")
                && !seen_right
            {
                right_label = path.trim().to_string();
                seen_right = true;
            }
            in_hunk = false;
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Header,
                old_line: None,
                new_line: None,
                text: line.to_string(),
                spans: vec![DiffSpan {
                    text: line.to_string(),
                    emphasized: false,
                }],
            });
            side_by_side_rows.push(SideBySideRow {
                left: None,
                right: None,
                is_hunk_header: true,
                hunk_header: Some(line.to_string()),
            });
            continue;
        }

        if !in_hunk {
            // Preamble or commit message metadata before any hunk.
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Header,
                old_line: None,
                new_line: None,
                text: line.to_string(),
                spans: vec![DiffSpan {
                    text: line.to_string(),
                    emphasized: false,
                }],
            });
            continue;
        }

        if line.starts_with('\\') {
            // `\ No newline at end of file` — metadata marker, does not advance line counters.
            flush_patch_pair_block(
                &mut pending_removed,
                &mut pending_added,
                &mut unified_rows,
                &mut side_by_side_rows,
            );
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Header,
                old_line: None,
                new_line: None,
                text: line.to_string(),
                spans: vec![DiffSpan {
                    text: line.to_string(),
                    emphasized: false,
                }],
            });
            continue;
        }

        if let Some(body) = line.strip_prefix('+') {
            let line_no = cur_new;
            cur_new = cur_new.saturating_add(1);
            added_lines += 1;
            let spans = if body.is_empty() {
                Vec::new()
            } else {
                vec![DiffSpan {
                    text: body.to_string(),
                    emphasized: false,
                }]
            };
            let row_idx = unified_rows.len();
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Add,
                old_line: None,
                new_line: Some(line_no),
                text: body.to_string(),
                spans: spans.clone(),
            });
            pending_added.push((
                row_idx,
                SideBySideCell {
                    kind: DiffLineKind::Add,
                    line_no: Some(line_no),
                    text: body.to_string(),
                    spans,
                },
            ));
        } else if let Some(body) = line.strip_prefix('-') {
            let line_no = cur_old;
            cur_old = cur_old.saturating_add(1);
            removed_lines += 1;
            let spans = if body.is_empty() {
                Vec::new()
            } else {
                vec![DiffSpan {
                    text: body.to_string(),
                    emphasized: false,
                }]
            };
            let row_idx = unified_rows.len();
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Remove,
                old_line: Some(line_no),
                new_line: None,
                text: body.to_string(),
                spans: spans.clone(),
            });
            pending_removed.push((
                row_idx,
                SideBySideCell {
                    kind: DiffLineKind::Remove,
                    line_no: Some(line_no),
                    text: body.to_string(),
                    spans,
                },
            ));
        } else {
            flush_patch_pair_block(
                &mut pending_removed,
                &mut pending_added,
                &mut unified_rows,
                &mut side_by_side_rows,
            );
            let body = line.strip_prefix(' ').unwrap_or(line);
            let old_no = cur_old;
            let new_no = cur_new;
            cur_old = cur_old.saturating_add(1);
            cur_new = cur_new.saturating_add(1);
            equal_lines += 1;
            let spans = if body.is_empty() {
                Vec::new()
            } else {
                vec![DiffSpan {
                    text: body.to_string(),
                    emphasized: false,
                }]
            };
            unified_rows.push(DiffRow {
                kind: DiffLineKind::Context,
                old_line: Some(old_no),
                new_line: Some(new_no),
                text: body.to_string(),
                spans: spans.clone(),
            });
            side_by_side_rows.push(SideBySideRow {
                left: Some(SideBySideCell {
                    kind: DiffLineKind::Context,
                    line_no: Some(old_no),
                    text: body.to_string(),
                    spans: spans.clone(),
                }),
                right: Some(SideBySideCell {
                    kind: DiffLineKind::Context,
                    line_no: Some(new_no),
                    text: body.to_string(),
                    spans,
                }),
                is_hunk_header: false,
                hunk_header: None,
            });
        }
    }

    flush_patch_pair_block(
        &mut pending_removed,
        &mut pending_added,
        &mut unified_rows,
        &mut side_by_side_rows,
    );

    DiffDocument {
        left_label,
        right_label,
        semantic_mode: false,
        unified_rows,
        side_by_side_rows,
        hunk_indices,
        side_by_side_hunk_indices,
        added_lines,
        removed_lines,
        equal_lines,
        changed_hunks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_inline_and_side_by_side_diff() {
        let left = "alpha\nbeta old\ngamma\n";
        let right = "alpha\nbeta new\ngamma\ndelta\n";
        let doc = compute_text_diff("old.txt", left, "new.txt", right, false);

        assert!(!doc.is_identical());
        assert_eq!(doc.added_lines, 2);
        assert_eq!(doc.removed_lines, 1);
        assert_eq!(doc.changed_hunks, 1);
        assert_eq!(doc.hunk_indices.len(), 1);
        assert_eq!(doc.side_by_side_hunk_indices.len(), 1);

        // Verify inline emphasis highlights the changed word ("old" vs "new").
        let rem_row = doc
            .unified_rows
            .iter()
            .find(|r| r.kind == DiffLineKind::Remove)
            .expect("removed row");
        assert_eq!(rem_row.old_line, Some(2));
        assert_eq!(rem_row.new_line, None);
        assert!(
            rem_row
                .spans
                .iter()
                .any(|s| s.emphasized && s.text.contains("old"))
        );

        let add_row = doc
            .unified_rows
            .iter()
            .find(|r| r.kind == DiffLineKind::Add && r.new_line == Some(2))
            .expect("added row");
        assert_eq!(add_row.old_line, None);
        assert!(
            add_row
                .spans
                .iter()
                .any(|s| s.emphasized && s.text.contains("new"))
        );

        // Verify side-by-side alignment pairs line 2 old & line 2 new on the same row.
        let paired = doc
            .side_by_side_rows
            .iter()
            .find(|r| {
                r.left.as_ref().is_some_and(|l| l.line_no == Some(2))
                    && r.right.as_ref().is_some_and(|rr| rr.line_no == Some(2))
            })
            .expect("paired row");
        assert_eq!(paired.left.as_ref().unwrap().kind, DiffLineKind::Remove);
        assert_eq!(paired.right.as_ref().unwrap().kind, DiffLineKind::Add);
    }

    #[test]
    fn semantic_json_diff_ignores_key_order_and_formatting() {
        let a = r#"{"b": 2, "a": {"y": true, "x": 1}}"#;
        let b = "{\n  \"a\": {\n    \"x\": 1,\n    \"y\": true\n  },\n  \"b\": 2\n}\n";

        let raw_diff = compute_text_diff("a.json", a, "b.json", b, false);
        assert!(!raw_diff.is_identical());

        let semantic_diff = compute_text_diff("a.json", a, "b.json", b, true);
        assert!(semantic_diff.semantic_mode);
        assert!(semantic_diff.is_identical());
    }

    #[test]
    fn semantic_yaml_diff_ignores_key_order() {
        let a = "z: 1\na:\n  second: 2\n  first: 1\n";
        let b = "a:\n  first: 1\n  second: 2\nz: 1\n";
        let doc = compute_text_diff("a.yaml", a, "b.yaml", b, true);
        assert!(doc.semantic_mode);
        assert!(doc.is_identical());
    }

    #[test]
    fn navigates_between_multiple_hunks() {
        let mut left = String::new();
        let mut right = String::new();
        for i in 1..=30 {
            left.push_str(&format!("line {i}\n"));
            if i == 2 || i == 25 {
                right.push_str(&format!("LINE {i} CHANGED\n"));
            } else {
                right.push_str(&format!("line {i}\n"));
            }
        }
        let doc = compute_text_diff("l", &left, "r", &right, false);
        assert_eq!(doc.changed_hunks, 2);
        assert_eq!(doc.hunk_indices.len(), 2);

        let h0 = doc.hunk_indices[0];
        let h1 = doc.hunk_indices[1];
        assert_eq!(doc.next_hunk(h0), Some(h1));
        assert_eq!(doc.next_hunk(h1), Some(h0)); // wraps
        assert_eq!(doc.prev_hunk(h1), Some(h0));
        assert_eq!(doc.prev_hunk(h0), Some(h1)); // wraps
    }

    #[test]
    fn parses_unified_patch_with_accurate_dual_line_numbers_and_no_truncation() {
        let patch = "\
diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,4 +20,5 @@ fn demo() {
 let a = 1;
-let b = 2;
+let b = 20;
+let c = 30;
 let d = 4;
";
        let doc = parse_unified_patch(patch);
        assert_eq!(doc.left_label, "a/src/lib.rs");
        assert_eq!(doc.right_label, "b/src/lib.rs");
        assert_eq!(doc.changed_hunks, 1);
        assert_eq!(doc.added_lines, 2);
        assert_eq!(doc.removed_lines, 1);
        assert_eq!(doc.equal_lines, 2);

        // Verify dual old/new line numbers inside the hunk.
        let ctx1 = doc
            .unified_rows
            .iter()
            .find(|r| r.text == "let a = 1;")
            .unwrap();
        assert_eq!(ctx1.old_line, Some(10));
        assert_eq!(ctx1.new_line, Some(20));

        let rem = doc
            .unified_rows
            .iter()
            .find(|r| r.text == "let b = 2;")
            .unwrap();
        assert_eq!(rem.old_line, Some(11));
        assert_eq!(rem.new_line, None);

        let add1 = doc
            .unified_rows
            .iter()
            .find(|r| r.text == "let b = 20;")
            .unwrap();
        assert_eq!(add1.old_line, None);
        assert_eq!(add1.new_line, Some(21));

        let add2 = doc
            .unified_rows
            .iter()
            .find(|r| r.text == "let c = 30;")
            .unwrap();
        assert_eq!(add2.new_line, Some(22));

        let ctx2 = doc
            .unified_rows
            .iter()
            .find(|r| r.text == "let d = 4;")
            .unwrap();
        assert_eq!(ctx2.old_line, Some(12));
        assert_eq!(ctx2.new_line, Some(23));
    }

    #[test]
    fn parses_large_patch_beyond_1000_lines_without_truncation() {
        let mut patch = String::from("--- a/big.txt\n+++ b/big.txt\n@@ -1,1500 +1,1500 @@\n");
        for i in 1..=1500 {
            if i % 3 == 0 {
                patch.push_str(&format!("-old line {i}\n+new line {i}\n"));
            } else {
                patch.push_str(&format!(" ctx line {i}\n"));
            }
        }
        let doc = parse_unified_patch(&patch);
        assert_eq!(doc.added_lines, 500);
        assert_eq!(doc.removed_lines, 500);
        assert_eq!(doc.equal_lines, 1000);
        assert!(doc.unified_rows.len() > 2000);
    }

    #[test]
    fn handles_empty_diffs_and_unified_patch_roundtrip() {
        let identical = compute_text_diff("a", "hello\nworld\n", "b", "hello\nworld\n", false);
        assert!(identical.is_identical());
        assert_eq!(identical.equal_lines, 2);
        assert_eq!(identical.next_hunk(0), None);
        assert_eq!(identical.prev_hunk(0), None);

        let from_empty = compute_text_diff("empty", "", "filled", "line1\nline2\n", false);
        assert_eq!(from_empty.added_lines, 2);
        assert_eq!(from_empty.removed_lines, 0);
        let exported = from_empty.to_unified_patch();
        let reparsed = parse_unified_patch(&exported);
        assert_eq!(reparsed.added_lines, 2);
        assert_eq!(reparsed.removed_lines, 0);
    }

    #[test]
    fn parses_new_file_patch_and_no_newline_marker() {
        let patch = "\
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+first
+second
\\ No newline at end of file
";
        let doc = parse_unified_patch(patch);
        assert_eq!(doc.left_label, "/dev/null");
        assert_eq!(doc.right_label, "b/new.txt");
        assert_eq!(doc.added_lines, 2);
        assert_eq!(doc.removed_lines, 0);
        let add_rows: Vec<&DiffRow> = doc
            .unified_rows
            .iter()
            .filter(|r| r.kind == DiffLineKind::Add)
            .collect();
        assert_eq!(add_rows[0].new_line, Some(1));
        assert_eq!(add_rows[1].new_line, Some(2));
    }
}
