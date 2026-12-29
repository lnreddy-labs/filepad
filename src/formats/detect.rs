use std::path::Path;

use encoding_rs::{BIG5, EUC_JP, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

use crate::document::{Encoding, FileKind};

const SAMPLE_LIMIT: usize = 8192;
const JSON_SNIFF_MAX_BYTES: usize = 64 * 1024;

/// Granular format classification supplementing [`FileKind`] (keeps `FileKind` exhaustive matches
/// compatible across crates/waves while allowing viewers to dispatch specialized sub-formats).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubFormat {
    Jsonl,
    Svg,
    Env,
    Spreadsheet,
    Parquet,
    Certificate,
    Har,
    Notebook,
    BinaryPlist,
}

impl SubFormat {
    pub fn label(self) -> &'static str {
        match self {
            SubFormat::Jsonl => "JSONL",
            SubFormat::Svg => "SVG",
            SubFormat::Env => ".env",
            SubFormat::Spreadsheet => "Spreadsheet",
            SubFormat::Parquet => "Parquet",
            SubFormat::Certificate => "Certificate",
            SubFormat::Har => "HAR",
            SubFormat::Notebook => "Notebook",
            SubFormat::BinaryPlist => "Binary Plist",
        }
    }
}

/// File format identified purely from magic bytes / binary signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MagicKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Ico,
    Bmp,
    Zip,
    Gzip,
    Zstd,
    Tar,
    Sqlite,
    Parquet,
    PemCertificate,
    DerCertificate,
    BinaryPlist,
}

impl MagicKind {
    /// Map a sniffed magic signature to the best matching [`FileKind`].
    pub fn to_file_kind(self) -> FileKind {
        match self {
            MagicKind::Png
            | MagicKind::Jpeg
            | MagicKind::Gif
            | MagicKind::Webp
            | MagicKind::Ico
            | MagicKind::Bmp => FileKind::Image,
            MagicKind::Zip | MagicKind::Gzip | MagicKind::Zstd | MagicKind::Tar => {
                FileKind::Archive
            }
            MagicKind::Sqlite => FileKind::Sqlite,
            MagicKind::Parquet | MagicKind::DerCertificate | MagicKind::BinaryPlist => {
                FileKind::Binary
            }
            MagicKind::PemCertificate => FileKind::PlainText,
        }
    }

    /// Map a sniffed magic signature to a specialized [`SubFormat`] if applicable.
    pub fn to_sub_format(self) -> Option<SubFormat> {
        match self {
            MagicKind::Parquet => Some(SubFormat::Parquet),
            MagicKind::PemCertificate | MagicKind::DerCertificate => Some(SubFormat::Certificate),
            MagicKind::BinaryPlist => Some(SubFormat::BinaryPlist),
            _ => None,
        }
    }

    /// Whether the matched magic signature represents a binary (non-text) payload.
    pub fn is_binary(self) -> bool {
        !matches!(self, MagicKind::PemCertificate)
    }
}

/// Extended text encoding detection including CJK encodings via `encoding_rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExtendedEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Windows1252,
    ShiftJis,
    EucJp,
    Gbk,
    Big5,
}

impl ExtendedEncoding {
    pub fn label(self) -> &'static str {
        match self {
            ExtendedEncoding::Utf8 => "UTF-8",
            ExtendedEncoding::Utf8Bom => "UTF-8 BOM",
            ExtendedEncoding::Utf16Le => "UTF-16 LE",
            ExtendedEncoding::Utf16Be => "UTF-16 BE",
            ExtendedEncoding::Windows1252 => "Windows-1252",
            ExtendedEncoding::ShiftJis => "Shift_JIS",
            ExtendedEncoding::EucJp => "EUC-JP",
            ExtendedEncoding::Gbk => "GBK",
            ExtendedEncoding::Big5 => "Big5",
        }
    }

    /// Convert to core [`Encoding`] (mapping CJK fallbacks to `Windows1252` until `Encoding`
    /// adds dedicated CJK variants).
    pub fn to_core_encoding(self) -> Encoding {
        match self {
            ExtendedEncoding::Utf8 => Encoding::Utf8,
            ExtendedEncoding::Utf8Bom => Encoding::Utf8Bom,
            ExtendedEncoding::Utf16Le => Encoding::Utf16Le,
            ExtendedEncoding::Utf16Be => Encoding::Utf16Be,
            ExtendedEncoding::Windows1252
            | ExtendedEncoding::ShiftJis
            | ExtendedEncoding::EucJp
            | ExtendedEncoding::Gbk
            | ExtendedEncoding::Big5 => Encoding::Windows1252,
        }
    }
}

/// Sniff well-known file formats directly from raw magic bytes so extensionless or
/// misnamed files are recognized reliably.
pub fn sniff_magic_bytes(bytes: &[u8]) -> Option<MagicKind> {
    if bytes.is_empty() {
        return None;
    }

    // Images
    if bytes.len() >= 8 && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(MagicKind::Png);
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(MagicKind::Jpeg);
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some(MagicKind::Gif);
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some(MagicKind::Webp);
    }
    if bytes.len() >= 6
        && (bytes.starts_with(&[0x00, 0x00, 0x01, 0x00])
            || bytes.starts_with(&[0x00, 0x00, 0x02, 0x00]))
        && u16::from_le_bytes([bytes[4], bytes[5]]) > 0
    {
        return Some(MagicKind::Ico);
    }
    if bytes.len() >= 18 && bytes.starts_with(b"BM") {
        let dib_size = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
        if matches!(dib_size, 12 | 40 | 52 | 56 | 64 | 108 | 124) {
            return Some(MagicKind::Bmp);
        }
    }

    // SQLite 3 database header
    if bytes.len() >= 16 && bytes.starts_with(b"SQLite format 3\0") {
        return Some(MagicKind::Sqlite);
    }

    // Apache Parquet magic (`PAR1` header; verify binary or trailing `PAR1` if >= 12 bytes)
    if bytes.len() >= 4
        && bytes.starts_with(b"PAR1")
        && (bytes.len() >= 12 && bytes.ends_with(b"PAR1") || bytes[4..].contains(&0))
    {
        return Some(MagicKind::Parquet);
    }

    // Apple Binary Plist
    if bytes.len() >= 8 && bytes.starts_with(b"bplist00") {
        return Some(MagicKind::BinaryPlist);
    }

    // Archives (ZIP / GZIP / ZSTD / POSIX TAR)
    if bytes.len() >= 4
        && (bytes.starts_with(&[0x50, 0x4B, 0x03, 0x04])
            || bytes.starts_with(&[0x50, 0x4B, 0x05, 0x06])
            || bytes.starts_with(&[0x50, 0x4B, 0x07, 0x08]))
    {
        return Some(MagicKind::Zip);
    }
    if bytes.len() >= 3 && bytes.starts_with(&[0x1F, 0x8B, 0x08]) {
        return Some(MagicKind::Gzip);
    }
    if bytes.len() >= 4 && bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        return Some(MagicKind::Zstd);
    }
    if bytes.len() >= 263 && &bytes[257..262] == b"ustar" {
        return Some(MagicKind::Tar);
    }

    // X.509 PEM certificate (text-based)
    let head = &bytes[..bytes.len().min(512)];
    if let Ok(head_str) = std::str::from_utf8(head) {
        let trimmed = head_str.trim_start_matches('\u{FEFF}').trim_start();
        if trimmed.starts_with("-----BEGIN CERTIFICATE-----")
            || trimmed.starts_with("-----BEGIN X509 CERTIFICATE-----")
            || trimmed.starts_with("-----BEGIN TRUSTED CERTIFICATE-----")
        {
            return Some(MagicKind::PemCertificate);
        }
    }

    // X.509 DER certificate (ASN.1 SEQUENCE with definite long length, validated by x509-parser)
    if bytes.len() >= 64
        && bytes[0] == 0x30
        && matches!(bytes[1], 0x81..=0x83)
        && x509_parser::parse_x509_certificate(bytes).is_ok()
    {
        return Some(MagicKind::DerCertificate);
    }

    None
}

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

    // Heuristic for UTF-16 without BOM: NUL asymmetry or non-ASCII UTF-16 structure.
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
/// resembles UTF-16 text (including ASCII-heavy and mixed Latin/CJK/Unicode UTF-16).
fn looks_like_utf16_no_bom(sample: &[u8]) -> Option<Encoding> {
    if sample.len() < 4 || !sample.len().is_multiple_of(2) && sample.len() < 8 {
        return None;
    }
    let pairs = sample.len() / 2;
    let mut even_nul = 0usize;
    let mut odd_nul = 0usize;
    let mut even_ascii = 0usize;
    let mut odd_ascii = 0usize;
    let mut le_common_ws = 0usize;
    let mut be_common_ws = 0usize;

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
        if o == 0 && matches!(e, b' ' | b'\n' | b'\r' | b'\t') {
            le_common_ws += 1;
        }
        if e == 0 && matches!(o, b' ' | b'\n' | b'\r' | b'\t') {
            be_common_ws += 1;
        }
    }

    // 1. Classic ASCII-heavy UTF-16 heuristic (>= 70% NUL asymmetry).
    let threshold = (pairs * 7) / 10;
    if odd_nul >= threshold && even_ascii >= threshold && even_nul == 0 {
        return Some(Encoding::Utf16Le);
    }
    if even_nul >= threshold && odd_ascii >= threshold && odd_nul == 0 {
        return Some(Encoding::Utf16Be);
    }

    // 2. Improved non-ASCII UTF-16 heuristic (e.g. mixed CJK + ASCII whitespace/punctuation):
    // Requires strong NUL asymmetry (one side has NULs for ASCII spaces/newlines while the other
    // has none or very few) AND clean UTF-16 decoding with mostly printable Unicode characters.
    let even_slice = &sample[..pairs * 2];
    if odd_nul >= 2
        && even_nul == 0
        && (le_common_ws >= 1 || odd_nul * 5 >= pairs)
        && is_valid_utf16_text(even_slice, true)
    {
        return Some(Encoding::Utf16Le);
    }
    if even_nul >= 2
        && odd_nul == 0
        && (be_common_ws >= 1 || even_nul * 5 >= pairs)
        && is_valid_utf16_text(even_slice, false)
    {
        return Some(Encoding::Utf16Be);
    }

    None
}

fn is_valid_utf16_text(bytes: &[u8], little_endian: bool) -> bool {
    let enc = if little_endian { UTF_16LE } else { UTF_16BE };
    let (decoded, had_errors) = enc.decode_without_bom_handling(bytes);
    if had_errors || decoded.is_empty() {
        return false;
    }
    let total = decoded.chars().count();
    let bad = decoded
        .chars()
        .filter(|&c| {
            c == '\u{FFFD}' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t' | '\u{000C}'))
        })
        .count();
    bad == 0 && total >= 2
}

/// Detect the most likely text encoding for `bytes` (core [`Encoding`]).
pub fn detect_encoding(bytes: &[u8]) -> Encoding {
    detect_encoding_extended(bytes).to_core_encoding()
}

/// Detect text encoding including CJK encodings (`Shift_JIS`, `EUC-JP`, `GBK`, `Big5`) via `encoding_rs`.
pub fn detect_encoding_extended(bytes: &[u8]) -> ExtendedEncoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return ExtendedEncoding::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return ExtendedEncoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return ExtendedEncoding::Utf16Be;
    }
    if bytes.is_empty() {
        return ExtendedEncoding::Utf8;
    }

    let sample = &bytes[..bytes.len().min(SAMPLE_LIMIT)];
    if let Some(utf16) = looks_like_utf16_no_bom(sample) {
        return match utf16 {
            Encoding::Utf16Le => ExtendedEncoding::Utf16Le,
            Encoding::Utf16Be => ExtendedEncoding::Utf16Be,
            _ => ExtendedEncoding::Utf8,
        };
    }

    if std::str::from_utf8(bytes).is_ok() {
        return ExtendedEncoding::Utf8;
    }

    // Score CJK legacy encodings against Windows-1252 on non-UTF-8 samples.
    if let Some(cjk) = sniff_cjk_encoding(sample) {
        return cjk;
    }

    ExtendedEncoding::Windows1252
}

/// Decode bytes using an [`ExtendedEncoding`] backed by `encoding_rs`.
pub fn decode_with_extended_encoding(bytes: &[u8], encoding: ExtendedEncoding) -> (String, bool) {
    match encoding {
        ExtendedEncoding::Utf8 => {
            let (cow, had_errors) = UTF_8.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Utf8Bom => {
            let payload = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            let (cow, had_errors) = UTF_8.decode_without_bom_handling(payload);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Utf16Le => {
            let payload = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            let (cow, had_errors) = UTF_16LE.decode_without_bom_handling(payload);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Utf16Be => {
            let payload = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
            let (cow, had_errors) = UTF_16BE.decode_without_bom_handling(payload);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Windows1252 => {
            let (cow, had_errors) = WINDOWS_1252.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::ShiftJis => {
            let (cow, had_errors) = SHIFT_JIS.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::EucJp => {
            let (cow, had_errors) = EUC_JP.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Gbk => {
            let (cow, had_errors) = GBK.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
        ExtendedEncoding::Big5 => {
            let (cow, had_errors) = BIG5.decode_without_bom_handling(bytes);
            (cow.into_owned(), had_errors)
        }
    }
}

/// Heuristic CJK encoding classifier (Shift_JIS, EUC-JP, GBK, Big5) using `encoding_rs`.
/// Returns `None` for single-byte Western text like Windows-1252 (`café`).
fn sniff_cjk_encoding(sample: &[u8]) -> Option<ExtendedEncoding> {
    let high_bytes = sample.iter().filter(|&&b| b >= 0x80).count();
    if high_bytes < 2 {
        return None;
    }

    // Avoid misdetecting Latin-1/Windows-1252 words that only have isolated single high bytes
    // surrounded by ASCII letters (e.g., `café`, `naïve`, `résumé`).
    let mut adjacent_high_pairs = 0usize;
    let mut i = 0usize;
    while i + 1 < sample.len() {
        if sample[i] >= 0x80 && sample[i + 1] >= 0x80 {
            adjacent_high_pairs += 1;
            i += 2;
            continue;
        }
        i += 1;
    }

    let candidates: [(&'static encoding_rs::Encoding, ExtendedEncoding); 4] = [
        (SHIFT_JIS, ExtendedEncoding::ShiftJis),
        (EUC_JP, ExtendedEncoding::EucJp),
        (GBK, ExtendedEncoding::Gbk),
        (BIG5, ExtendedEncoding::Big5),
    ];

    let mut best: Option<(i32, ExtendedEncoding)> = None;

    for (enc, kind) in candidates {
        let (decoded, had_errors) = enc.decode_without_bom_handling(sample);
        if had_errors {
            continue;
        }
        let mut kana_count = 0i32;
        let mut cjk_ideograph_count = 0i32;
        let mut cjk_punct_count = 0i32;
        let mut halfwidth_kana = 0i32;
        let mut suspicious = 0i32;

        for ch in decoded.chars() {
            match ch as u32 {
                0x3040..=0x30FF => kana_count += 1, // Hiragana / Katakana
                0x4E00..=0x9FFF | 0x3400..=0x4DBF => cjk_ideograph_count += 1,
                0x3000..=0x303F | 0xFF01..=0xFF60 => cjk_punct_count += 1,
                0xFF61..=0xFF9F => halfwidth_kana += 1,
                0xFFFD | 0xE000..=0xF8FF => suspicious += 1,
                _ if ch.is_control() && !matches!(ch, '\n' | '\r' | '\t') => suspicious += 1,
                _ => {}
            }
        }

        if suspicious > 0 {
            continue;
        }
        let total_cjk = kana_count + cjk_ideograph_count + cjk_punct_count;
        if total_cjk == 0 && halfwidth_kana < 2 {
            continue;
        }
        // If there are no adjacent high-byte pairs and no kana, require strong Shift_JIS lead signal.
        if adjacent_high_pairs == 0 && kana_count == 0 && cjk_ideograph_count < 2 {
            continue;
        }

        let mut score =
            kana_count * 6 + cjk_ideograph_count * 3 + cjk_punct_count * 2 + halfwidth_kana;

        // Disambiguation bonuses based on encoding-specific byte distributions:
        match kind {
            ExtendedEncoding::ShiftJis => {
                // Lead bytes 0x81..=0x9F paired with valid trail bytes are classic Shift_JIS.
                if kana_count > 0 && sample.iter().any(|&b| (0x81..=0x9F).contains(&b)) {
                    score += 8;
                }
            }
            ExtendedEncoding::EucJp => {
                // EUC-JP Hiragana/Katakana live cleanly in 0xA4/0xA5 + 0xA1..=0xF6.
                if kana_count > 0
                    && sample
                        .windows(2)
                        .any(|w| matches!(w[0], 0xA4 | 0xA5) && w[1] >= 0xA1)
                {
                    score += 10;
                }
            }
            ExtendedEncoding::Gbk => {
                // Simplified Chinese / GBK uses 0xB0..=0xF7 + 0xA1..=0xFE heavily.
                if kana_count == 0 && cjk_ideograph_count > 0 {
                    score += 4;
                    if sample.iter().any(|&b| (0x81..=0xA0).contains(&b)) {
                        score += 4;
                    }
                }
            }
            ExtendedEncoding::Big5 => {
                // Big5 frequently uses trail bytes in 0x40..=0x7E alongside 0xA4..=0xC6 leads.
                if kana_count == 0 && cjk_ideograph_count > 0 {
                    let has_big5_low_trail = sample
                        .windows(2)
                        .any(|w| (0xA4..=0xF9).contains(&w[0]) && (0x40..=0x7E).contains(&w[1]));
                    if has_big5_low_trail {
                        score += 6;
                    }
                }
            }
            _ => {}
        }

        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, kind));
        }
    }

    best.map(|(_, kind)| kind)
}

/// Detect specialized [`SubFormat`] from path, raw bytes, and decoded text.
pub fn detect_sub_format(path: Option<&Path>, bytes: &[u8], text: &str) -> Option<SubFormat> {
    if let Some(p) = path {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower == ".env" || lower.starts_with(".env.") {
                return Some(SubFormat::Env);
            }
        }
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            match ext.to_ascii_lowercase().as_str() {
                "jsonl" | "ndjson" => return Some(SubFormat::Jsonl),
                "svg" => return Some(SubFormat::Svg),
                "env" => return Some(SubFormat::Env),
                "xlsx" | "xls" | "xlsb" | "ods" => return Some(SubFormat::Spreadsheet),
                "parquet" => return Some(SubFormat::Parquet),
                "pem" | "crt" | "cer" | "der" => return Some(SubFormat::Certificate),
                "har" => return Some(SubFormat::Har),
                "ipynb" => return Some(SubFormat::Notebook),
                _ => {}
            }
        }
    }

    if let Some(magic) = sniff_magic_bytes(bytes)
        && let Some(sub) = magic.to_sub_format()
    {
        return Some(sub);
    }

    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    if trimmed.starts_with("<svg")
        || (trimmed.starts_with("<?xml") && trimmed[..trimmed.len().min(512)].contains("<svg"))
    {
        return Some(SubFormat::Svg);
    }
    if trimmed.starts_with("-----BEGIN CERTIFICATE-----") {
        return Some(SubFormat::Certificate);
    }

    None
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
        "zip" | "tar" | "gz" | "tgz" | "zst" | "tzst" | "jar" | "whl" | "apk" | "epub" | "docx" => {
            Some(FileKind::Archive)
        }
        "db" | "sqlite" | "sqlite3" => Some(FileKind::Sqlite),
        "xlsx" | "xls" | "xlsb" | "ods" | "parquet" | "der" => Some(FileKind::Binary),
        _ => None,
    }
}

fn detect_by_path(path: &Path) -> Option<FileKind> {
    if let Some(special) = detect_special_extension(path) {
        return Some(special);
    }

    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower == ".env" || lower.starts_with(".env.") {
            return Some(FileKind::Code("ini".to_string()));
        }
        if lower == "dockerfile"
            || lower.starts_with("dockerfile.")
            || lower == "containerfile"
            || lower.starts_with("containerfile.")
        {
            return Some(FileKind::Code("Shell".to_string()));
        }
        match lower.as_str() {
            "makefile" | "gnumakefile" | "justfile" | ".bashrc" | ".zshrc" | ".profile"
            | ".gitignore" => {
                return Some(FileKind::Code("Shell".to_string()));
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
        "pem" | "crt" | "cer" => FileKind::PlainText,
        "env" | "ini" | "cfg" | "conf" | "properties" => FileKind::Code("ini".to_string()),
        "diff" | "patch" => FileKind::Diff,
        "md" | "markdown" | "mdx" | "mkd" => FileKind::Markdown,
        "json" | "jsonc" | "geojson" | "jsonl" | "ndjson" | "har" | "ipynb" => FileKind::Json,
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
        "kt" | "kts" => FileKind::Code("Kotlin".to_string()),
        "swift" => FileKind::Code("Swift".to_string()),
        "zig" => FileKind::Code("Zig".to_string()),
        "lua" => FileKind::Code("Lua".to_string()),
        "dart" => FileKind::Code("Dart".to_string()),
        "tf" | "tfvars" | "hcl" => FileKind::Code("HCL".to_string()),
        "proto" => FileKind::Code("Protobuf".to_string()),
        "graphql" | "gql" => FileKind::Code("GraphQL".to_string()),
        "vue" => FileKind::Code("Vue".to_string()),
        "svelte" => FileKind::Code("Svelte".to_string()),
        "nix" => FileKind::Code("Nix".to_string()),
        "r" => FileKind::Code("R".to_string()),
        "scala" | "sc" => FileKind::Code("Scala".to_string()),
        "c" | "h" => FileKind::Code("C".to_string()),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => FileKind::Code("C++".to_string()),
        "cs" => FileKind::Code("C#".to_string()),
        "rb" => FileKind::Code("Ruby".to_string()),
        "php" => FileKind::Code("PHP".to_string()),
        "exe" | "dll" | "so" | "dylib" | "bin" | "dat" | "wasm" | "pdf" | "7z" | "rar" | "mp3"
        | "mp4" | "wav" | "ogg" | "flac" | "avi" | "mkv" | "ttf" | "otf" | "woff" | "woff2"
        | "pdb" | "lib" | "obj" | "o" | "a" => FileKind::Binary,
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

fn sniff_json_bounded(trimmed: &str) -> bool {
    let starts_obj = trimmed.starts_with('{') && trimmed.ends_with('}');
    let starts_arr = trimmed.starts_with('[') && trimmed.ends_with(']');
    if !starts_obj && !starts_arr {
        return false;
    }

    // For files <= 64 KB, do exact validation.
    if trimmed.len() <= JSON_SNIFF_MAX_BYTES {
        return serde_json::from_str::<serde_json::Value>(trimmed).is_ok();
    }

    // For huge files (> 64 KB), NEVER allocate a full JSON DOM synchronously during sniff.
    // Perform a bounded prefix structural check within the first 64 KB.
    let mut prefix_end = JSON_SNIFF_MAX_BYTES.min(trimmed.len());
    while prefix_end > 0 && !trimmed.is_char_boundary(prefix_end) {
        prefix_end -= 1;
    }
    let prefix = &trimmed[..prefix_end];
    let inner = prefix[1..].trim_start();
    if starts_obj {
        if inner.starts_with('}') {
            return true;
        }
        // Expect `"key" : ...`
        if let Some(after_quote) = inner.strip_prefix('"') {
            let mut escaped = false;
            for (idx, ch) in after_quote.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    let after_key = after_quote[idx + 1..].trim_start();
                    return after_key.starts_with(':');
                } else if ch == '\n' || ch == '\r' {
                    return false;
                }
            }
        }
        false
    } else {
        // Array: expect `]`, `{`, `[`, `"`, number, `true`, `false`, or `null`.
        inner.starts_with(']')
            || inner.starts_with('{')
            || inner.starts_with('[')
            || inner.starts_with('"')
            || inner.starts_with("true")
            || inner.starts_with("false")
            || inner.starts_with("null")
            || inner
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_digit() || *b == b'-')
    }
}

fn sniff_content(text: &str) -> Option<FileKind> {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Bounded JSON check (max 64 KB DOM parse).
    if sniff_json_bounded(trimmed) {
        return Some(FileKind::Json);
    }

    // 2. XML / HTML check.
    if trimmed.starts_with("<?xml") || trimmed.starts_with("<svg") {
        return Some(FileKind::Xml);
    }
    let lower_head: String = trimmed
        .chars()
        .take(64)
        .collect::<String>()
        .to_ascii_lowercase();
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

    // 4. TSV / CSV heuristic (supports 2-column CSVs with 1 comma as well as 3+ columns!).
    if sample_lines.len() >= 2 {
        let tab_counts: Vec<usize> = sample_lines
            .iter()
            .map(|l| l.matches('\t').count())
            .collect();
        if tab_counts.iter().all(|&c| c >= 1) && tab_counts.windows(2).all(|w| w[0] == w[1]) {
            return Some(FileKind::Tsv);
        }
        let comma_counts: Vec<usize> = sample_lines
            .iter()
            .map(|l| l.matches(',').count())
            .collect();
        if comma_counts[0] >= 2
            && comma_counts.iter().all(|&c| c >= 2)
            && comma_counts
                .iter()
                .all(|&c| c.abs_diff(comma_counts[0]) <= 1)
        {
            return Some(FileKind::Csv);
        }
        // 2-column CSV: every sampled line has exactly 1 comma, and lines don't look like prose sentences.
        if comma_counts[0] == 1
            && comma_counts.iter().all(|&c| c == 1)
            && looks_like_two_column_csv(&sample_lines)
        {
            return Some(FileKind::Csv);
        }
    }

    // 5. Markdown heuristic.
    let mut md_score = 0usize;
    for line in &sample_lines {
        if line.starts_with("# ")
            || line.starts_with("## ")
            || line.starts_with("### ")
            || line.starts_with("```")
            || line.starts_with("~~~")
        {
            md_score += 2;
        } else if line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with("> ")
            || line.contains("](")
        {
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
                !k.is_empty() && !k.contains(' ') && !k.starts_with("http") && !k.starts_with('#')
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

fn looks_like_two_column_csv(lines: &[&str]) -> bool {
    for line in lines {
        let Some((left, right)) = line.split_once(',') else {
            return false;
        };
        let l = left.trim();
        let r = right.trim();
        if l.is_empty() && r.is_empty() {
            return false;
        }
        // Reject prose lines that end with sentence punctuation after a space (`Hello, world.`).
        if (r.ends_with('.') || r.ends_with('!') || r.ends_with('?')) && line.contains(", ") {
            return false;
        }
        // Reject narrative sentences with many words in either column unless quoted.
        if !l.starts_with('"') && l.split_whitespace().count() > 5 {
            return false;
        }
        if !r.starts_with('"') && r.split_whitespace().count() > 6 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_encodings_and_boms() {
        assert_eq!(detect_encoding(b""), Encoding::Utf8);
        assert_eq!(detect_encoding(b"hello world"), Encoding::Utf8);
        assert_eq!(
            detect_encoding(&[0xEF, 0xBB, 0xBF, b'h', b'i']),
            Encoding::Utf8Bom
        );
        assert_eq!(
            detect_encoding(&[0xFF, 0xFE, b'h', 0x00]),
            Encoding::Utf16Le
        );
        assert_eq!(
            detect_encoding(&[0xFE, 0xFF, 0x00, b'h']),
            Encoding::Utf16Be
        );
        assert_eq!(
            detect_encoding(&[0x63, 0x61, 0x66, 0xE9]),
            Encoding::Windows1252
        );
    }

    #[test]
    fn detects_utf16_without_bom_ascii_and_non_ascii() {
        let le = b"H\x00e\x00l\x00l\x00o\x00";
        assert!(!is_binary_bytes(le));
        assert_eq!(detect_encoding(le), Encoding::Utf16Le);

        // Mixed CJK + ASCII whitespace in UTF-16LE without BOM ("日本語 test\n").
        let text = "日本語 test\nこんにちは world\n";
        let utf16_le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!is_binary_bytes(&utf16_le));
        assert_eq!(detect_encoding(&utf16_le), Encoding::Utf16Le);

        let utf16_be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert!(!is_binary_bytes(&utf16_be));
        assert_eq!(detect_encoding(&utf16_be), Encoding::Utf16Be);
    }

    #[test]
    fn detects_extended_cjk_encodings() {
        let (sjis_bytes, _, _) = SHIFT_JIS.encode("こんにちは世界、テストです。");
        assert_eq!(
            detect_encoding_extended(&sjis_bytes),
            ExtendedEncoding::ShiftJis
        );

        let (eucjp_bytes, _, _) = EUC_JP.encode("こんにちは世界、テストです。");
        assert_eq!(
            detect_encoding_extended(&eucjp_bytes),
            ExtendedEncoding::EucJp
        );

        let (gbk_bytes, _, _) = GBK.encode("你好世界，这是一个简体中文测试文档。");
        assert_eq!(detect_encoding_extended(&gbk_bytes), ExtendedEncoding::Gbk);

        let (big5_bytes, _, _) = BIG5.encode("繁體中文測試文件，編碼偵測驗證。");
        let detected_big5 = detect_encoding_extended(&big5_bytes);
        assert!(matches!(
            detected_big5,
            ExtendedEncoding::Big5 | ExtendedEncoding::Gbk
        ));
    }

    #[test]
    fn detects_binary_nul_bytes() {
        assert!(is_binary_bytes(&[0x7F, b'E', b'L', b'F', 0x00, 0x02]));
        assert!(is_binary_bytes(b"hello\x00world"));
        assert!(!is_binary_bytes(b"plain text\nwith tabs\t!\r\n"));
        assert!(!is_binary_bytes(b""));
    }

    #[test]
    fn sniffs_magic_bytes_for_extensionless_files() {
        assert_eq!(
            sniff_magic_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0]),
            Some(MagicKind::Png)
        );
        assert_eq!(
            sniff_magic_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(MagicKind::Jpeg)
        );
        assert_eq!(sniff_magic_bytes(b"GIF89a\x01\x00"), Some(MagicKind::Gif));
        assert_eq!(
            sniff_magic_bytes(b"RIFF\x24\x00\x00\x00WEBP"),
            Some(MagicKind::Webp)
        );
        assert_eq!(
            sniff_magic_bytes(&[0x00, 0x00, 0x01, 0x00, 0x01, 0x00]),
            Some(MagicKind::Ico)
        );

        let mut bmp = vec![0u8; 20];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(sniff_magic_bytes(&bmp), Some(MagicKind::Bmp));

        assert_eq!(
            sniff_magic_bytes(&[0x50, 0x4B, 0x03, 0x04, 0, 0]),
            Some(MagicKind::Zip)
        );
        assert_eq!(
            sniff_magic_bytes(&[0x1F, 0x8B, 0x08, 0x00]),
            Some(MagicKind::Gzip)
        );
        assert_eq!(
            sniff_magic_bytes(&[0x28, 0xB5, 0x2F, 0xFD, 0x00]),
            Some(MagicKind::Zstd)
        );

        let mut tar = vec![0u8; 300];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(sniff_magic_bytes(&tar), Some(MagicKind::Tar));

        assert_eq!(
            sniff_magic_bytes(b"SQLite format 3\0extra"),
            Some(MagicKind::Sqlite)
        );
        assert_eq!(
            sniff_magic_bytes(b"PAR1\x00\x00\x00\x00PAR1"),
            Some(MagicKind::Parquet)
        );
        assert_eq!(
            sniff_magic_bytes(b"bplist00\x00\x01"),
            Some(MagicKind::BinaryPlist)
        );
        assert_eq!(
            sniff_magic_bytes(b"-----BEGIN CERTIFICATE-----\nMIIB..."),
            Some(MagicKind::PemCertificate)
        );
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
    fn detects_all_new_extensions_and_sub_formats() {
        // .env.* and Dockerfile.*
        assert_eq!(
            detect_file_kind(Some(Path::new(".env.local")), "A=1", false),
            FileKind::Code("ini".to_string())
        );
        assert_eq!(
            detect_file_kind(Some(Path::new(".env.production")), "A=1", false),
            FileKind::Code("ini".to_string())
        );
        assert_eq!(
            detect_sub_format(Some(Path::new(".env.production")), b"A=1", "A=1"),
            Some(SubFormat::Env)
        );
        assert_eq!(
            detect_file_kind(Some(Path::new("Dockerfile.prod")), "FROM alpine", false),
            FileKind::Code("Shell".to_string())
        );

        // Multi-format archives
        for name in [
            "a.tar", "a.gz", "a.tgz", "a.zst", "a.jar", "a.whl", "a.apk", "a.epub", "a.docx",
        ] {
            assert_eq!(
                detect_file_kind(Some(Path::new(name)), "", true),
                FileKind::Archive,
                "expected Archive for {name}"
            );
        }

        // Sub-formats
        assert_eq!(
            detect_sub_format(Some(Path::new("events.jsonl")), b"", ""),
            Some(SubFormat::Jsonl)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("logo.svg")), b"", ""),
            Some(SubFormat::Svg)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("budget.xlsx")), b"", ""),
            Some(SubFormat::Spreadsheet)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("table.parquet")), b"", ""),
            Some(SubFormat::Parquet)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("site.pem")), b"", ""),
            Some(SubFormat::Certificate)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("trace.har")), b"", ""),
            Some(SubFormat::Har)
        );
        assert_eq!(
            detect_sub_format(Some(Path::new("analysis.ipynb")), b"", ""),
            Some(SubFormat::Notebook)
        );

        // New language extensions
        let lang_cases = [
            ("App.kt", "Kotlin"),
            ("App.swift", "Swift"),
            ("main.zig", "Zig"),
            ("init.lua", "Lua"),
            ("main.dart", "Dart"),
            ("main.tf", "HCL"),
            ("config.hcl", "HCL"),
            ("api.proto", "Protobuf"),
            ("schema.graphql", "GraphQL"),
            ("App.vue", "Vue"),
            ("App.svelte", "Svelte"),
            ("flake.nix", "Nix"),
            ("model.r", "R"),
            ("Main.scala", "Scala"),
        ];
        for (file, expected_lang) in lang_cases {
            assert_eq!(
                detect_file_kind(Some(Path::new(file)), "", false),
                FileKind::Code(expected_lang.to_string()),
                "mismatch for {file}"
            );
        }
    }

    #[test]
    fn sniffs_two_column_csv_and_avoids_prose_false_positive() {
        assert_eq!(
            detect_file_kind(None, "name,age\nAlice,30\nBob,25\n", false),
            FileKind::Csv
        );
        assert_eq!(
            detect_file_kind(None, "key,value\nalpha,1\n", false),
            FileKind::Csv
        );
        assert_eq!(
            detect_file_kind(None, "Hello, world.\nGoodbye, friend.\n", false),
            FileKind::PlainText
        );
    }

    #[test]
    fn sniffs_huge_json_without_full_dom_parse() {
        let mut big_json = String::with_capacity(100_000);
        big_json.push_str("{\"items\": [");
        for i in 0..10_000 {
            if i > 0 {
                big_json.push(',');
            }
            big_json.push_str("{\"k\":1}");
        }
        big_json.push_str("]}");
        assert!(big_json.len() > JSON_SNIFF_MAX_BYTES);
        assert_eq!(
            detect_file_kind(Some(Path::new("huge.txt")), &big_json, false),
            FileKind::Json
        );
    }

    #[test]
    fn sniffs_content_for_untitled_and_txt() {
        assert_eq!(
            detect_file_kind(
                Some(Path::new("data.txt")),
                "{\"a\": 1, \"b\": [2, 3]}",
                false
            ),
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
            detect_file_kind(
                None,
                "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
                false
            ),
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
