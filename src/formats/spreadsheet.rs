//! Pure-Rust spreadsheet reader and exporter powered by `calamine`.
//!
//! Supports `.xlsx`, `.xls`, `.xlsb`, and `.ods` workbooks with multi-sheet navigation,
//! substring filtering, numeric-aware column sorting, pagination, and CSV / JSON export.

use std::cmp::Ordering;
use std::io::{Cursor, Read, Seek};
use std::path::Path;

use anyhow::{Context, Result, anyhow};
use calamine::{Data, Reader, Sheets, open_workbook_auto, open_workbook_auto_from_rs};

/// Paginated, filtered, and optionally sorted view of a single spreadsheet worksheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpreadsheetView {
    pub sheet_names: Vec<String>,
    pub active_sheet: usize,
    pub active_sheet_name: String,
    pub headers: Vec<String>,
    pub total_rows: usize,
    pub filtered_rows: usize,
    pub total_cols: usize,
    pub page: usize,
    pub page_size: usize,
    pub total_pages: usize,
    pub rows: Vec<Vec<String>>,
    pub col_widths: Vec<usize>,
}

/// Inspect a spreadsheet file on disk (`.xlsx`, `.xls`, `.xlsb`, `.ods`).
pub fn inspect_spreadsheet(
    path: &Path,
    sheet_index: usize,
    page: usize,
    page_size: usize,
    filter: &str,
    sort_col: Option<usize>,
    sort_asc: bool,
) -> Result<SpreadsheetView> {
    let mut workbook = open_workbook_auto(path)
        .with_context(|| format!("Failed to open spreadsheet: {}", path.display()))?;
    inspect_workbook(
        &mut workbook,
        sheet_index,
        page,
        page_size,
        filter,
        sort_col,
        sort_asc,
    )
}

/// Inspect an in-memory spreadsheet buffer (e.g. an `.xlsx`/`.ods` entry extracted from an archive).
pub fn inspect_spreadsheet_bytes(
    bytes: &[u8],
    sheet_index: usize,
    page: usize,
    page_size: usize,
    filter: &str,
    sort_col: Option<usize>,
    sort_asc: bool,
) -> Result<SpreadsheetView> {
    let cursor = Cursor::new(bytes);
    let mut workbook =
        open_workbook_auto_from_rs(cursor).context("Failed to parse spreadsheet bytes")?;
    inspect_workbook(
        &mut workbook,
        sheet_index,
        page,
        page_size,
        filter,
        sort_col,
        sort_asc,
    )
}

fn inspect_workbook<RS: Read + Seek>(
    workbook: &mut Sheets<RS>,
    sheet_index: usize,
    page: usize,
    page_size: usize,
    filter: &str,
    sort_col: Option<usize>,
    sort_asc: bool,
) -> Result<SpreadsheetView> {
    let sheet_names = workbook.sheet_names();
    if sheet_names.is_empty() {
        return Err(anyhow!("Workbook contains no worksheets"));
    }

    let active_sheet = sheet_index.min(sheet_names.len() - 1);
    let active_sheet_name = sheet_names[active_sheet].clone();
    let (headers, mut all_rows) = read_sheet_headers_and_rows(workbook, &active_sheet_name)?;

    let total_cols = headers.len();
    let total_rows = all_rows.len();

    let query = filter.trim().to_ascii_lowercase();
    if !query.is_empty() {
        all_rows.retain(|row| {
            row.iter()
                .any(|cell| cell.to_ascii_lowercase().contains(&query))
        });
    }

    if let Some(col) = sort_col
        && col < total_cols
    {
        all_rows.sort_by(|a, b| {
            let av = a.get(col).map(String::as_str).unwrap_or("");
            let bv = b.get(col).map(String::as_str).unwrap_or("");
            let ord = compare_cells(av, bv);
            if sort_asc { ord } else { ord.reverse() }
        });
    }

    let filtered_rows = all_rows.len();
    let effective_page_size = page_size.max(1);
    let total_pages = filtered_rows.div_ceil(effective_page_size).max(1);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * effective_page_size;
    let end = (start + effective_page_size).min(filtered_rows);
    let rows = if start < end {
        all_rows[start..end].to_vec()
    } else {
        Vec::new()
    };

    let mut col_widths: Vec<usize> = headers
        .iter()
        .map(|h| h.chars().count().clamp(4, 48))
        .collect();
    for row in &rows {
        for (idx, cell) in row.iter().enumerate() {
            if let Some(w) = col_widths.get_mut(idx) {
                *w = (*w).max(cell.chars().count().min(48));
            }
        }
    }

    Ok(SpreadsheetView {
        sheet_names,
        active_sheet,
        active_sheet_name,
        headers,
        total_rows,
        filtered_rows,
        total_cols,
        page: clamped_page,
        page_size: effective_page_size,
        total_pages,
        rows,
        col_widths,
    })
}

fn read_sheet_headers_and_rows<RS: Read + Seek>(
    workbook: &mut Sheets<RS>,
    sheet_name: &str,
) -> Result<(Vec<String>, Vec<Vec<String>>)> {
    let range = workbook
        .worksheet_range(sheet_name)
        .with_context(|| format!("Failed to read worksheet '{sheet_name}'"))?;

    let mut raw_rows: Vec<Vec<String>> = Vec::with_capacity(range.height());
    let mut max_cols = 0usize;

    for row in range.rows() {
        let formatted: Vec<String> = row.iter().map(format_cell).collect();
        max_cols = max_cols.max(formatted.len());
        raw_rows.push(formatted);
    }

    // Trim trailing completely empty rows.
    while raw_rows
        .last()
        .is_some_and(|r| r.iter().all(|c| c.is_empty()))
    {
        raw_rows.pop();
    }

    if raw_rows.is_empty() || max_cols == 0 {
        return Ok((Vec::new(), Vec::new()));
    }

    let first_row = raw_rows.remove(0);
    let mut headers: Vec<String> = Vec::with_capacity(max_cols);
    for col in 0..max_cols {
        let candidate = first_row.get(col).map(|s| s.trim()).unwrap_or("");
        if candidate.is_empty() {
            headers.push(column_label(col));
        } else {
            headers.push(candidate.to_string());
        }
    }

    for row in &mut raw_rows {
        if row.len() < max_cols {
            row.resize(max_cols, String::new());
        }
    }

    Ok((headers, raw_rows))
}

/// Convert a 0-based column index to Excel column letters (`0 -> "A"`, `26 -> "AA"`).
pub fn column_label(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push((b'A' + (index % 26) as u8) as char);
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

fn format_cell(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Int(v) => v.to_string(),
        Data::Float(v) => {
            if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e15 {
                format!("{:.0}", v)
            } else {
                format!("{v}")
            }
        }
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Data::DateTime(dt) => format_excel_serial_datetime(dt.as_f64()),
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
    }
}

/// Convert an Excel serial date/time (days since 1899-12-30, accounting for Excel's 1900 leap bug)
/// to an ISO-8601 date or timestamp string without external date crates.
fn format_excel_serial_datetime(serial: f64) -> String {
    if !serial.is_finite() || serial < 0.0 {
        return format!("{serial}");
    }
    let whole_days = serial.floor() as i64;
    let frac = serial - whole_days as f64;
    // Excel epoch: serial 25569 == 1970-01-01 (Unix epoch).
    let unix_days = whole_days - 25569;
    let total_secs_in_day = (frac * 86_400.0).round() as i64;
    let epoch_secs = unix_days * 86_400 + total_secs_in_day;
    let iso = crate::formats::devtools::epoch_to_iso8601_utc(epoch_secs);
    if total_secs_in_day == 0 {
        iso.split('T').next().unwrap_or(&iso).to_string()
    } else {
        iso
    }
}

fn compare_cells(a: &str, b: &str) -> Ordering {
    let at = a.trim();
    let bt = b.trim();
    if let (Ok(an), Ok(bn)) = (at.parse::<f64>(), bt.parse::<f64>())
        && let Some(ord) = an.partial_cmp(&bn)
    {
        return ord;
    }
    at.to_ascii_lowercase().cmp(&bt.to_ascii_lowercase())
}

/// Serialize headers and rows to RFC-4180 CSV.
pub fn spreadsheet_to_csv(headers: &[String], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    if !headers.is_empty() {
        write_csv_row(&mut out, headers);
    }
    for row in rows {
        write_csv_row(&mut out, row);
    }
    out
}

fn write_csv_row(out: &mut String, cells: &[String]) {
    for (idx, cell) in cells.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let needs_quotes =
            cell.contains(',') || cell.contains('"') || cell.contains('\n') || cell.contains('\r');
        if needs_quotes {
            out.push('"');
            for ch in cell.chars() {
                if ch == '"' {
                    out.push('"');
                }
                out.push(ch);
            }
            out.push('"');
        } else {
            out.push_str(cell);
        }
    }
    out.push('\n');
}

/// Serialize headers and rows to a pretty-printed JSON array of objects.
pub fn spreadsheet_to_json(headers: &[String], rows: &[Vec<String>]) -> String {
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let mut obj = serde_json::Map::with_capacity(headers.len());
            for (i, h) in headers.iter().enumerate() {
                let val = row.get(i).cloned().unwrap_or_default();
                obj.insert(h.clone(), serde_json::Value::String(val));
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
}

/// Export a full worksheet from disk to CSV.
pub fn export_sheet_csv(path: &Path, sheet_index: usize) -> Result<String> {
    let mut workbook = open_workbook_auto(path)
        .with_context(|| format!("Failed to open spreadsheet: {}", path.display()))?;
    let names = workbook.sheet_names();
    if names.is_empty() {
        return Err(anyhow!("Workbook contains no worksheets"));
    }
    let idx = sheet_index.min(names.len() - 1);
    let (headers, rows) = read_sheet_headers_and_rows(&mut workbook, &names[idx])?;
    Ok(spreadsheet_to_csv(&headers, &rows))
}

/// Export a full worksheet from disk to pretty-printed JSON.
pub fn export_sheet_json(path: &Path, sheet_index: usize) -> Result<String> {
    let mut workbook = open_workbook_auto(path)
        .with_context(|| format!("Failed to open spreadsheet: {}", path.display()))?;
    let names = workbook.sheet_names();
    if names.is_empty() {
        return Err(anyhow!("Workbook contains no worksheets"));
    }
    let idx = sheet_index.min(names.len() - 1);
    let (headers, rows) = read_sheet_headers_and_rows(&mut workbook, &names[idx])?;
    Ok(spreadsheet_to_json(&headers, &rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    /// Build a genuine minimal multi-sheet `.xlsx` archive in memory for deterministic testing.
    fn build_sample_xlsx() -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut cursor);
            let opts =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

            zip.start_file("[Content_Types].xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#,
            )
            .unwrap();

            zip.start_file("_rels/.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/workbook.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Sales" sheetId="1" r:id="rId1"/>
    <sheet name="Summary" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#,
            )
            .unwrap();

            zip.start_file("xl/_rels/workbook.xml.rels", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/sheet1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Item</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Qty</t></is></c>
      <c r="C1" t="inlineStr"><is><t>Region</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>Widget, Pro</t></is></c>
      <c r="B2"><v>120</v></c>
      <c r="C2" t="inlineStr"><is><t>West</t></is></c>
    </row>
    <row r="3">
      <c r="A3" t="inlineStr"><is><t>Gadget</t></is></c>
      <c r="B3"><v>25</v></c>
      <c r="C3" t="inlineStr"><is><t>East</t></is></c>
    </row>
    <row r="4">
      <c r="A4" t="inlineStr"><is><t>Cable</t></is></c>
      <c r="B4"><v>9</v></c>
      <c r="C4" t="inlineStr"><is><t>West</t></is></c>
    </row>
  </sheetData>
</worksheet>"#,
            )
            .unwrap();

            zip.start_file("xl/worksheets/sheet2.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="inlineStr"><is><t>Metric</t></is></c>
      <c r="B1" t="inlineStr"><is><t>Value</t></is></c>
    </row>
    <row r="2">
      <c r="A2" t="inlineStr"><is><t>Total</t></is></c>
      <c r="B2"><v>154</v></c>
    </row>
  </sheetData>
</worksheet>"#,
            )
            .unwrap();

            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn inspects_xlsx_sheets_filtering_sorting_and_pagination() {
        let bytes = build_sample_xlsx();

        // Write to a temp file to exercise open_workbook_auto(path) directly.
        let tmp_path = std::env::temp_dir().join("filepad_test_sample.xlsx");
        std::fs::write(&tmp_path, &bytes).unwrap();

        let view = inspect_spreadsheet(&tmp_path, 0, 0, 2, "", Some(1), true).unwrap();
        assert_eq!(view.sheet_names, vec!["Sales", "Summary"]);
        assert_eq!(view.active_sheet, 0);
        assert_eq!(view.active_sheet_name, "Sales");
        assert_eq!(view.headers, vec!["Item", "Qty", "Region"]);
        assert_eq!(view.total_rows, 3);
        assert_eq!(view.filtered_rows, 3);
        assert_eq!(view.total_pages, 2);
        // Numeric sort ascending on Qty: 9, 25, 120 -> page 0 has 9 and 25.
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0], vec!["Cable", "9", "West"]);
        assert_eq!(view.rows[1], vec!["Gadget", "25", "East"]);

        // Page 1 has remaining row (120).
        let page1 = inspect_spreadsheet(&tmp_path, 0, 1, 2, "", Some(1), true).unwrap();
        assert_eq!(page1.rows.len(), 1);
        assert_eq!(page1.rows[0][0], "Widget, Pro");

        // Filter for "west" (case-insensitive) + descending sort.
        let filtered = inspect_spreadsheet(&tmp_path, 0, 0, 10, "west", Some(1), false).unwrap();
        assert_eq!(filtered.filtered_rows, 2);
        assert_eq!(filtered.rows[0][0], "Widget, Pro");
        assert_eq!(filtered.rows[1][0], "Cable");

        // Switch to sheet 1 ("Summary").
        let sheet2 = inspect_spreadsheet(&tmp_path, 1, 0, 10, "", None, true).unwrap();
        assert_eq!(sheet2.active_sheet_name, "Summary");
        assert_eq!(sheet2.headers, vec!["Metric", "Value"]);
        assert_eq!(sheet2.rows, vec![vec!["Total", "154"]]);

        // Export CSV & JSON.
        let csv = export_sheet_csv(&tmp_path, 0).unwrap();
        assert!(csv.contains("\"Widget, Pro\",120,West"));
        let json = export_sheet_json(&tmp_path, 1).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed[0]["Metric"], "Total");
        assert_eq!(parsed[0]["Value"], "154");

        let _ = std::fs::remove_file(&tmp_path);
    }

    #[test]
    fn column_labels_match_excel_conventions() {
        assert_eq!(column_label(0), "A");
        assert_eq!(column_label(25), "Z");
        assert_eq!(column_label(26), "AA");
        assert_eq!(column_label(27), "AB");
    }

    #[test]
    fn formats_excel_serial_date() {
        // 25569 is 1970-01-01; 45658 is 2025-01-01.
        assert_eq!(format_excel_serial_datetime(25569.0), "1970-01-01");
        assert_eq!(format_excel_serial_datetime(45658.0), "2025-01-01");
    }

    #[test]
    fn inspects_in_memory_bytes_and_clamps_out_of_range_indices() {
        let bytes = build_sample_xlsx();
        let view = inspect_spreadsheet_bytes(&bytes, 99, 99, 50, "", None, true).unwrap();
        assert_eq!(view.active_sheet, 1);
        assert_eq!(view.active_sheet_name, "Summary");
        assert_eq!(view.page, 0);
        assert_eq!(view.rows.len(), 1);
    }
}
