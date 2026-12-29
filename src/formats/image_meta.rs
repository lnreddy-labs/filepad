use std::fs::File;
use std::io::Read;
use std::path::Path;

const MAX_HEADER_BYTES: u64 = 128 * 1024;
const MAX_PNG_TEXT_ENTRIES: usize = 32;

/// Lightweight metadata extracted directly from image file headers without external crates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImageMetadata {
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub bit_depth: Option<u8>,
    pub color_type: Option<String>,
    pub orientation: Option<u16>,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub date_taken: Option<String>,
    pub text_entries: Vec<(String, String)>,
}

/// Parse image dimensions `(width, height)` directly from common headers
/// (PNG, GIF, BMP, JPEG, WebP VP8/VP8L/VP8X, ICO/CUR) without external image crates.
pub fn read_image_dimensions(path: &Path) -> Option<(u32, u32)> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_HEADER_BYTES).read_to_end(&mut buf).ok()?;
    read_image_dimensions_from_bytes(&buf)
}

/// Parse image dimensions `(width, height)` from an in-memory byte slice
/// (for images opened from archives or memory buffers without a disk path).
pub fn read_image_dimensions_from_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    parse_image_dimensions(bytes)
}

/// Read lightweight image metadata (format, dimensions, color/bit info, PNG text chunks,
/// JPEG EXIF orientation/camera/date tags) from a file on disk.
pub fn read_image_metadata(path: &Path) -> Option<ImageMetadata> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_HEADER_BYTES).read_to_end(&mut buf).ok()?;
    read_image_metadata_from_bytes(&buf)
}

/// Extract lightweight image metadata from an in-memory byte slice.
pub fn read_image_metadata_from_bytes(bytes: &[u8]) -> Option<ImageMetadata> {
    if let Some(meta) = parse_png_metadata(bytes) {
        return Some(meta);
    }
    if let Some(meta) = parse_webp_metadata(bytes) {
        return Some(meta);
    }
    if let Some(meta) = parse_gif_metadata(bytes) {
        return Some(meta);
    }
    if let Some(meta) = parse_bmp_metadata(bytes) {
        return Some(meta);
    }
    if let Some(meta) = parse_jpeg_metadata(bytes) {
        return Some(meta);
    }
    if let Some(meta) = parse_ico_metadata(bytes) {
        return Some(meta);
    }
    None
}

fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + length(4) + "IHDR"(4) + width(4 BE) + height(4 BE).
    if bytes.len() >= 24
        && bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        && &bytes[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        return Some((w, h));
    }

    // WebP: "RIFF" + size(4) + "WEBP" + VP8/VP8L/VP8X chunk.
    if let Some((w, h, _)) = parse_webp_header(bytes) {
        return Some((w, h));
    }

    // GIF: "GIF87a" / "GIF89a" + width(2 LE) + height(2 LE).
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
        return Some((w, h));
    }

    // BMP: "BM" + header; DIB width/height at offset 18/22 (signed i32 LE).
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
        return Some((w, h));
    }

    // JPEG: SOI (FF D8) followed by marker segments; SOF0/SOF1/SOF2 store size.
    if let Some((w, h, _, _)) = parse_jpeg_sof(bytes) {
        return Some((w, h));
    }

    // ICO / CUR: reserved(2 == 0) + type(2 == 1|2) + count(2 >= 1) + 16-byte directory entries.
    if let Some((_, w, h, _)) = parse_ico_header(bytes) {
        return Some((w, h));
    }

    None
}

fn parse_webp_header(bytes: &[u8]) -> Option<(u32, u32, &'static str)> {
    if bytes.len() < 20 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let data_start = pos + 8;

        match fourcc {
            b"VP8X" => {
                if data_start + 10 <= bytes.len() {
                    let d = &bytes[data_start..data_start + 10];
                    let w = (d[4] as u32 | ((d[5] as u32) << 8) | ((d[6] as u32) << 16)) + 1;
                    let h = (d[7] as u32 | ((d[8] as u32) << 8) | ((d[9] as u32) << 16)) + 1;
                    let color = if (d[0] & 0x10) != 0 {
                        "VP8X Extended (RGBA)"
                    } else {
                        "VP8X Extended (RGB)"
                    };
                    return Some((w, h, color));
                }
                return None;
            }
            b"VP8L" => {
                if data_start + 5 <= bytes.len() && bytes[data_start] == 0x2F {
                    let bits = u32::from_le_bytes([
                        bytes[data_start + 1],
                        bytes[data_start + 2],
                        bytes[data_start + 3],
                        bytes[data_start + 4],
                    ]);
                    let w = (bits & 0x3FFF) + 1;
                    let h = ((bits >> 14) & 0x3FFF) + 1;
                    let color = if ((bits >> 28) & 1) != 0 {
                        "VP8L Lossless (RGBA)"
                    } else {
                        "VP8L Lossless (RGB)"
                    };
                    return Some((w, h, color));
                }
                return None;
            }
            b"VP8 " => {
                if data_start + 10 <= bytes.len()
                    && bytes[data_start + 3] == 0x9D
                    && bytes[data_start + 4] == 0x01
                    && bytes[data_start + 5] == 0x2A
                {
                    let raw_w = u16::from_le_bytes([bytes[data_start + 6], bytes[data_start + 7]]);
                    let raw_h = u16::from_le_bytes([bytes[data_start + 8], bytes[data_start + 9]]);
                    let w = (raw_w & 0x3FFF) as u32;
                    let h = (raw_h & 0x3FFF) as u32;
                    return Some((w, h, "VP8 Lossy (YCbCr)"));
                }
                return None;
            }
            _ => {}
        }

        // RIFF chunks are padded to even byte lengths.
        let padded = chunk_size.saturating_add(chunk_size & 1);
        let next = data_start.saturating_add(padded);
        if next <= pos {
            break;
        }
        pos = next;
    }

    None
}

fn parse_ico_header(bytes: &[u8]) -> Option<(&'static str, u32, u32, Option<u8>)> {
    if bytes.len() < 22 || bytes[0] != 0 || bytes[1] != 0 {
        return None;
    }
    let img_type = u16::from_le_bytes([bytes[2], bytes[3]]);
    let format = match img_type {
        1 => "ICO",
        2 => "CUR",
        _ => return None,
    };
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if count == 0 {
        return None;
    }

    let mut best: Option<(u32, u32, u16)> = None;
    let max_entries = count.min((bytes.len() - 6) / 16);
    for idx in 0..max_entries {
        let base = 6 + idx * 16;
        let mut w = if bytes[base] == 0 {
            256u32
        } else {
            bytes[base] as u32
        };
        let mut h = if bytes[base + 1] == 0 {
            256u32
        } else {
            bytes[base + 1] as u32
        };
        let bpp = if img_type == 1 {
            u16::from_le_bytes([bytes[base + 6], bytes[base + 7]])
        } else {
            0
        };
        let img_offset = u32::from_le_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        // If entry embeds a PNG and it falls inside our buffer, prefer exact IHDR dimensions.
        if bytes[base] == 0
            && bytes[base + 1] == 0
            && img_offset.saturating_add(24) <= bytes.len()
            && bytes[img_offset..].starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
            && &bytes[img_offset + 12..img_offset + 16] == b"IHDR"
        {
            w = u32::from_be_bytes([
                bytes[img_offset + 16],
                bytes[img_offset + 17],
                bytes[img_offset + 18],
                bytes[img_offset + 19],
            ]);
            h = u32::from_be_bytes([
                bytes[img_offset + 20],
                bytes[img_offset + 21],
                bytes[img_offset + 22],
                bytes[img_offset + 23],
            ]);
        }

        let area = w.saturating_mul(h);
        let replace = match best {
            None => true,
            Some((bw, bh, bbpp)) => {
                let barea = bw.saturating_mul(bh);
                area > barea || (area == barea && bpp > bbpp)
            }
        };
        if replace {
            best = Some((w, h, bpp));
        }
    }

    let (w, h, bpp) = best?;
    let bit_depth = if bpp > 0 && bpp <= u8::MAX as u16 {
        Some(bpp as u8)
    } else {
        None
    };
    Some((format, w, h, bit_depth))
}

fn parse_png_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    if bytes.len() < 26
        || !bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
        || &bytes[12..16] != b"IHDR"
    {
        return None;
    }

    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let bit_depth = Some(bytes[24]);
    let color_type = Some(
        match bytes[25] {
            0 => "Grayscale",
            2 => "RGB",
            3 => "Indexed",
            4 => "Grayscale+Alpha",
            6 => "RGBA",
            _ => "Unknown",
        }
        .to_string(),
    );

    let mut text_entries = Vec::new();
    let mut pos = 8usize;
    while pos + 12 <= bytes.len() && text_entries.len() < MAX_PNG_TEXT_ENTRIES {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            break;
        };
        if data_end > bytes.len() {
            break;
        }
        let data = &bytes[data_start..data_end];

        if chunk_type == b"tEXt" {
            if let Some(nul) = data.iter().position(|&b| b == 0) {
                let key = String::from_utf8_lossy(&data[..nul]).into_owned();
                let val = String::from_utf8_lossy(&data[nul + 1..]).into_owned();
                if !key.is_empty() {
                    text_entries.push((key, val));
                }
            }
        } else if chunk_type == b"iTXt" {
            // keyword\0 compression_flag(1) compression_method(1) lang\0 translated_keyword\0 text
            if let Some(k_nul) = data.iter().position(|&b| b == 0)
                && k_nul + 3 <= data.len()
            {
                let key = String::from_utf8_lossy(&data[..k_nul]).into_owned();
                let comp_flag = data[k_nul + 1];
                if comp_flag == 0 {
                    let rest = &data[k_nul + 3..];
                    if let Some(lang_nul) = rest.iter().position(|&b| b == 0) {
                        let after_lang = &rest[lang_nul + 1..];
                        if let Some(trans_nul) = after_lang.iter().position(|&b| b == 0) {
                            let val =
                                String::from_utf8_lossy(&after_lang[trans_nul + 1..]).into_owned();
                            if !key.is_empty() {
                                text_entries.push((key, val));
                            }
                        }
                    }
                }
            }
        } else if chunk_type == b"IEND" {
            break;
        }

        // Advance past data + 4-byte CRC.
        let Some(next) = data_end.checked_add(4) else {
            break;
        };
        pos = next;
    }

    Some(ImageMetadata {
        format: "PNG".to_string(),
        width,
        height,
        bit_depth,
        color_type,
        text_entries,
        ..Default::default()
    })
}

fn parse_webp_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    let (width, height, color) = parse_webp_header(bytes)?;
    Some(ImageMetadata {
        format: "WebP".to_string(),
        width,
        height,
        bit_depth: Some(8),
        color_type: Some(color.to_string()),
        ..Default::default()
    })
}

fn parse_gif_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    if bytes.len() < 11 || !(bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return None;
    }
    let width = u16::from_le_bytes([bytes[6], bytes[7]]) as u32;
    let height = u16::from_le_bytes([bytes[8], bytes[9]]) as u32;
    let packed = bytes[10];
    let color_res = ((packed >> 4) & 0x07) + 1;
    Some(ImageMetadata {
        format: String::from_utf8_lossy(&bytes[..6]).into_owned(),
        width,
        height,
        bit_depth: Some(color_res),
        color_type: Some("Indexed".to_string()),
        ..Default::default()
    })
}

fn parse_bmp_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    if bytes.len() < 26 || !bytes.starts_with(b"BM") {
        return None;
    }
    let width = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs();
    let height = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs();
    let bit_depth = if bytes.len() >= 30 {
        let bpp = u16::from_le_bytes([bytes[28], bytes[29]]);
        if bpp > 0 && bpp <= u8::MAX as u16 {
            Some(bpp as u8)
        } else {
            None
        }
    } else {
        None
    };
    let color_type = bit_depth.map(|b| match b {
        32 => "BGRA".to_string(),
        24 => "BGR".to_string(),
        1 | 4 | 8 => "Indexed".to_string(),
        _ => format!("{b}-bit"),
    });
    Some(ImageMetadata {
        format: "BMP".to_string(),
        width,
        height,
        bit_depth,
        color_type,
        ..Default::default()
    })
}

fn parse_ico_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    let (format, width, height, bit_depth) = parse_ico_header(bytes)?;
    Some(ImageMetadata {
        format: format.to_string(),
        width,
        height,
        bit_depth,
        color_type: bit_depth.map(|b| {
            if b == 32 {
                "RGBA".into()
            } else {
                format!("{b}-bit")
            }
        }),
        ..Default::default()
    })
}

fn parse_jpeg_sof(bytes: &[u8]) -> Option<(u32, u32, Option<u8>, Option<u8>)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 {
            break;
        }
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
            && i + 7 <= bytes.len()
        {
            let precision = Some(bytes[i + 2]);
            let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            let components = bytes.get(i + 7).copied();
            return Some((w, h, precision, components));
        }
        i = i.saturating_add(seg_len);
    }
    None
}

fn parse_jpeg_metadata(bytes: &[u8]) -> Option<ImageMetadata> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }

    let mut width = None;
    let mut height = None;
    let mut bit_depth = None;
    let mut components = None;
    let mut exif = ExifFields::default();

    let mut i = 2usize;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 {
            break;
        }
        let seg_end = i.saturating_add(seg_len).min(bytes.len());

        if marker == 0xE1 && i + 8 <= seg_end && &bytes[i + 2..i + 8] == b"Exif\0\0" {
            parse_tiff_exif(&bytes[i + 8..seg_end], &mut exif);
        } else if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
            && i + 7 <= seg_end
            && width.is_none()
        {
            bit_depth = Some(bytes[i + 2]);
            height = Some(u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32);
            width = Some(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32);
            components = bytes.get(i + 7).copied();
        }

        i = i.saturating_add(seg_len);
    }

    let (w, h) = (width?, height?);
    let color_type = components.map(|c| {
        match c {
            1 => "Grayscale",
            3 => "YCbCr",
            4 => "CMYK",
            _ => "Unknown",
        }
        .to_string()
    });

    Some(ImageMetadata {
        format: "JPEG".to_string(),
        width: w,
        height: h,
        bit_depth,
        color_type,
        orientation: exif.orientation,
        camera_make: exif.camera_make,
        camera_model: exif.camera_model,
        date_taken: exif.date_taken,
        text_entries: Vec::new(),
    })
}

#[derive(Default)]
struct ExifFields {
    orientation: Option<u16>,
    camera_make: Option<String>,
    camera_model: Option<String>,
    date_taken: Option<String>,
}

fn parse_tiff_exif(tiff: &[u8], out: &mut ExifFields) {
    if tiff.len() < 8 {
        return;
    }
    let little_endian = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return,
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let b = tiff.get(off..off + 2)?;
        Some(if little_endian {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let b = tiff.get(off..off + 4)?;
        Some(if little_endian {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    };

    if read_u16(2) != Some(42) {
        return;
    }
    let Some(ifd0_offset) = read_u32(4).map(|v| v as usize) else {
        return;
    };

    let mut exif_ifd_offset: Option<usize> = None;
    parse_ifd(tiff, ifd0_offset, little_endian, out, &mut exif_ifd_offset);
    if let Some(sub_off) = exif_ifd_offset {
        let mut ignored = None;
        parse_ifd(tiff, sub_off, little_endian, out, &mut ignored);
    }
}

fn parse_ifd(
    tiff: &[u8],
    ifd_offset: usize,
    little_endian: bool,
    out: &mut ExifFields,
    exif_ifd_offset: &mut Option<usize>,
) {
    let read_u16 = |off: usize| -> Option<u16> {
        let b = tiff.get(off..off + 2)?;
        Some(if little_endian {
            u16::from_le_bytes([b[0], b[1]])
        } else {
            u16::from_be_bytes([b[0], b[1]])
        })
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let b = tiff.get(off..off + 4)?;
        Some(if little_endian {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]])
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]])
        })
    };

    let Some(entry_count) = read_u16(ifd_offset).map(|n| n as usize) else {
        return;
    };
    for idx in 0..entry_count.min(256) {
        let base = ifd_offset.saturating_add(2).saturating_add(idx * 12);
        if base + 12 > tiff.len() {
            break;
        }
        let Some(tag) = read_u16(base) else { break };
        let Some(field_type) = read_u16(base + 2) else {
            break;
        };
        let Some(count) = read_u32(base + 4).map(|c| c as usize) else {
            break;
        };

        match tag {
            // Orientation (SHORT)
            0x0112 if field_type == 3 && count >= 1 => {
                out.orientation = read_u16(base + 8);
            }
            // ExifIFDPointer (LONG)
            0x8769 if field_type == 4 && count >= 1 => {
                *exif_ifd_offset = read_u32(base + 8).map(|v| v as usize);
            }
            // ASCII strings: Make (0x010F), Model (0x0110), DateTime (0x0132), DateTimeOriginal (0x9003)
            0x010F | 0x0110 | 0x0132 | 0x9003 if field_type == 2 && count > 0 => {
                let raw_slice = if count <= 4 {
                    tiff.get(base + 8..base + 8 + count)
                } else if let Some(val_off) = read_u32(base + 8).map(|v| v as usize) {
                    val_off
                        .checked_add(count)
                        .and_then(|end| tiff.get(val_off..end))
                } else {
                    None
                };
                if let Some(raw) = raw_slice {
                    let trimmed = raw.split(|&b| b == 0).next().unwrap_or(raw);
                    let text = String::from_utf8_lossy(trimmed).trim().to_string();
                    if !text.is_empty() {
                        match tag {
                            0x010F => out.camera_make = Some(text),
                            0x0110 => out.camera_model = Some(text),
                            0x9003 => out.date_taken = Some(text),
                            0x0132 if out.date_taken.is_none() => out.date_taken = Some(text),
                            _ => {}
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_png_gif_bmp_and_jpeg_headers() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(read_image_dimensions_from_bytes(&png), Some((640, 480)));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&320u16.to_le_bytes());
        gif.extend_from_slice(&200u16.to_le_bytes());
        assert_eq!(read_image_dimensions_from_bytes(&gif), Some((320, 200)));

        let mut bmp = vec![0u8; 26];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[18..22].copy_from_slice(&128i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-64i32).to_le_bytes());
        assert_eq!(read_image_dimensions_from_bytes(&bmp), Some((128, 64)));

        let jpg = vec![
            0xFF, 0xD8, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0xE0, 0x02, 0x80, 0x03, 0x00,
        ];
        assert_eq!(read_image_dimensions_from_bytes(&jpg), Some((640, 480)));
    }

    #[test]
    fn parses_webp_vp8_vp8l_vp8x_and_ico_cur_dimensions() {
        // WebP VP8 (lossy) 1024x768
        let mut vp8 = b"RIFF\x20\x00\x00\x00WEBPVP8 \x10\x00\x00\x00".to_vec();
        vp8.extend_from_slice(&[0x00, 0x00, 0x00, 0x9D, 0x01, 0x2A]);
        vp8.extend_from_slice(&1024u16.to_le_bytes());
        vp8.extend_from_slice(&768u16.to_le_bytes());
        assert_eq!(read_image_dimensions_from_bytes(&vp8), Some((1024, 768)));
        let vp8_meta = read_image_metadata_from_bytes(&vp8).unwrap();
        assert_eq!(vp8_meta.format, "WebP");
        assert!(vp8_meta.color_type.unwrap().contains("VP8 Lossy"));

        // WebP VP8L (lossless) 512x256 with alpha bit set
        let w_m1: u32 = 512 - 1;
        let h_m1: u32 = 256 - 1;
        let bits = w_m1 | (h_m1 << 14) | (1 << 28);
        let mut vp8l = b"RIFF\x14\x00\x00\x00WEBPVP8L\x08\x00\x00\x00".to_vec();
        vp8l.push(0x2F);
        vp8l.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(read_image_dimensions_from_bytes(&vp8l), Some((512, 256)));
        let vp8l_meta = read_image_metadata_from_bytes(&vp8l).unwrap();
        assert!(vp8l_meta.color_type.unwrap().contains("RGBA"));

        // WebP VP8X (extended) 1920x1080
        let mut vp8x = b"RIFF\x1A\x00\x00\x00WEBPVP8X\x0A\x00\x00\x00".to_vec();
        vp8x.extend_from_slice(&[0x10, 0x00, 0x00, 0x00]); // alpha flag
        let w24 = 1920u32 - 1;
        let h24 = 1080u32 - 1;
        vp8x.extend_from_slice(&[w24 as u8, (w24 >> 8) as u8, (w24 >> 16) as u8]);
        vp8x.extend_from_slice(&[h24 as u8, (h24 >> 8) as u8, (h24 >> 16) as u8]);
        assert_eq!(read_image_dimensions_from_bytes(&vp8x), Some((1920, 1080)));

        // ICO with two entries: 16x16 and 256x256 (0x00 x 0x00) at 32-bit
        let mut ico = vec![0x00, 0x00, 0x01, 0x00, 0x02, 0x00];
        // Entry 1: 16x16, 8 bpp
        ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 8, 0, 0, 0, 0, 0, 38, 0, 0, 0]);
        // Entry 2: 256x256 (0, 0), 32 bpp
        ico.extend_from_slice(&[0, 0, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 38, 0, 0, 0]);
        assert_eq!(read_image_dimensions_from_bytes(&ico), Some((256, 256)));
        let ico_meta = read_image_metadata_from_bytes(&ico).unwrap();
        assert_eq!(ico_meta.format, "ICO");
        assert_eq!(ico_meta.bit_depth, Some(32));

        // CUR 32x32
        let mut cur = vec![0x00, 0x00, 0x02, 0x00, 0x01, 0x00];
        cur.extend_from_slice(&[32, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 22, 0, 0, 0]);
        assert_eq!(read_image_dimensions_from_bytes(&cur), Some((32, 32)));
        assert_eq!(read_image_metadata_from_bytes(&cur).unwrap().format, "CUR");
    }

    #[test]
    fn extracts_png_text_chunks_and_jpeg_exif_metadata() {
        // PNG with IHDR (8-bit RGBA) + tEXt + iTXt
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&800u32.to_be_bytes());
        png.extend_from_slice(&600u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        png.extend_from_slice(&[0, 0, 0, 0]); // CRC placeholder

        let text_payload = b"Author\0FilePad";
        png.extend_from_slice(&(text_payload.len() as u32).to_be_bytes());
        png.extend_from_slice(b"tEXt");
        png.extend_from_slice(text_payload);
        png.extend_from_slice(&[0, 0, 0, 0]);

        let itxt_payload = b"Title\0\x00\x00en\0\0Demo Image";
        png.extend_from_slice(&(itxt_payload.len() as u32).to_be_bytes());
        png.extend_from_slice(b"iTXt");
        png.extend_from_slice(itxt_payload);
        png.extend_from_slice(&[0, 0, 0, 0]);

        let meta = read_image_metadata_from_bytes(&png).unwrap();
        assert_eq!(meta.format, "PNG");
        assert_eq!((meta.width, meta.height), (800, 600));
        assert_eq!(meta.bit_depth, Some(8));
        assert_eq!(meta.color_type.as_deref(), Some("RGBA"));
        assert_eq!(
            meta.text_entries,
            vec![
                ("Author".to_string(), "FilePad".to_string()),
                ("Title".to_string(), "Demo Image".to_string()),
            ]
        );

        // Build minimal JPEG with APP1 Exif (little-endian TIFF) + SOF0
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II"); // LE
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset = 8
        // IFD0: 3 entries (2 + 36 + 4 = 42 bytes -> strings start at offset 50)
        tiff.extend_from_slice(&3u16.to_le_bytes());
        let make = b"Canon\0";
        let date = b"2026:12:29 01:00:00\0";
        let make_off = 50u32;
        let date_off = make_off + make.len() as u32;
        // Entry 1: Make (0x010F), ASCII (2)
        tiff.extend_from_slice(&0x010Fu16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(make.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&make_off.to_le_bytes());
        // Entry 2: Orientation (0x0112), SHORT (3), value = 6
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&6u16.to_le_bytes());
        tiff.extend_from_slice(&0u16.to_le_bytes());
        // Entry 3: DateTime (0x0132), ASCII (2)
        tiff.extend_from_slice(&0x0132u16.to_le_bytes());
        tiff.extend_from_slice(&2u16.to_le_bytes());
        tiff.extend_from_slice(&(date.len() as u32).to_le_bytes());
        tiff.extend_from_slice(&date_off.to_le_bytes());
        // Next IFD = 0
        tiff.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(tiff.len(), make_off as usize);
        tiff.extend_from_slice(make);
        tiff.extend_from_slice(date);

        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let app1_len = (2 + 6 + tiff.len()) as u16;
        jpg.extend_from_slice(&app1_len.to_be_bytes());
        jpg.extend_from_slice(b"Exif\0\0");
        jpg.extend_from_slice(&tiff);
        // SOF0 1280x720 8-bit 3-component
        jpg.extend_from_slice(&[
            0xFF, 0xC0, 0x00, 0x11, 0x08, 0x02, 0xD0, 0x05, 0x00, 0x03, 0x00,
        ]);

        let jmeta = read_image_metadata_from_bytes(&jpg).unwrap();
        assert_eq!(jmeta.format, "JPEG");
        assert_eq!((jmeta.width, jmeta.height), (1280, 720));
        assert_eq!(jmeta.bit_depth, Some(8));
        assert_eq!(jmeta.color_type.as_deref(), Some("YCbCr"));
        assert_eq!(jmeta.orientation, Some(6));
        assert_eq!(jmeta.camera_make.as_deref(), Some("Canon"));
        assert_eq!(jmeta.date_taken.as_deref(), Some("2026:12:29 01:00:00"));
    }
}
