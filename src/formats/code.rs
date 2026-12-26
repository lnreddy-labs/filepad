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

/// Tokenize an entire multi-line buffer into highlighted tokens per line.
pub fn tokenize_text(text: &str, lang: &str) -> Vec<Vec<Token>> {
    text.lines().map(|line| tokenize_line(line, lang)).collect()
}

/// Lightweight, panic-free single-line tokenizer.
/// Concatenating `token.text` across the returned `Vec` always reproduces `line` exactly.
pub fn tokenize_line(line: &str, lang: &str) -> Vec<Token> {
    let lower = lang.to_ascii_lowercase();
    if matches!(lower.as_str(), "diff" | "patch") {
        return tokenize_diff_line(line);
    }
    let style = LangStyle::from_lang(&lower);
    let mut tokens = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    if style.is_ini {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            push_token(&mut tokens, TokenKind::Attribute, line);
            return tokens;
        }
    }

    while i < len {
        let ch = match line[i..].chars().next() {
            Some(c) => c,
            None => break,
        };

        // Line comments.
        if style.slash_comment && line[i..].starts_with("//") {
            push_token(&mut tokens, TokenKind::Comment, &line[i..]);
            break;
        }
        if style.hash_comment && ch == '#' {
            // In Rust, `#` starts an attribute (`#[derive(...)]` or `#![allow(...)]`).
            if style.is_rust {
                push_token(&mut tokens, TokenKind::Attribute, &line[i..]);
                break;
            }
            push_token(&mut tokens, TokenKind::Comment, &line[i..]);
            break;
        }
        if style.semi_comment && ch == ';' && line[..i].trim().is_empty() {
            push_token(&mut tokens, TokenKind::Comment, &line[i..]);
            break;
        }
        if style.dash_comment && line[i..].starts_with("--") {
            push_token(&mut tokens, TokenKind::Comment, &line[i..]);
            break;
        }
        if style.is_xml && line[i..].starts_with("<!--") {
            if let Some(end_rel) = line[i..].find("-->") {
                let end = i + end_rel + 3;
                push_token(&mut tokens, TokenKind::Comment, &line[i..end]);
                i = end;
                continue;
            } else {
                push_token(&mut tokens, TokenKind::Comment, &line[i..]);
                break;
            }
        }

        // Quoted strings ('...' or "...").
        if ch == '"' || (ch == '\'' && style.single_quote_string) {
            let end = scan_string(line, i, ch);
            push_token(&mut tokens, TokenKind::String, &line[i..end]);
            i = end;
            continue;
        }

        // Numbers.
        if ch.is_ascii_digit() {
            let end = scan_number(line, i);
            push_token(&mut tokens, TokenKind::Number, &line[i..end]);
            i = end;
            continue;
        }

        // Whitespace.
        if ch.is_whitespace() {
            let end = scan_while(line, i, char::is_whitespace);
            push_token(&mut tokens, TokenKind::Plain, &line[i..end]);
            i = end;
            continue;
        }

        // Identifiers / keywords / booleans / types / keys.
        if is_ident_start(ch) {
            let end = scan_while(line, i, is_ident_continue);
            let word = &line[i..end];
            let kind = classify_word(word, &style, line[end..].trim_start());
            push_token(&mut tokens, kind, word);
            i = end;
            continue;
        }

        // XML/HTML tags punctuation or general operators/punctuation.
        let ch_len = ch.len_utf8();
        let kind = match ch {
            '=' | '+' | '-' | '*' | '/' | '%' | '!' | '<' | '>' | '&' | '|' | '^' | '~' | '?' => {
                TokenKind::Operator
            }
            '(' | ')' | '{' | '}' | '[' | ']' | ',' | ';' | ':' | '.' => TokenKind::Punctuation,
            '@' => TokenKind::Attribute,
            _ => TokenKind::Plain,
        };
        push_token(&mut tokens, kind, &line[i..i + ch_len]);
        i += ch_len;
    }

    tokens
}

struct LangStyle {
    slash_comment: bool,
    hash_comment: bool,
    semi_comment: bool,
    dash_comment: bool,
    single_quote_string: bool,
    is_rust: bool,
    is_xml: bool,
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
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: false,
                is_rust: true,
                is_xml: false,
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
            "javascript" | "js" | "typescript" | "ts" => Self {
                slash_comment: true,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "async", "await", "break", "case", "catch", "class", "const", "continue",
                    "default", "delete", "do", "else", "export", "extends", "finally", "for",
                    "from", "function", "if", "import", "in", "instanceof", "interface", "let",
                    "new", "of", "return", "static", "super", "switch", "this", "throw", "try",
                    "type", "typeof", "var", "void", "while", "yield",
                ],
                types: &[
                    "string", "number", "boolean", "any", "unknown", "never", "object", "Promise",
                    "Array", "Record", "Map", "Set",
                ],
            },
            "python" | "py" => Self {
                slash_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "and", "as", "assert", "async", "await", "break", "class", "continue", "def",
                    "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
                    "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise",
                    "return", "try", "while", "with", "yield",
                ],
                types: &["int", "float", "str", "bool", "list", "dict", "set", "tuple", "None"],
            },
            "sql" => Self {
                slash_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: true,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET",
                    "DELETE", "CREATE", "TABLE", "DROP", "ALTER", "JOIN", "INNER", "LEFT", "RIGHT",
                    "ON", "GROUP", "BY", "ORDER", "ASC", "DESC", "LIMIT", "OFFSET", "AND", "OR",
                    "NOT", "NULL", "AS", "DISTINCT", "HAVING", "UNION", "INDEX", "PRIMARY", "KEY",
                    "select", "from", "where", "insert", "into", "values", "update", "set",
                    "delete", "create", "table", "drop", "alter", "join", "inner", "left", "right",
                    "on", "group", "by", "order", "asc", "desc", "limit", "offset", "and", "or",
                    "not", "null", "as", "distinct", "having", "union",
                ],
                types: &["INT", "INTEGER", "TEXT", "VARCHAR", "BOOLEAN", "FLOAT", "REAL", "DATE"],
            },
            "shell" | "bash" | "sh" | "powershell" | "ps1" => Self {
                slash_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case",
                    "esac", "function", "return", "export", "local", "echo", "cd", "exit", "in",
                    "param", "foreach",
                ],
                types: &[],
            },
            "ini" | "env" | "cfg" | "conf" | "properties" => Self {
                slash_comment: false,
                hash_comment: true,
                semi_comment: true,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: true,
                is_ini: true,
                keywords: &[],
                types: &[],
            },
            "toml" | "yaml" | "yml" => Self {
                slash_comment: false,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: true,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
            "xml" | "html" | "htm" | "svg" => Self {
                slash_comment: false,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: true,
                is_kv_config: false,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
            "go" | "java" | "c" | "c++" | "cpp" | "c#" | "cs" => Self {
                slash_comment: true,
                hash_comment: false,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[
                    "if", "else", "for", "while", "do", "switch", "case", "default", "break",
                    "continue", "return", "func", "function", "class", "struct", "enum", "public",
                    "private", "protected", "static", "const", "var", "new", "import", "package",
                    "using", "namespace", "void", "try", "catch", "finally", "throw", "interface",
                ],
                types: &[
                    "int", "long", "float", "double", "bool", "boolean", "char", "string", "String",
                    "byte", "short", "uint", "int64", "float64",
                ],
            },
            _ => Self {
                slash_comment: true,
                hash_comment: true,
                semi_comment: false,
                dash_comment: false,
                single_quote_string: true,
                is_rust: false,
                is_xml: false,
                is_kv_config: false,
                is_ini: false,
                keywords: &[],
                types: &[],
            },
        }
    }
}

fn tokenize_diff_line(line: &str) -> Vec<Token> {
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
    vec![Token {
        kind,
        text: line.to_string(),
    }]
}

fn classify_word(word: &str, style: &LangStyle, after_trimmed: &str) -> TokenKind {
    if matches!(word, "true" | "false" | "True" | "False" | "null" | "None" | "undefined") {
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

fn push_token(out: &mut Vec<Token>, kind: TokenKind, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.kind == kind
    {
        last.text.push_str(text);
        return;
    }
    out.push(Token {
        kind,
        text: text.to_string(),
    });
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
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Keyword && t.text == "fn"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Type && t.text == "usize"));
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Number && t.text == "42"));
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
        assert!(tokens.iter().any(|t| t.kind == TokenKind::Key && t.text == "name"));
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
        assert!(kv.iter().any(|t| t.kind == TokenKind::Key && t.text == "host"));
        assert!(kv.iter().any(|t| t.kind == TokenKind::Comment));

        assert_eq!(tokenize_line("diff --git a/x b/x", "diff")[0].kind, TokenKind::Keyword);
        assert_eq!(tokenize_line("@@ -1,2 +1,3 @@", "diff")[0].kind, TokenKind::Attribute);
        assert_eq!(tokenize_line("+added", "diff")[0].kind, TokenKind::String);
        assert_eq!(tokenize_line("-removed", "diff")[0].kind, TokenKind::Operator);
    }
}
