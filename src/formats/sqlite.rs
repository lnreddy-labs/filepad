use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params};

/// Paginated slice of a SQLite table query result.
#[derive(Debug, Clone)]
pub struct SqliteTablePage {
    pub table_name: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub total_rows: usize,
    pub page: usize,
    pub rows_per_page: usize,
}

/// List user table names in a SQLite database opened strictly read-only.
pub fn list_sqlite_tables(path: &Path) -> Result<Vec<String>> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Failed to open SQLite database: {}", path.display()))?;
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

/// Query a single page of rows from `table_name` in a read-only SQLite database.
pub fn query_sqlite_table_page(
    path: &Path,
    table_name: &str,
    page: usize,
    rows_per_page: usize,
) -> Result<SqliteTablePage> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("Failed to open SQLite database: {}", path.display()))?;
    let rpp = rows_per_page.max(1);
    let quoted = quote_ident(table_name);

    let count_sql = format!("SELECT COUNT(*) FROM {quoted}");
    let total_rows: usize = conn
        .query_row(&count_sql, [], |row| row.get::<_, i64>(0))
        .unwrap_or(0)
        .max(0) as usize;

    let sql = format!("SELECT * FROM {quoted} LIMIT ?1 OFFSET ?2");
    let mut stmt = conn.prepare(&sql)?;
    let columns: Vec<String> = stmt.column_names().iter().map(|s| (*s).to_string()).collect();
    let col_count = columns.len();

    let offset = page.saturating_mul(rpp) as i64;
    let limit = rpp as i64;
    let rows_iter = stmt.query_map(params![limit, offset], |row| {
        let mut vals = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            let val = match row.get_ref(idx)? {
                ValueRef::Null => "NULL".to_string(),
                ValueRef::Integer(n) => n.to_string(),
                ValueRef::Real(f) => f.to_string(),
                ValueRef::Text(b) => String::from_utf8_lossy(b).into_owned(),
                ValueRef::Blob(b) => format!("<blob {} B>", b.len()),
            };
            vals.push(val);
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

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
