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
}

/// Parsed single line of a log file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub line_number: usize,
    pub level: LogLevel,
    pub timestamp: Option<String>,
    pub text: String,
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
}

/// Parse text into classified log lines and summary counts.
pub fn parse_log(text: &str) -> ParsedLog {
    let mut lines = Vec::new();
    let mut summary = LogSummary::default();

    for (idx, raw) in crate::document::split_lines_cr_aware(text).into_iter().enumerate() {
        let (level, timestamp) = classify_log_line(raw);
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
            timestamp,
            text: raw.to_string(),
        });
    }

    ParsedLog { lines, summary }
}

/// Filter parsed log lines by optional level string (`ALL`, `ERROR`, `WARN`, `INFO`, `DEBUG`, `TRACE`).
pub fn filter_log_lines<'a>(log: &'a ParsedLog, filter: Option<&str>) -> Vec<&'a LogLine> {
    log.lines
        .iter()
        .filter(|line| line.level.matches_filter(filter))
        .collect()
}

/// Detect log level and optional leading timestamp from a single log line.
pub fn classify_log_line(line: &str) -> (LogLevel, Option<String>) {
    let trimmed = line.trim_start();
    let timestamp = extract_timestamp(trimmed);
    let level = detect_level(trimmed);
    (level, timestamp)
}

fn detect_level(line: &str) -> LogLevel {
    // Check token boundaries so words like "INFORMATION" or "ERROR_COUNT" are less noisy,
    // while still catching `[ERROR]`, `WARN:`, `level=info`, etc.
    for token in line
        .split(|c: char| !(c.is_ascii_alphanumeric()))
        .filter(|t| !t.is_empty())
        .take(16)
    {
        match token.to_ascii_uppercase().as_str() {
            "ERROR" | "ERR" | "FATAL" | "CRIT" | "CRITICAL" | "PANIC" => return LogLevel::Error,
            "WARN" | "WARNING" => return LogLevel::Warn,
            "INFO" | "NOTICE" => return LogLevel::Info,
            "DEBUG" | "DBG" => return LogLevel::Debug,
            "TRACE" | "TRC" => return LogLevel::Trace,
            _ => {}
        }
    }
    LogLevel::Unknown
}

fn extract_timestamp(line: &str) -> Option<String> {
    let s = line.strip_prefix('[').unwrap_or(line);
    let bytes = s.as_bytes();

    // ISO-8601 style: YYYY-MM-DD[T ]HH:MM:SS...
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

    // Time-only style: HH:MM:SS...
    if bytes.len() >= 8
        && is_digits(&bytes[0..2])
        && bytes[2] == b':'
        && is_digits(&bytes[3..5])
        && bytes[5] == b':'
        && is_digits(&bytes[6..8])
    {
        let mut end = 8;
        while end < bytes.len() && (bytes[end].is_ascii_digit() || matches!(bytes[end], b'.' | b',')) {
            end += 1;
        }
        return s.get(..end).map(ToOwned::to_owned);
    }

    None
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
}
