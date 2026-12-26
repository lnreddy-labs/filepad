use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Files larger than this threshold open in disk-window streaming mode.
pub const LARGE_FILE_STREAM_THRESHOLD: u64 = 16 * 1024 * 1024;

/// Default byte window loaded for streaming text viewing (256 KB).
pub const STREAM_TEXT_WINDOW_BYTES: usize = 256 * 1024;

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
}
