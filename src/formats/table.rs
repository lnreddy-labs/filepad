/// Inferred dominant data type for a table column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    Empty,
    Integer,
    Float,
    Boolean,
    Text,
}

impl ColumnKind {
    pub fn label(self) -> &'static str {
        match self {
            ColumnKind::Empty => "empty",
            ColumnKind::Integer => "int",
            ColumnKind::Float => "float",
            ColumnKind::Boolean => "bool",
            ColumnKind::Text => "text",
        }
    }
}

/// Summary statistics for a single column in a CSV/TSV table.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnStats {
    pub name: String,
    pub kind: ColumnKind,
    pub non_empty: usize,
    pub empty: usize,
    pub min_len: usize,
    pub max_len: usize,
    pub min_num: Option<f64>,
    pub max_num: Option<f64>,
}

/// Parsed tabular data ready for UI display.
#[derive(Debug, Clone, PartialEq)]
pub struct TableData {
    pub delimiter: char,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub ragged_rows: usize,
    pub truncated: bool,
    pub stats: Vec<ColumnStats>,
}

/// Guess the most likely delimiter among `,`, `\t`, `;`, `|`.
pub fn sniff_delimiter(text: &str) -> char {
    let candidates = [',', '\t', ';', '|'];
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .take(12)
        .collect();

    if lines.is_empty() {
        return ',';
    }

    let mut best_delim = ',';
    let mut best_score = 0isize;

    for &delim in &candidates {
        let counts: Vec<usize> = lines.iter().map(|l| count_unquoted(l, delim)).collect();
        let sum: usize = counts.iter().sum();
        if sum == 0 {
            continue;
        }
        let first = counts[0];
        let consistent = counts.iter().filter(|&&c| c == first && c > 0).count();
        let score = (consistent as isize * 100) + sum as isize;
        if score > best_score {
            best_score = score;
            best_delim = delim;
        }
    }

    best_delim
}

fn count_unquoted(line: &str, delim: char) -> usize {
    let mut in_quotes = false;
    let mut count = 0usize;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                let _ = chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if !in_quotes && ch == delim {
            count += 1;
        }
    }
    count
}

/// Parse CSV/TSV text safely, handling quoted fields, escaped quotes, embedded newlines,
/// and ragged rows. Limits materialized rows to `max_rows` while counting `total_rows`.
pub fn parse_table(text: &str, delimiter: Option<char>, max_rows: usize) -> TableData {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let delim = delimiter.unwrap_or_else(|| sniff_delimiter(clean));

    if clean.trim().is_empty() {
        return TableData {
            delimiter: delim,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            ragged_rows: 0,
            truncated: false,
            stats: Vec::new(),
        };
    }

    let mut headers = Vec::new();
    let mut has_headers = false;
    let mut header_len = 0usize;
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;

    parse_records_streaming(clean, delim, max_rows, &mut headers, &mut has_headers, &mut header_len, &mut rows, &mut total_rows, &mut ragged_rows, &mut max_cols, &mut truncated);

    if !has_headers {
        return TableData {
            delimiter: delim,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            ragged_rows: 0,
            truncated: false,
            stats: Vec::new(),
        };
    }

    // Pad headers and rows so all rows have uniform column count for safe UI indexing.
    while headers.len() < max_cols {
        headers.push(format!("Column {}", headers.len() + 1));
    }
    for row in &mut rows {
        row.resize(max_cols, String::new());
    }

    let stats = compute_column_stats(&headers, &rows);

    TableData {
        delimiter: delim,
        headers,
        rows,
        total_rows,
        ragged_rows,
        truncated,
        stats,
    }
}

/// Convenience helper for CSV files.
pub fn parse_csv(text: &str) -> TableData {
    parse_table(text, Some(','), 5_000)
}

/// Convenience helper for TSV files.
pub fn parse_tsv(text: &str) -> TableData {
    parse_table(text, Some('\t'), 5_000)
}

/// Parse a specific 0-based page of CSV/TSV data rows while still counting `total_rows`
/// and `ragged_rows` across the entire file.
pub fn parse_table_page(
    text: &str,
    delimiter: Option<char>,
    page: usize,
    rows_per_page: usize,
) -> TableData {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let delim = delimiter.unwrap_or_else(|| sniff_delimiter(clean));
    let rpp = rows_per_page.max(1);
    let skip_rows = page.saturating_mul(rpp);

    if clean.trim().is_empty() {
        return TableData {
            delimiter: delim,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            ragged_rows: 0,
            truncated: false,
            stats: Vec::new(),
        };
    }

    let mut headers = Vec::new();
    let mut has_headers = false;
    let mut header_len = 0usize;
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;

    parse_records_streaming_paged(
        clean,
        delim,
        skip_rows,
        rpp,
        &mut headers,
        &mut has_headers,
        &mut header_len,
        &mut rows,
        &mut total_rows,
        &mut ragged_rows,
        &mut max_cols,
        &mut truncated,
    );

    if !has_headers {
        return TableData {
            delimiter: delim,
            headers: Vec::new(),
            rows: Vec::new(),
            total_rows: 0,
            ragged_rows: 0,
            truncated: false,
            stats: Vec::new(),
        };
    }

    while headers.len() < max_cols {
        headers.push(format!("Column {}", headers.len() + 1));
    }
    for row in &mut rows {
        row.resize(max_cols, String::new());
    }

    let stats = compute_column_stats(&headers, &rows);
    let is_truncated = total_rows > rows.len();

    TableData {
        delimiter: delim,
        headers,
        rows,
        total_rows,
        ragged_rows,
        truncated: is_truncated,
        stats,
    }
}

/// Export a parsed table as a pretty-printed JSON array of objects keyed by header name.
pub fn table_to_json(table: &TableData) -> String {
    let items: Vec<serde_json::Value> = table
        .rows
        .iter()
        .map(|row| {
            let mut obj = serde_json::Map::with_capacity(table.headers.len());
            for (idx, header) in table.headers.iter().enumerate() {
                let val = row.get(idx).cloned().unwrap_or_default();
                obj.insert(header.clone(), serde_json::Value::String(val));
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
}

/// Export a parsed table as a GitHub-flavored Markdown table string.
pub fn table_to_markdown(table: &TableData) -> String {
    if table.headers.is_empty() {
        return String::new();
    }
    let escape_cell = |cell: &str| {
        cell.replace("\r\n", " ")
            .replace(['\n', '\r'], " ")
            .replace('|', "\\|")
    };

    let mut out = String::new();
    out.push('|');
    for header in &table.headers {
        out.push(' ');
        out.push_str(&escape_cell(header));
        out.push_str(" |");
    }
    out.push('\n');

    out.push('|');
    for _ in &table.headers {
        out.push_str(" --- |");
    }
    out.push('\n');

    for row in &table.rows {
        out.push('|');
        for idx in 0..table.headers.len() {
            let cell = row.get(idx).map(String::as_str).unwrap_or("");
            out.push(' ');
            out.push_str(&escape_cell(cell));
            out.push_str(" |");
        }
        out.push('\n');
    }

    out
}

/// Update a single cell in CSV/TSV text (`row_idx = 0` is the first data row after the header).
/// Quotes the updated field when necessary and preserves line-ending style.
pub fn update_csv_cell(
    text: &str,
    delimiter: char,
    row_idx: usize,
    col_idx: usize,
    new_val: &str,
) -> String {
    let bom = if text.starts_with('\u{FEFF}') {
        "\u{FEFF}"
    } else {
        ""
    };
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let line_ending = if clean.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing_newline = clean.ends_with('\n') || clean.ends_with('\r');

    let mut headers = Vec::new();
    let mut has_headers = false;
    let mut header_len = 0usize;
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;

    parse_records_streaming_paged(
        clean,
        delimiter,
        0,
        usize::MAX,
        &mut headers,
        &mut has_headers,
        &mut header_len,
        &mut rows,
        &mut total_rows,
        &mut ragged_rows,
        &mut max_cols,
        &mut truncated,
    );

    if !has_headers {
        return text.to_string();
    }

    if let Some(target_row) = rows.get_mut(row_idx) {
        if col_idx >= target_row.len() {
            target_row.resize(col_idx + 1, String::new());
        }
        target_row[col_idx] = new_val.to_string();
    } else {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len() + new_val.len());
    out.push_str(bom);
    push_csv_record(&mut out, &headers, delimiter);
    for row in &rows {
        out.push_str(line_ending);
        push_csv_record(&mut out, row, delimiter);
    }
    if trailing_newline {
        out.push_str(line_ending);
    }
    out
}

fn push_csv_record(out: &mut String, fields: &[String], delimiter: char) {
    for (idx, field) in fields.iter().enumerate() {
        if idx > 0 {
            out.push(delimiter);
        }
        if field.contains(delimiter)
            || field.contains('"')
            || field.contains('\n')
            || field.contains('\r')
        {
            out.push('"');
            for ch in field.chars() {
                if ch == '"' {
                    out.push('"');
                }
                out.push(ch);
            }
            out.push('"');
        } else {
            out.push_str(field);
        }
    }
}

/// Streaming CSV/TSV record parser that only materializes `headers` plus up to `max_rows` data
/// rows in memory while still accurately counting `total_rows`, `ragged_rows`, and `max_cols`.
#[allow(clippy::too_many_arguments)]
fn parse_records_streaming(
    text: &str,
    delim: char,
    max_rows: usize,
    headers: &mut Vec<String>,
    has_headers: &mut bool,
    header_len: &mut usize,
    rows: &mut Vec<Vec<String>>,
    total_rows: &mut usize,
    ragged_rows: &mut usize,
    max_cols: &mut usize,
    truncated: &mut bool,
) {
    parse_records_streaming_paged(
        text,
        delim,
        0,
        max_rows,
        headers,
        has_headers,
        header_len,
        rows,
        total_rows,
        ragged_rows,
        max_cols,
        truncated,
    );
}
#[allow(clippy::too_many_arguments)]
fn parse_records_streaming_paged(
    text: &str,
    delim: char,
    skip_rows: usize,
    max_rows: usize,
    headers: &mut Vec<String>,
    has_headers: &mut bool,
    header_len: &mut usize,
    rows: &mut Vec<Vec<String>>,
    total_rows: &mut usize,
    ragged_rows: &mut usize,
    max_cols: &mut usize,
    truncated: &mut bool,
) {
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_has_content = false;
    let mut row_cols = 0usize;

    let mut chars = text.chars().peekable();
    let mut capturing = true;

    let finish_row = |row: &mut Vec<String>,
                      field: &mut String,
                      row_cols: &mut usize,
                      headers: &mut Vec<String>,
                      has_headers: &mut bool,
                      header_len: &mut usize,
                      rows: &mut Vec<Vec<String>>,
                      total_rows: &mut usize,
                      ragged_rows: &mut usize,
                      max_cols: &mut usize,
                      truncated: &mut bool,
                      capturing: &mut bool| {
        *row_cols += 1;
        if !*has_headers {
            row.push(std::mem::take(field));
            *headers = std::mem::take(row);
            *header_len = headers.len();
            *max_cols = *header_len;
            *has_headers = true;
            *capturing = skip_rows == 0 && rows.len() < max_rows;
        } else {
            let row_index = *total_rows;
            *total_rows += 1;
            if *row_cols != *header_len {
                *ragged_rows += 1;
            }
            if *row_cols > *max_cols {
                *max_cols = *row_cols;
            }
            if *capturing {
                row.push(std::mem::take(field));
                rows.push(std::mem::take(row));
            } else {
                field.clear();
                row.clear();
                if row_index >= skip_rows {
                    *truncated = true;
                }
            }
            let next_row_index = row_index + 1;
            *capturing = next_row_index >= skip_rows && rows.len() < max_rows;
        }
        *row_cols = 0;
    };

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    if capturing {
                        field.push('"');
                    }
                } else {
                    in_quotes = false;
                }
            } else if capturing {
                field.push(ch);
            }
            continue;
        }

        if ch == '"' && !field_has_content && field.is_empty() {
            in_quotes = true;
            field_has_content = true;
        } else if ch == delim {
            if capturing {
                row.push(std::mem::take(&mut field));
            }
            row_cols += 1;
            field_has_content = false;
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            if field_has_content || !field.is_empty() || row_cols > 0 {
                finish_row(
                    &mut row,
                    &mut field,
                    &mut row_cols,
                    headers,
                    has_headers,
                    header_len,
                    rows,
                    total_rows,
                    ragged_rows,
                    max_cols,
                    truncated,
                    &mut capturing,
                );
                field_has_content = false;
            }
        } else {
            if capturing {
                field.push(ch);
            }
            field_has_content = true;
        }
    }

    if field_has_content || !field.is_empty() || row_cols > 0 {
        finish_row(
            &mut row,
            &mut field,
            &mut row_cols,
            headers,
            has_headers,
            header_len,
            rows,
            total_rows,
            ragged_rows,
            max_cols,
            truncated,
            &mut capturing,
        );
    }
}

fn compute_column_stats(headers: &[String], rows: &[Vec<String>]) -> Vec<ColumnStats> {
    let mut stats = Vec::with_capacity(headers.len());

    for (col_idx, name) in headers.iter().enumerate() {
        let mut non_empty = 0usize;
        let mut empty = 0usize;
        let mut min_len = usize::MAX;
        let mut max_len = 0usize;
        let mut all_int = true;
        let mut all_float = true;
        let mut all_bool = true;
        let mut min_num: Option<f64> = None;
        let mut max_num: Option<f64> = None;

        for row in rows {
            let cell = row.get(col_idx).map(|s| s.trim()).unwrap_or("");
            if cell.is_empty() {
                empty += 1;
                continue;
            }
            non_empty += 1;
            let len = cell.chars().count();
            min_len = min_len.min(len);
            max_len = max_len.max(len);

            if all_int && cell.parse::<i64>().is_err() {
                all_int = false;
            }
            if all_float {
                if let Ok(n) = cell.parse::<f64>() {
                    if n.is_finite() {
                        min_num = Some(min_num.map_or(n, |cur| cur.min(n)));
                        max_num = Some(max_num.map_or(n, |cur| cur.max(n)));
                    } else {
                        all_float = false;
                    }
                } else {
                    all_float = false;
                }
            }
            if all_bool
                && !matches!(
                    cell.to_ascii_lowercase().as_str(),
                    "true" | "false" | "yes" | "no"
                )
            {
                all_bool = false;
            }
        }

        let kind = if non_empty == 0 {
            ColumnKind::Empty
        } else if all_int {
            ColumnKind::Integer
        } else if all_float {
            ColumnKind::Float
        } else if all_bool {
            ColumnKind::Boolean
        } else {
            ColumnKind::Text
        };

        stats.push(ColumnStats {
            name: name.clone(),
            kind,
            non_empty,
            empty,
            min_len: if min_len == usize::MAX { 0 } else { min_len },
            max_len,
            min_num: if matches!(kind, ColumnKind::Integer | ColumnKind::Float) {
                min_num
            } else {
                None
            },
            max_num: if matches!(kind, ColumnKind::Integer | ColumnKind::Float) {
                max_num
            } else {
                None
            },
        });
    }

    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_common_delimiters() {
        assert_eq!(sniff_delimiter("a,b,c\n1,2,3\n"), ',');
        assert_eq!(sniff_delimiter("a\tb\tc\n1\t2\t3\n"), '\t');
        assert_eq!(sniff_delimiter("a;b;c\n1;2;3\n"), ';');
    }

    #[test]
    fn parses_quoted_fields_and_escaped_quotes() {
        let csv = "name,note,score\n\"Alice, A.\",\"likes \"\"rust\"\"\",42\n\"Bob\nJr\",ok,7.5\n";
        let table = parse_table(csv, None, 100);
        assert_eq!(table.headers, vec!["name", "note", "score"]);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0][0], "Alice, A.");
        assert_eq!(table.rows[0][1], "likes \"rust\"");
        assert_eq!(table.rows[1][0], "Bob\nJr");
        assert_eq!(table.stats[2].kind, ColumnKind::Float);
    }

    #[test]
    fn handles_ragged_and_truncated_rows_safely() {
        let csv = "a,b\n1\n2,3,4\n5,6\n";
        let table = parse_table(csv, Some(','), 2);
        assert_eq!(table.total_rows, 3);
        assert_eq!(table.ragged_rows, 2);
        assert!(table.truncated);
        assert_eq!(table.headers.len(), 3);
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[0], vec!["1", "", ""]);
        assert_eq!(table.rows[1], vec!["2", "3", "4"]);
    }

    #[test]
    fn handles_empty_csv() {
        let table = parse_csv("");
        assert!(table.headers.is_empty());
        assert!(table.rows.is_empty());
        assert_eq!(table.total_rows, 0);
    }

    #[test]
    fn paginates_and_exports_json_and_markdown() {
        let csv = "name,role\nAlice,eng\nBob,pm\nCarol,qa\nDave,ops\n";
        let p0 = parse_table_page(csv, Some(','), 0, 2);
        assert_eq!(p0.total_rows, 4);
        assert!(p0.truncated);
        assert_eq!(p0.rows.len(), 2);
        assert_eq!(p0.rows[0][0], "Alice");

        let p1 = parse_table_page(csv, Some(','), 1, 2);
        assert_eq!(p1.total_rows, 4);
        assert_eq!(p1.rows.len(), 2);
        assert_eq!(p1.rows[0][0], "Carol");
        assert_eq!(p1.rows[1][0], "Dave");

        let json = table_to_json(&p0);
        assert!(json.contains("\"name\": \"Alice\""));
        assert!(json.contains("\"role\": \"pm\""));

        let md = table_to_markdown(&p0);
        assert!(md.contains("| name | role |"));
        assert!(md.contains("| --- | --- |"));
        assert!(md.contains("| Alice | eng |"));
    }

    #[test]
    fn updates_csv_cell_with_quoting() {
        let csv = "name,role\nAlice,eng\nBob,pm\n";
        let updated = update_csv_cell(csv, ',', 0, 1, "senior, \"lead\"");
        assert_eq!(updated, "name,role\nAlice,\"senior, \"\"lead\"\"\"\nBob,pm\n");
        assert_eq!(update_csv_cell(csv, ',', 99, 0, "x"), csv);
    }
}
