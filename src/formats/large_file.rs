use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};

use crate::document::Encoding;
use crate::formats::detect::{detect_encoding, is_binary_bytes};
use crate::formats::search::{SearchOptions, find_matches_ex};

/// Files larger than this threshold open in disk-window streaming mode.
pub const LARGE_FILE_STREAM_THRESHOLD: u64 = 16 * 1024 * 1024;

/// Default byte window loaded for streaming text viewing (256 KB).
pub const STREAM_TEXT_WINDOW_BYTES: usize = 256 * 1024;

const HEADER_DETECT_BYTES: usize = 64 * 1024;
const LINE_ALIGN_LOOKBACK_BYTES: usize = 4 * 1024;
const SEARCH_CHUNK_BYTES: usize = 512 * 1024;
const SPLICE_BUF_BYTES: usize = 256 * 1024;
const MAX_SEARCH_OVERLAP_BYTES: usize = 64 * 1024;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", "build"];

/// A UTF-8 / encoding-aligned text window read from disk along with its exact raw byte span.
#[derive(Debug, Clone)]
pub struct TextWindow {
    pub text: String,
    pub offset: u64,
    pub raw_byte_len: usize,
    pub total_file_bytes: u64,
}

/// Result of an incremental `tail -f` delta read on a growing file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailDelta {
    pub text: String,
    pub new_offset: u64,
    pub total_file_bytes: u64,
    /// True if the file shrunk on disk (e.g. log truncation/rotation) since `from_offset`.
    pub truncated: bool,
}

/// Seek to `offset` and read up to `len` raw bytes from `path` without loading the whole file.
pub fn read_file_range(path: &Path, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    if offset >= total_len || len == 0 {
        return Ok(Vec::new());
    }
    let to_read = (len as u64).min(total_len - offset) as usize;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(to_read);
    file.take(to_read as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Read up to `max_bytes` from the start of `path` for header/encoding/binary detection.
pub fn read_raw_header(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    read_file_range(path, 0, max_bytes)
}

/// Detect a large file's text encoding and binary status by inspecting only a raw header sample
/// (never decoding lossily first and never loading the whole file).
pub fn detect_large_file_encoding_and_binary(path: &Path) -> io::Result<(Encoding, bool)> {
    let file_len = fs::metadata(path)?.len();
    let header = read_raw_header(path, HEADER_DETECT_BYTES)?;
    if is_binary_bytes(&header) {
        return Ok((Encoding::Utf8, true));
    }
    // If we truncated mid-file, trim any split trailing UTF-8 sequence so valid UTF-8 isn't
    // misclassified as Windows-1252.
    let sample = if (header.len() as u64) < file_len
        && !header.starts_with(&[0xFF, 0xFE])
        && !header.starts_with(&[0xFE, 0xFF])
    {
        let valid_len = trim_incomplete_utf8_tail(&header);
        &header[..valid_len]
    } else {
        &header[..]
    };
    Ok((detect_encoding(sample), false))
}

/// Trim any incomplete trailing multi-byte UTF-8 sequence from `bytes` so a mid-file window
/// boundary never splits a UTF-8 codepoint.
fn trim_incomplete_utf8_tail(bytes: &[u8]) -> usize {
    let len = bytes.len();
    if len == 0 {
        return 0;
    }
    let lookback = len.min(4);
    for back in 1..=lookback {
        let idx = len - back;
        let b = bytes[idx];
        // Continuation byte (10xxxxxx): keep scanning backward for its lead byte.
        if (b & 0xC0) == 0x80 {
            continue;
        }
        let expected = if (b & 0x80) == 0 {
            1
        } else if (b & 0xE0) == 0xC0 {
            2
        } else if (b & 0xF0) == 0xE0 {
            3
        } else if (b & 0xF8) == 0xF0 {
            4
        } else {
            1
        };
        if back < expected {
            return idx;
        }
        return len;
    }
    len
}

fn decode_window_slice(slice: &[u8], offset: u64, encoding: Encoding) -> String {
    match encoding {
        Encoding::Utf8 => String::from_utf8_lossy(slice).into_owned(),
        Encoding::Utf8Bom => {
            if offset == 0 {
                Encoding::decode(slice, Encoding::Utf8Bom).0
            } else {
                String::from_utf8_lossy(slice).into_owned()
            }
        }
        Encoding::Utf16Le => {
            if offset == 0 {
                Encoding::decode(slice, Encoding::Utf16Le).0
            } else {
                UTF_16LE.decode_without_bom_handling(slice).0.into_owned()
            }
        }
        Encoding::Utf16Be => {
            if offset == 0 {
                Encoding::decode(slice, Encoding::Utf16Be).0
            } else {
                UTF_16BE.decode_without_bom_handling(slice).0.into_owned()
            }
        }
        Encoding::Windows1252 => WINDOWS_1252.decode(slice).0.into_owned(),
    }
}

fn encode_text_for_splice(text: &str, offset: u64, encoding: Encoding) -> Vec<u8> {
    if offset == 0 {
        return Encoding::encode(text, encoding);
    }
    // Mid-file splice must NEVER inject a BOM!
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => text.as_bytes().to_vec(),
        Encoding::Utf16Le => {
            let mut out = Vec::with_capacity(text.len() * 2);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            out
        }
        Encoding::Utf16Be => {
            let mut out = Vec::with_capacity(text.len() * 2);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            out
        }
        Encoding::Windows1252 => WINDOWS_1252.encode(text).0.into_owned(),
    }
}

/// Read an encoding-aware, codepoint-aligned text window starting near `offset`.
/// Tracks the exact raw byte span `[offset .. offset + raw_byte_len]` on disk.
pub fn read_text_window_decoded(
    path: &Path,
    offset: u64,
    max_bytes: usize,
    encoding: Encoding,
) -> io::Result<TextWindow> {
    let total_len = fs::metadata(path)?.len();
    let clamped = offset.min(total_len);
    let bytes = read_file_range(path, clamped, max_bytes)?;
    let hit_eof = clamped.saturating_add(bytes.len() as u64) >= total_len;

    let (skip, valid_end) = align_slice_for_encoding(&bytes, clamped, hit_eof, encoding);
    let slice = &bytes[skip..skip + valid_end];
    let actual_start = clamped + skip as u64;
    let text = decode_window_slice(slice, actual_start, encoding);

    Ok(TextWindow {
        text,
        offset: actual_start,
        raw_byte_len: slice.len(),
        total_file_bytes: total_len,
    })
}

fn align_slice_for_encoding(
    bytes: &[u8],
    offset: u64,
    hit_eof: bool,
    encoding: Encoding,
) -> (usize, usize) {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => {
            let mut skip = 0usize;
            if offset > 0 {
                while skip < 3 && skip < bytes.len() && (bytes[skip] & 0xC0) == 0x80 {
                    skip += 1;
                }
            }
            let body = &bytes[skip..];
            let valid_end = if hit_eof {
                body.len()
            } else {
                trim_incomplete_utf8_tail(body)
            };
            (skip, valid_end)
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            let is_le = encoding == Encoding::Utf16Le;
            let mut skip = if offset > 0 && (offset % 2) == 1 && !bytes.is_empty() {
                1
            } else {
                0
            };
            // Skip lone leading low surrogate (0xDC00..=0xDFFF) when starting mid-file.
            if offset > 0 && skip + 2 <= bytes.len() {
                let first_unit = if is_le {
                    u16::from_le_bytes([bytes[skip], bytes[skip + 1]])
                } else {
                    u16::from_be_bytes([bytes[skip], bytes[skip + 1]])
                };
                if (0xDC00..=0xDFFF).contains(&first_unit) {
                    skip += 2;
                }
            }
            let body = &bytes[skip..];
            let mut valid_end = body.len() & !1;
            if !hit_eof && valid_end >= 2 {
                let last_unit = if is_le {
                    u16::from_le_bytes([body[valid_end - 2], body[valid_end - 1]])
                } else {
                    u16::from_be_bytes([body[valid_end - 2], body[valid_end - 1]])
                };
                // Trim unpaired trailing high surrogate (0xD800..=0xDBFF).
                if (0xD800..=0xDBFF).contains(&last_unit) {
                    valid_end -= 2;
                }
            }
            (skip, valid_end)
        }
        Encoding::Windows1252 => (0, bytes.len()),
    }
}

/// Read an encoding-aware text window whose start and end boundaries snap cleanly to line
/// breaks (`\n`), so stepping windows forward/backward never slices lines mid-line or drops bytes.
pub fn read_text_window_aligned(
    path: &Path,
    offset: u64,
    max_bytes: usize,
    encoding: Encoding,
) -> io::Result<TextWindow> {
    let total_len = fs::metadata(path)?.len();
    let mut aligned_start = offset.min(total_len);
    let unit_len: u64 = match encoding {
        Encoding::Utf16Le | Encoding::Utf16Be => 2,
        _ => 1,
    };
    if unit_len == 2 && aligned_start % 2 == 1 {
        aligned_start = aligned_start.saturating_sub(1);
    }

    // Snap start backward to the beginning of the line unless already right after `\n`.
    if aligned_start > 0 && aligned_start < total_len {
        let lookback = (LINE_ALIGN_LOOKBACK_BYTES as u64).min(aligned_start);
        let probe_start = aligned_start - lookback;
        let probe = read_file_range(path, probe_start, lookback as usize)?;
        if let Some(after_nl_rel) = find_last_newline_end(&probe, encoding) {
            // If `after_nl_rel == probe.len()`, `aligned_start` is already right after `\n`.
            aligned_start = probe_start + after_nl_rel as u64;
        } else if probe_start == 0 {
            aligned_start = 0;
        }
    }

    let bytes = read_file_range(path, aligned_start, max_bytes)?;
    let hit_eof = aligned_start.saturating_add(bytes.len() as u64) >= total_len;
    let (skip, mut valid_end) = align_slice_for_encoding(&bytes, aligned_start, hit_eof, encoding);
    let body = &bytes[skip..skip + valid_end];

    // If not at EOF, snap end backward to right after the last `\n` in the window.
    if !hit_eof
        && let Some(after_nl) = find_last_newline_end(body, encoding)
        && after_nl > 0
    {
        valid_end = after_nl;
    }

    let slice = &bytes[skip..skip + valid_end];
    let actual_start = aligned_start + skip as u64;
    let text = decode_window_slice(slice, actual_start, encoding);

    Ok(TextWindow {
        text,
        offset: actual_start,
        raw_byte_len: slice.len(),
        total_file_bytes: total_len,
    })
}

fn find_last_newline_end(bytes: &[u8], encoding: Encoding) -> Option<usize> {
    match encoding {
        Encoding::Utf16Le => {
            let even_len = bytes.len() & !1;
            let mut i = even_len;
            while i >= 2 {
                i -= 2;
                if bytes[i] == b'\n' && bytes[i + 1] == 0 {
                    return Some(i + 2);
                }
            }
            None
        }
        Encoding::Utf16Be => {
            let even_len = bytes.len() & !1;
            let mut i = even_len;
            while i >= 2 {
                i -= 2;
                if bytes[i] == 0 && bytes[i + 1] == b'\n' {
                    return Some(i + 2);
                }
            }
            None
        }
        _ => bytes.iter().rposition(|&b| b == b'\n').map(|pos| pos + 1),
    }
}

/// Read a UTF-8 boundary-aligned text window starting near `offset`, tracking the exact
/// raw byte span `[offset .. offset + raw_byte_len]` on disk so edits can be spliced back safely.
pub fn read_text_window_exact(
    path: &Path,
    offset: u64,
    max_bytes: usize,
) -> io::Result<TextWindow> {
    read_text_window_decoded(path, offset, max_bytes, Encoding::Utf8)
}

/// Read a UTF-8 lossy text window starting near `offset`.
/// Returns `(decoded_text, actual_start_offset, total_file_len)`.
/// When `offset > 0`, skips up to 3 leading UTF-8 continuation bytes so text starts cleanly.
pub fn read_text_window(
    path: &Path,
    offset: u64,
    max_bytes: usize,
) -> io::Result<(String, u64, u64)> {
    let win = read_text_window_exact(path, offset, max_bytes)?;
    Ok((win.text, win.offset, win.total_file_bytes))
}

/// Incremental `tail -f` reader for large UTF-8 files: reads only bytes appended after
/// `from_offset` (up to `max_bytes`), detecting log truncation/rotation when the file shrinks.
pub fn read_tail_delta(path: &Path, from_offset: u64, max_bytes: usize) -> io::Result<TailDelta> {
    read_tail_delta_decoded(path, from_offset, max_bytes, Encoding::Utf8)
}

/// Encoding-aware incremental `tail -f` delta reader.
pub fn read_tail_delta_decoded(
    path: &Path,
    from_offset: u64,
    max_bytes: usize,
    encoding: Encoding,
) -> io::Result<TailDelta> {
    let total_len = fs::metadata(path)?.len();
    let (read_start, truncated) = if total_len < from_offset {
        // File shrunk/rotated: read tail of new file (up to max_bytes).
        let start = total_len.saturating_sub(max_bytes as u64);
        (start, true)
    } else if total_len == from_offset {
        return Ok(TailDelta {
            text: String::new(),
            new_offset: from_offset,
            total_file_bytes: total_len,
            truncated: false,
        });
    } else {
        (from_offset, false)
    };

    if max_bytes == 0 {
        return Ok(TailDelta {
            text: String::new(),
            new_offset: read_start,
            total_file_bytes: total_len,
            truncated,
        });
    }

    let raw = read_file_range(path, read_start, max_bytes)?;
    // Trim any incomplete trailing codepoint even at EOF (writer may still be flushing).
    let (skip, valid_end) = align_slice_for_encoding(&raw, read_start, false, encoding);
    let slice = &raw[skip..skip + valid_end];
    let actual_start = read_start + skip as u64;
    let text = decode_window_slice(slice, actual_start, encoding);
    let new_offset = actual_start + slice.len() as u64;

    Ok(TailDelta {
        text,
        new_offset,
        total_file_bytes: total_len,
        truncated,
    })
}

/// Replace the byte range `[offset .. offset + original_len]` in `source_path` with `replacement`
/// bytes and write the full file to `dest_path` using streaming I/O (low memory usage even for
/// hundreds of megabytes). Writes to a sibling temporary file and atomically renames on success.
/// Returns the new total file size in bytes.
pub fn splice_file_range(
    source_path: &Path,
    dest_path: &Path,
    offset: u64,
    original_len: u64,
    replacement: &[u8],
) -> io::Result<u64> {
    splice_file_range_cancellable(
        source_path,
        dest_path,
        offset,
        original_len,
        replacement,
        None,
    )
}

/// Encoding-aware, cancellable streaming splice: encodes `replacement_text` using `encoding`
/// (preserving BOM only when `offset == 0`) and splices it into `[offset .. offset + original_len]`.
pub fn splice_file_range_with_encoding(
    source_path: &Path,
    dest_path: &Path,
    offset: u64,
    original_len: u64,
    replacement_text: &str,
    encoding: Encoding,
    cancel: Option<&AtomicBool>,
) -> io::Result<u64> {
    let encoded = encode_text_for_splice(replacement_text, offset, encoding);
    splice_file_range_cancellable(
        source_path,
        dest_path,
        offset,
        original_len,
        &encoded,
        cancel,
    )
}

fn splice_file_range_cancellable(
    source_path: &Path,
    dest_path: &Path,
    offset: u64,
    original_len: u64,
    replacement: &[u8],
    cancel: Option<&AtomicBool>,
) -> io::Result<u64> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Streaming save cancelled",
        ));
    }

    let mut source = File::open(source_path)?;
    let total_len = source.metadata()?.len();
    let end_offset = offset
        .checked_add(original_len)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Window byte range overflow"))?;
    if offset > total_len || end_offset > total_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Window range exceeds file size (file may have changed on disk)",
        ));
    }

    let parent = dest_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();

    let (tmp_path, tmp_file) = {
        let mut created = None;
        for attempt in 0..16u32 {
            let candidate = parent.join(format!(".filepad_splice_{pid}_{nanos}_{attempt}.tmp"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => {
                    created = Some((candidate, f));
                    break;
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        created.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Could not create temporary file for streaming save",
            )
        })?
    };

    let write_res: io::Result<()> = (|| {
        let mut writer = BufWriter::with_capacity(SPLICE_BUF_BYTES, tmp_file);
        let mut copy_buf = vec![0u8; SPLICE_BUF_BYTES];

        if offset > 0 {
            copy_exact_cancellable(&mut source, &mut writer, offset, &mut copy_buf, cancel)?;
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Streaming save cancelled",
            ));
        }
        writer.write_all(replacement)?;
        if end_offset < total_len {
            source.seek(SeekFrom::Start(end_offset))?;
            copy_exact_cancellable(
                &mut source,
                &mut writer,
                total_len - end_offset,
                &mut copy_buf,
                cancel,
            )?;
        }
        writer.flush()?;
        let inner = writer.into_inner().map_err(|e| e.into_error())?;
        inner.sync_all()?;
        Ok(())
    })();

    // Close source before rename (required on Windows when source_path == dest_path).
    drop(source);

    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    if let Err(e) = fs::rename(&tmp_path, dest_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }

    let suffix_len = total_len - end_offset;
    Ok(offset
        .saturating_add(replacement.len() as u64)
        .saturating_add(suffix_len))
}

fn copy_exact_cancellable<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    mut remaining: u64,
    buf: &mut [u8],
    cancel: Option<&AtomicBool>,
) -> io::Result<()> {
    while remaining > 0 {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "Streaming save cancelled",
            ));
        }
        let chunk = (remaining as usize).min(buf.len());
        let n = reader.read(&mut buf[..chunk])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Source file truncated during streaming save",
            ));
        }
        writer.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}

/// Maps byte offsets in a lossily decoded UTF-8 string back to exact raw byte offsets in the
/// original byte slice (eliminating +2 byte drift per invalid byte caused by `U+FFFD`).
struct LossyOffsetMap {
    /// `(decoded_byte_pos, raw_byte_pos)` entries at the start of each valid/invalid segment.
    segments: Vec<(usize, usize)>,
}

impl LossyOffsetMap {
    fn decode(raw: &[u8]) -> (String, Option<Self>) {
        if let Ok(valid) = std::str::from_utf8(raw) {
            return (valid.to_string(), None);
        }
        let mut decoded = String::with_capacity(raw.len());
        let mut segments = Vec::new();
        let mut raw_pos = 0usize;

        for chunk in raw.utf8_chunks() {
            let valid = chunk.valid();
            if !valid.is_empty() {
                segments.push((decoded.len(), raw_pos));
                decoded.push_str(valid);
                raw_pos += valid.len();
            }
            let invalid = chunk.invalid();
            if !invalid.is_empty() {
                segments.push((decoded.len(), raw_pos));
                decoded.push('\u{FFFD}');
                raw_pos += invalid.len();
            }
        }
        segments.push((decoded.len(), raw_pos));
        (decoded, Some(Self { segments }))
    }

    fn decoded_to_raw(&self, decoded_offset: usize) -> usize {
        let idx = match self
            .segments
            .binary_search_by_key(&decoded_offset, |&(d, _)| d)
        {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let (d_start, r_start) = self.segments[idx];
        r_start + decoded_offset.saturating_sub(d_start)
    }
}

/// Search across an entire file on disk using overlapping 512 KB chunks so matches spanning
/// chunk boundaries are never missed. Returns `(byte_offset, preview_line)` pairs with exact
/// raw byte offsets (even if the file contains invalid UTF-8 bytes).
pub fn search_file_streaming(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    max_hits: usize,
) -> io::Result<Vec<(u64, String)>> {
    search_file_streaming_cancellable(path, query, opts, start_offset, max_hits, None)
}

/// Cancellable variant of `search_file_streaming`.
pub fn search_file_streaming_cancellable(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    max_hits: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<Vec<(u64, String)>> {
    let overlap = query.len().clamp(4096, MAX_SEARCH_OVERLAP_BYTES);
    search_file_streaming_chunked(
        path,
        query,
        opts,
        start_offset,
        max_hits,
        SEARCH_CHUNK_BYTES,
        overlap,
        cancel,
    )
}

/// Return the byte offset of the first match at or after `start_offset`, if any.
pub fn search_file_next(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
) -> io::Result<Option<u64>> {
    search_file_next_cancellable(path, query, opts, start_offset, None)
}

/// Cancellable variant of `search_file_next`.
pub fn search_file_next_cancellable(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    cancel: Option<&AtomicBool>,
) -> io::Result<Option<u64>> {
    let hits = search_file_streaming_cancellable(path, query, opts, start_offset, 1, cancel)?;
    Ok(hits.into_iter().next().map(|(offset, _)| offset))
}

/// Backward streaming search: returns the exact raw byte offset of the last match starting
/// strictly before `before_offset` (pass `total_len` or `u64::MAX` to search from EOF).
pub fn search_file_prev(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    before_offset: u64,
    cancel: Option<&AtomicBool>,
) -> io::Result<Option<u64>> {
    let overlap = query.len().clamp(4096, MAX_SEARCH_OVERLAP_BYTES);
    search_file_prev_chunked(
        path,
        query,
        opts,
        before_offset,
        SEARCH_CHUNK_BYTES,
        overlap,
        cancel,
    )
}

#[allow(clippy::too_many_arguments)]
fn search_file_streaming_chunked(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    max_hits: usize,
    chunk_size: usize,
    overlap: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<Vec<(u64, String)>> {
    if query.is_empty() || max_hits == 0 {
        return Ok(Vec::new());
    }

    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    if start_offset >= total_len || chunk_size == 0 {
        return Ok(Vec::new());
    }

    let step = chunk_size.saturating_sub(overlap).max(1) as u64;
    let mut pos = start_offset;
    let mut hits = Vec::new();
    let mut last_hit_offset: Option<u64> = None;
    let mut buf = Vec::with_capacity(chunk_size);

    while pos < total_len && hits.len() < max_hits {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        let to_read = (chunk_size as u64).min(total_len - pos) as usize;
        if to_read == 0 {
            break;
        }
        file.seek(SeekFrom::Start(pos))?;
        buf.clear();
        Read::by_ref(&mut file)
            .take(to_read as u64)
            .read_to_end(&mut buf)?;
        if buf.is_empty() {
            break;
        }

        let mut skip = 0usize;
        if pos > 0 {
            while skip < 3 && skip < buf.len() && (buf[skip] & 0xC0) == 0x80 {
                skip += 1;
            }
        }
        let actual_start = pos + skip as u64;
        let (text, offset_map) = LossyOffsetMap::decode(&buf[skip..]);

        for m in find_matches_ex(&text, query, opts) {
            let raw_rel = offset_map
                .as_ref()
                .map_or(m.byte_start, |map| map.decoded_to_raw(m.byte_start));
            let abs_offset = actual_start + raw_rel as u64;
            if abs_offset < start_offset {
                continue;
            }
            if last_hit_offset.is_some_and(|prev| abs_offset <= prev) {
                continue;
            }
            let preview = m.line_text.trim().chars().take(200).collect::<String>();
            hits.push((abs_offset, preview));
            last_hit_offset = Some(abs_offset);
            if hits.len() >= max_hits {
                break;
            }
        }

        if pos + buf.len() as u64 >= total_len {
            break;
        }
        pos = pos.saturating_add(step);
    }

    Ok(hits)
}

fn search_file_prev_chunked(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    before_offset: u64,
    chunk_size: usize,
    overlap: usize,
    cancel: Option<&AtomicBool>,
) -> io::Result<Option<u64>> {
    if query.is_empty() || before_offset == 0 || chunk_size == 0 {
        return Ok(None);
    }

    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    if total_len == 0 {
        return Ok(None);
    }

    // Read a little past `before_offset` (up to `overlap`) so matches starting just before
    // `before_offset` whose text extends past `before_offset` are still matched intact!
    let mut window_end = before_offset.saturating_add(overlap as u64).min(total_len);
    let mut buf = Vec::with_capacity(chunk_size);

    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Ok(None);
        }
        let window_start = window_end.saturating_sub(chunk_size as u64);
        let to_read = (window_end - window_start) as usize;
        if to_read == 0 {
            break;
        }
        file.seek(SeekFrom::Start(window_start))?;
        buf.clear();
        Read::by_ref(&mut file)
            .take(to_read as u64)
            .read_to_end(&mut buf)?;
        if buf.is_empty() {
            break;
        }

        let mut skip = 0usize;
        if window_start > 0 {
            while skip < 3 && skip < buf.len() && (buf[skip] & 0xC0) == 0x80 {
                skip += 1;
            }
        }
        let actual_start = window_start + skip as u64;
        let (text, offset_map) = LossyOffsetMap::decode(&buf[skip..]);

        let mut best_in_chunk: Option<u64> = None;
        for m in find_matches_ex(&text, query, opts) {
            let raw_rel = offset_map
                .as_ref()
                .map_or(m.byte_start, |map| map.decoded_to_raw(m.byte_start));
            let abs_offset = actual_start + raw_rel as u64;
            if abs_offset < before_offset {
                best_in_chunk = Some(abs_offset);
            }
        }
        if best_in_chunk.is_some() {
            return Ok(best_in_chunk);
        }

        if window_start == 0 {
            break;
        }
        let next_end = window_start.saturating_add(overlap as u64);
        if next_end >= window_end {
            break;
        }
        window_end = next_end;
    }

    Ok(None)
}

/// Recursively collect up to `max_files` regular files under `root`,
/// skipping common build/VCS directories, sorted cleanly.
pub fn collect_folder_files(root: &Path, max_files: usize) -> Vec<PathBuf> {
    if max_files == 0 || !root.exists() {
        return Vec::new();
    }

    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(dir) = stack.pop() {
        if files.len() >= max_files {
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<_> = read_dir.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in entries {
            if files.len() >= max_files {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if ft.is_dir() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if SKIP_DIRS.contains(&name_str.as_ref()) {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() {
                files.push(path);
            }
        }
    }

    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_file_range_and_text_window() {
        let dir = std::env::temp_dir().join(format!("filepad_large_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::create_dir_all(dir.join("target")).unwrap();
        let p = dir.join("sample.txt");
        fs::write(&p, "hello café world").unwrap();
        fs::write(dir.join("sub/other.txt"), "ok").unwrap();
        fs::write(dir.join("target/skip.txt"), "no").unwrap();

        let slice = read_file_range(&p, 6, 5).unwrap();
        assert_eq!(slice, "café".as_bytes());

        // Start inside multi-byte 'é' (offset 10 is continuation byte 0xA9).
        let (win, actual, total) = read_text_window(&p, 10, 32).unwrap();
        assert_eq!(actual, 11);
        assert_eq!(total, "hello café world".len() as u64);
        assert_eq!(win, " world");

        let collected = collect_folder_files(&dir, 10);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(collected.len(), 2);
        assert!(collected.iter().any(|x| x.ends_with("sample.txt")));
        assert!(collected.iter().any(|x| x.ends_with("other.txt")));
    }

    #[test]
    fn streaming_search_finds_boundary_matches_regex_prev_and_exact_lossy_offsets() {
        let dir =
            std::env::temp_dir().join(format!("filepad_stream_search_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.log");
        // Place "BOUNDARY_TOKEN" right across offset 32 (chunk_size=32, overlap=20).
        let mut content = "a".repeat(26);
        content.push_str("BOUNDARY_TOKEN");
        content.push_str(&"b".repeat(20));
        content.push_str("item_42\n");
        content.push_str("BOUNDARY_TOKEN\n");
        fs::write(&p, &content).unwrap();

        let plain = SearchOptions::default();
        let hits = search_file_streaming_chunked(&p, "BOUNDARY_TOKEN", plain, 0, 10, 32, 20, None)
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].0, 26);
        assert_eq!(hits[1].0, 68);

        // Backward search across chunk boundaries
        assert_eq!(
            search_file_prev_chunked(&p, "BOUNDARY_TOKEN", plain, u64::MAX, 32, 20, None).unwrap(),
            Some(68)
        );
        assert_eq!(
            search_file_prev_chunked(&p, "BOUNDARY_TOKEN", plain, 68, 32, 20, None).unwrap(),
            Some(26)
        );
        assert_eq!(
            search_file_prev_chunked(&p, "BOUNDARY_TOKEN", plain, 26, 32, 20, None).unwrap(),
            None
        );

        let rx = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
        };
        let next = search_file_next(&p, r"item_\d+", rx, 0).unwrap();
        assert_eq!(next, Some(60));

        // Cancellation
        let cancel = AtomicBool::new(true);
        assert!(
            search_file_streaming_cancellable(&p, "BOUNDARY_TOKEN", plain, 0, 10, Some(&cancel))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            search_file_prev(&p, "BOUNDARY_TOKEN", plain, u64::MAX, Some(&cancel)).unwrap(),
            None
        );

        // Exact raw byte offset despite invalid UTF-8 bytes preceding the match!
        let bad_utf8 = dir.join("invalid_utf8.txt");
        let mut raw = vec![0xFF, 0xFE, b'x', 0x80, b'y']; // 5 raw bytes (3 invalid -> would drift +6!)
        raw.extend_from_slice(b"NEEDLE");
        fs::write(&bad_utf8, &raw).unwrap();
        assert_eq!(
            search_file_next(&bad_utf8, "NEEDLE", plain, 0).unwrap(),
            Some(5)
        );
        assert_eq!(
            search_file_prev(&bad_utf8, "NEEDLE", plain, u64::MAX, None).unwrap(),
            Some(5)
        );

        // Empty query and invalid regex safely return empty.
        assert!(
            search_file_streaming(&p, "", plain, 0, 10)
                .unwrap()
                .is_empty()
        );
        assert!(
            search_file_streaming(&p, "[unclosed", rx, 0, 10)
                .unwrap()
                .is_empty()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_window_exact_trims_incomplete_utf8_tail_and_splices_losslessly() {
        let dir = std::env::temp_dir().join(format!("filepad_splice_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("utf8.txt");
        fs::write(&p, "hello café world").unwrap();

        let win = read_text_window_exact(&p, 0, 10).unwrap();
        assert_eq!(win.offset, 0);
        assert_eq!(win.text, "hello caf");
        assert_eq!(win.raw_byte_len, 9);
        assert_eq!(win.total_file_bytes, 17);

        let new_len = splice_file_range(
            &p,
            &p,
            win.offset,
            win.raw_byte_len as u64,
            b"hi there, caf",
        )
        .unwrap();
        let updated = fs::read_to_string(&p).unwrap();
        assert_eq!(updated, "hi there, café world");
        assert_eq!(new_len, updated.len() as u64);

        let dest = dir.join("copy.txt");
        let copy_len = splice_file_range(&p, &dest, 0, 10, b"X").unwrap();
        let copied = fs::read_to_string(&dest).unwrap();
        assert_eq!(copied, "Xcafé world");
        assert_eq!(copy_len, copied.len() as u64);

        assert!(splice_file_range(&p, &p, 0, 9999, b"bad").is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "hi there, café world");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_encoding_binary_reads_aligned_windows_splices_encoding_and_tails() {
        let dir = std::env::temp_dir().join(format!("filepad_enc_tail_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Binary detection
        let bin_path = dir.join("blob.bin");
        fs::write(&bin_path, [0x00, 0x01, 0x02, 0x03]).unwrap();
        assert_eq!(
            detect_large_file_encoding_and_binary(&bin_path).unwrap(),
            (Encoding::Utf8, true)
        );

        // UTF-16 LE detection + decoded window + mid-file encoding splice (no duplicate BOM!)
        let u16_path = dir.join("utf16.txt");
        let u16_bytes = Encoding::encode("line1\nline2\nline3\n", Encoding::Utf16Le);
        fs::write(&u16_path, &u16_bytes).unwrap();
        assert_eq!(
            detect_large_file_encoding_and_binary(&u16_path).unwrap(),
            (Encoding::Utf16Le, false)
        );
        let w0 = read_text_window_aligned(&u16_path, 0, 16, Encoding::Utf16Le).unwrap();
        assert_eq!(w0.text, "line1\n");
        let w1 = read_text_window_aligned(
            &u16_path,
            w0.offset + w0.raw_byte_len as u64,
            16,
            Encoding::Utf16Le,
        )
        .unwrap();
        assert_eq!(w1.text, "line2\n");

        // Splice mid-file UTF-16LE window without adding a BOM
        splice_file_range_with_encoding(
            &u16_path,
            &u16_path,
            w1.offset,
            w1.raw_byte_len as u64,
            "LINE_TWO\n",
            Encoding::Utf16Le,
            None,
        )
        .unwrap();
        let final_u16 = fs::read(&u16_path).unwrap();
        assert_eq!(
            Encoding::decode(&final_u16, Encoding::Utf16Le).0,
            "line1\nLINE_TWO\nline3\n"
        );

        // Cancellation on splice leaves file intact
        let cancel = AtomicBool::new(true);
        assert!(
            splice_file_range_with_encoding(
                &u16_path,
                &u16_path,
                0,
                2,
                "X",
                Encoding::Utf16Le,
                Some(&cancel),
            )
            .is_err()
        );

        // Line-aligned stepping reproduces entire UTF-8 file with zero dropped bytes
        let lines_path = dir.join("lines.txt");
        let all_text = "alpha\nbeta\ngamma\ndelta\nepsilon\n";
        fs::write(&lines_path, all_text).unwrap();
        let mut cursor = 0u64;
        let mut reconstructed = String::new();
        while cursor < all_text.len() as u64 {
            let win = read_text_window_aligned(&lines_path, cursor, 13, Encoding::Utf8).unwrap();
            assert!(!win.text.is_empty());
            assert!(win.text.ends_with('\n'));
            reconstructed.push_str(&win.text);
            cursor = win.offset + win.raw_byte_len as u64;
        }
        assert_eq!(reconstructed, all_text);

        // Incremental tail delta + log truncation detection
        let tail_path = dir.join("app.log");
        fs::write(&tail_path, "first\n").unwrap();
        let d1 = read_tail_delta(&tail_path, 0, 1024).unwrap();
        assert_eq!(d1.text, "first\n");
        assert_eq!(d1.new_offset, 6);
        assert!(!d1.truncated);

        // Append more bytes
        let mut f = OpenOptions::new().append(true).open(&tail_path).unwrap();
        f.write_all(b"second\n").unwrap();
        drop(f);
        let d2 = read_tail_delta(&tail_path, d1.new_offset, 1024).unwrap();
        assert_eq!(d2.text, "second\n");
        assert_eq!(d2.new_offset, 13);
        assert!(!d2.truncated);

        // Truncate/rotate file
        fs::write(&tail_path, "new\n").unwrap();
        let d3 = read_tail_delta(&tail_path, d2.new_offset, 1024).unwrap();
        assert!(d3.truncated);
        assert_eq!(d3.text, "new\n");
        assert_eq!(d3.new_offset, 4);

        let _ = fs::remove_dir_all(&dir);
    }
}
