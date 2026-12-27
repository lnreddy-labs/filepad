//! Pure-Rust file format detection, parsing, formatting, and search modules.

pub mod archive;
pub mod code;
pub mod detect;
pub mod hex;
pub mod image_meta;
pub mod json;
pub mod large_file;
pub mod log;
pub mod markdown;
pub mod search;
pub mod sqlite;
pub mod structured;
pub mod table;
pub mod text_nav;

use std::path::Path;

use crate::document::{Encoding, FileKind, LineEnding};

pub use archive::{ArchiveEntry, list_zip_entries, read_zip_entry_text};
pub use code::{Token, TokenKind, tokenize_line, tokenize_text};
pub use detect::{detect_encoding, detect_file_kind, is_binary_bytes};
pub use hex::{
    ByteInspection, DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, HexPage, HexRow,
    find_hex_or_ascii, format_hex_dump, format_hex_page, inspect_bytes_at,
};
pub use image_meta::read_image_dimensions;
pub use json::{
    JsonError, JsonNodeKind, JsonStats, JsonTreeRow, JsonValidation, flatten_json, minify_json,
    pretty_print_json, validate_json,
};
pub use large_file::{
    LARGE_FILE_STREAM_THRESHOLD, STREAM_TEXT_WINDOW_BYTES, collect_folder_files, read_file_range,
    read_text_window_exact, search_file_next, search_file_streaming, splice_file_range,
};
pub use log::{LogLevel, LogLine, LogSummary, ParsedLog, classify_log_line, filter_log_lines, parse_log};
pub use markdown::{MarkdownBlock, parse_markdown};
pub use search::{
    FolderSearchHit, SearchMatch, SearchOptions, find_matches, find_matches_ex,
    find_matches_limited, next_match_index, prev_match_index, replace_matches, search_in_folder,
};
pub use sqlite::{SqliteTablePage, list_sqlite_tables, query_sqlite_table_page};
pub use structured::{
    StructuredError, StructuredValidation, pretty_print_toml, pretty_print_xml, pretty_print_yaml,
    validate_toml, validate_xml, validate_yaml,
};
pub use table::{
    ColumnKind, ColumnStats, TableData, parse_csv, parse_table, parse_table_page, parse_tsv,
    sniff_delimiter, table_to_json, table_to_markdown, update_csv_cell,
};
pub use text_nav::{next_word_col, prev_word_col, selection_char_count, word_bounds_at};

/// Unified result of inspecting a file's raw bytes and optional path.
#[derive(Debug, Clone)]
pub struct FileAnalysis {
    pub kind: FileKind,
    pub encoding: Encoding,
    pub line_ending: LineEnding,
    pub is_binary: bool,
    pub preview_text: String,
}

/// Analyze raw file bytes to detect binary status, encoding, line endings, and `FileKind`.
pub fn analyze_file(path: Option<&Path>, bytes: &[u8]) -> FileAnalysis {
    if let Some(p) = path
        && let Some(special) = detect::detect_special_extension(p)
    {
        return FileAnalysis {
            kind: special,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            is_binary: true,
            preview_text: String::new(),
        };
    }

    let is_binary = is_binary_bytes(bytes);
    if is_binary {
        return FileAnalysis {
            kind: FileKind::Binary,
            encoding: Encoding::Utf8,
            line_ending: LineEnding::Lf,
            is_binary: true,
            preview_text: String::new(),
        };
    }

    let encoding = detect_encoding(bytes);
    let (preview_text, _had_errors) = Encoding::decode(bytes, encoding);
    let line_ending = LineEnding::detect(&preview_text);
    let kind = detect_file_kind(path, &preview_text, false);

    FileAnalysis {
        kind,
        encoding,
        line_ending,
        is_binary: false,
        preview_text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn analyzes_binary_json_and_windows1252_files() {
        let bin = analyze_file(Some(Path::new("blob.bin")), &[0x00, 0x01, 0x02, 0x03]);
        assert!(bin.is_binary);
        assert_eq!(bin.kind, FileKind::Binary);

        let json_bytes = b"{\r\n  \"ok\": true\r\n}";
        let json_analysis = analyze_file(Some(Path::new("config.json")), json_bytes);
        assert!(!json_analysis.is_binary);
        assert_eq!(json_analysis.kind, FileKind::Json);
        assert_eq!(json_analysis.encoding, Encoding::Utf8);
        assert_eq!(json_analysis.line_ending, LineEnding::Crlf);

        let w1252 = analyze_file(Some(Path::new("note.txt")), &[0x63, 0x61, 0x66, 0xE9]);
        assert_eq!(w1252.encoding, Encoding::Windows1252);
        assert_eq!(w1252.preview_text, "café");
    }

    #[test]
    fn analyzes_empty_file_and_crlf_conversion() {
        let empty = analyze_file(None, b"");
        assert!(!empty.is_binary);
        assert_eq!(empty.kind, FileKind::PlainText);
        assert_eq!(empty.encoding, Encoding::Utf8);
        assert_eq!(empty.line_ending, LineEnding::Lf);

        let converted = LineEnding::convert("a\r\nb\rc\n", LineEnding::Lf);
        assert_eq!(converted, "a\nb\nc\n");
        assert_eq!(LineEnding::convert(&converted, LineEnding::Crlf), "a\r\nb\r\nc\r\n");
    }
}
