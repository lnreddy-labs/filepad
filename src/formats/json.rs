use serde_json::Value;

/// Line/column diagnostic for invalid JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl From<serde_json::Error> for JsonError {
    fn from(err: serde_json::Error) -> Self {
        Self {
            line: err.line(),
            column: err.column(),
            message: err.to_string(),
        }
    }
}

/// Summary statistics for a valid JSON document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonStats {
    pub objects: usize,
    pub arrays: usize,
    pub strings: usize,
    pub numbers: usize,
    pub bools: usize,
    pub nulls: usize,
    pub keys: usize,
    pub max_depth: usize,
}

/// Result of validating JSON text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonValidation {
    pub is_valid: bool,
    pub error: Option<JsonError>,
    pub stats: JsonStats,
}

/// Type tag for flattened JSON tree rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonNodeKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

/// One flattened row suitable for rendering an indented JSON tree in GPUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonTreeRow {
    pub depth: usize,
    pub key: Option<String>,
    pub kind: JsonNodeKind,
    pub preview: String,
    pub child_count: Option<usize>,
}

/// Validate JSON text and gather structural stats if valid.
pub fn validate_json(text: &str) -> JsonValidation {
    match serde_json::from_str::<Value>(text) {
        Ok(value) => {
            let mut stats = JsonStats::default();
            collect_stats(&value, 0, &mut stats);
            JsonValidation {
                is_valid: true,
                error: None,
                stats,
            }
        }
        Err(err) => JsonValidation {
            is_valid: false,
            error: Some(JsonError::from(err)),
            stats: JsonStats::default(),
        },
    }
}

/// Format JSON text with 2-space indentation.
pub fn pretty_print_json(text: &str) -> Result<String, JsonError> {
    let value: Value = serde_json::from_str(text)?;
    serde_json::to_string_pretty(&value).map_err(JsonError::from)
}

/// Minify JSON text to a single compact line.
pub fn minify_json(text: &str) -> Result<String, JsonError> {
    let value: Value = serde_json::from_str(text)?;
    serde_json::to_string(&value).map_err(JsonError::from)
}

/// Flatten parsed JSON into indented rows up to `max_nodes` to avoid UI blowups on huge files.
pub fn flatten_json(text: &str, max_nodes: usize) -> Result<Vec<JsonTreeRow>, JsonError> {
    let value: Value = serde_json::from_str(text)?;
    let mut rows = Vec::new();
    flatten_value(&value, None, 0, max_nodes, &mut rows);
    Ok(rows)
}

fn collect_stats(value: &Value, depth: usize, stats: &mut JsonStats) {
    if depth > stats.max_depth {
        stats.max_depth = depth;
    }
    match value {
        Value::Object(map) => {
            stats.objects += 1;
            stats.keys += map.len();
            for v in map.values() {
                collect_stats(v, depth + 1, stats);
            }
        }
        Value::Array(items) => {
            stats.arrays += 1;
            for v in items {
                collect_stats(v, depth + 1, stats);
            }
        }
        Value::String(_) => stats.strings += 1,
        Value::Number(_) => stats.numbers += 1,
        Value::Bool(_) => stats.bools += 1,
        Value::Null => stats.nulls += 1,
    }
}

fn flatten_value(
    value: &Value,
    key: Option<String>,
    depth: usize,
    max_nodes: usize,
    out: &mut Vec<JsonTreeRow>,
) {
    if out.len() >= max_nodes {
        return;
    }

    match value {
        Value::Object(map) => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Object,
                preview: format!("{{ {} {} }}", map.len(), if map.len() == 1 { "key" } else { "keys" }),
                child_count: Some(map.len()),
            });
            for (k, v) in map {
                if out.len() >= max_nodes {
                    break;
                }
                flatten_value(v, Some(k.clone()), depth + 1, max_nodes, out);
            }
        }
        Value::Array(items) => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Array,
                preview: format!("[ {} {} ]", items.len(), if items.len() == 1 { "item" } else { "items" }),
                child_count: Some(items.len()),
            });
            for (idx, v) in items.iter().enumerate() {
                if out.len() >= max_nodes {
                    break;
                }
                flatten_value(v, Some(format!("[{idx}]")), depth + 1, max_nodes, out);
            }
        }
        Value::String(s) => {
            let truncated = if s.chars().count() > 120 {
                let prefix: String = s.chars().take(120).collect();
                format!("\"{prefix}…\"")
            } else {
                format!("\"{s}\"")
            };
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::String,
                preview: truncated,
                child_count: None,
            });
        }
        Value::Number(n) => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Number,
                preview: n.to_string(),
                child_count: None,
            });
        }
        Value::Bool(b) => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Bool,
                preview: b.to_string(),
                child_count: None,
            });
        }
        Value::Null => {
            out.push(JsonTreeRow {
                depth,
                key,
                kind: JsonNodeKind::Null,
                preview: "null".to_string(),
                child_count: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_pretty_and_minifies_json() {
        let raw = r#"{"name":"Filepad","tags":["fast","rust"],"ok":true,"empty":null}"#;
        let val = validate_json(raw);
        assert!(val.is_valid);
        assert_eq!(val.stats.objects, 1);
        assert_eq!(val.stats.arrays, 1);
        assert_eq!(val.stats.strings, 3);
        assert_eq!(val.stats.bools, 1);
        assert_eq!(val.stats.nulls, 1);

        let pretty = pretty_print_json(raw).expect("pretty print");
        assert!(pretty.contains('\n'));
        let mini = minify_json(&pretty).expect("minify");
        assert!(!mini.contains('\n'));
    }

    #[test]
    fn reports_line_and_column_on_broken_json() {
        let broken = "{\n  \"a\": 1,\n  \"b\": \n}";
        let val = validate_json(broken);
        assert!(!val.is_valid);
        let err = val.error.expect("error info");
        assert!(err.line >= 3);
        assert!(err.column >= 1);
    }

    #[test]
    fn flatten_respects_max_nodes() {
        let raw = r#"{"a":[1,2,3,4,5],"b":{"c":"hello"}}"#;
        let rows = flatten_json(raw, 4).expect("flatten");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].kind, JsonNodeKind::Object);
    }

    #[test]
    fn handles_empty_input_without_panicking() {
        let val = validate_json("");
        assert!(!val.is_valid);
        assert!(val.error.is_some());
    }
}
