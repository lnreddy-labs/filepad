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
}
