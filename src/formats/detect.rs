use std::path::Path;

use crate::document::{Encoding, FileKind};

const SAMPLE_LIMIT: usize = 8192;

/// Detect whether raw bytes represent a binary (non-text) file.
pub fn is_binary_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }

    // UTF-16 BOM indicates text even though NUL bytes are expected.
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return false;
    }

    // UTF-8 BOM: check payload after BOM.
    let sample_src = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let sample = &sample_src[..sample_src.len().min(SAMPLE_LIMIT)];

    // Heuristic for UTF-16 without BOM: strong asymmetry of NUL bytes in odd vs even positions.
    if looks_like_utf16_no_bom(sample).is_some() {
        return false;
    }

    // Any NUL byte in a non-UTF-16 file is a strong binary indicator.
    if sample.contains(&0) {
        return true;
    }

    // Count suspicious control bytes (excluding common text controls: tab, LF, CR, FF, BS, ESC).
    let control_count = sample
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x08 | 0x1B))
        .count();

    sample.len() >= 16 && (control_count * 100) / sample.len() > 30
}

/// Returns `Some(Encoding::Utf16Le)` or `Some(Encoding::Utf16Be)` if a BOM-less sample strongly
/// resembles ASCII-heavy UTF-16 text.
fn looks_like_utf16_no_bom(sample: &[u8]) -> Option<Encoding> {
    if sample.len() < 4 {
        return None;
    }
    let pairs = sample.len() / 2;
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    let mut even_ascii = 0usize;
    let mut odd_ascii = 0usize;

    for i in 0..pairs {
        let e = sample[i * 2];
        let o = sample[i * 2 + 1];
        if e == 0 {
            even_nul += 1;
        } else if (0x20..=0x7E).contains(&e) || matches!(e, b'\n' | b'\r' | b'\t') {
            even_ascii += 1;
        }
        if o == 0 {
            odd_nul += 1;
        } else if (0x20..=0x7E).contains(&o) || matches!(o, b'\n' | b'\r' | b'\t') {
            odd_ascii += 1;
        }
    }

    let threshold = (pairs * 7) / 10;
    if odd_nul >= threshold && even_ascii >= threshold && even_nul == 0 {
        Some(Encoding::Utf16Le)
    } else if even_nul >= threshold && odd_ascii >= threshold && odd_nul == 0 {
        Some(Encoding::Utf16Be)
    } else {
        None
    }
}

/// Detect the most likely text encoding for `bytes`.
pub fn detect_encoding(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Encoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Encoding::Utf16Be;
    }
    if bytes.is_empty() {
        return Encoding::Utf8;
    }

    let sample = &bytes[..bytes.len().min(SAMPLE_LIMIT)];
    if let Some(utf16) = looks_like_utf16_no_bom(sample) {
        return utf16;
    }

    if std::str::from_utf8(bytes).is_ok() {
        Encoding::Utf8
    } else {
        Encoding::Windows1252
    }
}

/// Detect `FileKind` using binary flag, path extension/filename, shebang, and content sniffing.
/// Image, Archive, and SQLite extensions are recognized even when `is_binary` is true.
pub fn detect_file_kind(path: Option<&Path>, text: &str, is_binary: bool) -> FileKind {
    if let Some(p) = path
        && let Some(special) = detect_special_extension(p)
    {
        return special;
    }

    if is_binary {
        return FileKind::Binary;
    }

    if let Some(p) = path
        && let Some(kind) = detect_by_path(p)
    {
        // For `.txt` or unknown, fall through to content sniffing if it looks strongly structured.
        if !matches!(kind, FileKind::PlainText) {
            return kind;
        }
        if let Some(sniffed) = sniff_content(text) {
            return sniffed;
        }
        return kind;
    }

    if let Some(shebang_kind) = detect_by_shebang(text) {
        return shebang_kind;
    }

    if let Some(sniffed) = sniff_content(text) {
        return sniffed;
    }

    FileKind::PlainText
}

pub(crate) fn detect_special_extension(path: &Path) -> Option<FileKind> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" => Some(FileKind::Image),
        "zip" => Some(FileKind::Archive),
        "db" | "sqlite" | "sqlite3" => Some(FileKind::Sqlite),
        _ => None,
    }
}

fn detect_by_path(path: &Path) -> Option<FileKind> {
    if let Some(special) = detect_special_extension(path) {
        return Some(special);
    }

    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "dockerfile" | "makefile" | "gnumakefile" | "justfile" | ".bashrc" | ".zshrc"
            | ".profile" | ".gitignore" => {
                return Some(FileKind::Code("Shell".to_string()));
            }
            ".env" => {
                return Some(FileKind::Code("ini".to_string()));
            }
            "readme" | "changelog" | "license" => return Some(FileKind::PlainText),
            _ => {}
        }
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();

    let kind = match ext.as_str() {
        "txt" | "text" => FileKind::PlainText,
        "env" | "ini" | "cfg" | "conf" | "properties" => FileKind::Code("ini".to_string()),
        "diff" | "patch" => FileKind::Diff,
        "md" | "markdown" | "mdx" | "mkd" => FileKind::Markdown,
        "json" | "jsonc" | "geojson" | "jsonl" | "ndjson" => FileKind::Json,
        "csv" => FileKind::Csv,
        "tsv" | "tab" => FileKind::Tsv,
        "yaml" | "yml" => FileKind::Yaml,
        "toml" => FileKind::Toml,
        "xml" | "svg" | "xaml" | "csproj" | "vbproj" | "fsproj" | "props" | "targets" | "plist"
        | "rss" | "atom" | "xsd" | "xsl" => FileKind::Xml,
        "log" => FileKind::Log,
        "rs" => FileKind::Code("Rust".to_string()),
        "js" | "mjs" | "cjs" | "jsx" => FileKind::Code("JavaScript".to_string()),
        "ts" | "mts" | "cts" | "tsx" => FileKind::Code("TypeScript".to_string()),
        "py" | "pyi" | "pyw" => FileKind::Code("Python".to_string()),
        "html" | "htm" => FileKind::Code("HTML".to_string()),
        "css" | "scss" | "sass" | "less" => FileKind::Code("CSS".to_string()),
        "sql" => FileKind::Code("SQL".to_string()),
        "sh" | "bash" | "zsh" | "fish" | "ksh" => FileKind::Code("Shell".to_string()),
        "ps1" | "psm1" | "psd1" => FileKind::Code("PowerShell".to_string()),
        "bat" | "cmd" => FileKind::Code("Shell".to_string()),
        "go" => FileKind::Code("Go".to_string()),
        "java" => FileKind::Code("Java".to_string()),
        "c" | "h" => FileKind::Code("C".to_string()),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => FileKind::Code("C++".to_string()),
        "cs" => FileKind::Code("C#".to_string()),
        "rb" => FileKind::Code("Ruby".to_string()),
        "php" => FileKind::Code("PHP".to_string()),
        "exe" | "dll" | "so" | "dylib" | "bin" | "dat" | "wasm" | "pdf" | "tar" | "gz" | "7z"
        | "rar" | "mp3" | "mp4" | "wav" | "ogg" | "flac" | "avi" | "mkv" | "ttf" | "otf"
        | "woff" | "woff2" | "pdb" | "lib" | "obj" | "o" | "a" => FileKind::Binary,
        _ => return None,
    };

    Some(kind)
}

fn detect_by_shebang(text: &str) -> Option<FileKind> {
    let first = text.lines().next()?.trim();
    if !first.starts_with("#!") {
        return None;
    }
    let lower = first.to_ascii_lowercase();
    if lower.contains("python") {
        Some(FileKind::Code("Python".to_string()))
    } else if lower.contains("node") || lower.contains("deno") || lower.contains("bun") {
        Some(FileKind::Code("JavaScript".to_string()))
    } else if lower.contains("bash")
        || lower.contains("/sh")
        || lower.contains("zsh")
        || lower.contains("fish")
        || lower.contains("env sh")
    {
        Some(FileKind::Code("Shell".to_string()))
    } else if lower.contains("ruby") {
        Some(FileKind::Code("Ruby".to_string()))
    } else if lower.contains("pwsh") || lower.contains("powershell") {
        Some(FileKind::Code("PowerShell".to_string()))
    } else {
        None
    }
}

fn sniff_content(text: &str) -> Option<FileKind> {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. JSON check (only if it starts like JSON).
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && serde_json::from_str::<serde_json::Value>(trimmed).is_ok()
    {
        return Some(FileKind::Json);
    }

    // 2. XML / HTML check.
    if trimmed.starts_with("<?xml") || trimmed.starts_with("<svg") {
        return Some(FileKind::Xml);
    }
    let lower_head: String = trimmed.chars().take(64).collect::<String>().to_ascii_lowercase();
    if lower_head.starts_with("<!doctype html") || lower_head.starts_with("<html") {
        return Some(FileKind::Code("HTML".to_string()));
    }

    let sample_lines: Vec<&str> = trimmed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(30)
        .collect();

    if sample_lines.is_empty() {
        return None;
    }

    // 3. Log lines heuristic.
    let log_hits = sample_lines
        .iter()
        .filter(|line| {
            let (lvl, ts) = crate::formats::log::classify_log_line(line);
            lvl != crate::formats::log::LogLevel::Unknown && ts.is_some()
        })
        .count();
    if log_hits >= 2 || (sample_lines.len() == 1 && log_hits == 1) {
        return Some(FileKind::Log);
    }

    // 4. TSV / CSV heuristic (need at least 2 consistent non-empty lines).
    if sample_lines.len() >= 2 {
        let tab_counts: Vec<usize> = sample_lines.iter().map(|l| l.matches('\t').count()).collect();
        if tab_counts.iter().all(|&c| c >= 1) && tab_counts.windows(2).all(|w| w[0] == w[1]) {
            return Some(FileKind::Tsv);
        }
        let comma_counts: Vec<usize> = sample_lines.iter().map(|l| l.matches(',').count()).collect();
        if comma_counts[0] >= 2
            && comma_counts.iter().all(|&c| c >= 2)
            && comma_counts.iter().all(|&c| c.abs_diff(comma_counts[0]) <= 1)
        {
            return Some(FileKind::Csv);
        }
    }

    // 5. Markdown heuristic.
    let mut md_score = 0usize;
    for line in &sample_lines {
        if line.starts_with("# ") || line.starts_with("## ") || line.starts_with("### ") || line.starts_with("```") || line.starts_with("~~~") {
            md_score += 2;
        } else if line.starts_with("- ") || line.starts_with("* ") || line.starts_with("> ") || line.contains("](") {
            md_score += 1;
        }
    }
    if md_score >= 3 {
        return Some(FileKind::Markdown);
    }

    // 6. TOML heuristic.
    let has_toml_section = sample_lines
        .iter()
        .any(|l| l.starts_with('[') && l.ends_with(']') && l.len() > 2 && !l.contains(' '));
    let toml_kv = sample_lines
        .iter()
        .filter(|l| {
            if let Some((k, v)) = l.split_once('=') {
                let k = k.trim();
                !k.is_empty() && !k.contains(' ') && !v.trim().is_empty()
            } else {
                false
            }
        })
        .count();
    if has_toml_section && toml_kv >= 1 {
        return Some(FileKind::Toml);
    }

    // 7. YAML heuristic.
    if sample_lines.first() == Some(&"---") && sample_lines.len() >= 2 {
        return Some(FileKind::Yaml);
    }
    let yaml_kv = sample_lines
        .iter()
        .filter(|l| {
            if let Some((k, _)) = l.split_once(':') {
                let k = k.trim();
                !k.is_empty()
                    && !k.contains(' ')
                    && !k.starts_with("http")
                    && !k.starts_with('#')
            } else {
                false
            }
        })
        .count();
    if yaml_kv >= 3 && yaml_kv * 2 >= sample_lines.len() {
        return Some(FileKind::Yaml);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_encodings_and_boms() {
        assert_eq!(detect_encoding(b""), Encoding::Utf8);
        assert_eq!(detect_encoding(b"hello world"), Encoding::Utf8);
        assert_eq!(detect_encoding(&[0xEF, 0xBB, 0xBF, b'h', b'i']), Encoding::Utf8Bom);
        assert_eq!(detect_encoding(&[0xFF, 0xFE, b'h', 0x00]), Encoding::Utf16Le);
        assert_eq!(detect_encoding(&[0xFE, 0xFF, 0x00, b'h']), Encoding::Utf16Be);
        assert_eq!(detect_encoding(&[0x63, 0x61, 0x66, 0xE9]), Encoding::Windows1252);
    }

    #[test]
    fn detects_utf16_without_bom() {
        let le = b"H\x00e\x00l\x00l\x00o\x00";
        assert!(!is_binary_bytes(le));
        assert_eq!(detect_encoding(le), Encoding::Utf16Le);
    }

    #[test]
    fn detects_binary_nul_bytes() {
        assert!(is_binary_bytes(&[0x7F, b'E', b'L', b'F', 0x00, 0x02]));
        assert!(is_binary_bytes(b"hello\x00world"));
        assert!(!is_binary_bytes(b"plain text\nwith tabs\t!\r\n"));
        assert!(!is_binary_bytes(b""));
    }

    #[test]
    fn detects_by_extension_and_shebang() {
        assert_eq!(
            detect_file_kind(Some(Path::new("main.rs")), "fn main() {}", false),
            FileKind::Code("Rust".to_string())
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("data.CSV")), "a,b\n1,2", false),
            FileKind::Csv
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("notes.md")), "# Hi", false),
            FileKind::Markdown
        );
        assert_eq!(
            detect_file_kind(None, "#!/usr/bin/env python3\nprint(1)", false),
            FileKind::Code("Python".to_string())
        );
        assert_eq!(
            detect_file_kind(None, "#!/bin/bash\necho hi", false),
            FileKind::Code("Shell".to_string())
        );
    }

    #[test]
    fn sniffs_content_for_untitled_and_txt() {
        assert_eq!(
            detect_file_kind(Some(Path::new("data.txt")), "{\"a\": 1, \"b\": [2, 3]}", false),
            FileKind::Json
        );
        assert_eq!(
            detect_file_kind(None, "name,age,city\nAlice,30,NYC\nBob,25,LA\n", false),
            FileKind::Csv
        );
        assert_eq!(
            detect_file_kind(None, "col1\tcol2\n1\t2\n3\t4\n", false),
            FileKind::Tsv
        );
        assert_eq!(
            detect_file_kind(
                None,
                "2026-01-01 12:00:00 INFO starting\n2026-01-01 12:00:01 ERROR boom\n",
                false
            ),
            FileKind::Log
        );
        assert_eq!(
            detect_file_kind(None, "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n", false),
            FileKind::Toml
        );
    }

    #[test]
    fn detects_diff_and_ini_files() {
        assert_eq!(
            detect_file_kind(Some(Path::new("changes.diff")), "", false),
            FileKind::Diff
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("fix.patch")), "", false),
            FileKind::Diff
        );
        assert_eq!(
            detect_file_kind(Some(Path::new(".env")), "FOO=bar", false),
            FileKind::Code("ini".to_string())
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("app.ini")), "[main]\nk=v", false),
            FileKind::Code("ini".to_string())
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("app.properties")), "a=b", false),
            FileKind::Code("ini".to_string())
        );
    }

    #[test]
    fn detects_image_archive_and_sqlite_even_when_binary() {
        assert_eq!(
            detect_file_kind(Some(Path::new("photo.png")), "", true),
            FileKind::Image
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("pic.JPG")), "", true),
            FileKind::Image
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("bundle.zip")), "", true),
            FileKind::Archive
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("data.sqlite3")), "", true),
            FileKind::Sqlite
        );
    }
}
