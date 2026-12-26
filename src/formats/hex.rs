/// Default number of bytes displayed per hex row.
pub const DEFAULT_BYTES_PER_ROW: usize = 16;

/// Default number of rows rendered per hex page (1024 bytes/page).
pub const DEFAULT_ROWS_PER_PAGE: usize = 64;

/// A single row of a Hex + ASCII dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    pub offset: usize,
    pub hex_bytes: Vec<String>,
    pub raw_bytes: Vec<u8>,
    pub ascii: String,
}

/// Paginated slice of a Hex + ASCII dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexPage {
    pub page: usize,
    pub total_pages: usize,
    pub total_bytes: usize,
    pub bytes_per_row: usize,
    pub rows_per_page: usize,
    pub start_offset: usize,
    pub rows: Vec<HexRow>,
}

/// Build a paginated Hex + ASCII view over `bytes`.
/// Safe for empty inputs and out-of-range page numbers (clamps to last valid page).
pub fn format_hex_page(
    bytes: &[u8],
    page: usize,
    bytes_per_row: usize,
    rows_per_page: usize,
) -> HexPage {
    let bpr = bytes_per_row.max(1);
    let rpp = rows_per_page.max(1);
    let page_size = bpr.saturating_mul(rpp).max(1);
    let total_bytes = bytes.len();

    if total_bytes == 0 {
        return HexPage {
            page: 0,
            total_pages: 1,
            total_bytes: 0,
            bytes_per_row: bpr,
            rows_per_page: rpp,
            start_offset: 0,
            rows: Vec::new(),
        };
    }

    let total_pages = total_bytes.div_ceil(page_size);
    let clamped_page = page.min(total_pages - 1);
    let start_offset = clamped_page * page_size;
    let end_offset = (start_offset + page_size).min(total_bytes);

    let mut rows = Vec::with_capacity((end_offset - start_offset).div_ceil(bpr));
    let mut offset = start_offset;
    while offset < end_offset {
        let row_end = (offset + bpr).min(end_offset);
        let chunk = &bytes[offset..row_end];
        let hex_bytes = chunk.iter().map(|b| format!("{b:02X}")).collect();
        let ascii: String = chunk
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    b as char
                } else {
                    '.'
                }
            })
            .collect();
        rows.push(HexRow {
            offset,
            hex_bytes,
            raw_bytes: chunk.to_vec(),
            ascii,
        });
        offset = row_end;
    }

    HexPage {
        page: clamped_page,
        total_pages,
        total_bytes,
        bytes_per_row: bpr,
        rows_per_page: rpp,
        start_offset,
        rows,
    }
}

/// Format up to `max_bytes` of `bytes` as a printable multi-line Hex + ASCII dump string.
pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let page = format_hex_page(slice, 0, DEFAULT_BYTES_PER_ROW, slice.len().div_ceil(DEFAULT_BYTES_PER_ROW).max(1));
    let mut out = String::new();
    for row in &page.rows {
        out.push_str(&format!("{:08X}  ", row.offset));
        for idx in 0..DEFAULT_BYTES_PER_ROW {
            if let Some(hex) = row.hex_bytes.get(idx) {
                out.push_str(hex);
                out.push(' ');
            } else {
                out.push_str("   ");
            }
            if idx == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.push_str(&row.ascii);
        out.push_str("|\n");
    }
    out
}

/// Interpreted values for a byte offset in a binary buffer.
#[derive(Debug, Clone, Default)]
pub struct ByteInspection {
    pub offset: usize,
    pub u8_val: u8,
    pub i8_val: i8,
    pub u16_le: Option<u16>,
    pub u16_be: Option<u16>,
    pub u32_le: Option<u32>,
    pub u32_be: Option<u32>,
    pub f32_le: Option<f32>,
    pub ascii_char: char,
}

/// Inspect integer/float/ASCII interpretations starting at `offset`.
/// Returns `None` if `offset` is out of bounds.
pub fn inspect_bytes_at(bytes: &[u8], offset: usize) -> Option<ByteInspection> {
    let &u8_val = bytes.get(offset)?;
    let ascii_char = if (0x20..=0x7E).contains(&u8_val) {
        u8_val as char
    } else {
        '.'
    };

    let (u16_le, u16_be) = if let Some(chunk) = bytes.get(offset..offset + 2) {
        let arr: [u8; 2] = [chunk[0], chunk[1]];
        (Some(u16::from_le_bytes(arr)), Some(u16::from_be_bytes(arr)))
    } else {
        (None, None)
    };

    let (u32_le, u32_be, f32_le) = if let Some(chunk) = bytes.get(offset..offset + 4) {
        let arr: [u8; 4] = [chunk[0], chunk[1], chunk[2], chunk[3]];
        (
            Some(u32::from_le_bytes(arr)),
            Some(u32::from_be_bytes(arr)),
            Some(f32::from_le_bytes(arr)),
        )
    } else {
        (None, None, None)
    };

    Some(ByteInspection {
        offset,
        u8_val,
        i8_val: u8_val as i8,
        u16_le,
        u16_be,
        u32_le,
        u32_be,
        f32_le,
        ascii_char,
    })
}

/// Search `bytes` for either a space-separated hex byte sequence (e.g. `"DE AD BE EF"`)
/// or an ASCII/UTF-8 substring. Returns the byte offset of the first match.
pub fn find_hex_or_ascii(bytes: &[u8], query: &str) -> Option<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() || bytes.is_empty() {
        return None;
    }

    let needle = parse_hex_pattern(trimmed).unwrap_or_else(|| query.as_bytes().to_vec());
    if needle.is_empty() || needle.len() > bytes.len() {
        return None;
    }

    bytes
        .windows(needle.len())
        .position(|window| window == needle.as_slice())
}

fn parse_hex_pattern(trimmed: &str) -> Option<Vec<u8>> {
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for part in parts {
        let hex = part
            .strip_prefix("0x")
            .or_else(|| part.strip_prefix("0X"))
            .unwrap_or(part);
        if hex.len() != 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        out.push(u8::from_str_radix(hex, 16).ok()?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginates_and_clamps_page_index() {
        let data: Vec<u8> = (0u8..=255).collect();
        let p0 = format_hex_page(&data, 0, 16, 4);
        assert_eq!(p0.total_pages, 4);
        assert_eq!(p0.rows.len(), 4);
        assert_eq!(p0.rows[0].offset, 0);
        assert_eq!(p0.rows[0].hex_bytes[0], "00");

        let clamped = format_hex_page(&data, 99, 16, 4);
        assert_eq!(clamped.page, 3);
        assert_eq!(clamped.start_offset, 192);
    }

    #[test]
    fn handles_empty_bytes() {
        let page = format_hex_page(&[], 5, 16, 64);
        assert_eq!(page.page, 0);
        assert_eq!(page.total_pages, 1);
        assert!(page.rows.is_empty());
    }

    #[test]
    fn formats_ascii_dump_safely() {
        let dump = format_hex_dump(b"Hi\x00\xFF!", 64);
        assert!(dump.contains("00000000"));
        assert!(dump.contains("48 69 00 FF 21"));
        assert!(dump.contains("|Hi..!|"));
    }

    #[test]
    fn inspects_bytes_and_finds_hex_or_ascii() {
        let data = [0x01u8, 0x02, 0xDE, 0xAD, 0xBE, 0xEF, b'H', b'i'];
        let info = inspect_bytes_at(&data, 2).unwrap();
        assert_eq!(info.offset, 2);
        assert_eq!(info.u8_val, 0xDE);
        assert_eq!(info.u16_be, Some(0xDEAD));
        assert_eq!(info.u16_le, Some(0xADDE));
        assert_eq!(info.u32_be, Some(0xDEADBEEF));
        assert_eq!(info.u32_le, Some(0xEFBEADDE));
        assert!(info.f32_le.is_some());
        assert_eq!(info.ascii_char, '.');

        let tail = inspect_bytes_at(&data, 7).unwrap();
        assert_eq!(tail.u16_le, None);
        assert_eq!(tail.u32_le, None);
        assert_eq!(tail.ascii_char, 'i');
        assert!(inspect_bytes_at(&data, 8).is_none());

        assert_eq!(find_hex_or_ascii(&data, "DE AD BE EF"), Some(2));
        assert_eq!(find_hex_or_ascii(&data, "Hi"), Some(6));
        assert_eq!(find_hex_or_ascii(&data, "FF FF"), None);
    }
}
