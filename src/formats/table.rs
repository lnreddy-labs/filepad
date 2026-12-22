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
            *capturing = rows.len() < max_rows;
        } else {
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
                *capturing = rows.len() < max_rows;
            } else {
                field.clear();
                row.clear();
                *truncated = true;
            }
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
}
