//! Lean Parquet file inspector powered by `parquet` (`default-features = false`).
//!
//! Gated behind the `parquet-viewer` Cargo feature (enabled by default), with a clean
//! fallback stub when compiled with `--no-default-features`.

use std::path::Path;

use anyhow::Result;

/// Schema description for a single Parquet leaf column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParquetColumnSchema {
    pub name: String,
    pub path: String,
    pub physical_type: String,
    pub logical_type: Option<String>,
    pub repetition: String,
}

/// High-level file footer metadata for a Parquet file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParquetMetadataSummary {
    pub version: i32,
    pub num_rows: i64,
    pub num_row_groups: usize,
    pub num_columns: usize,
    pub created_by: Option<String>,
    pub compressions: Vec<String>,
    pub total_compressed_bytes: i64,
    pub total_uncompressed_bytes: i64,
}

/// Paginated preview + schema + metadata for a Parquet file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParquetPreview {
    pub metadata: ParquetMetadataSummary,
    pub schema: Vec<ParquetColumnSchema>,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub page: usize,
    pub page_size: usize,
    pub total_pages: usize,
    pub total_rows: usize,
}

/// Returns `true` if this build includes Parquet viewing support.
pub const fn parquet_viewer_enabled() -> bool {
    cfg!(feature = "parquet-viewer")
}

/// Inspect a Parquet file's metadata, schema, and a single paginated window of rows.
#[cfg(feature = "parquet-viewer")]
pub fn inspect_parquet(path: &Path, page: usize, page_size: usize) -> Result<ParquetPreview> {
    use std::collections::BTreeSet;
    use std::fs::File;

    use anyhow::Context;
    use parquet::file::reader::{FileReader, SerializedFileReader};

    let file = File::open(path)
        .with_context(|| format!("Failed to open Parquet file: {}", path.display()))?;
    let reader = SerializedFileReader::new(file)
        .with_context(|| format!("Failed to read Parquet footer: {}", path.display()))?;

    let meta = reader.metadata();
    let file_meta = meta.file_metadata();
    let schema_descr = file_meta.schema_descr();

    let mut schema = Vec::with_capacity(schema_descr.num_columns());
    let mut headers = Vec::with_capacity(schema_descr.num_columns());
    for col in schema_descr.columns() {
        let name = col.name().to_string();
        let path_str = col.path().string();
        let physical_type = format!("{:?}", col.physical_type());
        let logical_type = col
            .logical_type_ref()
            .map(|lt| format!("{lt:?}"))
            .or_else(|| {
                let converted = col.converted_type();
                if matches!(converted, parquet::basic::ConvertedType::NONE) {
                    None
                } else {
                    Some(format!("{converted:?}"))
                }
            });
        let repetition = format!("{:?}", col.self_type().get_basic_info().repetition());
        headers.push(if path_str.contains('.') {
            path_str.clone()
        } else {
            name.clone()
        });
        schema.push(ParquetColumnSchema {
            name,
            path: path_str,
            physical_type,
            logical_type,
            repetition,
        });
    }

    let mut compressions_set = BTreeSet::new();
    let mut total_compressed_bytes = 0i64;
    let mut total_uncompressed_bytes = 0i64;
    for rg in meta.row_groups() {
        total_compressed_bytes += rg.compressed_size();
        total_uncompressed_bytes += rg.total_byte_size();
        for col_chunk in rg.columns() {
            compressions_set.insert(format!("{:?}", col_chunk.compression()));
        }
    }

    let total_rows_i64 = file_meta.num_rows().max(0);
    let total_rows = total_rows_i64 as usize;
    let effective_page_size = page_size.max(1);
    let total_pages = total_rows.div_ceil(effective_page_size).max(1);
    let clamped_page = page.min(total_pages - 1);
    let offset = clamped_page * effective_page_size;

    // Seek directly to the row group containing `offset` instead of scanning earlier row groups.
    let mut rows: Vec<Vec<String>> = Vec::with_capacity(effective_page_size.min(total_rows));
    let mut skipped_rows = 0usize;
    let mut remaining_to_collect = effective_page_size;

    for rg_idx in 0..meta.num_row_groups() {
        if remaining_to_collect == 0 {
            break;
        }
        let rg_rows = meta.row_group(rg_idx).num_rows().max(0) as usize;
        if skipped_rows + rg_rows <= offset {
            skipped_rows += rg_rows;
            continue;
        }

        let in_group_skip = offset.saturating_sub(skipped_rows);
        let rg_reader = reader
            .get_row_group(rg_idx)
            .with_context(|| format!("Failed to read Parquet row group {rg_idx}"))?;
        let iter = rg_reader
            .get_row_iter(None)
            .with_context(|| format!("Failed to iterate Parquet row group {rg_idx}"))?;

        for row_res in iter.skip(in_group_skip).take(remaining_to_collect) {
            let row = row_res.context("Failed to decode Parquet row")?;
            let formatted: Vec<String> = row
                .get_column_iter()
                .map(|(_col_name, field)| format_parquet_field(field))
                .collect();
            rows.push(formatted);
            remaining_to_collect = remaining_to_collect.saturating_sub(1);
        }

        skipped_rows += rg_rows;
    }

    let metadata = ParquetMetadataSummary {
        version: file_meta.version(),
        num_rows: total_rows_i64,
        num_row_groups: meta.num_row_groups(),
        num_columns: schema.len(),
        created_by: file_meta.created_by().map(ToOwned::to_owned),
        compressions: compressions_set.into_iter().collect(),
        total_compressed_bytes,
        total_uncompressed_bytes,
    };

    Ok(ParquetPreview {
        metadata,
        schema,
        headers,
        rows,
        page: clamped_page,
        page_size: effective_page_size,
        total_pages,
        total_rows,
    })
}

#[cfg(feature = "parquet-viewer")]
fn format_parquet_field(field: &parquet::record::Field) -> String {
    use parquet::record::Field;
    match field {
        Field::Null => "NULL".to_string(),
        Field::Str(s) => s.clone(),
        Field::Bytes(b) => match std::str::from_utf8(b.data()) {
            Ok(s) => s.to_string(),
            Err(_) => format!("<{} bytes>", b.len()),
        },
        other => other.to_string(),
    }
}

/// Fallback stub when compiled without the `parquet-viewer` feature.
#[cfg(not(feature = "parquet-viewer"))]
pub fn inspect_parquet(path: &Path, _page: usize, _page_size: usize) -> Result<ParquetPreview> {
    Err(anyhow::anyhow!(
        "Parquet viewer is disabled in this build (cannot inspect '{}'). Rebuild with `--features parquet-viewer`.",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "parquet-viewer")]
    #[test]
    fn inspects_real_parquet_file_schema_metadata_and_pagination() {
        use std::fs::File;
        use std::sync::Arc;

        use parquet::basic::Compression;
        use parquet::column::writer::ColumnWriter;
        use parquet::data_type::ByteArray;
        use parquet::file::properties::WriterProperties;
        use parquet::file::writer::SerializedFileWriter;
        use parquet::schema::parser::parse_message_type;

        let schema_str = "
            message record {
                REQUIRED INT64 id;
                REQUIRED BYTE_ARRAY name (UTF8);
                REQUIRED DOUBLE score;
            }
        ";
        let schema = Arc::new(parse_message_type(schema_str).unwrap());
        let props = Arc::new(
            WriterProperties::builder()
                .set_compression(Compression::SNAPPY)
                .set_created_by("filepad-unit-test".to_string())
                .build(),
        );

        let tmp_path = std::env::temp_dir().join("filepad_test_sample.parquet");
        {
            let file = File::create(&tmp_path).unwrap();
            let mut writer = SerializedFileWriter::new(file, schema, props).unwrap();

            // Write 2 row groups of 3 rows each (total 6 rows) to test cross-row-group pagination.
            for rg in 0..2 {
                let mut rg_writer = writer.next_row_group().unwrap();
                let base = rg * 3;
                let ids: Vec<i64> = vec![base + 1, base + 2, base + 3];
                let names: Vec<ByteArray> = ids
                    .iter()
                    .map(|i| ByteArray::from(format!("user_{i}").as_str()))
                    .collect();
                let scores: Vec<f64> = ids.iter().map(|&i| i as f64 * 10.5).collect();

                if let Some(mut col) = rg_writer.next_column().unwrap() {
                    if let ColumnWriter::Int64ColumnWriter(typed) = col.untyped() {
                        typed.write_batch(&ids, None, None).unwrap();
                    }
                    col.close().unwrap();
                }
                if let Some(mut col) = rg_writer.next_column().unwrap() {
                    if let ColumnWriter::ByteArrayColumnWriter(typed) = col.untyped() {
                        typed.write_batch(&names, None, None).unwrap();
                    }
                    col.close().unwrap();
                }
                if let Some(mut col) = rg_writer.next_column().unwrap() {
                    if let ColumnWriter::DoubleColumnWriter(typed) = col.untyped() {
                        typed.write_batch(&scores, None, None).unwrap();
                    }
                    col.close().unwrap();
                }
                rg_writer.close().unwrap();
            }
            writer.close().unwrap();
        }

        assert!(parquet_viewer_enabled());
        let page0 = inspect_parquet(&tmp_path, 0, 4).unwrap();
        assert_eq!(page0.metadata.num_rows, 6);
        assert_eq!(page0.metadata.num_row_groups, 2);
        assert_eq!(page0.metadata.num_columns, 3);
        assert_eq!(
            page0.metadata.created_by.as_deref(),
            Some("filepad-unit-test")
        );
        assert!(
            page0
                .metadata
                .compressions
                .iter()
                .any(|c| c.contains("SNAPPY"))
        );
        assert_eq!(page0.headers, vec!["id", "name", "score"]);
        assert_eq!(page0.schema[0].physical_type, "INT64");
        assert_eq!(page0.schema[1].physical_type, "BYTE_ARRAY");
        assert_eq!(page0.total_pages, 2);
        assert_eq!(page0.rows.len(), 4);
        assert_eq!(page0.rows[0], vec!["1", "user_1", "10.5"]);
        assert_eq!(page0.rows[3], vec!["4", "user_4", "42.0"]);

        let page1 = inspect_parquet(&tmp_path, 1, 4).unwrap();
        assert_eq!(page1.page, 1);
        assert_eq!(page1.rows.len(), 2);
        assert_eq!(page1.rows[0], vec!["5", "user_5", "52.5"]);
        assert_eq!(page1.rows[1], vec!["6", "user_6", "63.0"]);

        let _ = std::fs::remove_file(&tmp_path);
    }

    #[cfg(not(feature = "parquet-viewer"))]
    #[test]
    fn stub_returns_clear_error_when_feature_disabled() {
        assert!(!parquet_viewer_enabled());
        let err = inspect_parquet(Path::new("demo.parquet"), 0, 50).unwrap_err();
        assert!(err.to_string().contains("parquet-viewer"));
    }
}
