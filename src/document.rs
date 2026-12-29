use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use ropey::Rope;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Bound;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

/// Maximum number of undo snapshots retained per document.
pub const MAX_UNDO_HISTORY: usize = 200;

/// Time window within which consecutive character edits on the same line coalesce.
pub const UNDO_COALESCE_WINDOW: Duration = Duration::from_secs(1);

/// File size threshold (10 MB) above which a large-file warning is attached.
pub const LARGE_FILE_WARNING_BYTES: usize = 10 * 1024 * 1024;

/// Classification of an edit for undo coalescing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    InsertChar,
    DeleteChar,
    Other,
}

/// Saved text and cursor state for undo/redo history.
#[derive(Debug, Clone)]
pub struct EditSnapshot {
    pub text: String,
    pub line_ending: LineEnding,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub prev_revision: u64,
}

/// Incremental text edit delta for O(1)-memory undo/redo.
#[derive(Debug, Clone)]
pub struct UndoOp {
    pub byte_offset: usize,
    pub removed: String,
    pub inserted: String,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub prev_revision: u64,
}

/// Entry stored on the undo or redo stack (either a full snapshot or an incremental delta).
#[derive(Debug, Clone)]
pub enum UndoEntry {
    Snapshot(EditSnapshot),
    Delta(UndoOp),
}

/// Split text into lines handling CRLF (`\r\n`), pure CR (`\r`), and LF (`\n`).
///
/// Always includes the final empty line `""` when `text` ends with a line terminator
/// (`\n`, `\r\n`, or `\r`) so pressing Enter at EOF renders the new line and caret.
pub fn split_lines_cr_aware(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            lines.push(&text[start..i]);
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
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

/// Zero-allocation line count matching `split_lines_cr_aware(text).len()`.
pub fn count_lines_cr_aware(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 1usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            count += 1;
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
        } else if bytes[i] == b'\n' {
            count += 1;
            i += 1;
        } else {
            i += 1;
        }
    }
    count
}

fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn strip_line_ending(s: &str) -> &str {
    if let Some(stripped) = s.strip_suffix("\r\n") {
        stripped
    } else if let Some(stripped) = s.strip_suffix('\n') {
        stripped
    } else if let Some(stripped) = s.strip_suffix('\r') {
        stripped
    } else {
        s
    }
}

fn compute_minimal_delta(old_text: &str, new_text: &str) -> (usize, String, String) {
    let old_bytes = old_text.as_bytes();
    let new_bytes = new_text.as_bytes();
    let min_len = old_bytes.len().min(new_bytes.len());

    let mut prefix = 0usize;
    while prefix < min_len && old_bytes[prefix] == new_bytes[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old_text.is_char_boundary(prefix) || !new_text.is_char_boundary(prefix)) {
        prefix -= 1;
    }

    let mut suffix = 0usize;
    while suffix < (min_len - prefix)
        && old_bytes[old_bytes.len() - 1 - suffix] == new_bytes[new_bytes.len() - 1 - suffix]
    {
        suffix += 1;
    }
    while suffix > 0
        && (!old_text.is_char_boundary(old_bytes.len() - suffix)
            || !new_text.is_char_boundary(new_bytes.len() - suffix))
    {
        suffix -= 1;
    }

    let old_end = old_bytes.len() - suffix;
    let new_end = new_bytes.len() - suffix;
    (
        prefix,
        old_text[prefix..old_end].to_string(),
        new_text[prefix..new_end].to_string(),
    )
}

/// Detected or user-selected format category for a document.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum FileKind {
    #[default]
    PlainText,
    Code(String),
    Markdown,
    Json,
    Csv,
    Tsv,
    Yaml,
    Toml,
    Xml,
    Diff,
    Log,
    Image,
    Archive,
    Sqlite,
    Binary,
}

impl FileKind {
    /// Human-readable label for status bar and menus.
    pub fn label(&self) -> String {
        match self {
            FileKind::PlainText => "Plain Text".to_string(),
            FileKind::Code(lang) => lang.clone(),
            FileKind::Markdown => "Markdown".to_string(),
            FileKind::Json => "JSON".to_string(),
            FileKind::Csv => "CSV".to_string(),
            FileKind::Tsv => "TSV".to_string(),
            FileKind::Yaml => "YAML".to_string(),
            FileKind::Toml => "TOML".to_string(),
            FileKind::Xml => "XML".to_string(),
            FileKind::Diff => "Diff".to_string(),
            FileKind::Log => "Log".to_string(),
            FileKind::Image => "Image".to_string(),
            FileKind::Archive => "Archive".to_string(),
            FileKind::Sqlite => "SQLite".to_string(),
            FileKind::Binary => "Binary".to_string(),
        }
    }

    /// Short uppercase badge label for tabs.
    pub fn short_badge(&self) -> String {
        match self {
            FileKind::PlainText => "TXT".to_string(),
            FileKind::Code(lang) => match lang.to_ascii_lowercase().as_str() {
                "rust" => "RS".to_string(),
                "javascript" => "JS".to_string(),
                "typescript" => "TS".to_string(),
                "python" => "PY".to_string(),
                "html" => "HTML".to_string(),
                "css" => "CSS".to_string(),
                "sql" => "SQL".to_string(),
                "shell" | "bash" => "SH".to_string(),
                "go" => "GO".to_string(),
                "java" => "JAVA".to_string(),
                "c" => "C".to_string(),
                "cpp" | "c++" => "CPP".to_string(),
                other => other
                    .chars()
                    .take(4)
                    .collect::<String>()
                    .to_ascii_uppercase(),
            },
            FileKind::Markdown => "MD".to_string(),
            FileKind::Json => "JSON".to_string(),
            FileKind::Csv => "CSV".to_string(),
            FileKind::Tsv => "TSV".to_string(),
            FileKind::Yaml => "YAML".to_string(),
            FileKind::Toml => "TOML".to_string(),
            FileKind::Xml => "XML".to_string(),
            FileKind::Diff => "DIFF".to_string(),
            FileKind::Log => "LOG".to_string(),
            FileKind::Image => "IMG".to_string(),
            FileKind::Archive => "ZIP".to_string(),
            FileKind::Sqlite => "SQL".to_string(),
            FileKind::Binary => "BIN".to_string(),
        }
    }

    pub fn is_binary(&self) -> bool {
        matches!(
            self,
            FileKind::Binary | FileKind::Image | FileKind::Archive | FileKind::Sqlite
        )
    }

    pub fn is_structured(&self) -> bool {
        matches!(
            self,
            FileKind::Json
                | FileKind::Csv
                | FileKind::Tsv
                | FileKind::Yaml
                | FileKind::Toml
                | FileKind::Xml
        )
    }

    pub fn supports_preview(&self) -> bool {
        matches!(
            self,
            FileKind::Markdown
                | FileKind::Json
                | FileKind::Csv
                | FileKind::Tsv
                | FileKind::Log
                | FileKind::Yaml
                | FileKind::Toml
                | FileKind::Xml
                | FileKind::Diff
                | FileKind::Image
                | FileKind::Archive
                | FileKind::Sqlite
        )
    }

    pub fn default_view_mode(&self) -> ViewMode {
        match self {
            FileKind::Binary => ViewMode::Hex,
            FileKind::Csv
            | FileKind::Tsv
            | FileKind::Log
            | FileKind::Diff
            | FileKind::Image
            | FileKind::Archive
            | FileKind::Sqlite => ViewMode::Preview,
            FileKind::Markdown | FileKind::Json => ViewMode::Split,
            _ => ViewMode::Raw,
        }
    }
}

/// Supported text character encodings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

impl Encoding {
    pub const ALL: [Encoding; 5] = [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Windows1252,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Windows1252 => "Windows-1252",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Encoding::Utf8 => Encoding::Utf8Bom,
            Encoding::Utf8Bom => Encoding::Utf16Le,
            Encoding::Utf16Le => Encoding::Utf16Be,
            Encoding::Utf16Be => Encoding::Windows1252,
            Encoding::Windows1252 => Encoding::Utf8,
        }
    }

    /// Decode raw bytes using the specified encoding.
    /// Returns `(decoded_text, had_replacement_errors)`.
    pub fn decode(bytes: &[u8], encoding: Encoding) -> (String, bool) {
        match encoding {
            Encoding::Utf8 => {
                let (cow, had_errors) = encoding_rs::UTF_8.decode_without_bom_handling(bytes);
                (cow.into_owned(), had_errors)
            }
            Encoding::Utf8Bom => {
                let stripped = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
                let (cow, had_errors) = encoding_rs::UTF_8.decode_without_bom_handling(stripped);
                (cow.into_owned(), had_errors)
            }
            Encoding::Utf16Le => {
                let stripped = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
                let (cow, had_errors) = UTF_16LE.decode_without_bom_handling(stripped);
                (cow.into_owned(), had_errors)
            }
            Encoding::Utf16Be => {
                let stripped = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
                let (cow, had_errors) = UTF_16BE.decode_without_bom_handling(stripped);
                (cow.into_owned(), had_errors)
            }
            Encoding::Windows1252 => {
                let (cow, _, had_errors) = WINDOWS_1252.decode(bytes);
                (cow.into_owned(), had_errors)
            }
        }
    }

    /// Encode text into raw bytes using the specified encoding (including BOM where appropriate).
    pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
        match encoding {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf8Bom => {
                let mut out = Vec::with_capacity(3 + text.len());
                out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
                out.extend_from_slice(text.as_bytes());
                out
            }
            Encoding::Utf16Le => {
                let mut out = Vec::with_capacity(2 + text.len() * 2);
                out.extend_from_slice(&[0xFF, 0xFE]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_le_bytes());
                }
                out
            }
            Encoding::Utf16Be => {
                let mut out = Vec::with_capacity(2 + text.len() * 2);
                out.extend_from_slice(&[0xFE, 0xFF]);
                for unit in text.encode_utf16() {
                    out.extend_from_slice(&unit.to_be_bytes());
                }
                out
            }
            Encoding::Windows1252 => {
                let (cow, _, _) = WINDOWS_1252.encode(text);
                cow.into_owned()
            }
        }
    }
}

/// Detected or target line-ending convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
    Cr,
    Mixed,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::Lf => "LF",
            LineEnding::Crlf => "CRLF",
            LineEnding::Cr => "CR",
            LineEnding::Mixed => "MIXED",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Crlf => "\r\n",
            LineEnding::Cr => "\r",
            LineEnding::Lf | LineEnding::Mixed => "\n",
        }
    }

    pub fn next(self) -> Self {
        match self {
            LineEnding::Lf => LineEnding::Crlf,
            LineEnding::Crlf => LineEnding::Cr,
            LineEnding::Cr | LineEnding::Mixed => LineEnding::Lf,
        }
    }

    /// Detect the dominant line ending in `text`.
    pub fn detect(text: &str) -> Self {
        let mut lf = 0usize;
        let mut crlf = 0usize;
        let mut cr = 0usize;

        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' => {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        crlf += 1;
                        i += 2;
                        continue;
                    }
                    cr += 1;
                }
                b'\n' => lf += 1,
                _ => {}
            }
            i += 1;
        }

        let kinds = (lf > 0) as u8 + (crlf > 0) as u8 + (cr > 0) as u8;
        if kinds > 1 {
            LineEnding::Mixed
        } else if crlf > 0 {
            LineEnding::Crlf
        } else if cr > 0 {
            LineEnding::Cr
        } else {
            LineEnding::Lf
        }
    }

    /// Convert all line endings in `text` to `target`.
    pub fn convert(text: &str, target: LineEnding) -> String {
        let sep = target.as_str();
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                out.push_str(sep);
            } else if ch == '\n' {
                out.push_str(sep);
            } else {
                out.push(ch);
            }
        }
        out
    }
}

/// Active viewer mode for a document tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ViewMode {
    #[default]
    Raw,
    Preview,
    Split,
    Hex,
}

impl ViewMode {
    pub const ALL: [ViewMode; 4] = [
        ViewMode::Raw,
        ViewMode::Preview,
        ViewMode::Split,
        ViewMode::Hex,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Raw => "Raw",
            ViewMode::Preview => "Preview",
            ViewMode::Split => "Split",
            ViewMode::Hex => "Hex",
        }
    }
}

/// In-memory representation of an open file or untitled buffer.
#[derive(Debug, Clone)]
pub struct Document {
    pub id: u64,
    pub path: Option<PathBuf>,
    pub title: String,
    pub raw_bytes: Vec<u8>,
    pub text: String,
    /// Rope-backed text buffer kept synchronized with `text` for O(log N) line access and edits.
    pub rope: Rope,
    pub kind: FileKind,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub dirty: bool,
    pub read_only: bool,
    pub view_mode: ViewMode,
    pub cursor_line: usize,
    pub cursor_col: usize,
    pub search_query: String,
    pub search_case_sensitive: bool,
    pub search_match_index: usize,
    pub hex_page: usize,
    pub log_filter: Option<String>,
    /// Revision identifier for the current document state.
    /// Viewers key parsed-view caches on `(doc.id, doc.revision)`.
    pub revision: u64,
    /// Revision corresponding to the last saved or freshly loaded clean state.
    /// `dirty` is maintained as `self.revision != self.saved_revision`.
    pub saved_revision: u64,
    /// Bounded undo stack storing snapshots or incremental deltas before edits.
    pub undo_stack: Vec<UndoEntry>,
    /// Redo stack populated by `undo()`.
    pub redo_stack: Vec<UndoEntry>,
    /// Anchor `(line, col)` for active text selection, if any.
    pub selection_anchor: Option<(usize, usize)>,
    /// Optional warning banner message for very large files.
    pub file_size_warning: Option<String>,
    /// Last observed filesystem modification time for the backing file.
    pub disk_modified: Option<SystemTime>,
    /// True when the backing file on disk appears newer than `disk_modified`.
    pub externally_changed: bool,
    /// True when this document only holds a disk window of a large file.
    pub is_streaming: bool,
    /// Total file length on disk (used when `is_streaming` is true).
    pub total_file_bytes: u64,
    /// Current byte offset of the loaded window (used when `is_streaming` is true).
    pub stream_offset: u64,
    /// Length in bytes of the currently loaded window (used when `is_streaming` is true).
    pub stream_window_bytes: usize,
    /// Additional `(line, col)` carets beyond the primary `(cursor_line, cursor_col)`.
    pub extra_cursors: Vec<(usize, usize)>,
    /// Ordered `(start, end)` selection ranges for multi-cursor and column/box edits.
    pub extra_selections: Vec<((usize, usize), (usize, usize))>,
    /// 0-based bookmarked line numbers.
    pub bookmarks: BTreeSet<usize>,
    /// 0-based folded header line numbers.
    pub folded_lines: BTreeSet<usize>,
    /// Persistent scratchpad identifier (UUID) for unsaved notes/buffers.
    pub scratchpad_id: Option<String>,
    /// Auto-derived title for untitled scratchpads (e.g. from the first non-empty line).
    pub auto_title: Option<String>,
    /// Whether this tab is pinned in the tab bar.
    pub pinned: bool,
    /// Raw bytes for binary/image entries opened in memory (e.g. from archives without a disk path).
    pub in_memory_bytes: Option<Vec<u8>>,
    next_revision: u64,
    rope_revision: u64,
    cached_revision: Cell<Option<u64>>,
    cached_text_len: Cell<usize>,
    cached_line_count: Cell<usize>,
    cached_word_count: Cell<usize>,
    last_edit_kind: Option<EditKind>,
    last_edit_time: Option<Instant>,
    last_edit_line: Option<usize>,
}

impl Document {
    pub fn new_untitled(id: u64) -> Self {
        Self {
            id,
            path: None,
            title: format!("Untitled-{id}"),
            raw_bytes: Vec::new(),
            text: String::new(),
            rope: Rope::new(),
            kind: FileKind::PlainText,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            dirty: false,
            read_only: false,
            view_mode: ViewMode::Raw,
            cursor_line: 0,
            cursor_col: 0,
            search_query: String::new(),
            search_case_sensitive: false,
            search_match_index: 0,
            hex_page: 0,
            log_filter: None,
            revision: 0,
            saved_revision: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection_anchor: None,
            file_size_warning: None,
            disk_modified: None,
            externally_changed: false,
            is_streaming: false,
            total_file_bytes: 0,
            stream_offset: 0,
            stream_window_bytes: 0,
            extra_cursors: Vec::new(),
            extra_selections: Vec::new(),
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            scratchpad_id: None,
            auto_title: None,
            pinned: false,
            in_memory_bytes: None,
            next_revision: 1,
            rope_revision: 0,
            cached_revision: Cell::new(None),
            cached_text_len: Cell::new(0),
            cached_line_count: Cell::new(1),
            cached_word_count: Cell::new(0),
            last_edit_kind: None,
            last_edit_time: None,
            last_edit_line: None,
        }
    }

    pub fn from_parts(
        id: u64,
        path: Option<PathBuf>,
        raw_bytes: Vec<u8>,
        text: String,
        kind: FileKind,
        encoding: Encoding,
        line_ending: LineEnding,
    ) -> Self {
        let title = path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Untitled-{id}"));
        let disk_modified = path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        let read_only = kind.is_binary();
        let view_mode = kind.default_view_mode();
        let file_size_warning = if raw_bytes.len() > LARGE_FILE_WARNING_BYTES {
            Some(format!(
                "Large file ({}) — editing and preview may be limited.",
                Self::format_size_u64(raw_bytes.len() as u64)
            ))
        } else {
            None
        };
        let rope = Rope::from_str(&text);
        Self {
            id,
            path,
            title,
            raw_bytes,
            text,
            rope,
            kind,
            encoding,
            line_ending,
            dirty: false,
            read_only,
            view_mode,
            cursor_line: 0,
            cursor_col: 0,
            search_query: String::new(),
            search_case_sensitive: false,
            search_match_index: 0,
            hex_page: 0,
            log_filter: None,
            revision: 0,
            saved_revision: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection_anchor: None,
            file_size_warning,
            disk_modified,
            externally_changed: false,
            is_streaming: false,
            total_file_bytes: 0,
            stream_offset: 0,
            stream_window_bytes: 0,
            extra_cursors: Vec::new(),
            extra_selections: Vec::new(),
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            scratchpad_id: None,
            auto_title: None,
            pinned: false,
            in_memory_bytes: None,
            next_revision: 1,
            rope_revision: 0,
            cached_revision: Cell::new(None),
            cached_text_len: Cell::new(0),
            cached_line_count: Cell::new(1),
            cached_word_count: Cell::new(0),
            last_edit_kind: None,
            last_edit_time: None,
            last_edit_line: None,
        }
    }

    /// Backwards-compatible streaming constructor (infers `is_binary` from `kind.is_binary()`).
    ///
    /// Huge streaming files default to [`ViewMode::Raw`] (or [`ViewMode::Hex`] for binary files)
    /// rather than [`ViewMode::Split`] so truncated prefixes never trigger failing DOM parses.
    #[allow(clippy::too_many_arguments)]
    pub fn from_streaming(
        id: u64,
        path: PathBuf,
        total_file_bytes: u64,
        window_text: String,
        stream_window_bytes: usize,
        kind: FileKind,
        encoding: Encoding,
        line_ending: LineEnding,
    ) -> Self {
        let is_binary = kind.is_binary();
        Self::from_streaming_with_binary(
            id,
            path,
            total_file_bytes,
            window_text,
            stream_window_bytes,
            kind,
            encoding,
            line_ending,
            is_binary,
        )
    }

    /// Create a streaming document for a huge file on disk with an explicit `is_binary` flag.
    ///
    /// Always defaults to [`ViewMode::Hex`] when `is_binary || kind.is_binary()`, and
    /// [`ViewMode::Raw`] otherwise (never [`ViewMode::Split`] on a truncated streaming window).
    #[allow(clippy::too_many_arguments)]
    pub fn from_streaming_with_binary(
        id: u64,
        path: PathBuf,
        total_file_bytes: u64,
        window_text: String,
        stream_window_bytes: usize,
        kind: FileKind,
        encoding: Encoding,
        line_ending: LineEnding,
        is_binary: bool,
    ) -> Self {
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Untitled-{id}"));
        let disk_modified = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        let view_mode = if is_binary || kind.is_binary() {
            ViewMode::Hex
        } else {
            ViewMode::Raw
        };
        let rope = Rope::from_str(&window_text);
        let mut doc = Self {
            id,
            path: Some(path),
            title,
            raw_bytes: Vec::new(),
            text: window_text,
            rope,
            kind,
            encoding,
            line_ending,
            dirty: false,
            read_only: true,
            view_mode,
            cursor_line: 0,
            cursor_col: 0,
            search_query: String::new(),
            search_case_sensitive: false,
            search_match_index: 0,
            hex_page: 0,
            log_filter: None,
            revision: 0,
            saved_revision: 0,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selection_anchor: None,
            file_size_warning: None,
            disk_modified,
            externally_changed: false,
            is_streaming: true,
            total_file_bytes,
            stream_offset: 0,
            stream_window_bytes,
            extra_cursors: Vec::new(),
            extra_selections: Vec::new(),
            bookmarks: BTreeSet::new(),
            folded_lines: BTreeSet::new(),
            scratchpad_id: None,
            auto_title: None,
            pinned: false,
            in_memory_bytes: None,
            next_revision: 1,
            rope_revision: 0,
            cached_revision: Cell::new(None),
            cached_text_len: Cell::new(0),
            cached_line_count: Cell::new(1),
            cached_word_count: Cell::new(0),
            last_edit_kind: None,
            last_edit_time: None,
            last_edit_line: None,
        };
        doc.refresh_streaming_banner();
        doc
    }

    pub fn refresh_streaming_banner(&mut self) {
        if !self.is_streaming {
            return;
        }
        let size = Self::format_size_u64(self.total_file_bytes);
        self.file_size_warning = Some(if self.read_only {
            format!("Streaming mode ({size}) — viewing disk window without loading entire file.")
        } else {
            format!(
                "Streaming edit ({size}) — editing current disk window; Ctrl+S saves changes in place."
            )
        });
    }

    pub fn display_name(&self) -> &str {
        &self.title
    }

    /// Human-friendly tab/window title: backing filename when saved on disk,
    /// `auto_title` for untitled scratchpads, existing non-empty `title`, or `"Untitled"`.
    pub fn display_title(&self) -> String {
        if let Some(name) = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
        {
            return name.to_string();
        }
        if let Some(auto) = self
            .auto_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return auto.to_string();
        }
        let trimmed_title = self.title.trim();
        if !trimmed_title.is_empty() {
            trimmed_title.to_string()
        } else {
            "Untitled".to_string()
        }
    }

    pub fn display_path(&self) -> String {
        self.path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| self.display_title())
    }

    pub fn window_title(&self) -> String {
        let title = self.display_title();
        if self.dirty {
            format!("● {title} — Filepad")
        } else {
            format!("{title} — Filepad")
        }
    }

    /// Exact 64-bit byte length without 32-bit `u64 as usize` truncation.
    pub fn byte_len_u64(&self) -> u64 {
        if self.is_streaming
            || (self.total_file_bytes > 0
                && self.raw_bytes.is_empty()
                && self.in_memory_bytes.is_none()
                && self.text.is_empty())
        {
            self.total_file_bytes
        } else if self.kind.is_binary() {
            if !self.raw_bytes.is_empty() {
                self.raw_bytes.len() as u64
            } else if let Some(bytes) = &self.in_memory_bytes {
                bytes.len() as u64
            } else {
                0
            }
        } else {
            self.text.len() as u64
        }
    }

    pub fn byte_len(&self) -> usize {
        usize::try_from(self.byte_len_u64()).unwrap_or(usize::MAX)
    }

    fn invalidate_stats_cache(&self) {
        self.cached_revision.set(None);
    }

    fn ensure_stats_cache(&self) {
        if self.cached_revision.get() == Some(self.revision)
            && self.cached_text_len.get() == self.text.len()
        {
            return;
        }
        let lines = count_lines_cr_aware(&self.text);
        let words = self.text.split_whitespace().count();
        self.cached_line_count.set(lines);
        self.cached_word_count.set(words);
        self.cached_text_len.set(self.text.len());
        self.cached_revision.set(Some(self.revision));
    }

    /// O(1) cached line count handling CRLF (`\r\n`), pure CR (`\r`), and LF (`\n`).
    pub fn line_count(&self) -> usize {
        self.ensure_stats_cache();
        self.cached_line_count.get()
    }

    pub fn char_count(&self) -> usize {
        if self.rope_revision == self.revision && self.rope.len_bytes() == self.text.len() {
            self.rope.len_chars()
        } else {
            self.text.chars().count()
        }
    }

    /// O(1) cached whitespace-delimited word count.
    pub fn word_count(&self) -> usize {
        self.ensure_stats_cache();
        self.cached_word_count.get()
    }

    /// Rebuild `self.rope` from `self.text` and invalidate cached stats.
    pub fn sync_rope_from_text(&mut self) {
        self.rope = Rope::from_str(&self.text);
        self.rope_revision = self.revision;
        self.invalidate_stats_cache();
    }

    /// Rebuild `self.text` from `self.rope` and invalidate cached stats.
    pub fn sync_text_from_rope(&mut self) {
        self.text = self.rope.to_string();
        self.rope_revision = self.revision;
        self.invalidate_stats_cache();
    }

    /// Number of lines in the rope buffer (at least 1).
    pub fn rope_line_count(&self) -> usize {
        self.rope.len_lines().max(1)
    }

    /// Return the 0-based line text without trailing `\r\n`, `\n`, or `\r` in O(log N) via `rope`.
    pub fn line_text(&self, idx: usize) -> Cow<'_, str> {
        let Some(slice) = self.rope.get_line(idx) else {
            return Cow::Borrowed("");
        };
        if let Some(borrowed) = slice.as_str() {
            Cow::Borrowed(strip_line_ending(borrowed))
        } else {
            let mut owned = slice.to_string();
            let stripped_len = strip_line_ending(&owned).len();
            owned.truncate(stripped_len);
            Cow::Owned(owned)
        }
    }

    /// Convert a character index to a UTF-8 byte offset via `rope` (clamped to bounds).
    pub fn char_to_byte(&self, char_idx: usize) -> usize {
        self.rope.char_to_byte(char_idx.min(self.rope.len_chars()))
    }

    /// Convert a UTF-8 byte offset to a character index via `rope` (clamped to bounds).
    pub fn byte_to_char(&self, byte_idx: usize) -> usize {
        self.rope.byte_to_char(byte_idx.min(self.rope.len_bytes()))
    }

    /// Convert a 0-based line index to its starting character index via `rope` (clamped to bounds).
    pub fn line_to_char(&self, line_idx: usize) -> usize {
        self.rope.line_to_char(line_idx.min(self.rope.len_lines()))
    }

    /// Convert a 0-based line index to its starting UTF-8 byte offset via `rope` (clamped to bounds).
    pub fn line_to_byte(&self, line_idx: usize) -> usize {
        self.rope.line_to_byte(line_idx.min(self.rope.len_lines()))
    }

    /// Convert a character index to its 0-based line index via `rope` (clamped to bounds).
    pub fn char_to_line(&self, char_idx: usize) -> usize {
        self.rope.char_to_line(char_idx.min(self.rope.len_chars()))
    }

    /// Rope-backed insertion at character index `char_idx` (keeps `text` and `rope` synchronized).
    pub fn rope_insert(&mut self, char_idx: usize, s: &str) {
        if self.rope_revision != self.revision || self.rope.len_bytes() != self.text.len() {
            self.sync_rope_from_text();
        }
        let clamped_char = char_idx.min(self.rope.len_chars());
        let byte_idx = self.rope.char_to_byte(clamped_char);
        self.rope.insert(clamped_char, s);
        self.text.insert_str(byte_idx, s);
        if s.contains('\n') || s.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.bump_revision();
        self.rope_revision = self.revision;
        self.refresh_dirty();
    }

    /// Rope-backed deletion of character range `[start_char..end_char]` (keeps `text` and `rope` synchronized).
    pub fn rope_remove(&mut self, start_char: usize, end_char: usize) -> String {
        if self.rope_revision != self.revision || self.rope.len_bytes() != self.text.len() {
            self.sync_rope_from_text();
        }
        let len_chars = self.rope.len_chars();
        let a = start_char.min(end_char).min(len_chars);
        let b = start_char.max(end_char).min(len_chars);
        if a == b {
            return String::new();
        }
        let byte_a = self.rope.char_to_byte(a);
        let byte_b = self.rope.char_to_byte(b);
        self.rope.remove(a..b);
        let removed: String = self.text.drain(byte_a..byte_b).collect();
        if removed.contains('\n') || removed.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.bump_revision();
        self.rope_revision = self.revision;
        self.refresh_dirty();
        removed
    }

    fn apply_rope_replace_bytes(
        &mut self,
        pre_len: usize,
        start: usize,
        end: usize,
        replacement: &str,
    ) {
        if self.rope_revision == self.revision && self.rope.len_bytes() == pre_len {
            let start_char = self.rope.byte_to_char(start);
            let end_char = self.rope.byte_to_char(end);
            if start_char < end_char {
                self.rope.remove(start_char..end_char);
            }
            if !replacement.is_empty() {
                self.rope.insert(start_char, replacement);
            }
        } else {
            self.rope = Rope::from_str(&self.text);
        }
    }

    fn refresh_dirty(&mut self) {
        self.dirty = self.revision != self.saved_revision;
    }

    pub fn bump_revision(&mut self) {
        let next = self.next_revision.max(self.revision.wrapping_add(1));
        self.revision = next;
        self.next_revision = next.wrapping_add(1);
        self.invalidate_stats_cache();
    }

    pub fn set_kind(&mut self, kind: FileKind) {
        if self.kind != kind {
            let was_clean = !self.dirty && self.revision == self.saved_revision;
            self.kind = kind;
            self.bump_revision();
            self.rope_revision = self.revision;
            if was_clean {
                self.saved_revision = self.revision;
            }
        }
    }

    pub fn set_text(&mut self, text: String) {
        self.line_ending = LineEnding::detect(&text);
        self.text = text;
        self.bump_revision();
        self.sync_rope_from_text();
        self.refresh_dirty();
    }

    /// Insert `s` in place at `byte_idx` (clamped to a valid UTF-8 char boundary)
    /// without cloning the entire document buffer.
    pub fn insert_str_at(&mut self, byte_idx: usize, s: &str) {
        let pre_len = self.text.len();
        let idx = clamp_char_boundary(&self.text, byte_idx);
        self.text.insert_str(idx, s);
        self.apply_rope_replace_bytes(pre_len, idx, idx, s);
        if s.contains('\n') || s.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.bump_revision();
        self.rope_revision = self.revision;
        self.refresh_dirty();
    }

    /// Delete bytes in `[start..end]` (clamped to valid UTF-8 char boundaries)
    /// in place without cloning the entire document buffer. Returns removed text.
    pub fn delete_range(&mut self, start: usize, end: usize) -> String {
        let pre_len = self.text.len();
        let a = clamp_char_boundary(&self.text, start.min(end));
        let b = clamp_char_boundary(&self.text, start.max(end));
        if a == b {
            return String::new();
        }
        let removed: String = self.text.drain(a..b).collect();
        self.apply_rope_replace_bytes(pre_len, a, b, "");
        if removed.contains('\n') || removed.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.bump_revision();
        self.rope_revision = self.revision;
        self.refresh_dirty();
        removed
    }

    /// Capture the current document text and cursor position onto the undo stack.
    /// Call before mutating `self.text` so `undo()` can restore it cleanly.
    pub fn push_undo(&mut self) {
        self.push_undo_kind(EditKind::Other);
    }

    /// Capture an undo snapshot with edit classification so consecutive `InsertChar`
    /// or `DeleteChar` edits on the same line within `UNDO_COALESCE_WINDOW` coalesce.
    pub fn push_undo_kind(&mut self, kind: EditKind) {
        let now = Instant::now();
        let should_coalesce = matches!(kind, EditKind::InsertChar | EditKind::DeleteChar)
            && !self.undo_stack.is_empty()
            && self.last_edit_kind == Some(kind)
            && self.last_edit_line == Some(self.cursor_line)
            && self
                .last_edit_time
                .map(|t| now.duration_since(t) <= UNDO_COALESCE_WINDOW)
                .unwrap_or(false);

        self.last_edit_kind = Some(kind);
        self.last_edit_time = Some(now);
        self.last_edit_line = Some(self.cursor_line);

        if should_coalesce {
            self.redo_stack.clear();
            return;
        }

        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoEntry::Snapshot(EditSnapshot {
            text: self.text.clone(),
            line_ending: self.line_ending,
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            prev_revision: self.revision,
        }));
        self.redo_stack.clear();
    }

    /// Record an incremental insertion of `inserted` at `byte_offset` in O(1) memory.
    /// Consecutive `InsertChar` edits at the exact end of the previous insert on the
    /// same line within `UNDO_COALESCE_WINDOW` coalesce automatically.
    pub fn record_insert(&mut self, byte_offset: usize, inserted: &str, kind: EditKind) {
        if inserted.is_empty() {
            return;
        }
        let now = Instant::now();
        let can_coalesce = kind == EditKind::InsertChar
            && self.last_edit_kind == Some(EditKind::InsertChar)
            && self.last_edit_line == Some(self.cursor_line)
            && self
                .last_edit_time
                .map(|t| now.duration_since(t) <= UNDO_COALESCE_WINDOW)
                .unwrap_or(false);

        if can_coalesce
            && let Some(UndoEntry::Delta(op)) = self.undo_stack.last_mut()
            && op.removed.is_empty()
            && op.byte_offset + op.inserted.len() == byte_offset
        {
            op.inserted.push_str(inserted);
            self.last_edit_time = Some(now);
            self.redo_stack.clear();
            return;
        }

        self.last_edit_kind = Some(kind);
        self.last_edit_time = Some(now);
        self.last_edit_line = Some(self.cursor_line);

        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoEntry::Delta(UndoOp {
            byte_offset,
            removed: String::new(),
            inserted: inserted.to_string(),
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            prev_revision: self.revision,
        }));
        self.redo_stack.clear();
    }

    /// Record an incremental deletion of `removed` starting at `byte_offset` in O(1) memory.
    /// Consecutive `DeleteChar` edits (backspace or forward delete) on the same line within
    /// `UNDO_COALESCE_WINDOW` coalesce automatically.
    pub fn record_delete(&mut self, byte_offset: usize, removed: &str, kind: EditKind) {
        if removed.is_empty() {
            return;
        }
        let now = Instant::now();
        let can_coalesce = kind == EditKind::DeleteChar
            && self.last_edit_kind == Some(EditKind::DeleteChar)
            && self.last_edit_line == Some(self.cursor_line)
            && self
                .last_edit_time
                .map(|t| now.duration_since(t) <= UNDO_COALESCE_WINDOW)
                .unwrap_or(false);

        if can_coalesce
            && let Some(UndoEntry::Delta(op)) = self.undo_stack.last_mut()
            && op.inserted.is_empty()
        {
            if byte_offset + removed.len() == op.byte_offset {
                op.removed.insert_str(0, removed);
                op.byte_offset = byte_offset;
                self.last_edit_time = Some(now);
                self.redo_stack.clear();
                return;
            } else if byte_offset == op.byte_offset {
                op.removed.push_str(removed);
                self.last_edit_time = Some(now);
                self.redo_stack.clear();
                return;
            }
        }

        self.last_edit_kind = Some(kind);
        self.last_edit_time = Some(now);
        self.last_edit_line = Some(self.cursor_line);

        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoEntry::Delta(UndoOp {
            byte_offset,
            removed: removed.to_string(),
            inserted: String::new(),
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            prev_revision: self.revision,
        }));
        self.redo_stack.clear();
    }

    /// Record a minimal incremental replacement delta transforming `self.text` into `new_text`.
    /// Call immediately before assigning `self.text = new_text`.
    pub fn record_replace_delta(&mut self, new_text: &str) {
        if self.text == new_text {
            return;
        }
        let (byte_offset, removed, inserted) = compute_minimal_delta(&self.text, new_text);
        self.last_edit_kind = Some(EditKind::Other);
        self.last_edit_time = Some(Instant::now());
        self.last_edit_line = Some(self.cursor_line);

        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(UndoEntry::Delta(UndoOp {
            byte_offset,
            removed,
            inserted,
            cursor_line: self.cursor_line,
            cursor_col: self.cursor_col,
            prev_revision: self.revision,
        }));
        self.redo_stack.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Restore the most recent undo entry. Returns `true` if an entry was applied.
    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        if self.redo_stack.len() >= MAX_UNDO_HISTORY {
            self.redo_stack.remove(0);
        }
        match prev {
            UndoEntry::Snapshot(prev_snap) => {
                let current_rev = self.revision;
                self.redo_stack.push(UndoEntry::Snapshot(EditSnapshot {
                    text: std::mem::replace(&mut self.text, prev_snap.text),
                    line_ending: std::mem::replace(&mut self.line_ending, prev_snap.line_ending),
                    cursor_line: std::mem::replace(&mut self.cursor_line, prev_snap.cursor_line),
                    cursor_col: std::mem::replace(&mut self.cursor_col, prev_snap.cursor_col),
                    prev_revision: current_rev,
                }));
                self.revision = prev_snap.prev_revision;
                self.sync_rope_from_text();
            }
            UndoEntry::Delta(op) => {
                let pre_len = self.text.len();
                let start = clamp_char_boundary(&self.text, op.byte_offset);
                let end = clamp_char_boundary(
                    &self.text,
                    op.byte_offset.saturating_add(op.inserted.len()),
                );
                self.text.replace_range(start..end, &op.removed);
                self.apply_rope_replace_bytes(pre_len, start, end, &op.removed);
                if op.removed.contains('\n')
                    || op.removed.contains('\r')
                    || op.inserted.contains('\n')
                    || op.inserted.contains('\r')
                {
                    self.line_ending = LineEnding::detect(&self.text);
                }
                let prev_line = std::mem::replace(&mut self.cursor_line, op.cursor_line);
                let prev_col = std::mem::replace(&mut self.cursor_col, op.cursor_col);
                let current_rev = self.revision;
                self.revision = op.prev_revision;
                self.rope_revision = self.revision;
                self.invalidate_stats_cache();
                self.redo_stack.push(UndoEntry::Delta(UndoOp {
                    byte_offset: op.byte_offset,
                    removed: op.removed,
                    inserted: op.inserted,
                    cursor_line: prev_line,
                    cursor_col: prev_col,
                    prev_revision: current_rev,
                }));
            }
        }
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.refresh_dirty();
        true
    }

    /// Re-apply the most recently undone entry. Returns `true` if an entry was applied.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        if self.undo_stack.len() >= MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        match next {
            UndoEntry::Snapshot(next_snap) => {
                let current_rev = self.revision;
                self.undo_stack.push(UndoEntry::Snapshot(EditSnapshot {
                    text: std::mem::replace(&mut self.text, next_snap.text),
                    line_ending: std::mem::replace(&mut self.line_ending, next_snap.line_ending),
                    cursor_line: std::mem::replace(&mut self.cursor_line, next_snap.cursor_line),
                    cursor_col: std::mem::replace(&mut self.cursor_col, next_snap.cursor_col),
                    prev_revision: current_rev,
                }));
                self.revision = next_snap.prev_revision;
                self.sync_rope_from_text();
            }
            UndoEntry::Delta(op) => {
                let pre_len = self.text.len();
                let start = clamp_char_boundary(&self.text, op.byte_offset);
                let end = clamp_char_boundary(
                    &self.text,
                    op.byte_offset.saturating_add(op.removed.len()),
                );
                self.text.replace_range(start..end, &op.inserted);
                self.apply_rope_replace_bytes(pre_len, start, end, &op.inserted);
                if op.removed.contains('\n')
                    || op.removed.contains('\r')
                    || op.inserted.contains('\n')
                    || op.inserted.contains('\r')
                {
                    self.line_ending = LineEnding::detect(&self.text);
                }
                let prev_line = std::mem::replace(&mut self.cursor_line, op.cursor_line);
                let prev_col = std::mem::replace(&mut self.cursor_col, op.cursor_col);
                let current_rev = self.revision;
                self.revision = op.prev_revision;
                self.rope_revision = self.revision;
                self.invalidate_stats_cache();
                self.undo_stack.push(UndoEntry::Delta(UndoOp {
                    byte_offset: op.byte_offset,
                    removed: op.removed,
                    inserted: op.inserted,
                    cursor_line: prev_line,
                    cursor_col: prev_col,
                    prev_revision: current_rev,
                }));
            }
        }
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.refresh_dirty();
        true
    }

    // -----------------------------------------------------------------------
    // Line bookmarks
    // -----------------------------------------------------------------------

    /// Toggle a bookmark on 0-based `line`. Returns `true` if `line` is now bookmarked.
    pub fn toggle_bookmark(&mut self, line: usize) -> bool {
        if self.bookmarks.contains(&line) {
            self.bookmarks.remove(&line);
            false
        } else {
            self.bookmarks.insert(line);
            true
        }
    }

    /// Return the next bookmarked line strictly after `from_line`, wrapping around to the first bookmark.
    pub fn next_bookmark(&self, from_line: usize) -> Option<usize> {
        self.bookmarks
            .range((Bound::Excluded(from_line), Bound::Unbounded))
            .next()
            .or_else(|| self.bookmarks.iter().next())
            .copied()
    }

    /// Return the previous bookmarked line strictly before `from_line`, wrapping around to the last bookmark.
    pub fn prev_bookmark(&self, from_line: usize) -> Option<usize> {
        self.bookmarks
            .range(..from_line)
            .next_back()
            .or_else(|| self.bookmarks.iter().next_back())
            .copied()
    }

    /// Add all 0-based line indices from `lines` to `self.bookmarks`.
    pub fn mark_lines<I: IntoIterator<Item = usize>>(&mut self, lines: I) {
        self.bookmarks.extend(lines);
    }

    /// Remove all bookmarks from the document.
    pub fn clear_bookmarks(&mut self) {
        self.bookmarks.clear();
    }

    /// Collect the text of all bookmarked lines (in ascending line order) joined by `self.line_ending`.
    pub fn bookmarked_lines_text(&self) -> String {
        let lines = split_lines_cr_aware(&self.text);
        let selected: Vec<&str> = self
            .bookmarks
            .iter()
            .filter_map(|&idx| lines.get(idx).copied())
            .collect();
        selected.join(self.line_ending.as_str())
    }

    /// Delete all bookmarked lines, recording an undo delta. Returns the number of lines deleted.
    pub fn delete_bookmarked_lines(&mut self) -> usize {
        if self.bookmarks.is_empty() {
            return 0;
        }
        let lines = split_lines_cr_aware(&self.text);
        let mut kept = Vec::with_capacity(lines.len());
        let mut deleted = 0usize;
        for (idx, line) in lines.into_iter().enumerate() {
            if self.bookmarks.contains(&idx) {
                deleted += 1;
            } else {
                kept.push(line);
            }
        }
        if deleted == 0 {
            return 0;
        }
        let new_text = kept.join(self.line_ending.as_str());
        self.bookmarks.clear();
        if new_text == self.text {
            return deleted;
        }
        self.record_replace_delta(&new_text);
        self.text = new_text;
        self.line_ending = LineEnding::detect(&self.text);
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.clamp_cursor_to_text();
        self.bump_revision();
        self.sync_rope_from_text();
        self.refresh_dirty();
        deleted
    }

    /// Delete all non-bookmarked lines, recording an undo delta. Returns the number of lines deleted.
    pub fn delete_unmarked_lines(&mut self) -> usize {
        let lines = split_lines_cr_aware(&self.text);
        let mut kept = Vec::with_capacity(self.bookmarks.len());
        let mut deleted = 0usize;
        for (idx, line) in lines.into_iter().enumerate() {
            if self.bookmarks.contains(&idx) {
                kept.push(line);
            } else {
                deleted += 1;
            }
        }
        if deleted == 0 {
            return 0;
        }
        let new_text = kept.join(self.line_ending.as_str());
        let surviving = kept.len();
        self.bookmarks = (0..surviving).collect();
        if new_text == self.text {
            return deleted;
        }
        self.record_replace_delta(&new_text);
        self.text = new_text;
        self.line_ending = LineEnding::detect(&self.text);
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.clamp_cursor_to_text();
        self.bump_revision();
        self.sync_rope_from_text();
        self.refresh_dirty();
        deleted
    }

    fn clamp_cursor_to_text(&mut self) {
        let lines = split_lines_cr_aware(&self.text);
        let max_line = lines.len().saturating_sub(1);
        self.cursor_line = self.cursor_line.min(max_line);
        let line_chars = lines
            .get(self.cursor_line)
            .map(|l| l.chars().count())
            .unwrap_or(0);
        self.cursor_col = self.cursor_col.min(line_chars);
    }

    // -----------------------------------------------------------------------
    // Code folding state
    // -----------------------------------------------------------------------

    /// Toggle folded state on 0-based header `line`. Returns `true` if `line` is now folded.
    pub fn toggle_fold(&mut self, line: usize) -> bool {
        if self.folded_lines.contains(&line) {
            self.folded_lines.remove(&line);
            false
        } else {
            self.folded_lines.insert(line);
            true
        }
    }

    /// Returns `true` if 0-based `line` is currently marked as folded.
    pub fn is_line_folded(&self, line: usize) -> bool {
        self.folded_lines.contains(&line)
    }

    /// Unfold all folded lines.
    pub fn clear_folds(&mut self) {
        self.folded_lines.clear();
    }

    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
    }

    /// Clear all additional cursors and extra selection ranges.
    pub fn clear_extra_cursors(&mut self) {
        self.extra_cursors.clear();
        self.extra_selections.clear();
    }

    /// Toggle an extra cursor at `(line, col)` (ignored if equal to the primary cursor).
    pub fn toggle_extra_cursor(&mut self, line: usize, col: usize) {
        if (line, col) == (self.cursor_line, self.cursor_col) {
            return;
        }
        if let Some(idx) = self.extra_cursors.iter().position(|&c| c == (line, col)) {
            self.extra_cursors.remove(idx);
        } else {
            self.extra_cursors.push((line, col));
        }
    }

    /// Total number of active cursors (primary + extra cursors).
    pub fn cursor_count(&self) -> usize {
        1 + self.extra_cursors.len()
    }

    /// True when any extra cursor or extra selection is active.
    pub fn has_multi_cursor(&self) -> bool {
        !self.extra_cursors.is_empty() || !self.extra_selections.is_empty()
    }

    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    /// Return the ordered selection range `((start_line, start_col), (end_line, end_col))`
    /// if an active non-empty selection exists.
    pub fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let anchor = self.selection_anchor?;
        let cursor = (self.cursor_line, self.cursor_col);
        if anchor == cursor {
            None
        } else if anchor < cursor {
            Some((anchor, cursor))
        } else {
            Some((cursor, anchor))
        }
    }

    pub fn convert_line_ending(&mut self, target: LineEnding) {
        let normalized = if target == LineEnding::Mixed {
            LineEnding::Lf
        } else {
            target
        };
        if self.line_ending != normalized {
            self.text = LineEnding::convert(&self.text, normalized);
            self.line_ending = normalized;
            self.bump_revision();
            self.sync_rope_from_text();
            self.refresh_dirty();
        }
    }

    /// Set the target save encoding for this document.
    /// Note: this changes the encoding used on save (`to_save_bytes()`) rather than
    /// re-decoding `raw_bytes`.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        if self.encoding != encoding {
            self.encoding = encoding;
            self.bump_revision();
            self.rope_revision = self.revision;
            self.refresh_dirty();
        }
    }

    /// Drop redundant `raw_bytes` for clean UTF-8 text tabs whose `raw_bytes` are byte-identical
    /// to `self.text` (~40% RAM savings). Returns `true` if memory was released.
    pub fn release_clean_utf8_raw_bytes(&mut self) -> bool {
        if self.kind.is_binary()
            || self.encoding != Encoding::Utf8
            || self.dirty
            || self.raw_bytes.is_empty()
            || self.raw_bytes.as_slice() != self.text.as_bytes()
        {
            return false;
        }
        self.raw_bytes = Vec::new();
        true
    }

    /// Re-decode this document using `encoding`, refreshing text, rope, and line ending,
    /// clearing undo/redo/selection, bumping revision, and resetting clean state.
    ///
    /// - For binary documents: no-op, returns `false`.
    /// - For streaming documents: re-reads and decodes the current disk window from `self.path`
    ///   at `self.stream_offset` (up to `self.stream_window_bytes`) instead of wiping `self.text`
    ///   from empty `raw_bytes`; returns `false` without mutating `self.text` if unavailable.
    /// - For clean UTF-8 documents whose `raw_bytes` were released via
    ///   [`Self::release_clean_utf8_raw_bytes`]: re-reads from `self.path` or falls back to
    ///   encoding `self.text` rather than wiping content blank.
    pub fn reopen_with_encoding(&mut self, encoding: Encoding) -> bool {
        if self.kind.is_binary() {
            return false;
        }
        let decoded = if self.is_streaming {
            let Some(path) = self.path.as_ref() else {
                return false;
            };
            if self.stream_window_bytes == 0 {
                return false;
            }
            let Ok(mut file) = std::fs::File::open(path) else {
                return false;
            };
            if file.seek(SeekFrom::Start(self.stream_offset)).is_err() {
                return false;
            }
            let mut buf = Vec::with_capacity(self.stream_window_bytes.min(1024 * 1024));
            if file
                .take(self.stream_window_bytes as u64)
                .read_to_end(&mut buf)
                .is_err()
            {
                return false;
            }
            let (text, _had_errors) = Encoding::decode(&buf, encoding);
            text
        } else if !self.raw_bytes.is_empty() {
            let (text, _had_errors) = Encoding::decode(&self.raw_bytes, encoding);
            text
        } else if let Some(path) = self.path.as_ref() {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let (text, _had_errors) = Encoding::decode(&bytes, encoding);
                    self.raw_bytes = bytes;
                    text
                }
                Err(_) => return false,
            }
        } else if !self.text.is_empty() {
            let fallback_bytes = Encoding::encode(&self.text, self.encoding);
            let (text, _had_errors) = Encoding::decode(&fallback_bytes, encoding);
            text
        } else {
            String::new()
        };

        self.line_ending = LineEnding::detect(&decoded);
        self.text = decoded;
        self.encoding = encoding;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.bump_revision();
        self.sync_rope_from_text();
        self.saved_revision = self.revision;
        self.dirty = false;
        true
    }

    pub fn to_save_bytes(&self) -> Vec<u8> {
        if self.kind.is_binary() {
            if !self.raw_bytes.is_empty() {
                self.raw_bytes.clone()
            } else if let Some(bytes) = &self.in_memory_bytes {
                bytes.clone()
            } else {
                Vec::new()
            }
        } else {
            Encoding::encode(&self.text, self.encoding)
        }
    }

    pub fn mark_saved(&mut self, path: PathBuf) {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            self.title = name.to_string();
        }
        self.raw_bytes = self.to_save_bytes();
        self.disk_modified = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        self.externally_changed = false;
        self.path = Some(path);
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.bump_revision();
        self.rope_revision = self.revision;
        self.saved_revision = self.revision;
        self.dirty = false;
    }

    /// Refresh `disk_modified` from the filesystem and clear `externally_changed`.
    pub fn refresh_disk_mtime(&mut self) {
        self.disk_modified = self
            .path
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        self.externally_changed = false;
    }

    /// Format a 64-bit byte count into human-readable units (B / KB / MB / GB / TB)
    /// without 32-bit `usize` truncation.
    pub fn format_size_u64(bytes: u64) -> String {
        const KB: f64 = 1024.0;
        const MB: f64 = 1024.0 * 1024.0;
        const GB: f64 = 1024.0 * 1024.0 * 1024.0;
        const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
        let b = bytes as f64;
        if b >= TB {
            format!("{:.2} TB", b / TB)
        } else if b >= GB {
            format!("{:.2} GB", b / GB)
        } else if b >= MB {
            format!("{:.2} MB", b / MB)
        } else if b >= KB {
            format!("{:.1} KB", b / KB)
        } else {
            format!("{bytes} B")
        }
    }

    pub fn format_size(bytes: usize) -> String {
        Self::format_size_u64(bytes as u64)
    }
}

/// UI state associated with an open editor tab.
#[derive(Debug, Clone)]
pub struct TabState {
    pub id: u64,
    pub document: Document,
    pub scroll_offset_lines: usize,
}

impl TabState {
    pub fn new(document: Document) -> Self {
        Self {
            id: document.id,
            document,
            scroll_offset_lines: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn split_lines_cr_aware_handles_trailing_newlines_at_eof() {
        assert_eq!(split_lines_cr_aware(""), vec![""]);
        assert_eq!(split_lines_cr_aware("hello"), vec!["hello"]);
        assert_eq!(split_lines_cr_aware("hello\n"), vec!["hello", ""]);
        assert_eq!(split_lines_cr_aware("hello\r\n"), vec!["hello", ""]);
        assert_eq!(split_lines_cr_aware("hello\r"), vec!["hello", ""]);
        assert_eq!(split_lines_cr_aware("\n"), vec!["", ""]);
        assert_eq!(split_lines_cr_aware("\r\n"), vec!["", ""]);
        assert_eq!(split_lines_cr_aware("a\nb\nc\n"), vec!["a", "b", "c", ""]);
        assert_eq!(
            split_lines_cr_aware("a\r\nb\rc\nd"),
            vec!["a", "b", "c", "d"]
        );

        for sample in [
            "",
            "hello",
            "hello\n",
            "hello\r\n",
            "hello\r",
            "\n",
            "a\nb\nc\n",
            "a\r\nb\rc\nd\r\n",
        ] {
            assert_eq!(
                count_lines_cr_aware(sample),
                split_lines_cr_aware(sample).len(),
                "mismatch for {sample:?}"
            );
        }
    }

    #[test]
    fn rope_stays_synchronized_across_edits_and_helpers() {
        let mut doc = Document::from_parts(
            1,
            None,
            b"alpha\nbeta\r\ngamma\n".to_vec(),
            "alpha\nbeta\r\ngamma\n".to_string(),
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Mixed,
        );
        assert_eq!(doc.rope_line_count(), 4);
        assert_eq!(doc.line_text(0), "alpha");
        assert_eq!(doc.line_text(1), "beta");
        assert_eq!(doc.line_text(2), "gamma");
        assert_eq!(doc.line_text(3), "");
        assert_eq!(doc.line_text(99), "");

        assert_eq!(doc.line_to_char(1), 6);
        assert_eq!(doc.char_to_byte(6), 6);
        assert_eq!(doc.byte_to_char(6), 6);
        assert_eq!(doc.char_to_line(6), 1);

        // Incremental insert & delete keep rope and text identical.
        doc.insert_str_at(6, "é ");
        assert_eq!(doc.rope.to_string(), doc.text);
        assert_eq!(doc.line_text(1), "é beta");
        assert_eq!(doc.char_to_byte(doc.line_to_char(1) + 1), 8); // 'é' is 2 UTF-8 bytes

        let removed = doc.delete_range(6, 9);
        assert_eq!(removed, "é ");
        assert_eq!(doc.rope.to_string(), doc.text);
        assert_eq!(doc.line_text(1), "beta");

        // Rope-first helpers also stay synchronized with `text`.
        doc.rope_insert(0, "00 ");
        assert_eq!(doc.text, "00 alpha\nbeta\r\ngamma\n");
        assert_eq!(doc.rope.to_string(), doc.text);
        let del = doc.rope_remove(0, 3);
        assert_eq!(del, "00 ");
        assert_eq!(doc.text, "alpha\nbeta\r\ngamma\n");
        assert_eq!(doc.rope.to_string(), doc.text);
    }

    #[test]
    fn cached_line_and_word_counts_update_on_mutation() {
        let mut doc = Document::new_untitled(1);
        assert_eq!(doc.line_count(), 1);
        assert_eq!(doc.word_count(), 0);
        // Repeated read hits cache.
        assert_eq!(doc.line_count(), 1);
        assert_eq!(doc.word_count(), 0);

        doc.set_text("hello world\nsecond line\n".to_string());
        assert_eq!(doc.line_count(), 3);
        assert_eq!(doc.word_count(), 4);

        doc.insert_str_at(doc.text.len(), "third");
        assert_eq!(doc.line_count(), 3);
        assert_eq!(doc.word_count(), 5);

        doc.delete_range(0, 6); // removes "hello "
        assert_eq!(doc.line_count(), 3);
        assert_eq!(doc.word_count(), 4);
    }

    #[test]
    fn dirty_tracking_clears_when_undoing_or_redoing_to_saved_revision() {
        let mut doc = Document::new_untitled(1);
        assert!(!doc.dirty);
        assert_eq!(doc.revision, doc.saved_revision);

        // Delta insert -> dirty; undo -> clean; redo -> dirty.
        doc.record_insert(0, "hello", EditKind::Other);
        doc.insert_str_at(0, "hello");
        assert!(doc.dirty);
        assert_eq!(doc.text, "hello");

        assert!(doc.undo());
        assert_eq!(doc.text, "");
        assert!(
            !doc.dirty,
            "undo back to initial clean state must clear dirty"
        );

        assert!(doc.redo());
        assert_eq!(doc.text, "hello");
        assert!(doc.dirty);

        // Mark saved at "hello".
        let tmp =
            std::env::temp_dir().join(format!("filepad_doc_dirty_test_{}.txt", std::process::id()));
        std::fs::write(&tmp, "hello").unwrap();
        doc.mark_saved(tmp.clone());
        assert!(!doc.dirty);
        assert_eq!(doc.revision, doc.saved_revision);

        // Edit after save -> dirty; undo -> back to saved state -> clean!
        doc.record_insert(5, " world", EditKind::Other);
        doc.insert_str_at(5, " world");
        assert!(doc.dirty);
        assert_eq!(doc.text, "hello world");

        assert!(doc.undo());
        assert_eq!(doc.text, "hello");
        assert!(!doc.dirty, "undo back to saved revision must clear dirty");

        // Undo PAST the save point -> dirty again!
        assert!(doc.undo());
        assert_eq!(doc.text, "");
        assert!(doc.dirty, "undo before saved revision must be dirty");

        // Redo back TO the save point -> clean again!
        assert!(doc.redo());
        assert_eq!(doc.text, "hello");
        assert!(!doc.dirty, "redo back to saved revision must clear dirty");

        // Branching edit after undo never collides with saved_revision.
        assert!(doc.undo());
        assert!(doc.dirty);
        doc.push_undo();
        doc.set_text("branched".to_string());
        assert!(doc.dirty);
        assert_ne!(doc.revision, doc.saved_revision);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn bookmarks_navigation_export_and_undoable_deletions() {
        let mut doc = Document::new_untitled(1);
        doc.set_text("zero\none\ntwo\nthree\nfour".to_string());
        doc.saved_revision = doc.revision;
        doc.dirty = false;

        assert!(doc.toggle_bookmark(1));
        assert!(doc.toggle_bookmark(3));
        assert!(!doc.toggle_bookmark(1));
        doc.mark_lines([1, 4]);
        // Bookmarks are now {1, 3, 4}
        assert_eq!(doc.next_bookmark(0), Some(1));
        assert_eq!(doc.next_bookmark(1), Some(3));
        assert_eq!(doc.next_bookmark(3), Some(4));
        assert_eq!(doc.next_bookmark(4), Some(1)); // wrap around

        assert_eq!(doc.prev_bookmark(4), Some(3));
        assert_eq!(doc.prev_bookmark(3), Some(1));
        assert_eq!(doc.prev_bookmark(1), Some(4)); // wrap around

        assert_eq!(doc.bookmarked_lines_text(), "one\nthree\nfour");

        // Delete bookmarked lines records an undo delta and can be undone cleanly.
        let deleted = doc.delete_bookmarked_lines();
        assert_eq!(deleted, 3);
        assert_eq!(doc.text, "zero\ntwo");
        assert_eq!(doc.rope.to_string(), "zero\ntwo");
        assert!(doc.bookmarks.is_empty());
        assert!(doc.dirty);

        assert!(doc.undo());
        assert_eq!(doc.text, "zero\none\ntwo\nthree\nfour");
        assert_eq!(doc.rope.to_string(), doc.text);
        assert!(!doc.dirty);

        // Delete unmarked lines keeps only bookmarked lines and records an undo delta.
        doc.mark_lines([1, 3]);
        let deleted_unmarked = doc.delete_unmarked_lines();
        assert_eq!(deleted_unmarked, 3);
        assert_eq!(doc.text, "one\nthree");
        assert_eq!(doc.rope.to_string(), "one\nthree");
        assert_eq!(
            doc.bookmarks.iter().copied().collect::<Vec<_>>(),
            vec![0, 1]
        );

        assert!(doc.undo());
        assert_eq!(doc.text, "zero\none\ntwo\nthree\nfour");

        doc.clear_bookmarks();
        assert_eq!(doc.next_bookmark(0), None);
        assert_eq!(doc.prev_bookmark(0), None);
    }

    #[test]
    fn code_folding_state_toggles_and_clears() {
        let mut doc = Document::new_untitled(1);
        assert!(!doc.is_line_folded(10));
        assert!(doc.toggle_fold(10));
        assert!(doc.is_line_folded(10));
        assert!(doc.toggle_fold(25));
        assert!(!doc.toggle_fold(10));
        assert!(!doc.is_line_folded(10));
        assert!(doc.is_line_folded(25));
        doc.clear_folds();
        assert!(doc.folded_lines.is_empty());
    }

    #[test]
    fn scratchpad_pinning_in_memory_bytes_and_display_title() {
        let mut doc = Document::new_untitled(7);
        assert_eq!(doc.display_title(), "Untitled-7");

        doc.title.clear();
        assert_eq!(doc.display_title(), "Untitled");

        doc.scratchpad_id = Some("uuid-1234".to_string());
        doc.auto_title = Some("Release checklist".to_string());
        doc.pinned = true;
        assert_eq!(doc.display_title(), "Release checklist");
        assert!(doc.window_title().contains("Release checklist"));

        // Backing path filename takes precedence over auto_title.
        doc.path = Some(PathBuf::from("/tmp/notes.md"));
        assert_eq!(doc.display_title(), "notes.md");

        // In-memory binary entry without a disk path reports accurate byte size & save bytes.
        let mut img_doc = Document::new_untitled(8);
        img_doc.kind = FileKind::Image;
        img_doc.in_memory_bytes = Some(vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4]);
        assert_eq!(img_doc.byte_len_u64(), 8);
        assert_eq!(
            img_doc.to_save_bytes(),
            vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4]
        );
    }

    #[test]
    fn streaming_defaults_to_raw_or_hex_never_split() {
        let json_stream = Document::from_streaming(
            1,
            PathBuf::from("/tmp/huge.json"),
            32 * 1024 * 1024,
            "{\"truncated\": true".to_string(),
            18,
            FileKind::Json,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert_eq!(json_stream.view_mode, ViewMode::Raw);
        assert!(json_stream.is_streaming);
        assert_eq!(json_stream.byte_len_u64(), 32 * 1024 * 1024);

        let bin_stream = Document::from_streaming_with_binary(
            2,
            PathBuf::from("/tmp/huge.dat"),
            5 * 1024 * 1024 * 1024u64, // 5 GB (> u32::MAX)
            String::new(),
            0,
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Lf,
            true,
        );
        assert_eq!(bin_stream.view_mode, ViewMode::Hex);
        assert_eq!(bin_stream.byte_len_u64(), 5 * 1024 * 1024 * 1024u64);
        assert!(
            bin_stream
                .file_size_warning
                .as_deref()
                .unwrap_or("")
                .contains("5.00 GB")
        );
        assert_eq!(
            Document::format_size_u64(5 * 1024 * 1024 * 1024u64),
            "5.00 GB"
        );
        assert_eq!(
            Document::format_size_u64(2 * 1024 * 1024 * 1024 * 1024u64),
            "2.00 TB"
        );
    }

    #[test]
    fn reopen_with_encoding_preserves_streaming_docs_and_redecodes_disk_window() {
        // Streaming doc without backing file must NOT wipe text blank.
        let mut missing = Document::from_streaming(
            1,
            PathBuf::from("/nonexistent/filepad_missing_stream.txt"),
            100_000_000,
            "preserved window text".to_string(),
            21,
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert!(!missing.reopen_with_encoding(Encoding::Windows1252));
        assert_eq!(missing.text, "preserved window text");

        // Streaming doc with real file on disk re-decodes its window cleanly.
        let tmp = std::env::temp_dir().join(format!(
            "filepad_stream_enc_test_{}.txt",
            std::process::id()
        ));
        // Windows-1252 "café\n" -> 0xE9 is 'é'
        let raw_win1252: Vec<u8> = vec![b'c', b'a', b'f', 0xE9, b'\n'];
        std::fs::write(&tmp, &raw_win1252).unwrap();

        let (initial_lossy, _) = Encoding::decode(&raw_win1252, Encoding::Utf8);
        let mut stream_doc = Document::from_streaming(
            2,
            tmp.clone(),
            raw_win1252.len() as u64,
            initial_lossy,
            raw_win1252.len(),
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert!(stream_doc.reopen_with_encoding(Encoding::Windows1252));
        assert_eq!(stream_doc.text, "café\n");
        assert_eq!(stream_doc.rope.to_string(), "café\n");
        assert_eq!(stream_doc.encoding, Encoding::Windows1252);
        assert!(!stream_doc.dirty);

        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn release_clean_utf8_raw_bytes_frees_memory_safely() {
        let mut doc = Document::from_parts(
            1,
            None,
            b"hello utf-8 text".to_vec(),
            "hello utf-8 text".to_string(),
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert!(!doc.raw_bytes.is_empty());
        assert!(doc.release_clean_utf8_raw_bytes());
        assert!(doc.raw_bytes.is_empty());
        assert_eq!(doc.raw_bytes.capacity(), 0);
        // Reopening with encoding afterwards does NOT wipe text blank.
        assert!(doc.reopen_with_encoding(Encoding::Utf8));
        assert_eq!(doc.text, "hello utf-8 text");

        // Binary docs must NOT release raw_bytes.
        let mut bin = Document::from_parts(
            2,
            None,
            vec![0, 1, 2, 3],
            String::new(),
            FileKind::Binary,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert!(!bin.release_clean_utf8_raw_bytes());
        assert_eq!(bin.raw_bytes.len(), 4);

        // Non-UTF-8 or lossy-decoded UTF-8 docs must NOT release raw_bytes.
        let mut lossy = Document::from_parts(
            3,
            None,
            vec![b'c', b'a', b'f', 0xE9],
            "caf\u{FFFD}".to_string(),
            FileKind::PlainText,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        assert!(!lossy.release_clean_utf8_raw_bytes());
        assert_eq!(lossy.raw_bytes.len(), 4);
    }
}
