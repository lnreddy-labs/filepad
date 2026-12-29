use regex::{Regex, RegexBuilder};
use serde_json::Value;

/// Severity level extracted from a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
    Unknown,
}

impl LogLevel {
    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Error => "ERROR",
            LogLevel::Warn => "WARN",
            LogLevel::Info => "INFO",
            LogLevel::Debug => "DEBUG",
            LogLevel::Trace => "TRACE",
            LogLevel::Unknown => "OTHER",
        }
    }

    pub fn matches_filter(self, filter: Option<&str>) -> bool {
        let Some(f) = filter else {
            return true;
        };
        let upper = f.trim().to_ascii_uppercase();
        if upper.is_empty() || upper == "ALL" {
            return true;
        }
        self.label() == upper
    }

    fn bit(self) -> u8 {
        match self {
            LogLevel::Error => LogLevelMask::ERROR,
            LogLevel::Warn => LogLevelMask::WARN,
            LogLevel::Info => LogLevelMask::INFO,
            LogLevel::Debug => LogLevelMask::DEBUG,
            LogLevel::Trace => LogLevelMask::TRACE,
            LogLevel::Unknown => LogLevelMask::OTHER,
        }
    }
}

/// Bitmask enabling simultaneous multi-level toggles (Error/Warn/Info/Debug/Trace/Other).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogLevelMask(u8);

impl LogLevelMask {
    pub const NONE: u8 = 0;
    pub const ERROR: u8 = 1 << 0;
    pub const WARN: u8 = 1 << 1;
    pub const INFO: u8 = 1 << 2;
    pub const DEBUG: u8 = 1 << 3;
    pub const TRACE: u8 = 1 << 4;
    pub const OTHER: u8 = 1 << 5;
    pub const ALL: u8 =
        Self::ERROR | Self::WARN | Self::INFO | Self::DEBUG | Self::TRACE | Self::OTHER;

    pub const fn all() -> Self {
        Self(Self::ALL)
    }

    pub const fn none() -> Self {
        Self(Self::NONE)
    }

    pub const fn from_bits(bits: u8) -> Self {
        Self(bits & Self::ALL)
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub fn from_level(level: LogLevel) -> Self {
        Self(level.bit())
    }

    pub fn contains(self, level: LogLevel) -> bool {
        (self.0 & level.bit()) != 0
    }

    pub fn with(self, level: LogLevel) -> Self {
        Self(self.0 | level.bit())
    }

    pub fn without(self, level: LogLevel) -> Self {
        Self(self.0 & !level.bit())
    }

    pub fn toggle(self, level: LogLevel) -> Self {
        Self(self.0 ^ level.bit())
    }

    pub const fn is_all(self) -> bool {
        self.0 == Self::ALL
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl Default for LogLevelMask {
    fn default() -> Self {
        Self::all()
    }
}

/// Multi-level, include/exclude keyword or regex log filter specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogFilterSpec {
    pub levels: LogLevelMask,
    pub include: String,
    pub exclude: String,
    pub use_regex: bool,
    pub case_sensitive: bool,
    /// When `true`, multiline stack-trace continuation lines inherit their parent's level and match.
    pub include_continuations: bool,
}

impl Default for LogFilterSpec {
    fn default() -> Self {
        Self {
            levels: LogLevelMask::all(),
            include: String::new(),
            exclude: String::new(),
            use_regex: false,
            case_sensitive: false,
            include_continuations: true,
        }
    }
}

/// ANSI color parsed from SGR escape sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Text styling attributes parsed from ANSI SGR escape sequences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnsiStyle {
    pub fg: Option<AnsiColor>,
    pub bg: Option<AnsiColor>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
}

/// One styled text run produced by `parse_ansi_spans`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnsiSpan {
    pub text: String,
    pub style: AnsiStyle,
}

/// Error/warning density bucket for a log minimap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LogDensityBucket {
    pub bucket_index: usize,
    /// 1-based first line number covered by this bucket.
    pub start_line: usize,
    /// 1-based last line number covered by this bucket.
    pub end_line: usize,
    pub total: usize,
    pub error: usize,
    pub warn: usize,
}

/// Custom user-defined regex highlight rule for log lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogHighlightRule {
    pub name: String,
    pub pattern: String,
    pub color_hex: String,
    pub case_sensitive: bool,
    pub enabled: bool,
}

/// Byte span match for a `LogHighlightRule` within a single line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogHighlightMatch {
    pub rule_index: usize,
    pub start: usize,
    pub end: usize,
    pub color_hex: String,
}

/// Pre-compiled highlight rules suitable for fast per-line rendering.
#[derive(Debug, Clone)]
pub struct CompiledHighlightRules {
    rules: Vec<(usize, Regex, String)>,
}

impl CompiledHighlightRules {
    /// Compile all enabled rules, skipping any invalid regex patterns gracefully.
    pub fn compile(rules: &[LogHighlightRule]) -> Self {
        let mut compiled = Vec::new();
        for (idx, rule) in rules.iter().enumerate() {
            if !rule.enabled || rule.pattern.trim().is_empty() {
                continue;
            }
            if let Ok(re) = RegexBuilder::new(&rule.pattern)
                .case_insensitive(!rule.case_sensitive)
                .build()
            {
                compiled.push((idx, re, rule.color_hex.clone()));
            }
        }
        Self { rules: compiled }
    }

    /// Find all non-empty highlight matches in `line`, sorted by start byte offset.
    pub fn find_matches(&self, line: &str) -> Vec<LogHighlightMatch> {
        let mut out = Vec::new();
        for (rule_index, re, color_hex) in &self.rules {
            for m in re.find_iter(line) {
                if m.start() < m.end() {
                    out.push(LogHighlightMatch {
                        rule_index: *rule_index,
                        start: m.start(),
                        end: m.end(),
                        color_hex: color_hex.clone(),
                    });
                }
            }
        }
        out.sort_by_key(|m| (m.start, m.rule_index));
        out
    }
}

/// Convenience function to evaluate custom regex highlight rules against a single line.
pub fn find_highlight_matches(line: &str, rules: &[LogHighlightRule]) -> Vec<LogHighlightMatch> {
    CompiledHighlightRules::compile(rules).find_matches(line)
}

/// Parsed single line of a log file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub line_number: usize,
    pub level: LogLevel,
    /// Severity level inherited from the parent log entry for multiline stack-trace continuations.
    pub inherited_level: LogLevel,
    pub is_continuation: bool,
    pub is_json: bool,
    pub timestamp: Option<String>,
    pub text: String,
    /// Extracted message field when the line is a JSONL structured log entry.
    pub structured_message: Option<String>,
    /// Extracted key-value summary fields when the line is a JSONL structured log entry.
    pub structured_fields: Vec<(String, String)>,
}

impl LogLine {
    /// Effective level used when filtering with multiline stack-trace grouping enabled.
    pub fn effective_level(&self) -> LogLevel {
        if self.is_continuation {
            self.inherited_level
        } else {
            self.level
        }
    }
}

/// Aggregate counts per severity level.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogSummary {
    pub total: usize,
    pub error: usize,
    pub warn: usize,
    pub info: usize,
    pub debug: usize,
    pub trace: usize,
    pub unknown: usize,
}

/// Full parsed log representation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedLog {
    pub lines: Vec<LogLine>,
    pub summary: LogSummary,
    /// True when the majority of non-empty lines are JSONL structured log objects.
    pub is_jsonl: bool,
}

/// Strip ANSI CSI and OSC escape sequences from a string.
pub fn strip_ansi(input: &str) -> String {
    if !input.contains('\x1b') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if i + 1 < bytes.len() && bytes[i + 1] == b'[' {
                // CSI sequence: ESC [ <params> <intermediate> <final 0x40..=0x7E>
                i += 2;
                while i < bytes.len() && !(0x40..=0x7e).contains(&bytes[i]) {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                continue;
            } else if i + 1 < bytes.len() && bytes[i + 1] == b']' {
                // OSC sequence: ESC ] ... (BEL or ESC \)
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            } else if i + 1 < bytes.len() {
                // Two-byte escape sequence.
                i += 2;
                continue;
            }
        }
        // Safe UTF-8 char step
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

/// Parse ANSI escape sequences in a log line into styled text spans without leaving raw escape codes.
pub fn parse_ansi_spans(line: &str) -> Vec<AnsiSpan> {
    if !line.contains('\x1b') {
        return if line.is_empty() {
            Vec::new()
        } else {
            vec![AnsiSpan {
                text: line.to_string(),
                style: AnsiStyle::default(),
            }]
        };
    }

    let bytes = line.as_bytes();
    let mut spans: Vec<AnsiSpan> = Vec::new();
    let mut current_style = AnsiStyle::default();
    let mut buf = String::new();
    let mut i = 0;

    let flush = |buf: &mut String, style: AnsiStyle, spans: &mut Vec<AnsiSpan>| {
        if !buf.is_empty() {
            spans.push(AnsiSpan {
                text: std::mem::take(buf),
                style,
            });
        }
    };

    while i < bytes.len() {
        if bytes[i] == 0x1b && i + 1 < bytes.len() {
            if bytes[i + 1] == b'[' {
                let param_start = i + 2;
                let mut j = param_start;
                while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                    j += 1;
                }
                if j < bytes.len() {
                    let final_byte = bytes[j];
                    if final_byte == b'm' {
                        flush(&mut buf, current_style, &mut spans);
                        let params = &line[param_start..j];
                        apply_sgr_params(params, &mut current_style);
                    }
                    i = j + 1;
                    continue;
                } else {
                    break;
                }
            } else if bytes[i + 1] == b']' {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == 0x07 {
                        i += 1;
                        break;
                    }
                    if bytes[i] == 0x1b && i + 1 < bytes.len() && bytes[i + 1] == b'\\' {
                        i += 2;
                        break;
                    }
                    i += 1;
                }
                continue;
            } else {
                i += 2;
                continue;
            }
        }

        let ch = line[i..].chars().next().unwrap();
        buf.push(ch);
        i += ch.len_utf8();
    }

    flush(&mut buf, current_style, &mut spans);
    spans
}

fn apply_sgr_params(params: &str, style: &mut AnsiStyle) {
    if params.is_empty() {
        *style = AnsiStyle::default();
        return;
    }
    let codes: Vec<u16> = params
        .split(';')
        .map(|part| part.parse::<u16>().unwrap_or(0))
        .collect();
    let mut idx = 0;
    while idx < codes.len() {
        match codes[idx] {
            0 => *style = AnsiStyle::default(),
            1 => style.bold = true,
            2 => style.dim = true,
            3 => style.italic = true,
            4 => style.underline = true,
            22 => {
                style.bold = false;
                style.dim = false;
            }
            23 => style.italic = false,
            24 => style.underline = false,
            30..=37 => style.fg = Some(standard_ansi_color(codes[idx] - 30, false)),
            39 => style.fg = None,
            40..=47 => style.bg = Some(standard_ansi_color(codes[idx] - 40, false)),
            49 => style.bg = None,
            90..=97 => style.fg = Some(standard_ansi_color(codes[idx] - 90, true)),
            100..=107 => style.bg = Some(standard_ansi_color(codes[idx] - 100, true)),
            38 | 48 => {
                let is_fg = codes[idx] == 38;
                if idx + 2 < codes.len() && codes[idx + 1] == 5 {
                    let color = AnsiColor::Indexed(codes[idx + 2].min(255) as u8);
                    if is_fg {
                        style.fg = Some(color);
                    } else {
                        style.bg = Some(color);
                    }
                    idx += 2;
                } else if idx + 4 < codes.len() && codes[idx + 1] == 2 {
                    let color = AnsiColor::Rgb(
                        codes[idx + 2].min(255) as u8,
                        codes[idx + 3].min(255) as u8,
                        codes[idx + 4].min(255) as u8,
                    );
                    if is_fg {
                        style.fg = Some(color);
                    } else {
                        style.bg = Some(color);
                    }
                    idx += 4;
                }
            }
            _ => {}
        }
        idx += 1;
    }
}

fn standard_ansi_color(offset: u16, bright: bool) -> AnsiColor {
    match (offset, bright) {
        (0, false) => AnsiColor::Black,
        (1, false) => AnsiColor::Red,
        (2, false) => AnsiColor::Green,
        (3, false) => AnsiColor::Yellow,
        (4, false) => AnsiColor::Blue,
        (5, false) => AnsiColor::Magenta,
        (6, false) => AnsiColor::Cyan,
        (7, false) => AnsiColor::White,
        (0, true) => AnsiColor::BrightBlack,
        (1, true) => AnsiColor::BrightRed,
        (2, true) => AnsiColor::BrightGreen,
        (3, true) => AnsiColor::BrightYellow,
        (4, true) => AnsiColor::BrightBlue,
        (5, true) => AnsiColor::BrightMagenta,
        (6, true) => AnsiColor::BrightCyan,
        _ => AnsiColor::BrightWhite,
    }
}

struct ParsedJsonLog {
    level: LogLevel,
    timestamp: Option<String>,
    message: Option<String>,
    fields: Vec<(String, String)>,
}

fn try_parse_json_log_line(clean_line: &str) -> Option<ParsedJsonLog> {
    let trimmed = clean_line.trim();
    if !(trimmed.starts_with('{') && trimmed.ends_with('}')) {
        return None;
    }
    let Value::Object(map) = serde_json::from_str::<Value>(trimmed).ok()? else {
        return None;
    };

    let mut level = LogLevel::Unknown;
    let mut timestamp = None;
    let mut message = None;
    let mut fields = Vec::new();

    for (k, v) in &map {
        let key_lower = k.to_ascii_lowercase();
        if timestamp.is_none()
            && matches!(
                key_lower.as_str(),
                "timestamp" | "ts" | "time" | "@timestamp" | "datetime" | "date"
            )
        {
            timestamp = json_scalar_string(v);
            continue;
        }
        if level == LogLevel::Unknown
            && matches!(
                key_lower.as_str(),
                "level" | "severity" | "lvl" | "loglevel" | "log.level"
            )
        {
            level = json_value_to_log_level(v);
            continue;
        }
        if message.is_none() && matches!(key_lower.as_str(), "msg" | "message") {
            message = json_scalar_string(v);
            continue;
        }
        let val_str = match v {
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            Value::Array(_) | Value::Object(_) => serde_json::to_string(v).unwrap_or_default(),
        };
        fields.push((k.clone(), val_str));
    }

    Some(ParsedJsonLog {
        level,
        timestamp,
        message,
        fields,
    })
}

fn json_scalar_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn json_value_to_log_level(v: &Value) -> LogLevel {
    match v {
        Value::String(s) => level_from_token(s.trim()),
        // Pino / Bunyan numeric log levels
        Value::Number(n) => match n.as_i64() {
            Some(lvl) if lvl >= 50 => LogLevel::Error,
            Some(lvl) if lvl >= 40 => LogLevel::Warn,
            Some(lvl) if lvl >= 30 => LogLevel::Info,
            Some(lvl) if lvl >= 20 => LogLevel::Debug,
            Some(lvl) if lvl >= 10 => LogLevel::Trace,
            _ => LogLevel::Unknown,
        },
        _ => LogLevel::Unknown,
    }
}

fn is_stack_continuation(
    clean_line: &str,
    own_level: LogLevel,
    own_timestamp: &Option<String>,
) -> bool {
    if own_timestamp.is_some() {
        return false;
    }
    let trimmed = clean_line.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Explicit stack-trace / traceback headers and frames.
    if trimmed.starts_with("at ")
        || trimmed.starts_with("Caused by:")
        || trimmed.starts_with("Suppressed:")
        || trimmed.starts_with("Traceback (most recent call last):")
        || trimmed.starts_with("File \"")
        || trimmed.starts_with("goroutine ")
        || trimmed.starts_with("stack backtrace:")
        || trimmed.starts_with("panicked at ")
        || trimmed.starts_with("--- End of stack trace")
        || (trimmed.starts_with("... ") && trimmed.ends_with(" more"))
    {
        return true;
    }
    // Leading indentation (spaces or tab) without its own timestamp/level.
    if (clean_line.starts_with(' ') || clean_line.starts_with('\t'))
        && own_level == LogLevel::Unknown
    {
        return true;
    }
    false
}

fn split_log_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            lines.push(&text[start..i]);
            if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else if bytes[i] == b'\n' {
            lines.push(&text[start..i]);
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Parse text into classified log lines (with multiline stack-trace grouping and JSONL structured
/// log detection) and summary counts.
pub fn parse_log(text: &str) -> ParsedLog {
    let mut lines = Vec::new();
    let mut summary = LogSummary::default();
    let mut last_parent_level = LogLevel::Unknown;
    let mut has_parent = false;
    let mut non_empty_count = 0usize;
    let mut json_line_count = 0usize;

    for (idx, raw) in split_log_lines(text).into_iter().enumerate() {
        let clean = strip_ansi(raw);
        if !clean.trim().is_empty() {
            non_empty_count += 1;
        }

        let (level, timestamp, is_json, structured_message, structured_fields) =
            if let Some(j) = try_parse_json_log_line(&clean) {
                json_line_count += 1;
                (j.level, j.timestamp, true, j.message, j.fields)
            } else {
                let trimmed = clean.trim_start();
                let ts = extract_timestamp(trimmed);
                let lvl = detect_level(trimmed);
                (lvl, ts, false, None, Vec::new())
            };

        let is_continuation =
            !is_json && has_parent && is_stack_continuation(&clean, level, &timestamp);

        let inherited_level = if is_continuation {
            last_parent_level
        } else {
            if !clean.trim().is_empty() {
                has_parent = true;
                last_parent_level = level;
            }
            level
        };

        summary.total += 1;
        match level {
            LogLevel::Error => summary.error += 1,
            LogLevel::Warn => summary.warn += 1,
            LogLevel::Info => summary.info += 1,
            LogLevel::Debug => summary.debug += 1,
            LogLevel::Trace => summary.trace += 1,
            LogLevel::Unknown => summary.unknown += 1,
        }

        lines.push(LogLine {
            line_number: idx + 1,
            level,
            inherited_level,
            is_continuation,
            is_json,
            timestamp,
            text: raw.to_string(),
            structured_message,
            structured_fields,
        });
    }

    let is_jsonl = non_empty_count > 0 && json_line_count * 2 > non_empty_count;

    ParsedLog {
        lines,
        summary,
        is_jsonl,
    }
}

/// Filter parsed log lines by optional level string (`ALL`, `ERROR`, `WARN`, `INFO`, `DEBUG`, `TRACE`).
/// Stack-trace continuation lines follow their parent entry's inherited severity level.
pub fn filter_log_lines<'a>(log: &'a ParsedLog, filter: Option<&str>) -> Vec<&'a LogLine> {
    log.lines
        .iter()
        .filter(|line| line.effective_level().matches_filter(filter))
        .collect()
}

/// Filter parsed log lines using multi-level `LogLevelMask` and optional keyword/regex
/// include and exclude filters, preserving multiline stack traces when `include_continuations` is set.
pub fn filter_log_lines_ex<'a>(
    log: &'a ParsedLog,
    spec: &LogFilterSpec,
) -> Result<Vec<&'a LogLine>, String> {
    let inc_trimmed = spec.include.trim();
    let exc_trimmed = spec.exclude.trim();

    let inc_re = if spec.use_regex && !inc_trimmed.is_empty() {
        Some(
            RegexBuilder::new(inc_trimmed)
                .case_insensitive(!spec.case_sensitive)
                .build()
                .map_err(|e| format!("Invalid include regex: {e}"))?,
        )
    } else {
        None
    };

    let exc_re = if spec.use_regex && !exc_trimmed.is_empty() {
        Some(
            RegexBuilder::new(exc_trimmed)
                .case_insensitive(!spec.case_sensitive)
                .build()
                .map_err(|e| format!("Invalid exclude regex: {e}"))?,
        )
    } else {
        None
    };

    let inc_lower = if !spec.use_regex && !spec.case_sensitive {
        inc_trimmed.to_ascii_lowercase()
    } else {
        inc_trimmed.to_string()
    };
    let exc_lower = if !spec.use_regex && !spec.case_sensitive {
        exc_trimmed.to_ascii_lowercase()
    } else {
        exc_trimmed.to_string()
    };

    let text_matches = |haystack: &str, re: &Option<Regex>, needle: &str| -> bool {
        if let Some(r) = re {
            r.is_match(haystack)
        } else if needle.is_empty() {
            true
        } else if spec.case_sensitive {
            haystack.contains(needle)
        } else {
            haystack.to_ascii_lowercase().contains(needle)
        }
    };

    let mut out = Vec::new();
    let mut parent_matched = false;

    for line in &log.lines {
        let lvl = if spec.include_continuations {
            line.effective_level()
        } else {
            line.level
        };
        let level_ok = spec.levels.contains(lvl);
        let clean = strip_ansi(&line.text);

        let excluded = if !exc_trimmed.is_empty() {
            text_matches(&clean, &exc_re, &exc_lower)
        } else {
            false
        };

        let self_included = if !inc_trimmed.is_empty() {
            text_matches(&clean, &inc_re, &inc_lower)
        } else {
            true
        };

        if line.is_continuation && spec.include_continuations {
            let keep = level_ok && !excluded && (self_included || parent_matched);
            if keep {
                out.push(line);
            }
        } else {
            let keep = level_ok && self_included && !excluded;
            parent_matched = keep;
            if keep {
                out.push(line);
            }
        }
    }

    Ok(out)
}

/// Compute error/warning density buckets across `parsed.lines` for rendering a log minimap.
pub fn compute_log_density_buckets(
    parsed: &ParsedLog,
    num_buckets: usize,
) -> Vec<LogDensityBucket> {
    let total_lines = parsed.lines.len();
    if num_buckets == 0 || total_lines == 0 {
        return Vec::new();
    }
    let count = num_buckets.min(total_lines);
    let mut buckets: Vec<LogDensityBucket> = (0..count)
        .map(|bucket_index| LogDensityBucket {
            bucket_index,
            start_line: usize::MAX,
            end_line: 0,
            total: 0,
            error: 0,
            warn: 0,
        })
        .collect();

    for (idx, line) in parsed.lines.iter().enumerate() {
        let b_idx = ((idx as u128 * count as u128) / total_lines as u128) as usize;
        let bucket = &mut buckets[b_idx.min(count - 1)];
        bucket.start_line = bucket.start_line.min(line.line_number);
        bucket.end_line = bucket.end_line.max(line.line_number);
        bucket.total += 1;
        match line.level {
            LogLevel::Error => bucket.error += 1,
            LogLevel::Warn => bucket.warn += 1,
            _ => {}
        }
    }

    buckets
}

/// Detect log level and optional timestamp from a single log line (ANSI- and JSONL-aware).
pub fn classify_log_line(line: &str) -> (LogLevel, Option<String>) {
    let clean = strip_ansi(line);
    if let Some(j) = try_parse_json_log_line(&clean) {
        return (j.level, j.timestamp);
    }
    let trimmed = clean.trim_start();
    let timestamp = extract_timestamp(trimmed);
    let level = detect_level(trimmed);
    (level, timestamp)
}

fn level_from_token(token: &str) -> LogLevel {
    match token.to_ascii_uppercase().as_str() {
        "ERROR" | "ERR" | "FATAL" | "CRIT" | "CRITICAL" | "PANIC" | "EMERG" | "ALERT" => {
            LogLevel::Error
        }
        "WARN" | "WARNING" => LogLevel::Warn,
        "INFO" | "NOTICE" => LogLevel::Info,
        "DEBUG" | "DBG" => LogLevel::Debug,
        "TRACE" | "TRC" => LogLevel::Trace,
        _ => LogLevel::Unknown,
    }
}

fn detect_level(line: &str) -> LogLevel {
    // Check token boundaries so words like "INFORMATION" or "ERROR_COUNT" are less noisy,
    // while still catching `[ERROR]`, `WARN:`, `level=info`, etc.
    for token in line
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(16)
    {
        let lvl = level_from_token(token);
        if lvl != LogLevel::Unknown {
            return lvl;
        }
    }
    LogLevel::Unknown
}

fn extract_timestamp(line: &str) -> Option<String> {
    let s = line.strip_prefix('[').unwrap_or(line);
    let bytes = s.as_bytes();

    // 1. ISO-8601 style: YYYY-MM-DD[T ]HH:MM:SS...
    if bytes.len() >= 19
        && is_digits(&bytes[0..4])
        && bytes[4] == b'-'
        && is_digits(&bytes[5..7])
        && bytes[7] == b'-'
        && is_digits(&bytes[8..10])
        && (bytes[10] == b'T' || bytes[10] == b' ')
        && is_digits(&bytes[11..13])
        && bytes[13] == b':'
        && is_digits(&bytes[14..16])
        && bytes[16] == b':'
        && is_digits(&bytes[17..19])
    {
        let mut end = 19;
        while end < bytes.len()
            && (bytes[end].is_ascii_digit()
                || matches!(bytes[end], b'.' | b',' | b'Z' | b'+' | b'-' | b':'))
        {
            end += 1;
        }
        return s.get(..end).map(ToOwned::to_owned);
    }

    // 2. Syslog style: `Dec 28 16:50:04` or `Dec  8 16:50:04`
    if let Some(ts) = extract_syslog_timestamp(s) {
        return Some(ts);
    }

    // 3. Apache / Nginx CLF style: `[28/Dec/2026:16:50:04 +0000]` (at start or after client IP)
    if let Some(ts) = extract_clf_timestamp(line) {
        return Some(ts);
    }

    // 4. Time-only style: HH:MM:SS...
    if bytes.len() >= 8
        && is_digits(&bytes[0..2])
        && bytes[2] == b':'
        && is_digits(&bytes[3..5])
        && bytes[5] == b':'
        && is_digits(&bytes[6..8])
    {
        let mut end = 8;
        while end < bytes.len()
            && (bytes[end].is_ascii_digit() || matches!(bytes[end], b'.' | b','))
        {
            end += 1;
        }
        return s.get(..end).map(ToOwned::to_owned);
    }

    // 5. Leading Unix epoch timestamp (10-digit seconds or 13-digit ms, optional fractional part).
    if let Some(ts) = extract_epoch_timestamp(s) {
        return Some(ts);
    }

    None
}

fn is_month_abbr(b: &[u8]) -> bool {
    matches!(
        b,
        b"Jan"
            | b"Feb"
            | b"Mar"
            | b"Apr"
            | b"May"
            | b"Jun"
            | b"Jul"
            | b"Aug"
            | b"Sep"
            | b"Oct"
            | b"Nov"
            | b"Dec"
    )
}

fn extract_syslog_timestamp(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    if bytes.len() < 15 || !is_month_abbr(&bytes[0..3]) || bytes[3] != b' ' {
        return None;
    }
    let mut pos = 4;
    if pos < bytes.len() && bytes[pos] == b' ' {
        pos += 1;
    }
    let day_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() && pos - day_start < 2 {
        pos += 1;
    }
    if pos == day_start || pos >= bytes.len() || bytes[pos] != b' ' {
        return None;
    }
    pos += 1;
    if bytes.len() < pos + 8 {
        return None;
    }
    if is_digits(&bytes[pos..pos + 2])
        && bytes[pos + 2] == b':'
        && is_digits(&bytes[pos + 3..pos + 5])
        && bytes[pos + 5] == b':'
        && is_digits(&bytes[pos + 6..pos + 8])
    {
        let mut end = pos + 8;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
            end += 1;
        }
        return s.get(..end).map(ToOwned::to_owned);
    }
    None
}

fn extract_clf_timestamp(line: &str) -> Option<String> {
    // Look for `DD/Mon/YYYY:HH:MM:SS` inside `[...]` (within first 128 bytes) or at start.
    let search_slice = if line.len() > 160 {
        // Find a safe char boundary <= 160
        let mut end = 160;
        while end > 0 && !line.is_char_boundary(end) {
            end -= 1;
        }
        &line[..end]
    } else {
        line
    };

    if let Some(open) = search_slice.find('[') {
        let after = &line[open + 1..];
        if let Some(ts) = parse_clf_at_start(after) {
            return Some(ts);
        }
    }
    parse_clf_at_start(line)
}

fn parse_clf_at_start(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    // DD/Mon/YYYY:HH:MM:SS = 20 bytes minimum
    if bytes.len() < 20 {
        return None;
    }
    if is_digits(&bytes[0..2])
        && bytes[2] == b'/'
        && is_month_abbr(&bytes[3..6])
        && bytes[6] == b'/'
        && is_digits(&bytes[7..11])
        && bytes[11] == b':'
        && is_digits(&bytes[12..14])
        && bytes[14] == b':'
        && is_digits(&bytes[15..17])
        && bytes[17] == b':'
        && is_digits(&bytes[18..20])
    {
        let mut end = 20;
        // Optional timezone offset like ` +0000` or ` -0700`
        if bytes.len() >= end + 6
            && bytes[end] == b' '
            && (bytes[end + 1] == b'+' || bytes[end + 1] == b'-')
            && is_digits(&bytes[end + 2..end + 6])
        {
            end += 6;
        }
        return s.get(..end).map(ToOwned::to_owned);
    }
    None
}

fn extract_epoch_timestamp(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut digit_end = 0;
    while digit_end < bytes.len() && bytes[digit_end].is_ascii_digit() {
        digit_end += 1;
    }
    if digit_end != 10 && digit_end != 13 {
        return None;
    }
    let val = s[..digit_end].parse::<u64>().ok()?;
    let valid_range = if digit_end == 10 {
        (900_000_000..=4_102_444_800).contains(&val)
    } else {
        (900_000_000_000..=4_102_444_800_000).contains(&val)
    };
    if !valid_range {
        return None;
    }
    let mut end = digit_end;
    if end < bytes.len() && bytes[end] == b'.' {
        let frac_start = end + 1;
        let mut frac_end = frac_start;
        while frac_end < bytes.len() && bytes[frac_end].is_ascii_digit() {
            frac_end += 1;
        }
        if frac_end > frac_start {
            end = frac_end;
        }
    }
    if end < bytes.len() && !matches!(bytes[end], b' ' | b'\t' | b']' | b',' | b':' | b'|' | b'-') {
        return None;
    }
    s.get(..end).map(ToOwned::to_owned)
}

fn is_digits(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_levels_timestamps_and_summary() {
        let raw = "\
2026-12-22T10:15:30.123Z INFO Server started
2026-12-22 10:15:31 [WARN] High memory usage
10:15:32 ERROR Connection refused
DEBUG raw payload
plain continuation line
";
        let parsed = parse_log(raw);
        assert_eq!(parsed.summary.total, 5);
        assert_eq!(parsed.summary.info, 1);
        assert_eq!(parsed.summary.warn, 1);
        assert_eq!(parsed.summary.error, 1);
        assert_eq!(parsed.summary.debug, 1);
        assert_eq!(parsed.summary.unknown, 1);
        assert_eq!(
            parsed.lines[0].timestamp.as_deref(),
            Some("2026-12-22T10:15:30.123Z")
        );
        assert_eq!(parsed.lines[2].timestamp.as_deref(), Some("10:15:32"));
        assert_eq!(filter_log_lines(&parsed, Some("ERROR")).len(), 1);
        assert_eq!(filter_log_lines(&parsed, Some("ALL")).len(), 5);
    }

    #[test]
    fn handles_pure_cr_log_lines() {
        let raw = "10:00:00 INFO one\r10:00:01 ERROR two\r";
        let parsed = parse_log(raw);
        assert_eq!(parsed.summary.total, 2);
        assert_eq!(parsed.summary.info, 1);
        assert_eq!(parsed.summary.error, 1);
    }

    #[test]
    fn groups_multiline_stack_traces_with_inherited_level() {
        let raw = "\
2026-12-28T16:50:00Z INFO Request started
2026-12-28T16:50:01Z ERROR Unhandled NullPointerException
    at com.example.Service.handle(Service.java:42)
    at com.example.Server.run(Server.java:10)
Caused by: java.io.IOException: broken pipe
  File \"app.py\", line 19, in main
goroutine 1 [running]:
2026-12-28T16:50:02Z WARN Slow response
";
        let parsed = parse_log(raw);
        assert_eq!(parsed.summary.error, 1);
        assert!(parsed.lines[2].is_continuation);
        assert_eq!(parsed.lines[2].inherited_level, LogLevel::Error);
        assert_eq!(parsed.lines[4].inherited_level, LogLevel::Error);
        assert_eq!(parsed.lines[5].inherited_level, LogLevel::Error);
        assert_eq!(parsed.lines[6].inherited_level, LogLevel::Error);
        assert!(!parsed.lines[7].is_continuation);
        assert_eq!(parsed.lines[7].level, LogLevel::Warn);

        let errors_only = filter_log_lines(&parsed, Some("ERROR"));
        assert_eq!(errors_only.len(), 6);
    }

    #[test]
    fn multi_level_mask_and_include_exclude_regex_filter() {
        let raw = "\
10:00:00 INFO healthcheck ok
10:00:01 WARN disk 85% full
10:00:02 ERROR db connection timeout
    at db.rs:88
10:00:03 DEBUG sql=SELECT 1
";
        let parsed = parse_log(raw);
        let mask = LogLevelMask::none()
            .with(LogLevel::Error)
            .with(LogLevel::Warn);
        let spec = LogFilterSpec {
            levels: mask,
            include: String::new(),
            exclude: String::new(),
            use_regex: false,
            case_sensitive: false,
            include_continuations: true,
        };
        let filtered = filter_log_lines_ex(&parsed, &spec).expect("valid filter");
        assert_eq!(filtered.len(), 3); // WARN + ERROR + stack frame

        let regex_spec = LogFilterSpec {
            levels: LogLevelMask::all(),
            include: r"timeout|disk \d+%".to_string(),
            exclude: "healthcheck".to_string(),
            use_regex: true,
            case_sensitive: false,
            include_continuations: true,
        };
        let regex_res = filter_log_lines_ex(&parsed, &regex_spec).expect("valid regex");
        assert_eq!(regex_res.len(), 3); // WARN disk + ERROR timeout + its continuation

        let bad_spec = LogFilterSpec {
            include: "[unclosed".to_string(),
            use_regex: true,
            ..LogFilterSpec::default()
        };
        assert!(filter_log_lines_ex(&parsed, &bad_spec).is_err());
    }

    #[test]
    fn detects_and_parses_jsonl_structured_logs() {
        let raw = "\
{\"@timestamp\":\"2026-12-28T16:50:04Z\",\"level\":\"error\",\"msg\":\"Payment failed\",\"order_id\":99,\"retry\":false}
{\"ts\":1735404605,\"severity\":\"WARN\",\"message\":\"Rate limit near\",\"user\":\"alice\"}
{\"time\":\"2026-12-28T16:50:06Z\",\"lvl\":30,\"msg\":\"Pino info\"}
";
        let parsed = parse_log(raw);
        assert!(parsed.is_jsonl);
        assert_eq!(parsed.summary.error, 1);
        assert_eq!(parsed.summary.warn, 1);
        assert_eq!(parsed.summary.info, 1);
        assert!(parsed.lines[0].is_json);
        assert_eq!(
            parsed.lines[0].timestamp.as_deref(),
            Some("2026-12-28T16:50:04Z")
        );
        assert_eq!(
            parsed.lines[0].structured_message.as_deref(),
            Some("Payment failed")
        );
        assert!(
            parsed.lines[0]
                .structured_fields
                .iter()
                .any(|(k, v)| k == "order_id" && v == "99")
        );
        assert_eq!(parsed.lines[1].timestamp.as_deref(), Some("1735404605"));
        assert_eq!(parsed.lines[2].level, LogLevel::Info);
    }

    #[test]
    fn strips_ansi_and_parses_styled_spans() {
        let line = "\x1b[1;31mERROR\x1b[0m plain \x1b[38;2;10;20;30mrgb\x1b[0m";
        assert_eq!(strip_ansi(line), "ERROR plain rgb");

        let (lvl, _) = classify_log_line(line);
        assert_eq!(lvl, LogLevel::Error);

        let spans = parse_ansi_spans(line);
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].text, "ERROR");
        assert!(spans[0].style.bold);
        assert_eq!(spans[0].style.fg, Some(AnsiColor::Red));
        assert_eq!(spans[1].text, " plain ");
        assert_eq!(spans[1].style, AnsiStyle::default());
        assert_eq!(spans[2].text, "rgb");
        assert_eq!(spans[2].style.fg, Some(AnsiColor::Rgb(10, 20, 30)));
    }

    #[test]
    fn extracts_syslog_clf_and_unix_epoch_timestamps() {
        let (_, ts_syslog) = classify_log_line("Dec 28 16:50:04 host sshd[123]: INFO Accepted");
        assert_eq!(ts_syslog.as_deref(), Some("Dec 28 16:50:04"));

        let (_, ts_syslog_single) = classify_log_line("Dec  8 09:05:01 host kernel: WARN Oops");
        assert_eq!(ts_syslog_single.as_deref(), Some("Dec  8 09:05:01"));

        let (_, ts_clf) = classify_log_line(
            "127.0.0.1 - - [28/Dec/2026:16:50:04 +0000] \"GET /api HTTP/1.1\" 200 42",
        );
        assert_eq!(ts_clf.as_deref(), Some("28/Dec/2026:16:50:04 +0000"));

        let (_, ts_epoch) = classify_log_line("1735404604.123 INFO epoch seconds");
        assert_eq!(ts_epoch.as_deref(), Some("1735404604.123"));

        let (_, ts_epoch_ms) = classify_log_line("[1735404604123] ERROR epoch millis");
        assert_eq!(ts_epoch_ms.as_deref(), Some("1735404604123"));
    }

    #[test]
    fn computes_density_buckets_and_highlight_rules() {
        let raw = "\
10:00:00 INFO a
10:00:01 ERROR boom
10:00:02 WARN slow
10:00:03 INFO b
10:00:04 ERROR crash
10:00:05 INFO c
";
        let parsed = parse_log(raw);
        let buckets = compute_log_density_buckets(&parsed, 3);
        assert_eq!(buckets.len(), 3);
        assert_eq!(buckets[0].total, 2);
        assert_eq!(buckets[0].error, 1);
        assert_eq!(buckets[1].warn, 1);
        assert_eq!(buckets[2].error, 1);

        let rules = vec![
            LogHighlightRule {
                name: "Errors".into(),
                pattern: r"boom|crash".into(),
                color_hex: "#ff5555".into(),
                case_sensitive: false,
                enabled: true,
            },
            LogHighlightRule {
                name: "Disabled".into(),
                pattern: "INFO".into(),
                color_hex: "#00ff00".into(),
                case_sensitive: false,
                enabled: false,
            },
        ];
        let hits = find_highlight_matches("10:00:01 ERROR BOOM occurred", &rules);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].color_hex, "#ff5555");
        assert_eq!(
            &"10:00:01 ERROR BOOM occurred"[hits[0].start..hits[0].end],
            "BOOM"
        );
    }
}
