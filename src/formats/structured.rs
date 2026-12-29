use std::collections::{BTreeMap, HashSet};

use quick_xml::events::Event as XmlEvent;
use quick_xml::reader::Reader as XmlReader;
use serde::Deserialize;

use crate::document::FileKind;

/// Default node budget when flattening YAML, TOML, or XML for the interactive tree view.
pub const DEFAULT_STRUCTURED_MAX_NODES: usize = 5_000;

/// Line/column diagnostic for invalid XML, YAML, or TOML input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl StructuredError {
    pub fn new(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            message: message.into(),
            line: line.max(1),
            column: column.max(1),
        }
    }
}

/// Result of validating an XML, YAML, or TOML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredValidation {
    pub is_valid: bool,
    pub error: Option<StructuredError>,
    pub summary: String,
}

/// Node type classification in the unified structured tree (YAML / TOML / XML / JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StructuredNodeKind {
    Mapping,
    Sequence,
    Element,
    Attribute,
    String,
    Number,
    Bool,
    Null,
    Datetime,
    Comment,
    Text,
}

/// One flattened row in the unified collapsible tree for YAML, TOML, and XML documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredTreeNode {
    /// Canonical path to this node (e.g. `$.server.port`, `$.items[0]`, `/root/item[0]/@id`).
    pub path: String,
    /// Key, index label, element tag name, or `@attr` name.
    pub key: Option<String>,
    /// Short, single-line human-readable value summary for tree rendering.
    pub value_preview: String,
    /// Full un-truncated value suitable for "Copy Value" or detail inspection.
    pub raw_value: String,
    /// 0-based tree nesting depth.
    pub depth: usize,
    /// True if this node has collapsible children (mapping, sequence, or element with children).
    pub is_container: bool,
    /// Direct child count (0 for leaves).
    pub child_count: usize,
    /// Semantic kind of this node.
    pub kind: StructuredNodeKind,
}

/// Result of flattening a structured document into tree rows with total count & truncation metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlattenedStructuredTree {
    pub nodes: Vec<StructuredTreeNode>,
    pub total_nodes: usize,
    pub truncated: bool,
}

// ---------------------------------------------------------------------------
// Line/column helpers
// ---------------------------------------------------------------------------

fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{FEFF}').unwrap_or(text)
}

/// Normalize classic Mac lone `\r` line endings to `\n` (1:1 byte-offset preserving).
fn normalize_cr_to_lf(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    for i in 0..bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            out.push(b'\n');
        } else {
            out.push(bytes[i]);
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// Convert a 0-based byte offset into 1-based `(line, column)` coordinates.
fn byte_offset_to_line_col(text: &str, byte_offset: usize) -> (usize, usize) {
    let clamped = byte_offset.min(text.len());
    let mut boundary = clamped;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }

    let mut line = 1usize;
    let mut col = 1usize;
    let mut chars = text[..boundary].chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            line += 1;
            col = 1;
        } else if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let single_line: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' => ' ',
            other => other,
        })
        .collect();
    let count = single_line.chars().count();
    if count <= max_chars {
        single_line
    } else {
        let mut out: String = single_line
            .chars()
            .take(max_chars.saturating_sub(1))
            .collect();
        out.push('…');
        out
    }
}

fn format_path_key(parent: &str, key: &str) -> String {
    let simple = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if simple {
        format!("{parent}.{key}")
    } else {
        let escaped = key.replace('\\', "\\\\").replace('"', "\\\"");
        format!("{parent}[\"{escaped}\"]")
    }
}

// ---------------------------------------------------------------------------
// XML validation & pretty-printing (powered by `quick-xml`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum XmlNode {
    Decl(String),
    Processing(String),
    DocType(String),
    Comment(String),
    Element {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<XmlNode>,
        self_closing: bool,
    },
    Text(String),
    CData(String),
}

fn append_xml_text(stack: &mut [XmlOpenTag], roots: &mut Vec<XmlNode>, piece: String) {
    let target = if let Some(last) = stack.last_mut() {
        &mut last.children
    } else {
        roots
    };
    if let Some(XmlNode::Text(existing)) = target.last_mut() {
        existing.push_str(&piece);
    } else {
        target.push(XmlNode::Text(piece));
    }
}

fn collect_xml_attributes(
    e: &quick_xml::events::BytesStart<'_>,
    full_text: &str,
    tag_offset: usize,
) -> Result<Vec<(String, String)>, StructuredError> {
    let mut attrs = Vec::new();
    let mut seen = HashSet::new();
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| {
            let (line, col) = byte_offset_to_line_col(full_text, tag_offset);
            let msg = match err {
                quick_xml::events::attributes::AttrError::Duplicated(_, _) => {
                    format!("Duplicate XML attribute: {err}")
                }
                other => format!("Malformed XML attribute: {other}"),
            };
            StructuredError::new(msg, line, col)
        })?;
        let key = attr.key.as_ref().to_string();
        if !seen.insert(key.clone()) {
            let (line, col) = byte_offset_to_line_col(full_text, tag_offset);
            return Err(StructuredError::new(
                format!("Duplicate XML attribute `{key}`"),
                line,
                col,
            ));
        }
        let val = attr.value.as_ref().to_string();
        attrs.push((key, val));
    }
    Ok(attrs)
}

fn format_quick_xml_error(err: &quick_xml::Error) -> String {
    match err {
        quick_xml::Error::IllFormed(quick_xml::errors::IllFormedError::MismatchedEndTag {
            expected,
            found,
        }) => format!("Mismatched closing tag </{found}>; expected </{expected}>"),
        quick_xml::Error::IllFormed(quick_xml::errors::IllFormedError::MissingEndTag(tag)) => {
            format!("Unclosed XML tag <{tag}>")
        }
        quick_xml::Error::IllFormed(ill) => ill.to_string(),
        other => other.to_string(),
    }
}

struct XmlOpenTag {
    name: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlNode>,
    open_line: usize,
    open_col: usize,
}

fn parse_xml_document_clean(raw_input: &str) -> Result<(Vec<XmlNode>, usize), StructuredError> {
    let text = strip_bom(raw_input);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(StructuredError::new("XML document is empty", 1, 1));
    }

    let mut reader = XmlReader::from_str(text);
    reader.config_mut().enable_all_checks(true);
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;

    let mut roots: Vec<XmlNode> = Vec::new();
    let mut stack: Vec<XmlOpenTag> = Vec::new();
    let mut element_count = 0usize;
    let mut root_element_count = 0usize;

    let push_node = |stack: &mut Vec<XmlOpenTag>, roots: &mut Vec<XmlNode>, node: XmlNode| {
        if let Some(parent) = stack.last_mut() {
            parent.children.push(node);
        } else {
            roots.push(node);
        }
    };

    loop {
        let pos_before = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) => {
                let (open_line, open_col) = byte_offset_to_line_col(text, pos_before);
                let name = e.name().as_ref().to_string();
                let attrs = collect_xml_attributes(&e, text, pos_before)?;
                element_count += 1;
                if stack.is_empty() {
                    root_element_count += 1;
                }
                stack.push(XmlOpenTag {
                    name,
                    attrs,
                    children: Vec::new(),
                    open_line,
                    open_col,
                });
            }
            Ok(XmlEvent::Empty(e)) => {
                let name = e.name().as_ref().to_string();
                let attrs = collect_xml_attributes(&e, text, pos_before)?;
                element_count += 1;
                if stack.is_empty() {
                    root_element_count += 1;
                }
                push_node(
                    &mut stack,
                    &mut roots,
                    XmlNode::Element {
                        name,
                        attrs,
                        children: Vec::new(),
                        self_closing: true,
                    },
                );
            }
            Ok(XmlEvent::End(e)) => {
                let close_name = e.name().as_ref().to_string();
                let (line, col) = byte_offset_to_line_col(text, pos_before);
                match stack.pop() {
                    Some(open) if open.name == close_name => {
                        push_node(
                            &mut stack,
                            &mut roots,
                            XmlNode::Element {
                                name: open.name,
                                attrs: open.attrs,
                                children: open.children,
                                self_closing: false,
                            },
                        );
                    }
                    Some(open) => {
                        return Err(StructuredError::new(
                            format!(
                                "Mismatched closing tag </{close_name}>; expected </{}>",
                                open.name
                            ),
                            line,
                            col,
                        ));
                    }
                    None => {
                        return Err(StructuredError::new(
                            format!("Unexpected closing tag </{close_name}>"),
                            line,
                            col,
                        ));
                    }
                }
            }
            Ok(XmlEvent::Text(t)) => {
                let raw = t.as_ref().to_string();
                if !raw.trim().is_empty() {
                    append_xml_text(&mut stack, &mut roots, raw);
                }
            }
            Ok(XmlEvent::GeneralRef(r)) => {
                let entity = format!("&{};", r.as_ref());
                append_xml_text(&mut stack, &mut roots, entity);
            }
            Ok(XmlEvent::CData(c)) => {
                let body = c.as_ref().to_string();
                push_node(&mut stack, &mut roots, XmlNode::CData(body));
            }
            Ok(XmlEvent::Comment(c)) => {
                let body = c.as_ref().to_string();
                push_node(&mut stack, &mut roots, XmlNode::Comment(body));
            }
            Ok(XmlEvent::Decl(d)) => {
                let raw = format!("<?{}?>", d.as_ref());
                push_node(&mut stack, &mut roots, XmlNode::Decl(raw));
            }
            Ok(XmlEvent::PI(pi)) => {
                let raw = format!("<?{}?>", pi.as_ref());
                push_node(&mut stack, &mut roots, XmlNode::Processing(raw));
            }
            Ok(XmlEvent::DocType(dt)) => {
                let raw = format!("<!DOCTYPE {}>", dt.as_ref());
                push_node(&mut stack, &mut roots, XmlNode::DocType(raw));
            }
            Ok(XmlEvent::Eof) => break,
            Err(err) => {
                let err_pos = reader.error_position() as usize;
                let (line, col) = byte_offset_to_line_col(text, err_pos);
                return Err(StructuredError::new(
                    format_quick_xml_error(&err),
                    line,
                    col,
                ));
            }
        }
    }

    if let Some(unclosed) = stack.pop() {
        return Err(StructuredError::new(
            format!("Unclosed XML tag <{}>", unclosed.name),
            unclosed.open_line,
            unclosed.open_col,
        ));
    }

    if root_element_count == 0 {
        return Err(StructuredError::new(
            "XML document has no root element",
            1,
            1,
        ));
    }

    Ok((roots, element_count))
}

/// Validate well-formed XML structure using `quick-xml`.
pub fn validate_xml(text: &str) -> StructuredValidation {
    let trimmed = strip_bom(text).trim();
    if trimmed.is_empty() {
        return StructuredValidation {
            is_valid: false,
            error: Some(StructuredError::new("XML document is empty", 1, 1)),
            summary: "Empty XML".to_string(),
        };
    }

    match parse_xml_document_clean(text) {
        Ok((_, elements)) => StructuredValidation {
            is_valid: true,
            error: None,
            summary: format!("Valid XML ({elements} elements)"),
        },
        Err(err) => StructuredValidation {
            is_valid: false,
            summary: format!("Invalid XML (Ln {}, Col {})", err.line, err.column),
            error: Some(err),
        },
    }
}

/// Pretty-print valid XML with 2-space indentation using `quick-xml`.
pub fn pretty_print_xml(text: &str) -> Result<String, StructuredError> {
    let (nodes, _) = parse_xml_document_clean(text)?;
    let mut out = String::new();
    for node in &nodes {
        write_xml_node(node, 0, &mut out);
    }
    Ok(out.trim_end_matches('\n').to_string())
}

fn write_xml_node(node: &XmlNode, depth: usize, out: &mut String) {
    match node {
        XmlNode::Decl(raw) | XmlNode::Processing(raw) | XmlNode::DocType(raw) => {
            push_indent(out, depth);
            out.push_str(raw);
            out.push('\n');
        }
        XmlNode::Comment(body) => {
            push_indent(out, depth);
            out.push_str("<!--");
            out.push_str(body);
            out.push_str("-->\n");
        }
        XmlNode::CData(body) => {
            push_indent(out, depth);
            out.push_str("<![CDATA[");
            out.push_str(body);
            out.push_str("]]>\n");
        }
        XmlNode::Text(t) => {
            let clean = t.trim();
            if !clean.is_empty() {
                push_indent(out, depth);
                out.push_str(clean);
                out.push('\n');
            }
        }
        XmlNode::Element {
            name,
            attrs,
            children,
            self_closing,
        } => {
            push_indent(out, depth);
            out.push('<');
            out.push_str(name);
            for (k, v) in attrs {
                out.push(' ');
                out.push_str(k);
                out.push_str("=\"");
                out.push_str(v);
                out.push('"');
            }
            if *self_closing && children.is_empty() {
                out.push_str("/>\n");
                return;
            }
            // Keep simple single-line `<tag>short text</tag>` inline.
            if children.len() == 1
                && let XmlNode::Text(t) = &children[0]
            {
                let trimmed = t.trim();
                if !trimmed.contains('\n') && trimmed.len() <= 80 {
                    out.push('>');
                    out.push_str(trimmed);
                    out.push_str("</");
                    out.push_str(name);
                    out.push_str(">\n");
                    return;
                }
            }
            if children.is_empty() {
                out.push_str("></");
                out.push_str(name);
                out.push_str(">\n");
                return;
            }
            out.push_str(">\n");
            for child in children {
                write_xml_node(child, depth + 1, out);
            }
            push_indent(out, depth);
            out.push_str("</");
            out.push_str(name);
            out.push_str(">\n");
        }
    }
}

// ---------------------------------------------------------------------------
// YAML validation, pretty-printing, & canonicalization (powered by `serde_yaml_ng`)
// ---------------------------------------------------------------------------

fn parse_yaml_documents(text: &str) -> Result<Vec<serde_yaml_ng::Value>, StructuredError> {
    let cleaned = normalize_cr_to_lf(strip_bom(text));
    if cleaned.trim().is_empty() {
        return Ok(Vec::new());
    }

    let mut docs = Vec::new();
    for document in serde_yaml_ng::Deserializer::from_str(&cleaned) {
        let value = serde_yaml_ng::Value::deserialize(document).map_err(|err| {
            let (line, col) = err
                .location()
                .map(|loc| (loc.line(), loc.column()))
                .unwrap_or((1, 1));
            StructuredError::new(err.to_string(), line, col)
        })?;
        docs.push(value);
    }
    Ok(docs)
}

fn count_yaml_stats(value: &serde_yaml_ng::Value, keys: &mut usize, items: &mut usize) {
    match value {
        serde_yaml_ng::Value::Mapping(map) => {
            *keys += map.len();
            for v in map.values() {
                count_yaml_stats(v, keys, items);
            }
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            *items += seq.len();
            for v in seq {
                count_yaml_stats(v, keys, items);
            }
        }
        serde_yaml_ng::Value::Tagged(tagged) => {
            count_yaml_stats(&tagged.value, keys, items);
        }
        _ => {}
    }
}

/// Validate YAML syntax using `serde_yaml_ng` (supports single- and multi-document YAML).
pub fn validate_yaml(text: &str) -> StructuredValidation {
    match parse_yaml_documents(text) {
        Ok(docs) => {
            let mut keys = 0usize;
            let mut items = 0usize;
            for doc in &docs {
                count_yaml_stats(doc, &mut keys, &mut items);
            }
            let summary = if docs.len() > 1 {
                format!(
                    "Valid YAML ({} docs, {keys} keys, {items} list items)",
                    docs.len()
                )
            } else {
                format!("Valid YAML ({keys} keys, {items} list items)")
            };
            StructuredValidation {
                is_valid: true,
                error: None,
                summary,
            }
        }
        Err(err) => StructuredValidation {
            is_valid: false,
            summary: format!("Invalid YAML (Ln {}, Col {})", err.line, err.column),
            error: Some(err),
        },
    }
}

/// Pretty-print valid YAML with consistent 2-space indentation using `serde_yaml_ng`.
pub fn pretty_print_yaml(text: &str) -> Result<String, StructuredError> {
    let docs = parse_yaml_documents(text)?;
    if docs.is_empty() {
        return Ok(String::new());
    }
    let rendered: Vec<String> = docs.iter().map(format_yaml_document).collect();
    Ok(rendered.join("\n---\n"))
}

/// Canonicalize YAML by parsing and recursively sorting all mapping keys lexicographically.
///
/// Useful for semantic YAML diff where key reordering should not produce spurious diffs.
pub fn canonicalize_yaml(text: &str) -> Result<String, StructuredError> {
    let docs = parse_yaml_documents(text)?;
    if docs.is_empty() {
        return Ok(String::new());
    }
    let sorted_docs: Vec<serde_yaml_ng::Value> = docs.into_iter().map(sort_yaml_value).collect();
    let rendered: Vec<String> = sorted_docs.iter().map(format_yaml_document).collect();
    Ok(rendered.join("\n---\n"))
}

fn sort_yaml_value(value: serde_yaml_ng::Value) -> serde_yaml_ng::Value {
    match value {
        serde_yaml_ng::Value::Mapping(map) => {
            let mut entries: Vec<(String, serde_yaml_ng::Value, serde_yaml_ng::Value)> = map
                .into_iter()
                .map(|(k, v)| {
                    let sort_key = yaml_key_to_string(&k);
                    (sort_key, sort_yaml_value(k), sort_yaml_value(v))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let mut sorted = serde_yaml_ng::Mapping::new();
            for (_, k, v) in entries {
                sorted.insert(k, v);
            }
            serde_yaml_ng::Value::Mapping(sorted)
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            serde_yaml_ng::Value::Sequence(seq.into_iter().map(sort_yaml_value).collect())
        }
        serde_yaml_ng::Value::Tagged(mut tagged) => {
            tagged.value = sort_yaml_value(tagged.value);
            serde_yaml_ng::Value::Tagged(tagged)
        }
        scalar => scalar,
    }
}

fn format_yaml_document(val: &serde_yaml_ng::Value) -> String {
    let mut out = String::new();
    write_yaml_value(val, 0, false, &mut out);
    out.trim_end_matches('\n').to_string()
}

fn yaml_scalar_serialized(val: &serde_yaml_ng::Value) -> String {
    serde_yaml_ng::to_string(val)
        .map(|s| s.trim_end_matches('\n').to_string())
        .unwrap_or_else(|_| "null".to_string())
}

fn write_yaml_value(
    val: &serde_yaml_ng::Value,
    indent: usize,
    inline_after_key: bool,
    out: &mut String,
) {
    match val {
        serde_yaml_ng::Value::Mapping(map) => {
            if map.is_empty() {
                if inline_after_key {
                    out.push(' ');
                } else {
                    push_indent(out, indent);
                }
                out.push_str("{}\n");
                return;
            }
            if inline_after_key {
                out.push('\n');
            }
            for (k, v) in map {
                push_indent(out, indent);
                let key_str = yaml_scalar_serialized(k);
                out.push_str(&key_str);
                out.push(':');
                match v {
                    serde_yaml_ng::Value::Mapping(m) if !m.is_empty() => {
                        write_yaml_value(v, indent + 1, true, out);
                    }
                    serde_yaml_ng::Value::Sequence(s) if !s.is_empty() => {
                        write_yaml_value(v, indent + 1, true, out);
                    }
                    _ => {
                        write_yaml_value(v, indent + 1, true, out);
                    }
                }
            }
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            if seq.is_empty() {
                if inline_after_key {
                    out.push(' ');
                } else {
                    push_indent(out, indent);
                }
                out.push_str("[]\n");
                return;
            }
            if inline_after_key {
                out.push('\n');
            }
            for item in seq {
                push_indent(out, indent);
                match item {
                    serde_yaml_ng::Value::Mapping(map) if !map.is_empty() => {
                        out.push_str("- ");
                        let mut iter = map.iter();
                        if let Some((first_k, first_v)) = iter.next() {
                            out.push_str(&yaml_scalar_serialized(first_k));
                            out.push(':');
                            write_yaml_value(first_v, indent + 2, true, out);
                        }
                        for (k, v) in iter {
                            push_indent(out, indent + 1);
                            out.push_str(&yaml_scalar_serialized(k));
                            out.push(':');
                            write_yaml_value(v, indent + 2, true, out);
                        }
                    }
                    serde_yaml_ng::Value::Sequence(inner) if !inner.is_empty() => {
                        out.push_str("-\n");
                        write_yaml_value(item, indent + 1, false, out);
                    }
                    _ => {
                        out.push_str("- ");
                        write_yaml_scalar_inline(item, indent + 1, out);
                    }
                }
            }
        }
        serde_yaml_ng::Value::Tagged(tagged) => {
            if inline_after_key {
                out.push(' ');
            } else {
                push_indent(out, indent);
            }
            out.push_str(&tagged.tag.to_string());
            write_yaml_value(&tagged.value, indent + 1, true, out);
        }
        scalar => {
            if inline_after_key {
                out.push(' ');
            } else {
                push_indent(out, indent);
            }
            write_yaml_scalar_inline(scalar, indent, out);
        }
    }
}

fn write_yaml_scalar_inline(val: &serde_yaml_ng::Value, indent: usize, out: &mut String) {
    let serialized = yaml_scalar_serialized(val);
    if serialized.contains('\n') {
        let mut lines = serialized.lines();
        if let Some(first) = lines.next() {
            out.push_str(first);
            out.push('\n');
        }
        for line in lines {
            push_indent(out, indent);
            out.push_str(line);
            out.push('\n');
        }
    } else {
        out.push_str(&serialized);
        out.push('\n');
    }
}

// ---------------------------------------------------------------------------
// TOML validation & pretty-printing (powered by `toml`)
// ---------------------------------------------------------------------------

fn parse_toml_value(text: &str) -> Result<toml::Value, StructuredError> {
    let cleaned = normalize_cr_to_lf(strip_bom(text));
    toml::from_str::<toml::Value>(&cleaned).map_err(|err| {
        let (line, col) = err
            .span()
            .map(|span| byte_offset_to_line_col(&cleaned, span.start))
            .unwrap_or((1, 1));
        let raw_msg = err.message();
        let message = if let Some(rest) = raw_msg.strip_prefix("duplicate key") {
            format!("Duplicate key{}", rest)
        } else {
            raw_msg.to_string()
        };
        StructuredError::new(message, line, col)
    })
}

fn count_toml_stats(value: &toml::Value, tables: &mut usize, keys: &mut usize, is_root: bool) {
    match value {
        toml::Value::Table(map) => {
            if !is_root {
                *tables += 1;
            }
            for v in map.values() {
                match v {
                    toml::Value::Table(_) => count_toml_stats(v, tables, keys, false),
                    toml::Value::Array(arr) => {
                        let is_aot = !arr.is_empty() && arr.iter().all(|el| el.is_table());
                        if is_aot {
                            for el in arr {
                                count_toml_stats(el, tables, keys, false);
                            }
                        } else {
                            *keys += 1;
                        }
                    }
                    _ => {
                        *keys += 1;
                    }
                }
            }
        }
        toml::Value::Array(arr) => {
            for el in arr {
                count_toml_stats(el, tables, keys, false);
            }
        }
        _ => {}
    }
}

fn toml_contains_datetime(value: &toml::Value) -> bool {
    match value {
        toml::Value::Datetime(_) => true,
        toml::Value::Array(arr) => arr.iter().any(toml_contains_datetime),
        toml::Value::Table(map) => map.values().any(toml_contains_datetime),
        _ => false,
    }
}

/// Validate TOML syntax using the `toml` crate (supports `[[array_of_tables]]`, inline tables,
/// multiline strings, dotted keys, datetimes, and duplicate key detection).
pub fn validate_toml(text: &str) -> StructuredValidation {
    match parse_toml_value(text) {
        Ok(val) => {
            let mut tables = 0usize;
            let mut keys = 0usize;
            count_toml_stats(&val, &mut tables, &mut keys, true);
            StructuredValidation {
                is_valid: true,
                error: None,
                summary: format!("Valid TOML ({tables} sections, {keys} keys)"),
            }
        }
        Err(err) => StructuredValidation {
            is_valid: false,
            summary: format!("Invalid TOML (Ln {}, Col {})", err.line, err.column),
            error: Some(err),
        },
    }
}

/// Pretty-print valid TOML using `toml::to_string_pretty`.
///
/// Preserves section/key insertion order whenever no native TOML datetimes require `toml::Value`.
pub fn pretty_print_toml(text: &str) -> Result<String, StructuredError> {
    let val = parse_toml_value(text)?;
    let cleaned = normalize_cr_to_lf(strip_bom(text));

    // When there are no native TOML Datetimes, deserializing via `serde_json::Value` (compiled with
    // `preserve_order`) keeps the user's original table & key ordering in `toml::to_string_pretty`.
    let formatted = if !toml_contains_datetime(&val)
        && let Ok(ordered_val) = toml::from_str::<serde_json::Value>(&cleaned)
        && let Ok(pretty) = toml::to_string_pretty(&ordered_val)
    {
        pretty
    } else {
        toml::to_string_pretty(&val).map_err(|err| StructuredError::new(err.to_string(), 1, 1))?
    };

    Ok(formatted.trim_end_matches('\n').to_string())
}

// ---------------------------------------------------------------------------
// Unified Collapsible Structured Tree (`StructuredTreeNode` + `flatten_structured_tree`)
// ---------------------------------------------------------------------------

/// Flatten a YAML, TOML, XML (or JSON) document into collapsible tree rows up to `max_nodes`.
///
/// Always computes the true `total_nodes` count even when truncated at `max_nodes`.
pub fn flatten_structured_tree(
    kind: &FileKind,
    text: &str,
    max_nodes: usize,
) -> Result<FlattenedStructuredTree, StructuredError> {
    let mut nodes = Vec::new();
    let mut total_nodes = 0usize;

    match kind {
        FileKind::Yaml => {
            let docs = parse_yaml_documents(text)?;
            if docs.len() == 1 {
                flatten_yaml_value(
                    &docs[0],
                    None,
                    "$",
                    0,
                    max_nodes,
                    &mut nodes,
                    &mut total_nodes,
                );
            } else {
                for (idx, doc) in docs.iter().enumerate() {
                    let path = format!("$[{idx}]");
                    let label = format!("document[{idx}]");
                    flatten_yaml_value(
                        doc,
                        Some(label),
                        &path,
                        0,
                        max_nodes,
                        &mut nodes,
                        &mut total_nodes,
                    );
                }
            }
        }
        FileKind::Toml => {
            let val = parse_toml_value(text)?;
            flatten_toml_value(&val, None, "$", 0, max_nodes, &mut nodes, &mut total_nodes);
        }
        FileKind::Xml => {
            let (xml_nodes, _) = parse_xml_document_clean(text)?;
            let mut root_counts: BTreeMap<String, usize> = BTreeMap::new();
            for node in &xml_nodes {
                flatten_xml_node(
                    node,
                    "",
                    0,
                    &mut root_counts,
                    max_nodes,
                    &mut nodes,
                    &mut total_nodes,
                );
            }
        }
        FileKind::Json => {
            let val: serde_json::Value = serde_json::from_str(strip_bom(text))
                .map_err(|err| StructuredError::new(err.to_string(), err.line(), err.column()))?;
            flatten_json_value(&val, None, "$", 0, max_nodes, &mut nodes, &mut total_nodes);
        }
        other => {
            return Err(StructuredError::new(
                format!("Unsupported structured format: {}", other.label()),
                1,
                1,
            ));
        }
    }

    Ok(FlattenedStructuredTree {
        truncated: total_nodes > max_nodes,
        nodes,
        total_nodes,
    })
}

fn push_tree_node(
    node: StructuredTreeNode,
    max_nodes: usize,
    nodes: &mut Vec<StructuredTreeNode>,
    total_nodes: &mut usize,
) {
    *total_nodes += 1;
    if nodes.len() < max_nodes {
        nodes.push(node);
    }
}

fn yaml_key_to_string(key: &serde_yaml_ng::Value) -> String {
    match key {
        serde_yaml_ng::Value::String(s) => s.clone(),
        serde_yaml_ng::Value::Number(n) => n.to_string(),
        serde_yaml_ng::Value::Bool(b) => b.to_string(),
        serde_yaml_ng::Value::Null => "null".to_string(),
        other => yaml_scalar_serialized(other),
    }
}

fn flatten_yaml_value(
    value: &serde_yaml_ng::Value,
    key: Option<String>,
    path: &str,
    depth: usize,
    max_nodes: usize,
    nodes: &mut Vec<StructuredTreeNode>,
    total_nodes: &mut usize,
) {
    match value {
        serde_yaml_ng::Value::Mapping(map) => {
            let raw = format_yaml_document(value);
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("{{{} keys}}", map.len()),
                    raw_value: raw,
                    depth,
                    is_container: !map.is_empty(),
                    child_count: map.len(),
                    kind: StructuredNodeKind::Mapping,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (k, v) in map {
                let k_str = yaml_key_to_string(k);
                let child_path = format_path_key(path, &k_str);
                flatten_yaml_value(
                    v,
                    Some(k_str),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        serde_yaml_ng::Value::Sequence(seq) => {
            let raw = format_yaml_document(value);
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("[{} items]", seq.len()),
                    raw_value: raw,
                    depth,
                    is_container: !seq.is_empty(),
                    child_count: seq.len(),
                    kind: StructuredNodeKind::Sequence,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (idx, item) in seq.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                flatten_yaml_value(
                    item,
                    Some(format!("[{idx}]")),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        serde_yaml_ng::Value::Tagged(tagged) => {
            flatten_yaml_value(
                &tagged.value,
                key,
                path,
                depth,
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_yaml_ng::Value::String(s) => {
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("\"{}\"", truncate_preview(s, 96)),
                    raw_value: s.clone(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::String,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_yaml_ng::Value::Number(n) => {
            let raw = n.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Number,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_yaml_ng::Value::Bool(b) => {
            let raw = b.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Bool,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_yaml_ng::Value::Null => {
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: "null".to_string(),
                    raw_value: "null".to_string(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Null,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
    }
}

fn flatten_toml_value(
    value: &toml::Value,
    key: Option<String>,
    path: &str,
    depth: usize,
    max_nodes: usize,
    nodes: &mut Vec<StructuredTreeNode>,
    total_nodes: &mut usize,
) {
    match value {
        toml::Value::Table(map) => {
            let raw = toml::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("{{{} keys}}", map.len()),
                    raw_value: raw,
                    depth,
                    is_container: !map.is_empty(),
                    child_count: map.len(),
                    kind: StructuredNodeKind::Mapping,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (k, v) in map {
                let child_path = format_path_key(path, k);
                flatten_toml_value(
                    v,
                    Some(k.clone()),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        toml::Value::Array(arr) => {
            let raw = value.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("[{} items]", arr.len()),
                    raw_value: raw,
                    depth,
                    is_container: !arr.is_empty(),
                    child_count: arr.len(),
                    kind: StructuredNodeKind::Sequence,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (idx, item) in arr.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                flatten_toml_value(
                    item,
                    Some(format!("[{idx}]")),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        toml::Value::String(s) => {
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("\"{}\"", truncate_preview(s, 96)),
                    raw_value: s.clone(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::String,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        toml::Value::Integer(n) => {
            let raw = n.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Number,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        toml::Value::Float(f) => {
            let raw = f.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Number,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        toml::Value::Boolean(b) => {
            let raw = b.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Bool,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        toml::Value::Datetime(dt) => {
            let raw = dt.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Datetime,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
    }
}

fn flatten_xml_node(
    node: &XmlNode,
    parent_path: &str,
    depth: usize,
    sibling_counts: &mut BTreeMap<String, usize>,
    max_nodes: usize,
    nodes: &mut Vec<StructuredTreeNode>,
    total_nodes: &mut usize,
) {
    match node {
        XmlNode::Element {
            name,
            attrs,
            children,
            ..
        } => {
            let idx = sibling_counts.entry(name.clone()).or_insert(0);
            let current_idx = *idx;
            *idx += 1;

            let path = if current_idx == 0 {
                format!("{parent_path}/{name}")
            } else {
                format!("{parent_path}/{name}[{current_idx}]")
            };

            // Determine inline text preview if the element contains a single text leaf.
            let inline_text = if children.len() == 1
                && let XmlNode::Text(t) = &children[0]
            {
                Some(t.trim())
            } else {
                None
            };

            let meaningful_children: Vec<&XmlNode> = children
                .iter()
                .filter(|c| !matches!(c, XmlNode::Text(t) if t.trim().is_empty()))
                .collect();

            let total_child_rows = if inline_text.is_some() {
                attrs.len()
            } else {
                attrs.len() + meaningful_children.len()
            };

            let value_preview = if let Some(text) = inline_text {
                format!("\"{}\"", truncate_preview(text, 96))
            } else if total_child_rows == 0 {
                "<empty/>".to_string()
            } else {
                format!("({total_child_rows} children)")
            };

            let mut raw = String::new();
            write_xml_node(node, 0, &mut raw);
            let raw_value = if let Some(text) = inline_text {
                text.to_string()
            } else {
                raw.trim_end().to_string()
            };

            push_tree_node(
                StructuredTreeNode {
                    path: path.clone(),
                    key: Some(format!("<{name}>")),
                    value_preview,
                    raw_value,
                    depth,
                    is_container: total_child_rows > 0,
                    child_count: total_child_rows,
                    kind: StructuredNodeKind::Element,
                },
                max_nodes,
                nodes,
                total_nodes,
            );

            for (attr_key, attr_val) in attrs {
                let attr_path = format!("{path}/@{attr_key}");
                push_tree_node(
                    StructuredTreeNode {
                        path: attr_path,
                        key: Some(format!("@{attr_key}")),
                        value_preview: format!("\"{}\"", truncate_preview(attr_val, 96)),
                        raw_value: attr_val.clone(),
                        depth: depth + 1,
                        is_container: false,
                        child_count: 0,
                        kind: StructuredNodeKind::Attribute,
                    },
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }

            if inline_text.is_none() {
                let mut child_counts: BTreeMap<String, usize> = BTreeMap::new();
                for child in meaningful_children {
                    flatten_xml_node(
                        child,
                        &path,
                        depth + 1,
                        &mut child_counts,
                        max_nodes,
                        nodes,
                        total_nodes,
                    );
                }
            }
        }
        XmlNode::Text(t) => {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                let path = format!("{parent_path}/#text");
                push_tree_node(
                    StructuredTreeNode {
                        path,
                        key: Some("#text".to_string()),
                        value_preview: format!("\"{}\"", truncate_preview(trimmed, 96)),
                        raw_value: trimmed.to_string(),
                        depth,
                        is_container: false,
                        child_count: 0,
                        kind: StructuredNodeKind::Text,
                    },
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        XmlNode::CData(c) => {
            let path = format!("{parent_path}/#cdata");
            push_tree_node(
                StructuredTreeNode {
                    path,
                    key: Some("#cdata".to_string()),
                    value_preview: truncate_preview(c, 96),
                    raw_value: c.clone(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Text,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        XmlNode::Comment(c) => {
            let path = format!("{parent_path}/#comment");
            push_tree_node(
                StructuredTreeNode {
                    path,
                    key: Some("#comment".to_string()),
                    value_preview: truncate_preview(c.trim(), 96),
                    raw_value: c.clone(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Comment,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        XmlNode::Decl(_) | XmlNode::Processing(_) | XmlNode::DocType(_) => {}
    }
}

fn flatten_json_value(
    value: &serde_json::Value,
    key: Option<String>,
    path: &str,
    depth: usize,
    max_nodes: usize,
    nodes: &mut Vec<StructuredTreeNode>,
    total_nodes: &mut usize,
) {
    match value {
        serde_json::Value::Object(map) => {
            let raw = serde_json::to_string_pretty(value).unwrap_or_default();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("{{{} keys}}", map.len()),
                    raw_value: raw,
                    depth,
                    is_container: !map.is_empty(),
                    child_count: map.len(),
                    kind: StructuredNodeKind::Mapping,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (k, v) in map {
                let child_path = format_path_key(path, k);
                flatten_json_value(
                    v,
                    Some(k.clone()),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        serde_json::Value::Array(arr) => {
            let raw = serde_json::to_string_pretty(value).unwrap_or_default();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("[{} items]", arr.len()),
                    raw_value: raw,
                    depth,
                    is_container: !arr.is_empty(),
                    child_count: arr.len(),
                    kind: StructuredNodeKind::Sequence,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
            for (idx, item) in arr.iter().enumerate() {
                let child_path = format!("{path}[{idx}]");
                flatten_json_value(
                    item,
                    Some(format!("[{idx}]")),
                    &child_path,
                    depth + 1,
                    max_nodes,
                    nodes,
                    total_nodes,
                );
            }
        }
        serde_json::Value::String(s) => {
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: format!("\"{}\"", truncate_preview(s, 96)),
                    raw_value: s.clone(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::String,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_json::Value::Number(n) => {
            let raw = n.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Number,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_json::Value::Bool(b) => {
            let raw = b.to_string();
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: raw.clone(),
                    raw_value: raw,
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Bool,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
        serde_json::Value::Null => {
            push_tree_node(
                StructuredTreeNode {
                    path: path.to_string(),
                    key,
                    value_preview: "null".to_string(),
                    raw_value: "null".to_string(),
                    depth,
                    is_container: false,
                    child_count: 0,
                    kind: StructuredNodeKind::Null,
                },
                max_nodes,
                nodes,
                total_nodes,
            );
        }
    }
}

/// Case-insensitive key/path/value query matcher for structured tree rows.
pub fn matches_structured_query(node: &StructuredTreeNode, query: &str) -> bool {
    let q = query.trim();
    if q.is_empty() {
        return true;
    }
    let needle = q.to_ascii_lowercase();
    if node.path.to_ascii_lowercase().contains(&needle) {
        return true;
    }
    if let Some(ref k) = node.key
        && k.to_ascii_lowercase().contains(&needle)
    {
        return true;
    }
    if node.value_preview.to_ascii_lowercase().contains(&needle) {
        return true;
    }
    if !node.is_container && node.raw_value.to_ascii_lowercase().contains(&needle) {
        return true;
    }
    false
}

/// Filter flattened structured tree rows by `query`, keeping ancestor containers so
/// matching descendants retain their visual hierarchy.
pub fn filter_structured_tree(
    nodes: &[StructuredTreeNode],
    query: &str,
) -> Vec<StructuredTreeNode> {
    if query.trim().is_empty() {
        return nodes.to_vec();
    }

    let mut include = vec![false; nodes.len()];
    let mut ancestor_stack: Vec<usize> = Vec::new();

    for (idx, node) in nodes.iter().enumerate() {
        while let Some(&top) = ancestor_stack.last() {
            if nodes[top].depth >= node.depth {
                ancestor_stack.pop();
            } else {
                break;
            }
        }
        if matches_structured_query(node, query) {
            include[idx] = true;
            for &anc in &ancestor_stack {
                include[anc] = true;
            }
        }
        if node.is_container {
            ancestor_stack.push(idx);
        }
    }

    nodes
        .iter()
        .enumerate()
        .filter(|&(i, _)| include[i])
        .map(|(_, n)| n.clone())
        .collect()
}

// ---------------------------------------------------------------------------
// Cross-format conversion: JSON <-> YAML <-> TOML
// ---------------------------------------------------------------------------

/// Convert structured data between JSON, YAML, and TOML.
pub fn convert_structured(
    from_kind: &FileKind,
    to_kind: &FileKind,
    text: &str,
) -> Result<String, String> {
    let json_val = parse_to_json_value(from_kind, text)?;
    serialize_from_json_value(to_kind, &json_val)
}

fn parse_to_json_value(kind: &FileKind, text: &str) -> Result<serde_json::Value, String> {
    match kind {
        FileKind::Json => serde_json::from_str::<serde_json::Value>(strip_bom(text))
            .map_err(|e| format!("Invalid JSON (Ln {}, Col {}): {e}", e.line(), e.column())),
        FileKind::Yaml => {
            let docs = parse_yaml_documents(text).map_err(|e| {
                format!(
                    "Invalid YAML (Ln {}, Col {}): {}",
                    e.line, e.column, e.message
                )
            })?;
            match docs.len() {
                0 => Ok(serde_json::Value::Null),
                1 => yaml_value_to_json(&docs[0]),
                _ => {
                    let mut arr = Vec::with_capacity(docs.len());
                    for d in &docs {
                        arr.push(yaml_value_to_json(d)?);
                    }
                    Ok(serde_json::Value::Array(arr))
                }
            }
        }
        FileKind::Toml => {
            let val = parse_toml_value(text).map_err(|e| {
                format!(
                    "Invalid TOML (Ln {}, Col {}): {}",
                    e.line, e.column, e.message
                )
            })?;
            let cleaned = normalize_cr_to_lf(strip_bom(text));
            if !toml_contains_datetime(&val)
                && let Ok(ordered) = toml::from_str::<serde_json::Value>(&cleaned)
            {
                return Ok(ordered);
            }
            Ok(toml_value_to_json(&val))
        }
        other => Err(format!(
            "Conversion from {} is not supported (supported: JSON, YAML, TOML)",
            other.label()
        )),
    }
}

fn serialize_from_json_value(kind: &FileKind, val: &serde_json::Value) -> Result<String, String> {
    match kind {
        FileKind::Json => {
            serde_json::to_string_pretty(val).map_err(|e| format!("JSON serialization error: {e}"))
        }
        FileKind::Yaml => {
            let yaml_val = json_value_to_yaml(val);
            Ok(format_yaml_document(&yaml_val))
        }
        FileKind::Toml => {
            if !val.is_object() {
                return Err(
                    "TOML requires a top-level table/object (root value is not an object)"
                        .to_string(),
                );
            }
            if json_contains_null(val) {
                return Err(
                    "TOML does not support `null` values; remove or replace nulls before converting to TOML"
                        .to_string(),
                );
            }
            toml::to_string_pretty(val)
                .map(|s| s.trim_end_matches('\n').to_string())
                .map_err(|e| format!("TOML serialization error: {e}"))
        }
        other => Err(format!(
            "Conversion to {} is not supported (supported: JSON, YAML, TOML)",
            other.label()
        )),
    }
}

fn json_contains_null(val: &serde_json::Value) -> bool {
    match val {
        serde_json::Value::Null => true,
        serde_json::Value::Array(arr) => arr.iter().any(json_contains_null),
        serde_json::Value::Object(map) => map.values().any(json_contains_null),
        _ => false,
    }
}

fn yaml_value_to_json(val: &serde_yaml_ng::Value) -> Result<serde_json::Value, String> {
    match val {
        serde_yaml_ng::Value::Null => Ok(serde_json::Value::Null),
        serde_yaml_ng::Value::Bool(b) => Ok(serde_json::Value::Bool(*b)),
        serde_yaml_ng::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(serde_json::Value::Number(i.into()))
            } else if let Some(u) = n.as_u64() {
                Ok(serde_json::Value::Number(u.into()))
            } else if let Some(f) = n.as_f64() {
                serde_json::Number::from_f64(f)
                    .map(serde_json::Value::Number)
                    .ok_or_else(|| format!("YAML float `{f}` cannot be represented in JSON/TOML"))
            } else {
                Err(format!("Unsupported YAML number: {n}"))
            }
        }
        serde_yaml_ng::Value::String(s) => Ok(serde_json::Value::String(s.clone())),
        serde_yaml_ng::Value::Sequence(seq) => {
            let mut out = Vec::with_capacity(seq.len());
            for item in seq {
                out.push(yaml_value_to_json(item)?);
            }
            Ok(serde_json::Value::Array(out))
        }
        serde_yaml_ng::Value::Mapping(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(yaml_key_to_string(k), yaml_value_to_json(v)?);
            }
            Ok(serde_json::Value::Object(out))
        }
        serde_yaml_ng::Value::Tagged(t) => yaml_value_to_json(&t.value),
    }
}

fn json_value_to_yaml(val: &serde_json::Value) -> serde_yaml_ng::Value {
    match val {
        serde_json::Value::Null => serde_yaml_ng::Value::Null,
        serde_json::Value::Bool(b) => serde_yaml_ng::Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                serde_yaml_ng::Value::Number(i.into())
            } else if let Some(u) = n.as_u64() {
                serde_yaml_ng::Value::Number(u.into())
            } else if let Some(f) = n.as_f64() {
                serde_yaml_ng::Value::Number(serde_yaml_ng::Number::from(f))
            } else {
                serde_yaml_ng::Value::String(n.to_string())
            }
        }
        serde_json::Value::String(s) => serde_yaml_ng::Value::String(s.clone()),
        serde_json::Value::Array(arr) => {
            serde_yaml_ng::Value::Sequence(arr.iter().map(json_value_to_yaml).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = serde_yaml_ng::Mapping::new();
            for (k, v) in map {
                out.insert(
                    serde_yaml_ng::Value::String(k.clone()),
                    json_value_to_yaml(v),
                );
            }
            serde_yaml_ng::Value::Mapping(out)
        }
    }
}

fn toml_value_to_json(val: &toml::Value) -> serde_json::Value {
    match val {
        toml::Value::String(s) => serde_json::Value::String(s.clone()),
        toml::Value::Integer(i) => serde_json::Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        toml::Value::Boolean(b) => serde_json::Value::Bool(*b),
        toml::Value::Datetime(dt) => serde_json::Value::String(dt.to_string()),
        toml::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(toml_value_to_json).collect())
        }
        toml::Value::Table(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k.clone(), toml_value_to_json(v));
            }
            serde_json::Value::Object(out)
        }
    }
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_pretty_prints_xml() {
        let raw = r#"<?xml version="1.0"?><root><item id="1">hello</item><empty/></root>"#;
        let val = validate_xml(raw);
        assert!(val.is_valid, "expected valid XML, got {:?}", val.error);
        let pretty = pretty_print_xml(raw).expect("pretty xml");
        assert!(pretty.contains("  <item id=\"1\">hello</item>"));
        assert!(pretty.contains("  <empty/>"));
    }

    #[test]
    fn detects_mismatched_unclosed_and_duplicate_attr_xml() {
        let bad = "<root><item>x</other></root>";
        let val = validate_xml(bad);
        assert!(!val.is_valid);
        let err = val.error.expect("err");
        assert!(
            err.message.contains("Mismatched"),
            "unexpected XML error: {:?}",
            err
        );

        let unclosed = "<root>\n  <a>\n    <b>\n  </a>";
        let unclosed_val = validate_xml(unclosed);
        assert!(!unclosed_val.is_valid);

        let dup_attr = r#"<root><item id="1" id="2"/></root>"#;
        let dup_val = validate_xml(dup_attr);
        assert!(!dup_val.is_valid);
        assert!(dup_val.error.expect("err").message.contains("Duplicate"));
    }

    #[test]
    fn validates_and_normalizes_yaml_including_cr_and_apostrophes() {
        let raw = "name: filepad   \rversion: 1\ritems:\r  - one  \r  - two\r";
        let val = validate_yaml(raw);
        assert!(val.is_valid, "expected valid YAML, got {:?}", val.error);
        let pretty = pretty_print_yaml(raw).expect("pretty yaml");
        assert_eq!(
            pretty,
            "name: filepad\nversion: 1\nitems:\n  - one\n  - two"
        );

        // Real YAML accepts apostrophes in unquoted scalars (regression test for old bug!)
        let apostrophe = "note: don't panic, it's valid YAML\nowner: O'Brien\n";
        assert!(validate_yaml(apostrophe).is_valid);

        // Multi-document YAML (e.g. Kubernetes manifests)
        let multi = "---\nkind: ConfigMap\n---\nkind: Service\n";
        let multi_val = validate_yaml(multi);
        assert!(multi_val.is_valid);
        assert!(multi_val.summary.contains("2 docs"));

        // Tabs for indentation must still fail with accurate line number.
        let tabbed = "a:\n\tb: 1";
        let tab_val = validate_yaml(tabbed);
        assert!(!tab_val.is_valid);
        assert_eq!(tab_val.error.expect("err").line, 2);
    }

    #[test]
    fn validates_and_formats_toml_including_cr_and_array_of_tables() {
        let raw = "[package]\rname=\"filepad\"\rversion= \"0.1.0\"\r[deps]\ra=1\r";
        let val = validate_toml(raw);
        assert!(val.is_valid, "expected valid TOML, got {:?}", val.error);
        let pretty = pretty_print_toml(raw).expect("pretty toml");
        assert!(validate_toml(&pretty).is_valid);
        assert!(pretty.contains("[package]\nname = \"filepad\"\nversion = \"0.1.0\""));
        assert!(pretty.contains("[deps]\na = 1"));

        // Repeated [[array_of_tables]] entries (regression test for old bug!)
        let aot = "\
[[products]]
name = \"Hammer\"
sku = 738594937

[[products]]
name = \"Nail\"
sku = 284758393
";
        assert!(validate_toml(aot).is_valid);

        let dup = "[a]\nx = 1\nx = 2\n";
        let dup_val = validate_toml(dup);
        assert!(!dup_val.is_valid);
        let err = dup_val.error.expect("err");
        assert!(err.message.contains("Duplicate"), "msg: {}", err.message);
        assert_eq!(err.line, 3);
    }

    #[test]
    fn flattens_yaml_toml_and_xml_into_unified_collapsible_tree() {
        let yaml = "server:\n  host: localhost\n  ports:\n    - 8080\n    - 8443\n";
        let yaml_tree = flatten_structured_tree(&FileKind::Yaml, yaml, 100).expect("yaml tree");
        assert!(!yaml_tree.truncated);
        assert!(
            yaml_tree
                .nodes
                .iter()
                .any(|n| n.path == "$.server.host" && n.raw_value == "localhost")
        );
        assert!(
            yaml_tree
                .nodes
                .iter()
                .any(|n| n.path == "$.server.ports[1]" && n.raw_value == "8443")
        );

        let toml = "[db]\nhost = \"127.0.0.1\"\n[[db.replicas]]\nport = 5432\n";
        let toml_tree = flatten_structured_tree(&FileKind::Toml, toml, 100).expect("toml tree");
        assert!(
            toml_tree
                .nodes
                .iter()
                .any(|n| n.path == "$.db.host" && n.raw_value == "127.0.0.1")
        );
        assert!(
            toml_tree
                .nodes
                .iter()
                .any(|n| n.path == "$.db.replicas[0].port" && n.raw_value == "5432")
        );

        let xml = r#"<catalog><book id="b1"><title>Rust</title></book><book id="b2"><title>GPUI</title></book></catalog>"#;
        let xml_tree = flatten_structured_tree(&FileKind::Xml, xml, 100).expect("xml tree");
        assert!(
            xml_tree
                .nodes
                .iter()
                .any(|n| n.path == "/catalog/book/@id" && n.raw_value == "b1")
        );
        assert!(
            xml_tree
                .nodes
                .iter()
                .any(|n| n.path == "/catalog/book[1]/title" && n.raw_value == "GPUI")
        );

        // Truncation reports accurate total_nodes while capping returned slice.
        let capped = flatten_structured_tree(&FileKind::Yaml, yaml, 2).expect("capped tree");
        assert_eq!(capped.nodes.len(), 2);
        assert!(capped.truncated);
        assert!(capped.total_nodes > 2);
    }

    #[test]
    fn matches_and_filters_structured_tree_preserving_ancestors() {
        let yaml = "app:\n  name: FilePad\n  theme: dark\ndb:\n  port: 5432\n";
        let tree = flatten_structured_tree(&FileKind::Yaml, yaml, 100).expect("tree");
        let filtered = filter_structured_tree(&tree.nodes, "5432");
        let paths: Vec<&str> = filtered.iter().map(|n| n.path.as_str()).collect();
        assert!(paths.contains(&"$"));
        assert!(paths.contains(&"$.db"));
        assert!(paths.contains(&"$.db.port"));
        assert!(!paths.contains(&"$.app"));
    }

    #[test]
    fn canonicalizes_yaml_with_sorted_keys_recursively() {
        let a = "z: 1\na:\n  y: true\n  x: false\n";
        let b = "a:\n  x: false\n  y: true\nz: 1\n";
        let ca = canonicalize_yaml(a).expect("canon a");
        let cb = canonicalize_yaml(b).expect("canon b");
        assert_eq!(ca, cb);
        assert!(ca.starts_with("a:\n"));
    }

    #[test]
    fn converts_between_json_yaml_and_toml() {
        let json = r#"{"package":{"name":"filepad","port":8080,"tags":["fast","rust"]}}"#;

        let as_yaml =
            convert_structured(&FileKind::Json, &FileKind::Yaml, json).expect("json->yaml");
        assert!(validate_yaml(&as_yaml).is_valid);

        let as_toml =
            convert_structured(&FileKind::Yaml, &FileKind::Toml, &as_yaml).expect("yaml->toml");
        assert!(validate_toml(&as_toml).is_valid);
        assert!(as_toml.contains("name = \"filepad\""));

        let back_to_json =
            convert_structured(&FileKind::Toml, &FileKind::Json, &as_toml).expect("toml->json");
        let orig: serde_json::Value = serde_json::from_str(json).unwrap();
        let roundtrip: serde_json::Value = serde_json::from_str(&back_to_json).unwrap();
        assert_eq!(orig, roundtrip);

        // Converting a JSON array root to TOML gives a clear error.
        let err = convert_structured(&FileKind::Json, &FileKind::Toml, "[1, 2, 3]").unwrap_err();
        assert!(err.contains("top-level table"));

        // Converting null values to TOML gives a clear error.
        let null_err =
            convert_structured(&FileKind::Json, &FileKind::Toml, r#"{"a": null}"#).unwrap_err();
        assert!(null_err.contains("null"));
    }
}
