use std::cmp::Ordering;
use std::collections::HashSet;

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
    /// Percentage of rows that are empty/null in this column (`0.0..=100.0`).
    pub null_pct: f64,
    /// Distinct non-empty values observed in this column.
    pub distinct_count: usize,
    pub min_len: usize,
    pub max_len: usize,
    pub min_num: Option<f64>,
    pub max_num: Option<f64>,
    pub sum_num: Option<f64>,
    pub avg_num: Option<f64>,
}

/// Global query specification for filtering, sorting, and header interpretation of tabular data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableQuery {
    /// Global case-insensitive substring filter matched against any cell in a row.
    pub global_filter: String,
    /// Per-column case-insensitive substring filters `(col_idx, needle)`, AND-ed together.
    pub column_filters: Vec<(usize, String)>,
    /// Optional global sort `(col_idx, ascending)`.
    pub sort: Option<(usize, bool)>,
    /// Whether row 0 is treated as headers (`false` keeps row 0 as data and generates `Col 1`, ...).
    pub has_header: bool,
}

impl Default for TableQuery {
    fn default() -> Self {
        Self {
            global_filter: String::new(),
            column_filters: Vec::new(),
            sort: None,
            has_header: true,
        }
    }
}

/// Parsed tabular data ready for UI display.
#[derive(Debug, Clone, PartialEq)]
pub struct TableData {
    pub delimiter: char,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Total data rows in the source table (before filtering/pagination).
    pub total_rows: usize,
    /// Total rows matching active filters (equals `total_rows` when unfiltered).
    pub filtered_rows: usize,
    pub ragged_rows: usize,
    pub truncated: bool,
    pub has_header: bool,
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
/// and ragged rows. Limits materialized rows to `max_rows` while counting `total_rows`
/// and computing full-dataset column statistics.
pub fn parse_table(text: &str, delimiter: Option<char>, max_rows: usize) -> TableData {
    parse_table_with_options(text, delimiter, true, Some(max_rows))
}

/// Parse CSV/TSV text with configurable `has_header` and optional `max_rows` cap (`None` = all rows).
pub fn parse_table_with_options(
    text: &str,
    delimiter: Option<char>,
    has_header: bool,
    max_rows: Option<usize>,
) -> TableData {
    let limit = max_rows.unwrap_or(usize::MAX);
    parse_table_page_internal(text, delimiter, has_header, 0, limit)
}

/// Convenience helper for CSV files.
pub fn parse_csv(text: &str) -> TableData {
    parse_table(text, Some(','), 5_000)
}

/// Convenience helper for TSV files.
pub fn parse_tsv(text: &str) -> TableData {
    parse_table(text, Some('\t'), 5_000)
}

/// Parse a specific 0-based page of CSV/TSV data rows while still counting `total_rows`,
/// `ragged_rows`, and full-dataset column statistics across the entire file.
pub fn parse_table_page(
    text: &str,
    delimiter: Option<char>,
    page: usize,
    rows_per_page: usize,
) -> TableData {
    parse_table_page_with_options(text, delimiter, true, page, rows_per_page)
}

/// Parse a specific 0-based page with configurable `has_header`.
pub fn parse_table_page_with_options(
    text: &str,
    delimiter: Option<char>,
    has_header: bool,
    page: usize,
    rows_per_page: usize,
) -> TableData {
    let rpp = rows_per_page.max(1);
    let skip_rows = page.saturating_mul(rpp);
    parse_table_page_internal(text, delimiter, has_header, skip_rows, rpp)
}

fn empty_table(delim: char, has_header: bool) -> TableData {
    TableData {
        delimiter: delim,
        headers: Vec::new(),
        rows: Vec::new(),
        total_rows: 0,
        filtered_rows: 0,
        ragged_rows: 0,
        truncated: false,
        has_header,
        stats: Vec::new(),
    }
}

fn parse_table_page_internal(
    text: &str,
    delimiter: Option<char>,
    has_header: bool,
    skip_rows: usize,
    max_rows: usize,
) -> TableData {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let delim = delimiter.unwrap_or_else(|| sniff_delimiter(clean));

    if clean.trim().is_empty() {
        return empty_table(delim, has_header);
    }

    let mut headers = Vec::new();
    let mut saw_first_record = false;
    let mut expected_cols = 0usize;
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;
    let mut stats_acc = Vec::new();

    parse_records_streaming_paged(
        clean,
        delim,
        has_header,
        skip_rows,
        max_rows,
        &mut headers,
        &mut saw_first_record,
        &mut expected_cols,
        &mut rows,
        &mut total_rows,
        &mut ragged_rows,
        &mut max_cols,
        &mut truncated,
        Some(&mut stats_acc),
    );

    if !saw_first_record {
        return empty_table(delim, has_header);
    }

    if has_header {
        while headers.len() < max_cols {
            headers.push(format!("Column {}", headers.len() + 1));
        }
    } else {
        headers = (1..=max_cols).map(|i| format!("Col {i}")).collect();
    }

    for row in &mut rows {
        row.resize(max_cols, String::new());
    }

    while stats_acc.len() < max_cols {
        stats_acc.push(ColumnStatsAcc {
            empty: total_rows,
            ..Default::default()
        });
    }

    let stats: Vec<ColumnStats> = headers
        .iter()
        .enumerate()
        .map(|(idx, name)| stats_acc[idx].finalize(name))
        .collect();

    let is_truncated = truncated || total_rows > rows.len();

    TableData {
        delimiter: delim,
        headers,
        rows,
        total_rows,
        filtered_rows: total_rows,
        ragged_rows,
        truncated: is_truncated,
        has_header,
        stats,
    }
}

/// Evaluate a `TableQuery` (global filter, per-column filters, global sort, header toggle)
/// across ALL rows of the table, compute column statistics over the full filtered dataset,
/// and return the requested page (`rows_per_page: None` returns all matching rows).
pub fn query_table(
    text: &str,
    delimiter: Option<char>,
    query: &TableQuery,
    page: usize,
    rows_per_page: Option<usize>,
) -> TableData {
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let delim = delimiter.unwrap_or_else(|| sniff_delimiter(clean));

    if clean.trim().is_empty() {
        return empty_table(delim, query.has_header);
    }

    let mut headers = Vec::new();
    let mut saw_first_record = false;
    let mut expected_cols = 0usize;
    let mut all_rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;

    parse_records_streaming_paged(
        clean,
        delim,
        query.has_header,
        0,
        usize::MAX,
        &mut headers,
        &mut saw_first_record,
        &mut expected_cols,
        &mut all_rows,
        &mut total_rows,
        &mut ragged_rows,
        &mut max_cols,
        &mut truncated,
        None,
    );

    if !saw_first_record {
        return empty_table(delim, query.has_header);
    }

    if query.has_header {
        while headers.len() < max_cols {
            headers.push(format!("Column {}", headers.len() + 1));
        }
    } else {
        headers = (1..=max_cols).map(|i| format!("Col {i}")).collect();
    }

    for row in &mut all_rows {
        row.resize(max_cols, String::new());
    }

    // Apply global & per-column filters across ALL rows.
    let global_needle = query.global_filter.trim().to_ascii_lowercase();
    let col_needles: Vec<(usize, String)> = query
        .column_filters
        .iter()
        .filter_map(|(col, f)| {
            let trimmed = f.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some((*col, trimmed.to_ascii_lowercase()))
            }
        })
        .collect();

    let mut filtered: Vec<Vec<String>> = if global_needle.is_empty() && col_needles.is_empty() {
        all_rows
    } else {
        all_rows
            .into_iter()
            .filter(|row| {
                if !global_needle.is_empty()
                    && !row
                        .iter()
                        .any(|cell| cell.to_ascii_lowercase().contains(&global_needle))
                {
                    return false;
                }
                for (col_idx, needle) in &col_needles {
                    let cell = row.get(*col_idx).map(String::as_str).unwrap_or("");
                    if !cell.to_ascii_lowercase().contains(needle) {
                        return false;
                    }
                }
                true
            })
            .collect()
    };

    // Apply global sort across ALL filtered rows before pagination.
    if let Some((sort_col, asc)) = query.sort
        && sort_col < max_cols
    {
        filtered.sort_by(|a, b| {
            let ca = a.get(sort_col).map(String::as_str).unwrap_or("");
            let cb = b.get(sort_col).map(String::as_str).unwrap_or("");
            let ord = compare_cells(ca, cb);
            if asc { ord } else { ord.reverse() }
        });
    }

    let filtered_rows = filtered.len();
    let stats = compute_column_stats(&headers, &filtered);

    let page_rows = match rows_per_page {
        Some(rpp) => {
            let rpp = rpp.max(1);
            let start = page.saturating_mul(rpp).min(filtered_rows);
            let end = start.saturating_add(rpp).min(filtered_rows);
            filtered[start..end].to_vec()
        }
        None => filtered,
    };

    let is_truncated = filtered_rows > page_rows.len();

    TableData {
        delimiter: delim,
        headers,
        rows: page_rows,
        total_rows,
        filtered_rows,
        ragged_rows,
        truncated: is_truncated,
        has_header: query.has_header,
        stats,
    }
}

/// Numeric-aware cell comparison used by global sorting.
pub fn compare_cells(a: &str, b: &str) -> Ordering {
    let a_trim = a.trim();
    let b_trim = b.trim();
    if let (Ok(na), Ok(nb)) = (a_trim.parse::<f64>(), b_trim.parse::<f64>())
        && na.is_finite()
        && nb.is_finite()
        && let Some(ord) = na.partial_cmp(&nb)
    {
        return ord;
    }
    a_trim
        .to_ascii_lowercase()
        .cmp(&b_trim.to_ascii_lowercase())
}

/// Export a parsed table as a pretty-printed JSON array of objects keyed by header name.
/// Emits typed JSON numbers, booleans, and nulls by default without a row cap.
pub fn table_to_json(table: &TableData) -> String {
    table_to_json_with_options(table, false, None)
}

/// Export a parsed table as a pretty-printed JSON array of objects with configurable
/// string preservation and optional `max_rows` limit (`None` = unlimited).
pub fn table_to_json_with_options(
    table: &TableData,
    preserve_strings: bool,
    max_rows: Option<usize>,
) -> String {
    let iter = table.rows.iter().take(max_rows.unwrap_or(usize::MAX));
    let items: Vec<serde_json::Value> = iter
        .map(|row| {
            let mut obj = serde_json::Map::with_capacity(table.headers.len());
            for (idx, header) in table.headers.iter().enumerate() {
                let raw = row.get(idx).map(String::as_str).unwrap_or("");
                let json_val = if preserve_strings {
                    serde_json::Value::String(raw.to_string())
                } else {
                    cell_to_typed_json(raw)
                };
                obj.insert(header.clone(), json_val);
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
}

/// Parse raw CSV/TSV text directly to typed JSON (with optional `max_rows` limit; `None` = no cap).
pub fn csv_to_json(
    text: &str,
    delimiter: Option<char>,
    has_header: bool,
    preserve_strings: bool,
    max_rows: Option<usize>,
) -> String {
    let table = parse_table_with_options(text, delimiter, has_header, max_rows);
    table_to_json_with_options(&table, preserve_strings, max_rows)
}

fn cell_to_typed_json(raw: &str) -> serde_json::Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
        return serde_json::Value::Null;
    }
    if trimmed.eq_ignore_ascii_case("true") {
        return serde_json::Value::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return serde_json::Value::Bool(false);
    }
    // Preserve leading-zero identifiers like ZIP codes ("01234") as strings.
    let has_leading_zero_int = {
        let unsigned = trimmed.strip_prefix('-').unwrap_or(trimmed);
        unsigned.len() > 1 && unsigned.starts_with('0') && unsigned.as_bytes()[1].is_ascii_digit()
    };
    if !has_leading_zero_int {
        if let Ok(n) = trimmed.parse::<i64>() {
            return serde_json::Value::Number(n.into());
        }
        if let Ok(f) = trimmed.parse::<f64>()
            && f.is_finite()
            && let Some(num) = serde_json::Number::from_f64(f)
        {
            return serde_json::Value::Number(num);
        }
    }
    serde_json::Value::String(raw.to_string())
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

/// Export a `TableData` (such as a filtered/sorted result) to RFC 4180 CSV/TSV text.
pub fn export_filtered_csv(table: &TableData, delimiter: Option<char>) -> String {
    let delim = delimiter.unwrap_or(table.delimiter);
    let mut out = String::new();
    let mut wrote_any = false;
    if table.has_header && !table.headers.is_empty() {
        push_csv_record(&mut out, &table.headers, delim);
        wrote_any = true;
    }
    for row in &table.rows {
        if wrote_any {
            out.push('\n');
        }
        push_csv_record(&mut out, row, delim);
        wrote_any = true;
    }
    if wrote_any {
        out.push('\n');
    }
    out
}

/// Apply `query` across all rows of `text` and export the full filtered/sorted table as CSV/TSV.
pub fn export_filtered_csv_from_text(
    text: &str,
    delimiter: Option<char>,
    query: &TableQuery,
) -> String {
    let table = query_table(text, delimiter, query, 0, None);
    export_filtered_csv(&table, delimiter)
}

struct ParsedCsvDoc {
    bom: &'static str,
    line_ending: &'static str,
    trailing_newline: bool,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    has_headers: bool,
}

fn parse_csv_doc_for_edit(text: &str, delimiter: char) -> ParsedCsvDoc {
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
    let mut expected_cols = 0usize;
    let mut rows = Vec::new();
    let mut total_rows = 0usize;
    let mut ragged_rows = 0usize;
    let mut max_cols = 0usize;
    let mut truncated = false;

    parse_records_streaming_paged(
        clean,
        delimiter,
        true,
        0,
        usize::MAX,
        &mut headers,
        &mut has_headers,
        &mut expected_cols,
        &mut rows,
        &mut total_rows,
        &mut ragged_rows,
        &mut max_cols,
        &mut truncated,
        None,
    );

    ParsedCsvDoc {
        bom,
        line_ending,
        trailing_newline,
        headers,
        rows,
        has_headers,
    }
}

fn serialize_csv_doc(doc: &ParsedCsvDoc, delimiter: char) -> String {
    let mut out = String::new();
    out.push_str(doc.bom);
    if doc.has_headers {
        push_csv_record(&mut out, &doc.headers, delimiter);
        for row in &doc.rows {
            out.push_str(doc.line_ending);
            push_csv_record(&mut out, row, delimiter);
        }
        if doc.trailing_newline {
            out.push_str(doc.line_ending);
        }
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
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers {
        return text.to_string();
    }

    if let Some(target_row) = doc.rows.get_mut(row_idx) {
        if col_idx >= target_row.len() {
            target_row.resize(col_idx + 1, String::new());
        }
        target_row[col_idx] = new_val.to_string();
    } else {
        return text.to_string();
    }

    serialize_csv_doc(&doc, delimiter)
}

/// Insert a new data row at `row_idx` (clamped to `rows.len()`, so passing `usize::MAX` appends).
pub fn insert_csv_row(text: &str, delimiter: char, row_idx: usize, values: &[String]) -> String {
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers {
        return text.to_string();
    }

    let col_count = doc.headers.len().max(values.len());
    let mut new_row = values.to_vec();
    new_row.resize(col_count, String::new());
    let pos = row_idx.min(doc.rows.len());
    doc.rows.insert(pos, new_row);
    serialize_csv_doc(&doc, delimiter)
}

/// Delete data row `row_idx` (`0` = first data row after header). Returns original text if out of range.
pub fn delete_csv_row(text: &str, delimiter: char, row_idx: usize) -> String {
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers || row_idx >= doc.rows.len() {
        return text.to_string();
    }
    doc.rows.remove(row_idx);
    serialize_csv_doc(&doc, delimiter)
}

/// Insert a new column at `col_idx` (clamped to `headers.len()`) with `header` and `default_val`.
pub fn insert_csv_column(
    text: &str,
    delimiter: char,
    col_idx: usize,
    header: &str,
    default_val: &str,
) -> String {
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers {
        return text.to_string();
    }
    let pos = col_idx.min(doc.headers.len());
    doc.headers.insert(pos, header.to_string());
    for row in &mut doc.rows {
        if row.len() < pos {
            row.resize(pos, String::new());
        }
        row.insert(pos, default_val.to_string());
    }
    serialize_csv_doc(&doc, delimiter)
}

/// Delete column `col_idx` from the header and every data row. Returns original text if out of range.
pub fn delete_csv_column(text: &str, delimiter: char, col_idx: usize) -> String {
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers || col_idx >= doc.headers.len() {
        return text.to_string();
    }
    doc.headers.remove(col_idx);
    for row in &mut doc.rows {
        if col_idx < row.len() {
            row.remove(col_idx);
        }
    }
    serialize_csv_doc(&doc, delimiter)
}

/// Rename header column `col_idx`. Returns original text if out of range.
pub fn rename_csv_header(text: &str, delimiter: char, col_idx: usize, new_name: &str) -> String {
    let mut doc = parse_csv_doc_for_edit(text, delimiter);
    if !doc.has_headers || col_idx >= doc.headers.len() {
        return text.to_string();
    }
    doc.headers[col_idx] = new_name.to_string();
    serialize_csv_doc(&doc, delimiter)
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

const MAX_DISTINCT_TRACKED: usize = 250_000;

struct ColumnStatsAcc {
    non_empty: usize,
    empty: usize,
    min_len: usize,
    max_len: usize,
    all_int: bool,
    all_float: bool,
    all_bool: bool,
    min_num: Option<f64>,
    max_num: Option<f64>,
    sum_num: f64,
    num_count: usize,
    distinct: HashSet<String>,
}

impl Default for ColumnStatsAcc {
    fn default() -> Self {
        Self {
            non_empty: 0,
            empty: 0,
            min_len: usize::MAX,
            max_len: 0,
            all_int: true,
            all_float: true,
            all_bool: true,
            min_num: None,
            max_num: None,
            sum_num: 0.0,
            num_count: 0,
            distinct: HashSet::new(),
        }
    }
}

impl ColumnStatsAcc {
    fn observe(&mut self, raw: &str) {
        let cell = raw.trim();
        if cell.is_empty() {
            self.empty += 1;
            return;
        }
        self.non_empty += 1;
        if self.distinct.len() < MAX_DISTINCT_TRACKED {
            self.distinct.insert(cell.to_string());
        }
        let len = cell.chars().count();
        self.min_len = self.min_len.min(len);
        self.max_len = self.max_len.max(len);

        if self.all_int && cell.parse::<i64>().is_err() {
            self.all_int = false;
        }
        if self.all_float {
            if let Ok(n) = cell.parse::<f64>() {
                if n.is_finite() {
                    self.min_num = Some(self.min_num.map_or(n, |cur| cur.min(n)));
                    self.max_num = Some(self.max_num.map_or(n, |cur| cur.max(n)));
                    self.sum_num += n;
                    self.num_count += 1;
                } else {
                    self.all_float = false;
                }
            } else {
                self.all_float = false;
            }
        }
        if self.all_bool
            && !matches!(
                cell.to_ascii_lowercase().as_str(),
                "true" | "false" | "yes" | "no"
            )
        {
            self.all_bool = false;
        }
    }

    fn observe_empty(&mut self) {
        self.empty += 1;
    }

    fn finalize(&self, name: &str) -> ColumnStats {
        let kind = if self.non_empty == 0 {
            ColumnKind::Empty
        } else if self.all_int {
            ColumnKind::Integer
        } else if self.all_float {
            ColumnKind::Float
        } else if self.all_bool {
            ColumnKind::Boolean
        } else {
            ColumnKind::Text
        };

        let total = self.non_empty + self.empty;
        let null_pct = if total == 0 {
            0.0
        } else {
            (self.empty as f64 / total as f64) * 100.0
        };
        let is_numeric = matches!(kind, ColumnKind::Integer | ColumnKind::Float);
        let sum_num = if is_numeric && self.num_count > 0 {
            Some(self.sum_num)
        } else {
            None
        };
        let avg_num = if is_numeric && self.num_count > 0 {
            Some(self.sum_num / self.num_count as f64)
        } else {
            None
        };

        ColumnStats {
            name: name.to_string(),
            kind,
            non_empty: self.non_empty,
            empty: self.empty,
            null_pct,
            distinct_count: self.distinct.len(),
            min_len: if self.min_len == usize::MAX {
                0
            } else {
                self.min_len
            },
            max_len: self.max_len,
            min_num: if is_numeric { self.min_num } else { None },
            max_num: if is_numeric { self.max_num } else { None },
            sum_num,
            avg_num,
        }
    }
}

/// Streaming CSV/TSV record parser that only materializes `headers` plus up to `max_rows` data
/// rows in memory while accurately counting `total_rows`, `ragged_rows`, `max_cols`, and
/// optionally accumulating full-dataset `ColumnStats`.
#[allow(clippy::too_many_arguments)]
fn parse_records_streaming_paged(
    text: &str,
    delim: char,
    has_header_row: bool,
    skip_rows: usize,
    max_rows: usize,
    headers: &mut Vec<String>,
    saw_first_record: &mut bool,
    expected_cols: &mut usize,
    rows: &mut Vec<Vec<String>>,
    total_rows: &mut usize,
    ragged_rows: &mut usize,
    max_cols: &mut usize,
    truncated: &mut bool,
    mut stats_acc: Option<&mut Vec<ColumnStatsAcc>>,
) {
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut field_has_content = false;
    let mut row_cols = 0usize;

    let mut chars = text.chars().peekable();
    let mut capturing = if has_header_row {
        true
    } else {
        skip_rows == 0 && max_rows > 0
    };
    let collect_stats = stats_acc.is_some();

    let observe_cell = |col_idx: usize,
                        val: &str,
                        prev_rows: usize,
                        stats_acc: &mut Option<&mut Vec<ColumnStatsAcc>>| {
        if let Some(accs) = stats_acc.as_deref_mut() {
            while accs.len() <= col_idx {
                accs.push(ColumnStatsAcc {
                    empty: prev_rows,
                    ..Default::default()
                });
            }
            accs[col_idx].observe(val);
        }
    };

    let finish_row = |row: &mut Vec<String>,
                      field: &mut String,
                      row_cols: &mut usize,
                      headers: &mut Vec<String>,
                      saw_first_record: &mut bool,
                      expected_cols: &mut usize,
                      rows: &mut Vec<Vec<String>>,
                      total_rows: &mut usize,
                      ragged_rows: &mut usize,
                      max_cols: &mut usize,
                      truncated: &mut bool,
                      capturing: &mut bool,
                      stats_acc: &mut Option<&mut Vec<ColumnStatsAcc>>| {
        let col_idx = *row_cols;
        *row_cols += 1;

        if has_header_row && !*saw_first_record {
            row.push(std::mem::take(field));
            *headers = std::mem::take(row);
            *expected_cols = headers.len();
            *max_cols = *expected_cols;
            *saw_first_record = true;
            *capturing = skip_rows == 0 && rows.len() < max_rows;
        } else {
            let row_index = *total_rows;
            if !*saw_first_record {
                *saw_first_record = true;
                *expected_cols = *row_cols;
            }
            observe_cell(col_idx, field, row_index, stats_acc);
            if let Some(accs) = stats_acc.as_deref_mut() {
                for acc in accs.iter_mut().skip(*row_cols) {
                    acc.observe_empty();
                }
            }

            *total_rows += 1;
            if *row_cols != *expected_cols {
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
        let need_field = capturing || (collect_stats && (*saw_first_record || !has_header_row));
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    let _ = chars.next();
                    if need_field {
                        field.push('"');
                    }
                } else {
                    in_quotes = false;
                }
            } else if need_field {
                field.push(ch);
            }
            continue;
        }

        if ch == '"' && !field_has_content && field.is_empty() {
            in_quotes = true;
            field_has_content = true;
        } else if ch == delim {
            if !has_header_row || *saw_first_record {
                observe_cell(row_cols, &field, *total_rows, &mut stats_acc);
            }
            if capturing {
                row.push(std::mem::take(&mut field));
            } else {
                field.clear();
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
                    saw_first_record,
                    expected_cols,
                    rows,
                    total_rows,
                    ragged_rows,
                    max_cols,
                    truncated,
                    &mut capturing,
                    &mut stats_acc,
                );
                field_has_content = false;
            }
        } else {
            if need_field {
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
            saw_first_record,
            expected_cols,
            rows,
            total_rows,
            ragged_rows,
            max_cols,
            truncated,
            &mut capturing,
            &mut stats_acc,
        );
    }
}

/// Compute column statistics across a slice of rows.
pub fn compute_column_stats(headers: &[String], rows: &[Vec<String>]) -> Vec<ColumnStats> {
    let mut accs: Vec<ColumnStatsAcc> = (0..headers.len())
        .map(|_| ColumnStatsAcc::default())
        .collect();
    for row in rows {
        for (col_idx, acc) in accs.iter_mut().enumerate() {
            let cell = row.get(col_idx).map(String::as_str).unwrap_or("");
            acc.observe(cell);
        }
    }
    headers
        .iter()
        .enumerate()
        .map(|(idx, name)| accs[idx].finalize(name))
        .collect()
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
        // Full-dataset stats cover row 3 ("5,6") even though only 2 rows were materialized.
        assert_eq!(table.stats[0].non_empty, 3);
        assert_eq!(table.stats[0].sum_num, Some(8.0));
        assert_eq!(table.stats[1].empty, 1);
        assert_eq!(table.stats[2].empty, 2);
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
        // Full dataset stats on page 0 still count all 4 rows.
        assert_eq!(p0.stats[0].distinct_count, 4);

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
        assert_eq!(
            updated,
            "name,role\nAlice,\"senior, \"\"lead\"\"\"\nBob,pm\n"
        );
        assert_eq!(update_csv_cell(csv, ',', 99, 0, "x"), csv);
    }

    #[test]
    fn supports_no_header_mode() {
        let csv = "Alice,10\nBob,20\nCarol,30\n";
        let table = parse_table_with_options(csv, Some(','), false, None);
        assert!(!table.has_header);
        assert_eq!(table.headers, vec!["Col 1", "Col 2"]);
        assert_eq!(table.total_rows, 3);
        assert_eq!(table.rows[0], vec!["Alice", "10"]);
        assert_eq!(table.stats[1].sum_num, Some(60.0));
        assert_eq!(table.stats[1].avg_num, Some(20.0));
    }

    #[test]
    fn global_filter_column_filter_sort_and_pagination_across_all_rows() {
        let csv = "\
name,dept,score
Alice,eng,20
Bob,ops,5
Carol,eng,100
Dave,eng,3
Eve,sales,50
";
        let query = TableQuery {
            global_filter: String::new(),
            column_filters: vec![(1, "eng".to_string())],
            sort: Some((2, true)),
            has_header: true,
        };
        let p0 = query_table(csv, Some(','), &query, 0, Some(2));
        assert_eq!(p0.total_rows, 5);
        assert_eq!(p0.filtered_rows, 3);
        assert!(p0.truncated);
        assert_eq!(p0.rows.len(), 2);
        // Numeric sort across all 3 eng rows: Dave (3), Alice (20), Carol (100).
        assert_eq!(p0.rows[0][0], "Dave");
        assert_eq!(p0.rows[1][0], "Alice");
        // Stats reflect full filtered dataset (3 eng rows: 3 + 20 + 100 = 123).
        assert_eq!(p0.stats[2].min_num, Some(3.0));
        assert_eq!(p0.stats[2].max_num, Some(100.0));
        assert_eq!(p0.stats[2].sum_num, Some(123.0));
        assert!((p0.stats[2].avg_num.unwrap() - 41.0).abs() < 1e-9);

        let p1 = query_table(csv, Some(','), &query, 1, Some(2));
        assert_eq!(p1.rows.len(), 1);
        assert_eq!(p1.rows[0][0], "Carol");
    }

    #[test]
    fn computes_null_pct_distinct_sum_avg_stats() {
        let csv = "id,val\n1,10\n2,\n3,20\n4,10\n";
        let table = parse_table(csv, Some(','), 100);
        let val_stats = &table.stats[1];
        assert_eq!(val_stats.non_empty, 3);
        assert_eq!(val_stats.empty, 1);
        assert!((val_stats.null_pct - 25.0).abs() < 1e-9);
        assert_eq!(val_stats.distinct_count, 2);
        assert_eq!(val_stats.min_num, Some(10.0));
        assert_eq!(val_stats.max_num, Some(20.0));
        assert_eq!(val_stats.sum_num, Some(40.0));
        assert!((val_stats.avg_num.unwrap() - (40.0 / 3.0)).abs() < 1e-9);
    }

    #[test]
    fn exports_typed_json_or_preserved_strings_without_5000_row_cap() {
        let csv = "name,age,ratio,active,zip,missing\nAlice,30,1.5,true,01234,\nBob,25,2.0,false,90210,null\n";
        let table = parse_table_with_options(csv, Some(','), true, None);

        let typed_str = table_to_json(&table);
        let typed: serde_json::Value = serde_json::from_str(&typed_str).expect("valid json");
        assert_eq!(typed[0]["age"], 30);
        assert_eq!(typed[0]["ratio"], 1.5);
        assert_eq!(typed[0]["active"], true);
        assert_eq!(typed[0]["zip"], "01234");
        assert!(typed[0]["missing"].is_null());
        assert!(typed[1]["missing"].is_null());

        let raw_str = table_to_json_with_options(&table, true, Some(1));
        let raw_val: serde_json::Value = serde_json::from_str(&raw_str).expect("valid json");
        assert_eq!(raw_val.as_array().unwrap().len(), 1);
        assert_eq!(raw_val[0]["age"], "30");
        assert_eq!(raw_val[0]["active"], "true");
    }

    #[test]
    fn csv_crud_helpers_and_filtered_export() {
        let csv = "name,role\nAlice,eng\nBob,pm\n";

        let with_row = insert_csv_row(csv, ',', 1, &["Carol".into(), "qa".into()]);
        assert_eq!(with_row, "name,role\nAlice,eng\nCarol,qa\nBob,pm\n");

        let without_row = delete_csv_row(&with_row, ',', 1);
        assert_eq!(without_row, csv);

        let with_col = insert_csv_column(csv, ',', 1, "team", "core");
        assert_eq!(with_col, "name,team,role\nAlice,core,eng\nBob,core,pm\n");

        let renamed = rename_csv_header(&with_col, ',', 1, "squad");
        assert_eq!(renamed, "name,squad,role\nAlice,core,eng\nBob,core,pm\n");

        let without_col = delete_csv_column(&renamed, ',', 1);
        assert_eq!(without_col, csv);

        let q = TableQuery {
            global_filter: "bob".to_string(),
            ..TableQuery::default()
        };
        let exported = export_filtered_csv_from_text(csv, Some(','), &q);
        assert_eq!(exported, "name,role\nBob,pm\n");
    }
}
