/// Semantic token category for lightweight syntax highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Operator,
    Punctuation,
    Attribute,
    Key,
    Bool,
    Plain,
}

/// A highlighted slice of a source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
}

/// A zero-copy byte-range token span within a source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenSpan {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

impl TokenSpan {
    /// Extract the underlying slice from `line`.
    pub fn text<'a>(&self, line: &'a str) -> &'a str {
        &line[self.start..self.end]
    }
}

/// Cross-line lexer state carried between consecutive lines of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LexerState {
    #[default]
    Normal,
    /// Inside a C-style `/* ... */` block comment (`depth >= 1`; nested in Rust).
    BlockComment(u16),
    /// Inside an XML/HTML `<!-- ... -->` comment.
    XmlComment,
    /// Inside a Python `"""..."""` or `'''...'''` triple-quoted string.
    TripleString { quote: char },
    /// Inside a Rust `r#"..."#` raw string with `hashes` `#` delimiters.
    RawString { hashes: u8 },
    /// Inside a JS/TS `` `...` `` template literal.
    TemplateString,
    /// Inside a multi-line XML/HTML opening tag `<tag ...`.
    XmlTag,
}

/// Tokenize an entire multi-line buffer into highlighted tokens per line,
/// threading multi-line lexer state (block comments, raw/triple/template strings, XML comments).
pub fn tokenize_text(text: &str, lang: &str) -> Vec<Vec<Token>> {
    let mut state = LexerState::Normal;
    text.lines()
        .map(|line| {
            let (spans, next_state) = tokenize_line_stateful(line, lang, state);
            state = next_state;
            spans
                .into_iter()
                .map(|s| Token {
                    kind: s.kind,
                    text: line[s.start..s.end].to_string(),
                })
                .collect()
        })
        .collect()
}

/// Lightweight, panic-free single-line tokenizer.
/// Concatenating `token.text` across the returned `Vec` always reproduces `line` exactly.
pub fn tokenize_line(line: &str, lang: &str) -> Vec<Token> {
    let (spans, _) = tokenize_line_stateful(line, lang, LexerState::Normal);
    spans
        .into_iter()
        .map(|s| Token {
            kind: s.kind,
            text: line[s.start..s.end].to_string(),
        })
        .collect()
}

/// Tokenize a slice of lines with stateful cross-line highlighting.
pub fn tokenize_lines_stateful(lines: &[&str], lang: &str) -> Vec<(Vec<TokenSpan>, LexerState)> {
    let mut state = LexerState::Normal;
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let (spans, next_state) = tokenize_line_stateful(line, lang, state);
        state = next_state;
        out.push((spans, state));
    }
    out
}

/// Stateful, panic-free per-line lexer returning byte-contiguous `TokenSpan`s and the ending `LexerState`.
/// Concatenating `&line[span.start..span.end]` always reproduces `line` exactly.
pub fn tokenize_line_stateful(
    line: &str,
    lang: &str,
    initial_state: LexerState,
) -> (Vec<TokenSpan>, LexerState) {
    if line.is_empty() {
        return (Vec::new(), initial_state);
    }

    let lower = lang.to_ascii_lowercase();
    if matches!(lower.as_str(), "diff" | "patch") {
        return (tokenize_diff_spans(line), LexerState::Normal);
    }

    let style = LangStyle::from_lang(&lower);
    let mut spans = Vec::new();
    let len = line.len();
    let mut i = 0usize;
    let mut state = initial_state;

    if style.is_ini && state == LexerState::Normal {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            push_span(&mut spans, TokenKind::Attribute, 0, len);
            return (spans, LexerState::Normal);
        }
    }

    while i < len {
        match state {
            LexerState::BlockComment(depth) => {
                let (end, next_state) =
                    scan_block_comment_cont(line, i, depth, style.nested_block_comment);
                push_span(&mut spans, TokenKind::Comment, i, end);
                i = end;
                state = next_state;
                continue;
            }
            LexerState::XmlComment => {
                if let Some(rel) = line[i..].find("-->") {
                    let end = i + rel + 3;
                    push_span(&mut spans, TokenKind::Comment, i, end);
                    i = end;
                    state = LexerState::Normal;
                } else {
                    push_span(&mut spans, TokenKind::Comment, i, len);
                    break;
                }
                continue;
            }
            LexerState::TripleString { quote } => {
                let (end, closed) = scan_triple_string_cont(line, i, quote);
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                if closed {
                    state = LexerState::Normal;
                }
                continue;
            }
            LexerState::RawString { hashes } => {
                let (end, closed) = scan_raw_string_cont(line, i, hashes);
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                if closed {
                    state = LexerState::Normal;
                }
                continue;
            }
            LexerState::TemplateString => {
                let (end, closed) = scan_template_string_cont(line, i);
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                if closed {
                    state = LexerState::Normal;
                }
                continue;
            }
            LexerState::XmlTag => {
                let (next_i, next_state) = scan_xml_tag_step(line, i, &mut spans);
                i = next_i;
                state = next_state;
                continue;
            }
            LexerState::Normal => {}
        }

        // XML/HTML Normal mode: text outside tags, comments, or tag opens.
        if style.is_xml {
            if line[i..].starts_with("<!--") {
                if let Some(rel) = line[i + 4..].find("-->") {
                    let end = i + 4 + rel + 3;
                    push_span(&mut spans, TokenKind::Comment, i, end);
                    i = end;
                } else {
                    push_span(&mut spans, TokenKind::Comment, i, len);
                    state = LexerState::XmlComment;
                    break;
                }
                continue;
            }
            if line.as_bytes()[i] == b'<' {
                let (next_i, next_state) = scan_xml_tag_open(line, i, &mut spans);
                i = next_i;
                state = next_state;
                continue;
            }
            let next_lt = line[i..].find('<').map_or(len, |rel| i + rel);
            push_span(&mut spans, TokenKind::Plain, i, next_lt);
            i = next_lt;
            continue;
        }

        let ch = match line[i..].chars().next() {
            Some(c) => c,
            None => break,
        };

        // Block comments (`/* ... */`).
        if style.block_comment && line[i..].starts_with("/*") {
            let (end, next_state) =
                scan_block_comment_cont(line, i + 2, 1, style.nested_block_comment);
            push_span(&mut spans, TokenKind::Comment, i, end);
            i = end;
            state = next_state;
            continue;
        }

        // Line comments.
        if style.slash_comment && line[i..].starts_with("//") {
            push_span(&mut spans, TokenKind::Comment, i, len);
            break;
        }
        if style.dash_comment && line[i..].starts_with("--") {
            push_span(&mut spans, TokenKind::Comment, i, len);
            break;
        }
        if style.semi_comment && ch == ';' && line[..i].trim().is_empty() {
            push_span(&mut spans, TokenKind::Comment, i, len);
            break;
        }

        // CSS hex colors (`#fff`, `#1a2b3c`) and ID selectors (`#header`) — never comments!
        if style.is_css && ch == '#' {
            let end = scan_while(line, i + 1, |c| {
                c.is_ascii_alphanumeric() || c == '-' || c == '_'
            });
            let body = &line[i + 1..end];
            if matches!(body.len(), 3 | 4 | 6 | 8) && body.bytes().all(|b| b.is_ascii_hexdigit()) {
                push_span(&mut spans, TokenKind::Number, i, end);
            } else if !body.is_empty() {
                push_span(&mut spans, TokenKind::Attribute, i, end);
            } else {
                push_span(&mut spans, TokenKind::Punctuation, i, i + 1);
            }
            i = end.max(i + 1);
            continue;
        }

        // CSS `@rules` (`@media`, `@import`, `@keyframes`).
        if style.is_css && ch == '@' {
            let end = scan_while(line, i + 1, |c| {
                c.is_ascii_alphanumeric() || c == '-' || c == '_'
            });
            push_span(&mut spans, TokenKind::Keyword, i, end);
            i = end;
            continue;
        }

        if style.hash_comment && ch == '#' {
            if style.is_rust {
                if line[i..].starts_with("#[") || line[i..].starts_with("#![") {
                    let end = scan_rust_attribute(line, i);
                    push_span(&mut spans, TokenKind::Attribute, i, end);
                    i = end;
                    continue;
                }
                push_span(&mut spans, TokenKind::Punctuation, i, i + 1);
                i += 1;
                continue;
            }
            push_span(&mut spans, TokenKind::Comment, i, len);
            break;
        }

        // Rust raw strings (`r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`).
        if style.is_rust
            && let Some((content_start, hashes)) = match_rust_raw_string_start(line, i)
        {
            let (end, closed) = scan_raw_string_cont(line, content_start, hashes);
            push_span(&mut spans, TokenKind::String, i, end);
            i = end;
            if !closed {
                state = LexerState::RawString { hashes };
            }
            continue;
        }

        // Rust byte string / byte char literal (`b"..."`, `b'x'`).
        if style.is_rust && ch == 'b' {
            let rest = &line[i + 1..];
            if rest.starts_with('"') {
                let end = scan_string(line, i + 1, '"');
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                continue;
            }
            if rest.starts_with('\'')
                && let Some(end) = match_rust_char_literal(line, i + 1)
            {
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                continue;
            }
        }

        // Rust char literal vs lifetime (`'a`, `'static`, `'_`).
        if style.is_rust && ch == '\'' {
            if let Some(end) = match_rust_char_literal(line, i) {
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                continue;
            }
            if let Some(next_ch) = line[i + 1..].chars().next()
                && (next_ch.is_ascii_alphabetic() || next_ch == '_')
            {
                let end = scan_while(line, i + 1, is_ident_continue);
                push_span(&mut spans, TokenKind::Attribute, i, end);
                i = end;
                continue;
            }
            push_span(&mut spans, TokenKind::Punctuation, i, i + 1);
            i += 1;
            continue;
        }

        // Python prefixed strings (`f"..."`, `r"""..."""`, `b'...'`, etc.) & triple quotes.
        if style.triple_quote_string
            && let Some((quote_pos, quote_ch, is_triple)) = match_python_string_start(line, i)
        {
            if is_triple {
                let (end, closed) = scan_triple_string_cont(line, quote_pos + 3, quote_ch);
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                if !closed {
                    state = LexerState::TripleString { quote: quote_ch };
                }
                continue;
            } else {
                let end = scan_string(line, quote_pos, quote_ch);
                push_span(&mut spans, TokenKind::String, i, end);
                i = end;
                continue;
            }
        }

        // JS/TS template literals (`` `...` ``).
        if style.template_string && ch == '`' {
            let (end, closed) = scan_template_string_cont(line, i + 1);
            push_span(&mut spans, TokenKind::String, i, end);
            i = end;
            if !closed {
                state = LexerState::TemplateString;
            }
            continue;
        }

        // Quoted strings ('...' or "...").
        if ch == '"' || (ch == '\'' && style.single_quote_string) {
            let end = scan_string(line, i, ch);
            push_span(&mut spans, TokenKind::String, i, end);
            i = end;
            continue;
        }

        // Numbers.
        if ch.is_ascii_digit() {
            let end = scan_number(line, i);
            push_span(&mut spans, TokenKind::Number, i, end);
            i = end;
            continue;
        }

        // Whitespace.
        if ch.is_whitespace() {
            let end = scan_while(line, i, char::is_whitespace);
            push_span(&mut spans, TokenKind::Plain, i, end);
            i = end;
            continue;
        }

        // Identifiers / keywords / booleans / types / keys.
        if is_ident_start(ch)
            || (style.is_css
                && ch == '-'
                && line[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '-'))
        {
            let end = if style.is_css {
                scan_while(line, i, |c| {
                    c.is_ascii_alphanumeric() || c == '_' || c == '-'
                })
            } else {
                scan_while(line, i, is_ident_continue)
            };
            let word = &line[i..end];
            let kind = classify_word(word, &style, line[end..].trim_start());
            push_span(&mut spans, kind, i, end);
            i = end;
            continue;
        }

        // General operators / punctuation.
        let ch_len = ch.len_utf8();
        let kind = match ch {
            '=' | '+' | '-' | '*' | '/' | '%' | '!' | '<' | '>' | '&' | '|' | '^' | '~' | '?' => {
                TokenKind::Operator
            }
            '(' | ')' | '{' | '}' | '[' | ']' | ',' | ';' | ':' | '.' => TokenKind::Punctuation,
            '@' => TokenKind::Attribute,
            _ => TokenKind::Plain,
        };
        push_span(&mut spans, kind, i, i + ch_len);
        i += ch_len;
    }

    (spans, state)
}

/// Compute collapsible fold ranges `(start_line, end_line)` (0-based, inclusive, `end_line > start_line`).
/// Uses indent-based folding for Python/YAML, tag-based folding for HTML/XML,
/// and string/comment-aware brace/bracket folding for C-family and structured languages.
pub fn compute_fold_ranges(lines: &[&str], lang: &str) -> Vec<(usize, usize)> {
    if lines.len() < 2 {
        return Vec::new();
    }
    let lower = lang.to_ascii_lowercase();
    let style = LangStyle::from_lang(&lower);

    let mut ranges = if matches!(lower.as_str(), "python" | "py" | "yaml" | "yml") {
        compute_indent_fold_ranges(lines, &lower)
    } else if style.is_xml {
        compute_xml_fold_ranges(lines, &lower)
    } else {
        compute_brace_fold_ranges(lines, &lower)
    };

    ranges.sort_unstable();
    ranges.dedup();
    ranges
}

fn compute_indent_fold_ranges(lines: &[&str], lang: &str) -> Vec<(usize, usize)> {
    // Track lines that are inside multi-line strings/comments so we don't start folds inside them.
    let mut in_multiline = vec![false; lines.len()];
    let mut state = LexerState::Normal;
    for (idx, line) in lines.iter().enumerate() {
        if state != LexerState::Normal {
            in_multiline[idx] = true;
        }
        let (_, next_state) = tokenize_line_stateful(line, lang, state);
        state = next_state;
    }

    let indents: Vec<Option<usize>> = lines
        .iter()
        .enumerate()
        .map(|(idx, line)| {
            if in_multiline[idx] {
                return None;
            }
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let spaces = line
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum();
            Some(spaces)
        })
        .collect();

    let mut ranges = Vec::new();
    for start in 0..lines.len() {
        let Some(base_indent) = indents[start] else {
            continue;
        };
        // Find next non-blank line.
        let next_non_blank = indents
            .iter()
            .enumerate()
            .skip(start + 1)
            .find_map(|(j, ind)| ind.map(|_| j));
        let Some(first_child) = next_non_blank else {
            continue;
        };
        if indents[first_child].unwrap_or(0) <= base_indent {
            continue;
        }

        let mut last_in_block = first_child;
        for (j, opt_ind) in indents.iter().enumerate().skip(first_child + 1) {
            if let Some(ind) = *opt_ind {
                if ind <= base_indent {
                    break;
                }
                last_in_block = j;
            }
        }
        if last_in_block > start {
            ranges.push((start, last_in_block));
        }
    }
    ranges
}

fn compute_brace_fold_ranges(lines: &[&str], lang: &str) -> Vec<(usize, usize)> {
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut ranges = Vec::new();
    let mut state = LexerState::Normal;

    for (line_idx, line) in lines.iter().enumerate() {
        let (spans, next_state) = tokenize_line_stateful(line, lang, state);
        state = next_state;

        for span in spans {
            if matches!(span.kind, TokenKind::String | TokenKind::Comment) {
                continue;
            }
            for &b in &line.as_bytes()[span.start..span.end] {
                match b {
                    b'{' | b'[' => stack.push((b, line_idx)),
                    b'}' | b']' => {
                        let expected = if b == b'}' { b'{' } else { b'[' };
                        if let Some(pos) = stack.iter().rposition(|&(open, _)| open == expected) {
                            let (_, start_line) = stack.remove(pos);
                            if line_idx > start_line {
                                ranges.push((start_line, line_idx));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    ranges
}

fn compute_xml_fold_ranges(lines: &[&str], lang: &str) -> Vec<(usize, usize)> {
    const VOID_TAGS: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param",
        "source", "track", "wbr",
    ];
    let mut stack: Vec<(String, usize)> = Vec::new();
    let mut ranges = Vec::new();
    let mut state = LexerState::Normal;

    for (line_idx, line) in lines.iter().enumerate() {
        let (spans, next_state) = tokenize_line_stateful(line, lang, state);
        state = next_state;

        let mut i = 0usize;
        while i < spans.len() {
            let s = spans[i];
            if s.kind == TokenKind::Punctuation {
                let txt = s.text(line);
                if txt == "<"
                    && let Some(tag_span) = spans.get(i + 1)
                    && tag_span.kind == TokenKind::Keyword
                {
                    let tag_name = tag_span.text(line).to_ascii_lowercase();
                    // Check if self-closing on this line (`/>` before next `<`).
                    let mut self_closing = false;
                    for next in &spans[i + 2..] {
                        if next.kind == TokenKind::Punctuation {
                            let nt = next.text(line);
                            if nt == "/>" {
                                self_closing = true;
                                break;
                            }
                            if nt == ">" || nt.starts_with('<') {
                                break;
                            }
                        }
                    }
                    if !self_closing && !VOID_TAGS.contains(&tag_name.as_str()) {
                        stack.push((tag_name, line_idx));
                    }
                } else if txt == "</"
                    && let Some(tag_span) = spans.get(i + 1)
                    && tag_span.kind == TokenKind::Keyword
                {
                    let close_name = tag_span.text(line).to_ascii_lowercase();
                    if let Some(pos) = stack.iter().rposition(|(name, _)| *name == close_name) {
                        let (_, start_line) = stack.remove(pos);
                        if line_idx > start_line {
                            ranges.push((start_line, line_idx));
                        }
                    }
                }
            }
            i += 1;
        }
    }

    ranges
}

/// Find the byte offset of the matching bracket (`()`, `[]`, `{}`) for the bracket at `byte_offset`,
/// ignoring any brackets inside strings or comments according to `lang`.
pub fn find_matching_bracket_aware(text: &str, byte_offset: usize, lang: &str) -> Option<usize> {
    let target_byte = *text.as_bytes().get(byte_offset)?;
    let (matching, is_open) = match target_byte {
        b'(' => (b')', true),
        b'[' => (b']', true),
        b'{' => (b'}', true),
        b')' => (b'(', false),
        b']' => (b'[', false),
        b'}' => (b'{', false),
        _ => return None,
    };

    // Collect all non-string, non-comment bracket bytes with their exact document byte offsets.
    let mut brackets: Vec<(usize, u8)> = Vec::new();
    let mut state = LexerState::Normal;
    let bytes = text.as_bytes();
    let mut line_start = 0usize;

    while line_start <= bytes.len() {
        let line_end = bytes[line_start..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .map_or(bytes.len(), |rel| line_start + rel);
        let line = &text[line_start..line_end];

        let (spans, next_state) = tokenize_line_stateful(line, lang, state);
        state = next_state;

        for span in spans {
            if matches!(span.kind, TokenKind::String | TokenKind::Comment) {
                continue;
            }
            for (rel, &b) in line.as_bytes()[span.start..span.end].iter().enumerate() {
                if matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}') {
                    brackets.push((line_start + span.start + rel, b));
                }
            }
        }

        if line_end >= bytes.len() {
            break;
        }
        line_start = if bytes[line_end] == b'\r' && bytes.get(line_end + 1) == Some(&b'\n') {
            line_end + 2
        } else {
            line_end + 1
        };
    }

    let pos = brackets.iter().position(|&(off, _)| off == byte_offset)?;
    let mut depth = 0i32;

    if is_open {
        for &(off, b) in &brackets[pos..] {
            if b == target_byte {
                depth += 1;
            } else if b == matching {
                depth -= 1;
                if depth == 0 {
                    return Some(off);
                }
            }
        }
    } else {
        for &(off, b) in brackets[..=pos].iter().rev() {
            if b == target_byte {
                depth += 1;
            } else if b == matching {
                depth -= 1;
                if depth == 0 {
                    return Some(off);
                }
            }
        }
    }

    None
}

struct LangStyle {
    slash_comment: bool,
    block_comment: bool,
    nested_block_comment: bool,
    hash_comment: bool,
    semi_comment: bool,
    dash_comment: bool,
    single_quote_string: bool,
    triple_quote_string: bool,
    template_string: bool,
    is_rust: bool,
    is_xml: bool,
    is_css: bool,
    is_kv_config: bool,
    is_ini: bool,
    keywords: &'static [&'static str],
    types: &'static [&'static str],
}

impl LangStyle {
    fn from_lang(lang: &str) -> Self {
        match lang {
            "rust" | "rs" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: true,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: false,
                template_string: false,
                is_rust: true,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
                    "enum", "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match",
                    "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static",
                    "struct", "super", "trait", "type", "unsafe", "use", "where", "while",
                ],
                types: &[
                    "bool", "char", "str", "String", "Vec", "Option", "Result", "Box", "Arc", "Rc",
                    "HashMap", "BTreeMap", "Path", "PathBuf", "usize", "isize", "u8", "u16", "u32",
                    "u64", "u128", "i8", "i16", "i32", "i64", "i128", "f32", "f64", "Some", "None",
                    "Ok", "Err",
                ],
            },
            "javascript" | "js" | "jsx" | "typescript" | "ts" | "tsx" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: true,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "async",
                    "await",
                    "break",
                    "case",
                    "catch",
                    "class",
                    "const",
                    "continue",
                    "default",
                    "delete",
                    "do",
                    "else",
                    "export",
                    "extends",
                    "finally",
                    "for",
                    "from",
                    "function",
                    "if",
                    "implements",
                    "import",
                    "in",
                    "instanceof",
                    "interface",
                    "let",
                    "new",
                    "of",
                    "readonly",
                    "return",
                    "static",
                    "super",
                    "switch",
                    "this",
                    "throw",
                    "try",
                    "type",
                    "typeof",
                    "var",
                    "void",
                    "while",
                    "yield",
                ],
                types: &[
                    "string", "number", "boolean", "any", "unknown", "never", "object", "Promise",
                    "Array", "Record", "Map", "Set", "Partial", "Required", "Omit", "Pick",
                ],
            },
            "python" | "py" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "and", "as", "assert", "async", "await", "break", "case", "class", "continue",
                    "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
                    "if", "import", "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass",
                    "raise", "return", "try", "while", "with", "yield",
                ],
                types: &[
                    "int", "float", "str", "bool", "bytes", "list", "dict", "set", "tuple", "None",
                    "Any", "Optional", "Union",
                ],
            },
            "css" | "scss" | "sass" | "less" => Self {
                slash_comment: lang != "css",
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: true,
                is_kv_config: true,
                is_ini: false,
                keywords: &[
                    "important",
                    "inherit",
                    "initial",
                    "unset",
                    "revert",
                    "auto",
                    "none",
                    "block",
                    "inline",
                    "flex",
                    "grid",
                    "relative",
                    "absolute",
                    "fixed",
                    "sticky",
                    "solid",
                    "dashed",
                    "dotted",
                    "hidden",
                    "visible",
                    "scroll",
                    "center",
                    "left",
                    "right",
                    "top",
                    "bottom",
                    "and",
                    "not",
                    "only",
                    "screen",
                    "print",
                    "from",
                    "to",
                ],
                types: &[
                    "px", "em", "rem", "vh", "vw", "fr", "deg", "ms", "s", "rgb", "rgba", "hsl",
                    "hsla", "var", "calc", "clamp", "min", "max", "url",
                ],
            },
            "kotlin" | "kt" | "kts" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: true,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "abstract",
                    "as",
                    "break",
                    "by",
                    "catch",
                    "class",
                    "companion",
                    "const",
                    "constructor",
                    "continue",
                    "data",
                    "do",
                    "else",
                    "enum",
                    "finally",
                    "for",
                    "fun",
                    "if",
                    "import",
                    "in",
                    "init",
                    "inline",
                    "interface",
                    "internal",
                    "is",
                    "lateinit",
                    "object",
                    "open",
                    "operator",
                    "override",
                    "package",
                    "private",
                    "protected",
                    "public",
                    "return",
                    "sealed",
                    "super",
                    "suspend",
                    "this",
                    "throw",
                    "try",
                    "typealias",
                    "val",
                    "var",
                    "when",
                    "where",
                    "while",
                ],
                types: &[
                    "Any",
                    "Unit",
                    "Nothing",
                    "Boolean",
                    "Byte",
                    "Short",
                    "Int",
                    "Long",
                    "Float",
                    "Double",
                    "Char",
                    "String",
                    "List",
                    "MutableList",
                    "Map",
                    "Set",
                    "Array",
                ],
            },
            "swift" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: true,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "actor",
                    "as",
                    "associatedtype",
                    "async",
                    "await",
                    "break",
                    "case",
                    "catch",
                    "class",
                    "continue",
                    "default",
                    "defer",
                    "deinit",
                    "do",
                    "else",
                    "enum",
                    "extension",
                    "fallthrough",
                    "fileprivate",
                    "for",
                    "func",
                    "guard",
                    "if",
                    "import",
                    "in",
                    "init",
                    "inout",
                    "internal",
                    "is",
                    "let",
                    "mutating",
                    "nil",
                    "open",
                    "operator",
                    "override",
                    "private",
                    "protocol",
                    "public",
                    "repeat",
                    "return",
                    "self",
                    "Self",
                    "some",
                    "static",
                    "struct",
                    "subscript",
                    "super",
                    "switch",
                    "throw",
                    "throws",
                    "try",
                    "typealias",
                    "var",
                    "where",
                    "while",
                ],
                types: &[
                    "Bool",
                    "Int",
                    "Int8",
                    "Int16",
                    "Int32",
                    "Int64",
                    "UInt",
                    "Float",
                    "Double",
                    "String",
                    "Character",
                    "Array",
                    "Dictionary",
                    "Set",
                    "Optional",
                    "Result",
                    "Void",
                    "Any",
                    "AnyObject",
                ],
            },
            "zig" => Self {
                slash_comment: true,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "align",
                    "allowzero",
                    "and",
                    "anyframe",
                    "anytype",
                    "asm",
                    "async",
                    "await",
                    "break",
                    "catch",
                    "comptime",
                    "const",
                    "continue",
                    "defer",
                    "else",
                    "enum",
                    "errdefer",
                    "error",
                    "export",
                    "extern",
                    "fn",
                    "for",
                    "if",
                    "inline",
                    "noalias",
                    "nosuspend",
                    "opaque",
                    "or",
                    "orelse",
                    "packed",
                    "pub",
                    "resume",
                    "return",
                    "struct",
                    "suspend",
                    "switch",
                    "test",
                    "threadlocal",
                    "try",
                    "union",
                    "unreachable",
                    "var",
                    "volatile",
                    "while",
                ],
                types: &[
                    "bool",
                    "void",
                    "noreturn",
                    "type",
                    "anyerror",
                    "comptime_int",
                    "comptime_float",
                    "usize",
                    "isize",
                    "u8",
                    "u16",
                    "u32",
                    "u64",
                    "u128",
                    "i8",
                    "i16",
                    "i32",
                    "i64",
                    "i128",
                    "f16",
                    "f32",
                    "f64",
                    "f128",
                ],
            },
            "lua" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: true,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if",
                    "in", "local", "nil", "not", "or", "repeat", "return", "then", "until",
                    "while",
                ],
                types: &[
                    "string",
                    "table",
                    "math",
                    "io",
                    "os",
                    "coroutine",
                    "debug",
                    "pairs",
                    "ipairs",
                    "require",
                    "print",
                    "type",
                    "tostring",
                    "tonumber",
                ],
            },
            "dart" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "abstract",
                    "as",
                    "assert",
                    "async",
                    "await",
                    "break",
                    "case",
                    "catch",
                    "class",
                    "const",
                    "continue",
                    "default",
                    "deferred",
                    "do",
                    "else",
                    "enum",
                    "export",
                    "extends",
                    "extension",
                    "external",
                    "factory",
                    "final",
                    "finally",
                    "for",
                    "get",
                    "if",
                    "implements",
                    "import",
                    "in",
                    "is",
                    "late",
                    "library",
                    "mixin",
                    "new",
                    "on",
                    "operator",
                    "part",
                    "required",
                    "rethrow",
                    "return",
                    "sealed",
                    "set",
                    "show",
                    "static",
                    "super",
                    "switch",
                    "sync",
                    "this",
                    "throw",
                    "try",
                    "typedef",
                    "var",
                    "void",
                    "when",
                    "while",
                    "with",
                    "yield",
                ],
                types: &[
                    "int", "double", "num", "bool", "String", "List", "Map", "Set", "Future",
                    "Stream", "Object", "dynamic", "Never", "Function", "Iterable",
                ],
            },
            "hcl" | "terraform" | "tf" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: true,
                is_ini: false,
                keywords: &[
                    "resource",
                    "data",
                    "variable",
                    "output",
                    "locals",
                    "module",
                    "provider",
                    "terraform",
                    "backend",
                    "required_providers",
                    "lifecycle",
                    "dynamic",
                    "for_each",
                    "count",
                    "depends_on",
                    "for",
                    "in",
                    "if",
                    "else",
                    "endif",
                ],
                types: &[
                    "string", "number", "bool", "list", "map", "set", "object", "tuple", "any",
                ],
            },
            "proto" | "protobuf" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "syntax",
                    "edition",
                    "import",
                    "weak",
                    "public",
                    "package",
                    "option",
                    "message",
                    "enum",
                    "service",
                    "rpc",
                    "returns",
                    "stream",
                    "oneof",
                    "map",
                    "repeated",
                    "optional",
                    "required",
                    "reserved",
                    "extensions",
                    "extend",
                    "to",
                    "max",
                ],
                types: &[
                    "double", "float", "int32", "int64", "uint32", "uint64", "sint32", "sint64",
                    "fixed32", "fixed64", "sfixed32", "sfixed64", "bool", "string", "bytes",
                ],
            },
            "graphql" | "gql" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "query",
                    "mutation",
                    "subscription",
                    "fragment",
                    "on",
                    "type",
                    "interface",
                    "union",
                    "enum",
                    "input",
                    "scalar",
                    "schema",
                    "extend",
                    "implements",
                    "directive",
                    "repeatable",
                ],
                types: &["Int", "Float", "String", "Boolean", "ID"],
            },
            "nix" => Self {
                slash_comment: false,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: true,
                is_ini: false,
                keywords: &[
                    "assert", "else", "if", "in", "inherit", "let", "or", "rec", "then", "with",
                    "import", "builtins",
                ],
                types: &["pkgs", "lib", "stdenv", "derivation", "mkDerivation"],
            },
            "r" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "if", "else", "repeat", "while", "function", "for", "in", "next", "break",
                    "TRUE", "FALSE", "NULL", "Inf", "NaN", "NA", "library", "require", "return",
                ],
                types: &[
                    "numeric",
                    "integer",
                    "character",
                    "logical",
                    "list",
                    "vector",
                    "matrix",
                    "data.frame",
                    "factor",
                ],
            },
            "scala" | "sc" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: true,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: true,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "abstract",
                    "case",
                    "catch",
                    "class",
                    "def",
                    "do",
                    "else",
                    "enum",
                    "export",
                    "extends",
                    "final",
                    "finally",
                    "for",
                    "given",
                    "if",
                    "implicit",
                    "import",
                    "lazy",
                    "match",
                    "new",
                    "object",
                    "override",
                    "package",
                    "private",
                    "protected",
                    "return",
                    "sealed",
                    "super",
                    "then",
                    "this",
                    "throw",
                    "trait",
                    "try",
                    "type",
                    "using",
                    "val",
                    "var",
                    "while",
                    "with",
                    "yield",
                ],
                types: &[
                    "Any", "AnyVal", "AnyRef", "Unit", "Nothing", "Boolean", "Byte", "Short",
                    "Int", "Long", "Float", "Double", "Char", "String", "Option", "Some", "None",
                    "Either", "List", "Seq", "Vector", "Map", "Set", "Future",
                ],
            },
            "ruby" | "rb" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "alias",
                    "and",
                    "begin",
                    "break",
                    "case",
                    "class",
                    "def",
                    "defined?",
                    "do",
                    "else",
                    "elsif",
                    "end",
                    "ensure",
                    "for",
                    "if",
                    "in",
                    "module",
                    "next",
                    "nil",
                    "not",
                    "or",
                    "redo",
                    "rescue",
                    "retry",
                    "return",
                    "self",
                    "super",
                    "then",
                    "undef",
                    "unless",
                    "until",
                    "when",
                    "while",
                    "yield",
                    "require",
                    "require_relative",
                    "attr_reader",
                    "attr_writer",
                    "attr_accessor",
                    "private",
                    "protected",
                    "public",
                ],
                types: &[
                    "String", "Integer", "Float", "Array", "Hash", "Symbol", "Object", "Class",
                    "Module", "Proc", "Regexp", "Range",
                ],
            },
            "php" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "abstract",
                    "and",
                    "as",
                    "break",
                    "callable",
                    "case",
                    "catch",
                    "class",
                    "clone",
                    "const",
                    "continue",
                    "declare",
                    "default",
                    "do",
                    "echo",
                    "else",
                    "elseif",
                    "empty",
                    "enum",
                    "extends",
                    "final",
                    "finally",
                    "fn",
                    "for",
                    "foreach",
                    "function",
                    "global",
                    "goto",
                    "if",
                    "implements",
                    "include",
                    "include_once",
                    "instanceof",
                    "interface",
                    "isset",
                    "list",
                    "match",
                    "namespace",
                    "new",
                    "or",
                    "print",
                    "private",
                    "protected",
                    "public",
                    "readonly",
                    "require",
                    "require_once",
                    "return",
                    "static",
                    "switch",
                    "throw",
                    "trait",
                    "try",
                    "unset",
                    "use",
                    "var",
                    "while",
                    "xor",
                    "yield",
                ],
                types: &[
                    "int", "float", "string", "bool", "array", "object", "mixed", "void", "never",
                    "iterable", "self", "parent",
                ],
            },
            "sql" => Self {
                slash_comment: false,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: true,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "SELECT",
                    "FROM",
                    "WHERE",
                    "INSERT",
                    "INTO",
                    "VALUES",
                    "UPDATE",
                    "SET",
                    "DELETE",
                    "CREATE",
                    "TABLE",
                    "DROP",
                    "ALTER",
                    "JOIN",
                    "INNER",
                    "LEFT",
                    "RIGHT",
                    "OUTER",
                    "FULL",
                    "CROSS",
                    "ON",
                    "GROUP",
                    "BY",
                    "ORDER",
                    "ASC",
                    "DESC",
                    "LIMIT",
                    "OFFSET",
                    "AND",
                    "OR",
                    "NOT",
                    "NULL",
                    "AS",
                    "DISTINCT",
                    "HAVING",
                    "UNION",
                    "INDEX",
                    "PRIMARY",
                    "KEY",
                    "FOREIGN",
                    "REFERENCES",
                    "CASE",
                    "WHEN",
                    "THEN",
                    "ELSE",
                    "END",
                    "WITH",
                    "EXISTS",
                    "IN",
                    "LIKE",
                    "BETWEEN",
                    "IS",
                    "select",
                    "from",
                    "where",
                    "insert",
                    "into",
                    "values",
                    "update",
                    "set",
                    "delete",
                    "create",
                    "table",
                    "drop",
                    "alter",
                    "join",
                    "inner",
                    "left",
                    "right",
                    "outer",
                    "full",
                    "cross",
                    "on",
                    "group",
                    "by",
                    "order",
                    "asc",
                    "desc",
                    "limit",
                    "offset",
                    "and",
                    "or",
                    "not",
                    "null",
                    "as",
                    "distinct",
                    "having",
                    "union",
                    "index",
                    "primary",
                    "key",
                    "case",
                    "when",
                    "then",
                    "else",
                    "end",
                    "with",
                ],
                types: &[
                    "INT",
                    "INTEGER",
                    "BIGINT",
                    "SMALLINT",
                    "TEXT",
                    "VARCHAR",
                    "CHAR",
                    "BOOLEAN",
                    "FLOAT",
                    "DOUBLE",
                    "REAL",
                    "DECIMAL",
                    "NUMERIC",
                    "DATE",
                    "TIMESTAMP",
                    "BLOB",
                    "JSON",
                    "JSONB",
                    "UUID",
                ],
            },
            "shell" | "bash" | "sh" | "zsh" | "fish" | "powershell" | "ps1" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done",
                    "case", "esac", "function", "return", "export", "local", "readonly", "echo",
                    "printf", "cd", "exit", "in", "set", "unset", "shift", "source", "param",
                    "foreach",
                ],
                types: &[],
            },
            "ini" | "env" | "cfg" | "conf" | "properties" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: true,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: true,
                is_ini: true,
                keywords: &[],
                types: &[],
            },
            "toml" | "yaml" | "yml" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: true,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
            "json" | "jsonc" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: true,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
            "xml" | "html" | "htm" | "svg" => Self {
                slash_comment: false,
                block_comment: false,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: true,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
            "go" | "java" | "c" | "c++" | "cpp" | "c#" | "cs" => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: lang == "go",
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "if",
                    "else",
                    "for",
                    "while",
                    "do",
                    "switch",
                    "case",
                    "default",
                    "break",
                    "continue",
                    "return",
                    "func",
                    "function",
                    "class",
                    "struct",
                    "enum",
                    "public",
                    "private",
                    "protected",
                    "static",
                    "const",
                    "var",
                    "new",
                    "import",
                    "package",
                    "using",
                    "namespace",
                    "void",
                    "try",
                    "catch",
                    "finally",
                    "throw",
                    "interface",
                    "defer",
                    "go",
                    "chan",
                    "select",
                    "range",
                    "type",
                    "map",
                    "template",
                    "typename",
                    "virtual",
                    "override",
                    "auto",
                    "nullptr",
                    "sizeof",
                    "typedef",
                    "extern",
                    "inline",
                    "async",
                    "await",
                    "record",
                    "sealed",
                    "readonly",
                ],
                types: &[
                    "int", "long", "float", "double", "bool", "boolean", "char", "string",
                    "String", "byte", "short", "uint", "int32", "int64", "uint32", "uint64",
                    "float32", "float64", "size_t", "error", "any", "Object", "List", "Map", "Set",
                ],
            },
            _ => Self {
                slash_comment: true,
                block_comment: true,
                nested_block_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                triple_quote_string: false,
                template_string: false,
                is_rust: false,
                is_xml: false,
                is_css: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
        }
    }
}

fn tokenize_diff_spans(line: &str) -> Vec<TokenSpan> {
    if line.is_empty() {
        return Vec::new();
    }
    let kind = if line.starts_with("diff --git")
        || line.starts_with("index ")
        || line.starts_with("---")
        || line.starts_with("+++")
    {
        TokenKind::Keyword
    } else if line.starts_with("@@") {
        TokenKind::Attribute
    } else if line.starts_with('+') {
        TokenKind::String
    } else if line.starts_with('-') {
        TokenKind::Operator
    } else {
        TokenKind::Plain
    };
    vec![TokenSpan {
        kind,
        start: 0,
        end: line.len(),
    }]
}

fn scan_block_comment_cont(
    line: &str,
    start: usize,
    mut depth: u16,
    nested: bool,
) -> (usize, LexerState) {
    let bytes = line.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if nested && i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth = depth.saturating_add(1);
            i += 2;
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth = depth.saturating_sub(1);
            i += 2;
            if depth == 0 {
                return (i, LexerState::Normal);
            }
            continue;
        }
        i += 1;
    }
    (bytes.len(), LexerState::BlockComment(depth.max(1)))
}

fn scan_triple_string_cont(line: &str, start: usize, quote: char) -> (usize, bool) {
    let q = quote as u8;
    let bytes = line.as_bytes();
    let mut i = start;
    let mut escaped = false;
    while i < bytes.len() {
        if escaped {
            escaped = false;
            let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
            i += ch_len;
            continue;
        }
        if bytes[i] == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if i + 2 < bytes.len() && bytes[i] == q && bytes[i + 1] == q && bytes[i + 2] == q {
            return (i + 3, true);
        }
        let ch_len = line[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }
    (bytes.len(), false)
}

fn scan_raw_string_cont(line: &str, start: usize, hashes: u8) -> (usize, bool) {
    let bytes = line.as_bytes();
    let h = hashes as usize;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'"'
            && i + 1 + h <= bytes.len()
            && bytes[i + 1..i + 1 + h].iter().all(|&b| b == b'#')
        {
            return (i + 1 + h, true);
        }
        i += 1;
    }
    (bytes.len(), false)
}

fn scan_template_string_cont(line: &str, start: usize) -> (usize, bool) {
    let mut escaped = false;
    for (rel, ch) in line[start..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '`' {
            return (start + rel + 1, true);
        }
    }
    (line.len(), false)
}

fn scan_xml_tag_open(line: &str, start: usize, spans: &mut Vec<TokenSpan>) -> (usize, LexerState) {
    let rest = &line[start..];
    let (prefix_len, is_special) = if rest.starts_with("</") {
        (2, false)
    } else if rest.starts_with("<!") || rest.starts_with("<?") {
        (2, true)
    } else {
        (1, false)
    };
    let name_start = start + prefix_len;
    let name_end = scan_while(line, name_start, |c| {
        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
    });
    if name_end == name_start && !is_special {
        // Standalone `<` (e.g. comparison or text).
        push_span(spans, TokenKind::Punctuation, start, start + 1);
        return (start + 1, LexerState::Normal);
    }
    push_span(spans, TokenKind::Punctuation, start, name_start);
    if name_end > name_start {
        push_span(spans, TokenKind::Keyword, name_start, name_end);
    }
    (name_end, LexerState::XmlTag)
}

fn scan_xml_tag_step(line: &str, start: usize, spans: &mut Vec<TokenSpan>) -> (usize, LexerState) {
    let rest = &line[start..];
    if rest.starts_with("/>") || rest.starts_with("?>") {
        push_span(spans, TokenKind::Punctuation, start, start + 2);
        return (start + 2, LexerState::Normal);
    }
    let ch = match rest.chars().next() {
        Some(c) => c,
        None => return (line.len(), LexerState::XmlTag),
    };
    if ch == '>' {
        push_span(spans, TokenKind::Punctuation, start, start + 1);
        return (start + 1, LexerState::Normal);
    }
    if ch.is_whitespace() {
        let end = scan_while(line, start, char::is_whitespace);
        push_span(spans, TokenKind::Plain, start, end);
        return (end, LexerState::XmlTag);
    }
    if ch == '"' || ch == '\'' {
        let end = scan_string(line, start, ch);
        push_span(spans, TokenKind::String, start, end);
        return (end, LexerState::XmlTag);
    }
    if ch == '=' {
        push_span(spans, TokenKind::Operator, start, start + 1);
        return (start + 1, LexerState::XmlTag);
    }
    if ch.is_ascii_alphabetic() || ch == '_' || ch == ':' {
        let end = scan_while(line, start, |c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
        });
        push_span(spans, TokenKind::Attribute, start, end);
        return (end, LexerState::XmlTag);
    }
    let ch_len = ch.len_utf8();
    push_span(spans, TokenKind::Punctuation, start, start + ch_len);
    (start + ch_len, LexerState::XmlTag)
}

fn match_rust_raw_string_start(line: &str, start: usize) -> Option<(usize, u8)> {
    let bytes = line.as_bytes();
    let mut pos = start;
    if bytes.get(pos) == Some(&b'b') || bytes.get(pos) == Some(&b'c') {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'r') {
        return None;
    }
    pos += 1;
    let mut hashes = 0u8;
    while bytes.get(pos) == Some(&b'#') {
        hashes = hashes.saturating_add(1);
        pos += 1;
    }
    if bytes.get(pos) == Some(&b'"') {
        Some((pos + 1, hashes))
    } else {
        None
    }
}

fn match_rust_char_literal(line: &str, start: usize) -> Option<usize> {
    let rest = &line[start..];
    let mut chars = rest.char_indices();
    if chars.next()?.1 != '\'' {
        return None;
    }
    let (_, first) = chars.next()?;
    if first == '\'' {
        return None;
    }
    if first == '\\' {
        let (_, esc) = chars.next()?;
        if esc == 'u' {
            // `\u{...}'`
            if chars.next()?.1 != '{' {
                return None;
            }
            let mut found_close_brace = false;
            for (_, c) in &mut chars {
                if c == '}' {
                    found_close_brace = true;
                    break;
                }
                if !c.is_ascii_hexdigit() && c != '_' {
                    return None;
                }
            }
            if !found_close_brace {
                return None;
            }
            let (end_rel, close_q) = chars.next()?;
            return (close_q == '\'').then_some(start + end_rel + 1);
        } else if esc == 'x' {
            // `\xNN'`
            let (_, h1) = chars.next()?;
            let (_, h2) = chars.next()?;
            if !h1.is_ascii_hexdigit() || !h2.is_ascii_hexdigit() {
                return None;
            }
            let (end_rel, close_q) = chars.next()?;
            return (close_q == '\'').then_some(start + end_rel + 1);
        } else {
            let (end_rel, close_q) = chars.next()?;
            return (close_q == '\'').then_some(start + end_rel + 1);
        }
    }
    let (end_rel, close_q) = chars.next()?;
    (close_q == '\'').then_some(start + end_rel + 1)
}

fn scan_rust_attribute(line: &str, start: usize) -> usize {
    let bytes = line.as_bytes();
    let mut i = start + 1;
    if bytes.get(i) == Some(&b'!') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'[') {
        return line.len();
    }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' => depth += 1,
            b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    bytes.len()
}

fn match_python_string_start(line: &str, start: usize) -> Option<(usize, char, bool)> {
    let bytes = line.as_bytes();
    let mut pos = start;
    // Up to 2 valid string prefix characters (`r`, `f`, `b`, `u` in any case).
    let mut prefix_len = 0usize;
    while prefix_len < 2 && pos < bytes.len() {
        if matches!(
            bytes[pos],
            b'r' | b'R' | b'f' | b'F' | b'b' | b'B' | b'u' | b'U'
        ) {
            pos += 1;
            prefix_len += 1;
        } else {
            break;
        }
    }
    let q = *bytes.get(pos)?;
    if q != b'"' && q != b'\'' {
        return None;
    }
    let is_triple = pos + 2 < bytes.len() && bytes[pos + 1] == q && bytes[pos + 2] == q;
    Some((pos, q as char, is_triple))
}

fn classify_word(word: &str, style: &LangStyle, after_trimmed: &str) -> TokenKind {
    if matches!(
        word,
        "true" | "false" | "True" | "False" | "null" | "None" | "undefined"
    ) {
        return TokenKind::Bool;
    }
    if style.is_kv_config && (after_trimmed.starts_with(':') || after_trimmed.starts_with('=')) {
        return TokenKind::Key;
    }
    if style.keywords.contains(&word) {
        return TokenKind::Keyword;
    }
    if style.types.contains(&word) {
        return TokenKind::Type;
    }
    TokenKind::Plain
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == '$'
}

fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn scan_while<F: Fn(char) -> bool>(s: &str, start: usize, pred: F) -> usize {
    let mut end = start;
    for (rel, ch) in s[start..].char_indices() {
        if !pred(ch) {
            break;
        }
        end = start + rel + ch.len_utf8();
    }
    end
}

fn scan_string(s: &str, start: usize, quote: char) -> usize {
    let mut chars = s[start..].char_indices();
    let _ = chars.next(); // opening quote
    let mut escaped = false;
    for (rel, ch) in chars {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return start + rel + ch.len_utf8();
        }
    }
    s.len()
}

fn scan_number(s: &str, start: usize) -> usize {
    let mut end = start;
    for (rel, ch) in s[start..].char_indices() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' {
            end = start + rel + ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn push_span(out: &mut Vec<TokenSpan>, kind: TokenKind, start: usize, end: usize) {
    if start >= end {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == kind
        && last.end == start
    {
        last.end = end;
        return;
    }
    out.push(TokenSpan { kind, start, end });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_line_text_exactly() {
        let line = r#"pub fn count(n: usize) -> bool { return n == 42; } // comment"#;
        let tokens = tokenize_line(line, "Rust");
        let joined: String = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(joined, line);
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "fn")
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == TokenKind::Type && t.text == "usize")
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == TokenKind::Number && t.text == "42")
        );
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Comment));
    }

    #[test]
    fn handles_unicode_and_unclosed_strings_safely() {
        let line = r#"let msg = "héllo 🌍"#;
        let tokens = tokenize_line(line, "Rust");
        let joined: String = tokens.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(joined, line);
        assert!(tokens.iter().any(|t| t.kind == TokenKind::String));
    }

    #[test]
    fn highlights_toml_keys_and_comments() {
        let line = "name = \"filepad\" # app name";
        let tokens = tokenize_line(line, "TOML");
        assert!(
            tokens
                .iter()
                .any(|t| t.kind == TokenKind::Key && t.text == "name")
        );
        assert!(tokens.iter().any(|t| t.kind == TokenKind::String));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Comment));
    }

    #[test]
    fn highlights_ini_and_diff_lines() {
        let sec = tokenize_line("[server]", "ini");
        assert_eq!(sec.len(), 1);
        assert_eq!(sec[0].kind, TokenKind::Attribute);

        let semi = tokenize_line("; comment", "ini");
        assert_eq!(semi[0].kind, TokenKind::Comment);

        let kv = tokenize_line("host = localhost # local", "ini");
        assert!(
            kv.iter()
                .any(|t| t.kind == TokenKind::Key && t.text == "host")
        );
        assert!(kv.iter().any(|t| t.kind == TokenKind::Comment));

        assert_eq!(
            tokenize_line("diff --git a/x b/x", "diff")[0].kind,
            TokenKind::Keyword
        );
        assert_eq!(
            tokenize_line("@@ -1,2 +1,3 @@", "diff")[0].kind,
            TokenKind::Attribute
        );
        assert_eq!(tokenize_line("+added", "diff")[0].kind, TokenKind::String);
        assert_eq!(
            tokenize_line("-removed", "diff")[0].kind,
            TokenKind::Operator
        );
    }

    #[test]
    fn stateful_lexer_handles_multiline_block_comments_raw_strings_lifetimes_and_templates() {
        // C-style block comments across lines (nested in Rust)
        let (s1, st1) =
            tokenize_line_stateful("let x = /* outer /* inner", "rust", LexerState::Normal);
        assert_eq!(st1, LexerState::BlockComment(2));
        assert!(s1.iter().any(|s| s.kind == TokenKind::Comment));
        let (s2, st2) = tokenize_line_stateful("still comment */ still outer */ 1;", "rust", st1);
        assert_eq!(st2, LexerState::Normal);
        assert!(
            s2.iter().any(|s| s.kind == TokenKind::Number
                && s.text("still comment */ still outer */ 1;") == "1")
        );

        // Rust raw strings across lines
        let (r1, rst1) =
            tokenize_line_stateful(r##"let s = r#"hello "world""##, "rust", LexerState::Normal);
        assert_eq!(rst1, LexerState::RawString { hashes: 1 });
        assert!(r1.iter().any(|s| s.kind == TokenKind::String));
        let (r2, rst2) = tokenize_line_stateful(r##"second line"#; let y = 2;"##, "rust", rst1);
        assert_eq!(rst2, LexerState::Normal);
        assert!(
            r2.iter().any(|s| s.kind == TokenKind::Keyword
                && s.text(r##"second line"#; let y = 2;"##) == "let")
        );

        // Rust lifetimes vs char literals
        let rust_line = "fn foo<'a>(s: &'a str, c: char) -> char { let x = 'z'; c }";
        let toks = tokenize_line(rust_line, "rust");
        let joined: String = toks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(joined, rust_line);
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::Attribute && t.text == "'a")
        );
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::String && t.text == "'z'")
        );
        assert!(
            !toks
                .iter()
                .any(|t| t.kind == TokenKind::String && t.text.contains("str"))
        );

        // Python triple-quoted strings across lines
        let (p1, pst1) =
            tokenize_line_stateful(r#"doc = """first line"#, "python", LexerState::Normal);
        assert_eq!(pst1, LexerState::TripleString { quote: '"' });
        assert!(p1.iter().any(|s| s.kind == TokenKind::String));
        let (p2, pst2) = tokenize_line_stateful(r#"second line""" + "ok""#, "python", pst1);
        assert_eq!(pst2, LexerState::Normal);
        assert!(p2.iter().any(|s| s.kind == TokenKind::Operator));

        // JS template literal across lines
        let (j1, jst1) = tokenize_line_stateful("const msg = `hello", "ts", LexerState::Normal);
        assert_eq!(jst1, LexerState::TemplateString);
        assert!(j1.iter().any(|s| s.kind == TokenKind::String));
        let (j2, jst2) = tokenize_line_stateful("world`; const n = 7;", "ts", jst1);
        assert_eq!(jst2, LexerState::Normal);
        assert!(j2.iter().any(|s| s.kind == TokenKind::Number));
    }

    #[test]
    fn highlights_css_hex_colors_html_tags_and_new_languages() {
        // CSS hex colors must NOT be highlighted as comments!
        let css = "color: #1a2b3c; background: #fff; /* note */";
        let toks = tokenize_line(css, "css");
        let joined: String = toks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(joined, css);
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::Number && t.text == "#1a2b3c")
        );
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::Number && t.text == "#fff")
        );
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::Key && t.text == "color")
        );
        assert!(
            toks.iter()
                .any(|t| t.kind == TokenKind::Comment && t.text == "/* note */")
        );
        assert!(
            !toks
                .iter()
                .any(|t| t.kind == TokenKind::Comment && t.text.contains("#1a2b3c"))
        );

        // HTML multi-line comments and tags/attributes/values
        let (h1, hst1) = tokenize_line_stateful("<!-- open comment", "html", LexerState::Normal);
        assert_eq!(hst1, LexerState::XmlComment);
        assert_eq!(h1[0].kind, TokenKind::Comment);
        let (h2, hst2) =
            tokenize_line_stateful("close --> <div class=\"hero\">Hi</div>", "html", hst1);
        assert_eq!(hst2, LexerState::Normal);
        let h2_line = "close --> <div class=\"hero\">Hi</div>";
        assert!(
            h2.iter()
                .any(|s| s.kind == TokenKind::Keyword && s.text(h2_line) == "div")
        );
        assert!(
            h2.iter()
                .any(|s| s.kind == TokenKind::Attribute && s.text(h2_line) == "class")
        );
        assert!(
            h2.iter()
                .any(|s| s.kind == TokenKind::String && s.text(h2_line) == "\"hero\"")
        );

        // Additional language keyword checks
        assert!(
            tokenize_line("suspend fun main()", "kotlin")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "suspend")
        );
        assert!(
            tokenize_line("guard let x = opt else {}", "swift")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "guard")
        );
        assert!(
            tokenize_line("comptime var x: usize = 1;", "zig")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "comptime")
        );
        assert!(
            tokenize_line("local function f() -- hi", "lua")
                .iter()
                .any(|t| t.kind == TokenKind::Comment)
        );
        assert!(
            tokenize_line("resource \"aws_s3_bucket\" \"b\" {}", "terraform")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "resource")
        );
        assert!(
            tokenize_line("message User { string name = 1; }", "proto")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "message")
        );
        assert!(
            tokenize_line("query GetUser { user { id } }", "graphql")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "query")
        );
        assert!(
            tokenize_line("let x = 1; in x", "nix")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "let")
        );
        assert!(
            tokenize_line("sealed trait Expr", "scala")
                .iter()
                .any(|t| t.kind == TokenKind::Keyword && t.text == "sealed")
        );
    }

    #[test]
    fn computes_fold_ranges_and_aware_bracket_matching() {
        // Brace folding ignores braces inside strings and comments
        let rust_lines = [
            "fn main() {",
            "    let s = \"}\"; // {",
            "    if true {",
            "        println!(\"ok\");",
            "    }",
            "}",
        ];
        let folds = compute_fold_ranges(&rust_lines, "rust");
        assert_eq!(folds, vec![(0, 5), (2, 4)]);

        // Indent folding for Python
        let py_lines = [
            "def foo():",
            "    if True:",
            "        return 1",
            "    return 2",
            "",
            "x = 3",
        ];
        let py_folds = compute_fold_ranges(&py_lines, "python");
        assert_eq!(py_folds, vec![(0, 3), (1, 2)]);

        // Bracket matching ignores string/comment brackets
        let code = "fn f() {\n    let s = \"}\"; /* } */\n    let a = [1, 2];\n}";
        let open_brace = code.find('{').unwrap();
        let close_brace = code.rfind('}').unwrap();
        assert_eq!(
            find_matching_bracket_aware(code, open_brace, "rust"),
            Some(close_brace)
        );
        assert_eq!(
            find_matching_bracket_aware(code, close_brace, "rust"),
            Some(open_brace)
        );

        // Bracket inside string returns None
        let str_brace = code.find("\"}\"").unwrap() + 1;
        assert_eq!(find_matching_bracket_aware(code, str_brace, "rust"), None);
    }
}
