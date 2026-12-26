use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::formats::search::{SearchOptions, find_matches_ex};

/// Files larger than this threshold open in disk-window streaming mode.
pub const LARGE_FILE_STREAM_THRESHOLD: u64 = 16 * 1024 * 1024;

/// Default byte window loaded for streaming text viewing (256 KB).
pub const STREAM_TEXT_WINDOW_BYTES: usize = 256 * 1024;

const SEARCH_CHUNK_BYTES: usize = 512 * 1024;
const MAX_SEARCH_OVERLAP_BYTES: usize = 64 * 1024;
const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules", "dist", "build"];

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

/// Read a UTF-8 lossy text window starting near `offset`.
/// Returns `(decoded_text, actual_start_offset, total_file_len)`.
/// When `offset > 0`, skips up to 3 leading UTF-8 continuation bytes so text starts cleanly.
pub fn read_text_window(
    path: &Path,
    offset: u64,
    max_bytes: usize,
) -> io::Result<(String, u64, u64)> {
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
    let actual_start = clamped + skip as u64;
    let text = String::from_utf8_lossy(&bytes[skip..]).into_owned();
    Ok((text, actual_start, total_len))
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
    let overlap = query.len().max(4096).min(MAX_SEARCH_OVERLAP_BYTES);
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
        file.by_ref().take(to_read as u64).read_to_end(&mut buf)?;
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
}
