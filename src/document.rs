use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use std::path::PathBuf;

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
    Log,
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
            FileKind::Log => "Log".to_string(),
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
            FileKind::Log => "LOG".to_string(),
            FileKind::Binary => "BIN".to_string(),
        }
    }

    pub fn is_binary(&self) -> bool {
        matches!(self, FileKind::Binary)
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
        )
    }

    pub fn default_view_mode(&self) -> ViewMode {
        match self {
            FileKind::Binary => ViewMode::Hex,
            FileKind::Csv | FileKind::Tsv | FileKind::Log => ViewMode::Preview,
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
        let read_only = kind.is_binary();
        let view_mode = kind.default_view_mode();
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
        }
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

    pub fn byte_len(&self) -> usize {
        if self.kind.is_binary() {
            self.raw_bytes.len()
        } else {
            self.text.len()
        }
    }

    pub fn line_count(&self) -> usize {
        if self.text.is_empty() {
            1
        } else {
            self.text.lines().count()
        }
    }

    pub fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    pub fn word_count(&self) -> usize {
        self.text.split_whitespace().count()
    }

    pub fn set_text(&mut self, text: String) {
        self.line_ending = LineEnding::detect(&text);
        self.text = text;
        self.dirty = true;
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
        }
    }

    pub fn set_encoding(&mut self, encoding: Encoding) {
        if self.encoding != encoding {
            self.encoding = encoding;
            self.dirty = true;
        }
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
        self.path = Some(path);
        self.dirty = false;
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
