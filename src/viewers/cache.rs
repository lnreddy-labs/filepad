use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use serde_json::Value;

use crate::document::{Document, FileKind, ViewMode};
use crate::formats::archive::{ArchiveListing, list_archive_entries};
use crate::formats::diff_engine::{DiffDocument, parse_unified_patch};
use crate::formats::image_meta::{
    ImageMetadata, read_image_metadata, read_image_metadata_from_bytes,
};
use crate::formats::json::{
    DEFAULT_JSON_MAX_NODES, JsonError, JsonNodeKind, JsonStats, JsonTreeRow, JsonValidation,
    ParsedJsonl, ParsedTableLike, format_json_index_segment, format_json_key_segment, parse_jsonl,
    strip_jsonc,
};
use crate::formats::large_file::read_file_range;
use crate::formats::log::{LogDensityBucket, ParsedLog, compute_log_density_buckets, parse_log};
use crate::formats::markdown::{
    MarkdownBlock, ParsedMarkdown, parse_markdown, parse_markdown_document,
};
use crate::formats::parquet_fmt::{ParquetPreview, inspect_parquet};
use crate::formats::search::{SearchMatch, SearchOptions, find_matches_checked};
use crate::formats::spreadsheet::{
    SpreadsheetView, inspect_spreadsheet, inspect_spreadsheet_bytes,
};
use crate::formats::sqlite::{
    SqliteFilteredTablePage, SqliteQueryResult, SqliteSchemaInfo, SqliteTableQuery,
    execute_sqlite_query, inspect_sqlite_schema, query_sqlite_table_filtered,
};
use crate::formats::structured::{
    DEFAULT_STRUCTURED_MAX_NODES, FlattenedStructuredTree, StructuredError, StructuredValidation,
    flatten_structured_tree, validate_toml, validate_xml, validate_yaml,
};
use crate::formats::table::{TableData, TableQuery, query_table, sniff_delimiter};

/// Default maximum number of documents retained simultaneously in [`ViewCache`].
pub const DEFAULT_MAX_CACHED_TABS: usize = 16;

/// Default soft byte budget across all cached viewer artifacts (~64 MiB).
pub const DEFAULT_MAX_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Default rows per page for cached CSV/TSV tables.
pub const DEFAULT_TABLE_PAGE_SIZE: usize = 300;

/// Default rows per page for cached JSONL documents.
pub const DEFAULT_JSONL_PAGE_SIZE: usize = 200;

/// Default max rows converted when projecting a JSON array as a table.
pub const DEFAULT_JSON_ARRAY_TABLE_ROWS: usize = 1_000;

/// Maximum number of distinct query/page variants retained per slot per document.
const MAX_VARIANTS_PER_SLOT: usize = 4;

/// Stamp tying a cached artifact to a specific document revision and backing file mtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DocStamp {
    revision: u64,
    disk_mtime: Option<SystemTime>,
}

fn stamp_for(doc: &Document) -> DocStamp {
    DocStamp {
        revision: doc.revision,
        disk_mtime: doc.disk_modified,
    }
}

/// Cached parsed representation of JSON/JSONC documents built in a **single** parse pass.
#[derive(Debug, Clone)]
pub struct CachedJson {
    pub validation: JsonValidation,
    pub tree: Result<Vec<JsonTreeRow>, JsonError>,
    /// Total JSON nodes in the parsed value (even when truncated).
    pub total_nodes: usize,
    /// True when `tree` was capped at `max_nodes` and more nodes exist.
    pub truncated: bool,
    /// Node budget used when flattening this entry.
    pub max_nodes: usize,
    /// True when strict JSON parsing failed but JSONC stripping succeeded.
    pub is_jsonc: bool,
    /// True when the top-level value is a non-empty array eligible for "View as Table".
    pub is_array_table_eligible: bool,
    /// Pre-built tabular projection for top-level JSON arrays (built from the same parsed DOM).
    pub array_table: Option<ParsedTableLike>,
}

impl CachedJson {
    /// Parse `text` **once** (with automatic JSONC fallback), collecting validation stats,
    /// flattened tree rows (up to `max_nodes`), total node count, and optional array-table projection.
    pub fn build(text: &str, max_nodes: usize) -> Self {
        let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        let limit = max_nodes.max(1);

        let (parsed, is_jsonc): (Result<Value, JsonError>, bool) =
            match serde_json::from_str::<Value>(clean) {
                Ok(v) => (Ok(v), false),
                Err(strict_err) => {
                    let stripped = strip_jsonc(clean);
                    if stripped != clean
                        && let Ok(v) = serde_json::from_str::<Value>(&stripped)
                    {
                        (Ok(v), true)
                    } else {
                        (Err(JsonError::from(strict_err)), false)
                    }
                }
            };

        match parsed {
            Ok(value) => {
                let mut stats = JsonStats::default();
                let mut total_nodes = 0usize;
                let mut rows = Vec::new();
                walk_and_flatten_once(
                    &value,
                    None,
                    "$".to_string(),
                    0,
                    limit,
                    &mut stats,
                    &mut total_nodes,
                    &mut rows,
                );
                let truncated = total_nodes > rows.len();
                let array_table =
                    build_array_table_from_value(&value, DEFAULT_JSON_ARRAY_TABLE_ROWS);
                let is_array_table_eligible = array_table.is_some();

                Self {
                    validation: JsonValidation {
                        is_valid: true,
                        error: None,
                        stats,
                    },
                    tree: Ok(rows),
                    total_nodes,
                    truncated,
                    max_nodes: limit,
                    is_jsonc,
                    is_array_table_eligible,
                    array_table,
                }
            }
            Err(err) => Self {
                validation: JsonValidation {
                    is_valid: false,
                    error: Some(err.clone()),
                    stats: JsonStats::default(),
                },
                tree: Err(err),
                total_nodes: 0,
                truncated: false,
                max_nodes: limit,
                is_jsonc: false,
                is_array_table_eligible: false,
                array_table: None,
            },
        }
    }

    /// Rough heap footprint estimate in bytes for cache budgeting.
    fn estimated_bytes(&self) -> usize {
        let tree_bytes = match &self.tree {
            Ok(rows) => rows
                .iter()
                .map(|r| {
                    std::mem::size_of::<JsonTreeRow>()
                        + r.key.as_ref().map_or(0, String::capacity)
                        + r.preview.capacity()
                        + r.path.capacity()
                        + r.raw_value.capacity()
                })
                .sum(),
            Err(e) => e.message.capacity(),
        };
        let table_bytes = self
            .array_table
            .as_ref()
            .map_or(0, |t| estimate_strings(&t.headers) + estimate_rows(&t.rows));
        std::mem::size_of::<Self>() + tree_bytes + table_bytes
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_and_flatten_once(
    value: &Value,
    key: Option<String>,
    path: String,
    depth: usize,
    max_nodes: usize,
    stats: &mut JsonStats,
    total_nodes: &mut usize,
    rows: &mut Vec<JsonTreeRow>,
) {
    *total_nodes += 1;
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }

    match value {
        Value::Object(map) => {
            stats.objects += 1;
            stats.keys += map.len();
            if rows.len() < max_nodes {
                let raw_value = if map.len() <= 256 {
                    serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string())
                } else {
                    format!("{{ /* {} keys */ }}", map.len())
                };
                rows.push(JsonTreeRow {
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
            }
            for (k, v) in map {
                if rows.len() < max_nodes {
                    let child_path = format_json_key_segment(&path, k);
                    walk_and_flatten_once(
                        v,
                        Some(k.clone()),
                        child_path,
                        depth + 1,
                        max_nodes,
                        stats,
                        total_nodes,
                        rows,
                    );
                } else {
                    collect_remaining_stats(v, depth + 1, stats, total_nodes);
                }
            }
        }
        Value::Array(items) => {
            stats.arrays += 1;
            if rows.len() < max_nodes {
                let raw_value = if items.len() <= 256 {
                    serde_json::to_string(value).unwrap_or_else(|_| "[]".to_string())
                } else {
                    format!("[ /* {} items */ ]", items.len())
                };
                rows.push(JsonTreeRow {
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
            }
            for (idx, v) in items.iter().enumerate() {
                if rows.len() < max_nodes {
                    let child_path = format_json_index_segment(&path, idx);
                    walk_and_flatten_once(
                        v,
                        Some(format!("[{idx}]")),
                        child_path,
                        depth + 1,
                        max_nodes,
                        stats,
                        total_nodes,
                        rows,
                    );
                } else {
                    collect_remaining_stats(v, depth + 1, stats, total_nodes);
                }
            }
        }
        Value::String(s) => {
            stats.strings += 1;
            if rows.len() < max_nodes {
                let preview = if s.chars().count() > 120 {
                    let prefix: String = s.chars().take(120).collect();
                    format!("\"{prefix}…\"")
                } else {
                    format!("\"{s}\"")
                };
                rows.push(JsonTreeRow {
                    depth,
                    key,
                    kind: JsonNodeKind::String,
                    preview,
                    child_count: None,
                    path,
                    raw_value: s.clone(),
                });
            }
        }
        Value::Number(n) => {
            stats.numbers += 1;
            if rows.len() < max_nodes {
                let text = n.to_string();
                rows.push(JsonTreeRow {
                    depth,
                    key,
                    kind: JsonNodeKind::Number,
                    preview: text.clone(),
                    child_count: None,
                    path,
                    raw_value: text,
                });
            }
        }
        Value::Bool(b) => {
            stats.bools += 1;
            if rows.len() < max_nodes {
                let text = b.to_string();
                rows.push(JsonTreeRow {
                    depth,
                    key,
                    kind: JsonNodeKind::Bool,
                    preview: text.clone(),
                    child_count: None,
                    path,
                    raw_value: text,
                });
            }
        }
        Value::Null => {
            stats.nulls += 1;
            if rows.len() < max_nodes {
                rows.push(JsonTreeRow {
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
}

fn collect_remaining_stats(
    value: &Value,
    depth: usize,
    stats: &mut JsonStats,
    total_nodes: &mut usize,
) {
    *total_nodes += 1;
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }
    match value {
        Value::Object(map) => {
            stats.objects += 1;
            stats.keys += map.len();
            for v in map.values() {
                collect_remaining_stats(v, depth + 1, stats, total_nodes);
            }
        }
        Value::Array(items) => {
            stats.arrays += 1;
            for v in items {
                collect_remaining_stats(v, depth + 1, stats, total_nodes);
            }
        }
        Value::String(_) => stats.strings += 1,
        Value::Number(_) => stats.numbers += 1,
        Value::Bool(_) => stats.bools += 1,
        Value::Null => stats.nulls += 1,
    }
}

fn build_array_table_from_value(value: &Value, max_rows: usize) -> Option<ParsedTableLike> {
    let Value::Array(items) = value else {
        return None;
    };
    if items.is_empty() {
        return None;
    }

    let total_rows = items.len();
    let limit = items.len().min(max_rows.max(1));
    let truncated = total_rows > limit;
    let slice = &items[..limit];

    let has_objects = slice.iter().any(Value::is_object);
    if has_objects {
        let mut headers = Vec::new();
        let mut seen = HashSet::new();
        let mut flattened_maps: Vec<Vec<(String, String)>> = Vec::with_capacity(slice.len());

        for item in slice {
            let mut pairs = Vec::new();
            match item {
                Value::Object(_) => flatten_object_for_table_cache(item, "", 0, &mut pairs),
                other => pairs.push(("_value".to_string(), json_value_to_cell_cache(other))),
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
    } else if slice.iter().all(Value::is_array) {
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
                    row[i] = json_value_to_cell_cache(cell);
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
        let rows = slice
            .iter()
            .map(|v| vec![json_value_to_cell_cache(v)])
            .collect();
        Some(ParsedTableLike {
            headers,
            rows,
            total_rows,
            truncated,
        })
    }
}

fn flatten_object_for_table_cache(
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
            if v.is_object() && depth < 4 {
                flatten_object_for_table_cache(v, &full_key, depth + 1, out);
            } else {
                out.push((full_key, json_value_to_cell_cache(v)));
            }
        }
    }
}

fn json_value_to_cell_cache(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(value).unwrap_or_default(),
    }
}

/// Query key for cached CSV/TSV table pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableCacheKey {
    pub delimiter: char,
    pub query: TableQuery,
    pub page: usize,
    pub rows_per_page: usize,
}

/// Query key for cached SQLite table pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlitePageCacheKey {
    pub table_name: String,
    pub query: SqliteTableQuery,
    pub page: usize,
    pub rows_per_page: usize,
}

/// Query key for cached ad-hoc SQLite query results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteQueryCacheKey {
    pub sql: String,
    pub max_rows: usize,
}

/// Query key for cached archive listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveCacheKey {
    pub offset: usize,
    pub limit: usize,
}

/// Query key for cached streaming hex pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HexStreamCacheKey {
    pub offset: u64,
    pub len: usize,
}

/// Query key for cached spreadsheet views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadsheetCacheKey {
    pub sheet_index: usize,
    pub page: usize,
    pub page_size: usize,
    pub filter: String,
    pub sort_col: Option<usize>,
    pub sort_asc: bool,
}

/// Query key for cached Parquet previews.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParquetCacheKey {
    pub page: usize,
    pub page_size: usize,
}

/// Query key for cached JSONL pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonlCacheKey {
    pub page: usize,
    pub page_size: usize,
}

/// Query key for cached document search matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCacheKey {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub use_regex: bool,
}

impl SearchCacheKey {
    pub fn new(query: &str, opts: SearchOptions) -> Self {
        Self {
            query: query.to_string(),
            case_sensitive: opts.case_sensitive,
            whole_word: opts.whole_word,
            use_regex: opts.use_regex,
        }
    }
}

/// Small LRU-ordered multi-variant slot per document for paginated/query-keyed artifacts.
#[derive(Debug)]
struct BoundedSlot<K, V> {
    entries: Vec<(DocStamp, K, V, usize)>,
    max_variants: usize,
}

impl<K, V> Default for BoundedSlot<K, V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            max_variants: MAX_VARIANTS_PER_SLOT,
        }
    }
}

impl<K: PartialEq, V> BoundedSlot<K, V> {
    fn get(&self, stamp: DocStamp, key: &K) -> Option<&V> {
        self.entries
            .iter()
            .rev()
            .find(|(s, k, _, _)| *s == stamp && k == key)
            .map(|(_, _, v, _)| v)
    }

    fn put(&mut self, stamp: DocStamp, key: K, value: V, est_bytes: usize) {
        // Drop any entries from older revisions / disk mtimes immediately.
        self.entries.retain(|(s, k, _, _)| *s == stamp && k != &key);
        self.entries.push((stamp, key, value, est_bytes));
        while self.entries.len() > self.max_variants {
            self.entries.remove(0);
        }
    }

    fn estimated_bytes(&self) -> usize {
        self.entries.iter().map(|(_, _, _, b)| *b).sum()
    }
}

#[derive(Debug, Default)]
struct DocCacheBucket {
    last_used: u64,
    json: Option<(DocStamp, CachedJson, usize)>,
    markdown: Option<(DocStamp, Vec<MarkdownBlock>, usize)>,
    rich_markdown: Option<(DocStamp, ParsedMarkdown, usize)>,
    table: BoundedSlot<TableCacheKey, TableData>,
    log: Option<(DocStamp, ParsedLog, usize)>,
    log_density: BoundedSlot<usize, Vec<LogDensityBucket>>,
    structured: Option<(DocStamp, StructuredValidation, usize)>,
    structured_tree: BoundedSlot<usize, Result<FlattenedStructuredTree, StructuredError>>,
    sqlite_schema: Option<(DocStamp, Result<SqliteSchemaInfo, String>, usize)>,
    sqlite_page: BoundedSlot<SqlitePageCacheKey, Result<SqliteFilteredTablePage, String>>,
    sqlite_query_result: BoundedSlot<SqliteQueryCacheKey, SqliteQueryResult>,
    archive_listing: BoundedSlot<ArchiveCacheKey, Result<ArchiveListing, String>>,
    image_meta: Option<(DocStamp, Option<ImageMetadata>, usize)>,
    hex_stream_page: BoundedSlot<HexStreamCacheKey, Vec<u8>>,
    spreadsheet: BoundedSlot<SpreadsheetCacheKey, Result<SpreadsheetView, String>>,
    parquet: BoundedSlot<ParquetCacheKey, Result<ParquetPreview, String>>,
    jsonl: BoundedSlot<JsonlCacheKey, ParsedJsonl>,
    diff_doc: BoundedSlot<String, DiffDocument>,
    search_matches: BoundedSlot<SearchCacheKey, Result<(Vec<SearchMatch>, bool), String>>,
}

impl DocCacheBucket {
    fn estimated_bytes(&self) -> usize {
        self.json.as_ref().map_or(0, |e| e.2)
            + self.markdown.as_ref().map_or(0, |e| e.2)
            + self.rich_markdown.as_ref().map_or(0, |e| e.2)
            + self.table.estimated_bytes()
            + self.log.as_ref().map_or(0, |e| e.2)
            + self.log_density.estimated_bytes()
            + self.structured.as_ref().map_or(0, |e| e.2)
            + self.structured_tree.estimated_bytes()
            + self.sqlite_schema.as_ref().map_or(0, |e| e.2)
            + self.sqlite_page.estimated_bytes()
            + self.sqlite_query_result.estimated_bytes()
            + self.archive_listing.estimated_bytes()
            + self.image_meta.as_ref().map_or(0, |e| e.2)
            + self.hex_stream_page.estimated_bytes()
            + self.spreadsheet.estimated_bytes()
            + self.parquet.estimated_bytes()
            + self.jsonl.estimated_bytes()
            + self.diff_doc.estimated_bytes()
            + self.search_matches.estimated_bytes()
    }
}

/// Bounded, LRU-evicted, view-mode-gated unified cache for all FilePad viewers and search results.
///
/// Keyed by `(doc.id, doc.revision, doc.disk_modified, query_key)` so no viewer performs
/// per-frame disk/DB I/O or redundant parsing inside `render()`.
#[derive(Debug)]
pub struct ViewCache {
    docs: HashMap<u64, DocCacheBucket>,
    access_clock: u64,
    max_tabs: usize,
    max_bytes: usize,
}

impl Default for ViewCache {
    fn default() -> Self {
        Self::with_limits(DEFAULT_MAX_CACHED_TABS, DEFAULT_MAX_CACHE_BYTES)
    }
}

impl ViewCache {
    /// Create a cache with explicit tab-count and approximate byte-budget caps.
    pub fn with_limits(max_tabs: usize, max_bytes: usize) -> Self {
        Self {
            docs: HashMap::new(),
            access_clock: 0,
            max_tabs: max_tabs.max(1),
            max_bytes: max_bytes.max(64 * 1024),
        }
    }

    /// Number of distinct documents currently holding cached data.
    pub fn cached_doc_count(&self) -> usize {
        self.docs.len()
    }

    /// Approximate total heap bytes currently held by this cache.
    pub fn estimated_bytes(&self) -> usize {
        self.docs
            .values()
            .map(DocCacheBucket::estimated_bytes)
            .sum()
    }

    /// Maximum number of simultaneously cached documents before LRU eviction kicks in.
    pub fn max_tabs(&self) -> usize {
        self.max_tabs
    }

    /// Soft byte budget across all cached documents.
    pub fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    /// Clear all cached entries across every document.
    pub fn clear(&mut self) {
        self.docs.clear();
    }

    /// Evict every cached artifact for `doc_id`.
    pub fn evict_doc(&mut self, doc_id: u64) {
        self.docs.remove(&doc_id);
    }

    /// Backwards-compatible alias for [`Self::evict_doc`].
    pub fn remove_doc(&mut self, doc_id: u64) {
        self.evict_doc(doc_id);
    }

    fn touch(&mut self, doc_id: u64) -> &mut DocCacheBucket {
        self.access_clock = self.access_clock.wrapping_add(1);
        let clock = self.access_clock;
        let bucket = self.docs.entry(doc_id).or_default();
        bucket.last_used = clock;
        bucket
    }

    fn evict_if_needed(&mut self, protected_doc_id: u64) {
        while self.docs.len() > self.max_tabs
            || (self.docs.len() > 1 && self.estimated_bytes() > self.max_bytes)
        {
            let victim = self
                .docs
                .iter()
                .filter(|&(&id, _)| id != protected_doc_id)
                .min_by_key(|(_, bucket)| bucket.last_used)
                .map(|(&id, _)| id);
            match victim {
                Some(id) => {
                    self.docs.remove(&id);
                }
                None => break,
            }
        }
    }

    /// Ensure primary preview artifacts are warm for `doc`.
    ///
    /// **View-mode gated**: when `doc.view_mode` is [`ViewMode::Raw`] or [`ViewMode::Hex`],
    /// skips heavy preview parsing completely so raw editing & hex browsing stay instantaneous.
    pub fn ensure_for_doc(&mut self, doc: &Document) {
        if matches!(doc.view_mode, ViewMode::Raw | ViewMode::Hex) {
            return;
        }
        self.ensure_for_doc_force(doc);
    }

    /// Unconditionally populate the default preview cache slot for `doc` regardless of `view_mode`.
    pub fn ensure_for_doc_force(&mut self, doc: &Document) {
        let stamp = stamp_for(doc);
        match doc.kind {
            FileKind::Json => {
                let stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.json.as_ref())
                    .is_none_or(|(s, _, _)| *s != stamp);
                if stale {
                    let cached = CachedJson::build(&doc.text, DEFAULT_JSON_MAX_NODES);
                    let est = cached.estimated_bytes();
                    self.touch(doc.id).json = Some((stamp, cached, est));
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Markdown => {
                let stale_legacy = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.markdown.as_ref())
                    .is_none_or(|(s, _, _)| *s != stamp);
                let stale_rich = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.rich_markdown.as_ref())
                    .is_none_or(|(s, _, _)| *s != stamp);
                if stale_legacy || stale_rich {
                    if stale_legacy {
                        let blocks = parse_markdown(&doc.text);
                        let est = blocks.len() * 128;
                        self.touch(doc.id).markdown = Some((stamp, blocks, est));
                    }
                    if stale_rich {
                        let parsed = parse_markdown_document(&doc.text);
                        let est = doc.text.len().saturating_mul(2).max(256);
                        self.touch(doc.id).rich_markdown = Some((stamp, parsed, est));
                    }
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Csv | FileKind::Tsv => {
                let delim = default_table_delimiter(doc);
                let key = TableCacheKey {
                    delimiter: delim,
                    query: TableQuery::default(),
                    page: 0,
                    rows_per_page: DEFAULT_TABLE_PAGE_SIZE,
                };
                let stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.table.get(stamp, &key))
                    .is_none();
                if stale {
                    let data = query_table(
                        &doc.text,
                        Some(delim),
                        &key.query,
                        key.page,
                        Some(key.rows_per_page),
                    );
                    let est = estimate_table_data(&data);
                    self.touch(doc.id).table.put(stamp, key, data, est);
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Log => {
                let stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.log.as_ref())
                    .is_none_or(|(s, _, _)| *s != stamp);
                if stale {
                    let parsed = parse_log(&doc.text);
                    let est = estimate_parsed_log(&parsed);
                    self.touch(doc.id).log = Some((stamp, parsed, est));
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Yaml | FileKind::Toml | FileKind::Xml => {
                let stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.structured.as_ref())
                    .is_none_or(|(s, _, _)| *s != stamp);
                if stale {
                    let validation = match doc.kind {
                        FileKind::Yaml => validate_yaml(&doc.text),
                        FileKind::Toml => validate_toml(&doc.text),
                        FileKind::Xml => validate_xml(&doc.text),
                        _ => unreachable!(),
                    };
                    let est =
                        std::mem::size_of::<StructuredValidation>() + validation.summary.capacity();
                    self.touch(doc.id).structured = Some((stamp, validation, est));
                    self.evict_if_needed(doc.id);
                }
                let tree_stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.structured_tree.get(stamp, &DEFAULT_STRUCTURED_MAX_NODES))
                    .is_none();
                if tree_stale {
                    let tree =
                        flatten_structured_tree(&doc.kind, &doc.text, DEFAULT_STRUCTURED_MAX_NODES);
                    let est = tree.as_ref().map_or(128, |t| t.nodes.len() * 160 + 128);
                    self.touch(doc.id).structured_tree.put(
                        stamp,
                        DEFAULT_STRUCTURED_MAX_NODES,
                        tree,
                        est,
                    );
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Diff => {
                let key = "unified".to_string();
                let stale = self
                    .docs
                    .get(&doc.id)
                    .and_then(|b| b.diff_doc.get(stamp, &key))
                    .is_none();
                if stale {
                    let diff = parse_unified_patch(&doc.text);
                    let est = estimate_diff_doc(&diff);
                    self.touch(doc.id).diff_doc.put(stamp, key, diff, est);
                    self.evict_if_needed(doc.id);
                }
            }
            FileKind::Sqlite => {
                let _ = self.get_or_load_sqlite_schema(doc);
            }
            FileKind::Archive => {
                let _ = self.get_or_load_archive_listing(doc, 0, 500);
            }
            FileKind::Image => {
                let _ = self.get_or_load_image_meta(doc);
            }
            _ => {}
        }
    }

    // -----------------------------------------------------------------------
    // JSON & JSONL
    // -----------------------------------------------------------------------

    pub fn get_json(&self, doc: &Document) -> Option<&CachedJson> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.json.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn put_json(&mut self, doc: &Document, cached: CachedJson) {
        let stamp = stamp_for(doc);
        let est = cached.estimated_bytes();
        self.touch(doc.id).json = Some((stamp, cached, est));
        self.evict_if_needed(doc.id);
    }

    /// Fetch or parse JSON with an explicit node budget (e.g. when clicking "Load More").
    pub fn get_or_load_json(&mut self, doc: &Document, max_nodes: usize) -> &CachedJson {
        let stamp = stamp_for(doc);
        let limit = max_nodes.max(1);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.json.as_ref())
            .is_some_and(|(s, cached, _)| {
                *s == stamp && (cached.max_nodes >= limit || !cached.truncated)
            });
        if !hit {
            let cached = CachedJson::build(&doc.text, limit);
            let est = cached.estimated_bytes();
            self.touch(doc.id).json = Some((stamp, cached, est));
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        &self.docs[&doc.id].json.as_ref().unwrap().1
    }

    pub fn get_jsonl(&self, doc: &Document, page: usize, page_size: usize) -> Option<&ParsedJsonl> {
        let stamp = stamp_for(doc);
        let key = JsonlCacheKey {
            page,
            page_size: page_size.max(1),
        };
        self.docs.get(&doc.id)?.jsonl.get(stamp, &key)
    }

    pub fn put_jsonl(
        &mut self,
        doc: &Document,
        page: usize,
        page_size: usize,
        parsed: ParsedJsonl,
    ) {
        let stamp = stamp_for(doc);
        let key = JsonlCacheKey {
            page,
            page_size: page_size.max(1),
        };
        let est = estimate_parsed_jsonl(&parsed);
        self.touch(doc.id).jsonl.put(stamp, key, parsed, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_jsonl(
        &mut self,
        doc: &Document,
        page: usize,
        page_size: usize,
    ) -> &ParsedJsonl {
        let stamp = stamp_for(doc);
        let key = JsonlCacheKey {
            page,
            page_size: page_size.max(1),
        };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.jsonl.get(stamp, &key))
            .is_some();
        if !hit {
            let parsed = parse_jsonl(&doc.text, page, key.page_size);
            let est = estimate_parsed_jsonl(&parsed);
            self.touch(doc.id).jsonl.put(stamp, key, parsed, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].jsonl.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Markdown
    // -----------------------------------------------------------------------

    pub fn get_markdown(&self, doc: &Document) -> Option<&[MarkdownBlock]> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.markdown.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data.as_slice())
    }

    pub fn get_rich_markdown(&self, doc: &Document) -> Option<&ParsedMarkdown> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.rich_markdown.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn get_or_load_rich_markdown(&mut self, doc: &Document) -> &ParsedMarkdown {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.rich_markdown.as_ref())
            .is_some_and(|(s, _, _)| *s == stamp);
        if !hit {
            let parsed = parse_markdown_document(&doc.text);
            let est = doc.text.len().saturating_mul(2).max(256);
            self.touch(doc.id).rich_markdown = Some((stamp, parsed, est));
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        &self.docs[&doc.id].rich_markdown.as_ref().unwrap().1
    }

    // -----------------------------------------------------------------------
    // Table (CSV / TSV) — full query/delimiter/page keying!
    // -----------------------------------------------------------------------

    /// Backwards-compatible getter returning the default page-0 table if cached.
    pub fn get_table(&self, doc: &Document) -> Option<&TableData> {
        let stamp = stamp_for(doc);
        let delim = default_table_delimiter(doc);
        let default_key = TableCacheKey {
            delimiter: delim,
            query: TableQuery::default(),
            page: 0,
            rows_per_page: DEFAULT_TABLE_PAGE_SIZE,
        };
        self.docs.get(&doc.id)?.table.get(stamp, &default_key)
    }

    /// Look up a cached table matching an explicit `(delimiter, query, page, rows_per_page)`.
    pub fn get_table_for_query(
        &self,
        doc: &Document,
        delimiter_override: Option<char>,
        query: &TableQuery,
        page: usize,
        rows_per_page: usize,
    ) -> Option<&TableData> {
        let stamp = stamp_for(doc);
        let delim = delimiter_override.unwrap_or_else(|| default_table_delimiter(doc));
        let key = TableCacheKey {
            delimiter: delim,
            query: query.clone(),
            page,
            rows_per_page: rows_per_page.max(1),
        };
        self.docs.get(&doc.id)?.table.get(stamp, &key)
    }

    pub fn put_table(
        &mut self,
        doc: &Document,
        delimiter: char,
        query: TableQuery,
        page: usize,
        rows_per_page: usize,
        data: TableData,
    ) {
        let stamp = stamp_for(doc);
        let key = TableCacheKey {
            delimiter,
            query,
            page,
            rows_per_page: rows_per_page.max(1),
        };
        let est = estimate_table_data(&data);
        self.touch(doc.id).table.put(stamp, key, data, est);
        self.evict_if_needed(doc.id);
    }

    /// Fetch or compute a filtered/sorted/paginated CSV/TSV table without bypassing cache.
    pub fn get_or_load_table(
        &mut self,
        doc: &Document,
        delimiter_override: Option<char>,
        query: &TableQuery,
        page: usize,
        rows_per_page: usize,
    ) -> &TableData {
        let stamp = stamp_for(doc);
        let delim = delimiter_override.unwrap_or_else(|| default_table_delimiter(doc));
        let rpp = rows_per_page.max(1);
        let key = TableCacheKey {
            delimiter: delim,
            query: query.clone(),
            page,
            rows_per_page: rpp,
        };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.table.get(stamp, &key))
            .is_some();
        if !hit {
            let data = query_table(&doc.text, Some(delim), query, page, Some(rpp));
            let est = estimate_table_data(&data);
            self.touch(doc.id).table.put(stamp, key.clone(), data, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].table.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Logs & Log Density Minimap
    // -----------------------------------------------------------------------

    pub fn get_log(&self, doc: &Document) -> Option<&ParsedLog> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.log.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn get_or_load_log(&mut self, doc: &Document) -> &ParsedLog {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.log.as_ref())
            .is_some_and(|(s, _, _)| *s == stamp);
        if !hit {
            let parsed = parse_log(&doc.text);
            let est = estimate_parsed_log(&parsed);
            self.touch(doc.id).log = Some((stamp, parsed, est));
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        &self.docs[&doc.id].log.as_ref().unwrap().1
    }

    pub fn get_log_density_buckets(
        &self,
        doc: &Document,
        num_buckets: usize,
    ) -> Option<&[LogDensityBucket]> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)?
            .log_density
            .get(stamp, &num_buckets)
            .map(Vec::as_slice)
    }

    pub fn get_or_load_log_density_buckets(
        &mut self,
        doc: &Document,
        num_buckets: usize,
    ) -> &[LogDensityBucket] {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.log_density.get(stamp, &num_buckets))
            .is_some();
        if !hit {
            let buckets = {
                let parsed = self.get_or_load_log(doc);
                compute_log_density_buckets(parsed, num_buckets)
            };
            let est = buckets.len() * std::mem::size_of::<LogDensityBucket>();
            self.touch(doc.id)
                .log_density
                .put(stamp, num_buckets, buckets, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id]
            .log_density
            .get(stamp, &num_buckets)
            .map(Vec::as_slice)
            .unwrap()
    }

    // -----------------------------------------------------------------------
    // Structured (YAML / TOML / XML)
    // -----------------------------------------------------------------------

    pub fn get_structured(&self, doc: &Document) -> Option<&StructuredValidation> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.structured.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn get_structured_tree(
        &self,
        doc: &Document,
        max_nodes: usize,
    ) -> Option<&Result<FlattenedStructuredTree, StructuredError>> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)?
            .structured_tree
            .get(stamp, &max_nodes.max(1))
    }

    pub fn get_or_load_structured_tree(
        &mut self,
        doc: &Document,
        max_nodes: usize,
    ) -> &Result<FlattenedStructuredTree, StructuredError> {
        let stamp = stamp_for(doc);
        let limit = max_nodes.max(1);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.structured_tree.get(stamp, &limit))
            .is_some();
        if !hit {
            let tree = flatten_structured_tree(&doc.kind, &doc.text, limit);
            let est = tree.as_ref().map_or(128, |t| t.nodes.len() * 160 + 128);
            self.touch(doc.id)
                .structured_tree
                .put(stamp, limit, tree, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id]
            .structured_tree
            .get(stamp, &limit)
            .unwrap()
    }

    // -----------------------------------------------------------------------
    // SQLite (schema + paginated/filtered table + ad-hoc query results)
    // -----------------------------------------------------------------------

    pub fn get_sqlite_schema(&self, doc: &Document) -> Option<&Result<SqliteSchemaInfo, String>> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.sqlite_schema.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn put_sqlite_schema(&mut self, doc: &Document, schema: Result<SqliteSchemaInfo, String>) {
        let stamp = stamp_for(doc);
        let est = estimate_sqlite_schema(&schema);
        self.touch(doc.id).sqlite_schema = Some((stamp, schema, est));
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_sqlite_schema(
        &mut self,
        doc: &Document,
    ) -> &Result<SqliteSchemaInfo, String> {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.sqlite_schema.as_ref())
            .is_some_and(|(s, _, _)| *s == stamp);
        if !hit {
            let result = match doc.path.as_deref() {
                Some(path) => inspect_sqlite_schema(path).map_err(|e| e.to_string()),
                None => Err("No SQLite database path available.".to_string()),
            };
            let est = estimate_sqlite_schema(&result);
            self.touch(doc.id).sqlite_schema = Some((stamp, result, est));
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        &self.docs[&doc.id].sqlite_schema.as_ref().unwrap().1
    }

    pub fn get_sqlite_page(
        &self,
        doc: &Document,
        table_name: &str,
        query: &SqliteTableQuery,
        page: usize,
        rows_per_page: usize,
    ) -> Option<&Result<SqliteFilteredTablePage, String>> {
        let stamp = stamp_for(doc);
        let key = SqlitePageCacheKey {
            table_name: table_name.to_string(),
            query: query.clone(),
            page,
            rows_per_page: rows_per_page.max(1),
        };
        self.docs.get(&doc.id)?.sqlite_page.get(stamp, &key)
    }

    pub fn put_sqlite_page(
        &mut self,
        doc: &Document,
        key: SqlitePageCacheKey,
        page: Result<SqliteFilteredTablePage, String>,
    ) {
        let stamp = stamp_for(doc);
        let est = estimate_sqlite_page(&page);
        self.touch(doc.id).sqlite_page.put(stamp, key, page, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_sqlite_page(
        &mut self,
        doc: &Document,
        table_name: &str,
        query: &SqliteTableQuery,
        page: usize,
        rows_per_page: usize,
    ) -> &Result<SqliteFilteredTablePage, String> {
        let stamp = stamp_for(doc);
        let rpp = rows_per_page.max(1);
        let key = SqlitePageCacheKey {
            table_name: table_name.to_string(),
            query: query.clone(),
            page,
            rows_per_page: rpp,
        };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.sqlite_page.get(stamp, &key))
            .is_some();
        if !hit {
            let result = match doc.path.as_deref() {
                Some(path) => query_sqlite_table_filtered(path, table_name, query, page, rpp)
                    .map_err(|e| e.to_string()),
                None => Err("No SQLite database path available.".to_string()),
            };
            let est = estimate_sqlite_page(&result);
            self.touch(doc.id)
                .sqlite_page
                .put(stamp, key.clone(), result, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].sqlite_page.get(stamp, &key).unwrap()
    }

    pub fn get_sqlite_query_result(
        &self,
        doc: &Document,
        sql: &str,
        max_rows: usize,
    ) -> Option<&SqliteQueryResult> {
        let stamp = stamp_for(doc);
        let key = SqliteQueryCacheKey {
            sql: sql.trim().to_string(),
            max_rows: max_rows.max(1),
        };
        self.docs.get(&doc.id)?.sqlite_query_result.get(stamp, &key)
    }

    pub fn put_sqlite_query_result(
        &mut self,
        doc: &Document,
        sql: &str,
        max_rows: usize,
        result: SqliteQueryResult,
    ) {
        let stamp = stamp_for(doc);
        let key = SqliteQueryCacheKey {
            sql: sql.trim().to_string(),
            max_rows: max_rows.max(1),
        };
        let est = estimate_sqlite_query_result(&result);
        self.touch(doc.id)
            .sqlite_query_result
            .put(stamp, key, result, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_sqlite_query_result(
        &mut self,
        doc: &Document,
        sql: &str,
        max_rows: usize,
    ) -> &SqliteQueryResult {
        let stamp = stamp_for(doc);
        let key = SqliteQueryCacheKey {
            sql: sql.trim().to_string(),
            max_rows: max_rows.max(1),
        };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.sqlite_query_result.get(stamp, &key))
            .is_some();
        if !hit {
            let result = match doc.path.as_deref() {
                Some(path) => execute_sqlite_query(path, sql, key.max_rows),
                None => SqliteQueryResult {
                    columns: Vec::new(),
                    rows: Vec::new(),
                    total_returned: 0,
                    truncated: false,
                    elapsed_ms: 0,
                    error: Some("No SQLite database path available.".to_string()),
                },
            };
            let est = estimate_sqlite_query_result(&result);
            self.touch(doc.id)
                .sqlite_query_result
                .put(stamp, key.clone(), result, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id]
            .sqlite_query_result
            .get(stamp, &key)
            .unwrap()
    }

    // -----------------------------------------------------------------------
    // Archive listings
    // -----------------------------------------------------------------------

    pub fn get_archive_listing(
        &self,
        doc: &Document,
        offset: usize,
        limit: usize,
    ) -> Option<&Result<ArchiveListing, String>> {
        let stamp = stamp_for(doc);
        let key = ArchiveCacheKey { offset, limit };
        self.docs.get(&doc.id)?.archive_listing.get(stamp, &key)
    }

    pub fn put_archive_listing(
        &mut self,
        doc: &Document,
        offset: usize,
        limit: usize,
        listing: Result<ArchiveListing, String>,
    ) {
        let stamp = stamp_for(doc);
        let key = ArchiveCacheKey { offset, limit };
        let est = estimate_archive_listing(&listing);
        self.touch(doc.id)
            .archive_listing
            .put(stamp, key, listing, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_archive_listing(
        &mut self,
        doc: &Document,
        offset: usize,
        limit: usize,
    ) -> &Result<ArchiveListing, String> {
        let stamp = stamp_for(doc);
        let key = ArchiveCacheKey { offset, limit };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.archive_listing.get(stamp, &key))
            .is_some();
        if !hit {
            let listing = match doc.path.as_deref() {
                Some(path) => list_archive_entries(path, offset, limit).map_err(|e| e.to_string()),
                None => Err("No archive file path available.".to_string()),
            };
            let est = estimate_archive_listing(&listing);
            self.touch(doc.id)
                .archive_listing
                .put(stamp, key, listing, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].archive_listing.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Image metadata
    // -----------------------------------------------------------------------

    pub fn get_image_meta(&self, doc: &Document) -> Option<&Option<ImageMetadata>> {
        let stamp = stamp_for(doc);
        self.docs
            .get(&doc.id)
            .and_then(|b| b.image_meta.as_ref())
            .filter(|(s, _, _)| *s == stamp)
            .map(|(_, data, _)| data)
    }

    pub fn put_image_meta(&mut self, doc: &Document, meta: Option<ImageMetadata>) {
        let stamp = stamp_for(doc);
        let est = estimate_image_meta(&meta);
        self.touch(doc.id).image_meta = Some((stamp, meta, est));
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_image_meta(&mut self, doc: &Document) -> &Option<ImageMetadata> {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.image_meta.as_ref())
            .is_some_and(|(s, _, _)| *s == stamp);
        if !hit {
            let meta = if let Some(bytes) = doc.in_memory_bytes.as_deref() {
                read_image_metadata_from_bytes(bytes)
            } else if !doc.raw_bytes.is_empty() {
                read_image_metadata_from_bytes(&doc.raw_bytes)
            } else if let Some(path) = doc.path.as_deref() {
                read_image_metadata(path)
            } else {
                None
            };
            let est = estimate_image_meta(&meta);
            self.touch(doc.id).image_meta = Some((stamp, meta, est));
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        &self.docs[&doc.id].image_meta.as_ref().unwrap().1
    }

    // -----------------------------------------------------------------------
    // Streaming Hex pages
    // -----------------------------------------------------------------------

    pub fn get_hex_stream_page(&self, doc: &Document, offset: u64, len: usize) -> Option<&[u8]> {
        let stamp = stamp_for(doc);
        let key = HexStreamCacheKey { offset, len };
        self.docs
            .get(&doc.id)?
            .hex_stream_page
            .get(stamp, &key)
            .map(Vec::as_slice)
    }

    pub fn put_hex_stream_page(&mut self, doc: &Document, offset: u64, len: usize, bytes: Vec<u8>) {
        let stamp = stamp_for(doc);
        let key = HexStreamCacheKey { offset, len };
        let est = bytes.capacity();
        self.touch(doc.id)
            .hex_stream_page
            .put(stamp, key, bytes, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_hex_stream_page(
        &mut self,
        doc: &Document,
        offset: u64,
        len: usize,
    ) -> Option<&[u8]> {
        let stamp = stamp_for(doc);
        let key = HexStreamCacheKey { offset, len };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.hex_stream_page.get(stamp, &key))
            .is_some();
        if !hit {
            let path = doc.path.as_deref()?;
            let bytes = read_file_range(path, offset, len).ok()?;
            let est = bytes.capacity();
            self.touch(doc.id)
                .hex_stream_page
                .put(stamp, key, bytes, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id]
            .hex_stream_page
            .get(stamp, &key)
            .map(Vec::as_slice)
    }

    // -----------------------------------------------------------------------
    // Spreadsheets (.xlsx / .xls / .xlsb / .ods)
    // -----------------------------------------------------------------------

    pub fn get_spreadsheet(
        &self,
        doc: &Document,
        key: &SpreadsheetCacheKey,
    ) -> Option<&Result<SpreadsheetView, String>> {
        let stamp = stamp_for(doc);
        self.docs.get(&doc.id)?.spreadsheet.get(stamp, key)
    }

    pub fn put_spreadsheet(
        &mut self,
        doc: &Document,
        key: SpreadsheetCacheKey,
        view: Result<SpreadsheetView, String>,
    ) {
        let stamp = stamp_for(doc);
        let est = estimate_spreadsheet(&view);
        self.touch(doc.id).spreadsheet.put(stamp, key, view, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_spreadsheet(
        &mut self,
        doc: &Document,
        key: SpreadsheetCacheKey,
    ) -> &Result<SpreadsheetView, String> {
        let stamp = stamp_for(doc);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.spreadsheet.get(stamp, &key))
            .is_some();
        if !hit {
            let result = if let Some(bytes) = doc.in_memory_bytes.as_deref() {
                inspect_spreadsheet_bytes(
                    bytes,
                    key.sheet_index,
                    key.page,
                    key.page_size.max(1),
                    &key.filter,
                    key.sort_col,
                    key.sort_asc,
                )
                .map_err(|e| e.to_string())
            } else if let Some(path) = doc.path.as_deref() {
                inspect_spreadsheet(
                    path,
                    key.sheet_index,
                    key.page,
                    key.page_size.max(1),
                    &key.filter,
                    key.sort_col,
                    key.sort_asc,
                )
                .map_err(|e| e.to_string())
            } else {
                Err("No spreadsheet path or bytes available.".to_string())
            };
            let est = estimate_spreadsheet(&result);
            self.touch(doc.id)
                .spreadsheet
                .put(stamp, key.clone(), result, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].spreadsheet.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Parquet
    // -----------------------------------------------------------------------

    pub fn get_parquet(
        &self,
        doc: &Document,
        page: usize,
        page_size: usize,
    ) -> Option<&Result<ParquetPreview, String>> {
        let stamp = stamp_for(doc);
        let key = ParquetCacheKey {
            page,
            page_size: page_size.max(1),
        };
        self.docs.get(&doc.id)?.parquet.get(stamp, &key)
    }

    pub fn put_parquet(
        &mut self,
        doc: &Document,
        page: usize,
        page_size: usize,
        preview: Result<ParquetPreview, String>,
    ) {
        let stamp = stamp_for(doc);
        let key = ParquetCacheKey {
            page,
            page_size: page_size.max(1),
        };
        let est = estimate_parquet(&preview);
        self.touch(doc.id).parquet.put(stamp, key, preview, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_parquet(
        &mut self,
        doc: &Document,
        page: usize,
        page_size: usize,
    ) -> &Result<ParquetPreview, String> {
        let stamp = stamp_for(doc);
        let key = ParquetCacheKey {
            page,
            page_size: page_size.max(1),
        };
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.parquet.get(stamp, &key))
            .is_some();
        if !hit {
            let result = match doc.path.as_deref() {
                Some(path) => inspect_parquet(path, page, key.page_size).map_err(|e| e.to_string()),
                None => Err("No Parquet file path available.".to_string()),
            };
            let est = estimate_parquet(&result);
            self.touch(doc.id).parquet.put(stamp, key, result, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].parquet.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Diff documents
    // -----------------------------------------------------------------------

    pub fn get_diff_doc(&self, doc: &Document, query_key: &str) -> Option<&DiffDocument> {
        let stamp = stamp_for(doc);
        let key = query_key.to_string();
        self.docs.get(&doc.id)?.diff_doc.get(stamp, &key)
    }

    pub fn put_diff_doc(
        &mut self,
        doc: &Document,
        query_key: impl Into<String>,
        diff: DiffDocument,
    ) {
        let stamp = stamp_for(doc);
        let key = query_key.into();
        let est = estimate_diff_doc(&diff);
        self.touch(doc.id).diff_doc.put(stamp, key, diff, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_diff_doc<F>(
        &mut self,
        doc: &Document,
        query_key: &str,
        build: F,
    ) -> &DiffDocument
    where
        F: FnOnce() -> DiffDocument,
    {
        let stamp = stamp_for(doc);
        let key = query_key.to_string();
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.diff_doc.get(stamp, &key))
            .is_some();
        if !hit {
            let diff = build();
            let est = estimate_diff_doc(&diff);
            self.touch(doc.id)
                .diff_doc
                .put(stamp, key.clone(), diff, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].diff_doc.get(stamp, &key).unwrap()
    }

    // -----------------------------------------------------------------------
    // Search matches (keyed by (doc_id, revision, query, SearchOptions))
    // -----------------------------------------------------------------------

    pub fn get_search_matches(
        &self,
        doc: &Document,
        query: &str,
        opts: SearchOptions,
    ) -> Option<&Result<(Vec<SearchMatch>, bool), String>> {
        let stamp = stamp_for(doc);
        let key = SearchCacheKey::new(query, opts);
        self.docs.get(&doc.id)?.search_matches.get(stamp, &key)
    }

    pub fn put_search_matches(
        &mut self,
        doc: &Document,
        query: &str,
        opts: SearchOptions,
        result: Result<(Vec<SearchMatch>, bool), String>,
    ) {
        let stamp = stamp_for(doc);
        let key = SearchCacheKey::new(query, opts);
        let est = estimate_search_matches(&result);
        self.touch(doc.id)
            .search_matches
            .put(stamp, key, result, est);
        self.evict_if_needed(doc.id);
    }

    pub fn get_or_load_search_matches(
        &mut self,
        doc: &Document,
        query: &str,
        opts: SearchOptions,
    ) -> &Result<(Vec<SearchMatch>, bool), String> {
        let stamp = stamp_for(doc);
        let key = SearchCacheKey::new(query, opts);
        let hit = self
            .docs
            .get(&doc.id)
            .and_then(|b| b.search_matches.get(stamp, &key))
            .is_some();
        if !hit {
            let result = find_matches_checked(&doc.text, query, opts);
            let est = estimate_search_matches(&result);
            self.touch(doc.id)
                .search_matches
                .put(stamp, key.clone(), result, est);
            self.evict_if_needed(doc.id);
        } else {
            self.touch(doc.id);
        }
        self.docs[&doc.id].search_matches.get(stamp, &key).unwrap()
    }
}

fn default_table_delimiter(doc: &Document) -> char {
    if doc.kind == FileKind::Tsv {
        '\t'
    } else {
        sniff_delimiter(&doc.text)
    }
}

fn estimate_strings(items: &[String]) -> usize {
    items
        .iter()
        .map(|s| std::mem::size_of::<String>() + s.capacity())
        .sum()
}

fn estimate_rows(rows: &[Vec<String>]) -> usize {
    rows.iter()
        .map(|r| std::mem::size_of::<Vec<String>>() + estimate_strings(r))
        .sum()
}

fn estimate_table_data(data: &TableData) -> usize {
    std::mem::size_of::<TableData>()
        + estimate_strings(&data.headers)
        + estimate_rows(&data.rows)
        + data.stats.len() * std::mem::size_of::<crate::formats::ColumnStats>()
}

fn estimate_parsed_log(log: &ParsedLog) -> usize {
    std::mem::size_of::<ParsedLog>()
        + log
            .lines
            .iter()
            .map(|l| {
                std::mem::size_of::<crate::formats::LogLine>()
                    + l.text.capacity()
                    + l.timestamp.as_ref().map_or(0, String::capacity)
                    + l.structured_message.as_ref().map_or(0, String::capacity)
                    + l.structured_fields.len() * 48
            })
            .sum::<usize>()
}

fn estimate_parsed_jsonl(jsonl: &ParsedJsonl) -> usize {
    std::mem::size_of::<ParsedJsonl>()
        + estimate_strings(&jsonl.headers)
        + jsonl
            .records
            .iter()
            .map(|r| {
                std::mem::size_of::<crate::formats::json::JsonlRecord>()
                    + r.raw.capacity()
                    + r.pretty.capacity()
                    + estimate_strings(&r.cells)
            })
            .sum::<usize>()
        + jsonl.invalid_lines.len() * 96
}

fn estimate_sqlite_schema(schema: &Result<SqliteSchemaInfo, String>) -> usize {
    match schema {
        Ok(s) => {
            std::mem::size_of::<SqliteSchemaInfo>()
                + s.tables.len() * 512
                + (s.views.len() + s.indexes.len() + s.triggers.len()) * 256
        }
        Err(e) => e.capacity() + 32,
    }
}

fn estimate_sqlite_page(page: &Result<SqliteFilteredTablePage, String>) -> usize {
    match page {
        Ok(p) => {
            std::mem::size_of::<SqliteFilteredTablePage>()
                + p.table_name.capacity()
                + estimate_strings(&p.columns)
                + estimate_rows(&p.rows)
        }
        Err(e) => e.capacity() + 32,
    }
}

fn estimate_sqlite_query_result(res: &SqliteQueryResult) -> usize {
    std::mem::size_of::<SqliteQueryResult>()
        + estimate_strings(&res.columns)
        + estimate_rows(&res.rows)
        + res.error.as_ref().map_or(0, String::capacity)
}

fn estimate_archive_listing(listing: &Result<ArchiveListing, String>) -> usize {
    match listing {
        Ok(l) => {
            std::mem::size_of::<ArchiveListing>()
                + l.entries
                    .iter()
                    .map(|e| {
                        std::mem::size_of::<crate::formats::ArchiveEntry>() + e.name.capacity()
                    })
                    .sum::<usize>()
        }
        Err(e) => e.capacity() + 32,
    }
}

fn estimate_image_meta(meta: &Option<ImageMetadata>) -> usize {
    match meta {
        Some(m) => {
            std::mem::size_of::<ImageMetadata>() + m.format.capacity() + m.text_entries.len() * 64
        }
        None => 16,
    }
}

fn estimate_spreadsheet(view: &Result<SpreadsheetView, String>) -> usize {
    match view {
        Ok(v) => {
            std::mem::size_of::<SpreadsheetView>()
                + estimate_strings(&v.sheet_names)
                + estimate_strings(&v.headers)
                + estimate_rows(&v.rows)
        }
        Err(e) => e.capacity() + 32,
    }
}

fn estimate_parquet(preview: &Result<ParquetPreview, String>) -> usize {
    match preview {
        Ok(p) => {
            std::mem::size_of::<ParquetPreview>()
                + estimate_strings(&p.headers)
                + estimate_rows(&p.rows)
                + p.schema.len() * 128
        }
        Err(e) => e.capacity() + 32,
    }
}

fn estimate_diff_doc(diff: &DiffDocument) -> usize {
    std::mem::size_of::<DiffDocument>()
        + diff.unified_rows.len() * 96
        + diff.side_by_side_rows.len() * 128
}

fn estimate_search_matches(res: &Result<(Vec<SearchMatch>, bool), String>) -> usize {
    match res {
        Ok((matches, _)) => matches
            .iter()
            .map(|m| std::mem::size_of::<SearchMatch>() + m.line_text.capacity())
            .sum(),
        Err(e) => e.capacity() + 32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Encoding, LineEnding};

    fn make_doc(id: u64, kind: FileKind, text: &str, view_mode: ViewMode) -> Document {
        let mut doc = Document::from_parts(
            id,
            None,
            text.as_bytes().to_vec(),
            text.to_string(),
            kind,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        doc.view_mode = view_mode;
        doc
    }

    #[test]
    fn view_mode_gating_skips_raw_and_hex() {
        let mut cache = ViewCache::default();
        let mut doc = make_doc(1, FileKind::Json, r#"{"a": 1, "b": [1, 2]}"#, ViewMode::Raw);

        cache.ensure_for_doc(&doc);
        assert!(cache.get_json(&doc).is_none());

        doc.view_mode = ViewMode::Hex;
        cache.ensure_for_doc(&doc);
        assert!(cache.get_json(&doc).is_none());

        doc.view_mode = ViewMode::Preview;
        cache.ensure_for_doc(&doc);
        let cached = cache.get_json(&doc).expect("preview mode populates cache");
        assert!(cached.validation.is_valid);
        assert!(!cached.is_jsonc);
        assert_eq!(cached.total_nodes, 5);
    }

    #[test]
    fn single_parse_json_supports_jsonc_and_array_table() {
        let jsonc =
            "// comment\n[{\"id\": 1, \"name\": \"Alice\",}, {\"id\": 2, \"name\": \"Bob\"}]\n";
        let cached = CachedJson::build(jsonc, 100);
        assert!(cached.validation.is_valid);
        assert!(cached.is_jsonc);
        assert!(cached.is_array_table_eligible);
        let tbl = cached.array_table.as_ref().expect("array table built");
        assert_eq!(tbl.headers, vec!["id", "name"]);
        assert_eq!(tbl.rows.len(), 2);
        let rows = cached.tree.as_ref().unwrap();
        assert_eq!(rows[0].path, "$");
        assert_eq!(rows[1].path, "$[0]");
        assert_eq!(rows[2].path, "$[0].id");
    }

    #[test]
    fn lru_eviction_enforces_max_tabs() {
        let mut cache = ViewCache::with_limits(2, DEFAULT_MAX_CACHE_BYTES);
        let d1 = make_doc(1, FileKind::Json, r#"{"n": 1}"#, ViewMode::Preview);
        let d2 = make_doc(2, FileKind::Json, r#"{"n": 2}"#, ViewMode::Preview);
        let d3 = make_doc(3, FileKind::Json, r#"{"n": 3}"#, ViewMode::Preview);

        cache.ensure_for_doc(&d1);
        cache.ensure_for_doc(&d2);
        // Touch d1 so d2 becomes least recently used.
        let _ = cache.get_or_load_json(&d1, 100);
        cache.ensure_for_doc(&d3);

        assert_eq!(cache.cached_doc_count(), 2);
        assert!(cache.get_json(&d1).is_some());
        assert!(cache.get_json(&d2).is_none());
        assert!(cache.get_json(&d3).is_some());
    }

    #[test]
    fn table_and_search_slots_cache_across_pages_and_options() {
        let mut cache = ViewCache::default();
        let csv = "id,name\n2,Bob\n1,Alice\n3,Carol\n";
        let doc = make_doc(10, FileKind::Csv, csv, ViewMode::Preview);

        let q = TableQuery {
            sort: Some((0, true)),
            ..TableQuery::default()
        };
        let p0 = cache.get_or_load_table(&doc, Some(','), &q, 0, 2).clone();
        assert_eq!(p0.rows.len(), 2);
        assert_eq!(p0.rows[0][1], "Alice");
        assert!(
            cache
                .get_table_for_query(&doc, Some(','), &q, 0, 2)
                .is_some()
        );

        let p1 = cache.get_or_load_table(&doc, Some(','), &q, 1, 2).clone();
        assert_eq!(p1.rows.len(), 1);
        assert_eq!(p1.rows[0][1], "Carol");
        // Both page 0 and page 1 remain warm!
        assert!(
            cache
                .get_table_for_query(&doc, Some(','), &q, 0, 2)
                .is_some()
        );
        assert!(
            cache
                .get_table_for_query(&doc, Some(','), &q, 1, 2)
                .is_some()
        );

        let opts = SearchOptions {
            case_sensitive: false,
            whole_word: false,
            use_regex: false,
        };
        let (hits, truncated) = cache
            .get_or_load_search_matches(&doc, "alice", opts)
            .as_ref()
            .unwrap();
        assert!(!truncated);
        assert_eq!(hits.len(), 1);
        assert!(cache.get_search_matches(&doc, "alice", opts).is_some());

        cache.evict_doc(doc.id);
        assert_eq!(cache.cached_doc_count(), 0);
    }

    #[test]
    fn disk_mtime_change_invalidates_metadata_and_sqlite_cache() {
        use std::time::{Duration, UNIX_EPOCH};

        let mut cache = ViewCache::default();
        // Minimal valid 1x1 PNG header (24+ bytes).
        let mut png_bytes = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, // PNG sig
            0x00, 0x00, 0x00, 0x0D, // IHDR length
            b'I', b'H', b'D', b'R', // IHDR
            0x00, 0x00, 0x00, 0x10, // width = 16
            0x00, 0x00, 0x00, 0x20, // height = 32
            8, 6, 0, 0, 0, // bit depth 8, RGBA
        ];
        png_bytes.extend_from_slice(&[0, 0, 0, 0]);

        let mut doc = make_doc(42, FileKind::Image, "", ViewMode::Preview);
        doc.in_memory_bytes = Some(png_bytes);
        doc.disk_modified = Some(UNIX_EPOCH + Duration::from_secs(1000));

        let meta = cache
            .get_or_load_image_meta(&doc)
            .as_ref()
            .expect("image meta parsed");
        assert_eq!(meta.width, 16);
        assert_eq!(meta.height, 32);
        assert!(cache.get_image_meta(&doc).is_some());

        // Advancing disk_modified invalidates the cached metadata automatically.
        doc.disk_modified = Some(UNIX_EPOCH + Duration::from_secs(2000));
        assert!(cache.get_image_meta(&doc).is_none());
    }

    #[test]
    fn jsonl_and_diff_slots_cache_cleanly() {
        let mut cache = ViewCache::default();
        let jsonl_doc = make_doc(
            50,
            FileKind::Json,
            "{\"id\":1,\"name\":\"a\"}\nnot-json\n{\"id\":2,\"name\":\"b\"}\n",
            ViewMode::Preview,
        );
        let parsed = cache.get_or_load_jsonl(&jsonl_doc, 0, 50);
        assert_eq!(parsed.valid_count, 2);
        assert_eq!(parsed.invalid_lines.len(), 1);
        assert!(cache.get_jsonl(&jsonl_doc, 0, 50).is_some());

        let diff_doc = make_doc(
            51,
            FileKind::Diff,
            "--- a.txt\n+++ b.txt\n@@ -1,1 +1,1 @@\n-old\n+new\n",
            ViewMode::Preview,
        );
        cache.ensure_for_doc(&diff_doc);
        let diff = cache
            .get_diff_doc(&diff_doc, "unified")
            .expect("diff cached");
        assert_eq!(diff.added_lines, 1);
        assert_eq!(diff.removed_lines, 1);
    }
}
