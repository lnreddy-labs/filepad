use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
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
}

/// Incremental text edit delta for O(1)-memory undo/redo.
#[derive(Debug, Clone)]
pub struct UndoOp {
    pub byte_offset: usize,
    pub removed: String,
    pub inserted: String,
    pub cursor_line: usize,
    pub cursor_col: usize,
}

/// Entry stored on the undo or redo stack (either a full snapshot or an incremental delta).
#[derive(Debug, Clone)]
pub enum UndoEntry {
    Snapshot(EditSnapshot),
    Delta(UndoOp),
}

/// Split text into lines handling CRLF (`\r\n`), pure CR (`\r`), and LF (`\n`).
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
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

fn clamp_char_boundary(text: &str, idx: usize) -> usize {
    let mut i = idx.min(text.len());
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i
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
                other => other.chars().take(4).collect::<String>().to_ascii_uppercase(),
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
            FileKind::Json | FileKind::Csv | FileKind::Tsv | FileKind::Yaml | FileKind::Toml | FileKind::Xml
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
    /// Monotonically incremented whenever content, kind, encoding, or line ending changes.
    /// Viewers can key parsed-view caches on `(doc.id, doc.revision)`.
    pub revision: u64,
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
                Self::format_size(raw_bytes.len())
            ))
        } else {
            None
        };
        Self {
            id,
            path,
            title,
            raw_bytes,
            text,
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
            last_edit_kind: None,
            last_edit_time: None,
            last_edit_line: None,
        }
    }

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
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("Untitled-{id}"));
        let disk_modified = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        let view_mode = kind.default_view_mode();
        let mut doc = Self {
            id,
            path: Some(path),
            title,
            raw_bytes: Vec::new(),
            text: window_text,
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
        let size = Self::format_size(self.total_file_bytes as usize);
        self.file_size_warning = Some(if self.read_only {
            format!(
                "Streaming mode ({size}) — viewing disk window without loading entire file."
            )
        } else {
            format!(
                "Streaming edit ({size}) — editing current disk window; Ctrl+S saves changes in place."
            )
        });
    }

    pub fn display_name(&self) -> &str {
        &self.title
    }

    pub fn display_path(&self) -> String {
        self.path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| self.title.clone())
    }

    pub fn window_title(&self) -> String {
        if self.dirty {
            format!("● {} — Filepad", self.title)
        } else {
            format!("{} — Filepad", self.title)
        }
    }

    pub fn byte_len(&self) -> usize {
        if self.is_streaming
            || (self.total_file_bytes > 0 && self.raw_bytes.is_empty() && self.text.is_empty())
        {
            self.total_file_bytes as usize
        } else if self.kind.is_binary() {
            self.raw_bytes.len()
        } else {
            self.text.len()
        }
    }

    /// Count lines handling CRLF (`\r\n`), pure CR (`\r`), and LF (`\n`).
    pub fn line_count(&self) -> usize {
        if self.text.is_empty() {
            1
        } else {
            split_lines_cr_aware(&self.text).len()
        }
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn word_count(&self) -> usize {
        self.text.split_whitespace().count()
    }

    pub fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn set_kind(&mut self, kind: FileKind) {
        if self.kind != kind {
            self.kind = kind;
            self.bump_revision();
        }
    }

    pub fn set_text(&mut self, text: String) {
        self.line_ending = LineEnding::detect(&text);
        self.text = text;
        self.dirty = true;
        self.bump_revision();
    }

    /// Insert `s` in place at `byte_idx` (clamped to a valid UTF-8 char boundary)
    /// without cloning the entire document buffer.
    pub fn insert_str_at(&mut self, byte_idx: usize, s: &str) {
        let idx = clamp_char_boundary(&self.text, byte_idx);
        self.text.insert_str(idx, s);
        if s.contains('\n') || s.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.dirty = true;
        self.bump_revision();
    }

    /// Delete bytes in `[start..end]` (clamped to valid UTF-8 char boundaries)
    /// in place without cloning the entire document buffer. Returns removed text.
    pub fn delete_range(&mut self, start: usize, end: usize) -> String {
        let a = clamp_char_boundary(&self.text, start.min(end));
        let b = clamp_char_boundary(&self.text, start.max(end));
        if a == b {
            return String::new();
        }
        let removed: String = self.text.drain(a..b).collect();
        if removed.contains('\n') || removed.contains('\r') {
            self.line_ending = LineEnding::detect(&self.text);
        }
        self.dirty = true;
        self.bump_revision();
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
                && op.removed.is_empty() && op.byte_offset + op.inserted.len() == byte_offset {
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
                && op.inserted.is_empty() {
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
                self.redo_stack.push(UndoEntry::Snapshot(EditSnapshot {
                    text: std::mem::replace(&mut self.text, prev_snap.text),
                    line_ending: std::mem::replace(&mut self.line_ending, prev_snap.line_ending),
                    cursor_line: std::mem::replace(&mut self.cursor_line, prev_snap.cursor_line),
                    cursor_col: std::mem::replace(&mut self.cursor_col, prev_snap.cursor_col),
                }));
            }
            UndoEntry::Delta(op) => {
                let start = clamp_char_boundary(&self.text, op.byte_offset);
                let end = clamp_char_boundary(
                    &self.text,
                    op.byte_offset.saturating_add(op.inserted.len()),
                );
                self.text.replace_range(start..end, &op.removed);
                if op.removed.contains('\n')
                    || op.removed.contains('\r')
                    || op.inserted.contains('\n')
                    || op.inserted.contains('\r')
                {
                    self.line_ending = LineEnding::detect(&self.text);
                }
                let prev_line = std::mem::replace(&mut self.cursor_line, op.cursor_line);
                let prev_col = std::mem::replace(&mut self.cursor_col, op.cursor_col);
                self.redo_stack.push(UndoEntry::Delta(UndoOp {
                    byte_offset: op.byte_offset,
                    removed: op.removed,
                    inserted: op.inserted,
                    cursor_line: prev_line,
                    cursor_col: prev_col,
                }));
            }
        }
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.dirty = true;
        self.bump_revision();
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
                self.undo_stack.push(UndoEntry::Snapshot(EditSnapshot {
                    text: std::mem::replace(&mut self.text, next_snap.text),
                    line_ending: std::mem::replace(&mut self.line_ending, next_snap.line_ending),
                    cursor_line: std::mem::replace(&mut self.cursor_line, next_snap.cursor_line),
                    cursor_col: std::mem::replace(&mut self.cursor_col, next_snap.cursor_col),
                }));
            }
            UndoEntry::Delta(op) => {
                let start = clamp_char_boundary(&self.text, op.byte_offset);
                let end = clamp_char_boundary(
                    &self.text,
                    op.byte_offset.saturating_add(op.removed.len()),
                );
                self.text.replace_range(start..end, &op.inserted);
                if op.removed.contains('\n')
                    || op.removed.contains('\r')
                    || op.inserted.contains('\n')
                    || op.inserted.contains('\r')
                {
                    self.line_ending = LineEnding::detect(&self.text);
                }
                let prev_line = std::mem::replace(&mut self.cursor_line, op.cursor_line);
                let prev_col = std::mem::replace(&mut self.cursor_col, op.cursor_col);
                self.undo_stack.push(UndoEntry::Delta(UndoOp {
                    byte_offset: op.byte_offset,
                    removed: op.removed,
                    inserted: op.inserted,
                    cursor_line: prev_line,
                    cursor_col: prev_col,
                }));
            }
        }
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.dirty = true;
        self.bump_revision();
        true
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
            self.dirty = true;
            self.bump_revision();
        }
    }

    /// Set the target save encoding for this document.
    /// Note: this changes the encoding used on save (`to_save_bytes()`) rather than
    /// re-decoding `raw_bytes`.
    pub fn set_encoding(&mut self, encoding: Encoding) {
        if self.encoding != encoding {
            self.encoding = encoding;
            self.dirty = true;
            self.bump_revision();
        }
    }

    /// Re-decode `self.raw_bytes` using `encoding`, refreshing text and line ending,
    /// clearing undo/redo/selection, bumping revision, and keeping `dirty = false`.
    /// No-op for binary documents.
    pub fn reopen_with_encoding(&mut self, encoding: Encoding) {
        if self.kind.is_binary() {
            return;
        }
        let (decoded, _had_errors) = Encoding::decode(&self.raw_bytes, encoding);
        self.line_ending = LineEnding::detect(&decoded);
        self.text = decoded;
        self.encoding = encoding;
        self.dirty = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selection_anchor = None;
        self.clear_extra_cursors();
        self.last_edit_kind = None;
        self.last_edit_time = None;
        self.last_edit_line = None;
        self.bump_revision();
    }

    pub fn to_save_bytes(&self) -> Vec<u8> {
        if self.kind.is_binary() {
            self.raw_bytes.clone()
        } else {
            Encoding::encode(&self.text, self.encoding)
        }
    }

    pub fn mark_saved(&mut self, path: PathBuf) {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            self.title = name.to_string();
        }
        self.raw_bytes = self.to_save_bytes();
        self.disk_modified = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        self.externally_changed = false;
        self.path = Some(path);
        self.dirty = false;
        self.bump_revision();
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

    pub fn format_size(bytes: usize) -> String {
        const KB: f64 = 1024.0;
        const MB: f64 = 1024.0 * 1024.0;
        const GB: f64 = 1024.0 * 1024.0 * 1024.0;
        let b = bytes as f64;
        if b >= GB {
            format!("{:.2} GB", b / GB)
        } else if b >= MB {
            format!("{:.2} MB", b / MB)
        } else if b >= KB {
            format!("{:.1} KB", b / KB)
        } else {
            format!("{bytes} B")
        }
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
