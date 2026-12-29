use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Default number of bytes displayed per hex row.
pub const DEFAULT_BYTES_PER_ROW: usize = 16;

/// Default number of rows rendered per hex page (1024 bytes/page).
pub const DEFAULT_ROWS_PER_PAGE: usize = 64;

const HEX_SEARCH_CHUNK_BYTES: usize = 512 * 1024;
const MAX_C_STRING_PREVIEW_LEN: usize = 64;
/// Plausible Unix timestamp range: 1970-01-01 00:00:01 UTC through 2100-01-01 00:00:00 UTC.
const MIN_PLAUSIBLE_UNIX_TS: i64 = 1;
const MAX_PLAUSIBLE_UNIX_TS: i64 = 4_102_444_800;

/// A single row of a Hex + ASCII dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    pub offset: usize,
    pub hex_bytes: Vec<String>,
    pub raw_bytes: Vec<u8>,
    pub ascii: String,
}

/// Paginated slice of a Hex + ASCII dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexPage {
    pub page: usize,
    pub total_pages: usize,
    pub total_bytes: usize,
    pub bytes_per_row: usize,
    pub rows_per_page: usize,
    pub start_offset: usize,
    pub rows: Vec<HexRow>,
}

/// Build a paginated Hex + ASCII view over `bytes`.
/// Safe for empty inputs and out-of-range page numbers (clamps to last valid page).
pub fn format_hex_page(
    bytes: &[u8],
    page: usize,
    bytes_per_row: usize,
    rows_per_page: usize,
) -> HexPage {
    let bpr = bytes_per_row.max(1);
    let rpp = rows_per_page.max(1);
    let page_size = bpr.saturating_mul(rpp).max(1);
    let total_bytes = bytes.len();

    if total_bytes == 0 {
        return HexPage {
            page: 0,
            total_pages: 1,
            total_bytes: 0,
            bytes_per_row: bpr,
            rows_per_page: rpp,
            start_offset: 0,
            rows: Vec::new(),
        };
    }

    let total_pages = total_bytes.div_ceil(page_size);
    let clamped_page = page.min(total_pages - 1);
    let start_offset = clamped_page * page_size;
    let end_offset = (start_offset + page_size).min(total_bytes);

    let mut rows = Vec::with_capacity((end_offset - start_offset).div_ceil(bpr));
    let mut offset = start_offset;
    while offset < end_offset {
        let row_end = (offset + bpr).min(end_offset);
        let chunk = &bytes[offset..row_end];
        let hex_bytes = chunk.iter().map(|b| format!("{b:02X}")).collect();
        let ascii: String = chunk
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        rows.push(HexRow {
            offset,
            hex_bytes,
            raw_bytes: chunk.to_vec(),
            ascii,
        });
        offset = row_end;
    }

    HexPage {
        page: clamped_page,
        total_pages,
        total_bytes,
        bytes_per_row: bpr,
        rows_per_page: rpp,
        start_offset,
        rows,
    }
}

/// Format up to `max_bytes` of `bytes` as a printable multi-line Hex + ASCII dump string.
pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let page = format_hex_page(
        slice,
        0,
        DEFAULT_BYTES_PER_ROW,
        slice.len().div_ceil(DEFAULT_BYTES_PER_ROW).max(1),
    );
    let mut out = String::new();
    for row in &page.rows {
        out.push_str(&format!("{:08X}  ", row.offset));
        for idx in 0..DEFAULT_BYTES_PER_ROW {
            if let Some(hex) = row.hex_bytes.get(idx) {
                out.push_str(hex);
                out.push(' ');
            } else {
                out.push_str("   ");
            }
            if idx == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.push_str(&row.ascii);
        out.push_str("|\n");
    }
    out
}

/// Interpreted values for a byte offset in a binary buffer.
#[derive(Debug, Clone, Default)]
pub struct ByteInspection {
    pub offset: usize,
    pub u8_val: u8,
    pub i8_val: i8,
    pub binary_bits: String,
    pub i16_le: Option<i16>,
    pub i16_be: Option<i16>,
    pub u16_le: Option<u16>,
    pub u16_be: Option<u16>,
    pub i32_le: Option<i32>,
    pub i32_be: Option<i32>,
    pub u32_le: Option<u32>,
    pub u32_be: Option<u32>,
    pub i64_le: Option<i64>,
    pub i64_be: Option<i64>,
    pub u64_le: Option<u64>,
    pub u64_be: Option<u64>,
    pub f32_le: Option<f32>,
    pub f32_be: Option<f32>,
    pub f64_le: Option<f64>,
    pub f64_be: Option<f64>,
    pub ascii_char: char,
    pub utf8_char: Option<char>,
    pub utf16_le_char: Option<char>,
    pub utf16_be_char: Option<char>,
    pub unix_timestamp_le: Option<String>,
    pub unix_timestamp_be: Option<String>,
    pub c_string: Option<String>,
}

/// Alias for callers expecting `ExtendedByteInspection`.
pub type ExtendedByteInspection = ByteInspection;

/// Inspect integer/float/text/timestamp/C-string interpretations starting at `offset`.
/// Returns `None` if `offset` is out of bounds.
pub fn inspect_bytes_at(bytes: &[u8], offset: usize) -> Option<ByteInspection> {
    let &u8_val = bytes.get(offset)?;
    let ascii_char = if (0x20..=0x7E).contains(&u8_val) {
        u8_val as char
    } else {
        '.'
    };
    let binary_bits = format!("{u8_val:08b}");

    let (u16_le, u16_be, i16_le, i16_be) = if let Some(chunk) = bytes.get(offset..offset + 2) {
        let arr: [u8; 2] = [chunk[0], chunk[1]];
        (
            Some(u16::from_le_bytes(arr)),
            Some(u16::from_be_bytes(arr)),
            Some(i16::from_le_bytes(arr)),
            Some(i16::from_be_bytes(arr)),
        )
    } else {
        (None, None, None, None)
    };

    let (u32_le, u32_be, i32_le, i32_be, f32_le, f32_be) =
        if let Some(chunk) = bytes.get(offset..offset + 4) {
            let arr: [u8; 4] = [chunk[0], chunk[1], chunk[2], chunk[3]];
            (
                Some(u32::from_le_bytes(arr)),
                Some(u32::from_be_bytes(arr)),
                Some(i32::from_le_bytes(arr)),
                Some(i32::from_be_bytes(arr)),
                Some(f32::from_le_bytes(arr)),
                Some(f32::from_be_bytes(arr)),
            )
        } else {
            (None, None, None, None, None, None)
        };

    let (u64_le, u64_be, i64_le, i64_be, f64_le, f64_be) =
        if let Some(chunk) = bytes.get(offset..offset + 8) {
            let arr: [u8; 8] = [
                chunk[0], chunk[1], chunk[2], chunk[3], chunk[4], chunk[5], chunk[6], chunk[7],
            ];
            (
                Some(u64::from_le_bytes(arr)),
                Some(u64::from_be_bytes(arr)),
                Some(i64::from_le_bytes(arr)),
                Some(i64::from_be_bytes(arr)),
                Some(f64::from_le_bytes(arr)),
                Some(f64::from_be_bytes(arr)),
            )
        } else {
            (None, None, None, None, None, None)
        };

    let utf8_char = decode_first_utf8_char(&bytes[offset..]);
    let utf16_le_char = decode_first_utf16_char(&bytes[offset..], true);
    let utf16_be_char = decode_first_utf16_char(&bytes[offset..], false);

    let unix_timestamp_le = i64_le
        .filter(|&ts| (MIN_PLAUSIBLE_UNIX_TS..=MAX_PLAUSIBLE_UNIX_TS).contains(&ts))
        .or_else(|| {
            u32_le
                .map(i64::from)
                .filter(|&ts| (MIN_PLAUSIBLE_UNIX_TS..=MAX_PLAUSIBLE_UNIX_TS).contains(&ts))
        })
        .map(format_unix_timestamp_utc);

    let unix_timestamp_be = i64_be
        .filter(|&ts| (MIN_PLAUSIBLE_UNIX_TS..=MAX_PLAUSIBLE_UNIX_TS).contains(&ts))
        .or_else(|| {
            u32_be
                .map(i64::from)
                .filter(|&ts| (MIN_PLAUSIBLE_UNIX_TS..=MAX_PLAUSIBLE_UNIX_TS).contains(&ts))
        })
        .map(format_unix_timestamp_utc);

    let c_string = extract_c_string_preview(&bytes[offset..], MAX_C_STRING_PREVIEW_LEN);

    Some(ByteInspection {
        offset,
        u8_val,
        i8_val: u8_val as i8,
        binary_bits,
        i16_le,
        i16_be,
        u16_le,
        u16_be,
        i32_le,
        i32_be,
        u32_le,
        u32_be,
        i64_le,
        i64_be,
        u64_le,
        u64_be,
        f32_le,
        f32_be,
        f64_le,
        f64_be,
        ascii_char,
        utf8_char,
        utf16_le_char,
        utf16_be_char,
        unix_timestamp_le,
        unix_timestamp_be,
        c_string,
    })
}

fn decode_first_utf8_char(slice: &[u8]) -> Option<char> {
    if slice.is_empty() {
        return None;
    }
    let max_len = slice.len().min(4);
    for len in 1..=max_len {
        if let Ok(s) = std::str::from_utf8(&slice[..len]) {
            return s.chars().next();
        }
    }
    None
}

fn decode_first_utf16_char(slice: &[u8], little_endian: bool) -> Option<char> {
    if slice.len() < 2 {
        return None;
    }
    let first = if little_endian {
        u16::from_le_bytes([slice[0], slice[1]])
    } else {
        u16::from_be_bytes([slice[0], slice[1]])
    };
    if (0xD800..=0xDBFF).contains(&first) {
        if slice.len() < 4 {
            return None;
        }
        let second = if little_endian {
            u16::from_le_bytes([slice[2], slice[3]])
        } else {
            u16::from_be_bytes([slice[2], slice[3]])
        };
        if !(0xDC00..=0xDFFF).contains(&second) {
            return None;
        }
        let cp = 0x10000 + (((first as u32 - 0xD800) << 10) | (second as u32 - 0xDC00));
        return char::from_u32(cp);
    }
    if (0xDC00..=0xDFFF).contains(&first) {
        return None;
    }
    char::from_u32(first as u32)
}

/// Format a non-negative Unix timestamp (seconds since 1970-01-01 00:00:00 UTC)
/// as `"YYYY-MM-DD HH:MM:SS UTC"` using Howard Hinnant's civil-from-days algorithm.
pub fn format_unix_timestamp_utc(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs_of_day = ts.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02} UTC")
}

fn extract_c_string_preview(slice: &[u8], max_len: usize) -> Option<String> {
    if slice.is_empty() || max_len == 0 {
        return None;
    }
    let nul_pos = slice
        .iter()
        .take(max_len.saturating_add(1))
        .position(|&b| b == 0)
        .unwrap_or_else(|| slice.len().min(max_len));
    if nul_pos == 0 {
        return None;
    }
    let prefix = &slice[..nul_pos.min(max_len)];
    let mut out = String::new();
    let mut i = 0usize;
    while i < prefix.len() {
        if (0x20..=0x7E).contains(&prefix[i]) {
            out.push(prefix[i] as char);
            i += 1;
        } else if let Some(ch) = decode_first_utf8_char(&prefix[i..])
            && !ch.is_control()
        {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Search `bytes` for either a space-separated hex byte sequence (with optional `??` wildcards,
/// e.g. `"DE ?? BE EF"`) or an ASCII/UTF-8 substring. Returns the byte offset of the first match.
pub fn find_hex_or_ascii(bytes: &[u8], query: &str) -> Option<usize> {
    find_hex_or_ascii_from(bytes, query, 0, false)
}

/// Search `bytes` forward or backward from `start_offset` for either a hex pattern (supporting
/// `??` / `?` byte wildcards, e.g. `"DE ?? BE"`) or an ASCII/UTF-8 substring.
///
/// - When `backwards == false`, finds the earliest match with `offset >= start_offset`.
/// - When `backwards == true`, finds the latest match with `offset <= start_offset`.
pub fn find_hex_or_ascii_from(
    bytes: &[u8],
    query: &str,
    start_offset: usize,
    backwards: bool,
) -> Option<usize> {
    let pattern = compile_hex_or_ascii_pattern(query)?;
    find_pattern_in_slice(bytes, &pattern, start_offset, backwards)
}

/// Stream-search a file on disk (supports >16 MB files) forward or backward from `start_offset`
/// for a hex pattern (including `??` wildcards) or ASCII/UTF-8 substring.
///
/// - When `backwards == false`, returns the earliest match at or after `start_offset`.
/// - When `backwards == true`, returns the latest match at or before `start_offset`.
/// - When `cancel` is set to `true`, stops early and returns `Ok(None)`.
pub fn search_hex_in_file(
    path: &Path,
    query: &str,
    start_offset: u64,
    backwards: bool,
    cancel: Option<&AtomicBool>,
) -> io::Result<Option<u64>> {
    let Some(pattern) = compile_hex_or_ascii_pattern(query) else {
        return Ok(None);
    };
    search_hex_in_file_chunked(
        path,
        &pattern,
        start_offset,
        backwards,
        cancel,
        HEX_SEARCH_CHUNK_BYTES,
    )
}

fn search_hex_in_file_chunked(
    path: &Path,
    pattern: &[Option<u8>],
    start_offset: u64,
    backwards: bool,
    cancel: Option<&AtomicBool>,
    chunk_size: usize,
) -> io::Result<Option<u64>> {
    if pattern.is_empty() || chunk_size == 0 {
        return Ok(None);
    }

    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    let pat_len = pattern.len() as u64;
    if total_len < pat_len {
        return Ok(None);
    }

    let eff_chunk = chunk_size.max(pattern.len().saturating_mul(2));
    let overlap = pattern.len().saturating_sub(1) as u64;
    let step = (eff_chunk as u64).saturating_sub(overlap).max(1);
    let mut buf = Vec::with_capacity(eff_chunk);

    if !backwards {
        if start_offset > total_len - pat_len {
            return Ok(None);
        }
        let mut pos = start_offset;
        while pos <= total_len - pat_len {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            let to_read = (eff_chunk as u64).min(total_len - pos) as usize;
            file.seek(SeekFrom::Start(pos))?;
            buf.clear();
            Read::by_ref(&mut file)
                .take(to_read as u64)
                .read_to_end(&mut buf)?;
            if buf.len() < pattern.len() {
                break;
            }
            if let Some(rel) = find_pattern_in_slice(&buf, pattern, 0, false) {
                return Ok(Some(pos + rel as u64));
            }
            if pos + buf.len() as u64 >= total_len {
                break;
            }
            pos = pos.saturating_add(step);
        }
        Ok(None)
    } else {
        let max_match_start = start_offset.min(total_len - pat_len);
        // Window end (exclusive) starts at max_match_start + pat_len.
        let mut window_end = max_match_start + pat_len;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Ok(None);
            }
            let window_start = window_end.saturating_sub(eff_chunk as u64);
            let to_read = (window_end - window_start) as usize;
            if to_read < pattern.len() {
                break;
            }
            file.seek(SeekFrom::Start(window_start))?;
            buf.clear();
            Read::by_ref(&mut file)
                .take(to_read as u64)
                .read_to_end(&mut buf)?;
            if buf.len() >= pattern.len() {
                let max_rel = (max_match_start.saturating_sub(window_start) as usize)
                    .min(buf.len() - pattern.len());
                if let Some(rel) = find_pattern_in_slice(&buf, pattern, max_rel, true) {
                    return Ok(Some(window_start + rel as u64));
                }
            }
            if window_start == 0 {
                break;
            }
            // Slide window backward with overlap so patterns spanning chunk boundary are covered.
            let next_end = window_start.saturating_add(overlap);
            if next_end >= window_end {
                break;
            }
            window_end = next_end;
        }
        Ok(None)
    }
}

fn compile_hex_or_ascii_pattern(query: &str) -> Option<Vec<Option<u8>>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(hex_pat) = parse_hex_wildcard_pattern(trimmed) {
        Some(hex_pat)
    } else {
        Some(query.as_bytes().iter().map(|&b| Some(b)).collect())
    }
}

fn parse_hex_wildcard_pattern(trimmed: &str) -> Option<Vec<Option<u8>>> {
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    let mut has_concrete = false;
    for part in parts {
        if part == "??" || part == "?" {
            out.push(None);
            continue;
        }
        let hex = part
            .strip_prefix("0x")
            .or_else(|| part.strip_prefix("0X"))
            .unwrap_or(part);
        if hex.len() != 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        out.push(Some(u8::from_str_radix(hex, 16).ok()?));
        has_concrete = true;
    }
    if has_concrete { Some(out) } else { None }
}

fn matches_pattern(window: &[u8], pattern: &[Option<u8>]) -> bool {
    window
        .iter()
        .zip(pattern.iter())
        .all(|(&b, pat)| pat.is_none_or(|expected| b == expected))
}

fn find_pattern_in_slice(
    bytes: &[u8],
    pattern: &[Option<u8>],
    start_offset: usize,
    backwards: bool,
) -> Option<usize> {
    let pat_len = pattern.len();
    if pat_len == 0 || bytes.len() < pat_len {
        return None;
    }
    let last_valid_start = bytes.len() - pat_len;
    if !backwards {
        if start_offset > last_valid_start {
            return None;
        }
        for idx in start_offset..=last_valid_start {
            if matches_pattern(&bytes[idx..idx + pat_len], pattern) {
                return Some(idx);
            }
        }
        None
    } else {
        let clamped_start = start_offset.min(last_valid_start);
        for idx in (0..=clamped_start).rev() {
            if matches_pattern(&bytes[idx..idx + pat_len], pattern) {
                return Some(idx);
            }
        }
        None
    }
}

/// Extract printable ASCII/UTF-8 string runs of at least `min_len` characters from `bytes`.
/// Returns `(byte_offset, text)` pairs capped at `max_results`.
pub fn extract_strings(bytes: &[u8], min_len: usize, max_results: usize) -> Vec<(u64, String)> {
    if bytes.is_empty() || max_results == 0 {
        return Vec::new();
    }
    let min_chars = min_len.max(1);
    let mut results = Vec::new();
    let mut i = 0usize;
    let mut run_start = 0usize;
    let mut run = String::new();
    let mut run_chars = 0usize;

    let flush = |results: &mut Vec<(u64, String)>,
                 run_start: usize,
                 run: &mut String,
                 run_chars: &mut usize| {
        if *run_chars >= min_chars && results.len() < max_results {
            results.push((run_start as u64, std::mem::take(run)));
        } else {
            run.clear();
        }
        *run_chars = 0;
    };

    while i < bytes.len() && results.len() < max_results {
        let b = bytes[i];
        if (0x20..=0x7E).contains(&b) {
            if run_chars == 0 {
                run_start = i;
            }
            run.push(b as char);
            run_chars += 1;
            i += 1;
        } else if b >= 0x80
            && let Some(ch) = decode_first_utf8_char(&bytes[i..])
            && !ch.is_control()
        {
            if run_chars == 0 {
                run_start = i;
            }
            run.push(ch);
            run_chars += 1;
            i += ch.len_utf8();
        } else {
            flush(&mut results, run_start, &mut run, &mut run_chars);
            i += 1;
        }
    }

    if results.len() < max_results {
        flush(&mut results, run_start, &mut run, &mut run_chars);
    }

    results
}

/// Identify common binary file formats from leading magic header bytes.
pub fn identify_magic_header(bytes: &[u8]) -> Option<&'static str> {
    if bytes.is_empty() {
        return None;
    }

    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some("PNG image");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("JPEG image");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("GIF image");
    }
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") {
        match &bytes[8..12] {
            b"WEBP" => return Some("WebP image"),
            b"WAVE" => return Some("WAV audio"),
            b"AVI " => return Some("AVI video"),
            _ => {}
        }
    }
    if bytes.starts_with(b"%PDF-") {
        return Some("PDF document");
    }
    if bytes.starts_with(b"SQLite format 3\0") {
        return Some("SQLite 3 database");
    }
    if bytes.starts_with(&[0x7F, b'E', b'L', b'F']) {
        return Some("ELF binary");
    }
    if bytes.starts_with(&[0x00, b'a', b's', b'm']) {
        return Some("WebAssembly (WASM)");
    }
    if bytes.starts_with(b"PAR1") {
        return Some("Apache Parquet");
    }
    if bytes.starts_with(b"bplist") {
        return Some("Apple Binary Plist");
    }
    if bytes.starts_with(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]) {
        return Some("7-Zip archive");
    }
    if bytes.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]) {
        return Some("XZ archive");
    }
    if bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        return Some("Zstandard (ZSTD) archive");
    }
    if bytes.starts_with(&[0x1F, 0x8B]) {
        return Some("GZIP archive");
    }
    if bytes.starts_with(b"BZh") {
        return Some("BZIP2 archive");
    }
    if bytes.starts_with(b"Rar!\x1A\x07") {
        return Some("RAR archive");
    }
    if bytes.starts_with(&[b'P', b'K', 0x03, 0x04])
        || bytes.starts_with(&[b'P', b'K', 0x05, 0x06])
        || bytes.starts_with(&[b'P', b'K', 0x07, 0x08])
    {
        return Some("ZIP archive");
    }
    if bytes.starts_with(&[0xFE, 0xED, 0xFA, 0xCE])
        || bytes.starts_with(&[0xCE, 0xFA, 0xED, 0xFE])
        || bytes.starts_with(&[0xFE, 0xED, 0xFA, 0xCF])
        || bytes.starts_with(&[0xCF, 0xFA, 0xED, 0xFE])
    {
        return Some("Mach-O binary");
    }
    if bytes.starts_with(&[0xCA, 0xFE, 0xBA, 0xBE]) {
        if bytes.len() >= 8 && u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) <= 20 {
            return Some("Mach-O Universal binary");
        }
        return Some("Java class file");
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("ICO icon");
    }
    if bytes.starts_with(&[0x00, 0x00, 0x02, 0x00]) {
        return Some("CUR cursor");
    }
    if bytes.starts_with(b"OggS") {
        return Some("Ogg media");
    }
    if bytes.starts_with(b"fLaC") {
        return Some("FLAC audio");
    }
    if bytes.starts_with(b"ID3") {
        return Some("MP3 audio (ID3)");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return Some("MP4 / ISO Base Media");
    }
    if bytes.starts_with(b"wOFF") {
        return Some("WOFF font");
    }
    if bytes.starts_with(b"wOF2") {
        return Some("WOFF2 font");
    }
    if bytes.starts_with(b"OTTO") {
        return Some("OpenType font");
    }
    if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
        return Some("TAR archive");
    }
    if bytes.starts_with(b"MZ") {
        return Some("PE/MZ executable");
    }
    if bytes.len() >= 14 && bytes.starts_with(b"BM") {
        return Some("BMP image");
    }

    None
}

/// Format bytes as an uppercase space-separated hex string (e.g. `"DE AD BE EF"`).
pub fn format_as_hex_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(3));
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

/// Format bytes as a C `unsigned char` array literal.
pub fn format_as_c_array(bytes: &[u8], name: &str) -> String {
    let ident = if name.trim().is_empty() {
        "data"
    } else {
        name.trim()
    };
    if bytes.is_empty() {
        return format!("const unsigned char {ident}[0] = {{}};");
    }
    let mut out = format!("const unsigned char {ident}[{}] = {{\n", bytes.len());
    for (idx, chunk) in bytes.chunks(12).enumerate() {
        if idx > 0 {
            out.push_str(",\n");
        }
        out.push_str("    ");
        for (j, &b) in chunk.iter().enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            out.push_str(&format!("0x{b:02X}"));
        }
    }
    out.push_str("\n};");
    out
}

/// Encode bytes as standard RFC 4648 Base64.
pub fn format_as_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Overwrite bytes in-place at `offset` inside `buf`.
/// Returns `true` on success, or `false` without mutating `buf` if `offset + replacement.len()`
/// exceeds `buf.len()`.
pub fn patch_bytes_in_memory(buf: &mut [u8], offset: usize, replacement: &[u8]) -> bool {
    let Some(end) = offset.checked_add(replacement.len()) else {
        return false;
    };
    if end > buf.len() {
        return false;
    }
    buf[offset..end].copy_from_slice(replacement);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn paginates_and_clamps_page_index() {
        let data: Vec<u8> = (0u8..=255).collect();
        let p0 = format_hex_page(&data, 0, 16, 4);
        assert_eq!(p0.total_pages, 4);
        assert_eq!(p0.rows.len(), 4);
        assert_eq!(p0.rows[0].offset, 0);
        assert_eq!(p0.rows[0].hex_bytes[0], "00");

        let clamped = format_hex_page(&data, 99, 16, 4);
        assert_eq!(clamped.page, 3);
        assert_eq!(clamped.start_offset, 192);
    }

    #[test]
    fn handles_empty_bytes() {
        let page = format_hex_page(&[], 5, 16, 64);
        assert_eq!(page.page, 0);
        assert_eq!(page.total_pages, 1);
        assert!(page.rows.is_empty());
    }

    #[test]
    fn formats_ascii_dump_safely() {
        let dump = format_hex_dump(b"Hi\x00\xFF!", 64);
        assert!(dump.contains("00000000"));
        assert!(dump.contains("48 69 00 FF 21"));
        assert!(dump.contains("|Hi..!|"));
    }

    #[test]
    fn inspects_bytes_and_finds_hex_or_ascii() {
        let data = [0x01u8, 0x02, 0xDE, 0xAD, 0xBE, 0xEF, b'H', b'i'];
        let info = inspect_bytes_at(&data, 2).unwrap();
        assert_eq!(info.offset, 2);
        assert_eq!(info.u8_val, 0xDE);
        assert_eq!(info.binary_bits, "11011110");
        assert_eq!(info.u16_be, Some(0xDEAD));
        assert_eq!(info.u16_le, Some(0xADDE));
        assert_eq!(info.i16_be, Some(0xDEADu16 as i16));
        assert_eq!(info.i16_le, Some(0xADDEu16 as i16));
        assert_eq!(info.u32_be, Some(0xDEADBEEF));
        assert_eq!(info.u32_le, Some(0xEFBEADDE));
        assert_eq!(info.i32_be, Some(0xDEADBEEFu32 as i32));
        assert_eq!(info.i32_le, Some(0xEFBEADDEu32 as i32));
        assert!(info.f32_le.is_some());
        assert!(info.f32_be.is_some());
        assert_eq!(info.u64_le, None);
        assert_eq!(info.f64_le, None);
        assert_eq!(info.ascii_char, '.');

        let tail = inspect_bytes_at(&data, 7).unwrap();
        assert_eq!(tail.u16_le, None);
        assert_eq!(tail.u32_le, None);
        assert_eq!(tail.ascii_char, 'i');
        assert_eq!(tail.utf8_char, Some('i'));
        assert!(inspect_bytes_at(&data, 8).is_none());

        assert_eq!(find_hex_or_ascii(&data, "DE AD BE EF"), Some(2));
        assert_eq!(find_hex_or_ascii(&data, "Hi"), Some(6));
        assert_eq!(find_hex_or_ascii(&data, "FF FF"), None);
    }

    #[test]
    fn inspects_extended_64bit_floats_unicode_timestamp_and_cstring() {
        // 2024-01-01 00:00:00 UTC = 1704067200
        let ts_bytes = 1_704_067_200i64.to_le_bytes();
        let info = inspect_bytes_at(&ts_bytes, 0).unwrap();
        assert_eq!(info.i64_le, Some(1_704_067_200));
        assert_eq!(info.u64_le, Some(1_704_067_200));
        assert_eq!(info.f64_le, Some(f64::from_le_bytes(ts_bytes)));
        assert_eq!(info.f64_be, Some(f64::from_be_bytes(ts_bytes)));
        assert_eq!(
            info.unix_timestamp_le.as_deref(),
            Some("2024-01-01 00:00:00 UTC")
        );

        let f64_val = std::f64::consts::PI;
        let f64_info = inspect_bytes_at(&f64_val.to_be_bytes(), 0).unwrap();
        assert!((f64_info.f64_be.unwrap() - std::f64::consts::PI).abs() < 1e-12);

        // UTF-8 multi-byte char + C-string
        let mut buf = "café\0tail".as_bytes().to_vec();
        let utf8_info = inspect_bytes_at(&buf, 3).unwrap();
        assert_eq!(utf8_info.utf8_char, Some('é'));
        let cstr_info = inspect_bytes_at(&buf, 0).unwrap();
        assert_eq!(cstr_info.c_string.as_deref(), Some("café"));

        // UTF-16LE / UTF-16BE surrogate pair (😀 = U+1F600 -> 0xD83D, 0xDE00)
        let utf16_le = [0x3Du8, 0xD8, 0x00, 0xDE];
        assert_eq!(
            inspect_bytes_at(&utf16_le, 0).unwrap().utf16_le_char,
            Some('😀')
        );
        let utf16_be = [0xD8u8, 0x3D, 0xDE, 0x00];
        assert_eq!(
            inspect_bytes_at(&utf16_be, 0).unwrap().utf16_be_char,
            Some('😀')
        );

        // Patch bytes in memory
        assert!(patch_bytes_in_memory(&mut buf, 0, b"CAF"));
        assert!(buf.starts_with(b"CAF"));
        let buf_len = buf.len();
        assert!(!patch_bytes_in_memory(&mut buf, buf_len, b"X"));
    }

    #[test]
    fn wildcard_and_directional_hex_search() {
        let data = [
            0x00, 0xDE, 0x11, 0xBE, 0xEF, 0x00, 0xDE, 0x99, 0xBE, 0xEF, 0x00,
        ];
        assert_eq!(find_hex_or_ascii(&data, "DE ?? BE"), Some(1));
        assert_eq!(find_hex_or_ascii_from(&data, "DE ?? BE", 2, false), Some(6));
        assert_eq!(find_hex_or_ascii_from(&data, "DE ?? BE", 7, false), None);
        assert_eq!(find_hex_or_ascii_from(&data, "DE ?? BE", 10, true), Some(6));
        assert_eq!(find_hex_or_ascii_from(&data, "DE ?? BE", 5, true), Some(1));
        assert_eq!(find_hex_or_ascii_from(&data, "DE ?? BE", 0, true), None);

        // Pure "??" treated as literal ASCII rather than matching all bytes
        assert_eq!(find_hex_or_ascii(b"abc??def", "??"), Some(3));
        assert_eq!(find_hex_or_ascii(b"abcdef", "??"), None);
    }

    #[test]
    fn streaming_hex_file_search_forward_backward_boundary_and_cancel() {
        let dir = std::env::temp_dir().join(format!("filepad_hex_stream_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blob.bin");

        let mut data = vec![0xAAu8; 80];
        // Place pattern spanning chunk boundary (chunk=24) at offset 22 and offset 60.
        data[22..26].copy_from_slice(&[0xDE, 0x42, 0xBE, 0xEF]);
        data[60..64].copy_from_slice(&[0xDE, 0x77, 0xBE, 0xEF]);
        fs::write(&path, &data).unwrap();

        let pat = compile_hex_or_ascii_pattern("DE ?? BE EF").unwrap();
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 0, false, None, 24).unwrap(),
            Some(22)
        );
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 23, false, None, 24).unwrap(),
            Some(60)
        );
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 61, false, None, 24).unwrap(),
            None
        );
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 79, true, None, 24).unwrap(),
            Some(60)
        );
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 59, true, None, 24).unwrap(),
            Some(22)
        );
        assert_eq!(
            search_hex_in_file_chunked(&path, &pat, 21, true, None, 24).unwrap(),
            None
        );

        let cancel = AtomicBool::new(true);
        assert_eq!(
            search_hex_in_file(&path, "DE ?? BE EF", 0, false, Some(&cancel)).unwrap(),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_strings_identifies_magic_headers_and_formats_copy_as() {
        let blob = b"\x00\x01hi\x00hello world\x00\xFF\xFEcaf\xC3\xA9_2026\x00ab";
        let strs = extract_strings(blob, 4, 10);
        assert_eq!(
            strs,
            vec![
                (5, "hello world".to_string()),
                (19, "café_2026".to_string()),
            ]
        );

        assert_eq!(
            identify_magic_header(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("PNG image")
        );
        assert_eq!(
            identify_magic_header(b"RIFF\x10\x00\x00\x00WEBP"),
            Some("WebP image")
        );
        assert_eq!(identify_magic_header(b"%PDF-1.7"), Some("PDF document"));
        assert_eq!(
            identify_magic_header(&[0x28, 0xB5, 0x2F, 0xFD]),
            Some("Zstandard (ZSTD) archive")
        );
        assert_eq!(
            identify_magic_header(b"SQLite format 3\0"),
            Some("SQLite 3 database")
        );
        assert_eq!(identify_magic_header(b"\x7FELF\x02"), Some("ELF binary"));
        assert_eq!(
            identify_magic_header(b"\x00asm\x01\x00\x00\x00"),
            Some("WebAssembly (WASM)")
        );
        assert_eq!(identify_magic_header(b"PAR1"), Some("Apache Parquet"));
        assert_eq!(
            identify_magic_header(b"bplist00"),
            Some("Apple Binary Plist")
        );
        assert_eq!(
            identify_magic_header(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]),
            Some("7-Zip archive")
        );
        let mut tar = vec![0u8; 265];
        tar[257..262].copy_from_slice(b"ustar");
        assert_eq!(identify_magic_header(&tar), Some("TAR archive"));

        assert_eq!(format_as_hex_string(&[0xDE, 0xAD, 0x05]), "DE AD 05");
        assert_eq!(
            format_as_c_array(&[0xDE, 0xAD], "payload"),
            "const unsigned char payload[2] = {\n    0xDE, 0xAD\n};"
        );
        assert_eq!(format_as_base64(b"Man"), "TWFu");
        assert_eq!(format_as_base64(b"Ma"), "TWE=");
        assert_eq!(format_as_base64(b"M"), "TQ==");
        assert_eq!(format_as_base64(b""), "");
    }
}
