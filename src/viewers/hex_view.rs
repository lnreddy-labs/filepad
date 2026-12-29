use crate::document::Document;
use crate::formats::hex::{
    DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, ExtendedByteInspection, extract_strings,
    format_as_base64, format_as_c_array, format_as_hex_string, format_hex_page,
    identify_magic_header, inspect_bytes_at,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, FontWeight, IntoElement, ParentElement, SharedString,
    Styled, div, prelude::*, px, rgba,
};
use std::rc::Rc;

const DEFAULT_MIN_STRING_LEN: usize = 4;
const MAX_EXTRACTED_STRINGS: usize = 500;

/// Active view mode inside the Hex Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HexViewMode {
    #[default]
    Hex,
    Strings,
}

/// Byte order displayed prominently in the Data Inspector sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HexEndianness {
    #[default]
    Little,
    Big,
}

impl HexEndianness {
    pub fn label(self) -> &'static str {
        match self {
            Self::Little => "LE",
            Self::Big => "BE",
        }
    }
}

/// Copy-as export format for selected bytes in the Hex Inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HexCopyFormat {
    HexString,
    CArray,
    Base64,
}

/// Configuration and live UI state for [`render_hex_view_ex`].
#[derive(Debug, Clone)]
pub struct HexViewOptions<'a> {
    pub selected_offset: usize,
    /// Number of bytes from `selected_offset` included in Copy As exports (defaults to 16).
    pub selection_len: usize,
    pub stream_bytes: Option<&'a [u8]>,
    pub search_query: &'a str,
    pub search_match_offset: Option<usize>,
    pub search_match_len: usize,
    pub mode: HexViewMode,
    pub endianness: HexEndianness,
    pub min_string_len: usize,
    pub font_family: Option<&'a str>,
}

impl Default for HexViewOptions<'static> {
    fn default() -> Self {
        Self {
            selected_offset: 0,
            selection_len: 16,
            stream_bytes: None,
            search_query: "",
            search_match_offset: None,
            search_match_len: 0,
            mode: HexViewMode::Hex,
            endianness: HexEndianness::Little,
            min_string_len: DEFAULT_MIN_STRING_LEN,
            font_family: None,
        }
    }
}

pub type HexClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type HexOffsetCb = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;
pub type HexModeCb = Box<dyn Fn(HexViewMode, &mut gpui::Window, &mut gpui::App)>;
pub type HexEndianCb = Box<dyn Fn(HexEndianness, &mut gpui::Window, &mut gpui::App)>;
pub type HexCopyAsCb = Box<dyn Fn(HexCopyFormat, String, &mut gpui::Window, &mut gpui::App)>;

type HexEndianRc = Rc<dyn Fn(HexEndianness, &mut gpui::Window, &mut gpui::App)>;
type HexCopyAsRc = Rc<dyn Fn(HexCopyFormat, String, &mut gpui::Window, &mut gpui::App)>;

/// Interactive callbacks for [`render_hex_view_ex`].
pub struct HexViewCallbacks {
    pub on_prev_page: HexClickCb,
    pub on_next_page: HexClickCb,
    pub on_select_offset: HexOffsetCb,
    pub on_search_prev: HexClickCb,
    pub on_search_next: HexClickCb,
    pub on_focus_search: HexClickCb,
    pub on_clear_search: HexClickCb,
    pub on_toggle_mode: HexModeCb,
    pub on_toggle_endian: HexEndianCb,
    pub on_copy_as: HexCopyAsCb,
    pub on_jump_to_offset: HexOffsetCb,
}

impl Default for HexViewCallbacks {
    fn default() -> Self {
        Self {
            on_prev_page: Box::new(|_, _, _| {}),
            on_next_page: Box::new(|_, _, _| {}),
            on_select_offset: Box::new(|_, _, _| {}),
            on_search_prev: Box::new(|_, _, _| {}),
            on_search_next: Box::new(|_, _, _| {}),
            on_focus_search: Box::new(|_, _, _| {}),
            on_clear_search: Box::new(|_, _, _| {}),
            on_toggle_mode: Box::new(|_, _, _| {}),
            on_toggle_endian: Box::new(|_, _, _| {}),
            on_copy_as: Box::new(|_fmt, text, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }),
            on_jump_to_offset: Box::new(|_, _, _| {}),
        }
    }
}

fn inspector_row(
    label: &str,
    value: String,
    mono_font: &SharedString,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .py(px(2.0))
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .w(px(74.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .flex_1()
                .text_xs()
                .font_family(mono_font.clone())
                .text_color(theme.text_primary)
                .overflow_hidden()
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

fn format_opt_display<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map(|x| x.to_string()).unwrap_or_else(|| "—".to_string())
}

fn format_opt_float(v: Option<f64>) -> String {
    match v {
        Some(f) if f.is_nan() => "NaN".to_string(),
        Some(f) if f.is_infinite() => {
            if f.is_sign_positive() {
                "+Inf".to_string()
            } else {
                "-Inf".to_string()
            }
        }
        Some(f) => {
            let abs = f.abs();
            if abs != 0.0 && !(1e-4..1e7).contains(&abs) {
                format!("{f:.5e}")
            } else {
                format!("{f:.6}")
            }
        }
        None => "—".to_string(),
    }
}

fn format_char_opt(ch: Option<char>) -> String {
    match ch {
        Some(c) if c.is_control() => format!("U+{:04X}", c as u32),
        Some(c) => format!("'{c}' (U+{:04X})", c as u32),
        None => "—".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_inspector_sidebar(
    info: Option<&ExtendedByteInspection>,
    display_offset: usize,
    magic: Option<&'static str>,
    copy_slice: &[u8],
    endian: HexEndianness,
    mono_font: &SharedString,
    theme: &Theme,
    on_toggle_endian: HexEndianRc,
    on_copy_as: HexCopyAsRc,
) -> AnyElement {
    let le_cb = on_toggle_endian.clone();
    let be_cb = on_toggle_endian;
    let is_le = endian == HexEndianness::Little;

    let mut panel = div()
        .id("hex-inspector-sidebar")
        .flex()
        .flex_col()
        .w(px(276.0))
        .flex_shrink_0()
        .h_full()
        .bg(theme.bg_elevated)
        .border_l_1()
        .border_color(theme.border_subtle)
        .overflow_y_scroll()
        .p(px(10.0))
        .gap(px(6.0));

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .pb(px(6.0))
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child("Data Inspector"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.0))
                .child(
                    div()
                        .id("hex-endian-le")
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(3.0))
                        .text_xs()
                        .border_1()
                        .border_color(if is_le {
                            theme.accent
                        } else {
                            theme.border_subtle
                        })
                        .bg(if is_le {
                            theme.bg_badge
                        } else {
                            theme.bg_input
                        })
                        .text_color(if is_le {
                            theme.text_primary
                        } else {
                            theme.text_muted
                        })
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            le_cb(HexEndianness::Little, window, cx);
                        })
                        .child("LE"),
                )
                .child(
                    div()
                        .id("hex-endian-be")
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(3.0))
                        .text_xs()
                        .border_1()
                        .border_color(if !is_le {
                            theme.accent
                        } else {
                            theme.border_subtle
                        })
                        .bg(if !is_le {
                            theme.bg_badge
                        } else {
                            theme.bg_input
                        })
                        .text_color(if !is_le {
                            theme.text_primary
                        } else {
                            theme.text_muted
                        })
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            be_cb(HexEndianness::Big, window, cx);
                        })
                        .child("BE"),
                ),
        );

    panel = panel.child(header);

    if let Some(m) = magic {
        panel = panel.child(
            div()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .text_color(theme.text_accent)
                .child(SharedString::from(format!("Magic: {m}"))),
        );
    }

    if let Some(info) = info {
        let (u16_v, i16_v, u32_v, i32_v, u64_v, i64_v, f32_v, f64_v, utf16_v, ts_v) = if is_le {
            (
                info.u16_le,
                info.i16_le,
                info.u32_le,
                info.i32_le,
                info.u64_le,
                info.i64_le,
                info.f32_le.map(f64::from),
                info.f64_le,
                info.utf16_le_char,
                info.unix_timestamp_le.as_deref(),
            )
        } else {
            (
                info.u16_be,
                info.i16_be,
                info.u32_be,
                info.i32_be,
                info.u64_be,
                info.i64_be,
                info.f32_be.map(f64::from),
                info.f64_be,
                info.utf16_be_char,
                info.unix_timestamp_be.as_deref(),
            )
        };

        let end_lbl = endian.label();
        panel = panel
            .child(inspector_row(
                "Offset",
                format!("0x{display_offset:08X} ({display_offset})"),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "Binary",
                info.binary_bits.clone(),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "u8 / i8",
                format!("{} / {} (0x{:02X})", info.u8_val, info.i8_val, info.u8_val),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("u16 ({end_lbl})"),
                format_opt_display(u16_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("i16 ({end_lbl})"),
                format_opt_display(i16_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("u32 ({end_lbl})"),
                format_opt_display(u32_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("i32 ({end_lbl})"),
                format_opt_display(i32_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("u64 ({end_lbl})"),
                format_opt_display(u64_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("i64 ({end_lbl})"),
                format_opt_display(i64_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("f32 ({end_lbl})"),
                format_opt_float(f32_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("f64 ({end_lbl})"),
                format_opt_float(f64_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "ASCII",
                format!("'{}'", info.ascii_char),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "UTF-8",
                format_char_opt(info.utf8_char),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                &format!("UTF-16 {end_lbl}"),
                format_char_opt(utf16_v),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "Unix UTC",
                ts_v.unwrap_or("—").to_string(),
                mono_font,
                theme,
            ))
            .child(inspector_row(
                "C-String",
                info.c_string
                    .as_ref()
                    .map(|s| format!("\"{s}\""))
                    .unwrap_or_else(|| "—".to_string()),
                mono_font,
                theme,
            ));

        // Copy As buttons (Hex / C-Array / Base64)
        let hex_payload = format_as_hex_string(copy_slice);
        let c_payload = format_as_c_array(copy_slice, "data");
        let b64_payload = format_as_base64(copy_slice);
        let cp1 = on_copy_as.clone();
        let cp2 = on_copy_as.clone();
        let cp3 = on_copy_as;

        panel = panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .pt(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Copy As ({} bytes @ 0x{display_offset:X})",
                            copy_slice.len()
                        ))),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(5.0))
                        .child(
                            div()
                                .id("hex-copy-hex")
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .text_xs()
                                .bg(theme.bg_input)
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_color(theme.text_primary)
                                .cursor_pointer()
                                .hover(|s| s.border_color(theme.border_focus))
                                .on_click(move |_ev, window, cx| {
                                    cp1(HexCopyFormat::HexString, hex_payload.clone(), window, cx);
                                })
                                .child("Hex"),
                        )
                        .child(
                            div()
                                .id("hex-copy-carray")
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .text_xs()
                                .bg(theme.bg_input)
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_color(theme.text_primary)
                                .cursor_pointer()
                                .hover(|s| s.border_color(theme.border_focus))
                                .on_click(move |_ev, window, cx| {
                                    cp2(HexCopyFormat::CArray, c_payload.clone(), window, cx);
                                })
                                .child("C-Array"),
                        )
                        .child(
                            div()
                                .id("hex-copy-b64")
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .text_xs()
                                .bg(theme.bg_input)
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_color(theme.text_primary)
                                .cursor_pointer()
                                .hover(|s| s.border_color(theme.border_focus))
                                .on_click(move |_ev, window, cx| {
                                    cp3(HexCopyFormat::Base64, b64_payload.clone(), window, cx);
                                })
                                .child("Base64"),
                        ),
                ),
        );
    } else {
        panel = panel.child(
            div()
                .py(px(8.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("Click any byte to inspect values."),
        );
    }

    panel.into_any_element()
}

/// Legacy backwards-compatible Hex Inspector entry point.
/// Now renders all 16 bytes individually clickable + upgraded Data Inspector sidebar.
pub fn render_hex_view<FPrev, FNext, FOffset>(
    doc: &Document,
    theme: &Theme,
    selected_offset: usize,
    stream_bytes: Option<&[u8]>,
    on_prev_page: FPrev,
    on_next_page: FNext,
    on_select_offset: FOffset,
) -> AnyElement
where
    FPrev: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FNext: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FOffset: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let opts = HexViewOptions {
        selected_offset,
        stream_bytes,
        ..Default::default()
    };
    let cb = HexViewCallbacks {
        on_prev_page: Box::new(on_prev_page),
        on_next_page: Box::new(on_next_page),
        on_select_offset: Box::new(on_select_offset),
        ..Default::default()
    };
    render_hex_view_ex(doc, theme, opts, cb)
}

/// Full-featured Hex Inspector with individually clickable bytes in both Hex & ASCII columns,
/// Hex/ASCII/Wildcard search bar, Strings extraction mode, Magic Header badge,
/// ExtendedByteInspection sidebar with LE/BE endianness toggle, and Copy As (Hex/C-Array/Base64).
pub fn render_hex_view_ex(
    doc: &Document,
    theme: &Theme,
    opts: HexViewOptions<'_>,
    cb: HexViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_select_offset = Rc::new(cb.on_select_offset);
    let on_toggle_mode = Rc::new(cb.on_toggle_mode);
    let on_toggle_endian = Rc::new(cb.on_toggle_endian);
    let on_copy_as = Rc::new(cb.on_copy_as);
    let on_jump_to_offset = Rc::new(cb.on_jump_to_offset);

    let bytes_per_page = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;

    let (slice, page_base_offset, total_bytes, current_page, total_pages) = if doc.is_streaming {
        let total = doc.total_file_bytes as usize;
        let pages = total.div_ceil(bytes_per_page).max(1);
        let cur = doc.hex_page.min(pages.saturating_sub(1));
        let base = cur * bytes_per_page;
        (opts.stream_bytes.unwrap_or(&[]), base, total, cur, pages)
    } else {
        let full_bytes: &[u8] = if let Some(ref mem) = doc.in_memory_bytes {
            mem.as_slice()
        } else if doc.kind.is_binary() {
            &doc.raw_bytes
        } else {
            doc.text.as_bytes()
        };
        let pages = full_bytes.len().div_ceil(bytes_per_page).max(1);
        let cur = doc.hex_page.min(pages.saturating_sub(1));
        let base = cur * bytes_per_page;
        (full_bytes, base, full_bytes.len(), cur, pages)
    };

    let magic = identify_magic_header(slice);

    let page = if doc.is_streaming {
        format_hex_page(slice, 0, DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE)
    } else {
        format_hex_page(
            slice,
            current_page,
            DEFAULT_BYTES_PER_ROW,
            DEFAULT_ROWS_PER_PAGE,
        )
    };

    let can_prev = current_page > 0;
    let can_next = current_page + 1 < total_pages;

    let range_text = if total_bytes == 0 || page.rows.is_empty() {
        "0 bytes".to_string()
    } else {
        let start = if doc.is_streaming {
            page_base_offset + page.rows[0].offset
        } else {
            page.rows[0].offset
        };
        let last_row = &page.rows[page.rows.len() - 1];
        let end = (if doc.is_streaming {
            page_base_offset + last_row.offset
        } else {
            last_row.offset
        }) + last_row.hex_bytes.len().saturating_sub(1);
        format!("0x{start:08X} – 0x{end:08X}")
    };

    let mut prev_btn = div()
        .id("hex-prev")
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(if can_prev {
            theme.bg_input
        } else {
            theme.bg_elevated
        })
        .border_1()
        .border_color(theme.border_subtle)
        .text_color(if can_prev {
            theme.text_primary
        } else {
            theme.text_muted
        })
        .child("Prev");
    if can_prev {
        prev_btn = prev_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(cb.on_prev_page);
    }

    let mut next_btn = div()
        .id("hex-next")
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(if can_next {
            theme.bg_input
        } else {
            theme.bg_elevated
        })
        .border_1()
        .border_color(theme.border_subtle)
        .text_color(if can_next {
            theme.text_primary
        } else {
            theme.text_muted
        })
        .child("Next");
    if can_next {
        next_btn = next_btn
            .cursor_pointer()
            .hover(|s| s.border_color(theme.border_focus))
            .on_click(cb.on_next_page);
    }

    let mode_hex_cb = on_toggle_mode.clone();
    let mode_str_cb = on_toggle_mode;
    let is_hex_mode = opts.mode == HexViewMode::Hex;

    let mut title_left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(if doc.is_streaming {
                    "Hex (Streaming)"
                } else {
                    "Hex Inspector"
                }),
        );

    if let Some(m) = magic {
        title_left = title_left.child(
            div()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_accent)
                .child(SharedString::from(m)),
        );
    }

    title_left = title_left.child(div().text_color(theme.text_secondary).child(
        SharedString::from(format!(
            "{range_text}  ·  {}  ·  Page {} / {}",
            Document::format_size_u64(total_bytes as u64),
            current_page + 1,
            total_pages
        )),
    ));

    let toolbar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(title_left)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("hex-mode-hex")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .border_1()
                        .border_color(if is_hex_mode {
                            theme.accent
                        } else {
                            theme.border_subtle
                        })
                        .bg(if is_hex_mode {
                            theme.bg_badge
                        } else {
                            theme.bg_input
                        })
                        .text_color(if is_hex_mode {
                            theme.text_primary
                        } else {
                            theme.text_secondary
                        })
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            mode_hex_cb(HexViewMode::Hex, window, cx);
                        })
                        .child("Hex"),
                )
                .child(
                    div()
                        .id("hex-mode-strings")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .border_1()
                        .border_color(if !is_hex_mode {
                            theme.accent
                        } else {
                            theme.border_subtle
                        })
                        .bg(if !is_hex_mode {
                            theme.bg_badge
                        } else {
                            theme.bg_input
                        })
                        .text_color(if !is_hex_mode {
                            theme.text_primary
                        } else {
                            theme.text_secondary
                        })
                        .cursor_pointer()
                        .on_click(move |_ev, window, cx| {
                            mode_str_cb(HexViewMode::Strings, window, cx);
                        })
                        .child("Strings"),
                )
                .child(prev_btn)
                .child(next_btn),
        );

    // Search bar row: Hex / ASCII / Wildcard (`DE ?? BE`) + Find Prev/Next
    let has_query = !opts.search_query.trim().is_empty();
    let mut search_pill = div()
        .id("hex-search-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .max_w(px(360.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if has_query {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .text_xs()
        .font_family(mono_font.clone())
        .cursor_pointer()
        .on_click(cb.on_focus_search)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if has_query {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .child(SharedString::from(if has_query {
                    opts.search_query.to_string()
                } else {
                    "Search Hex (DE ?? BE) or ASCII...".to_string()
                })),
        );
    if has_query {
        search_pill = search_pill.child(
            div()
                .id("hex-search-clear")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_color(theme.text_muted)
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_primary))
                .on_click(cb.on_clear_search)
                .child("×"),
        );
    }

    let mut search_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(search_pill)
        .child(
            div()
                .id("hex-search-prev")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_search_prev)
                .child("Find Prev"),
        )
        .child(
            div()
                .id("hex-search-next")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_search_next)
                .child("Find Next"),
        );

    if let Some(hit_off) = opts.search_match_offset {
        search_bar = search_bar.child(
            div()
                .text_xs()
                .font_family(mono_font.clone())
                .text_color(theme.success)
                .child(SharedString::from(format!("Match @ 0x{hit_off:08X}"))),
        );
    }

    let main_pane = match opts.mode {
        HexViewMode::Hex => {
            let mut rows = div()
                .flex()
                .flex_col()
                .w_full()
                .p(px(10.0))
                .gap(px(2.0))
                .font_family(mono_font.clone());

            // Column offset header (00 .. 0F)
            let mut col_hdr = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(14.0))
                .px(px(6.0))
                .pb(px(4.0))
                .mb(px(2.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .text_color(theme.text_muted)
                .child(div().w(px(72.0)).flex_shrink_0().child("Offset"));

            let mut hex_hdr_cells = div().flex().flex_row().items_center().gap(px(3.0));
            for col in 0..DEFAULT_BYTES_PER_ROW {
                if col == 8 {
                    hex_hdr_cells = hex_hdr_cells.child(div().w(px(8.0)));
                }
                hex_hdr_cells = hex_hdr_cells.child(
                    div()
                        .w(px(22.0))
                        .flex()
                        .justify_center()
                        .child(SharedString::from(format!("{col:02X}"))),
                );
            }
            col_hdr = col_hdr.child(hex_hdr_cells).child(div().child("ASCII"));
            rows = rows.child(col_hdr);

            let match_range = opts
                .search_match_offset
                .map(|start| (start, start.saturating_add(opts.search_match_len.max(1))));

            for (r_idx, row) in page.rows.iter().enumerate() {
                let abs_offset = if doc.is_streaming {
                    page_base_offset + row.offset
                } else {
                    row.offset
                };
                let row_end = abs_offset + row.hex_bytes.len();
                let row_has_selection =
                    opts.selected_offset >= abs_offset && opts.selected_offset < row_end;

                // Build 16 individually clickable Hex byte cells
                let mut hex_cells = div().flex().flex_row().items_center().gap(px(3.0));
                for col in 0..DEFAULT_BYTES_PER_ROW {
                    if col == 8 {
                        hex_cells = hex_cells.child(div().w(px(8.0)));
                    }
                    if let Some(byte_hex) = row.hex_bytes.get(col) {
                        let byte_off = abs_offset + col;
                        let is_selected = byte_off == opts.selected_offset;
                        let is_match =
                            match_range.is_some_and(|(ms, me)| byte_off >= ms && byte_off < me);
                        let is_null = row.raw_bytes.get(col).copied() == Some(0);
                        let select_cb = on_select_offset.clone();

                        let cell_bg = if is_selected {
                            theme.accent
                        } else if is_match {
                            rgba(0xeab30844)
                        } else {
                            rgba(0x00000000)
                        };
                        let cell_fg = if is_selected {
                            theme.text_inverse
                        } else if is_null {
                            theme.text_muted
                        } else {
                            theme.syn_number
                        };

                        hex_cells = hex_cells.child(
                            div()
                                .id(SharedString::from(format!("hex-byte-{r_idx}-{col}")))
                                .w(px(22.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .flex()
                                .justify_center()
                                .bg(cell_bg)
                                .text_color(cell_fg)
                                .font_weight(if is_selected {
                                    FontWeight::BOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .cursor_pointer()
                                .hover(|s| {
                                    if is_selected {
                                        s.bg(theme.accent_hover)
                                    } else {
                                        s.bg(theme.hover_bg)
                                    }
                                })
                                .on_click(move |_ev, window, cx| {
                                    select_cb(byte_off, window, cx);
                                })
                                .child(SharedString::from(byte_hex.clone())),
                        );
                    } else {
                        hex_cells = hex_cells.child(div().w(px(22.0)));
                    }
                }

                // Build 16 individually clickable ASCII cells mirrored to the exact byte selection
                let mut ascii_cells = div().flex().flex_row().items_center();
                for (col, ch) in row.ascii.chars().enumerate() {
                    let byte_off = abs_offset + col;
                    let is_selected = byte_off == opts.selected_offset;
                    let is_match =
                        match_range.is_some_and(|(ms, me)| byte_off >= ms && byte_off < me);
                    let select_cb = on_select_offset.clone();

                    let cell_bg = if is_selected {
                        theme.accent
                    } else if is_match {
                        rgba(0xeab30844)
                    } else {
                        rgba(0x00000000)
                    };
                    let cell_fg = if is_selected {
                        theme.text_inverse
                    } else if ch == '.' {
                        theme.text_muted
                    } else {
                        theme.syn_string
                    };

                    ascii_cells = ascii_cells.child(
                        div()
                            .id(SharedString::from(format!("hex-ascii-{r_idx}-{col}")))
                            .w(px(9.5))
                            .py(px(1.0))
                            .rounded(px(2.0))
                            .flex()
                            .justify_center()
                            .bg(cell_bg)
                            .text_color(cell_fg)
                            .cursor_pointer()
                            .hover(|s| {
                                if is_selected {
                                    s.bg(theme.accent_hover)
                                } else {
                                    s.bg(theme.hover_bg)
                                }
                            })
                            .on_click(move |_ev, window, cx| {
                                select_cb(byte_off, window, cx);
                            })
                            .child(SharedString::from(ch.to_string())),
                    );
                }

                rows = rows.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(14.0))
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .text_xs()
                        .bg(if row_has_selection {
                            theme.bg_active_line
                        } else {
                            theme.bg_surface
                        })
                        .child(
                            div()
                                .w(px(72.0))
                                .flex_shrink_0()
                                .text_color(if row_has_selection {
                                    theme.text_accent
                                } else {
                                    theme.text_muted
                                })
                                .child(SharedString::from(format!("{abs_offset:08X}"))),
                        )
                        .child(hex_cells)
                        .child(ascii_cells),
                );
            }

            div()
                .id("hex-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .h_full()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(rows)
                .into_any_element()
        }
        HexViewMode::Strings => {
            let min_len = opts.min_string_len.max(2);
            let strings = extract_strings(slice, min_len, MAX_EXTRACTED_STRINGS);
            let query_lower = opts.search_query.trim().to_ascii_lowercase();

            let mut list = div()
                .flex()
                .flex_col()
                .w_full()
                .p(px(10.0))
                .gap(px(2.0))
                .font_family(mono_font.clone())
                .child(
                    div()
                        .pb(px(6.0))
                        .mb(px(4.0))
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Extracted {} printable strings (min length {min_len}) — click any entry to jump in Hex",
                            strings.len()
                        ))),
                );

            let mut shown = 0usize;
            for (idx, (rel_off, text)) in strings.into_iter().enumerate() {
                if !query_lower.is_empty() && !text.to_ascii_lowercase().contains(&query_lower) {
                    continue;
                }
                shown += 1;
                let abs_off = if doc.is_streaming {
                    page_base_offset.saturating_add(rel_off as usize)
                } else {
                    rel_off as usize
                };
                let jump_cb = on_jump_to_offset.clone();
                let select_cb = on_select_offset.clone();

                list = list.child(
                    div()
                        .id(SharedString::from(format!("hex-str-{idx}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(14.0))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(3.0))
                        .text_xs()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .on_click(move |_ev, window, cx| {
                            select_cb(abs_off, window, cx);
                            jump_cb(abs_off, window, cx);
                        })
                        .child(
                            div()
                                .w(px(80.0))
                                .flex_shrink_0()
                                .text_color(theme.text_accent)
                                .child(SharedString::from(format!("0x{abs_off:08X}"))),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_color(theme.syn_string)
                                .whitespace_nowrap()
                                .child(SharedString::from(text)),
                        ),
                );
            }

            if shown == 0 {
                list = list.child(
                    div()
                        .p(px(12.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child("No printable strings found in current buffer."),
                );
            }

            div()
                .id("hex-strings-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .h_full()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(list)
                .into_any_element()
        }
    };

    let inspect_rel = if doc.is_streaming {
        opts.selected_offset.saturating_sub(page_base_offset)
    } else {
        opts.selected_offset
    };
    let inspection = inspect_bytes_at(slice, inspect_rel);
    let display_offset = inspection
        .as_ref()
        .map(|info| {
            if doc.is_streaming {
                page_base_offset + info.offset
            } else {
                info.offset
            }
        })
        .unwrap_or(opts.selected_offset);

    let copy_len = opts.selection_len.clamp(1, 256);
    let copy_slice = if inspect_rel < slice.len() {
        let end = (inspect_rel + copy_len).min(slice.len());
        &slice[inspect_rel..end]
    } else {
        &[]
    };

    let sidebar = render_inspector_sidebar(
        inspection.as_ref(),
        display_offset,
        magic,
        copy_slice,
        opts.endianness,
        &mono_font,
        theme,
        on_toggle_endian,
        on_copy_as,
    );

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(toolbar)
        .child(search_bar)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .w_full()
                .overflow_hidden()
                .child(main_pane)
                .child(sidebar),
        )
        .into_any_element()
}
