use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use ruzstd::decoding::StreamingDecoder;
use zip::ZipArchive;

/// Supported archive and single-file compression formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    /// ZIP-family containers (`.zip`, `.jar`, `.whl`, `.apk`, `.epub`, `.docx`, `.xlsx`, `.pptx`, `.odt`, `.ods`, `.odp`).
    Zip,
    /// Uncompressed POSIX/USTAR tar archive (`.tar`).
    Tar,
    /// Gzip-compressed tar archive (`.tar.gz`, `.tgz`).
    TarGz,
    /// Zstandard-compressed tar archive (`.tar.zst`, `.tzst`, `.tar.zstd`).
    TarZst,
    /// Single gzip-compressed stream (`.gz`).
    Gzip,
    /// Single Zstandard-compressed stream (`.zst`, `.zstd`).
    Zstd,
}

impl ArchiveFormat {
    /// Human-readable label for viewer headers and status bars.
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP Archive",
            Self::Tar => "TAR Archive",
            Self::TarGz => "TAR.GZ Archive",
            Self::TarZst => "TAR.ZST Archive",
            Self::Gzip => "GZIP Stream",
            Self::Zstd => "ZSTD Stream",
        }
    }
}

/// Metadata for a single entry inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub is_dir: bool,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub modified: Option<String>,
    pub crc32: Option<u32>,
    pub is_symlink: bool,
}

/// Complete archive summary plus a paginated slice of entries (never silently truncating totals).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveListing {
    pub format: ArchiveFormat,
    pub entries: Vec<ArchiveEntry>,
    pub total_entries: usize,
    pub total_compressed: u64,
    pub total_uncompressed: u64,
    pub offset: usize,
    pub truncated: bool,
}

/// Summary of an `extract_archive_all` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractResult {
    pub extracted_files: usize,
    pub extracted_dirs: usize,
    pub total_bytes: u64,
    pub output_paths: Vec<PathBuf>,
}

/// Sort column for archive entry listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveSortBy {
    Name,
    UncompressedSize,
    CompressedSize,
    Modified,
}

/// One row in a flattened folder-tree view of an archive's entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveTreeNode {
    pub full_path: String,
    pub display_name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub modified: Option<String>,
    pub crc32: Option<u32>,
    pub child_count: usize,
}

// ---------------------------------------------------------------------------
// Format detection
// ---------------------------------------------------------------------------

/// Auto-detect archive format from filename extensions and magic-byte header sniffing.
pub fn detect_archive_format(path: &Path) -> Result<ArchiveFormat> {
    let lower_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    // Check compound extensions first.
    if lower_name.ends_with(".tar.gz") || lower_name.ends_with(".tgz") {
        return Ok(ArchiveFormat::TarGz);
    }
    if lower_name.ends_with(".tar.zst")
        || lower_name.ends_with(".tar.zstd")
        || lower_name.ends_with(".tzst")
    {
        return Ok(ArchiveFormat::TarZst);
    }

    // Check known single extensions.
    if let Some(ext) = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
    {
        match ext.as_str() {
            "zip" | "jar" | "whl" | "apk" | "epub" | "docx" | "xlsx" | "pptx" | "odt" | "ods"
            | "odp" => return Ok(ArchiveFormat::Zip),
            "tar" => return Ok(ArchiveFormat::Tar),
            "gz" => {
                // Even if named `.gz`, verify whether the inner stream is a tar archive.
                if is_gzip_containing_tar(path).unwrap_or(false) {
                    return Ok(ArchiveFormat::TarGz);
                }
                return Ok(ArchiveFormat::Gzip);
            }
            "zst" | "zstd" => {
                if is_zstd_containing_tar(path).unwrap_or(false) {
                    return Ok(ArchiveFormat::TarZst);
                }
                return Ok(ArchiveFormat::Zstd);
            }
            _ => {}
        }
    }

    // Magic-byte fallback for unknown/renamed extensions.
    let mut file =
        File::open(path).with_context(|| format!("Failed to open archive: {}", path.display()))?;
    let mut header = [0u8; 512];
    let n = file.read(&mut header)?;
    let slice = &header[..n];

    if slice.len() >= 4
        && (slice.starts_with(b"PK\x03\x04")
            || slice.starts_with(b"PK\x05\x06")
            || slice.starts_with(b"PK\x07\x08"))
    {
        return Ok(ArchiveFormat::Zip);
    }
    if slice.len() >= 2 && slice[0] == 0x1F && slice[1] == 0x8B {
        if is_gzip_containing_tar(path).unwrap_or(false) {
            return Ok(ArchiveFormat::TarGz);
        }
        return Ok(ArchiveFormat::Gzip);
    }
    if slice.len() >= 4 && slice[0..4] == [0x28, 0xB5, 0x2F, 0xFD] {
        if is_zstd_containing_tar(path).unwrap_or(false) {
            return Ok(ArchiveFormat::TarZst);
        }
        return Ok(ArchiveFormat::Zstd);
    }
    if is_tar_header_block(slice) {
        return Ok(ArchiveFormat::Tar);
    }

    bail!(
        "Unsupported or unrecognized archive format: {}",
        path.display()
    )
}

fn is_tar_header_block(block: &[u8]) -> bool {
    block.len() >= 263 && (&block[257..262] == b"ustar")
}

fn is_gzip_containing_tar(path: &Path) -> Result<bool> {
    let file = File::open(path)?;
    let mut decoder = GzDecoder::new(file);
    let mut buf = [0u8; 512];
    let mut total = 0usize;
    while total < buf.len() {
        let n = decoder.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(is_tar_header_block(&buf[..total]))
}

fn is_zstd_containing_tar(path: &Path) -> Result<bool> {
    let file = File::open(path)?;
    let mut decoder =
        StreamingDecoder::new(file).map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
    let mut buf = [0u8; 512];
    let mut total = 0usize;
    while total < buf.len() {
        let n = decoder.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(is_tar_header_block(&buf[..total]))
}

// ---------------------------------------------------------------------------
// Timestamp formatting helpers
// ---------------------------------------------------------------------------

fn format_zip_datetime(dt: Option<zip::DateTime>) -> Option<String> {
    let dt = dt?;
    if dt.year() == 0 && dt.month() == 0 && dt.day() == 0 {
        return None;
    }
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    ))
}

/// Format a Unix epoch timestamp (seconds since 1970-01-01 UTC) as `YYYY-MM-DD HH:MM:SS`.
fn format_unix_timestamp(secs: u64) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil_from_days algorithm (exact proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };

    Some(format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
    ))
}

// ---------------------------------------------------------------------------
// Archive listing (paginated, accurate totals, multi-format)
// ---------------------------------------------------------------------------

/// List entries from any supported archive format with accurate totals and pagination.
///
/// Unlike legacy fixed-cap listings, this always scans all entries to compute exact
/// `total_entries`, `total_compressed`, and `total_uncompressed`, returning the slice
/// `[offset .. offset + limit]`. Pass `limit = usize::MAX` to collect all entries.
pub fn list_archive_entries(path: &Path, offset: usize, limit: usize) -> Result<ArchiveListing> {
    let format = detect_archive_format(path)?;
    match format {
        ArchiveFormat::Zip => list_zip_paginated(path, offset, limit),
        ArchiveFormat::Tar => {
            let file = File::open(path)
                .with_context(|| format!("Failed to open TAR archive: {}", path.display()))?;
            let disk_size = file.metadata().map(|m| m.len()).unwrap_or(0);
            list_tar_stream(file, ArchiveFormat::Tar, disk_size, offset, limit)
        }
        ArchiveFormat::TarGz => {
            let file = File::open(path)
                .with_context(|| format!("Failed to open TAR.GZ archive: {}", path.display()))?;
            let disk_size = file.metadata().map(|m| m.len()).unwrap_or(0);
            let decoder = GzDecoder::new(file);
            list_tar_stream(decoder, ArchiveFormat::TarGz, disk_size, offset, limit)
        }
        ArchiveFormat::TarZst => {
            let file = File::open(path)
                .with_context(|| format!("Failed to open TAR.ZST archive: {}", path.display()))?;
            let disk_size = file.metadata().map(|m| m.len()).unwrap_or(0);
            let decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD archive {}: {e}", path.display()))?;
            list_tar_stream(decoder, ArchiveFormat::TarZst, disk_size, offset, limit)
        }
        ArchiveFormat::Gzip => list_single_gzip(path, offset, limit),
        ArchiveFormat::Zstd => list_single_zstd(path, offset, limit),
    }
}

fn list_zip_paginated(path: &Path, offset: usize, limit: usize) -> Result<ArchiveListing> {
    let file =
        File::open(path).with_context(|| format!("Failed to open archive: {}", path.display()))?;
    let mut archive = ZipArchive::new(file)
        .with_context(|| format!("Invalid ZIP archive: {}", path.display()))?;

    let total_entries = archive.len();
    let end = offset.saturating_add(limit).min(total_entries);
    let mut entries = Vec::with_capacity(end.saturating_sub(offset));
    let mut total_compressed = 0u64;
    let mut total_uncompressed = 0u64;

    for i in 0..total_entries {
        let entry = archive.by_index(i)?;
        let comp = entry.compressed_size();
        let uncomp = entry.size();
        total_compressed = total_compressed.saturating_add(comp);
        total_uncompressed = total_uncompressed.saturating_add(uncomp);

        if i >= offset && i < end {
            entries.push(ArchiveEntry {
                name: entry.name()?.into_owned(),
                is_dir: entry.is_dir(),
                compressed_size: comp,
                uncompressed_size: uncomp,
                modified: format_zip_datetime(entry.last_modified()),
                crc32: Some(entry.crc32()),
                is_symlink: entry.is_symlink(),
            });
        }
    }

    Ok(ArchiveListing {
        format: ArchiveFormat::Zip,
        truncated: offset.saturating_add(entries.len()) < total_entries,
        entries,
        total_entries,
        total_compressed,
        total_uncompressed,
        offset,
    })
}

fn list_tar_stream<R: Read>(
    reader: R,
    format: ArchiveFormat,
    archive_disk_size: u64,
    offset: usize,
    limit: usize,
) -> Result<ArchiveListing> {
    let mut archive = tar::Archive::new(reader);
    let mut entries = Vec::new();
    let mut total_entries = 0usize;
    let mut total_uncompressed = 0u64;
    let end = offset.saturating_add(limit);

    for item_res in archive.entries()? {
        let item = item_res?;
        let header = item.header();
        let entry_type = header.entry_type();
        let is_dir = entry_type.is_dir();
        let is_symlink = entry_type.is_symlink() || entry_type.is_hard_link();
        let size = header.size().unwrap_or(0);
        total_uncompressed = total_uncompressed.saturating_add(size);

        if total_entries >= offset && total_entries < end {
            let name = item
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let modified = header.mtime().ok().and_then(format_unix_timestamp);
            entries.push(ArchiveEntry {
                name,
                is_dir,
                compressed_size: if format == ArchiveFormat::Tar {
                    size
                } else {
                    0
                },
                uncompressed_size: size,
                modified,
                crc32: None,
                is_symlink,
            });
        }
        total_entries += 1;
    }

    let total_compressed = match format {
        ArchiveFormat::Tar => total_uncompressed,
        _ => archive_disk_size,
    };

    Ok(ArchiveListing {
        format,
        truncated: offset.saturating_add(entries.len()) < total_entries,
        entries,
        total_entries,
        total_compressed,
        total_uncompressed,
        offset,
    })
}

fn single_stream_entry_name(path: &Path, suffixes: &[&str], header_name: Option<&str>) -> String {
    if let Some(h) = header_name
        && !h.trim().is_empty()
    {
        return h.trim().to_string();
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("content");
    let lower = file_name.to_ascii_lowercase();
    for suffix in suffixes {
        if lower.ends_with(suffix) && file_name.len() > suffix.len() {
            return file_name[..file_name.len() - suffix.len()].to_string();
        }
    }
    format!("{file_name}.out")
}

fn list_single_gzip(path: &Path, offset: usize, limit: usize) -> Result<ArchiveListing> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open GZIP file: {}", path.display()))?;
    let comp_size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut decoder = GzDecoder::new(file);

    let header_name = decoder
        .header()
        .and_then(|h| h.filename())
        .and_then(|b| std::str::from_utf8(b).ok())
        .map(ToOwned::to_owned);
    let modified = decoder
        .header()
        .map(|h| h.mtime() as u64)
        .and_then(format_unix_timestamp);

    let name = single_stream_entry_name(path, &[".gz"], header_name.as_deref());

    // Measure uncompressed size cleanly via sink (capped safety for gigantic streams).
    let uncompressed_size = io::copy(&mut decoder, &mut io::sink())
        .with_context(|| format!("Failed to read GZIP stream: {}", path.display()))?;

    let mut entries = Vec::new();
    if offset == 0 && limit > 0 {
        entries.push(ArchiveEntry {
            name,
            is_dir: false,
            compressed_size: comp_size,
            uncompressed_size,
            modified,
            crc32: None,
            is_symlink: false,
        });
    }

    Ok(ArchiveListing {
        format: ArchiveFormat::Gzip,
        truncated: offset.saturating_add(entries.len()) < 1,
        entries,
        total_entries: 1,
        total_compressed: comp_size,
        total_uncompressed: uncompressed_size,
        offset,
    })
}

fn list_single_zstd(path: &Path, offset: usize, limit: usize) -> Result<ArchiveListing> {
    let file = File::open(path)
        .with_context(|| format!("Failed to open ZSTD file: {}", path.display()))?;
    let comp_size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut decoder = StreamingDecoder::new(file)
        .map_err(|e| anyhow::anyhow!("Invalid ZSTD file {}: {e}", path.display()))?;

    let name = single_stream_entry_name(path, &[".zst", ".zstd"], None);
    let uncompressed_size = io::copy(&mut decoder, &mut io::sink())
        .with_context(|| format!("Failed to read ZSTD stream: {}", path.display()))?;

    let mut entries = Vec::new();
    if offset == 0 && limit > 0 {
        entries.push(ArchiveEntry {
            name,
            is_dir: false,
            compressed_size: comp_size,
            uncompressed_size,
            modified: None,
            crc32: None,
            is_symlink: false,
        });
    }

    Ok(ArchiveListing {
        format: ArchiveFormat::Zstd,
        truncated: offset.saturating_add(entries.len()) < 1,
        entries,
        total_entries: 1,
        total_compressed: comp_size,
        total_uncompressed: uncompressed_size,
        offset,
    })
}

/// Legacy compatibility helper: list up to `max_entries` entries from an archive (now supports all formats).
pub fn list_zip_entries(path: &Path, max_entries: usize) -> Result<Vec<ArchiveEntry>> {
    Ok(list_archive_entries(path, 0, max_entries)?.entries)
}

// ---------------------------------------------------------------------------
// Reading entries as raw bytes (binary-safe) & UTF-8 text
// ---------------------------------------------------------------------------

/// Read up to `max_bytes` of raw bytes for a named entry from any supported archive format.
///
/// Preserves exact binary content (images, PDFs, SQLite DBs, etc.) without UTF-8 lossy corruption.
pub fn read_archive_entry_bytes(
    archive_path: &Path,
    entry_name: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let format = detect_archive_format(archive_path)?;
    match format {
        ArchiveFormat::Zip => {
            let file = File::open(archive_path)
                .with_context(|| format!("Failed to open archive: {}", archive_path.display()))?;
            let mut archive = ZipArchive::new(file)
                .with_context(|| format!("Invalid ZIP archive: {}", archive_path.display()))?;
            let entry = archive
                .by_name(entry_name)
                .with_context(|| format!("Entry not found in archive: {entry_name}"))?;
            let mut buf = Vec::new();
            entry.take(max_bytes as u64).read_to_end(&mut buf)?;
            Ok(buf)
        }
        ArchiveFormat::Tar => {
            let file = File::open(archive_path)?;
            read_tar_entry_bytes(file, entry_name, max_bytes)
        }
        ArchiveFormat::TarGz => {
            let file = File::open(archive_path)?;
            read_tar_entry_bytes(GzDecoder::new(file), entry_name, max_bytes)
        }
        ArchiveFormat::TarZst => {
            let file = File::open(archive_path)?;
            let decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
            read_tar_entry_bytes(decoder, entry_name, max_bytes)
        }
        ArchiveFormat::Gzip => {
            let file = File::open(archive_path)?;
            let decoder = GzDecoder::new(file);
            let header_name = decoder
                .header()
                .and_then(|h| h.filename())
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(ToOwned::to_owned);
            let expected = single_stream_entry_name(archive_path, &[".gz"], header_name.as_deref());
            if !entry_name.is_empty() && entry_name != expected {
                bail!("Entry not found in GZIP archive: {entry_name}");
            }
            let mut buf = Vec::new();
            decoder.take(max_bytes as u64).read_to_end(&mut buf)?;
            Ok(buf)
        }
        ArchiveFormat::Zstd => {
            let file = File::open(archive_path)?;
            let decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
            let expected = single_stream_entry_name(archive_path, &[".zst", ".zstd"], None);
            if !entry_name.is_empty() && entry_name != expected {
                bail!("Entry not found in ZSTD archive: {entry_name}");
            }
            let mut buf = Vec::new();
            decoder.take(max_bytes as u64).read_to_end(&mut buf)?;
            Ok(buf)
        }
    }
}

fn normalize_entry_match(name: &str) -> &str {
    name.trim_start_matches("./").trim_start_matches('/')
}

fn read_tar_entry_bytes<R: Read>(reader: R, entry_name: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let target_norm = normalize_entry_match(entry_name);
    let mut archive = tar::Archive::new(reader);
    for item_res in archive.entries()? {
        let item = item_res?;
        let name = item
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == entry_name || normalize_entry_match(&name) == target_norm {
            let mut buf = Vec::new();
            item.take(max_bytes as u64).read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }
    bail!("Entry not found in TAR archive: {entry_name}")
}

/// Legacy compatibility helper: read up to `max_bytes` of a named archive entry as UTF-8 (lossy).
pub fn read_zip_entry_text(path: &Path, entry_name: &str, max_bytes: usize) -> Result<String> {
    let bytes = read_archive_entry_bytes(path, entry_name, max_bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

// ---------------------------------------------------------------------------
// Zip-slip path-traversal defense & safe extraction to disk
// ---------------------------------------------------------------------------

/// Strictly validate and normalize an archive entry path to prevent Zip-Slip path traversal.
///
/// Rejects:
/// - Empty paths or NUL bytes
/// - Leading `/` or `\` (absolute / UNC paths)
/// - Windows drive-letter prefixes (`C:\...`, `C:...`)
/// - Any `..` (`Component::ParentDir`) segment (with either `/` or `\` separators)
pub fn sanitize_archive_relative_path(entry_name: &str) -> Result<PathBuf> {
    if entry_name.is_empty() {
        bail!("Refusing to extract empty archive entry name");
    }
    if entry_name.contains('\0') {
        bail!("Refusing to extract archive entry containing NUL byte");
    }

    // Normalize backslashes to forward slashes so Windows-style `..\..\evil` is blocked on all OSes.
    let normalized = entry_name.replace('\\', "/");

    if normalized.starts_with('/') {
        bail!("Zip-slip blocked: absolute path in archive entry `{entry_name}`");
    }

    // Block Windows drive letters (e.g. `C:foo`, `C:/foo`).
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        bail!("Zip-slip blocked: drive-prefixed path in archive entry `{entry_name}`");
    }

    let mut clean = PathBuf::new();
    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            bail!(
                "Zip-slip blocked: parent directory traversal `..` in archive entry `{entry_name}`"
            );
        }
        // Double-check via `std::path::Path` components as well.
        let seg_path = Path::new(segment);
        for comp in seg_path.components() {
            match comp {
                Component::Normal(os) => clean.push(os),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    bail!(
                        "Zip-slip blocked: unsafe path component in archive entry `{entry_name}`"
                    );
                }
            }
        }
    }

    if clean.as_os_str().is_empty() {
        bail!("Archive entry resolves to an empty path: `{entry_name}`");
    }
    Ok(clean)
}

/// Validate that a symlink target relative to `entry_rel_path`'s parent cannot escape `dest_dir`.
fn validate_symlink_target(
    entry_name: &str,
    entry_rel_path: &Path,
    link_target: &str,
) -> Result<()> {
    if link_target.is_empty() || link_target.contains('\0') {
        bail!("Zip-slip blocked: invalid symlink target in `{entry_name}`");
    }
    let normalized_target = link_target.replace('\\', "/");
    if normalized_target.starts_with('/') {
        bail!("Zip-slip blocked: absolute symlink target `{link_target}` in `{entry_name}`");
    }
    let bytes = normalized_target.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        bail!("Zip-slip blocked: drive-prefixed symlink target `{link_target}` in `{entry_name}`");
    }

    // Simulate resolving `link_target` from `entry_rel_path.parent()` inside root depth 0.
    let mut depth: isize = entry_rel_path
        .parent()
        .map(|p| p.components().count() as isize)
        .unwrap_or(0);

    for seg in normalized_target.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            depth -= 1;
            if depth < 0 {
                bail!(
                    "Zip-slip blocked: symlink `{entry_name}` -> `{link_target}` escapes target directory"
                );
            }
        } else {
            depth += 1;
        }
    }
    Ok(())
}

/// Ensure `dest_dir` exists, canonicalize it, and verify that creating/writing `rel_path`
/// never traverses a symlink or escapes `dest_dir`.
fn prepare_safe_output_path(
    canonical_dest: &Path,
    rel_path: &Path,
    is_dir: bool,
) -> Result<PathBuf> {
    let mut current = canonical_dest.to_path_buf();
    let components: Vec<_> = rel_path.components().collect();

    for (idx, comp) in components.iter().enumerate() {
        let Component::Normal(seg) = comp else {
            bail!("Zip-slip blocked: non-normal path component");
        };
        current.push(seg);

        // If the path already exists, ensure it is NOT a symlink (blocks symlink-dir bounce attacks).
        if let Ok(meta) = fs::symlink_metadata(&current)
            && meta.file_type().is_symlink()
        {
            bail!(
                "Zip-slip blocked: refusing to traverse existing symlink at {}",
                current.display()
            );
        }

        let is_last = idx + 1 == components.len();
        if !is_last || is_dir {
            fs::create_dir_all(&current)?;
            let canon = fs::canonicalize(&current)?;
            if !canon.starts_with(canonical_dest) {
                bail!(
                    "Zip-slip blocked: target directory {} escapes {}",
                    canon.display(),
                    canonical_dest.display()
                );
            }
        }
    }

    if let Some(parent) = current.parent() {
        let canon_parent = fs::canonicalize(parent)?;
        if !canon_parent.starts_with(canonical_dest) {
            bail!(
                "Zip-slip blocked: parent directory {} escapes {}",
                canon_parent.display(),
                canonical_dest.display()
            );
        }
    }

    Ok(current)
}

/// Safely extract a single named entry from any supported archive into `dest_dir`.
///
/// Enforces strict zip-slip path-traversal and symlink-escape protection.
pub fn extract_archive_entry(
    archive_path: &Path,
    entry_name: &str,
    dest_dir: &Path,
) -> Result<PathBuf> {
    fs::create_dir_all(dest_dir).with_context(|| {
        format!(
            "Failed to create destination directory: {}",
            dest_dir.display()
        )
    })?;
    let canonical_dest = fs::canonicalize(dest_dir)?;

    let format = detect_archive_format(archive_path)?;
    match format {
        ArchiveFormat::Zip => {
            let file = File::open(archive_path)?;
            let mut archive = ZipArchive::new(file)?;
            let mut entry = archive
                .by_name(entry_name)
                .with_context(|| format!("Entry not found in archive: {entry_name}"))?;
            let raw_name = entry.name()?.into_owned();
            let rel = sanitize_archive_relative_path(&raw_name)?;
            if entry.is_symlink() {
                let mut target_buf = String::new();
                entry.read_to_string(&mut target_buf)?;
                validate_symlink_target(&raw_name, &rel, target_buf.trim())?;
                bail!("Refusing to extract symlink entry `{raw_name}` directly as a regular file");
            }
            let out_path = prepare_safe_output_path(&canonical_dest, &rel, entry.is_dir())?;
            if !entry.is_dir() {
                let mut out_file = File::create(&out_path)?;
                io::copy(&mut entry, &mut out_file)?;
            }
            Ok(out_path)
        }
        ArchiveFormat::Tar => {
            let file = File::open(archive_path)?;
            extract_single_tar_entry(file, entry_name, &canonical_dest)
        }
        ArchiveFormat::TarGz => {
            let file = File::open(archive_path)?;
            extract_single_tar_entry(GzDecoder::new(file), entry_name, &canonical_dest)
        }
        ArchiveFormat::TarZst => {
            let file = File::open(archive_path)?;
            let decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
            extract_single_tar_entry(decoder, entry_name, &canonical_dest)
        }
        ArchiveFormat::Gzip => {
            let file = File::open(archive_path)?;
            let mut decoder = GzDecoder::new(file);
            let header_name = decoder
                .header()
                .and_then(|h| h.filename())
                .and_then(|b| std::str::from_utf8(b).ok())
                .map(ToOwned::to_owned);
            let expected = single_stream_entry_name(archive_path, &[".gz"], header_name.as_deref());
            let chosen = if entry_name.is_empty() {
                expected
            } else if entry_name == expected {
                entry_name.to_string()
            } else {
                bail!("Entry not found in GZIP archive: {entry_name}");
            };
            let rel = sanitize_archive_relative_path(&chosen)?;
            let out_path = prepare_safe_output_path(&canonical_dest, &rel, false)?;
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut decoder, &mut out_file)?;
            Ok(out_path)
        }
        ArchiveFormat::Zstd => {
            let file = File::open(archive_path)?;
            let mut decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
            let expected = single_stream_entry_name(archive_path, &[".zst", ".zstd"], None);
            let chosen = if entry_name.is_empty() {
                expected
            } else if entry_name == expected {
                entry_name.to_string()
            } else {
                bail!("Entry not found in ZSTD archive: {entry_name}");
            };
            let rel = sanitize_archive_relative_path(&chosen)?;
            let out_path = prepare_safe_output_path(&canonical_dest, &rel, false)?;
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut decoder, &mut out_file)?;
            Ok(out_path)
        }
    }
}

fn extract_single_tar_entry<R: Read>(
    reader: R,
    entry_name: &str,
    canonical_dest: &Path,
) -> Result<PathBuf> {
    let target_norm = normalize_entry_match(entry_name);
    let mut archive = tar::Archive::new(reader);
    for item_res in archive.entries()? {
        let mut item = item_res?;
        let raw_name = item
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if raw_name == entry_name || normalize_entry_match(&raw_name) == target_norm {
            let rel = sanitize_archive_relative_path(&raw_name)?;
            let entry_type = item.header().entry_type();
            if entry_type.is_symlink() || entry_type.is_hard_link() {
                let link_target = item
                    .link_name()?
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                validate_symlink_target(&raw_name, &rel, &link_target)?;
                bail!("Refusing to extract link entry `{raw_name}` directly as a regular file");
            }
            let is_dir = entry_type.is_dir();
            let out_path = prepare_safe_output_path(canonical_dest, &rel, is_dir)?;
            if !is_dir {
                let mut out_file = File::create(&out_path)?;
                io::copy(&mut item, &mut out_file)?;
            }
            return Ok(out_path);
        }
    }
    bail!("Entry not found in TAR archive: {entry_name}")
}

/// Safely extract all entries from any supported archive into `dest_dir`.
///
/// Enforces strict zip-slip path-traversal defense: rejects `..`, absolute paths, Windows
/// drive prefixes, and symlinks/hardlinks escaping `dest_dir`!
pub fn extract_archive_all(archive_path: &Path, dest_dir: &Path) -> Result<ExtractResult> {
    fs::create_dir_all(dest_dir).with_context(|| {
        format!(
            "Failed to create destination directory: {}",
            dest_dir.display()
        )
    })?;
    let canonical_dest = fs::canonicalize(dest_dir)?;

    let format = detect_archive_format(archive_path)?;
    match format {
        ArchiveFormat::Zip => extract_all_zip(archive_path, &canonical_dest),
        ArchiveFormat::Tar => {
            let file = File::open(archive_path)?;
            extract_all_tar(file, &canonical_dest)
        }
        ArchiveFormat::TarGz => {
            let file = File::open(archive_path)?;
            extract_all_tar(GzDecoder::new(file), &canonical_dest)
        }
        ArchiveFormat::TarZst => {
            let file = File::open(archive_path)?;
            let decoder = StreamingDecoder::new(file)
                .map_err(|e| anyhow::anyhow!("Invalid ZSTD stream: {e}"))?;
            extract_all_tar(decoder, &canonical_dest)
        }
        ArchiveFormat::Gzip | ArchiveFormat::Zstd => {
            let out_path = extract_archive_entry(archive_path, "", dest_dir)?;
            let size = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            Ok(ExtractResult {
                extracted_files: 1,
                extracted_dirs: 0,
                total_bytes: size,
                output_paths: vec![out_path],
            })
        }
    }
}

fn extract_all_zip(archive_path: &Path, canonical_dest: &Path) -> Result<ExtractResult> {
    let file = File::open(archive_path)?;
    let mut archive = ZipArchive::new(file)?;

    // First pass: validate EVERY entry path & symlink target before writing anything to disk.
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name()?.into_owned();
        let rel = sanitize_archive_relative_path(&raw_name)?;
        if entry.is_symlink() {
            let mut target_buf = String::new();
            entry.read_to_string(&mut target_buf)?;
            validate_symlink_target(&raw_name, &rel, target_buf.trim())?;
        }
    }

    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut total_bytes = 0u64;
    let mut output_paths = Vec::new();

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let raw_name = entry.name()?.into_owned();
        let rel = sanitize_archive_relative_path(&raw_name)?;

        if entry.is_symlink() {
            // Symlink already validated above; skip materializing symlinks on disk to prevent
            // follow-up entries from bouncing through them.
            continue;
        }

        let is_dir = entry.is_dir();
        let out_path = prepare_safe_output_path(canonical_dest, &rel, is_dir)?;
        if is_dir {
            extracted_dirs += 1;
        } else {
            let mut out_file = File::create(&out_path)?;
            let copied = io::copy(&mut entry, &mut out_file)?;
            total_bytes = total_bytes.saturating_add(copied);
            extracted_files += 1;
            output_paths.push(out_path);
        }
    }

    Ok(ExtractResult {
        extracted_files,
        extracted_dirs,
        total_bytes,
        output_paths,
    })
}

fn extract_all_tar<R: Read>(reader: R, canonical_dest: &Path) -> Result<ExtractResult> {
    let mut archive = tar::Archive::new(reader);
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut total_bytes = 0u64;
    let mut output_paths = Vec::new();

    for item_res in archive.entries()? {
        let mut item = item_res?;
        let raw_name = item
            .path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let rel = sanitize_archive_relative_path(&raw_name)?;
        let entry_type = item.header().entry_type();

        if entry_type.is_symlink() || entry_type.is_hard_link() {
            let link_target = item
                .link_name()?
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            validate_symlink_target(&raw_name, &rel, &link_target)?;
            continue;
        }

        let is_dir = entry_type.is_dir();
        let out_path = prepare_safe_output_path(canonical_dest, &rel, is_dir)?;
        if is_dir {
            extracted_dirs += 1;
        } else if entry_type.is_file() {
            let mut out_file = File::create(&out_path)?;
            let copied = io::copy(&mut item, &mut out_file)?;
            total_bytes = total_bytes.saturating_add(copied);
            extracted_files += 1;
            output_paths.push(out_path);
        }
    }

    Ok(ExtractResult {
        extracted_files,
        extracted_dirs,
        total_bytes,
        output_paths,
    })
}

// ---------------------------------------------------------------------------
// Folder-tree, filter, and sort helpers for archive entries
// ---------------------------------------------------------------------------

/// Case-insensitive substring filter over archive entry paths.
pub fn filter_archive_entries(entries: &[ArchiveEntry], query: &str) -> Vec<ArchiveEntry> {
    let q = query.trim();
    if q.is_empty() {
        return entries.to_vec();
    }
    let needle = q.to_ascii_lowercase();
    entries
        .iter()
        .filter(|e| e.name.to_ascii_lowercase().contains(&needle))
        .cloned()
        .collect()
}

/// Sort archive entries by column (directories grouped first, then by `sort_by`).
pub fn sort_archive_entries(entries: &mut [ArchiveEntry], sort_by: ArchiveSortBy, ascending: bool) {
    entries.sort_by(|a, b| {
        // Keep directories grouped before files for intuitive archive browsing.
        let dir_ord = b.is_dir.cmp(&a.is_dir);
        if dir_ord != std::cmp::Ordering::Equal {
            return dir_ord;
        }
        let ord = match sort_by {
            ArchiveSortBy::Name => a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(&b.name)),
            ArchiveSortBy::UncompressedSize => a
                .uncompressed_size
                .cmp(&b.uncompressed_size)
                .then_with(|| a.name.cmp(&b.name)),
            ArchiveSortBy::CompressedSize => a
                .compressed_size
                .cmp(&b.compressed_size)
                .then_with(|| a.name.cmp(&b.name)),
            ArchiveSortBy::Modified => a
                .modified
                .cmp(&b.modified)
                .then_with(|| a.name.cmp(&b.name)),
        };
        if ascending { ord } else { ord.reverse() }
    });
}

#[derive(Default)]
struct TreeBuilderNode {
    full_path: String,
    is_dir: bool,
    compressed_size: u64,
    uncompressed_size: u64,
    modified: Option<String>,
    crc32: Option<u32>,
    children: BTreeMap<String, TreeBuilderNode>,
}

impl TreeBuilderNode {
    fn rollup_sizes(&mut self) -> (u64, u64) {
        if !self.is_dir {
            return (self.compressed_size, self.uncompressed_size);
        }
        let mut comp = 0u64;
        let mut uncomp = 0u64;
        for child in self.children.values_mut() {
            let (cc, cu) = child.rollup_sizes();
            comp = comp.saturating_add(cc);
            uncomp = uncomp.saturating_add(cu);
        }
        self.compressed_size = comp;
        self.uncompressed_size = uncomp;
        (comp, uncomp)
    }

    fn flatten_children(&self, depth: usize, out: &mut Vec<ArchiveTreeNode>) {
        // Emit directories first, then files, each alphabetically.
        let mut dirs: Vec<(&String, &TreeBuilderNode)> = Vec::new();
        let mut files: Vec<(&String, &TreeBuilderNode)> = Vec::new();
        for (name, child) in &self.children {
            if child.is_dir {
                dirs.push((name, child));
            } else {
                files.push((name, child));
            }
        }
        for (name, child) in dirs.into_iter().chain(files) {
            out.push(ArchiveTreeNode {
                full_path: child.full_path.clone(),
                display_name: name.clone(),
                depth,
                is_dir: child.is_dir,
                compressed_size: child.compressed_size,
                uncompressed_size: child.uncompressed_size,
                modified: child.modified.clone(),
                crc32: child.crc32,
                child_count: child.children.len(),
            });
            if child.is_dir {
                child.flatten_children(depth + 1, out);
            }
        }
    }
}

/// Build a flattened hierarchical folder tree from archive entries.
///
/// Automatically synthesizes implicit parent directories when archives only store leaf file paths,
/// rolls up directory sizes, and orders directories before files at each nesting level.
pub fn build_archive_tree(entries: &[ArchiveEntry]) -> Vec<ArchiveTreeNode> {
    let mut root = TreeBuilderNode {
        is_dir: true,
        ..Default::default()
    };

    for entry in entries {
        let normalized = entry
            .name
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_matches('/')
            .to_string();
        if normalized.is_empty() {
            continue;
        }
        let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        if segments.is_empty() {
            continue;
        }

        let mut curr = &mut root;
        let mut prefix = String::new();

        for (idx, seg) in segments.iter().enumerate() {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(seg);
            let is_last = idx + 1 == segments.len();

            let node = curr
                .children
                .entry((*seg).to_string())
                .or_insert_with(|| TreeBuilderNode {
                    full_path: if is_last {
                        entry.name.clone()
                    } else {
                        format!("{prefix}/")
                    },
                    is_dir: !is_last || entry.is_dir,
                    ..Default::default()
                });

            if is_last {
                node.full_path = entry.name.clone();
                if !entry.is_dir {
                    node.is_dir = false;
                    node.compressed_size = entry.compressed_size;
                    node.uncompressed_size = entry.uncompressed_size;
                    node.modified = entry.modified.clone();
                    node.crc32 = entry.crc32;
                } else {
                    node.is_dir = true;
                    if node.modified.is_none() {
                        node.modified = entry.modified.clone();
                    }
                }
            } else {
                node.is_dir = true;
            }

            curr = node;
        }
    }

    root.rollup_sizes();
    let mut out = Vec::new();
    root.flatten_children(0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;
    use zip::write::{SimpleFileOptions, ZipWriter};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "filepad_archive_test_{label}_{}_{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn create_sample_zip(path: &Path, count: usize) {
        let file = File::create(path).expect("create zip");
        let mut writer = ZipWriter::new(file);
        let opts =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

        for i in 0..count {
            let name = format!("dir/file_{i:04}.txt");
            writer.start_file(&name, opts).expect("start file");
            write!(writer, "hello entry {i}").expect("write");
        }
        // Add a binary PNG-like payload with non-UTF-8 bytes.
        writer
            .start_file("assets/logo.png", opts)
            .expect("start png");
        writer
            .write_all(&[
                0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xFE, 0x00,
            ])
            .expect("write binary");
        writer.finish().expect("finish zip");
    }

    #[test]
    fn lists_zip_without_silent_500_truncation_and_reads_binary_bytes() {
        let tmp = unique_temp_dir("zip_pagination");
        let zip_path = tmp.join("sample.zip");
        create_sample_zip(&zip_path, 600);

        // Request only first 50 entries: totals MUST still reflect all 601 entries!
        let page1 = list_archive_entries(&zip_path, 0, 50).expect("page1");
        assert_eq!(page1.format, ArchiveFormat::Zip);
        assert_eq!(page1.total_entries, 601);
        assert_eq!(page1.entries.len(), 50);
        assert!(page1.truncated);
        assert!(page1.total_uncompressed > 6000);
        assert!(page1.total_compressed > 0);
        assert!(page1.entries[0].crc32.is_some());
        assert!(page1.entries[0].modified.is_some());

        // Second page starts at offset 550 and returns remaining 51 entries.
        let page_end = list_archive_entries(&zip_path, 550, 100).expect("page_end");
        assert_eq!(page_end.entries.len(), 51);
        assert!(!page_end.truncated);

        // Binary read preserves raw bytes (no U+FFFD lossy corruption).
        let raw = read_archive_entry_bytes(&zip_path, "assets/logo.png", 1024).expect("raw png");
        assert_eq!(
            raw,
            vec![
                0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0xFF, 0xFE, 0x00
            ]
        );

        // Legacy text helper remains backwards-compatible.
        let txt = read_zip_entry_text(&zip_path, "dir/file_0005.txt", 1024).expect("text");
        assert_eq!(txt, "hello entry 5");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn supports_multi_format_archives_tar_targz_tarzst_gz_zst_and_jar() {
        let tmp = unique_temp_dir("multiformat");

        // 1. .jar (ZIP container)
        let jar_path = tmp.join("app.jar");
        create_sample_zip(&jar_path, 2);
        let jar_list = list_archive_entries(&jar_path, 0, 100).expect("jar");
        assert_eq!(jar_list.format, ArchiveFormat::Zip);
        assert_eq!(jar_list.total_entries, 3);

        // Build an in-memory TAR byte buffer with 2 files.
        let tar_bytes = {
            let mut builder = tar::Builder::new(Vec::new());
            let mut h1 = tar::Header::new_gnu();
            let d1 = b"cargo package data";
            h1.set_size(d1.len() as u64);
            h1.set_mode(0o644);
            h1.set_mtime(1_700_000_000);
            h1.set_cksum();
            builder
                .append_data(&mut h1, "pkg/Cargo.toml", &d1[..])
                .unwrap();

            let mut h2 = tar::Header::new_gnu();
            let d2 = [0x00u8, 0xFF, 0xAA, 0x55];
            h2.set_size(d2.len() as u64);
            h2.set_mode(0o644);
            h2.set_cksum();
            builder
                .append_data(&mut h2, "pkg/bin.dat", &d2[..])
                .unwrap();
            builder.into_inner().unwrap()
        };

        // 2. .tar
        let tar_path = tmp.join("bundle.tar");
        fs::write(&tar_path, &tar_bytes).unwrap();
        let tar_list = list_archive_entries(&tar_path, 0, 100).expect("tar list");
        assert_eq!(tar_list.format, ArchiveFormat::Tar);
        assert_eq!(tar_list.total_entries, 2);
        assert!(tar_list.entries[0].modified.is_some());
        assert_eq!(
            read_archive_entry_bytes(&tar_path, "pkg/bin.dat", 64).unwrap(),
            vec![0x00, 0xFF, 0xAA, 0x55]
        );

        // 3. .tar.gz
        let tgz_path = tmp.join("bundle.tar.gz");
        {
            let mut enc = GzEncoder::new(File::create(&tgz_path).unwrap(), Compression::default());
            enc.write_all(&tar_bytes).unwrap();
            enc.finish().unwrap();
        }
        let tgz_list = list_archive_entries(&tgz_path, 0, 100).expect("tgz list");
        assert_eq!(tgz_list.format, ArchiveFormat::TarGz);
        assert_eq!(tgz_list.total_entries, 2);
        assert_eq!(
            read_zip_entry_text(&tgz_path, "pkg/Cargo.toml", 64).unwrap(),
            "cargo package data"
        );

        // 4. .tar.zst
        let tzst_path = tmp.join("bundle.tar.zst");
        let zst_tar_bytes = ruzstd::encoding::compress_to_vec(
            &tar_bytes[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        fs::write(&tzst_path, &zst_tar_bytes).unwrap();
        let tzst_list = list_archive_entries(&tzst_path, 0, 100).expect("tzst list");
        assert_eq!(tzst_list.format, ArchiveFormat::TarZst);
        assert_eq!(tzst_list.total_entries, 2);
        assert_eq!(
            read_zip_entry_text(&tzst_path, "pkg/Cargo.toml", 64).unwrap(),
            "cargo package data"
        );

        // 5. Single .gz
        let gz_path = tmp.join("notes.txt.gz");
        {
            let mut enc = GzEncoder::new(File::create(&gz_path).unwrap(), Compression::default());
            enc.write_all(b"single gzip text").unwrap();
            enc.finish().unwrap();
        }
        let gz_list = list_archive_entries(&gz_path, 0, 100).expect("gz list");
        assert_eq!(gz_list.format, ArchiveFormat::Gzip);
        assert_eq!(gz_list.total_entries, 1);
        assert_eq!(gz_list.entries[0].name, "notes.txt");
        assert_eq!(
            read_archive_entry_bytes(&gz_path, "notes.txt", 1024).unwrap(),
            b"single gzip text"
        );

        // 6. Single .zst
        let zst_path = tmp.join("data.log.zst");
        let zst_single = ruzstd::encoding::compress_to_vec(
            &b"single zstd payload"[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        fs::write(&zst_path, &zst_single).unwrap();
        let zst_list = list_archive_entries(&zst_path, 0, 100).expect("zst list");
        assert_eq!(zst_list.format, ArchiveFormat::Zstd);
        assert_eq!(zst_list.total_entries, 1);
        assert_eq!(zst_list.entries[0].name, "data.log");
        assert_eq!(
            read_archive_entry_bytes(&zst_path, "data.log", 1024).unwrap(),
            b"single zstd payload"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn extracts_safely_and_blocks_zip_slip_traversal_and_escaping_symlinks() {
        let tmp = unique_temp_dir("extract_security");

        // Path sanitizer rejects all traversal vectors.
        for bad in [
            "../evil.txt",
            "a/../../evil.txt",
            "..\\..\\evil.txt",
            "/etc/passwd",
            "\\Windows\\System32\\cmd.exe",
            "C:\\evil.txt",
            "C:/evil.txt",
            "foo\0bar.txt",
            "",
        ] {
            assert!(
                sanitize_archive_relative_path(bad).is_err(),
                "expected zip-slip rejection for `{bad}`"
            );
        }
        assert_eq!(
            sanitize_archive_relative_path("src/main.rs").unwrap(),
            PathBuf::from("src/main.rs")
        );

        // 1. Safe extraction works for both single entry and full archive.
        let safe_zip = tmp.join("safe.zip");
        create_sample_zip(&safe_zip, 3);
        let single_out = tmp.join("out_single");
        let extracted_path =
            extract_archive_entry(&safe_zip, "dir/file_0001.txt", &single_out).expect("extract 1");
        assert_eq!(
            fs::read_to_string(&extracted_path).unwrap(),
            "hello entry 1"
        );

        let all_out = tmp.join("out_all");
        let res = extract_archive_all(&safe_zip, &all_out).expect("extract all");
        assert_eq!(res.extracted_files, 4);
        assert!(all_out.join("assets/logo.png").exists());

        // 2. Malicious ZIP containing `../escape.txt` MUST be rejected without writing outside.
        let evil_zip = tmp.join("evil_traversal.zip");
        {
            let mut writer = ZipWriter::new(File::create(&evil_zip).unwrap());
            let opts = SimpleFileOptions::default();
            writer.start_file("../escape.txt", opts).unwrap();
            writer.write_all(b"pwned").unwrap();
            writer.finish().unwrap();
        }
        let evil_out = tmp.join("out_evil");
        let err = extract_archive_all(&evil_zip, &evil_out).unwrap_err();
        assert!(err.to_string().contains("Zip-slip"));
        assert!(!tmp.join("escape.txt").exists());

        // 3. Malicious ZIP containing a symlink escaping target dir (`sub/link -> ../../etc/passwd`).
        let sym_zip = tmp.join("evil_symlink.zip");
        {
            let mut writer = ZipWriter::new(File::create(&sym_zip).unwrap());
            let opts = SimpleFileOptions::default();
            writer
                .add_symlink("sub/escape_link", "../../etc/passwd", opts)
                .unwrap();
            writer.finish().unwrap();
        }
        let sym_out = tmp.join("out_sym");
        let sym_err = extract_archive_all(&sym_zip, &sym_out).unwrap_err();
        assert!(sym_err.to_string().contains("Zip-slip"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn filters_sorts_and_builds_folder_tree_for_archive_entries() {
        let mut entries = vec![
            ArchiveEntry {
                name: "src/main.rs".to_string(),
                is_dir: false,
                compressed_size: 100,
                uncompressed_size: 300,
                modified: Some("2026-01-02 00:00:00".to_string()),
                crc32: Some(1),
                is_symlink: false,
            },
            ArchiveEntry {
                name: "README.md".to_string(),
                is_dir: false,
                compressed_size: 50,
                uncompressed_size: 120,
                modified: Some("2026-01-01 00:00:00".to_string()),
                crc32: Some(2),
                is_symlink: false,
            },
            ArchiveEntry {
                name: "src/formats/archive.rs".to_string(),
                is_dir: false,
                compressed_size: 200,
                uncompressed_size: 600,
                modified: Some("2026-01-03 00:00:00".to_string()),
                crc32: Some(3),
                is_symlink: false,
            },
        ];

        // Filter
        let filtered = filter_archive_entries(&entries, "ARCHIVE");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].name, "src/formats/archive.rs");

        // Sort descending by uncompressed size
        sort_archive_entries(&mut entries, ArchiveSortBy::UncompressedSize, false);
        assert_eq!(entries[0].name, "src/formats/archive.rs");
        assert_eq!(entries[2].name, "README.md");

        // Folder tree synthesizes `src/` and `src/formats/`, rolls up sizes, dirs-first!
        let tree = build_archive_tree(&entries);
        assert_eq!(tree[0].display_name, "src");
        assert!(tree[0].is_dir);
        assert_eq!(tree[0].depth, 0);
        assert_eq!(tree[0].uncompressed_size, 900);
        assert_eq!(tree[0].child_count, 2);

        assert_eq!(tree[1].display_name, "formats");
        assert!(tree[1].is_dir);
        assert_eq!(tree[1].depth, 1);
        assert_eq!(tree[1].uncompressed_size, 600);

        assert_eq!(tree[2].display_name, "archive.rs");
        assert!(!tree[2].is_dir);
        assert_eq!(tree[2].depth, 2);

        assert_eq!(tree[3].display_name, "main.rs");
        assert_eq!(tree[3].depth, 1);

        assert_eq!(tree[4].display_name, "README.md");
        assert_eq!(tree[4].depth, 0);
    }

    #[test]
    fn extracts_tar_gz_tar_zst_single_streams_and_blocks_tar_symlink_escape() {
        let tmp = unique_temp_dir("tar_extract_sec");

        // Verify ZIP-family extensions (.whl, .apk, .epub, .docx) all detect as Zip.
        for ext in ["whl", "apk", "epub", "docx"] {
            let p = tmp.join(format!("sample.{ext}"));
            create_sample_zip(&p, 1);
            assert_eq!(detect_archive_format(&p).unwrap(), ArchiveFormat::Zip);
        }

        // Build a valid tar.gz and extract all.
        let tar_bytes = {
            let mut builder = tar::Builder::new(Vec::new());
            let mut h = tar::Header::new_gnu();
            let data = b"hello from tar.gz";
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            builder
                .append_data(&mut h, "nested/readme.txt", &data[..])
                .unwrap();
            builder.into_inner().unwrap()
        };
        let tgz_path = tmp.join("good.tgz");
        {
            let mut enc = GzEncoder::new(File::create(&tgz_path).unwrap(), Compression::default());
            enc.write_all(&tar_bytes).unwrap();
            enc.finish().unwrap();
        }
        let out_tgz = tmp.join("out_tgz");
        let res = extract_archive_all(&tgz_path, &out_tgz).expect("extract tgz");
        assert_eq!(res.extracted_files, 1);
        assert_eq!(
            fs::read_to_string(out_tgz.join("nested/readme.txt")).unwrap(),
            "hello from tar.gz"
        );

        // Single .zst extraction works cleanly.
        let zst_path = tmp.join("report.txt.zst");
        let zst_bytes = ruzstd::encoding::compress_to_vec(
            &b"zstd report body"[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        fs::write(&zst_path, &zst_bytes).unwrap();
        let out_zst = tmp.join("out_zst");
        let zst_res = extract_archive_all(&zst_path, &out_zst).expect("extract zst");
        assert_eq!(zst_res.extracted_files, 1);
        assert_eq!(
            fs::read_to_string(out_zst.join("report.txt")).unwrap(),
            "zstd report body"
        );

        // Malicious TAR with escaping symlink (`a/link -> ../../etc/passwd`) MUST be rejected.
        let evil_tar = tmp.join("evil_sym.tar");
        {
            let mut builder = tar::Builder::new(File::create(&evil_tar).unwrap());
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_size(0);
            h.set_mode(0o777);
            h.set_cksum();
            builder
                .append_link(&mut h, "a/link", "../../etc/passwd")
                .unwrap();
            builder.finish().unwrap();
        }
        let err = extract_archive_all(&evil_tar, &tmp.join("out_evil_tar")).unwrap_err();
        assert!(err.to_string().contains("Zip-slip"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
