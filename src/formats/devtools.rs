//! Offline developer inspection utilities:
//! - Smart Payload Auto-Detector (JWT, Base64, URL-encoded, Unix epoch, PEM X.509, Hex, UUID)
//! - Offline JWT Decoder (header, payload, live expiry status — zero network calls)
//! - X.509 PEM/DER Certificate Inspector (`x509-parser` + `sha2` SHA-256 fingerprint)
//! - `.env` Parser (duplicate/malformed detection + secret masking)
//! - `.har` HTTP Archive Parser + `curl` command generator
//! - `.ipynb` Jupyter Notebook Parser
//! - Pure-Rust Offline Encoders/Decoders, SHA-256 hex digest, and Epoch <-> ISO-8601 UTC

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

// ---------------------------------------------------------------------------
// 1. Offline Encoders, Hashes & Pure-Rust Civil Date / ISO-8601 UTC
// ---------------------------------------------------------------------------

/// Standard Base64 encode.
pub fn base64_encode(input: &[u8]) -> String {
    STANDARD.encode(input)
}

/// Flexible Base64 decode supporting standard or URL-safe alphabets, with or without `=` padding,
/// and ignoring embedded ASCII whitespace.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    STANDARD
        .decode(&cleaned)
        .or_else(|_| STANDARD_NO_PAD.decode(&cleaned))
        .or_else(|_| URL_SAFE.decode(&cleaned))
        .or_else(|_| URL_SAFE_NO_PAD.decode(&cleaned))
        .map_err(|e| format!("Invalid Base64: {e}"))
}

/// RFC 3986 percent-encoding (unreserved `A-Z a-z 0-9 - _ . ~` left intact).
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Percent-decode a URL-encoded string (also decodes `+` as space when `plus_as_space` is false?
/// Here `%XX` is decoded per RFC 3986; invalid `%` escapes return an error).
pub fn url_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(format!("Incomplete percent-escape at byte {i}"));
            }
            let hi = hex_val(bytes[i + 1])
                .ok_or_else(|| format!("Invalid hex digit in percent-escape at byte {i}"))?;
            let lo = hex_val(bytes[i + 2])
                .ok_or_else(|| format!("Invalid hex digit in percent-escape at byte {i}"))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| format!("Decoded bytes are not valid UTF-8: {e}"))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decode an even-length hex string (optional `0x` prefix and whitespace ignored).
pub fn hex_decode(input: &str) -> Result<Vec<u8>, String> {
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    let cleaned: String = stripped
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && *c != ':')
        .collect();
    if !cleaned.len().is_multiple_of(2) {
        return Err("Hex string must have an even number of hex digits".to_string());
    }
    let bytes = cleaned.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for &[c0, c1] in bytes.as_chunks::<2>().0 {
        let hi = hex_val(c0).ok_or_else(|| "Invalid hex character".to_string())?;
        let lo = hex_val(c1).ok_or_else(|| "Invalid hex character".to_string())?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

/// Compute lowercase SHA-256 hex digest.
pub fn sha256_hex(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Compute colon-separated uppercase SHA-256 fingerprint (standard X.509 display).
pub fn sha256_fingerprint_colon(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    let digest = hasher.finalize();
    digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Convert Unix epoch seconds to an ISO-8601 UTC string (`YYYY-MM-DDTHH:MM:SSZ`)
/// using Howard Hinnant's civil-from-days algorithm (pure Rust, zero external date crates).
pub fn epoch_to_iso8601_utc(epoch_secs: i64) -> String {
    let days = epoch_secs.div_euclid(86_400);
    let sod = epoch_secs.rem_euclid(86_400);
    let hour = sod / 3_600;
    let minute = (sod % 3_600) / 60;
    let second = sod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Parse an ISO-8601 UTC (or offset) timestamp (`YYYY-MM-DD[T| ]HH:MM:SS[.fff][Z|+HH:MM|-HH:MM]`)
/// into Unix epoch seconds.
pub fn iso8601_utc_to_epoch(iso: &str) -> Result<i64, String> {
    let s = iso.trim();
    if s.len() < 10 {
        return Err("Timestamp too short (expected YYYY-MM-DD...)".to_string());
    }
    let date_part = &s[..10];
    let mut date_iter = date_part.split('-');
    let year: i64 = date_iter
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| "Invalid year".to_string())?;
    let month: u32 = date_iter
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| "Invalid month".to_string())?;
    let day: u32 = date_iter
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| "Invalid day".to_string())?;

    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return Err("Month or day out of range".to_string());
    }

    let days = days_from_civil(year, month, day);
    if s.len() == 10 {
        return Ok(days * 86_400);
    }

    let sep = s.as_bytes()[10];
    if sep != b'T' && sep != b't' && sep != b' ' {
        return Err("Expected 'T' or space between date and time".to_string());
    }
    let time_and_tz = &s[11..];

    // Split optional timezone (`Z`, `+HH:MM`, `-HH:MM`).
    let (time_frac, tz_offset_secs) = if let Some(stripped) = time_and_tz
        .strip_suffix('Z')
        .or_else(|| time_and_tz.strip_suffix('z'))
    {
        (stripped, 0i64)
    } else if let Some(pos) = time_and_tz.rfind(['+', '-']) {
        let (t, tz) = time_and_tz.split_at(pos);
        let sign = if tz.starts_with('-') { -1i64 } else { 1i64 };
        let tz_digits = &tz[1..];
        let (th, tm) = if let Some((h, m)) = tz_digits.split_once(':') {
            (
                h.parse::<i64>().map_err(|_| "Invalid timezone hour")?,
                m.parse::<i64>().map_err(|_| "Invalid timezone minute")?,
            )
        } else if tz_digits.len() == 4 {
            (
                tz_digits[..2]
                    .parse::<i64>()
                    .map_err(|_| "Invalid timezone hour")?,
                tz_digits[2..]
                    .parse::<i64>()
                    .map_err(|_| "Invalid timezone minute")?,
            )
        } else {
            return Err("Invalid timezone offset".to_string());
        };
        (t, sign * (th * 3_600 + tm * 60))
    } else {
        (time_and_tz, 0i64)
    };

    let time_core = time_frac.split('.').next().unwrap_or(time_frac);
    let parts: Vec<&str> = time_core.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return Err("Invalid time format (expected HH:MM or HH:MM:SS)".to_string());
    }
    let hour: i64 = parts[0].parse().map_err(|_| "Invalid hour")?;
    let minute: i64 = parts[1].parse().map_err(|_| "Invalid minute")?;
    let second: i64 = if parts.len() == 3 {
        parts[2].parse().map_err(|_| "Invalid second")?
    } else {
        0
    };
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return Err("Time component out of range".to_string());
    }

    Ok(days * 86_400 + hour * 3_600 + minute * 60 + second - tz_offset_secs)
}

/// Howard Hinnant's `civil_from_days` algorithm: days since 1970-01-01 -> (year, month, day).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

/// Howard Hinnant's `days_from_civil` algorithm: (year, month, day) -> days since 1970-01-01.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_duration_human(secs: i64) -> String {
    let abs = secs.unsigned_abs();
    if abs < 60 {
        format!("{abs}s")
    } else if abs < 3_600 {
        format!("{}m {}s", abs / 60, abs % 60)
    } else if abs < 86_400 {
        format!("{}h {}m", abs / 3_600, (abs % 3_600) / 60)
    } else {
        let days = abs / 86_400;
        let hours = (abs % 86_400) / 3_600;
        format!("{days}d {hours}h")
    }
}

// ---------------------------------------------------------------------------
// 2. Offline JWT Decoder
// ---------------------------------------------------------------------------

/// Live expiry assessment of a decoded JWT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JwtExpiryStatus {
    Valid { remaining_secs: i64, human: String },
    Expired { ago_secs: i64, human: String },
    NotYetValid { starts_in_secs: i64, human: String },
    NoExpiry,
}

/// Offline inspection result for a JSON Web Token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JwtInspection {
    pub header_json: String,
    pub payload_json: String,
    pub signature_b64: String,
    pub algorithm: Option<String>,
    pub token_type: Option<String>,
    pub subject: Option<String>,
    pub issuer: Option<String>,
    pub issued_at: Option<i64>,
    pub not_before: Option<i64>,
    pub expires_at: Option<i64>,
    pub expiry_status: JwtExpiryStatus,
}

/// Decode a JWT offline against the current wall-clock time. Never performs network calls.
pub fn decode_jwt(token: &str) -> Result<JwtInspection, String> {
    decode_jwt_at(token, now_unix_secs())
}

/// Deterministic JWT decoder evaluated at `now_secs` (Unix epoch seconds).
pub fn decode_jwt_at(token: &str, now_secs: i64) -> Result<JwtInspection, String> {
    let trimmed = token.trim();
    let stripped = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim();

    let parts: Vec<&str> = stripped.split('.').collect();
    if parts.len() != 3 {
        return Err(format!(
            "JWT must have 3 dot-separated segments (found {})",
            parts.len()
        ));
    }

    let header_bytes = base64_decode(parts[0]).map_err(|e| format!("JWT header: {e}"))?;
    let payload_bytes = base64_decode(parts[1]).map_err(|e| format!("JWT payload: {e}"))?;

    let header_val: serde_json::Value = serde_json::from_slice(&header_bytes)
        .map_err(|e| format!("JWT header is not valid JSON: {e}"))?;
    let payload_val: serde_json::Value = serde_json::from_slice(&payload_bytes)
        .map_err(|e| format!("JWT payload is not valid JSON: {e}"))?;

    if !header_val.is_object() || !payload_val.is_object() {
        return Err("JWT header and payload must be JSON objects".to_string());
    }

    let algorithm = header_val
        .get("alg")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let token_type = header_val
        .get("typ")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let subject = payload_val
        .get("sub")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let issuer = payload_val
        .get("iss")
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned);
    let issued_at = payload_val.get("iat").and_then(|v| v.as_i64());
    let not_before = payload_val.get("nbf").and_then(|v| v.as_i64());
    let expires_at = payload_val.get("exp").and_then(|v| v.as_i64());

    let expiry_status = if let Some(nbf) = not_before
        && now_secs < nbf
    {
        let diff = nbf - now_secs;
        JwtExpiryStatus::NotYetValid {
            starts_in_secs: diff,
            human: format!("Not yet valid (starts in {})", format_duration_human(diff)),
        }
    } else if let Some(exp) = expires_at {
        if now_secs >= exp {
            let ago = now_secs - exp;
            JwtExpiryStatus::Expired {
                ago_secs: ago,
                human: format!("Expired {} ago", format_duration_human(ago)),
            }
        } else {
            let rem = exp - now_secs;
            JwtExpiryStatus::Valid {
                remaining_secs: rem,
                human: format!("Valid (expires in {})", format_duration_human(rem)),
            }
        }
    } else {
        JwtExpiryStatus::NoExpiry
    };

    let header_json = serde_json::to_string_pretty(&header_val).unwrap_or_default();
    let payload_json = serde_json::to_string_pretty(&payload_val).unwrap_or_default();

    Ok(JwtInspection {
        header_json,
        payload_json,
        signature_b64: parts[2].to_string(),
        algorithm,
        token_type,
        subject,
        issuer,
        issued_at,
        not_before,
        expires_at,
        expiry_status,
    })
}

// ---------------------------------------------------------------------------
// 3. X.509 Certificate Inspector (PEM or DER)
// ---------------------------------------------------------------------------

/// Extracted X.509 certificate metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X509CertInfo {
    pub version: u32,
    pub subject: String,
    pub issuer: String,
    pub serial_hex: String,
    pub not_before: String,
    pub not_after: String,
    pub not_before_ts: i64,
    pub not_after_ts: i64,
    pub is_expired: bool,
    pub is_not_yet_valid: bool,
    pub days_remaining: i64,
    pub validity_status: String,
    pub sans: Vec<String>,
    pub public_key_algorithm: String,
    pub public_key_bits: Option<usize>,
    pub signature_algorithm: String,
    pub is_ca: bool,
    pub sha256_fingerprint: String,
}

/// Inspect a single X.509 certificate from either PEM text or raw DER bytes.
pub fn inspect_x509_pem_or_der(bytes: &[u8]) -> Result<X509CertInfo, String> {
    inspect_x509_pem_or_der_at(bytes, now_unix_secs())
}

/// Inspect all certificates in a PEM chain (or a single DER certificate).
pub fn inspect_x509_chain(bytes: &[u8]) -> Result<Vec<X509CertInfo>, String> {
    let now = now_unix_secs();
    if bytes.windows(11).any(|w| w == b"-----BEGIN ") {
        let mut results = Vec::new();
        let mut slice = bytes;
        while !slice.is_empty() {
            match x509_parser::pem::parse_x509_pem(slice) {
                Ok((rem, pem)) => {
                    results.push(parse_der_cert_at(&pem.contents, now)?);
                    slice = rem;
                }
                Err(_) => break,
            }
        }
        if results.is_empty() {
            Err("No valid PEM certificates found".to_string())
        } else {
            Ok(results)
        }
    } else {
        Ok(vec![parse_der_cert_at(bytes, now)?])
    }
}

/// Deterministic X.509 inspection evaluated at `now_secs`.
pub fn inspect_x509_pem_or_der_at(bytes: &[u8], now_secs: i64) -> Result<X509CertInfo, String> {
    let der_owned: Vec<u8>;
    let der: &[u8] = if bytes.windows(11).any(|w| w == b"-----BEGIN ") {
        let (_, pem) = x509_parser::pem::parse_x509_pem(bytes)
            .map_err(|e| format!("Failed to parse PEM block: {e}"))?;
        der_owned = pem.contents;
        &der_owned
    } else {
        bytes
    };
    parse_der_cert_at(der, now_secs)
}

fn parse_der_cert_at(der: &[u8], now_secs: i64) -> Result<X509CertInfo, String> {
    let (_, cert) = x509_parser::parse_x509_certificate(der)
        .map_err(|e| format!("Failed to parse X.509 DER certificate: {e}"))?;

    let not_before_ts = cert.validity().not_before.timestamp();
    let not_after_ts = cert.validity().not_after.timestamp();
    let not_before = epoch_to_iso8601_utc(not_before_ts);
    let not_after = epoch_to_iso8601_utc(not_after_ts);

    let is_not_yet_valid = now_secs < not_before_ts;
    let is_expired = now_secs > not_after_ts;
    let secs_remaining = not_after_ts - now_secs;
    let days_remaining = secs_remaining / 86_400;

    let validity_status = if is_not_yet_valid {
        format!(
            "Not yet valid (starts in {})",
            format_duration_human(not_before_ts - now_secs)
        )
    } else if is_expired {
        format!(
            "Expired {} ago",
            format_duration_human(now_secs - not_after_ts)
        )
    } else {
        format!("Valid ({days_remaining}d remaining)")
    };

    let mut sans = Vec::new();
    if let Ok(Some(ext)) = cert.subject_alternative_name() {
        for name in &ext.value.general_names {
            let formatted = match name {
                x509_parser::extensions::GeneralName::DNSName(d) => format!("DNS:{d}"),
                x509_parser::extensions::GeneralName::RFC822Name(e) => format!("Email:{e}"),
                x509_parser::extensions::GeneralName::URI(u) => format!("URI:{u}"),
                x509_parser::extensions::GeneralName::IPAddress(ip) => {
                    format!("IP:{}", format_ip_bytes(ip))
                }
                other => format!("{other:?}"),
            };
            sans.push(formatted);
        }
    }

    let spki = cert.public_key();
    let pk_oid = spki.algorithm.algorithm.to_id_string();
    let public_key_algorithm = friendly_oid_name(&pk_oid);
    let public_key_bits = spki.parsed().ok().map(|pk| pk.key_size());

    let sig_oid = cert.signature_algorithm.algorithm.to_id_string();
    let signature_algorithm = friendly_oid_name(&sig_oid);

    Ok(X509CertInfo {
        version: cert.version().0 + 1,
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        serial_hex: cert.raw_serial_as_string().to_ascii_uppercase(),
        not_before,
        not_after,
        not_before_ts,
        not_after_ts,
        is_expired,
        is_not_yet_valid,
        days_remaining,
        validity_status,
        sans,
        public_key_algorithm,
        public_key_bits,
        signature_algorithm,
        is_ca: cert.is_ca(),
        sha256_fingerprint: sha256_fingerprint_colon(der),
    })
}

fn format_ip_bytes(bytes: &[u8]) -> String {
    match bytes.len() {
        4 => format!("{}.{}.{}.{}", bytes[0], bytes[1], bytes[2], bytes[3]),
        16 => {
            let parts: Vec<String> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[a, b]| format!("{a:02x}{b:02x}"))
                .collect();
            parts.join(":")
        }
        _ => bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(":"),
    }
}

fn friendly_oid_name(oid: &str) -> String {
    match oid {
        "1.2.840.113549.1.1.1" => "RSA".to_string(),
        "1.2.840.113549.1.1.5" => "SHA1withRSA".to_string(),
        "1.2.840.113549.1.1.11" => "SHA256withRSA".to_string(),
        "1.2.840.113549.1.1.12" => "SHA384withRSA".to_string(),
        "1.2.840.113549.1.1.13" => "SHA512withRSA".to_string(),
        "1.2.840.10045.2.1" => "ECDSA".to_string(),
        "1.2.840.10045.4.3.2" => "ECDSA-SHA256".to_string(),
        "1.2.840.10045.4.3.3" => "ECDSA-SHA384".to_string(),
        "1.2.840.10045.4.3.4" => "ECDSA-SHA512".to_string(),
        "1.3.101.112" => "Ed25519".to_string(),
        "1.3.101.113" => "Ed448".to_string(),
        other => other.to_string(),
    }
}

// ---------------------------------------------------------------------------
// 4. Smart Payload Auto-Detector
// ---------------------------------------------------------------------------

/// Category of an automatically detected developer payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedPayloadKind {
    Jwt,
    PemCertificate,
    Uuid,
    UnixTimestamp,
    UrlEncoded,
    Base64,
    Hex,
}

/// One candidate interpretation produced by [`detect_dev_payload`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPayload {
    pub kind: DetectedPayloadKind,
    pub label: String,
    pub summary: String,
    pub decoded_preview: String,
    /// Confidence score `0..=100` (higher is more specific).
    pub confidence: u8,
}

/// Auto-detect developer encodings and tokens in `input` (JWT, PEM X.509, UUID, Unix epoch,
/// URL-encoded string, Base64, Hex). Results are sorted by descending confidence.
pub fn detect_dev_payload(input: &str) -> Vec<DetectedPayload> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let mut hits: Vec<DetectedPayload> = Vec::new();

    // 1. PEM / X.509 Certificate
    if trimmed.contains("-----BEGIN CERTIFICATE-----") {
        let (summary, preview) = match inspect_x509_pem_or_der(trimmed.as_bytes()) {
            Ok(info) => (
                format!("{} ({})", info.subject, info.validity_status),
                format!(
                    "Subject: {}\nIssuer: {}\nExpires: {}\nSHA-256: {}",
                    info.subject, info.issuer, info.not_after, info.sha256_fingerprint
                ),
            ),
            Err(e) => ("PEM certificate block (parse error)".to_string(), e),
        };
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::PemCertificate,
            label: "X.509 Certificate (PEM)".to_string(),
            summary,
            decoded_preview: preview,
            confidence: 99,
        });
        return hits;
    }

    // 2. JWT token
    if let Ok(jwt) = decode_jwt(trimmed) {
        let alg = jwt.algorithm.as_deref().unwrap_or("unknown");
        let status = match &jwt.expiry_status {
            JwtExpiryStatus::Valid { human, .. }
            | JwtExpiryStatus::Expired { human, .. }
            | JwtExpiryStatus::NotYetValid { human, .. } => human.clone(),
            JwtExpiryStatus::NoExpiry => "No expiry claim".to_string(),
        };
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::Jwt,
            label: "JWT Token".to_string(),
            summary: format!("alg={alg} · {status}"),
            decoded_preview: format!("{}\n---\n{}", jwt.header_json, jwt.payload_json),
            confidence: 98,
        });
    }

    // 3. UUID (8-4-4-4-12 hex)
    if is_uuid(trimmed) {
        let version_char = trimmed.as_bytes()[14] as char;
        let variant_nibble = hex_val(trimmed.as_bytes()[19]).unwrap_or(0);
        let variant = if (variant_nibble & 0x8) == 0 {
            "NCS"
        } else if (variant_nibble & 0xC) == 0x8 {
            "RFC 4122"
        } else if (variant_nibble & 0xE) == 0xC {
            "Microsoft"
        } else {
            "Future"
        };
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::Uuid,
            label: "UUID".to_string(),
            summary: format!("v{version_char} ({variant})"),
            decoded_preview: trimmed.to_ascii_lowercase(),
            confidence: 95,
        });
    }

    // 4. Unix Epoch Timestamp (10-digit seconds or 13-digit milliseconds)
    if trimmed.bytes().all(|b| b.is_ascii_digit())
        && (trimmed.len() == 10 || trimmed.len() == 13)
        && let Ok(val) = trimmed.parse::<i64>()
    {
        let (secs, unit) = if trimmed.len() == 13 {
            (val / 1_000, "ms")
        } else {
            (val, "s")
        };
        // Plausible range: 1970-01-01 to 2200-01-01.
        if (0..=7_258_118_400).contains(&secs) {
            let iso = epoch_to_iso8601_utc(secs);
            hits.push(DetectedPayload {
                kind: DetectedPayloadKind::UnixTimestamp,
                label: format!("Unix Timestamp ({unit})"),
                summary: iso.clone(),
                decoded_preview: iso,
                confidence: 90,
            });
        }
    }

    // 5. URL-encoded string (contains at least one valid %XX escape)
    if trimmed.contains('%')
        && has_valid_percent_escape(trimmed)
        && let Ok(decoded) = url_decode(trimmed)
        && decoded != trimmed
    {
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::UrlEncoded,
            label: "URL-Encoded String".to_string(),
            summary: format!("{} chars decoded", decoded.chars().count()),
            decoded_preview: decoded,
            confidence: 85,
        });
    }

    // 6. Hex string (even-length hex, optional 0x prefix, >= 8 hex digits)
    if is_plausible_hex(trimmed)
        && let Ok(bytes) = hex_decode(trimmed)
    {
        let hash_hint = match bytes.len() {
            16 => " (128-bit / MD5 length)",
            20 => " (160-bit / SHA-1 length)",
            32 => " (256-bit / SHA-256 length)",
            64 => " (512-bit / SHA-512 length)",
            _ => "",
        };
        let preview = match std::str::from_utf8(&bytes) {
            Ok(s)
                if s.chars()
                    .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')) =>
            {
                s.to_string()
            }
            _ => format!("{} raw bytes", bytes.len()),
        };
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::Hex,
            label: "Hex String".to_string(),
            summary: format!("{} bytes{hash_hint}", bytes.len()),
            decoded_preview: preview,
            confidence: if trimmed.starts_with("0x") || trimmed.starts_with("0X") {
                82
            } else {
                65
            },
        });
    }

    // 7. Base64 string (only if not already matched as a JWT)
    if !hits.iter().any(|h| h.kind == DetectedPayloadKind::Jwt)
        && is_plausible_base64(trimmed)
        && let Ok(bytes) = base64_decode(trimmed)
        && !bytes.is_empty()
    {
        let (summary, preview, conf) = match std::str::from_utf8(&bytes) {
            Ok(s)
                if s.chars()
                    .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')) =>
            {
                (
                    format!("UTF-8 text ({} bytes)", bytes.len()),
                    s.to_string(),
                    if trimmed.ends_with('=') { 84 } else { 72 },
                )
            }
            _ => (
                format!("Binary payload ({} bytes)", bytes.len()),
                format!(
                    "Hex: {}",
                    bytes
                        .iter()
                        .take(32)
                        .map(|b| format!("{b:02x}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
                if trimmed.ends_with('=') { 70 } else { 55 },
            ),
        };
        hits.push(DetectedPayload {
            kind: DetectedPayloadKind::Base64,
            label: "Base64".to_string(),
            summary,
            decoded_preview: preview,
            confidence: conf,
        });
    }

    hits.sort_by_key(|h| std::cmp::Reverse(h.confidence));
    hits
}

fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (i, &ch) in b.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn has_valid_percent_escape(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i + 2 < b.len() {
        if b[i] == b'%' && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            return true;
        }
        i += 1;
    }
    false
}

fn is_plausible_hex(s: &str) -> bool {
    let body = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if body.len() < 8 || !body.len().is_multiple_of(2) {
        return false;
    }
    if !body.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    // Avoid tagging pure decimal timestamps as hex unless 0x-prefixed.
    if !s.starts_with("0x") && !s.starts_with("0X") && body.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    true
}

fn is_plausible_base64(s: &str) -> bool {
    let cleaned: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.len() < 8 {
        return false;
    }
    if cleaned.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if !cleaned
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'='))
    {
        return false;
    }
    // Padding `=` may only appear at the end (at most 2 chars).
    if let Some(eq_pos) = cleaned.find('=') {
        let tail = &cleaned[eq_pos..];
        if tail.len() > 2 || !tail.bytes().all(|b| b == b'=') {
            return false;
        }
    }
    cleaned.len() % 4 != 1
}

// ---------------------------------------------------------------------------
// 5. `.env` Parser with Duplicate, Malformed & Secret Detection
// ---------------------------------------------------------------------------

/// A single key/value assignment parsed from a `.env` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvEntry {
    pub line_number: usize,
    pub key: String,
    pub value: String,
    pub masked_value: String,
    pub is_secret: bool,
    pub is_duplicate: bool,
    pub exported: bool,
    pub comment: Option<String>,
}

/// A duplicate key warning in a `.env` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvDuplicate {
    pub key: String,
    pub lines: Vec<usize>,
}

/// A malformed line diagnostic in a `.env` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvMalformed {
    pub line_number: usize,
    pub raw: String,
    pub reason: String,
}

/// Structured result of parsing a `.env` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvDocument {
    pub entries: Vec<EnvEntry>,
    pub comments: Vec<(usize, String)>,
    pub duplicates: Vec<EnvDuplicate>,
    pub malformed_lines: Vec<EnvMalformed>,
    pub secret_count: usize,
}

/// Parse a `.env` file, detecting duplicates, malformed lines, comments, and secret keys.
pub fn parse_env_file(text: &str) -> EnvDocument {
    let mut entries: Vec<EnvEntry> = Vec::new();
    let mut comments: Vec<(usize, String)> = Vec::new();
    let mut malformed_lines: Vec<EnvMalformed> = Vec::new();
    let mut key_lines: HashMap<String, Vec<usize>> = HashMap::new();

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line).trim();

        if line.is_empty() {
            continue;
        }
        if let Some(comment_body) = line.strip_prefix('#') {
            comments.push((line_no, comment_body.trim().to_string()));
            continue;
        }

        let (exported, body) = if let Some(rest) = line.strip_prefix("export ") {
            (true, rest.trim_start())
        } else {
            (false, line)
        };

        let Some((raw_key, raw_val)) = body.split_once('=') else {
            malformed_lines.push(EnvMalformed {
                line_number: line_no,
                raw: line.to_string(),
                reason: "Missing '=' assignment".to_string(),
            });
            continue;
        };

        let key = raw_key.trim();
        if key.is_empty() || !is_valid_env_key(key) {
            malformed_lines.push(EnvMalformed {
                line_number: line_no,
                raw: line.to_string(),
                reason: format!("Invalid environment key '{key}'"),
            });
            continue;
        }

        let (value, inline_comment) = match parse_env_value(raw_val.trim()) {
            Ok(parsed) => parsed,
            Err(reason) => {
                malformed_lines.push(EnvMalformed {
                    line_number: line_no,
                    raw: line.to_string(),
                    reason,
                });
                continue;
            }
        };

        let is_secret = is_likely_secret_key(key);
        let masked_value = if is_secret {
            mask_secret_value(&value)
        } else {
            value.clone()
        };

        key_lines.entry(key.to_string()).or_default().push(line_no);
        entries.push(EnvEntry {
            line_number: line_no,
            key: key.to_string(),
            value,
            masked_value,
            is_secret,
            is_duplicate: false,
            exported,
            comment: inline_comment,
        });
    }

    let mut duplicates: Vec<EnvDuplicate> = key_lines
        .into_iter()
        .filter(|(_, lines)| lines.len() > 1)
        .map(|(key, lines)| EnvDuplicate { key, lines })
        .collect();
    duplicates.sort_by_key(|d| d.lines[0]);

    for entry in &mut entries {
        if duplicates.iter().any(|d| d.key == entry.key) {
            entry.is_duplicate = true;
        }
    }

    let secret_count = entries.iter().filter(|e| e.is_secret).count();

    EnvDocument {
        entries,
        comments,
        duplicates,
        malformed_lines,
        secret_count,
    }
}

fn is_valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn parse_env_value(raw: &str) -> Result<(String, Option<String>), String> {
    if raw.is_empty() {
        return Ok((String::new(), None));
    }

    if let Some(after_open) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = after_open.chars().peekable();
        let mut closed = false;
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else if c == '"' {
                closed = true;
                break;
            } else {
                out.push(c);
            }
        }
        if !closed {
            return Err("Unterminated double-quoted value".to_string());
        }
        let rest: String = chars.collect();
        let comment = rest.trim().strip_prefix('#').map(|c| c.trim().to_string());
        return Ok((out, comment));
    }

    if let Some(after_open) = raw.strip_prefix('\'') {
        if let Some(end) = after_open.find('\'') {
            let val = after_open[..end].to_string();
            let rest = after_open[end + 1..].trim();
            let comment = rest.strip_prefix('#').map(|c| c.trim().to_string());
            return Ok((val, comment));
        } else {
            return Err("Unterminated single-quoted value".to_string());
        }
    }

    // Unquoted value: inline `#` preceded by whitespace starts a comment.
    if let Some(pos) = raw.find(" #") {
        let val = raw[..pos].trim_end().to_string();
        let comment = raw[pos + 2..].trim().to_string();
        Ok((val, Some(comment)))
    } else {
        Ok((raw.to_string(), None))
    }
}

/// Heuristic flagging environment keys likely to hold secrets or connection credentials.
pub fn is_likely_secret_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    const PATTERNS: [&str; 11] = [
        "KEY",
        "SECRET",
        "TOKEN",
        "PASS",
        "PWD",
        "AUTH",
        "CREDENTIAL",
        "PRIVATE",
        "URL",
        "DSN",
        "CONN",
    ];
    PATTERNS.iter().any(|pat| upper.contains(pat))
}

/// Mask a secret value for safe display (preserves a short prefix for long values).
pub fn mask_secret_value(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let char_count = value.chars().count();
    if char_count <= 6 {
        "••••••••".to_string()
    } else {
        let prefix: String = value.chars().take(3).collect();
        format!("{prefix}••••••••")
    }
}

// ---------------------------------------------------------------------------
// 6. `.har` HTTP Archive Parser + `curl` Generator
// ---------------------------------------------------------------------------

/// A single HTTP transaction extracted from a `.har` archive.
#[derive(Debug, Clone, PartialEq)]
pub struct HarEntry {
    pub index: usize,
    pub started_datetime: String,
    pub method: String,
    pub url: String,
    pub host: String,
    pub path: String,
    pub status: u16,
    pub status_text: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub time_ms: f64,
    pub request_headers: Vec<(String, String)>,
    pub response_headers: Vec<(String, String)>,
    pub request_body: Option<String>,
    pub response_body: Option<String>,
}

/// Parsed `.har` HTTP Archive summary and entries.
#[derive(Debug, Clone, PartialEq)]
pub struct HarArchive {
    pub version: String,
    pub creator: String,
    pub entries: Vec<HarEntry>,
    pub total_size_bytes: i64,
    pub total_time_ms: f64,
}

/// Parse an HTTP Archive (`.har`) JSON string.
pub fn parse_har(text: &str) -> Result<HarArchive, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid HAR JSON: {e}"))?;
    let log = root
        .get("log")
        .and_then(|v| v.as_object())
        .ok_or_else(|| "HAR document missing top-level 'log' object".to_string())?;

    let version = log
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("1.2")
        .to_string();

    let creator = log.get("creator").map_or_else(
        || "Unknown".to_string(),
        |c| {
            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("Unknown");
            let ver = c.get("version").and_then(|v| v.as_str()).unwrap_or("");
            if ver.is_empty() {
                name.to_string()
            } else {
                format!("{name} {ver}")
            }
        },
    );

    let raw_entries = log
        .get("entries")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "HAR 'log' missing 'entries' array".to_string())?;

    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut total_size_bytes = 0i64;
    let mut total_time_ms = 0.0f64;

    for (idx, item) in raw_entries.iter().enumerate() {
        let req = item.get("request").unwrap_or(&serde_json::Value::Null);
        let res = item.get("response").unwrap_or(&serde_json::Value::Null);

        let started_datetime = item
            .get("startedDateTime")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let method = req
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("GET")
            .to_string();
        let url = req
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let (host, path) = split_url_host_path(&url);

        let status = res.get("status").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
        let status_text = res
            .get("statusText")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let content = res.get("content").unwrap_or(&serde_json::Value::Null);
        let mime_type = content
            .get("mimeType")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let size_bytes = content
            .get("size")
            .and_then(|v| v.as_i64())
            .or_else(|| res.get("bodySize").and_then(|v| v.as_i64()))
            .unwrap_or(0)
            .max(0);
        let time_ms = item
            .get("time")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .max(0.0);

        let request_headers = extract_har_headers(req.get("headers"));
        let response_headers = extract_har_headers(res.get("headers"));

        let request_body = req
            .get("postData")
            .and_then(|pd| pd.get("text"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let response_body = content
            .get("text")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        total_size_bytes += size_bytes;
        total_time_ms += time_ms;

        entries.push(HarEntry {
            index: idx,
            started_datetime,
            method,
            url,
            host,
            path,
            status,
            status_text,
            mime_type,
            size_bytes,
            time_ms,
            request_headers,
            response_headers,
            request_body,
            response_body,
        });
    }

    Ok(HarArchive {
        version,
        creator,
        entries,
        total_size_bytes,
        total_time_ms,
    })
}

fn extract_har_headers(val: Option<&serde_json::Value>) -> Vec<(String, String)> {
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|h| {
            let name = h.get("name")?.as_str()?.to_string();
            let value = h.get("value")?.as_str().unwrap_or("").to_string();
            Some((name, value))
        })
        .collect()
}

fn split_url_host_path(url: &str) -> (String, String) {
    let without_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    if let Some(slash) = without_scheme.find('/') {
        (
            without_scheme[..slash].to_string(),
            without_scheme[slash..].to_string(),
        )
    } else {
        (without_scheme.to_string(), "/".to_string())
    }
}

fn shell_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Convert a [`HarEntry`] into a safe, copy-pasteable `curl` shell command.
pub fn har_entry_to_curl(entry: &HarEntry) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push("curl".to_string());

    let method = entry.method.to_ascii_uppercase();
    if method != "GET" || entry.request_body.is_some() {
        parts.push(format!("-X {method}"));
    }

    parts.push(shell_single_quote(&entry.url));

    for (name, value) in &entry.request_headers {
        // Skip HTTP/2 pseudo-headers (`:method`, `:path`, `:authority`, `:scheme`) and
        // `Content-Length` (curl computes it automatically).
        if name.starts_with(':') || name.eq_ignore_ascii_case("content-length") {
            continue;
        }
        parts.push(format!(
            "-H {}",
            shell_single_quote(&format!("{name}: {value}"))
        ));
    }

    if let Some(body) = &entry.request_body {
        parts.push(format!("--data-raw {}", shell_single_quote(body)));
    }

    parts.join(" \\\n  ")
}

// ---------------------------------------------------------------------------
// 7. `.ipynb` Jupyter Notebook Parser
// ---------------------------------------------------------------------------

/// Type of a Jupyter Notebook cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotebookCellKind {
    Markdown,
    Code,
    Raw,
}

/// Output produced by executing a Jupyter Notebook code cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookOutput {
    Stream {
        name: String,
        text: String,
    },
    Text {
        text: String,
    },
    Image {
        mime_type: String,
        base64_data: String,
    },
    Error {
        ename: String,
        evalue: String,
        traceback: Vec<String>,
    },
}

/// A single cell in a Jupyter Notebook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookCell {
    pub index: usize,
    pub kind: NotebookCellKind,
    pub source: String,
    pub execution_count: Option<i64>,
    pub outputs: Vec<NotebookOutput>,
}

/// Parsed `.ipynb` Jupyter Notebook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookDocument {
    pub nbformat: u64,
    pub nbformat_minor: u64,
    pub kernel_name: String,
    pub kernel_display_name: String,
    pub language: String,
    pub cells: Vec<NotebookCell>,
}

/// Parse a `.ipynb` Jupyter Notebook JSON document.
pub fn parse_ipynb(text: &str) -> Result<NotebookDocument, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid notebook JSON: {e}"))?;
    let nbformat = root.get("nbformat").and_then(|v| v.as_u64()).unwrap_or(4);
    let nbformat_minor = root
        .get("nbformat_minor")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    let meta = root.get("metadata").unwrap_or(&serde_json::Value::Null);
    let kernelspec = meta.get("kernelspec").unwrap_or(&serde_json::Value::Null);
    let lang_info = meta
        .get("language_info")
        .unwrap_or(&serde_json::Value::Null);

    let kernel_name = kernelspec
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let kernel_display_name = kernelspec
        .get("display_name")
        .and_then(|v| v.as_str())
        .unwrap_or(&kernel_name)
        .to_string();
    let language = lang_info
        .get("name")
        .and_then(|v| v.as_str())
        .or_else(|| kernelspec.get("language").and_then(|v| v.as_str()))
        .unwrap_or("python")
        .to_string();

    let raw_cells = root
        .get("cells")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Notebook JSON missing 'cells' array".to_string())?;

    let mut cells = Vec::with_capacity(raw_cells.len());
    for (idx, cell) in raw_cells.iter().enumerate() {
        let kind = match cell
            .get("cell_type")
            .and_then(|v| v.as_str())
            .unwrap_or("raw")
        {
            "markdown" => NotebookCellKind::Markdown,
            "code" => NotebookCellKind::Code,
            _ => NotebookCellKind::Raw,
        };
        let source = join_nb_multiline(cell.get("source"));
        let execution_count = cell.get("execution_count").and_then(|v| v.as_i64());

        let mut outputs = Vec::new();
        if let Some(raw_outputs) = cell.get("outputs").and_then(|v| v.as_array()) {
            for out in raw_outputs {
                let out_type = out
                    .get("output_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match out_type {
                    "stream" => {
                        let name = out
                            .get("name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("stdout")
                            .to_string();
                        let text = join_nb_multiline(out.get("text"));
                        outputs.push(NotebookOutput::Stream { name, text });
                    }
                    "error" => {
                        let ename = out
                            .get("ename")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Error")
                            .to_string();
                        let evalue = out
                            .get("evalue")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let traceback = out
                            .get("traceback")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|s| s.as_str().map(ToOwned::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default();
                        outputs.push(NotebookOutput::Error {
                            ename,
                            evalue,
                            traceback,
                        });
                    }
                    "execute_result" | "display_data" => {
                        if let Some(data) = out.get("data").and_then(|v| v.as_object()) {
                            let mut pushed_image = false;
                            for mime in ["image/png", "image/jpeg", "image/svg+xml"] {
                                if let Some(img_val) = data.get(mime) {
                                    let b64 = join_nb_multiline(Some(img_val));
                                    outputs.push(NotebookOutput::Image {
                                        mime_type: mime.to_string(),
                                        base64_data: b64,
                                    });
                                    pushed_image = true;
                                    break;
                                }
                            }
                            if !pushed_image {
                                if let Some(plain) = data.get("text/plain") {
                                    outputs.push(NotebookOutput::Text {
                                        text: join_nb_multiline(Some(plain)),
                                    });
                                } else if let Some(html) = data.get("text/html") {
                                    outputs.push(NotebookOutput::Text {
                                        text: join_nb_multiline(Some(html)),
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        cells.push(NotebookCell {
            index: idx,
            kind,
            source,
            execution_count,
            outputs,
        });
    }

    Ok(NotebookDocument {
        nbformat,
        nbformat_minor,
        kernel_name,
        kernel_display_name,
        language,
        cells,
    })
}

fn join_nb_multiline(val: Option<&serde_json::Value>) -> String {
    match val {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_decodes_hashes_and_converts_timestamps() {
        let encoded = base64_encode(b"FilePad rocks!");
        assert_eq!(encoded, "RmlsZVBhZCByb2NrcyE=");
        assert_eq!(base64_decode(&encoded).unwrap(), b"FilePad rocks!");
        // Unpadded URL-safe Base64
        assert_eq!(base64_decode("aGVsbG8td29ybGQ").unwrap(), b"hello-world");

        assert_eq!(url_encode("a b+c/d?e=1"), "a%20b%2Bc%2Fd%3Fe%3D1");
        assert_eq!(url_decode("a%20b%2Bc%2Fd%3Fe%3D1").unwrap(), "a b+c/d?e=1");

        // SHA-256 of "abc" (NIST standard vector)
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // Epoch <-> ISO-8601 UTC roundtrip including leap day.
        assert_eq!(epoch_to_iso8601_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(epoch_to_iso8601_utc(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(
            iso8601_utc_to_epoch("2024-02-29T00:00:00Z").unwrap(),
            1_709_164_800
        );
        assert_eq!(
            iso8601_utc_to_epoch("2024-02-29T05:30:00+05:30").unwrap(),
            1_709_164_800
        );
    }

    #[test]
    fn decodes_jwt_offline_with_live_and_expired_status() {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD
            .encode(r#"{"sub":"user-42","iss":"filepad","iat":1700000000,"exp":1700003600}"#);
        let token = format!("Bearer {header}.{payload}.sig_placeholder");

        let valid = decode_jwt_at(&token, 1_700_000_600).unwrap();
        assert_eq!(valid.algorithm.as_deref(), Some("HS256"));
        assert_eq!(valid.subject.as_deref(), Some("user-42"));
        assert_eq!(valid.issuer.as_deref(), Some("filepad"));
        assert!(matches!(
            valid.expiry_status,
            JwtExpiryStatus::Valid {
                remaining_secs: 3000,
                ..
            }
        ));

        let expired = decode_jwt_at(&token, 1_700_005_000).unwrap();
        assert!(matches!(
            expired.expiry_status,
            JwtExpiryStatus::Expired { ago_secs: 1400, .. }
        ));
    }

    #[test]
    fn smart_detects_jwt_uuid_epoch_url_base64_and_hex() {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","typ":"JWT"}"#);
        let payload = URL_SAFE_NO_PAD.encode(r#"{"sub":"abc"}"#);
        let jwt = format!("{header}.{payload}.signature");
        let jwt_hits = detect_dev_payload(&jwt);
        assert_eq!(jwt_hits[0].kind, DetectedPayloadKind::Jwt);

        let uuid_hits = detect_dev_payload("550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(uuid_hits[0].kind, DetectedPayloadKind::Uuid);
        assert!(uuid_hits[0].summary.contains("v4"));

        let ts_hits = detect_dev_payload("1709164800");
        assert_eq!(ts_hits[0].kind, DetectedPayloadKind::UnixTimestamp);
        assert_eq!(ts_hits[0].decoded_preview, "2024-02-29T00:00:00Z");

        let ts_ms_hits = detect_dev_payload("1709164800000");
        assert_eq!(ts_ms_hits[0].kind, DetectedPayloadKind::UnixTimestamp);
        assert_eq!(ts_ms_hits[0].decoded_preview, "2024-02-29T00:00:00Z");

        let url_hits = detect_dev_payload("hello%20world%21");
        assert_eq!(url_hits[0].kind, DetectedPayloadKind::UrlEncoded);
        assert_eq!(url_hits[0].decoded_preview, "hello world!");

        let b64_hits = detect_dev_payload("SGVsbG8sIEZpbGVQYWQh");
        assert!(b64_hits.iter().any(
            |h| h.kind == DetectedPayloadKind::Base64 && h.decoded_preview == "Hello, FilePad!"
        ));

        let hex_hits = detect_dev_payload(
            "0xba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        assert_eq!(hex_hits[0].kind, DetectedPayloadKind::Hex);
        assert!(hex_hits[0].summary.contains("SHA-256"));
    }

    /// Build a minimal valid self-signed DER X.509 v3 certificate programmatically (ASN.1 DER)
    /// with Subject `CN=example.com`, SAN `DNS:example.com`, and validity 2024-01-01..2030-01-01.
    fn build_minimal_test_der_cert() -> Vec<u8> {
        fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
            let mut out = vec![tag];
            let len = content.len();
            if len < 128 {
                out.push(len as u8);
            } else if len < 256 {
                out.push(0x81);
                out.push(len as u8);
            } else {
                out.push(0x82);
                out.push((len >> 8) as u8);
                out.push((len & 0xFF) as u8);
            }
            out.extend_from_slice(content);
            out
        }
        fn der_seq(parts: &[Vec<u8>]) -> Vec<u8> {
            let mut body = Vec::new();
            for p in parts {
                body.extend_from_slice(p);
            }
            der_tlv(0x30, &body)
        }

        // Version [0] EXPLICIT INTEGER 2 (v3)
        let version = der_tlv(0xA0, &der_tlv(0x02, &[0x02]));
        // Serial INTEGER 0x010203
        let serial = der_tlv(0x02, &[0x01, 0x02, 0x03]);
        // AlgorithmIdentifier: Ed25519 (OID 1.3.101.112 -> 2B 65 70)
        let ed25519_alg = der_seq(&[der_tlv(0x06, &[0x2B, 0x65, 0x70])]);
        // Name: CN=example.com (OID 2.5.4.3 -> 55 04 03)
        let cn_atv = der_seq(&[
            der_tlv(0x06, &[0x55, 0x04, 0x03]),
            der_tlv(0x0C, b"example.com"),
        ]);
        let rdn = der_tlv(0x31, &cn_atv);
        let name = der_seq(&[rdn]);
        // Validity: UTCTime 240101000000Z .. 300101000000Z
        let validity = der_seq(&[
            der_tlv(0x17, b"240101000000Z"),
            der_tlv(0x17, b"300101000000Z"),
        ]);
        // SubjectPublicKeyInfo: Ed25519 + 32-byte BIT STRING (leading 0x00 unused bits)
        let mut pk_bits = vec![0x00u8];
        pk_bits.extend_from_slice(&[0xABu8; 32]);
        let spki = der_seq(&[ed25519_alg.clone(), der_tlv(0x03, &pk_bits)]);
        // Extensions [3] EXPLICIT SEQUENCE OF Extension: SAN (OID 2.5.29.17 -> 55 1D 11)
        let san_val = der_seq(&[der_tlv(0x82, b"example.com")]);
        let san_ext = der_seq(&[der_tlv(0x06, &[0x55, 0x1D, 0x11]), der_tlv(0x04, &san_val)]);
        let extensions = der_tlv(0xA3, &der_seq(&[san_ext]));

        let tbs = der_seq(&[
            version,
            serial,
            ed25519_alg.clone(),
            name.clone(),
            validity,
            name,
            spki,
            extensions,
        ]);
        // Signature BIT STRING (64 zero bytes)
        let mut sig_bits = vec![0x00u8];
        sig_bits.extend_from_slice(&[0xCDu8; 64]);
        der_seq(&[tbs, ed25519_alg, der_tlv(0x03, &sig_bits)])
    }

    #[test]
    fn inspects_x509_der_and_pem_certificates() {
        let der = build_minimal_test_der_cert();
        // Evaluate on 2026-01-01 (valid) and 2031-01-01 (expired).
        let ts_2026 = iso8601_utc_to_epoch("2026-01-01T00:00:00Z").unwrap();
        let info = inspect_x509_pem_or_der_at(&der, ts_2026).unwrap();
        assert_eq!(info.version, 3);
        assert!(info.subject.contains("example.com"));
        assert_eq!(info.serial_hex, "01:02:03");
        assert_eq!(info.not_before, "2024-01-01T00:00:00Z");
        assert_eq!(info.not_after, "2030-01-01T00:00:00Z");
        assert!(!info.is_expired);
        assert!(info.days_remaining > 1400);
        assert_eq!(info.sans, vec!["DNS:example.com"]);
        assert_eq!(info.public_key_algorithm, "Ed25519");
        assert_eq!(info.sha256_fingerprint.len(), 95); // 32 bytes * 2 hex + 31 colons

        // PEM wrapper roundtrip + smart detect.
        let pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            base64_encode(&der)
        );
        let ts_2031 = iso8601_utc_to_epoch("2031-01-01T00:00:00Z").unwrap();
        let pem_info = inspect_x509_pem_or_der_at(pem.as_bytes(), ts_2031).unwrap();
        assert!(pem_info.is_expired);
        assert_eq!(pem_info.sha256_fingerprint, info.sha256_fingerprint);

        let detected = detect_dev_payload(&pem);
        assert_eq!(detected[0].kind, DetectedPayloadKind::PemCertificate);
    }

    #[test]
    fn parses_env_file_with_secrets_duplicates_and_malformed_lines() {
        let env_text = "\
# App config
APP_NAME=FilePad
export API_KEY=\"sk_live_123456789\" # production key
DATABASE_URL='postgres://user:pass@localhost/db'
APP_NAME=FilePadOverride
BROKEN_LINE_WITHOUT_EQUALS
UNTERMINATED=\"oops
";
        let doc = parse_env_file(env_text);
        assert_eq!(doc.comments.len(), 1);
        assert_eq!(doc.entries.len(), 4);
        assert_eq!(doc.secret_count, 2);
        assert_eq!(doc.duplicates.len(), 1);
        assert_eq!(doc.duplicates[0].key, "APP_NAME");
        assert_eq!(doc.duplicates[0].lines, vec![2, 5]);
        assert_eq!(doc.malformed_lines.len(), 2);

        let api_key = doc.entries.iter().find(|e| e.key == "API_KEY").unwrap();
        assert!(api_key.is_secret);
        assert!(api_key.exported);
        assert_eq!(api_key.value, "sk_live_123456789");
        assert_eq!(api_key.masked_value, "sk_••••••••");
        assert_eq!(api_key.comment.as_deref(), Some("production key"));
    }

    #[test]
    fn parses_har_and_generates_curl() {
        let har = r#"{
  "log": {
    "version": "1.2",
    "creator": { "name": "Chrome", "version": "130" },
    "entries": [
      {
        "startedDateTime": "2026-01-01T00:00:00Z",
        "time": 42.5,
        "request": {
          "method": "POST",
          "url": "https://api.example.com/v1/items?a=1",
          "headers": [
            { "name": ":method", "value": "POST" },
            { "name": "Content-Type", "value": "application/json" },
            { "name": "Authorization", "value": "Bearer tok" }
          ],
          "postData": { "text": "{\"name\":\"it's\"}" }
        },
        "response": {
          "status": 201,
          "statusText": "Created",
          "headers": [{ "name": "Content-Type", "value": "application/json" }],
          "content": { "size": 25, "mimeType": "application/json", "text": "{\"id\":1}" }
        }
      }
    ]
  }
}"#;
        let parsed = parse_har(har).unwrap();
        assert_eq!(parsed.creator, "Chrome 130");
        assert_eq!(parsed.entries.len(), 1);
        let e = &parsed.entries[0];
        assert_eq!(e.method, "POST");
        assert_eq!(e.host, "api.example.com");
        assert_eq!(e.path, "/v1/items?a=1");
        assert_eq!(e.status, 201);
        assert_eq!(e.size_bytes, 25);

        let curl = har_entry_to_curl(e);
        assert!(curl.contains("curl"));
        assert!(curl.contains("-X POST"));
        assert!(!curl.contains(":method"));
        assert!(curl.contains("Content-Type: application/json"));
        assert!(curl.contains("--data-raw"));
        assert!(curl.contains("'\\''"));
    }

    #[test]
    fn parses_jupyter_notebook_cells_and_outputs() {
        let ipynb = r##"{
  "nbformat": 4,
  "nbformat_minor": 5,
  "metadata": {
    "kernelspec": { "name": "python3", "display_name": "Python 3" },
    "language_info": { "name": "python" }
  },
  "cells": [
    {
      "cell_type": "markdown",
      "source": ["# Title\n", "Hello notebook"]
    },
    {
      "cell_type": "code",
      "execution_count": 3,
      "source": ["print(1 + 1)\n"],
      "outputs": [
        { "output_type": "stream", "name": "stdout", "text": ["2\n"] },
        { "output_type": "display_data", "data": { "image/png": "iVBORw0KGgo=" } },
        { "output_type": "error", "ename": "ValueError", "evalue": "bad", "traceback": ["line 1"] }
      ]
    }
  ]
}"##;
        let nb = parse_ipynb(ipynb).unwrap();
        assert_eq!(nb.nbformat, 4);
        assert_eq!(nb.language, "python");
        assert_eq!(nb.kernel_display_name, "Python 3");
        assert_eq!(nb.cells.len(), 2);
        assert_eq!(nb.cells[0].kind, NotebookCellKind::Markdown);
        assert_eq!(nb.cells[0].source, "# Title\nHello notebook");
        assert_eq!(nb.cells[1].kind, NotebookCellKind::Code);
        assert_eq!(nb.cells[1].execution_count, Some(3));
        assert_eq!(nb.cells[1].outputs.len(), 3);
        assert!(matches!(
            &nb.cells[1].outputs[0],
            NotebookOutput::Stream { name, text } if name == "stdout" && text == "2\n"
        ));
        assert!(matches!(
            &nb.cells[1].outputs[1],
            NotebookOutput::Image { mime_type, .. } if mime_type == "image/png"
        ));
        assert!(matches!(
            &nb.cells[1].outputs[2],
            NotebookOutput::Error { ename, evalue, .. } if ename == "ValueError" && evalue == "bad"
        ));
    }

    #[test]
    fn handles_jwt_not_yet_valid_and_invalid_inputs() {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256"}"#);
        let payload = URL_SAFE_NO_PAD.encode(r#"{"nbf":2000000000,"exp":2000003600}"#);
        let token = format!("{header}.{payload}.sig");
        let res = decode_jwt_at(&token, 1_999_999_000).unwrap();
        assert!(matches!(
            res.expiry_status,
            JwtExpiryStatus::NotYetValid {
                starts_in_secs: 1000,
                ..
            }
        ));

        assert!(decode_jwt("not.a.valid.jwt.token").is_err());
        assert!(decode_jwt("onlyonepart").is_err());
    }

    #[test]
    fn inspects_x509_pem_chain_with_multiple_certificates() {
        let der = build_minimal_test_der_cert();
        let pem_one = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            base64_encode(&der)
        );
        let chain = format!("{pem_one}{pem_one}");
        let certs = inspect_x509_chain(chain.as_bytes()).unwrap();
        assert_eq!(certs.len(), 2);
        assert_eq!(certs[0].sha256_fingerprint, certs[1].sha256_fingerprint);
    }
}
