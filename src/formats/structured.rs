use std::collections::HashSet;

use crate::document::split_lines_cr_aware;

/// Line/column diagnostic for invalid XML, YAML, or TOML input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl StructuredError {
    fn new(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            message: message.into(),
            line,
            column,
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

/// Validate well-formed tag nesting in XML text.
pub fn validate_xml(text: &str) -> StructuredValidation {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return StructuredValidation {
            is_valid: false,
            error: Some(StructuredError::new("XML document is empty", 1, 1)),
            summary: "Empty XML".to_string(),
        };
    }

    match parse_xml_tokens(trimmed) {
        Ok(tokens) => {
            let elements = tokens
                .iter()
                .filter(|t| matches!(t, XmlToken::Open { .. } | XmlToken::SelfClosing(_)))
                .count();
            StructuredValidation {
                is_valid: true,
                error: None,
                summary: format!("Valid XML ({elements} elements)"),
            }
        }
        Err(err) => StructuredValidation {
            is_valid: false,
            summary: format!("Invalid XML (Ln {}, Col {})", err.line, err.column),
            error: Some(err),
        },
    }
}

/// Pretty-print valid XML with 2-space indentation.
pub fn pretty_print_xml(text: &str) -> Result<String, StructuredError> {
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if trimmed.is_empty() {
        return Err(StructuredError::new("XML document is empty", 1, 1));
    }

    let tokens = parse_xml_tokens(trimmed)?;
    let mut out = String::new();
    let mut depth = 0usize;

    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            XmlToken::Open { name, raw } => {
                // Keep simple `<tag>text</tag>` inline on a single line.
                if i + 2 < tokens.len()
                    && let (XmlToken::Text(t), XmlToken::Close(close_name)) =
                        (&tokens[i + 1], &tokens[i + 2])
                    && close_name == name
                    && !t.contains('\n')
                    && t.len() <= 80
                {
                    push_indent(&mut out, depth);
                    out.push_str(raw);
                    out.push_str(t.trim());
                    out.push_str("</");
                    out.push_str(close_name);
                    out.push_str(">\n");
                    i += 3;
                    continue;
                }
                push_indent(&mut out, depth);
                out.push_str(raw);
                out.push('\n');
                depth += 1;
            }
            XmlToken::Close(name) => {
                depth = depth.saturating_sub(1);
                push_indent(&mut out, depth);
                out.push_str("</");
                out.push_str(name);
                out.push_str(">\n");
            }
            XmlToken::SelfClosing(raw)
            | XmlToken::Comment(raw)
            | XmlToken::Processing(raw)
            | XmlToken::Cdata(raw)
            | XmlToken::Decl(raw) => {
                push_indent(&mut out, depth);
                out.push_str(raw);
                out.push('\n');
            }
            XmlToken::Text(t) => {
                let clean = t.trim();
                if !clean.is_empty() {
                    push_indent(&mut out, depth);
                    out.push_str(clean);
                    out.push('\n');
                }
            }
        }
        i += 1;
    }

    Ok(out.trim_end_matches('\n').to_string())
}

enum XmlToken {
    Open { name: String, raw: String },
    Close(String),
    SelfClosing(String),
    Comment(String),
    Processing(String),
    Cdata(String),
    Decl(String),
    Text(String),
}

fn parse_xml_tokens(text: &str) -> Result<Vec<XmlToken>, StructuredError> {
    let mut tokens = Vec::new();
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;

    let advance_pos = |slice: &str, line: &mut usize, col: &mut usize| {
        let mut chars = slice.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                *line += 1;
                *col = 1;
            } else if ch == '\n' {
                *line += 1;
                *col = 1;
            } else {
                *col += 1;
            }
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let start_line = line;
            let start_col = col;
            let rest = &text[i..];

            if rest.starts_with("<!--") {
                let Some(end_rel) = rest.find("-->") else {
                    return Err(StructuredError::new("Unclosed XML comment", start_line, start_col));
                };
                let end = i + end_rel + 3;
                let raw = &text[i..end];
                advance_pos(raw, &mut line, &mut col);
                tokens.push(XmlToken::Comment(raw.to_string()));
                i = end;
                continue;
            }

            if rest.starts_with("<![CDATA[") {
                let Some(end_rel) = rest.find("]]>") else {
                    return Err(StructuredError::new("Unclosed CDATA section", start_line, start_col));
                };
                let end = i + end_rel + 3;
                let raw = &text[i..end];
                advance_pos(raw, &mut line, &mut col);
                tokens.push(XmlToken::Cdata(raw.to_string()));
                i = end;
                continue;
            }

            if rest.starts_with("<?") {
                let Some(end_rel) = rest.find("?>") else {
                    return Err(StructuredError::new(
                        "Unclosed XML processing instruction",
                        start_line,
                        start_col,
                    ));
                };
                let end = i + end_rel + 2;
                let raw = &text[i..end];
                advance_pos(raw, &mut line, &mut col);
                tokens.push(XmlToken::Processing(raw.to_string()));
                i = end;
                continue;
            }

            if rest.starts_with("<!") {
                let Some(end_rel) = find_tag_end(rest) else {
                    return Err(StructuredError::new(
                        "Unclosed XML declaration",
                        start_line,
                        start_col,
                    ));
                };
                let end = i + end_rel + 1;
                let raw = &text[i..end];
                advance_pos(raw, &mut line, &mut col);
                tokens.push(XmlToken::Decl(raw.to_string()));
                i = end;
                continue;
            }

            let Some(end_rel) = find_tag_end(rest) else {
                return Err(StructuredError::new("Unclosed XML tag", start_line, start_col));
            };
            let end = i + end_rel + 1;
            let raw = &text[i..end];
            advance_pos(raw, &mut line, &mut col);

            if let Some(after_slash) = raw.strip_prefix("</") {
                let name = after_slash
                    .trim_end_matches('>')
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return Err(StructuredError::new("Empty closing tag", start_line, start_col));
                }
                match stack.pop() {
                    Some((open_name, _, _)) if open_name == name => {
                        tokens.push(XmlToken::Close(name));
                    }
                    Some((open_name, _, _)) => {
                        return Err(StructuredError::new(
                            format!("Mismatched closing tag </{name}>; expected </{open_name}>"),
                            start_line,
                            start_col,
                        ));
                    }
                    None => {
                        return Err(StructuredError::new(
                            format!("Unexpected closing tag </{name}>"),
                            start_line,
                            start_col,
                        ));
                    }
                }
            } else {
                let inner = raw
                    .strip_prefix('<')
                    .and_then(|s| s.strip_suffix('>'))
                    .unwrap_or("")
                    .trim();
                let self_closing = inner.ends_with('/');
                let name_part = inner.trim_end_matches('/').trim();
                let name = name_part
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                if name.is_empty() {
                    return Err(StructuredError::new("Empty XML tag name", start_line, start_col));
                }
                if self_closing {
                    tokens.push(XmlToken::SelfClosing(raw.to_string()));
                } else {
                    stack.push((name.clone(), start_line, start_col));
                    tokens.push(XmlToken::Open {
                        name,
                        raw: raw.to_string(),
                    });
                }
            }

            i = end;
        } else {
            let next_lt = text[i..].find('<').map_or(text.len(), |rel| i + rel);
            let raw = &text[i..next_lt];
            advance_pos(raw, &mut line, &mut col);
            if !raw.trim().is_empty() {
                tokens.push(XmlToken::Text(raw.to_string()));
            }
            i = next_lt;
        }
    }

    if let Some((unclosed, l, c)) = stack.pop() {
        return Err(StructuredError::new(
            format!("Unclosed XML tag <{unclosed}>"),
            l,
            c,
        ));
    }

    Ok(tokens)
}

fn find_tag_end(rest: &str) -> Option<usize> {
    let mut in_quote: Option<char> = None;
    for (idx, ch) in rest.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
            '>' => return Some(idx),
            _ => {}
        }
    }
    None
}

/// Validate basic YAML structure (no tab indentation, balanced quotes on lines, colon syntax).
pub fn validate_yaml(text: &str) -> StructuredValidation {
    let lines = split_lines_cr_aware(text.strip_prefix('\u{FEFF}').unwrap_or(text));
    let mut kv_count = 0usize;
    let mut list_count = 0usize;

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let leading_ws: &str = raw
            .get(..raw.len() - raw.trim_start().len())
            .unwrap_or("");
        if let Some(tab_pos) = leading_ws.find('\t') {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid YAML (Ln {line_no}, Col {})", tab_pos + 1),
                error: Some(StructuredError::new(
                    "Tabs are not allowed for YAML indentation",
                    line_no,
                    tab_pos + 1,
                )),
            };
        }

        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
            continue;
        }

        if let Some(col) = find_unclosed_quote(trimmed) {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid YAML (Ln {line_no}, Col {col})"),
                error: Some(StructuredError::new("Unclosed quote in YAML line", line_no, col)),
            };
        }

        if trimmed.starts_with("- ") || trimmed == "-" {
            list_count += 1;
        } else if trimmed.contains(':') {
            kv_count += 1;
        }
    }

    StructuredValidation {
        is_valid: true,
        error: None,
        summary: format!("Valid YAML ({kv_count} keys, {list_count} list items)"),
    }
}

/// Normalize YAML formatting (convert CRLF/CR to LF, strip trailing whitespace, keep valid lines).
pub fn pretty_print_yaml(text: &str) -> Result<String, StructuredError> {
    let validation = validate_yaml(text);
    if let Some(err) = validation.error {
        return Err(err);
    }

    let lines = split_lines_cr_aware(text.strip_prefix('\u{FEFF}').unwrap_or(text));
    let mut out = Vec::with_capacity(lines.len());
    let mut prev_blank = false;

    for raw in lines {
        let trimmed_end = raw.trim_end();
        if trimmed_end.is_empty() {
            if !prev_blank && !out.is_empty() {
                out.push(String::new());
                prev_blank = true;
            }
            continue;
        }
        prev_blank = false;
        out.push(trimmed_end.to_string());
    }

    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }

    Ok(out.join("\n"))
}

/// Validate basic TOML structure (sections, key=value pairs, balanced quotes/brackets, duplicate keys).
pub fn validate_toml(text: &str) -> StructuredValidation {
    let lines = split_lines_cr_aware(text.strip_prefix('\u{FEFF}').unwrap_or(text));
    let mut current_section = String::new();
    let mut seen_keys: HashSet<(String, String)> = HashSet::new();
    let mut sections = 0usize;
    let mut keys = 0usize;
    let mut bracket_depth = 0usize;

    for (idx, raw) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        if bracket_depth > 0 {
            bracket_depth = update_bracket_depth(trimmed, bracket_depth);
            continue;
        }

        if let Some(col) = find_unclosed_quote(trimmed) {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid TOML (Ln {line_no}, Col {col})"),
                error: Some(StructuredError::new("Unclosed string literal", line_no, col)),
            };
        }

        if trimmed.starts_with('[') {
            let without_comment = strip_inline_comment(trimmed).trim();
            let is_array_table = without_comment.starts_with("[[") && without_comment.ends_with("]]");
            let is_table = without_comment.starts_with('[') && without_comment.ends_with(']');
            if !is_array_table && !is_table {
                return StructuredValidation {
                    is_valid: false,
                    summary: format!("Invalid TOML (Ln {line_no}, Col 1)"),
                    error: Some(StructuredError::new("Unclosed TOML table header", line_no, 1)),
                };
            }
            let name = without_comment
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            if name.is_empty() {
                return StructuredValidation {
                    is_valid: false,
                    summary: format!("Invalid TOML (Ln {line_no}, Col 2)"),
                    error: Some(StructuredError::new("Empty TOML table name", line_no, 2)),
                };
            }
            current_section = name.to_string();
            sections += 1;
            continue;
        }

        let Some((key_raw, val_raw)) = trimmed.split_once('=') else {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid TOML (Ln {line_no}, Col 1)"),
                error: Some(StructuredError::new(
                    "Expected `key = value` or `[section]`",
                    line_no,
                    1,
                )),
            };
        };

        let key = key_raw.trim();
        let val = val_raw.trim();
        if key.is_empty() {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid TOML (Ln {line_no}, Col 1)"),
                error: Some(StructuredError::new("Missing key before `=`", line_no, 1)),
            };
        }
        if val.is_empty() {
            let col = key_raw.len() + 2;
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid TOML (Ln {line_no}, Col {col})"),
                error: Some(StructuredError::new("Missing value after `=`", line_no, col)),
            };
        }

        if !seen_keys.insert((current_section.clone(), key.to_string())) {
            return StructuredValidation {
                is_valid: false,
                summary: format!("Invalid TOML (Ln {line_no}, Col 1)"),
                error: Some(StructuredError::new(
                    format!("Duplicate key `{key}` in section [{current_section}]"),
                    line_no,
                    1,
                )),
            };
        }

        bracket_depth = update_bracket_depth(strip_inline_comment(val), 0);
        keys += 1;
    }

    if bracket_depth > 0 {
        return StructuredValidation {
            is_valid: false,
            summary: "Invalid TOML (unclosed bracket)".to_string(),
            error: Some(StructuredError::new(
                "Unclosed `[` or `{` in TOML document",
                lines.len().max(1),
                1,
            )),
        };
    }

    StructuredValidation {
        is_valid: true,
        error: None,
        summary: format!("Valid TOML ({sections} sections, {keys} keys)"),
    }
}

/// Pretty-print TOML with consistent `key = value` spacing and blank lines before section headers.
pub fn pretty_print_toml(text: &str) -> Result<String, StructuredError> {
    let validation = validate_toml(text);
    if let Some(err) = validation.error {
        return Err(err);
    }

    let lines = split_lines_cr_aware(text.strip_prefix('\u{FEFF}').unwrap_or(text));
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut bracket_depth = 0usize;

    for raw in lines {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if !out.is_empty() && out.last().is_some_and(|l| !l.is_empty()) {
                out.push(String::new());
            }
            continue;
        }

        if bracket_depth > 0 || trimmed.starts_with('#') {
            bracket_depth = update_bracket_depth(strip_inline_comment(trimmed), bracket_depth);
            out.push(raw.trim_end().to_string());
            continue;
        }

        if trimmed.starts_with('[') {
            if !out.is_empty() && out.last().is_some_and(|l| !l.is_empty()) {
                out.push(String::new());
            }
            out.push(trimmed.to_string());
            continue;
        }

        if let Some((k, v)) = trimmed.split_once('=') {
            let formatted = format!("{} = {}", k.trim(), v.trim());
            bracket_depth = update_bracket_depth(strip_inline_comment(v.trim()), 0);
            out.push(formatted);
        } else {
            out.push(trimmed.to_string());
        }
    }

    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }

    Ok(out.join("\n"))
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn find_unclosed_quote(line: &str) -> Option<usize> {
    let mut in_quote: Option<(char, usize)> = None;
    let mut escaped = false;

    for (idx, ch) in line.char_indices() {
        if let Some((q, _)) = in_quote {
            if escaped {
                escaped = false;
                continue;
            }
            if q == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '#' {
            break;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some((ch, idx + 1));
        }
    }

    in_quote.map(|(_, col)| col)
}

fn strip_inline_comment(line: &str) -> &str {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
                continue;
            }
            if q == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn update_bracket_depth(line: &str, mut depth: usize) -> usize {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if let Some(q) = in_quote {
            if escaped {
                escaped = false;
                continue;
            }
            if q == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => in_quote = Some(ch),
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_pretty_prints_xml() {
        let raw = r#"<?xml version="1.0"?><root><item id="1">hello</item><empty/></root>"#;
        let val = validate_xml(raw);
        assert!(val.is_valid);
        let pretty = pretty_print_xml(raw).expect("pretty xml");
        assert!(pretty.contains("  <item id=\"1\">hello</item>"));
        assert!(pretty.contains("  <empty/>"));
    }

    #[test]
    fn detects_mismatched_and_unclosed_xml_tags() {
        let bad = "<root><item>x</other></root>";
        let val = validate_xml(bad);
        assert!(!val.is_valid);
        assert!(val.error.expect("err").message.contains("Mismatched"));

        let unclosed = "<root><a><b></a>";
        assert!(!validate_xml(unclosed).is_valid);
    }

    #[test]
    fn validates_and_normalizes_yaml_including_cr() {
        let raw = "name: filepad   \rversion: 1\ritems:\r  - one  \r  - two\r";
        let val = validate_yaml(raw);
        assert!(val.is_valid);
        let pretty = pretty_print_yaml(raw).expect("pretty yaml");
        assert_eq!(pretty, "name: filepad\nversion: 1\nitems:\n  - one\n  - two");

        let tabbed = "a:\n\tb: 1";
        assert!(!validate_yaml(tabbed).is_valid);
    }

    #[test]
    fn validates_and_formats_toml_including_cr() {
        let raw = "[package]\rname=\"filepad\"\rversion= \"0.1.0\"\r[deps]\ra=1\r";
        let val = validate_toml(raw);
        assert!(val.is_valid);
        let pretty = pretty_print_toml(raw).expect("pretty toml");
        assert_eq!(
            pretty,
            "[package]\nname = \"filepad\"\nversion = \"0.1.0\"\n\n[deps]\na = 1"
        );

        let dup = "[a]\nx = 1\nx = 2\n";
        let dup_val = validate_toml(dup);
        assert!(!dup_val.is_valid);
        assert!(dup_val.error.expect("err").message.contains("Duplicate"));
    }
}
