//! Pure-Rust file format detection, parsing, formatting, and search modules.

pub mod archive;
pub mod code;
pub mod detect;
pub mod devtools;
pub mod diff_engine;
pub mod hex;
pub mod image_meta;
pub mod json;
pub mod large_file;
pub mod log;
pub mod markdown;
pub mod parquet_fmt;
pub mod search;
pub mod spreadsheet;
pub mod sqlite;
pub mod structured;
pub mod table;
pub mod text_nav;

use std::path::Path;

use crate::document::{Encoding, FileKind, LineEnding};

pub use archive::{ArchiveEntry, list_zip_entries, read_zip_entry_text};
pub use code::{Token, TokenKind, tokenize_line, tokenize_text};
pub use detect::{
    ExtendedEncoding, MagicKind, SubFormat, decode_with_extended_encoding, detect_encoding,
    detect_encoding_extended, detect_file_kind, detect_sub_format, is_binary_bytes,
    sniff_magic_bytes,
};
pub use devtools::{
    DetectedPayload, DetectedPayloadKind, EnvDocument, EnvDuplicate, EnvEntry, EnvMalformed,
    HarArchive, HarEntry, JwtExpiryStatus, JwtInspection, NotebookCell, NotebookCellKind,
    NotebookDocument, NotebookOutput, X509CertInfo, base64_decode, base64_encode, decode_jwt,
    decode_jwt_at, detect_dev_payload, epoch_to_iso8601_utc, har_entry_to_curl, hex_decode,
    inspect_x509_chain, inspect_x509_pem_or_der, inspect_x509_pem_or_der_at, is_likely_secret_key,
    iso8601_utc_to_epoch, mask_secret_value, parse_env_file, parse_har, parse_ipynb,
    sha256_fingerprint_colon, sha256_hex, url_decode, url_encode,
};
pub use diff_engine::{
    DiffDocument, DiffLineKind, DiffRow, DiffSpan, SideBySideCell, SideBySideRow,
    compute_text_diff, parse_unified_patch,
};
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
pub use log::{
    LogLevel, LogLine, LogSummary, ParsedLog, classify_log_line, filter_log_lines, parse_log,
};
pub use markdown::{MarkdownBlock, parse_markdown};
pub use parquet_fmt::{
    ParquetColumnSchema, ParquetMetadataSummary, ParquetPreview, inspect_parquet,
    parquet_viewer_enabled,
};
pub use search::{
    FolderSearchHit, SearchMatch, SearchOptions, find_matches, find_matches_ex,
    find_matches_limited, next_match_index, prev_match_index, replace_matches, search_in_folder,
};
pub use spreadsheet::{
    SpreadsheetView, column_label, export_sheet_csv, export_sheet_json, inspect_spreadsheet,
    inspect_spreadsheet_bytes, spreadsheet_to_csv, spreadsheet_to_json,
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
    pub sub_format: Option<SubFormat>,
    pub encoding: Encoding,
    pub extended_encoding: ExtendedEncoding,
    pub line_ending: LineEnding,
    pub is_binary: bool,
    pub preview_text: String,
}

/// Analyze raw file bytes to detect binary status, encoding, line endings, `FileKind`, and `SubFormat`.
pub fn analyze_file(path: Option<&Path>, bytes: &[u8]) -> FileAnalysis {
    if let Some(p) = path
        && let Some(special) = detect::detect_special_extension(p)
    {
        return FileAnalysis {
            kind: special,
            sub_format: detect_sub_format(path, bytes, ""),
            encoding: Encoding::Utf8,
            extended_encoding: ExtendedEncoding::Utf8,
            line_ending: LineEnding::Lf,
            is_binary: true,
            preview_text: String::new(),
        };
    }

    // Magic-byte sniffing catches extensionless or misnamed binary files (PNG, SQLite, ZIP, Parquet, etc.).
    if let Some(magic) = sniff_magic_bytes(bytes)
        && magic.is_binary()
    {
        return FileAnalysis {
            kind: magic.to_file_kind(),
            sub_format: detect_sub_format(path, bytes, "").or_else(|| magic.to_sub_format()),
            encoding: Encoding::Utf8,
            extended_encoding: ExtendedEncoding::Utf8,
            line_ending: LineEnding::Lf,
            is_binary: true,
            preview_text: String::new(),
        };
    }

    let is_binary = is_binary_bytes(bytes);
    if is_binary {
        return FileAnalysis {
            kind: FileKind::Binary,
            sub_format: detect_sub_format(path, bytes, ""),
            encoding: Encoding::Utf8,
            extended_encoding: ExtendedEncoding::Utf8,
            line_ending: LineEnding::Lf,
            is_binary: true,
            preview_text: String::new(),
        };
    }

    let extended_encoding = detect_encoding_extended(bytes);
    let encoding = extended_encoding.to_core_encoding();
    let (preview_text, _had_errors) = decode_with_extended_encoding(bytes, extended_encoding);
    let line_ending = LineEnding::detect(&preview_text);
    let kind = detect_file_kind(path, &preview_text, false);
    let sub_format = detect_sub_format(path, bytes, &preview_text);

    FileAnalysis {
        kind,
        sub_format,
        encoding,
        extended_encoding,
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
    fn analyzes_extensionless_magic_byte_files() {
        let png = analyze_file(
            Some(Path::new("mystery_blob")),
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0],
        );
        assert!(png.is_binary);
        assert_eq!(png.kind, FileKind::Image);

        let sqlite = analyze_file(None, b"SQLite format 3\0payload");
        assert!(sqlite.is_binary);
        assert_eq!(sqlite.kind, FileKind::Sqlite);

        let parquet = analyze_file(None, b"PAR1\x00\x00\x00\x00PAR1");
        assert!(parquet.is_binary);
        assert_eq!(parquet.sub_format, Some(SubFormat::Parquet));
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
        assert_eq!(
            LineEnding::convert(&converted, LineEnding::Crlf),
            "a\r\nb\r\nc\r\n"
        );
    }
}
