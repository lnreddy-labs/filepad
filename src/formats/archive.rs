use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result};
use zip::ZipArchive;

/// Metadata for a single entry inside a ZIP archive.
#[derive(Debug, Clone)]
pub struct ArchiveEntry {
    pub name: String,
    pub is_dir: bool,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
}

/// List up to `max_entries` entries inside a ZIP archive without extracting them.
pub fn list_zip_entries(path: &Path, max_entries: usize) -> Result<Vec<ArchiveEntry>> {
    let file = File::open(path).with_context(|| format!("Failed to open archive: {}", path.display()))?;
    let mut archive =
        ZipArchive::new(file).with_context(|| format!("Invalid ZIP archive: {}", path.display()))?;

    let count = archive.len().min(max_entries);
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let entry = archive.by_index(i)?;
        entries.push(ArchiveEntry {
            name: entry.name()?.into_owned(),
            is_dir: entry.is_dir(),
            compressed_size: entry.compressed_size(),
            uncompressed_size: entry.size(),
        });
    }
    Ok(entries)
}

/// Read up to `max_bytes` of a named entry from a ZIP archive as UTF-8 (lossy).
pub fn read_zip_entry_text(path: &Path, entry_name: &str, max_bytes: usize) -> Result<String> {
    let file = File::open(path).with_context(|| format!("Failed to open archive: {}", path.display()))?;
    let mut archive =
        ZipArchive::new(file).with_context(|| format!("Invalid ZIP archive: {}", path.display()))?;

    let entry = archive
        .by_name(entry_name)
        .with_context(|| format!("Entry not found in archive: {entry_name}"))?;
    let mut buf = Vec::new();
    entry.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}
