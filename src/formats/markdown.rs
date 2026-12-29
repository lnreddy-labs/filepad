use std::borrow::Cow;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

/// Legacy block-level Markdown AST node kept for backwards compatibility with existing viewers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    BulletList {
        items: Vec<String>,
    },
    OrderedList {
        start: usize,
        items: Vec<String>,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    Blockquote {
        lines: Vec<String>,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    HorizontalRule,
}

/// Column alignment in a GFM Markdown table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlignment {
    None,
    Left,
    Center,
    Right,
}

impl From<Alignment> for TableAlignment {
    fn from(value: Alignment) -> Self {
        match value {
            Alignment::None => Self::None,
            Alignment::Left => Self::Left,
            Alignment::Center => Self::Center,
            Alignment::Right => Self::Right,
        }
    }
}

/// GitHub-flavored Markdown callout kind (`> [!NOTE]`, `> [!TIP]`, etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    /// Human-readable default label for the callout banner.
    pub fn label(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Important => "Important",
            Self::Warning => "Warning",
            Self::Caution => "Caution",
        }
    }

    /// Lowercase CSS class suffix for HTML export.
    pub fn css_class(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Tip => "tip",
            Self::Important => "important",
            Self::Warning => "warning",
            Self::Caution => "caution",
        }
    }

    /// Parse a leading `[!KIND]` marker on the first line of a blockquote.
    pub fn parse_marker(line: &str) -> Option<(Self, &str)> {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("[!")?;
        let close = rest.find(']')?;
        let token = &rest[..close];
        let kind = match token.to_ascii_uppercase().as_str() {
            "NOTE" => Self::Note,
            "TIP" => Self::Tip,
            "IMPORTANT" => Self::Important,
            "WARNING" => Self::Warning,
            "CAUTION" => Self::Caution,
            _ => return None,
        };
        let after = rest[close + 1..].trim();
        Some((kind, after))
    }
}

impl From<BlockQuoteKind> for CalloutKind {
    fn from(value: BlockQuoteKind) -> Self {
        match value {
            BlockQuoteKind::Note => Self::Note,
            BlockQuoteKind::Tip => Self::Tip,
            BlockQuoteKind::Important => Self::Important,
            BlockQuoteKind::Warning => Self::Warning,
            BlockQuoteKind::Caution => Self::Caution,
        }
    }
}

/// A single item inside a bullet, ordered, or task list (including nested depth & source offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownListItem {
    /// Nesting depth (`0` = top-level list item, `1` = first nested level, ...).
    pub depth: usize,
    /// 1-based item index when inside an ordered list, or `None` for bullet lists.
    pub ordered_index: Option<usize>,
    /// `Some(true)` for `[x]`/`[X]`, `Some(false)` for `[ ]`, `None` for regular list items.
    pub checked: Option<bool>,
    /// Inline Markdown text of the item (preserving formatting, links, and images).
    pub text: String,
    /// 0-based source line index in the original document.
    pub source_line: usize,
    /// Byte offset in the original document where this list item starts.
    pub byte_offset: usize,
}

/// Heading entry for the document Table of Contents outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocEntry {
    pub level: u8,
    pub text: String,
    /// 0-based source line index in the original document.
    pub source_line: usize,
    /// Explicit heading attribute ID (`{#my-id}`) or auto-generated slug.
    pub id: String,
}

/// Extracted YAML frontmatter block (`--- ... ---`) at the top of a Markdown file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frontmatter {
    /// Raw YAML content inside the `---` fences.
    pub raw: String,
    /// Top-level `key: value` display pairs (preserving document order).
    pub entries: Vec<(String, String)>,
    /// Number of lines consumed by the frontmatter block (including fences).
    pub line_count: usize,
}

/// Rich block-level Markdown AST node powered by `pulldown-cmark`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichMarkdownBlock {
    Heading {
        level: u8,
        text: String,
        id: Option<String>,
        source_line: usize,
    },
    Paragraph {
        text: String,
        source_line: usize,
    },
    List {
        ordered: bool,
        start: usize,
        items: Vec<MarkdownListItem>,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
        source_line: usize,
    },
    Blockquote {
        lines: Vec<String>,
        source_line: usize,
    },
    Callout {
        kind: CalloutKind,
        title: String,
        lines: Vec<String>,
        source_line: usize,
    },
    Table {
        headers: Vec<String>,
        alignments: Vec<TableAlignment>,
        rows: Vec<Vec<String>>,
        source_line: usize,
    },
    Image {
        alt: String,
        src: String,
        title: String,
        source_line: usize,
    },
    FootnoteDefinition {
        label: String,
        text: String,
        source_line: usize,
    },
    HorizontalRule,
}

/// Complete parsed Markdown document with frontmatter, TOC outline, and rich blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMarkdown {
    pub frontmatter: Option<Frontmatter>,
    pub toc: Vec<TocEntry>,
    pub blocks: Vec<RichMarkdownBlock>,
}

fn cmark_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_HEADING_ATTRIBUTES
        | Options::ENABLE_GFM
}

fn heading_level_u8(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Compute the starting byte offset of each line (handling `\r\n`, `\n`, and pure `\r`).
fn compute_line_starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut starts = vec![0usize];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            starts.push(i);
        } else if bytes[i] == b'\n' {
            i += 1;
            starts.push(i);
        } else {
            i += 1;
        }
    }
    starts
}

/// Map a byte offset in the original document to a 0-based line index.
fn line_for_byte_offset(line_starts: &[usize], offset: usize) -> usize {
    match line_starts.binary_search(&offset) {
        Ok(idx) => idx,
        Err(idx) => idx.saturating_sub(1),
    }
}

/// Replace lone `\r` (classic Mac CR) with `\n` while preserving 1:1 byte offsets.
fn normalize_lone_cr_preserving_offsets(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let has_lone_cr = bytes
        .iter()
        .enumerate()
        .any(|(i, &b)| b == b'\r' && bytes.get(i + 1) != Some(&b'\n'));
    if !has_lone_cr {
        return Cow::Borrowed(text);
    }
    let mut out = Vec::with_capacity(bytes.len());
    for i in 0..bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            out.push(b'\n');
        } else {
            out.push(bytes[i]);
        }
    }
    // Safe: we only replaced ASCII 0x0D with ASCII 0x0A.
    Cow::Owned(String::from_utf8(out).unwrap_or_else(|_| text.to_string()))
}

/// Extract YAML frontmatter (`--- ... ---`) at the beginning of a Markdown document.
///
/// Returns `Some((frontmatter, body_byte_offset))` where `body_byte_offset` points to the
/// first byte after the closing frontmatter delimiter line.
pub fn extract_frontmatter(text: &str) -> Option<(Frontmatter, usize)> {
    let bom_len = if text.starts_with('\u{FEFF}') { 3 } else { 0 };
    let rest = &text[bom_len..];
    let (first_line, after_first) = split_first_line(rest)?;
    if first_line.trim_end() != "---" {
        return None;
    }

    let mut pos = after_first;
    let content_start = pos;
    let mut line_count = 1usize;

    while pos <= rest.len() {
        let (line, next_pos) = split_first_line(&rest[pos..])?;
        line_count += 1;
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            let raw = rest[content_start..pos].to_string();
            let raw_normalized = normalize_lone_cr_preserving_offsets(&raw);
            let parsed_entries = if raw_normalized.trim().is_empty() {
                Vec::new()
            } else {
                // Only accept as frontmatter if the block parses as a valid YAML mapping.
                let val: serde_yaml_ng::Value = serde_yaml_ng::from_str(&raw_normalized).ok()?;
                let map = val.as_mapping()?;
                map.iter()
                    .map(|(k, v)| (yaml_scalar_preview(k), yaml_scalar_preview(v)))
                    .collect()
            };
            let fm = Frontmatter {
                raw: raw.trim_end_matches(['\r', '\n']).to_string(),
                entries: parsed_entries,
                line_count,
            };
            return Some((fm, bom_len + pos + next_pos));
        }
        if next_pos == 0 {
            return None;
        }
        pos += next_pos;
    }
    None
}

fn split_first_line(s: &str) -> Option<(&str, usize)> {
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'\r' {
            let next = if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i + 2
            } else {
                i + 1
            };
            return Some((&s[..i], next));
        }
        if bytes[i] == b'\n' {
            return Some((&s[..i], i + 1));
        }
    }
    Some((s, s.len()))
}

fn yaml_scalar_preview(v: &serde_yaml_ng::Value) -> String {
    match v {
        serde_yaml_ng::Value::Null => "null".to_string(),
        serde_yaml_ng::Value::Bool(b) => b.to_string(),
        serde_yaml_ng::Value::Number(n) => n.to_string(),
        serde_yaml_ng::Value::String(s) => s.clone(),
        serde_yaml_ng::Value::Sequence(seq) => {
            let items: Vec<String> = seq.iter().map(yaml_scalar_preview).collect();
            format!("[{}]", items.join(", "))
        }
        serde_yaml_ng::Value::Mapping(map) => format!("{{{} keys}}", map.len()),
        serde_yaml_ng::Value::Tagged(t) => format!("{} {}", t.tag, yaml_scalar_preview(&t.value)),
    }
}

fn slugify_heading(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    let mut last_dash = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                slug.push(lc);
            }
            last_dash = false;
        } else if (ch == ' ' || ch == '-' || ch == '_') && !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

#[derive(Default)]
struct InlineCollector {
    /// Inline text preserving Markdown formatting (`**bold**`, `*em*`, `` `code` ``, `[a](b)`, `![alt](src)`).
    formatted: String,
    /// Plain text stripped of Markdown delimiters (used for TOC headings & alt text).
    plain: String,
    /// Active link destinations stack: `(dest_url, text_start_in_formatted)`.
    link_stack: Vec<(String, usize)>,
    /// Active image stack: `(src, title, alt_start_in_formatted, alt_start_in_plain)`.
    image_stack: Vec<(String, String, usize, usize)>,
    /// Standalone image candidate if the block contains only a single image.
    standalone_image: Option<(String, String, String)>,
    /// True if any non-whitespace content outside a single standalone image appeared.
    has_non_image_content: bool,
    image_count: usize,
}

impl InlineCollector {
    fn clear(&mut self) {
        self.formatted.clear();
        self.plain.clear();
        self.link_stack.clear();
        self.image_stack.clear();
        self.standalone_image = None;
        self.has_non_image_content = false;
        self.image_count = 0;
    }

    fn is_empty(&self) -> bool {
        self.formatted.trim().is_empty() && self.standalone_image.is_none()
    }

    fn push_event(&mut self, event: &Event<'_>, soft_break_str: &str) {
        match event {
            Event::Text(t) => {
                if self.image_stack.is_empty() && !t.trim().is_empty() {
                    self.has_non_image_content = true;
                }
                self.formatted.push_str(t);
                self.plain.push_str(t);
            }
            Event::Code(c) => {
                if self.image_stack.is_empty() {
                    self.has_non_image_content = true;
                }
                self.formatted.push('`');
                self.formatted.push_str(c);
                self.formatted.push('`');
                self.plain.push_str(c);
            }
            Event::Html(h) | Event::InlineHtml(h) => {
                if self.image_stack.is_empty() && !h.trim().is_empty() {
                    self.has_non_image_content = true;
                }
                self.formatted.push_str(h);
                self.plain.push_str(h);
            }
            Event::FootnoteReference(label) => {
                if self.image_stack.is_empty() {
                    self.has_non_image_content = true;
                }
                self.formatted.push_str("[^");
                self.formatted.push_str(label);
                self.formatted.push(']');
                self.plain.push_str("[^");
                self.plain.push_str(label);
                self.plain.push(']');
            }
            Event::SoftBreak => {
                self.formatted.push_str(soft_break_str);
                self.plain.push_str(soft_break_str);
            }
            Event::HardBreak => {
                self.formatted.push('\n');
                self.plain.push('\n');
            }
            Event::Start(Tag::Strong) | Event::End(TagEnd::Strong) => {
                self.formatted.push_str("**");
            }
            Event::Start(Tag::Emphasis) | Event::End(TagEnd::Emphasis) => {
                self.formatted.push('*');
            }
            Event::Start(Tag::Strikethrough) | Event::End(TagEnd::Strikethrough) => {
                self.formatted.push_str("~~");
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.has_non_image_content = true;
                self.formatted.push('[');
                self.link_stack
                    .push((dest_url.to_string(), self.formatted.len()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((dest_url, _)) = self.link_stack.pop() {
                    self.formatted.push_str("](");
                    self.formatted.push_str(&dest_url);
                    self.formatted.push(')');
                }
            }
            Event::Start(Tag::Image {
                dest_url, title, ..
            }) => {
                self.image_count += 1;
                self.formatted.push_str("![");
                self.image_stack.push((
                    dest_url.to_string(),
                    title.to_string(),
                    self.formatted.len(),
                    self.plain.len(),
                ));
            }
            Event::End(TagEnd::Image) => {
                if let Some((src, title, fmt_start, plain_start)) = self.image_stack.pop() {
                    let alt = self.plain[plain_start..].to_string();
                    let _ = fmt_start;
                    self.formatted.push_str("](");
                    self.formatted.push_str(&src);
                    self.formatted.push(')');
                    if self.image_count == 1 && !self.has_non_image_content {
                        self.standalone_image = Some((alt, src, title));
                    } else {
                        self.standalone_image = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn take_standalone_image(&mut self) -> Option<(String, String, String)> {
        if self.image_count == 1 && !self.has_non_image_content {
            self.standalone_image.take()
        } else {
            None
        }
    }
}

struct ListLevelState {
    ordered: bool,
    next_index: usize,
}

struct ActiveListItem {
    depth: usize,
    ordered_index: Option<usize>,
    checked: Option<bool>,
    source_line: usize,
    byte_offset: usize,
    flushed: bool,
}

struct TableState {
    alignments: Vec<TableAlignment>,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    current_row: Vec<String>,
    in_head: bool,
    source_line: usize,
}

struct BlockquoteState {
    kind: Option<CalloutKind>,
    lines: Vec<String>,
    source_line: usize,
}

struct HeadingState {
    level: u8,
    id: Option<String>,
    source_line: usize,
}

struct CodeBlockState {
    lang: Option<String>,
    code: String,
    source_line: usize,
}

struct FootnoteState {
    label: String,
    text: String,
    source_line: usize,
}

/// Parse Markdown text into a complete rich AST (`ParsedMarkdown`) using `pulldown-cmark`.
pub fn parse_markdown_document(text: &str) -> ParsedMarkdown {
    if text.is_empty() {
        return ParsedMarkdown {
            frontmatter: None,
            toc: Vec::new(),
            blocks: Vec::new(),
        };
    }

    let line_starts = compute_line_starts(text);
    let (frontmatter, body_offset) = match extract_frontmatter(text) {
        Some((fm, off)) => (Some(fm), off),
        None => (None, 0),
    };

    let body_raw = &text[body_offset..];
    let body_norm = normalize_lone_cr_preserving_offsets(body_raw);
    let parser = Parser::new_ext(&body_norm, cmark_options()).into_offset_iter();

    let mut blocks: Vec<RichMarkdownBlock> = Vec::new();
    let mut toc: Vec<TocEntry> = Vec::new();
    let mut inline = InlineCollector::default();

    let mut heading: Option<HeadingState> = None;
    let mut in_paragraph: Option<usize> = None;
    let mut code_block: Option<CodeBlockState> = None;
    let mut blockquote: Option<BlockquoteState> = None;
    let mut table: Option<TableState> = None;
    let mut footnote: Option<FootnoteState> = None;

    // List state: a top-level list collects all nested items with their `depth`.
    let mut list_stack: Vec<ListLevelState> = Vec::new();
    let mut list_items_buf: Vec<MarkdownListItem> = Vec::new();
    let mut top_list_ordered = false;
    let mut top_list_start = 1usize;
    let mut active_items: Vec<ActiveListItem> = Vec::new();

    for (event, range) in parser {
        let orig_offset = body_offset + range.start;
        let source_line = line_for_byte_offset(&line_starts, orig_offset);

        // Inside a fenced or indented code block, only capture raw text until End(CodeBlock).
        if let Some(ref mut cb) = code_block {
            match event {
                Event::Text(t) => cb.code.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    let finished = code_block.take().expect("code block active");
                    let code = finished
                        .code
                        .trim_end_matches('\n')
                        .trim_end_matches('\r')
                        .to_string();
                    blocks.push(RichMarkdownBlock::CodeBlock {
                        lang: finished.lang,
                        code,
                        source_line: finished.source_line,
                    });
                }
                _ => {}
            }
            continue;
        }

        // Inside a footnote definition, accumulate its text.
        if let Some(ref mut fn_state) = footnote {
            match event {
                Event::End(TagEnd::FootnoteDefinition) => {
                    if !inline.is_empty() {
                        if !fn_state.text.is_empty() {
                            fn_state.text.push('\n');
                        }
                        fn_state.text.push_str(inline.formatted.trim());
                        inline.clear();
                    }
                    let finished = footnote.take().expect("footnote active");
                    blocks.push(RichMarkdownBlock::FootnoteDefinition {
                        label: finished.label,
                        text: finished.text,
                        source_line: finished.source_line,
                    });
                }
                Event::End(TagEnd::Paragraph) => {
                    if !inline.is_empty() {
                        if !fn_state.text.is_empty() {
                            fn_state.text.push('\n');
                        }
                        fn_state.text.push_str(inline.formatted.trim());
                        inline.clear();
                    }
                }
                _ => {
                    inline.push_event(&event, " ");
                }
            }
            continue;
        }

        // Inside a table, capture header cells and body cells with inline formatting.
        if let Some(ref mut tbl) = table {
            match event {
                Event::Start(Tag::TableHead) => {
                    tbl.in_head = true;
                    tbl.current_row.clear();
                }
                Event::End(TagEnd::TableHead) => {
                    tbl.headers = std::mem::take(&mut tbl.current_row);
                    tbl.in_head = false;
                }
                Event::Start(Tag::TableRow) => {
                    tbl.current_row.clear();
                }
                Event::End(TagEnd::TableRow) => {
                    let mut row = std::mem::take(&mut tbl.current_row);
                    if row.len() < tbl.headers.len() {
                        row.resize(tbl.headers.len(), String::new());
                    }
                    tbl.rows.push(row);
                }
                Event::Start(Tag::TableCell) => {
                    inline.clear();
                }
                Event::End(TagEnd::TableCell) => {
                    let cell = inline.formatted.trim().to_string();
                    inline.clear();
                    tbl.current_row.push(cell);
                }
                Event::End(TagEnd::Table) => {
                    let finished = table.take().expect("table active");
                    blocks.push(RichMarkdownBlock::Table {
                        headers: finished.headers,
                        alignments: finished.alignments,
                        rows: finished.rows,
                        source_line: finished.source_line,
                    });
                }
                _ => {
                    inline.push_event(&event, " ");
                }
            }
            continue;
        }

        // Inside a blockquote or GitHub callout.
        if let Some(ref mut bq) = blockquote {
            match event {
                Event::Start(Tag::Paragraph) => {
                    inline.clear();
                }
                Event::End(TagEnd::Paragraph) => {
                    let text = inline.formatted.trim().to_string();
                    inline.clear();
                    for line in text.split('\n') {
                        bq.lines.push(line.trim().to_string());
                    }
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    if !inline.is_empty() {
                        let text = inline.formatted.trim().to_string();
                        inline.clear();
                        for line in text.split('\n') {
                            bq.lines.push(line.trim().to_string());
                        }
                    }
                    let finished = blockquote.take().expect("blockquote active");
                    blocks.push(finalize_blockquote(finished));
                }
                _ => {
                    inline.push_event(&event, "\n");
                }
            }
            continue;
        }

        // Inside a list (possibly nested).
        if !list_stack.is_empty() {
            match event {
                Event::Start(Tag::List(start_opt)) => {
                    // Flush the parent item's text before collecting nested items.
                    if let Some(parent) = active_items.last_mut()
                        && !parent.flushed
                    {
                        list_items_buf.push(MarkdownListItem {
                            depth: parent.depth,
                            ordered_index: parent.ordered_index,
                            checked: parent.checked,
                            text: inline.formatted.trim().to_string(),
                            source_line: parent.source_line,
                            byte_offset: parent.byte_offset,
                        });
                        inline.clear();
                        parent.flushed = true;
                    }
                    let ordered = start_opt.is_some();
                    let start = start_opt.unwrap_or(1) as usize;
                    list_stack.push(ListLevelState {
                        ordered,
                        next_index: start,
                    });
                }
                Event::End(TagEnd::List(_)) => {
                    list_stack.pop();
                    if list_stack.is_empty() {
                        blocks.push(RichMarkdownBlock::List {
                            ordered: top_list_ordered,
                            start: top_list_start,
                            items: std::mem::take(&mut list_items_buf),
                        });
                    }
                }
                Event::Start(Tag::Item) => {
                    inline.clear();
                    let depth = list_stack.len().saturating_sub(1);
                    let ordered_index = list_stack.last_mut().and_then(|lvl| {
                        if lvl.ordered {
                            let idx = lvl.next_index;
                            lvl.next_index += 1;
                            Some(idx)
                        } else {
                            None
                        }
                    });
                    active_items.push(ActiveListItem {
                        depth,
                        ordered_index,
                        checked: None,
                        source_line,
                        byte_offset: orig_offset,
                        flushed: false,
                    });
                }
                Event::TaskListMarker(checked) => {
                    if let Some(item) = active_items.last_mut() {
                        item.checked = Some(checked);
                    }
                }
                Event::End(TagEnd::Item) => {
                    if let Some(item) = active_items.pop() {
                        if !item.flushed {
                            list_items_buf.push(MarkdownListItem {
                                depth: item.depth,
                                ordered_index: item.ordered_index,
                                checked: item.checked,
                                text: inline.formatted.trim().to_string(),
                                source_line: item.source_line,
                                byte_offset: item.byte_offset,
                            });
                            inline.clear();
                        } else if !inline.is_empty() {
                            // Trailing paragraph after a nested list inside the same item.
                            list_items_buf.push(MarkdownListItem {
                                depth: item.depth,
                                ordered_index: None,
                                checked: None,
                                text: inline.formatted.trim().to_string(),
                                source_line,
                                byte_offset: orig_offset,
                            });
                            inline.clear();
                        }
                    }
                }
                Event::Start(Tag::Paragraph) => {}
                Event::End(TagEnd::Paragraph) => {
                    if !inline.formatted.is_empty() {
                        inline.formatted.push(' ');
                        inline.plain.push(' ');
                    }
                }
                _ => {
                    inline.push_event(&event, " ");
                }
            }
            continue;
        }

        // Top-level events.
        match event {
            Event::Start(Tag::Heading { level, id, .. }) => {
                inline.clear();
                heading = Some(HeadingState {
                    level: heading_level_u8(level),
                    id: id.map(|s| s.to_string()),
                    source_line,
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(h) = heading.take() {
                    let formatted_text = inline.formatted.trim().to_string();
                    let plain_text = inline.plain.trim().to_string();
                    inline.clear();
                    let toc_id = h.id.clone().unwrap_or_else(|| slugify_heading(&plain_text));
                    toc.push(TocEntry {
                        level: h.level,
                        text: plain_text,
                        source_line: h.source_line,
                        id: toc_id,
                    });
                    blocks.push(RichMarkdownBlock::Heading {
                        level: h.level,
                        text: formatted_text,
                        id: h.id,
                        source_line: h.source_line,
                    });
                }
            }
            Event::Start(Tag::Paragraph) => {
                inline.clear();
                in_paragraph = Some(source_line);
            }
            Event::End(TagEnd::Paragraph) => {
                if let Some(p_line) = in_paragraph.take() {
                    if let Some((alt, src, title)) = inline.take_standalone_image() {
                        inline.clear();
                        blocks.push(RichMarkdownBlock::Image {
                            alt,
                            src,
                            title,
                            source_line: p_line,
                        });
                    } else {
                        let text = inline.formatted.trim().to_string();
                        inline.clear();
                        if !text.is_empty() {
                            blocks.push(RichMarkdownBlock::Paragraph {
                                text,
                                source_line: p_line,
                            });
                        }
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let first = info.split_whitespace().next().unwrap_or("");
                        if first.is_empty() {
                            None
                        } else {
                            Some(first.to_string())
                        }
                    }
                    CodeBlockKind::Indented => None,
                };
                code_block = Some(CodeBlockState {
                    lang,
                    code: String::new(),
                    source_line,
                });
            }
            Event::Start(Tag::BlockQuote(kind)) => {
                inline.clear();
                blockquote = Some(BlockquoteState {
                    kind: kind.map(CalloutKind::from),
                    lines: Vec::new(),
                    source_line,
                });
            }
            Event::Start(Tag::List(start_opt)) => {
                inline.clear();
                top_list_ordered = start_opt.is_some();
                top_list_start = start_opt.unwrap_or(1) as usize;
                list_items_buf.clear();
                active_items.clear();
                list_stack.push(ListLevelState {
                    ordered: top_list_ordered,
                    next_index: top_list_start,
                });
            }
            Event::Start(Tag::Table(alignments)) => {
                inline.clear();
                table = Some(TableState {
                    alignments: alignments.into_iter().map(TableAlignment::from).collect(),
                    headers: Vec::new(),
                    rows: Vec::new(),
                    current_row: Vec::new(),
                    in_head: false,
                    source_line,
                });
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                inline.clear();
                footnote = Some(FootnoteState {
                    label: label.to_string(),
                    text: String::new(),
                    source_line,
                });
            }
            Event::Rule => {
                blocks.push(RichMarkdownBlock::HorizontalRule);
            }
            Event::Start(Tag::HtmlBlock) | Event::End(TagEnd::HtmlBlock) => {}
            _ => {
                if heading.is_some() || in_paragraph.is_some() {
                    inline.push_event(&event, " ");
                }
            }
        }
    }

    ParsedMarkdown {
        frontmatter,
        toc,
        blocks,
    }
}

fn finalize_blockquote(mut bq: BlockquoteState) -> RichMarkdownBlock {
    // 1. Native GFM callout parsed via pulldown-cmark ENABLE_GFM.
    if let Some(kind) = bq.kind {
        return RichMarkdownBlock::Callout {
            kind,
            title: kind.label().to_string(),
            lines: bq.lines,
            source_line: bq.source_line,
        };
    }

    // 2. Fallback detection for callouts with optional custom title on line 1
    //    e.g. `> [!NOTE] Custom Title`.
    if let Some(first) = bq.lines.first().cloned()
        && let Some((kind, custom_title)) = CalloutKind::parse_marker(&first)
    {
        bq.lines.remove(0);
        let title = if custom_title.is_empty() {
            kind.label().to_string()
        } else {
            custom_title.to_string()
        };
        return RichMarkdownBlock::Callout {
            kind,
            title,
            lines: bq.lines,
            source_line: bq.source_line,
        };
    }

    RichMarkdownBlock::Blockquote {
        lines: bq.lines,
        source_line: bq.source_line,
    }
}

/// Extract the Table of Contents heading outline from Markdown text.
pub fn extract_toc(text: &str) -> Vec<TocEntry> {
    parse_markdown_document(text).toc
}

/// Parse Markdown text into legacy block-level AST nodes (powered by `pulldown-cmark`).
pub fn parse_markdown(text: &str) -> Vec<MarkdownBlock> {
    let parsed = parse_markdown_document(text);
    parsed
        .blocks
        .into_iter()
        .map(|block| match block {
            RichMarkdownBlock::Heading { level, text, .. } => {
                MarkdownBlock::Heading { level, text }
            }
            RichMarkdownBlock::Paragraph { text, .. } => MarkdownBlock::Paragraph { text },
            RichMarkdownBlock::List {
                ordered,
                start,
                items,
            } => {
                let projected: Vec<String> = items
                    .into_iter()
                    .map(|item| {
                        let indent = "  ".repeat(item.depth);
                        match item.checked {
                            Some(true) => format!("{indent}[x] {}", item.text),
                            Some(false) => format!("{indent}[ ] {}", item.text),
                            None => format!("{indent}{}", item.text),
                        }
                    })
                    .collect();
                if ordered {
                    MarkdownBlock::OrderedList {
                        start,
                        items: projected,
                    }
                } else {
                    MarkdownBlock::BulletList { items: projected }
                }
            }
            RichMarkdownBlock::CodeBlock { lang, code, .. } => {
                MarkdownBlock::CodeBlock { lang, code }
            }
            RichMarkdownBlock::Blockquote { lines, .. } => MarkdownBlock::Blockquote { lines },
            RichMarkdownBlock::Callout {
                title, mut lines, ..
            } => {
                lines.insert(0, format!("**{title}**"));
                MarkdownBlock::Blockquote { lines }
            }
            RichMarkdownBlock::Table { headers, rows, .. } => {
                MarkdownBlock::Table { headers, rows }
            }
            RichMarkdownBlock::Image { alt, src, .. } => MarkdownBlock::Paragraph {
                text: format!("![{alt}]({src})"),
            },
            RichMarkdownBlock::FootnoteDefinition { label, text, .. } => MarkdownBlock::Paragraph {
                text: format!("[^{label}]: {text}"),
            },
            RichMarkdownBlock::HorizontalRule => MarkdownBlock::HorizontalRule,
        })
        .collect()
}

/// Toggle a GFM task list checkbox (`[ ]` <-> `[x]`) on 0-based `line_idx`.
///
/// Preserves original indentation, list marker (`-`, `*`, `+`, or `1.`), and line endings (`\r\n`, `\n`, `\r`).
/// Returns `None` if `line_idx` is out of bounds or the line is not a task list item.
pub fn toggle_markdown_task(text: &str, line_idx: usize) -> Option<String> {
    let line_starts = compute_line_starts(text);
    let start = *line_starts.get(line_idx)?;
    if start >= text.len() {
        return None;
    }
    let next_start = line_starts.get(line_idx + 1).copied().unwrap_or(text.len());
    let line_slice = &text[start..next_start];
    let line_body = line_slice.trim_end_matches(['\r', '\n']);

    // Allow optional leading whitespace and optional blockquote `>` prefixes.
    let mut i = 0usize;
    let bytes = line_body.as_bytes();
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t' || bytes[i] == b'>') {
        i += 1;
    }

    // Match bullet marker (`- `, `* `, `+ `) or ordered marker (`1. `, `1) `).
    if i >= bytes.len() {
        return None;
    }
    if matches!(bytes[i], b'-' | b'*' | b'+') {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i >= bytes.len() || !matches!(bytes[i], b'.' | b')') {
            return None;
        }
        i += 1;
    } else {
        return None;
    }

    // Require at least one space/tab after list marker.
    let ws_start = i;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    if i == ws_start {
        return None;
    }

    // Match `[ ]`, `[x]`, or `[X]` followed by whitespace or EOL.
    if i + 3 > bytes.len() || bytes[i] != b'[' || bytes[i + 2] != b']' {
        return None;
    }
    let mark = bytes[i + 1];
    let replacement = match mark {
        b' ' => 'x',
        b'x' | b'X' => ' ',
        _ => return None,
    };
    if i + 3 < bytes.len() && !matches!(bytes[i + 3], b' ' | b'\t') {
        return None;
    }

    let toggle_pos = start + i + 1;
    let mut updated = String::with_capacity(text.len());
    updated.push_str(&text[..toggle_pos]);
    updated.push(replacement);
    updated.push_str(&text[toggle_pos + 1..]);
    Some(updated)
}

/// Strictly sanitize a URI for HTML export (defends against `javascript:`, `vbscript:`, `data:`,
/// `file:`, `ms-msdt:`, protocol-relative UNC/external links, and control-char scheme smuggling).
///
/// Allowed URIs:
/// - `http://...`, `https://...`, `mailto:...`
/// - `#fragment`
/// - Relative paths without a scheme before the first `/`, `?`, or `#` (excluding `//...` and `\...`)
pub fn sanitize_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }

    // Reject any ASCII control characters (prevents `java\tscript:`, `java\nscript:`, NUL smuggling).
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return None;
    }

    // Reject protocol-relative URLs (`//evil.com`, `//server/share`) and backslashes (`\\server\share`).
    if trimmed.starts_with("//") || trimmed.starts_with('\\') {
        return None;
    }

    // Fragment-only links are always safe.
    if trimmed.starts_with('#') {
        return Some(trimmed.to_string());
    }

    // Inspect potential scheme (strip spaces as browsers tolerate whitespace around schemes).
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let lower = compact.to_ascii_lowercase();

    // Explicitly allow http://, https://, mailto:.
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
    {
        return Some(trimmed.to_string());
    }

    // Check if there is a colon before the first `/`, `?`, or `#` — that indicates an unapproved scheme
    // (e.g. `javascript:`, `vbscript:`, `data:`, `file:`, `ms-msdt:`, `search-ms:`, `smb:`, etc.).
    let scheme_boundary = lower.find(['/', '?', '#']).unwrap_or(lower.len());
    let prefix = &lower[..scheme_boundary];
    if prefix.contains(':') {
        return None;
    }

    // Also block HTML entity tricks or encoded colons (`%3a`) in the leading path segment.
    if prefix.contains("%3a") || prefix.contains('&') {
        return None;
    }

    Some(trimmed.to_string())
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Export Markdown to a clean, self-contained standalone HTML5 document with inline CSS
/// and strict URI & raw-HTML sanitization (preventing XSS and CVE-2026-20841-style RCE).
pub fn export_markdown_to_html(md: &str, title: &str) -> String {
    let (frontmatter, body_offset) = match extract_frontmatter(md) {
        Some((fm, off)) => (Some(fm), off),
        None => (None, 0),
    };

    let body_raw = &md[body_offset..];
    let body_norm = normalize_lone_cr_preserving_offsets(body_raw);
    let parser = Parser::new_ext(&body_norm, cmark_options());

    // Sanitize every event before passing to `pulldown_cmark::html::push_html`.
    let mut sanitized_events: Vec<Event<'_>> = Vec::new();
    let mut unsafe_link_stack: Vec<bool> = Vec::new();
    let mut inside_unsafe_image = false;
    let mut unsafe_image_alt = String::new();

    for event in parser {
        if inside_unsafe_image {
            match event {
                Event::Text(t) | Event::Code(t) => unsafe_image_alt.push_str(&t),
                Event::End(TagEnd::Image) => {
                    inside_unsafe_image = false;
                    let alt_escaped = escape_html(&unsafe_image_alt);
                    unsafe_image_alt.clear();
                    sanitized_events.push(Event::Html(
                        format!(
                            "<span class=\"blocked-image\" data-sanitized-uri=\"true\">[blocked image: {alt_escaped}]</span>"
                        )
                        .into(),
                    ));
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title: link_title,
                id,
            }) => {
                if let Some(safe_url) = sanitize_uri(&dest_url) {
                    unsafe_link_stack.push(false);
                    sanitized_events.push(Event::Start(Tag::Link {
                        link_type,
                        dest_url: safe_url.into(),
                        title: link_title,
                        id,
                    }));
                } else {
                    unsafe_link_stack.push(true);
                    sanitized_events.push(Event::Html(
                        "<span class=\"blocked-link\" data-sanitized-uri=\"true\">".into(),
                    ));
                }
            }
            Event::End(TagEnd::Link) => {
                let was_unsafe = unsafe_link_stack.pop().unwrap_or(false);
                if was_unsafe {
                    sanitized_events.push(Event::Html("</span>".into()));
                } else {
                    sanitized_events.push(Event::End(TagEnd::Link));
                }
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title: img_title,
                id,
            }) => {
                if let Some(safe_url) = sanitize_uri(&dest_url) {
                    sanitized_events.push(Event::Start(Tag::Image {
                        link_type,
                        dest_url: safe_url.into(),
                        title: img_title,
                        id,
                    }));
                } else {
                    inside_unsafe_image = true;
                    unsafe_image_alt.clear();
                }
            }
            Event::Start(Tag::BlockQuote(Some(kind))) => {
                let ck = CalloutKind::from(kind);
                sanitized_events.push(Event::Html(
                    format!(
                        "<blockquote class=\"callout callout-{}\"><p class=\"callout-title\">{}</p>",
                        ck.css_class(),
                        ck.label()
                    )
                    .into(),
                ));
            }
            Event::End(TagEnd::BlockQuote(Some(_))) => {
                sanitized_events.push(Event::Html("</blockquote>\n".into()));
            }
            // Escape all raw user HTML to prevent `<script>`, `<a href="ms-msdt:...">`, `<img onerror=...>`.
            Event::Html(raw) | Event::InlineHtml(raw) => {
                sanitized_events.push(Event::Text(raw));
            }
            other => sanitized_events.push(other),
        }
    }

    let mut html_body = String::new();
    if let Some(fm) = frontmatter
        && !fm.entries.is_empty()
    {
        html_body.push_str("<aside class=\"frontmatter\"><dl>");
        for (k, v) in &fm.entries {
            html_body.push_str("<dt>");
            html_body.push_str(&escape_html(k));
            html_body.push_str("</dt><dd>");
            html_body.push_str(&escape_html(v));
            html_body.push_str("</dd>");
        }
        html_body.push_str("</dl></aside>\n");
    }

    pulldown_cmark::html::push_html(&mut html_body, sanitized_events.into_iter());

    let escaped_title = escape_html(if title.trim().is_empty() {
        "Document"
    } else {
        title
    });

    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{escaped_title}</title>
<style>
:root {{
  color-scheme: light dark;
  --bg: #ffffff;
  --fg: #1f2328;
  --muted: #656d76;
  --border: #d0d7de;
  --surface: #f6f8fa;
  --accent: #0969da;
}}
@media (prefers-color-scheme: dark) {{
  :root {{
    --bg: #0d1117;
    --fg: #e6edf3;
    --muted: #8b949e;
    --border: #30363d;
    --surface: #161b22;
    --accent: #58a6ff;
  }}
}}
body {{
  margin: 0;
  padding: 2rem 1.5rem;
  background: var(--bg);
  color: var(--fg);
  font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  line-height: 1.6;
}}
main.markdown-body {{
  max-width: 860px;
  margin: 0 auto;
}}
h1, h2 {{ border-bottom: 1px solid var(--border); padding-bottom: 0.3em; }}
a {{ color: var(--accent); text-decoration: none; }}
a:hover {{ text-decoration: underline; }}
code {{
  font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  font-size: 0.9em;
  background: var(--surface);
  padding: 0.15em 0.35em;
  border-radius: 4px;
}}
pre {{
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 6px;
  padding: 0.9rem 1rem;
  overflow-x: auto;
}}
pre code {{ background: none; padding: 0; }}
blockquote {{
  margin: 1rem 0;
  padding: 0.5rem 1rem;
  border-left: 4px solid var(--accent);
  background: var(--surface);
}}
blockquote.callout-tip {{ border-left-color: #1a7f37; }}
blockquote.callout-important {{ border-left-color: #8250df; }}
blockquote.callout-warning {{ border-left-color: #9a6700; }}
blockquote.callout-caution {{ border-left-color: #cf222e; }}
p.callout-title {{ font-weight: 600; margin-top: 0; }}
table {{ border-collapse: collapse; width: 100%; margin: 1rem 0; }}
th, td {{ border: 1px solid var(--border); padding: 0.45rem 0.75rem; }}
th {{ background: var(--surface); }}
img {{ max-width: 100%; height: auto; }}
aside.frontmatter {{
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: 6px;
  padding: 0.75rem 1rem;
  margin-bottom: 1.5rem;
  font-size: 0.9em;
}}
aside.frontmatter dl {{ display: grid; grid-template-columns: auto 1fr; gap: 0.25rem 1rem; margin: 0; }}
aside.frontmatter dt {{ font-weight: 600; color: var(--muted); }}
aside.frontmatter dd {{ margin: 0; }}
.blocked-link, .blocked-image {{ color: var(--muted); font-style: italic; }}
</style>
</head>
<body>
<main class="markdown-body">
{html_body}</main>
</body>
</html>
"#
    )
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
        assert!(
            matches!(blocks[3], MarkdownBlock::OrderedList { start: 1, ref items } if items.len() == 2)
        );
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

    #[test]
    fn parses_nested_lists_and_task_list_source_lines() {
        let md = "\
# Tasks

- [ ] Top task
  - [x] Nested done
  - Plain child
- Regular item
";
        let doc = parse_markdown_document(md);
        let RichMarkdownBlock::List {
            ordered, ref items, ..
        } = doc.blocks[1]
        else {
            panic!("expected list block, got {:?}", doc.blocks[1]);
        };
        assert!(!ordered);
        assert_eq!(items.len(), 4);

        assert_eq!(items[0].depth, 0);
        assert_eq!(items[0].checked, Some(false));
        assert_eq!(items[0].text, "Top task");
        assert_eq!(items[0].source_line, 2);

        assert_eq!(items[1].depth, 1);
        assert_eq!(items[1].checked, Some(true));
        assert_eq!(items[1].text, "Nested done");
        assert_eq!(items[1].source_line, 3);

        assert_eq!(items[2].depth, 1);
        assert_eq!(items[2].checked, None);
        assert_eq!(items[2].text, "Plain child");
        assert_eq!(items[2].source_line, 4);

        assert_eq!(items[3].depth, 0);
        assert_eq!(items[3].checked, None);
        assert_eq!(items[3].text, "Regular item");
        assert_eq!(items[3].source_line, 5);
    }

    #[test]
    fn toggles_markdown_task_preserving_line_endings_and_indent() {
        let md = "# List\r\n- [ ] First\r\n  - [X] Second\r\n1. [ ] Numbered\r\n- Plain\r\n";
        let t1 = toggle_markdown_task(md, 1).expect("toggle line 1");
        assert!(t1.contains("- [x] First\r\n"));
        assert!(t1.contains("  - [X] Second\r\n"));

        let t2 = toggle_markdown_task(&t1, 2).expect("toggle line 2");
        assert!(t2.contains("  - [ ] Second\r\n"));

        let t3 = toggle_markdown_task(&t2, 3).expect("toggle line 3");
        assert!(t3.contains("1. [x] Numbered\r\n"));

        assert_eq!(toggle_markdown_task(&t3, 4), None);
        assert_eq!(toggle_markdown_task(&t3, 0), None);
        assert_eq!(toggle_markdown_task(&t3, 99), None);
    }

    #[test]
    fn parses_gfm_table_alignments_and_inline_cells() {
        let md = "\
| Feature | Status | Score |
| :------ | :----: | ----: |
| **Bold** | `ok` | ~~10~~ [link](https://example.com) |
";
        let doc = parse_markdown_document(md);
        assert_eq!(doc.blocks.len(), 1);
        let RichMarkdownBlock::Table {
            ref headers,
            ref alignments,
            ref rows,
            ..
        } = doc.blocks[0]
        else {
            panic!("expected table");
        };
        assert_eq!(headers, &["Feature", "Status", "Score"]);
        assert_eq!(
            alignments,
            &[
                TableAlignment::Left,
                TableAlignment::Center,
                TableAlignment::Right,
            ]
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][0], "**Bold**");
        assert_eq!(rows[0][1], "`ok`");
        assert_eq!(rows[0][2], "~~10~~ [link](https://example.com)");
    }

    #[test]
    fn extracts_yaml_frontmatter_and_tracks_accurate_toc_lines() {
        let md = "\
---
title: FilePad Guide
author: Team
tags:
  - rust
  - gpui
---
# Intro {#intro-sec}

## Details

### Deep **Nested**
";
        let doc = parse_markdown_document(md);
        let fm = doc.frontmatter.expect("frontmatter");
        assert_eq!(fm.line_count, 7);
        assert!(
            fm.entries
                .iter()
                .any(|(k, v)| k == "title" && v == "FilePad Guide")
        );
        assert!(
            fm.entries
                .iter()
                .any(|(k, v)| k == "tags" && v == "[rust, gpui]")
        );

        assert_eq!(doc.toc.len(), 3);
        assert_eq!(doc.toc[0].level, 1);
        assert_eq!(doc.toc[0].text, "Intro");
        assert_eq!(doc.toc[0].id, "intro-sec");
        assert_eq!(doc.toc[0].source_line, 7);

        assert_eq!(doc.toc[1].level, 2);
        assert_eq!(doc.toc[1].text, "Details");
        assert_eq!(doc.toc[1].source_line, 9);

        assert_eq!(doc.toc[2].level, 3);
        assert_eq!(doc.toc[2].text, "Deep Nested");
        assert_eq!(doc.toc[2].id, "deep-nested");
        assert_eq!(doc.toc[2].source_line, 11);
    }

    #[test]
    fn parses_all_github_callouts() {
        let md = "\
> [!NOTE]
> Useful info.

> [!TIP]
> Helpful hint.

> [!IMPORTANT]
> Key detail.

> [!WARNING]
> Watch out.

> [!CAUTION]
> Dangerous action.
";
        let doc = parse_markdown_document(md);
        assert_eq!(doc.blocks.len(), 5);
        let expected = [
            CalloutKind::Note,
            CalloutKind::Tip,
            CalloutKind::Important,
            CalloutKind::Warning,
            CalloutKind::Caution,
        ];
        for (block, exp) in doc.blocks.iter().zip(expected) {
            match block {
                RichMarkdownBlock::Callout { kind, lines, .. } => {
                    assert_eq!(*kind, exp);
                    assert!(!lines.is_empty());
                }
                other => panic!("expected callout {exp:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn preserves_standalone_and_inline_images_with_alt_and_src() {
        let md = "\
![Architecture](diagrams/arch.png \"System\")

Inline ![logo](assets/logo.svg) image.
";
        let doc = parse_markdown_document(md);
        assert_eq!(doc.blocks.len(), 2);
        assert_eq!(
            doc.blocks[0],
            RichMarkdownBlock::Image {
                alt: "Architecture".to_string(),
                src: "diagrams/arch.png".to_string(),
                title: "System".to_string(),
                source_line: 0,
            }
        );
        assert_eq!(
            doc.blocks[1],
            RichMarkdownBlock::Paragraph {
                text: "Inline ![logo](assets/logo.svg) image.".to_string(),
                source_line: 2,
            }
        );
    }

    #[test]
    fn strictly_sanitizes_dangerous_uris_and_html_export() {
        // Safe URIs
        assert_eq!(
            sanitize_uri("https://example.com/a?b=1#c"),
            Some("https://example.com/a?b=1#c".to_string())
        );
        assert_eq!(
            sanitize_uri("http://localhost:8080"),
            Some("http://localhost:8080".to_string())
        );
        assert_eq!(
            sanitize_uri("mailto:dev@example.com"),
            Some("mailto:dev@example.com".to_string())
        );
        assert_eq!(sanitize_uri("#section"), Some("#section".to_string()));
        assert_eq!(
            sanitize_uri("./docs/readme.md"),
            Some("./docs/readme.md".to_string())
        );
        assert_eq!(
            sanitize_uri("images/photo.png"),
            Some("images/photo.png".to_string())
        );
        assert_eq!(
            sanitize_uri("folder/file:v2.png"),
            Some("folder/file:v2.png".to_string())
        );

        // Dangerous URIs must be rejected
        for bad in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "java\tscript:alert(1)",
            "java\nscript:alert(1)",
            "vbscript:msgbox(1)",
            "data:text/html,<script>alert(1)</script>",
            "data:image/svg+xml,<svg onload=alert(1)>",
            "file:///etc/passwd",
            "ms-msdt:/id PCWDiagnostic /skip force",
            "search-ms:query=calc",
            "//evil.example/share/payload.exe",
            "\\\\server\\share\\payload.exe",
            "   ",
        ] {
            assert_eq!(sanitize_uri(bad), None, "URI should be blocked: {bad:?}");
        }

        let md = "\
# Security Test

[Good](https://example.com)
[XSS](javascript:alert(1))
[RCE](ms-msdt:/id)
[File](file:///etc/passwd)
![BadImg](data:text/html,<script>alert(1)</script>)
![GoodImg](img/ok.png)
<script>alert('raw')</script>
";
        let html = export_markdown_to_html(md, "Security <Test>");
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<title>Security &lt;Test&gt;</title>"));
        assert!(html.contains("href=\"https://example.com\""));
        assert!(html.contains("src=\"img/ok.png\""));
        assert!(!html.contains("javascript:"));
        assert!(!html.contains("ms-msdt:"));
        assert!(!html.contains("file:///etc/passwd"));
        assert!(!html.contains("data:text/html"));
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;"));
    }
}
