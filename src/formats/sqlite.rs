use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params};

/// Paginated slice of a SQLite table query result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteTablePage {
    pub table_name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub page: usize,
    pub rows_per_page: usize,
}

/// Column definition from `PRAGMA table_info`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteColumnInfo {
    pub cid: i64,
    pub name: String,
    pub col_type: String,
    pub not_null: bool,
    pub default_value: Option<String>,
    /// 0 if not part of primary key, otherwise 1-based position in primary key.
    pub pk: i64,
}

/// Foreign key constraint from `PRAGMA foreign_key_list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteForeignKey {
    pub id: i64,
    pub seq: i64,
    pub target_table: String,
    pub from_col: String,
    pub to_col: String,
    pub on_update: String,
    pub on_delete: String,
}

/// Full schema metadata for a single user table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteTableSchema {
    pub name: String,
    pub sql: Option<String>,
    pub columns: Vec<SqliteColumnInfo>,
    pub foreign_keys: Vec<SqliteForeignKey>,
}

/// Metadata for a SQLite view, index, or trigger from `sqlite_master`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteSchemaObject {
    pub name: String,
    pub table_name: String,
    pub sql: Option<String>,
}

/// Full database schema catalog (tables, views, indexes, triggers).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SqliteSchemaInfo {
    pub tables: Vec<SqliteTableSchema>,
    pub views: Vec<SqliteSchemaObject>,
    pub indexes: Vec<SqliteSchemaObject>,
    pub triggers: Vec<SqliteSchemaObject>,
}

/// Result of executing an interactive read-only SQL query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_returned: usize,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub error: Option<String>,
}

impl SqliteQueryResult {
    pub fn to_csv(&self) -> String {
        sqlite_result_to_csv(&self.columns, &self.rows)
    }

    pub fn to_json(&self) -> String {
        sqlite_result_to_json(&self.columns, &self.rows)
    }

    pub fn to_markdown(&self) -> String {
        sqlite_result_to_markdown(&self.columns, &self.rows)
    }
}

/// Query options for sorted/filtered SQLite table browsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteTableQuery {
    pub sort_col: Option<String>,
    pub sort_asc: bool,
    /// Specific column to filter; if `None` and `filter_text` is non-empty, filters across all columns.
    pub filter_col: Option<String>,
    pub filter_text: String,
    /// Skip `SELECT COUNT(*)` for instant pagination on huge tables.
    pub skip_exact_count: bool,
}

impl Default for SqliteTableQuery {
    fn default() -> Self {
        Self {
            sort_col: None,
            sort_asc: true,
            filter_col: None,
            filter_text: String::new(),
            skip_exact_count: false,
        }
    }
}

/// Paginated slice returned by `query_sqlite_table_filtered`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqliteFilteredTablePage {
    pub table_name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// `None` when `skip_exact_count` is enabled.
    pub total_rows: Option<usize>,
    /// True if at least one more row exists beyond this page.
    pub has_more: bool,
    pub page: usize,
    pub rows_per_page: usize,
}

impl SqliteFilteredTablePage {
    pub fn to_csv(&self) -> String {
        sqlite_result_to_csv(&self.columns, &self.rows)
    }

    pub fn to_json(&self) -> String {
        sqlite_result_to_json(&self.columns, &self.rows)
    }

    pub fn to_markdown(&self) -> String {
        sqlite_result_to_markdown(&self.columns, &self.rows)
    }
}

fn open_read_only(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Failed to open SQLite database: {}", path.display()))?;
    conn.execute_batch("PRAGMA query_only = ON;")
        .context("Failed to enforce PRAGMA query_only = ON")?;
    Ok(conn)
}

fn format_value_ref(val: ValueRef<'_>) -> String {
    match val {
        ValueRef::Null => "NULL".to_string(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(f) => f.to_string(),
        ValueRef::Text(b) => String::from_utf8_lossy(b).into_owned(),
        ValueRef::Blob(b) => format!("<blob {} B>", b.len()),
    }
}

/// List user table names in a SQLite database opened strictly read-only.
pub fn list_sqlite_tables(path: &Path) -> Result<Vec<String>> {
    let conn = open_read_only(path)?;
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    let mut tables = Vec::new();
    for r in rows {
        tables.push(r?);
    }
    Ok(tables)
}

/// Inspect full database schema: tables (with `PRAGMA table_info` and `PRAGMA foreign_key_list`),
/// views, indexes, triggers, and their `CREATE` DDL statements.
pub fn inspect_sqlite_schema(path: &Path) -> Result<SqliteSchemaInfo> {
    let conn = open_read_only(path)?;
    let mut info = SqliteSchemaInfo::default();

    let mut stmt = conn.prepare(
        "SELECT type, name, tbl_name, sql \
         FROM sqlite_master \
         WHERE name NOT LIKE 'sqlite_%' \
         ORDER BY type, name",
    )?;

    let entries = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;

    let mut raw_tables = Vec::new();
    for entry in entries {
        let (obj_type, name, tbl_name, sql) = entry?;
        match obj_type.as_str() {
            "table" => raw_tables.push((name, sql)),
            "view" => info.views.push(SqliteSchemaObject {
                name,
                table_name: tbl_name,
                sql,
            }),
            "index" => info.indexes.push(SqliteSchemaObject {
                name,
                table_name: tbl_name,
                sql,
            }),
            "trigger" => info.triggers.push(SqliteSchemaObject {
                name,
                table_name: tbl_name,
                sql,
            }),
            _ => {}
        }
    }

    for (table_name, sql) in raw_tables {
        let quoted = quote_ident(&table_name);

        let mut col_stmt = conn.prepare(&format!("PRAGMA table_info({quoted})"))?;
        let col_rows = col_stmt.query_map([], |row| {
            Ok(SqliteColumnInfo {
                cid: row.get::<_, i64>(0)?,
                name: row.get::<_, String>(1)?,
                col_type: row.get::<_, String>(2)?,
                not_null: row.get::<_, i64>(3)? != 0,
                default_value: row.get::<_, Option<String>>(4)?,
                pk: row.get::<_, i64>(5)?,
            })
        })?;
        let mut columns = Vec::new();
        for c in col_rows {
            columns.push(c?);
        }

        let mut fk_stmt = conn.prepare(&format!("PRAGMA foreign_key_list({quoted})"))?;
        let fk_rows = fk_stmt.query_map([], |row| {
            Ok(SqliteForeignKey {
                id: row.get::<_, i64>(0)?,
                seq: row.get::<_, i64>(1)?,
                target_table: row.get::<_, String>(2)?,
                from_col: row.get::<_, String>(3)?,
                to_col: row.get::<_, Option<String>>(4)?.unwrap_or_default(),
                on_update: row.get::<_, String>(5)?,
                on_delete: row.get::<_, String>(6)?,
            })
        })?;
        let mut foreign_keys = Vec::new();
        for fk in fk_rows {
            foreign_keys.push(fk?);
        }

        info.tables.push(SqliteTableSchema {
            name: table_name,
            sql,
            columns,
            foreign_keys,
        });
    }

    Ok(info)
}

/// Query a single page of rows from `table_name` in a read-only SQLite database.
pub fn query_sqlite_table_page(
    path: &Path,
    table_name: &str,
    page: usize,
    rows_per_page: usize,
) -> Result<SqliteTablePage> {
    let conn = open_read_only(path)?;
    let rpp = rows_per_page.max(1);
    let quoted = quote_ident(table_name);

    let count_sql = format!("SELECT COUNT(*) FROM {quoted}");
    let total_rows: usize = conn
        .query_row(&count_sql, [], |row| row.get::<_, i64>(0))
        .unwrap_or(0)
        .max(0) as usize;

    let sql = format!("SELECT * FROM {quoted} LIMIT ?1 OFFSET ?2");
    let mut stmt = conn.prepare(&sql)?;
    let columns: Vec<String> = stmt.column_names().map(ToOwned::to_owned).collect();
    let col_count = columns.len();

    let offset = page.saturating_mul(rpp) as i64;
    let limit = rpp as i64;
    let rows_iter = stmt.query_map(params![limit, offset], |row| {
        let mut vals = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            vals.push(format_value_ref(row.get_ref(idx)?));
        }
        Ok(vals)
    })?;

    let mut rows = Vec::new();
    for r in rows_iter {
        rows.push(r?);
    }

    Ok(SqliteTablePage {
        table_name: table_name.to_string(),
        columns,
        rows,
        total_rows,
        page,
        rows_per_page: rpp,
    })
}

/// Query a SQLite table or view with safe identifier quoting, optional `ORDER BY`,
/// parameterized `LIKE` filtering (single-column or all-column), and optional
/// `skip_exact_count` fast path for very large tables.
pub fn query_sqlite_table_filtered(
    path: &Path,
    table_name: &str,
    query: &SqliteTableQuery,
    page: usize,
    rows_per_page: usize,
) -> Result<SqliteFilteredTablePage> {
    let conn = open_read_only(path)?;
    let rpp = rows_per_page.max(1);
    let quoted_table = quote_ident(table_name);

    // Discover columns safely (works for both tables and views).
    let columns: Vec<String> = {
        let probe_sql = format!("SELECT * FROM {quoted_table} LIMIT 0");
        let stmt = conn.prepare(&probe_sql)?;
        stmt.column_names().map(ToOwned::to_owned).collect()
    };

    let filter_trimmed = query.filter_text.trim();
    let mut where_clause = String::new();
    let mut like_pattern: Option<String> = None;

    if !filter_trimmed.is_empty() && !columns.is_empty() {
        let escaped = escape_like_pattern(filter_trimmed);
        let pattern = format!("%{escaped}%");
        if let Some(col) = query.filter_col.as_deref() {
            if columns.iter().any(|c| c == col) {
                where_clause = format!(
                    " WHERE CAST({} AS TEXT) LIKE ?1 ESCAPE '\\'",
                    quote_ident(col)
                );
                like_pattern = Some(pattern);
            }
        } else {
            let preds: Vec<String> = columns
                .iter()
                .map(|c| format!("CAST({} AS TEXT) LIKE ?1 ESCAPE '\\'", quote_ident(c)))
                .collect();
            where_clause = format!(" WHERE ({})", preds.join(" OR "));
            like_pattern = Some(pattern);
        }
    }

    let order_clause = match query.sort_col.as_deref() {
        Some(col) if columns.iter().any(|c| c == col) => {
            let dir = if query.sort_asc { "ASC" } else { "DESC" };
            format!(" ORDER BY {} {dir}", quote_ident(col))
        }
        _ => String::new(),
    };

    let total_rows = if query.skip_exact_count {
        None
    } else {
        let count_sql = format!("SELECT COUNT(*) FROM {quoted_table}{where_clause}");
        let count: i64 = if let Some(pat) = like_pattern.as_deref() {
            conn.query_row(&count_sql, params![pat], |row| row.get(0))?
        } else {
            conn.query_row(&count_sql, [], |row| row.get(0))?
        };
        Some(count.max(0) as usize)
    };

    let offset = page.saturating_mul(rpp) as i64;
    let fetch_limit = (rpp + 1) as i64;
    let col_count = columns.len();

    let mut rows = Vec::with_capacity(rpp);
    let mut has_more = false;

    if let Some(pat) = like_pattern.as_deref() {
        let sql =
            format!("SELECT * FROM {quoted_table}{where_clause}{order_clause} LIMIT ?2 OFFSET ?3");
        let mut stmt = conn.prepare(&sql)?;
        let mut cursor = stmt.query(params![pat, fetch_limit, offset])?;
        while let Some(row) = cursor.next()? {
            if rows.len() >= rpp {
                has_more = true;
                break;
            }
            let mut vals = Vec::with_capacity(col_count);
            for idx in 0..col_count {
                vals.push(format_value_ref(row.get_ref(idx)?));
            }
            rows.push(vals);
        }
    } else {
        let sql = format!("SELECT * FROM {quoted_table}{order_clause} LIMIT ?1 OFFSET ?2");
        let mut stmt = conn.prepare(&sql)?;
        let mut cursor = stmt.query(params![fetch_limit, offset])?;
        while let Some(row) = cursor.next()? {
            if rows.len() >= rpp {
                has_more = true;
                break;
            }
            let mut vals = Vec::with_capacity(col_count);
            for idx in 0..col_count {
                vals.push(format_value_ref(row.get_ref(idx)?));
            }
            rows.push(vals);
        }
    }

    Ok(SqliteFilteredTablePage {
        table_name: table_name.to_string(),
        columns,
        rows,
        total_rows,
        has_more,
        page,
        rows_per_page: rpp,
    })
}

/// Execute an ad-hoc read-only SQL query against `path`.
/// Opens with `SQLITE_OPEN_READ_ONLY` AND enforces `PRAGMA query_only = ON` so write statements
/// are always rejected safely.
pub fn execute_sqlite_query(path: &Path, sql: &str, max_rows: usize) -> SqliteQueryResult {
    let started = Instant::now();
    let trimmed = sql.trim();
    if trimmed.is_empty() {
        return SqliteQueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            total_returned: 0,
            truncated: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some("SQL query is empty.".to_string()),
        };
    }

    match execute_sqlite_query_inner(path, trimmed, max_rows.max(1)) {
        Ok((columns, rows, truncated)) => {
            let total_returned = rows.len();
            SqliteQueryResult {
                columns,
                rows,
                total_returned,
                truncated,
                elapsed_ms: started.elapsed().as_millis() as u64,
                error: None,
            }
        }
        Err(err) => SqliteQueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            total_returned: 0,
            truncated: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
            error: Some(err.to_string()),
        },
    }
}

fn execute_sqlite_query_inner(
    path: &Path,
    sql: &str,
    max_rows: usize,
) -> Result<(Vec<String>, Vec<Vec<String>>, bool)> {
    let conn = open_read_only(path)?;
    let mut stmt = conn.prepare(sql)?;
    let columns: Vec<String> = stmt.column_names().map(ToOwned::to_owned).collect();
    let col_count = columns.len();

    let mut rows = Vec::new();
    let mut truncated = false;
    let mut cursor = stmt.query([])?;

    while let Some(row) = cursor.next()? {
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        let mut vals = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            vals.push(format_value_ref(row.get_ref(idx)?));
        }
        rows.push(vals);
    }

    Ok((columns, rows, truncated))
}

/// Read raw bytes of a cell (typically a BLOB) from `table_name` for Hex inspection.
///
/// Treats `rowid_or_offset` as a 0-based row offset (`LIMIT 1 OFFSET ?1`), falling back to
/// `WHERE rowid = ?1` if the offset yields no row (e.g., when a sparse `rowid` is passed).
pub fn read_sqlite_blob(
    path: &Path,
    table_name: &str,
    rowid_or_offset: i64,
    col_name: &str,
) -> Result<Option<Vec<u8>>> {
    let conn = open_read_only(path)?;
    let quoted_table = quote_ident(table_name);
    let quoted_col = quote_ident(col_name);

    if rowid_or_offset >= 0 {
        let offset_sql = format!("SELECT {quoted_col} FROM {quoted_table} LIMIT 1 OFFSET ?1");
        let mut stmt = conn.prepare(&offset_sql)?;
        let mut cursor = stmt.query(params![rowid_or_offset])?;
        if let Some(row) = cursor.next()? {
            return Ok(extract_raw_cell_bytes(row.get_ref(0)?));
        }
    }

    // Fallback: try direct rowid lookup (ignored gracefully for WITHOUT ROWID tables).
    let rowid_sql = format!("SELECT {quoted_col} FROM {quoted_table} WHERE rowid = ?1");
    if let Ok(mut stmt) = conn.prepare(&rowid_sql)
        && let Ok(mut cursor) = stmt.query(params![rowid_or_offset])
        && let Ok(Some(row)) = cursor.next()
    {
        return Ok(extract_raw_cell_bytes(row.get_ref(0)?));
    }

    Ok(None)
}

/// Explicitly read raw cell bytes by SQLite `rowid`.
pub fn read_sqlite_blob_by_rowid(
    path: &Path,
    table_name: &str,
    rowid: i64,
    col_name: &str,
) -> Result<Option<Vec<u8>>> {
    let conn = open_read_only(path)?;
    let quoted_table = quote_ident(table_name);
    let quoted_col = quote_ident(col_name);
    let sql = format!("SELECT {quoted_col} FROM {quoted_table} WHERE rowid = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut cursor = stmt.query(params![rowid])?;
    if let Some(row) = cursor.next()? {
        return Ok(extract_raw_cell_bytes(row.get_ref(0)?));
    }
    Ok(None)
}

fn extract_raw_cell_bytes(val: ValueRef<'_>) -> Option<Vec<u8>> {
    match val {
        ValueRef::Null => None,
        ValueRef::Blob(b) => Some(b.to_vec()),
        ValueRef::Text(b) => Some(b.to_vec()),
        ValueRef::Integer(n) => Some(n.to_string().into_bytes()),
        ValueRef::Real(f) => Some(f.to_string().into_bytes()),
    }
}

/// Export SQLite query/table results to RFC 4180 CSV text.
pub fn sqlite_result_to_csv(columns: &[String], rows: &[Vec<String>]) -> String {
    if columns.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    push_csv_line(&mut out, columns);
    out.push('\n');
    for row in rows {
        let mut padded = Vec::with_capacity(columns.len());
        for idx in 0..columns.len() {
            padded.push(row.get(idx).cloned().unwrap_or_default());
        }
        push_csv_line(&mut out, &padded);
        out.push('\n');
    }
    out
}

fn push_csv_line(out: &mut String, fields: &[String]) {
    for (idx, field) in fields.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        if field.contains(',')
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

/// Export SQLite query/table results to a pretty-printed JSON array of objects.
pub fn sqlite_result_to_json(columns: &[String], rows: &[Vec<String>]) -> String {
    let items: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let mut obj = serde_json::Map::with_capacity(columns.len());
            for (idx, col) in columns.iter().enumerate() {
                let raw = row.get(idx).map(String::as_str).unwrap_or("NULL");
                let json_val = if raw == "NULL" {
                    serde_json::Value::Null
                } else if let Ok(n) = raw.parse::<i64>() {
                    serde_json::Value::Number(n.into())
                } else if let Ok(f) = raw.parse::<f64>()
                    && f.is_finite()
                    && let Some(num) = serde_json::Number::from_f64(f)
                {
                    serde_json::Value::Number(num)
                } else {
                    serde_json::Value::String(raw.to_string())
                };
                obj.insert(col.clone(), json_val);
            }
            serde_json::Value::Object(obj)
        })
        .collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".to_string())
}

/// Export SQLite query/table results to a GitHub-flavored Markdown table.
pub fn sqlite_result_to_markdown(columns: &[String], rows: &[Vec<String>]) -> String {
    if columns.is_empty() {
        return String::new();
    }
    let escape = |cell: &str| {
        cell.replace("\r\n", " ")
            .replace(['\n', '\r'], " ")
            .replace('|', "\\|")
    };

    let mut out = String::new();
    out.push('|');
    for col in columns {
        out.push(' ');
        out.push_str(&escape(col));
        out.push_str(" |");
    }
    out.push('\n');

    out.push('|');
    for _ in columns {
        out.push_str(" --- |");
    }
    out.push('\n');

    for row in rows {
        out.push('|');
        for idx in 0..columns.len() {
            let cell = row.get(idx).map(String::as_str).unwrap_or("");
            out.push(' ');
            out.push_str(&escape(cell));
            out.push_str(" |");
        }
        out.push('\n');
    }

    out
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn create_sample_db() -> std::path::PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "filepad_sqlite_test_{}_{}.db",
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_file(&path);

        let conn = Connection::open(&path).expect("create test sqlite db");
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            CREATE TABLE users (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                score REAL DEFAULT 0.0,
                avatar BLOB
            );
            CREATE TABLE orders (
                id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                item TEXT NOT NULL
            );
            CREATE INDEX idx_orders_user ON orders(user_id);
            CREATE VIEW active_orders AS SELECT o.id, u.name, o.item FROM orders o JOIN users u ON u.id = o.user_id;
            CREATE TRIGGER trg_orders_log AFTER INSERT ON orders BEGIN SELECT 1; END;
            ",
        )
        .expect("seed schema");

        conn.execute(
            "INSERT INTO users (id, name, score, avatar) VALUES (?1, ?2, ?3, ?4)",
            params![1, "Alice", 95.5_f64, vec![0xDE_u8, 0xAD, 0xBE, 0xEF]],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, name, score, avatar) VALUES (?1, ?2, ?3, ?4)",
            params![2, "Bob", 70.0_f64, Option::<Vec<u8>>::None],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO users (id, name, score, avatar) VALUES (?1, ?2, ?3, ?4)",
            params![3, "Carol_100%", 88.0_f64, vec![0xCA_u8, 0xFE]],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO orders (id, user_id, item) VALUES (10, 1, 'Keyboard'), (11, 2, 'Mouse')",
            [],
        )
        .unwrap();

        path
    }

    #[test]
    fn lists_tables_and_inspects_full_schema() {
        let path = create_sample_db();
        let tables = list_sqlite_tables(&path).expect("list tables");
        assert_eq!(tables, vec!["orders", "users"]);

        let schema = inspect_sqlite_schema(&path).expect("inspect schema");
        assert_eq!(schema.tables.len(), 2);
        assert_eq!(schema.views.len(), 1);
        assert_eq!(schema.views[0].name, "active_orders");
        assert_eq!(schema.indexes.len(), 1);
        assert_eq!(schema.indexes[0].name, "idx_orders_user");
        assert_eq!(schema.triggers.len(), 1);
        assert_eq!(schema.triggers[0].name, "trg_orders_log");

        let users = schema.tables.iter().find(|t| t.name == "users").unwrap();
        assert!(users.sql.as_deref().unwrap().contains("CREATE TABLE users"));
        assert_eq!(users.columns.len(), 4);
        assert_eq!(users.columns[0].pk, 1);
        assert!(users.columns[1].not_null);

        let orders = schema.tables.iter().find(|t| t.name == "orders").unwrap();
        assert_eq!(orders.foreign_keys.len(), 1);
        assert_eq!(orders.foreign_keys[0].target_table, "users");
        assert_eq!(orders.foreign_keys[0].from_col, "user_id");
        assert_eq!(orders.foreign_keys[0].on_delete, "CASCADE");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn executes_read_only_queries_and_blocks_writes() {
        let path = create_sample_db();

        let res = execute_sqlite_query(&path, "SELECT id, name FROM users ORDER BY id", 2);
        assert!(res.error.is_none(), "unexpected error: {:?}", res.error);
        assert_eq!(res.columns, vec!["id", "name"]);
        assert_eq!(res.total_returned, 2);
        assert!(res.truncated);
        assert_eq!(res.rows[0], vec!["1", "Alice"]);
        assert_eq!(res.rows[1], vec!["2", "Bob"]);

        // Write attempt must be blocked safely by SQLITE_OPEN_READ_ONLY + PRAGMA query_only = ON.
        let write_attempt = execute_sqlite_query(&path, "DELETE FROM users WHERE id = 1", 10);
        assert!(write_attempt.error.is_some());

        // Verify original rows remain untouched.
        let verify = query_sqlite_table_page(&path, "users", 0, 10).expect("page");
        assert_eq!(verify.total_rows, 3);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn queries_filtered_sorted_and_skip_count_fast_path() {
        let path = create_sample_db();

        // Filter with literal `_` and `%` characters escaped properly.
        let q = SqliteTableQuery {
            sort_col: Some("score".into()),
            sort_asc: false,
            filter_col: Some("name".into()),
            filter_text: "_100%".into(),
            skip_exact_count: false,
        };
        let filtered = query_sqlite_table_filtered(&path, "users", &q, 0, 10).expect("filtered");
        assert_eq!(filtered.total_rows, Some(1));
        assert!(!filtered.has_more);
        assert_eq!(filtered.rows.len(), 1);
        assert_eq!(filtered.rows[0][1], "Carol_100%");

        // Fast path skipping exact COUNT(*) with pagination + sort DESC.
        let fast_q = SqliteTableQuery {
            sort_col: Some("score".into()),
            sort_asc: false,
            filter_col: None,
            filter_text: String::new(),
            skip_exact_count: true,
        };
        let p0 = query_sqlite_table_filtered(&path, "users", &fast_q, 0, 2).expect("fast p0");
        assert_eq!(p0.total_rows, None);
        assert!(p0.has_more);
        assert_eq!(p0.rows[0][1], "Alice"); // 95.5
        assert_eq!(p0.rows[1][1], "Carol_100%"); // 88.0

        let p1 = query_sqlite_table_filtered(&path, "users", &fast_q, 1, 2).expect("fast p1");
        assert!(!p1.has_more);
        assert_eq!(p1.rows[0][1], "Bob"); // 70.0

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reads_blobs_and_exports_csv_json_markdown() {
        let path = create_sample_db();

        let blob0 = read_sqlite_blob(&path, "users", 0, "avatar").expect("blob0");
        assert_eq!(blob0, Some(vec![0xDE, 0xAD, 0xBE, 0xEF]));

        let blob1 = read_sqlite_blob(&path, "users", 1, "avatar").expect("blob1");
        assert_eq!(blob1, None);

        let blob3 = read_sqlite_blob_by_rowid(&path, "users", 3, "avatar").expect("blob3");
        assert_eq!(blob3, Some(vec![0xCA, 0xFE]));

        let res = execute_sqlite_query(&path, "SELECT id, name, score FROM users ORDER BY id", 10);
        let csv = sqlite_result_to_csv(&res.columns, &res.rows);
        assert!(csv.starts_with("id,name,score\n1,Alice,95.5\n"));

        let json_str = sqlite_result_to_json(&res.columns, &res.rows);
        let json_val: serde_json::Value = serde_json::from_str(&json_str).expect("valid json");
        assert_eq!(json_val[0]["id"], 1);
        assert_eq!(json_val[0]["name"], "Alice");
        assert_eq!(json_val[0]["score"], 95.5);

        let md = sqlite_result_to_markdown(&res.columns, &res.rows);
        assert!(md.contains("| id | name | score |"));
        assert!(md.contains("| 1 | Alice | 95.5 |"));

        let _ = std::fs::remove_file(&path);
    }
}
