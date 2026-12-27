use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::formats::search::{SearchOptions, find_matches_ex};

/// Files larger than this threshold open in disk-window streaming mode.
pub const LARGE_FILE_STREAM_THRESHOLD: u64 = 16 * 1024 * 1024;

/// Default byte window loaded for streaming text viewing (256 KB).
pub const STREAM_TEXT_WINDOW_BYTES: usize = 256 * 1024;

const SEARCH_CHUNK_BYTES: usize = 512 * 1024;
const SPLICE_BUF_BYTES: usize = 1024 * 1024;
const MAX_SEARCH_OVERLAP_BYTES: usize = 64 * 1024;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", "build"];

/// A UTF-8 aligned text window read from disk along with its exact raw byte span.
#[derive(Debug, Clone)]
pub struct TextWindow {
    pub text: String,
    pub offset: u64,
    pub raw_byte_len: usize,
    pub total_file_bytes: u64,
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

/// Read a UTF-8 boundary-aligned text window starting near `offset`, tracking the exact
/// raw byte span `[offset .. offset + raw_byte_len]` on disk so edits can be spliced back safely.
pub fn read_text_window_exact(
    path: &Path,
    offset: u64,
    max_bytes: usize,
) -> io::Result<TextWindow> {
    let file = File::open(path)?;
    let total_len = file.metadata()?.len();
    drop(file);

    let clamped = offset.min(total_len);
    let bytes = read_file_range(path, clamped, max_bytes)?;
    let mut skip = 0usize;
    if clamped > 0 {
        while skip < 3 && skip < bytes.len() && (bytes[skip] & 0xC0) == 0x80 {
            skip += 1;
        }
    }
    let hit_eof = clamped.saturating_add(bytes.len() as u64) >= total_len;
    let body = &bytes[skip..];
    let valid_end = if hit_eof {
        body.len()
    } else {
        trim_incomplete_utf8_tail(body)
    };
    let slice = &body[..valid_end];
    let actual_start = clamped + skip as u64;
    let text = String::from_utf8_lossy(slice).into_owned();
    Ok(TextWindow {
        text,
        offset: actual_start,
        raw_byte_len: slice.len(),
        total_file_bytes: total_len,
    })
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
    let mut source = File::open(source_path)?;
    let total_len = source.metadata()?.len();
    let end_offset = offset.checked_add(original_len).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "Window byte range overflow")
    })?;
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
        if offset > 0 {
            let mut prefix = Read::by_ref(&mut source).take(offset);
            io::copy(&mut prefix, &mut writer)?;
        }
        writer.write_all(replacement)?;
        if end_offset < total_len {
            source.seek(SeekFrom::Start(end_offset))?;
            io::copy(&mut source, &mut writer)?;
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

/// Search across an entire file on disk using overlapping 512 KB chunks so matches spanning
/// chunk boundaries are never missed. Returns `(byte_offset, preview_line)` pairs.
/// Returns an empty `Vec` for empty queries or invalid regular expressions.
pub fn search_file_streaming(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    max_hits: usize,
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
    )
}

/// Return the byte offset of the first match at or after `start_offset`, if any.
pub fn search_file_next(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
) -> io::Result<Option<u64>> {
    let hits = search_file_streaming(path, query, opts, start_offset, 1)?;
    Ok(hits.into_iter().next().map(|(offset, _)| offset))
}

fn search_file_streaming_chunked(
    path: &Path,
    query: &str,
    opts: SearchOptions,
    start_offset: u64,
    max_hits: usize,
    chunk_size: usize,
    overlap: usize,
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
        let to_read = (chunk_size as u64).min(total_len - pos) as usize;
        if to_read == 0 {
            break;
        }
        file.seek(SeekFrom::Start(pos))?;
        buf.clear();
        Read::by_ref(&mut file).take(to_read as u64).read_to_end(&mut buf)?;
        if buf.is_empty() {
            break;
        }

        // Align chunk start to a UTF-8 codepoint boundary when starting mid-file.
        let mut skip = 0usize;
        if pos > 0 {
            while skip < 3 && skip < buf.len() && (buf[skip] & 0xC0) == 0x80 {
                skip += 1;
            }
        }
        let actual_start = pos + skip as u64;
        let text = String::from_utf8_lossy(&buf[skip..]);

        for m in find_matches_ex(&text, query, opts) {
            let abs_offset = actual_start + m.byte_start as u64;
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
    fn streaming_search_finds_boundary_matches_and_regex() {
        let dir = std::env::temp_dir().join(format!("filepad_stream_search_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("big.log");
        // Place "BOUNDARY_TOKEN" right across offset 32 (chunk_size=32, overlap=20).
        let mut content = "a".repeat(26);
        content.push_str("BOUNDARY_TOKEN");
        content.push_str(&"b".repeat(20));
        content.push_str("item_42\n");
        fs::write(&p, &content).unwrap();

        let plain = SearchOptions::default();
        let hits = search_file_streaming_chunked(&p, "BOUNDARY_TOKEN", plain, 0, 10, 32, 20).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 26);

        let rx = SearchOptions {
            case_sensitive: true,
            whole_word: false,
            use_regex: true,
        };
        let next = search_file_next(&p, r"item_\d+", rx, 0).unwrap();
        assert_eq!(next, Some(60));

        // Empty query and invalid regex safely return empty.
        assert!(search_file_streaming(&p, "", plain, 0, 10).unwrap().is_empty());
        assert!(search_file_streaming(&p, "[unclosed", rx, 0, 10).unwrap().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn text_window_exact_trims_incomplete_utf8_tail_and_splices_losslessly() {
        let dir = std::env::temp_dir().join(format!("filepad_splice_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("utf8.txt");
        // "hello " (6) + "café" (5: c a f 0xC3 0xA9) + " world" (6) = 17 bytes.
        fs::write(&p, "hello café world").unwrap();

        // Reading 10 bytes stops right after 0xC3 (incomplete 'é'); tail must be trimmed to 9 bytes ("hello caf").
        let win = read_text_window_exact(&p, 0, 10).unwrap();
        assert_eq!(win.offset, 0);
        assert_eq!(win.text, "hello caf");
        assert_eq!(win.raw_byte_len, 9);
        assert_eq!(win.total_file_bytes, 17);

        // Splice a longer replacement into the middle window (replacing "hello caf" -> "hi there, caf").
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

        // Splice a shorter replacement into a new destination (Save As).
        let dest = dir.join("copy.txt");
        let copy_len = splice_file_range(&p, &dest, 0, 10, b"X").unwrap();
        let copied = fs::read_to_string(&dest).unwrap();
        assert_eq!(copied, "Xcafé world");
        assert_eq!(copy_len, copied.len() as u64);

        // Out-of-bounds range must return an error without touching the file.
        assert!(splice_file_range(&p, &p, 0, 9999, b"bad").is_err());
        assert_eq!(fs::read_to_string(&p).unwrap(), "hi there, café world");

        let _ = fs::remove_dir_all(&dir);
    }
}
