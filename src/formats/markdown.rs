/// Block-level Markdown AST node ready for GPUI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading { level: u8, text: String },
    Paragraph { text: String },
    BulletList { items: Vec<String> },
    OrderedList { start: usize, items: Vec<String> },
    CodeBlock { lang: Option<String>, code: String },
    Blockquote { lines: Vec<String> },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
    HorizontalRule,
}

/// Parse Markdown text into block-level AST nodes.
pub fn parse_markdown(text: &str) -> Vec<MarkdownBlock> {
    let lines: Vec<&str> = crate::document::split_lines_cr_aware(text);
    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block (``` or ~~~).
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if is_fence_close(lines[i].trim(), fence_char, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MarkdownBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // ATX Heading (# .. ######).
        if let Some((level, heading_text)) = parse_heading(trimmed) {
            blocks.push(MarkdownBlock::Heading {
                level,
                text: heading_text,
            });
            i += 1;
            continue;
        }

        // Horizontal rule (---, ***, ___).
        if is_horizontal_rule(trimmed) {
            blocks.push(MarkdownBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // Blockquote (> ...).
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if let Some(rest) = qt.strip_prefix('>') {
                    quote_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::Blockquote { lines: quote_lines });
            continue;
        }

        // GFM Table (header row followed by separator row |---|---|).
        if i + 1 < lines.len() && line.contains('|') && is_table_separator(lines[i + 1]) {
            let headers = split_table_row(line);
            i += 2;
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_line = lines[i];
                if row_line.trim().is_empty() || !row_line.contains('|') {
                    break;
                }
                let mut cells = split_table_row(row_line);
                if cells.len() < headers.len() {
                    cells.resize(headers.len(), String::new());
                }
                rows.push(cells);
                i += 1;
            }
            blocks.push(MarkdownBlock::Table { headers, rows });
            continue;
        }

        // Bullet list (-, *, +).
        if let Some(first_item) = strip_bullet_prefix(trimmed) {
            let mut items = vec![first_item.to_string()];
            i += 1;
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some(item) = strip_bullet_prefix(lt) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::BulletList { items });
            continue;
        }

        // Ordered list (1. item / 1) item).
        if let Some((start_num, first_item)) = strip_ordered_prefix(trimmed) {
            let mut items = vec![first_item.to_string()];
            i += 1;
            while i < lines.len() {
                let lt = lines[i].trim();
                if let Some((_, item)) = strip_ordered_prefix(lt) {
                    items.push(item.to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MarkdownBlock::OrderedList {
                start: start_num,
                items,
            });
            continue;
        }

        // Paragraph: consume contiguous non-blank lines until another block starts.
        let mut para_lines = vec![trimmed.to_string()];
        i += 1;
        while i < lines.len() {
            let nt = lines[i].trim();
            if nt.is_empty()
                || parse_fence_open(nt).is_some()
                || parse_heading(nt).is_some()
                || is_horizontal_rule(nt)
                || nt.starts_with('>')
                || strip_bullet_prefix(nt).is_some()
                || strip_ordered_prefix(nt).is_some()
            {
                break;
            }
            para_lines.push(nt.to_string());
            i += 1;
        }
        blocks.push(MarkdownBlock::Paragraph {
            text: para_lines.join(" "),
        });
    }

    blocks
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let ch = trimmed.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    if count < 3 {
        return None;
    }
    let rest = trimmed[count..].trim();
    let lang = if rest.is_empty() {
        None
    } else {
        rest.split_whitespace().next().map(ToOwned::to_owned)
    };
    Some((ch, count, lang))
}

fn is_fence_close(trimmed: &str, ch: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn parse_heading(trimmed: &str) -> Option<(u8, String)> {
    let level = trimmed.chars().take_while(|&c| c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    let rest = &trimmed[level..];
    if rest.is_empty() {
        return Some((level as u8, String::new()));
    }
    let text = rest.strip_prefix(' ')?;
    let cleaned = text.trim_end_matches('#').trim().to_string();
    Some((level as u8, cleaned))
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 3 {
        return false;
    }
    let first = chars[0];
    matches!(first, '-' | '*' | '_') && chars.iter().all(|&c| c == first)
}

fn strip_bullet_prefix(trimmed: &str) -> Option<&str> {
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(rest.trim());
        }
    }
    None
}

fn strip_ordered_prefix(trimmed: &str) -> Option<(usize, &str)> {
    let digit_end = trimmed
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit())
        .map(|(i, c)| i + c.len_utf8())
        .last()?;
    let num: usize = trimmed[..digit_end].parse().ok()?;
    let rest = &trimmed[digit_end..];
    if let Some(after) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
        Some((num, after.trim()))
    } else {
        None
    }
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim().trim_matches('|');
    if trimmed.is_empty() || !line.contains('|') {
        return false;
    }
    trimmed.split('|').all(|cell| {
        let c = cell.trim();
        !c.is_empty()
            && c.chars().all(|ch| ch == '-' || ch == ':')
            && c.contains('-')
    })
}

fn split_table_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|c| c.trim().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_core_markdown_blocks() {
        let md = "\
# Title

Hello world
second line.

- one
- two

1. first
2. second

> quote line

```rust
fn main() {}
```

| Name | Age |
| ---- | --- |
| Ann  | 30  |

---
";
        let blocks = parse_markdown(md);
        assert_eq!(blocks.len(), 8);
        assert_eq!(
            blocks[0],
            MarkdownBlock::Heading {
                level: 1,
                text: "Title".to_string()
            }
        );
        assert!(matches!(blocks[1], MarkdownBlock::Paragraph { .. }));
        assert!(matches!(blocks[2], MarkdownBlock::BulletList { ref items } if items.len() == 2));
        assert!(matches!(blocks[3], MarkdownBlock::OrderedList { start: 1, ref items } if items.len() == 2));
        assert!(matches!(blocks[4], MarkdownBlock::Blockquote { .. }));
        assert!(matches!(
            blocks[5],
            MarkdownBlock::CodeBlock { ref lang, ref code }
                if lang.as_deref() == Some("rust") && code == "fn main() {}"
        ));
        assert!(matches!(
            blocks[6],
            MarkdownBlock::Table { ref headers, ref rows }
                if headers == &["Name", "Age"] && rows.len() == 1
        ));
        assert_eq!(blocks[7], MarkdownBlock::HorizontalRule);
    }

    #[test]
    fn handles_empty_and_unclosed_fence() {
        assert!(parse_markdown("").is_empty());
        let blocks = parse_markdown("```py\nprint(1)");
        assert_eq!(blocks.len(), 1);
        assert!(matches!(blocks[0], MarkdownBlock::CodeBlock { .. }));
    }

    #[test]
    fn handles_pure_cr_markdown() {
        let md = "# Heading\r\rParagraph line\r- item\r";
        let blocks = parse_markdown(md);
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[0],
            MarkdownBlock::Heading {
                level: 1,
                text: "Heading".to_string()
            }
        );
    }
}
