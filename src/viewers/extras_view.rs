//! Self-contained GPUI viewers for new formats and the offline Dev Utility Drawer:
//! - Spreadsheets (`.xlsx`, `.xls`, `.xlsb`, `.ods`)
//! - Apache Parquet (`.parquet`)
//! - Environment files (`.env`, `.env.*`)
//! - X.509 Certificates (`.pem`, `.crt`, `.cer`, `.der`)
//! - HTTP Archives (`.har`)
//! - Jupyter Notebooks (`.ipynb`)
//! - SVG Vector Graphics (`.svg`)
//! - Offline Dev Utility Drawer (Smart-Detect JWT / Base64 / URL / Epoch / X.509 / SHA-256 / Hex / UUID)

use crate::document::{Document, split_lines_cr_aware};
use crate::formats::code::{TokenKind, tokenize_lines_stateful};
use crate::formats::devtools::{
    DetectedPayloadKind, EnvDocument, HarArchive, HarEntry, JwtExpiryStatus, NotebookCellKind,
    NotebookDocument, NotebookOutput, X509CertInfo, base64_decode, base64_encode, decode_jwt,
    detect_dev_payload, epoch_to_iso8601_utc, har_entry_to_curl, hex_decode, inspect_x509_chain,
    iso8601_utc_to_epoch, parse_env_file, parse_har, parse_ipynb, sha256_fingerprint_colon,
    sha256_hex, url_decode, url_encode,
};
use crate::formats::markdown::{RichMarkdownBlock, parse_markdown_document};
use crate::formats::parquet_fmt::{ParquetPreview, parquet_viewer_enabled};
use crate::formats::spreadsheet::{SpreadsheetView, spreadsheet_to_csv, spreadsheet_to_json};
use crate::theme::{Theme, font_family_fallback};
use crate::viewers::image_view::detect_gpui_image_format;
use gpui::{
    AnyElement, Bounds, ClickEvent, ClipboardItem, FontWeight, Image, ImageSource, IntoElement,
    ObjectFit, ParentElement, Rgba, SharedString, Styled, canvas, div, fill, img, point,
    prelude::*, px, rgb, rgba, size, svg,
};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

pub type ExtrasClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasStringCb = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasIndexCb = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasSortCb = Box<dyn Fn(Option<(usize, bool)>, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasZoomCb = Box<dyn Fn(Option<f32>, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasBackdropCb = Box<dyn Fn(SvgBackdrop, &mut gpui::Window, &mut gpui::App)>;
pub type ExtrasDevTabCb = Box<dyn Fn(DevToolTab, &mut gpui::Window, &mut gpui::App)>;
type ExtrasStringRc = Rc<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;

// ---------------------------------------------------------------------------
// Shared visual helpers
// ---------------------------------------------------------------------------

fn token_color(kind: TokenKind, theme: &Theme) -> Rgba {
    match kind {
        TokenKind::Keyword => theme.syn_keyword,
        TokenKind::String => theme.syn_string,
        TokenKind::Comment => theme.syn_comment,
        TokenKind::Number => theme.syn_number,
        TokenKind::Type => theme.syn_type,
        TokenKind::Operator => theme.syn_operator,
        TokenKind::Punctuation => theme.syn_punctuation,
        TokenKind::Attribute => theme.syn_attribute,
        TokenKind::Key => theme.syn_key,
        TokenKind::Bool => theme.syn_bool,
        TokenKind::Plain => theme.text_primary,
    }
}

fn empty_state_card(message: impl Into<SharedString>, is_error: bool, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .size_full()
        .p(px(24.0))
        .bg(theme.bg_surface)
        .text_sm()
        .text_color(if is_error {
            theme.error
        } else {
            theme.text_muted
        })
        .child(message.into())
        .into_any_element()
}

fn build_checkerboard_backdrop(is_dark: bool) -> AnyElement {
    let light_tile = if is_dark {
        rgb(0x23262e)
    } else {
        rgb(0xf0f2f5)
    };
    let dark_tile = if is_dark {
        rgb(0x181a20)
    } else {
        rgb(0xd8dce3)
    };

    canvas(
        |_bounds, _window, _cx| (),
        move |bounds: Bounds<gpui::Pixels>, _, window, _cx| {
            let tile = 12.0f32;
            let width = f32::from(bounds.size.width).max(0.0);
            let height = f32::from(bounds.size.height).max(0.0);
            let ox = f32::from(bounds.origin.x);
            let oy = f32::from(bounds.origin.y);

            let cols = (width / tile).ceil() as usize;
            let rows = (height / tile).ceil() as usize;

            window.paint_quad(fill(bounds, dark_tile));
            for r in 0..rows {
                let y = oy + (r as f32) * tile;
                let h = tile.min(oy + height - y);
                if h <= 0.0 {
                    break;
                }
                for c in 0..cols {
                    if (r + c) % 2 == 0 {
                        let x = ox + (c as f32) * tile;
                        let w = tile.min(ox + width - x);
                        if w > 0.0 {
                            window.paint_quad(fill(
                                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                                light_tile,
                            ));
                        }
                    }
                }
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

// ===========================================================================
// 1. Spreadsheet Viewer (`.xlsx`, `.xls`, `.xlsb`, `.ods`)
// ===========================================================================

/// Options for [`render_spreadsheet_view`].
#[derive(Debug, Clone, Default)]
pub struct SpreadsheetViewOptions<'a> {
    pub filter: &'a str,
    pub sort: Option<(usize, bool)>,
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_spreadsheet_view`].
pub struct SpreadsheetViewCallbacks {
    pub on_select_sheet: ExtrasIndexCb,
    pub on_sort: ExtrasSortCb,
    pub on_page: ExtrasIndexCb,
    pub on_focus_filter: ExtrasClickCb,
    pub on_clear_filter: ExtrasClickCb,
    pub on_export_csv: ExtrasStringCb,
    pub on_export_json: ExtrasStringCb,
}

impl Default for SpreadsheetViewCallbacks {
    fn default() -> Self {
        Self {
            on_select_sheet: Box::new(|_, _, _| {}),
            on_sort: Box::new(|_, _, _| {}),
            on_page: Box::new(|_, _, _| {}),
            on_focus_filter: Box::new(|_, _, _| {}),
            on_clear_filter: Box::new(|_, _, _| {}),
            on_export_csv: Box::new(|csv, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(csv));
            }),
            on_export_json: Box::new(|json, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(json));
            }),
        }
    }
}

/// Render a multi-sheet spreadsheet workbook with sheet selector tabs, filter bar,
/// sortable column headers, pagination, and Export CSV / Export JSON buttons.
pub fn render_spreadsheet_view(
    view: Option<&SpreadsheetView>,
    error: Option<&str>,
    theme: &Theme,
    opts: SpreadsheetViewOptions<'_>,
    cb: SpreadsheetViewCallbacks,
) -> AnyElement {
    if let Some(err) = error {
        return empty_state_card(format!("Failed to load spreadsheet: {err}"), true, theme);
    }
    let Some(sheet) = view else {
        return empty_state_card("No spreadsheet data loaded.", false, theme);
    };

    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_select_sheet = Rc::new(cb.on_select_sheet);
    let on_sort = Rc::new(cb.on_sort);
    let on_page = Rc::new(cb.on_page);

    let csv_export = spreadsheet_to_csv(&sheet.headers, &sheet.rows);
    let json_export = spreadsheet_to_json(&sheet.headers, &sheet.rows);
    let on_export_csv = cb.on_export_csv;
    let on_export_json = cb.on_export_json;

    let can_prev = sheet.page > 0;
    let can_next = sheet.page + 1 < sheet.total_pages;
    let prev_page = sheet.page.saturating_sub(1);
    let next_page = (sheet.page + 1).min(sheet.total_pages.saturating_sub(1));

    let filtering = !opts.filter.trim().is_empty();
    let mut filter_pill = div()
        .id("sheet-filter-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .w(px(240.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if filtering {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .text_xs()
        .cursor_pointer()
        .on_click(cb.on_focus_filter)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if filtering {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .child(SharedString::from(if filtering {
                    format!("Filter: {}", opts.filter)
                } else {
                    "Filter rows...".to_string()
                })),
        );
    if filtering {
        filter_pill = filter_pill.child(
            div()
                .id("sheet-filter-clear")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_color(theme.text_muted)
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_primary))
                .on_click(cb.on_clear_filter)
                .child("×"),
        );
    }

    let prev_cb = on_page.clone();
    let next_cb = on_page;

    let mut prev_btn = div()
        .id("sheet-prev-page")
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(theme.bg_input)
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
            .on_click(move |_ev, window, cx| {
                prev_cb(prev_page, window, cx);
            });
    }

    let mut next_btn = div()
        .id("sheet-next-page")
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(theme.bg_input)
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
            .on_click(move |_ev, window, cx| {
                next_cb(next_page, window, cx);
            });
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(sheet.active_sheet_name.clone())),
                )
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(format!(
                            "{} / {} rows  ·  {} cols  ·  Page {} / {}",
                            sheet.filtered_rows,
                            sheet.total_rows,
                            sheet.total_cols,
                            sheet.page + 1,
                            sheet.total_pages
                        ))),
                )
                .child(filter_pill),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(prev_btn)
                .child(next_btn)
                .child(
                    div()
                        .id("sheet-export-csv")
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
                        .on_click(move |_ev, window, cx| {
                            on_export_csv(csv_export.clone(), window, cx);
                        })
                        .child("Export CSV"),
                )
                .child(
                    div()
                        .id("sheet-export-json")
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
                        .on_click(move |_ev, window, cx| {
                            on_export_json(json_export.clone(), window, cx);
                        })
                        .child("Export JSON"),
                ),
        );

    // Sheet selector tab bar
    let mut sheet_tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle);

    for (idx, name) in sheet.sheet_names.iter().enumerate() {
        let is_active = idx == sheet.active_sheet;
        let sel_cb = on_select_sheet.clone();
        sheet_tabs = sheet_tabs.child(
            div()
                .id(SharedString::from(format!("sheet-tab-{idx}")))
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    sel_cb(idx, window, cx);
                })
                .child(SharedString::from(name.clone())),
        );
    }

    // Column width helper (characters -> px)
    let col_px = |c_idx: usize| -> gpui::Pixels {
        let chars = sheet.col_widths.get(c_idx).copied().unwrap_or(14);
        px((chars as f32 * 7.6 + 22.0).clamp(84.0, 280.0))
    };

    let mut header_row = div()
        .flex()
        .flex_row()
        .items_center()
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border)
        .font_family(mono_font.clone())
        .child(
            div()
                .w(px(48.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("#"),
        );

    for (c_idx, col_name) in sheet.headers.iter().enumerate() {
        let sort_state = opts.sort.filter(|(c, _)| *c == c_idx);
        let arrow = match sort_state {
            Some((_, true)) => " ↑",
            Some((_, false)) => " ↓",
            None => "",
        };
        let next_sort = match sort_state {
            None => Some((c_idx, true)),
            Some((_, true)) => Some((c_idx, false)),
            Some((_, false)) => None,
        };
        let sort_cb = on_sort.clone();
        header_row = header_row.child(
            div()
                .id(SharedString::from(format!("sheet-col-{c_idx}")))
                .w(col_px(c_idx))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .border_l_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if sort_state.is_some() {
                    theme.text_accent
                } else {
                    theme.text_primary
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    sort_cb(next_sort, window, cx);
                })
                .child(SharedString::from(format!("{col_name}{arrow}"))),
        );
    }

    let mut grid = div()
        .flex()
        .flex_col()
        .min_w_full()
        .font_family(mono_font)
        .child(header_row);

    let row_base = sheet.page * sheet.page_size;
    for (r_idx, row) in sheet.rows.iter().enumerate() {
        let bg = if r_idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };
        let mut row_el = div()
            .flex()
            .flex_row()
            .items_center()
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .child(
                div()
                    .w(px(48.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(4.5))
                    .text_color(theme.text_muted)
                    .child(SharedString::from((row_base + r_idx + 1).to_string())),
            );
        for c_idx in 0..sheet.headers.len() {
            let val = row.get(c_idx).map(String::as_str).unwrap_or("");
            row_el = row_el.child(
                div()
                    .w(col_px(c_idx))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(4.5))
                    .border_l_1()
                    .border_color(theme.border_subtle)
                    .text_color(theme.text_primary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(val.to_string())),
            );
        }
        grid = grid.child(row_el);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(sheet_tabs)
        .child(
            div()
                .id("sheet-grid-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(grid),
        )
        .into_any_element()
}

// ===========================================================================
// 2. Apache Parquet Viewer (`.parquet`)
// ===========================================================================

/// Options for [`render_parquet_view`].
#[derive(Debug, Clone)]
pub struct ParquetViewOptions<'a> {
    pub show_schema: bool,
    pub font_family: Option<&'a str>,
}

impl Default for ParquetViewOptions<'static> {
    fn default() -> Self {
        Self {
            show_schema: true,
            font_family: None,
        }
    }
}

/// Interactive callbacks for [`render_parquet_view`].
pub struct ParquetViewCallbacks {
    pub on_page: ExtrasIndexCb,
    pub on_toggle_schema: ExtrasClickCb,
}

impl Default for ParquetViewCallbacks {
    fn default() -> Self {
        Self {
            on_page: Box::new(|_, _, _| {}),
            on_toggle_schema: Box::new(|_, _, _| {}),
        }
    }
}

/// Render an Apache Parquet file with schema sidebar, row-group statistics,
/// paginated data grid, and a helpful feature-disabled card when compiled without `parquet-viewer`.
pub fn render_parquet_view(
    preview: Option<&ParquetPreview>,
    error: Option<&str>,
    theme: &Theme,
    opts: ParquetViewOptions<'_>,
    cb: ParquetViewCallbacks,
) -> AnyElement {
    if !parquet_viewer_enabled() {
        return div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .size_full()
            .p(px(24.0))
            .bg(theme.bg_surface)
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child("Parquet Viewer Feature Disabled"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child("Rebuild Filepad with `--features parquet-viewer` (default) to inspect Parquet schemas and rows."),
            )
            .into_any_element();
    }

    if let Some(err) = error {
        return empty_state_card(
            format!("Failed to inspect Parquet file: {err}"),
            true,
            theme,
        );
    }
    let Some(pq) = preview else {
        return empty_state_card("No Parquet preview loaded.", false, theme);
    };

    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_page = Rc::new(cb.on_page);
    let can_prev = pq.page > 0;
    let can_next = pq.page + 1 < pq.total_pages;
    let prev_p = pq.page.saturating_sub(1);
    let next_p = (pq.page + 1).min(pq.total_pages.saturating_sub(1));

    let m = &pq.metadata;
    let compressions = if m.compressions.is_empty() {
        "UNCOMPRESSED".to_string()
    } else {
        m.compressions.join(", ")
    };

    let prev_cb = on_page.clone();
    let next_cb = on_page;

    let mut prev_btn = div()
        .id("pq-prev-page")
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(theme.bg_input)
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
            .on_click(move |_ev, window, cx| {
                prev_cb(prev_p, window, cx);
            });
    }

    let mut next_btn = div()
        .id("pq-next-page")
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(4.0))
        .text_xs()
        .bg(theme.bg_input)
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
            .on_click(move |_ev, window, cx| {
                next_cb(next_p, window, cx);
            });
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_accent)
                        .child(SharedString::from(format!("PARQUET v{}", m.version))),
                )
                .child(
                    div()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(format!(
                            "{} rows  ·  {} cols  ·  {} row groups",
                            m.num_rows, m.num_columns, m.num_row_groups
                        ))),
                )
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "{compressions}  ·  {} → {}",
                            Document::format_size_u64(m.total_uncompressed_bytes.max(0) as u64),
                            Document::format_size_u64(m.total_compressed_bytes.max(0) as u64),
                        ))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("pq-toggle-schema")
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .border_1()
                        .border_color(if opts.show_schema {
                            theme.accent
                        } else {
                            theme.border_subtle
                        })
                        .bg(if opts.show_schema {
                            theme.bg_badge
                        } else {
                            theme.bg_input
                        })
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .on_click(cb.on_toggle_schema)
                        .child("Schema"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "Page {} / {}",
                            pq.page + 1,
                            pq.total_pages
                        ))),
                )
                .child(prev_btn)
                .child(next_btn),
        );

    // Schema panel
    let mut schema_panel = div()
        .id("pq-schema-sidebar")
        .flex()
        .flex_col()
        .w(px(240.0))
        .flex_shrink_0()
        .h_full()
        .bg(theme.bg_elevated)
        .border_r_1()
        .border_color(theme.border_subtle)
        .overflow_y_scroll()
        .p(px(10.0))
        .gap(px(4.0))
        .child(
            div()
                .pb(px(6.0))
                .mb(px(2.0))
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(SharedString::from(format!("Schema ({})", pq.schema.len()))),
        );

    if let Some(ref creator) = m.created_by {
        schema_panel = schema_panel.child(
            div()
                .pb(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Writer: {}",
                    truncate_str(creator, 42)
                ))),
        );
    }

    for col in &pq.schema {
        let type_badge = match &col.logical_type {
            Some(lt) => format!("{} ({lt})", col.physical_type),
            None => col.physical_type.clone(),
        };
        schema_panel = schema_panel.child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .py(px(3.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .font_family(mono_font.clone())
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.syn_key)
                        .child(SharedString::from(col.path.clone())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.syn_type)
                        .child(SharedString::from(format!(
                            "{type_badge} · {}",
                            col.repetition
                        ))),
                ),
        );
    }

    // Data grid
    let mut header_row = div()
        .flex()
        .flex_row()
        .items_center()
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border)
        .font_family(mono_font.clone())
        .child(
            div()
                .w(px(52.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("#"),
        );

    for h in &pq.headers {
        header_row = header_row.child(
            div()
                .w(px(150.0))
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .border_l_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .overflow_hidden()
                .whitespace_nowrap()
                .child(SharedString::from(h.clone())),
        );
    }

    let mut grid = div()
        .flex()
        .flex_col()
        .min_w_full()
        .font_family(mono_font)
        .child(header_row);

    let row_base = pq.page * pq.page_size;
    for (r_idx, row) in pq.rows.iter().enumerate() {
        let bg = if r_idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };
        let mut row_el = div()
            .flex()
            .flex_row()
            .items_center()
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .child(
                div()
                    .w(px(52.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(4.5))
                    .text_color(theme.text_muted)
                    .child(SharedString::from((row_base + r_idx + 1).to_string())),
            );
        for c_idx in 0..pq.headers.len() {
            let cell = row.get(c_idx).map(String::as_str).unwrap_or("");
            row_el = row_el.child(
                div()
                    .w(px(150.0))
                    .flex_shrink_0()
                    .px(px(8.0))
                    .py(px(4.5))
                    .border_l_1()
                    .border_color(theme.border_subtle)
                    .text_color(if cell == "null" {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(cell.to_string())),
            );
        }
        grid = grid.child(row_el);
    }

    let mut body = div().flex().flex_row().flex_1().w_full().overflow_hidden();
    if opts.show_schema {
        body = body.child(schema_panel);
    }
    body = body.child(
        div()
            .id("pq-grid-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .overflow_x_scroll()
            .child(grid),
    );

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(body)
        .into_any_element()
}

// ===========================================================================
// 3. `.env` Viewer (with 1-click Mask Secrets toggle)
// ===========================================================================

/// Options for [`render_env_view`].
#[derive(Debug, Clone)]
pub struct EnvViewOptions<'a> {
    /// When `true` (default), secret-flagged values are masked for safe screen-sharing.
    pub mask_secrets: bool,
    pub font_family: Option<&'a str>,
}

impl Default for EnvViewOptions<'static> {
    fn default() -> Self {
        Self {
            mask_secrets: true,
            font_family: None,
        }
    }
}

/// Interactive callbacks for [`render_env_view`].
pub struct EnvViewCallbacks {
    pub on_toggle_mask: ExtrasClickCb,
    pub on_copy_value: ExtrasStringCb,
    pub on_jump_to_line: ExtrasIndexCb,
}

impl Default for EnvViewCallbacks {
    fn default() -> Self {
        Self {
            on_toggle_mask: Box::new(|_, _, _| {}),
            on_copy_value: Box::new(|val, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(val));
            }),
            on_jump_to_line: Box::new(|_, _, _| {}),
        }
    }
}

/// Render a `.env` file as a structured key/value table with duplicate/malformed warnings,
/// 1-click Mask Secrets toggle, and per-entry Copy Value button.
pub fn render_env_view(
    doc: &Document,
    cached: Option<&EnvDocument>,
    theme: &Theme,
    opts: EnvViewOptions<'_>,
    cb: EnvViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_copy_value = Rc::new(cb.on_copy_value);
    let on_jump_to_line = Rc::new(cb.on_jump_to_line);

    let env_doc: Cow<'_, EnvDocument> = match cached {
        Some(e) => Cow::Borrowed(e),
        None => Cow::Owned(parse_env_file(&doc.text)),
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("Environment Variables"),
                )
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(format!(
                            "{} keys  ·  {} secrets",
                            env_doc.entries.len(),
                            env_doc.secret_count
                        ))),
                )
                .when(!env_doc.duplicates.is_empty(), |el| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(0xeab30826))
                            .text_color(theme.warning)
                            .child(SharedString::from(format!(
                                "{} duplicate(s)",
                                env_doc.duplicates.len()
                            ))),
                    )
                })
                .when(!env_doc.malformed_lines.is_empty(), |el| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(rgba(0xef444426))
                            .text_color(theme.error)
                            .child(SharedString::from(format!(
                                "{} malformed",
                                env_doc.malformed_lines.len()
                            ))),
                    )
                }),
        )
        .child(
            div()
                .id("env-mask-secrets-btn")
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .border_1()
                .border_color(if opts.mask_secrets {
                    theme.accent
                } else {
                    theme.warning
                })
                .bg(if opts.mask_secrets {
                    theme.bg_badge
                } else {
                    rgba(0xeab30826)
                })
                .text_color(theme.text_primary)
                .cursor_pointer()
                .on_click(cb.on_toggle_mask)
                .child(if opts.mask_secrets {
                    "Secrets Masked (Click to Reveal)"
                } else {
                    "Secrets Visible (Click to Mask)"
                }),
        );

    let mut content = div()
        .flex()
        .flex_col()
        .w_full()
        .p(px(12.0))
        .gap(px(8.0))
        .font_family(mono_font);

    // Warnings panel for duplicates & malformed lines
    if !env_doc.duplicates.is_empty() || !env_doc.malformed_lines.is_empty() {
        let mut warns = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(10.0))
            .rounded(px(6.0))
            .bg(theme.bg_elevated)
            .border_1()
            .border_color(theme.warning);

        for (idx, dup) in env_doc.duplicates.iter().enumerate() {
            let line_list = dup
                .lines
                .iter()
                .map(|n| format!("L{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let first_line = dup.lines.last().copied().unwrap_or(1).saturating_sub(1);
            let jump_cb = on_jump_to_line.clone();
            warns = warns.child(
                div()
                    .id(SharedString::from(format!("env-dup-{idx}")))
                    .text_xs()
                    .text_color(theme.warning)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(move |_ev, window, cx| {
                        jump_cb(first_line, window, cx);
                    })
                    .child(SharedString::from(format!(
                        "Duplicate key `{}` defined at {line_list}",
                        dup.key
                    ))),
            );
        }

        for (idx, bad) in env_doc.malformed_lines.iter().enumerate() {
            let jump_line = bad.line_number.saturating_sub(1);
            let jump_cb = on_jump_to_line.clone();
            warns = warns.child(
                div()
                    .id(SharedString::from(format!("env-bad-{idx}")))
                    .text_xs()
                    .text_color(theme.error)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_click(move |_ev, window, cx| {
                        jump_cb(jump_line, window, cx);
                    })
                    .child(SharedString::from(format!(
                        "Malformed line {}: {} ({})",
                        bad.line_number,
                        bad.reason,
                        truncate_str(&bad.raw, 48)
                    ))),
            );
        }

        content = content.child(warns);
    }

    // Key/Value table
    let mut table = div()
        .flex()
        .flex_col()
        .w_full()
        .border_1()
        .border_color(theme.border_subtle)
        .rounded(px(6.0))
        .overflow_hidden()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .text_color(theme.text_muted)
                .child(div().w(px(42.0)).flex_shrink_0().child("Line"))
                .child(div().w(px(230.0)).flex_shrink_0().child("Key"))
                .child(div().flex_1().child("Value"))
                .child(div().w(px(74.0)).flex_shrink_0().child("Action")),
        );

    for (idx, entry) in env_doc.entries.iter().enumerate() {
        let display_val = if opts.mask_secrets && entry.is_secret {
            entry.masked_value.clone()
        } else {
            entry.value.clone()
        };
        let copy_cb = on_copy_value.clone();
        let raw_val = entry.value.clone();
        let bg = if idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };

        let mut key_cell = div()
            .w(px(230.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .overflow_hidden()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if entry.is_duplicate {
                        theme.warning
                    } else {
                        theme.syn_key
                    })
                    .child(SharedString::from(entry.key.clone())),
            );
        if entry.is_secret {
            key_cell = key_cell.child(
                div()
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .bg(theme.bg_badge)
                    .text_color(theme.warning)
                    .child("SEC"),
            );
        }

        table = table.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .bg(bg)
                .border_b_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .child(
                    div()
                        .w(px(42.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(entry.line_number.to_string())),
                )
                .child(key_cell)
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(if opts.mask_secrets && entry.is_secret {
                            theme.text_muted
                        } else {
                            theme.syn_string
                        })
                        .child(SharedString::from(display_val)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("env-copy-{idx}")))
                        .w(px(74.0))
                        .flex_shrink_0()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(3.0))
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_secondary)
                        .cursor_pointer()
                        .hover(|s| {
                            s.border_color(theme.border_focus)
                                .text_color(theme.text_primary)
                        })
                        .on_click(move |_ev, window, cx| {
                            copy_cb(raw_val.clone(), window, cx);
                        })
                        .child("Copy Val"),
                ),
        );
    }

    content = content.child(table);

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("env-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(content),
        )
        .into_any_element()
}

// ===========================================================================
// 4. X.509 Certificate Viewer (`.pem`, `.crt`, `.cer`, `.der`)
// ===========================================================================

/// Options for [`render_certificate_view`].
#[derive(Debug, Clone, Default)]
pub struct CertificateViewOptions<'a> {
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_certificate_view`].
pub struct CertificateViewCallbacks {
    pub on_copy_fingerprint: ExtrasStringCb,
}

impl Default for CertificateViewCallbacks {
    fn default() -> Self {
        Self {
            on_copy_fingerprint: Box::new(|fp, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(fp));
            }),
        }
    }
}

fn cert_field_row(
    label: &str,
    value: String,
    mono_font: &SharedString,
    theme: &Theme,
) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .py(px(3.0))
        .border_b_1()
        .border_color(theme.border_subtle)
        .text_xs()
        .child(
            div()
                .w(px(130.0))
                .flex_shrink_0()
                .text_color(theme.text_muted)
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .flex_1()
                .font_family(mono_font.clone())
                .text_color(theme.text_primary)
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

/// Render an X.509 certificate (single or PEM chain) with subject, issuer, serial, SANs,
/// validity dates, color-coded days-remaining badge, and SHA-256 fingerprint copy button.
pub fn render_certificate_view(
    doc: &Document,
    cached: Option<&[X509CertInfo]>,
    theme: &Theme,
    opts: CertificateViewOptions<'_>,
    cb: CertificateViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_copy_fp = Rc::new(cb.on_copy_fingerprint);

    let certs: Cow<'_, [X509CertInfo]> = match cached {
        Some(slice) => Cow::Borrowed(slice),
        None => {
            let raw: &[u8] = if let Some(ref mem) = doc.in_memory_bytes {
                mem.as_slice()
            } else if !doc.raw_bytes.is_empty() {
                &doc.raw_bytes
            } else {
                doc.text.as_bytes()
            };
            match inspect_x509_chain(raw) {
                Ok(list) => Cow::Owned(list),
                Err(err) => {
                    return empty_state_card(
                        format!("Unable to parse X.509 certificate: {err}"),
                        true,
                        theme,
                    );
                }
            }
        }
    };

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child("X.509 Certificate Inspector"),
        )
        .child(
            div()
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!(
                    "{} certificate{}",
                    certs.len(),
                    if certs.len() == 1 { "" } else { "s" }
                ))),
        );

    let mut list = div().flex().flex_col().w_full().p(px(14.0)).gap(px(14.0));

    for (idx, cert) in certs.iter().enumerate() {
        let (status_color, status_bg) = if cert.is_expired || cert.is_not_yet_valid {
            (theme.error, rgba(0xef444426))
        } else if cert.days_remaining <= 30 {
            (theme.warning, rgba(0xeab30826))
        } else {
            (theme.success, rgba(0x22c55e24))
        };

        let key_desc = match cert.public_key_bits {
            Some(bits) => format!("{} ({bits} bits)", cert.public_key_algorithm),
            None => cert.public_key_algorithm.clone(),
        };

        let fp_copy = cert.sha256_fingerprint.clone();
        let copy_cb = on_copy_fp.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .w_full()
            .p(px(14.0))
            .gap(px(6.0))
            .rounded(px(8.0))
            .bg(theme.bg_elevated)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .pb(px(8.0))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .child(SharedString::from(format!(
                                        "Certificate #{} · v{}",
                                        idx + 1,
                                        cert.version
                                    ))),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(4.0))
                                    .bg(theme.bg_badge)
                                    .text_xs()
                                    .text_color(if cert.is_ca {
                                        theme.syn_keyword
                                    } else {
                                        theme.text_accent
                                    })
                                    .child(if cert.is_ca { "CA" } else { "Leaf" }),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(10.0))
                            .bg(status_bg)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(status_color)
                            .child(SharedString::from(cert.validity_status.clone())),
                    ),
            )
            .child(cert_field_row(
                "Subject",
                cert.subject.clone(),
                &mono_font,
                theme,
            ))
            .child(cert_field_row(
                "Issuer",
                cert.issuer.clone(),
                &mono_font,
                theme,
            ))
            .child(cert_field_row(
                "Serial Number",
                cert.serial_hex.clone(),
                &mono_font,
                theme,
            ))
            .child(cert_field_row(
                "Valid From",
                cert.not_before.clone(),
                &mono_font,
                theme,
            ))
            .child(cert_field_row(
                "Valid Until",
                cert.not_after.clone(),
                &mono_font,
                theme,
            ))
            .child(cert_field_row("Public Key", key_desc, &mono_font, theme))
            .child(cert_field_row(
                "Signature Alg",
                cert.signature_algorithm.clone(),
                &mono_font,
                theme,
            ));

        if !cert.sans.is_empty() {
            let mut chips = div().flex().flex_row().flex_wrap().flex_1().gap(px(5.0));
            for san in &cert.sans {
                chips = chips.child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(san.clone())),
                );
            }
            card = card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .py(px(4.0))
                    .border_b_1()
                    .border_color(theme.border_subtle)
                    .text_xs()
                    .child(
                        div()
                            .w(px(130.0))
                            .flex_shrink_0()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(format!("SANs ({})", cert.sans.len()))),
                    )
                    .child(chips),
            );
        }

        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .pt(px(4.0))
                .text_xs()
                .child(
                    div()
                        .w(px(130.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted)
                        .child("SHA-256"),
                )
                .child(
                    div()
                        .flex_1()
                        .font_family(mono_font.clone())
                        .text_color(theme.text_secondary)
                        .overflow_hidden()
                        .child(SharedString::from(cert.sha256_fingerprint.clone())),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cert-copy-fp-{idx}")))
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_click(move |_ev, window, cx| {
                            copy_cb(fp_copy.clone(), window, cx);
                        })
                        .child("Copy SHA-256"),
                ),
        );

        list = list.child(card);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("cert-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(list),
        )
        .into_any_element()
}

// ===========================================================================
// 5. HAR HTTP Archive Viewer (`.har`)
// ===========================================================================

/// Options for [`render_har_view`].
#[derive(Debug, Clone, Default)]
pub struct HarViewOptions<'a> {
    pub selected_index: Option<usize>,
    pub filter: &'a str,
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_har_view`].
pub struct HarViewCallbacks {
    pub on_select_entry: ExtrasIndexCb,
    pub on_copy_curl: ExtrasStringCb,
    pub on_focus_filter: ExtrasClickCb,
    pub on_clear_filter: ExtrasClickCb,
}

impl Default for HarViewCallbacks {
    fn default() -> Self {
        Self {
            on_select_entry: Box::new(|_, _, _| {}),
            on_copy_curl: Box::new(|curl, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(curl));
            }),
            on_focus_filter: Box::new(|_, _, _| {}),
            on_clear_filter: Box::new(|_, _, _| {}),
        }
    }
}

fn http_status_color(status: u16, theme: &Theme) -> Rgba {
    match status {
        200..=299 => theme.success,
        300..=399 => theme.info,
        400..=499 => theme.warning,
        500..=599 => theme.error,
        _ => theme.text_muted,
    }
}

fn http_method_color(method: &str, theme: &Theme) -> Rgba {
    match method.to_ascii_uppercase().as_str() {
        "GET" => theme.info,
        "POST" => theme.success,
        "PUT" | "PATCH" => theme.warning,
        "DELETE" => theme.error,
        _ => theme.syn_keyword,
    }
}

fn render_har_detail(
    entry: &HarEntry,
    mono_font: &SharedString,
    theme: &Theme,
    on_copy_curl: ExtrasStringRc,
) -> AnyElement {
    let curl_cmd = har_entry_to_curl(entry);
    let mut detail = div()
        .id("har-detail-pane")
        .flex()
        .flex_col()
        .h(px(260.0))
        .flex_shrink_0()
        .bg(theme.bg_elevated)
        .border_t_1()
        .border_color(theme.border)
        .overflow_y_scroll()
        .p(px(12.0))
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(mono_font.clone())
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(format!(
                            "{} {} ({} {})",
                            entry.method, entry.url, entry.status, entry.status_text
                        ))),
                )
                .child(
                    div()
                        .id("har-copy-curl-btn")
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.accent)
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .on_click(move |_ev, window, cx| {
                            on_copy_curl(curl_cmd.clone(), window, cx);
                        })
                        .child("Copy as cURL"),
                ),
        );

    let mut headers_row = div()
        .flex()
        .flex_row()
        .gap(px(16.0))
        .w_full()
        .font_family(mono_font.clone());

    let mut req_col = div().flex().flex_col().flex_1().gap(px(2.0)).child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text_secondary)
            .child(SharedString::from(format!(
                "Request Headers ({})",
                entry.request_headers.len()
            ))),
    );
    for (k, v) in entry.request_headers.iter().take(20) {
        req_col = req_col.child(
            div()
                .text_xs()
                .text_color(theme.text_primary)
                .child(SharedString::from(format!("{k}: {}", truncate_str(v, 90)))),
        );
    }

    let mut res_col = div().flex().flex_col().flex_1().gap(px(2.0)).child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.text_secondary)
            .child(SharedString::from(format!(
                "Response Headers ({})",
                entry.response_headers.len()
            ))),
    );
    for (k, v) in entry.response_headers.iter().take(20) {
        res_col = res_col.child(
            div()
                .text_xs()
                .text_color(theme.text_primary)
                .child(SharedString::from(format!("{k}: {}", truncate_str(v, 90)))),
        );
    }

    headers_row = headers_row.child(req_col).child(res_col);
    detail = detail.child(headers_row);

    if let Some(ref req_body) = entry.request_body {
        detail = detail.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_secondary)
                        .child("Request Body"),
                )
                .child(
                    div()
                        .p(px(8.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_app)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.syn_string)
                        .child(SharedString::from(truncate_str(req_body, 1_500))),
                ),
        );
    }

    if let Some(ref res_body) = entry.response_body {
        detail = detail.child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_secondary)
                        .child("Response Body"),
                )
                .child(
                    div()
                        .p(px(8.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_app)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(truncate_str(res_body, 2_000))),
                ),
        );
    }

    detail.into_any_element()
}

/// Render an HTTP Archive (`.har`) request table with method/status badges, host/path,
/// size, visual timing bars, selected entry headers/body inspector, and Copy as cURL.
pub fn render_har_view(
    doc: &Document,
    cached: Option<&HarArchive>,
    theme: &Theme,
    opts: HarViewOptions<'_>,
    cb: HarViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_select = Rc::new(cb.on_select_entry);
    let on_copy_curl = Rc::new(cb.on_copy_curl);

    let archive: Cow<'_, HarArchive> = match cached {
        Some(a) => Cow::Borrowed(a),
        None => match parse_har(&doc.text) {
            Ok(a) => Cow::Owned(a),
            Err(err) => {
                return empty_state_card(format!("Invalid HAR archive: {err}"), true, theme);
            }
        },
    };

    let query = opts.filter.trim().to_ascii_lowercase();
    let filtering = !query.is_empty();
    let visible: Vec<&HarEntry> = archive
        .entries
        .iter()
        .filter(|e| {
            !filtering
                || e.url.to_ascii_lowercase().contains(&query)
                || e.method.to_ascii_lowercase().contains(&query)
                || e.status.to_string().contains(&query)
                || e.mime_type.to_ascii_lowercase().contains(&query)
        })
        .collect();

    let max_time = visible.iter().map(|e| e.time_ms).fold(1.0f64, f64::max);

    let mut filter_pill = div()
        .id("har-filter-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .w(px(250.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if filtering {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .text_xs()
        .cursor_pointer()
        .on_click(cb.on_focus_filter)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if filtering {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .child(SharedString::from(if filtering {
                    format!("Filter: {}", opts.filter)
                } else {
                    "Filter URL, method, status...".to_string()
                })),
        );
    if filtering {
        filter_pill = filter_pill.child(
            div()
                .id("har-filter-clear")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_color(theme.text_muted)
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_primary))
                .on_click(cb.on_clear_filter)
                .child("×"),
        );
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(format!("HAR v{}", archive.version))),
                )
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(format!(
                            "{} requests  ·  {}  ·  {:.0} ms total",
                            archive.entries.len(),
                            Document::format_size_u64(archive.total_size_bytes.max(0) as u64),
                            archive.total_time_ms
                        ))),
                )
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(archive.creator.clone())),
                ),
        )
        .child(filter_pill);

    let col_header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.text_muted)
        .child(div().w(px(58.0)).flex_shrink_0().child("Method"))
        .child(div().w(px(54.0)).flex_shrink_0().child("Status"))
        .child(div().w(px(180.0)).flex_shrink_0().child("Host"))
        .child(div().flex_1().child("Path"))
        .child(div().w(px(76.0)).flex_shrink_0().child("Size"))
        .child(div().w(px(130.0)).flex_shrink_0().child("Timing"));

    let selected_idx = opts
        .selected_index
        .or_else(|| visible.first().map(|e| e.index));

    let mut rows = div()
        .flex()
        .flex_col()
        .w_full()
        .font_family(mono_font.clone());

    for (row_i, entry) in visible.iter().enumerate() {
        let is_selected = selected_idx == Some(entry.index);
        let bg = if is_selected {
            theme.bg_selection
        } else if row_i % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };
        let bar_w = ((entry.time_ms / max_time) * 64.0).clamp(2.0, 64.0) as f32;
        let sel_cb = on_select.clone();
        let entry_idx = entry.index;

        rows = rows.child(
            div()
                .id(SharedString::from(format!("har-row-{entry_idx}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(5.0))
                .bg(bg)
                .border_b_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .cursor_pointer()
                .hover(|s| {
                    if is_selected {
                        s.bg(theme.bg_selection)
                    } else {
                        s.bg(theme.hover_bg)
                    }
                })
                .on_click(move |_ev, window, cx| {
                    sel_cb(entry_idx, window, cx);
                })
                .child(
                    div()
                        .w(px(58.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::BOLD)
                        .text_color(http_method_color(&entry.method, theme))
                        .child(SharedString::from(entry.method.clone())),
                )
                .child(
                    div()
                        .w(px(54.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(http_status_color(entry.status, theme))
                        .child(SharedString::from(entry.status.to_string())),
                )
                .child(
                    div()
                        .w(px(180.0))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(entry.host.clone())),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(entry.path.clone())),
                )
                .child(
                    div()
                        .w(px(76.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(Document::format_size_u64(
                            entry.size_bytes.max(0) as u64,
                        ))),
                )
                .child(
                    div()
                        .w(px(130.0))
                        .flex_shrink_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(64.0))
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(theme.bg_badge)
                                .overflow_hidden()
                                .child(div().w(px(bar_w)).h_full().bg(theme.accent)),
                        )
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(format!("{:.0}ms", entry.time_ms))),
                        ),
                ),
        );
    }

    let selected_entry = selected_idx.and_then(|i| archive.entries.get(i));

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(col_header)
        .child(
            div()
                .id("har-table-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(rows),
        );

    if let Some(sel) = selected_entry {
        root = root.child(render_har_detail(sel, &mono_font, theme, on_copy_curl));
    }

    root.into_any_element()
}

// ===========================================================================
// 6. Jupyter Notebook Viewer (`.ipynb`)
// ===========================================================================

/// Options for [`render_notebook_view`].
#[derive(Debug, Clone, Default)]
pub struct NotebookViewOptions<'a> {
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_notebook_view`].
pub struct NotebookViewCallbacks {
    pub on_copy_code: ExtrasStringCb,
}

impl Default for NotebookViewCallbacks {
    fn default() -> Self {
        Self {
            on_copy_code: Box::new(|code, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(code));
            }),
        }
    }
}

fn render_notebook_markdown_cell(
    source: &str,
    mono_font: &SharedString,
    theme: &Theme,
) -> AnyElement {
    let parsed = parse_markdown_document(source);
    let mut col = div().flex().flex_col().gap(px(6.0));
    for block in parsed.blocks {
        let el = match block {
            RichMarkdownBlock::Heading { level, text, .. } => {
                let mut h = match level {
                    1 => div().text_xl().font_weight(FontWeight::BOLD),
                    2 => div().text_lg().font_weight(FontWeight::SEMIBOLD),
                    _ => div().text_base().font_weight(FontWeight::SEMIBOLD),
                };
                h = h.text_color(theme.text_primary);
                h.child(SharedString::from(text)).into_any_element()
            }
            RichMarkdownBlock::Paragraph { text, .. } => div()
                .text_sm()
                .text_color(theme.text_primary)
                .child(SharedString::from(text))
                .into_any_element(),
            RichMarkdownBlock::List { items, .. } => {
                let mut ul = div().flex().flex_col().gap(px(2.0));
                for item in items {
                    let prefix = item
                        .ordered_index
                        .map(|n| format!("{n}. "))
                        .unwrap_or_else(|| "• ".to_string());
                    ul = ul.child(
                        div()
                            .pl(px(10.0 + item.depth as f32 * 14.0))
                            .text_sm()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(format!("{prefix}{}", item.text))),
                    );
                }
                ul.into_any_element()
            }
            RichMarkdownBlock::CodeBlock { code, .. } => div()
                .p(px(8.0))
                .rounded(px(4.0))
                .bg(theme.bg_app)
                .font_family(mono_font.clone())
                .text_xs()
                .text_color(theme.syn_string)
                .child(SharedString::from(code))
                .into_any_element(),
            RichMarkdownBlock::Blockquote { lines, .. }
            | RichMarkdownBlock::Callout { lines, .. } => div()
                .pl(px(10.0))
                .border_l_2()
                .border_color(theme.accent)
                .text_sm()
                .text_color(theme.text_secondary)
                .child(SharedString::from(lines.join("\n")))
                .into_any_element(),
            RichMarkdownBlock::HorizontalRule => div()
                .w_full()
                .h(px(1.0))
                .bg(theme.border)
                .into_any_element(),
            RichMarkdownBlock::Table { headers, rows, .. } => div()
                .p(px(6.0))
                .rounded(px(4.0))
                .bg(theme.bg_app)
                .font_family(mono_font.clone())
                .text_xs()
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!(
                    "{} ({} rows)",
                    headers.join(" | "),
                    rows.len()
                )))
                .into_any_element(),
            RichMarkdownBlock::Image { alt, src, .. } => div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!("IMG {alt} ({src})")))
                .into_any_element(),
            RichMarkdownBlock::FootnoteDefinition { label, text, .. } => div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!("[^{label}]: {text}")))
                .into_any_element(),
        };
        col = col.child(el);
    }
    col.into_any_element()
}

/// Render a Jupyter Notebook (`.ipynb`) with kernel badge and ordered Markdown, Code, and Output cells.
pub fn render_notebook_view(
    doc: &Document,
    cached: Option<&NotebookDocument>,
    theme: &Theme,
    opts: NotebookViewOptions<'_>,
    cb: NotebookViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_copy_code = Rc::new(cb.on_copy_code);

    let nb: Cow<'_, NotebookDocument> = match cached {
        Some(n) => Cow::Borrowed(n),
        None => match parse_ipynb(&doc.text) {
            Ok(n) => Cow::Owned(n),
            Err(err) => {
                return empty_state_card(format!("Invalid Jupyter Notebook: {err}"), true, theme);
            }
        },
    };

    let code_count = nb
        .cells
        .iter()
        .filter(|c| c.kind == NotebookCellKind::Code)
        .count();
    let md_count = nb
        .cells
        .iter()
        .filter(|c| c.kind == NotebookCellKind::Markdown)
        .count();

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_accent)
                        .child(SharedString::from(format!(
                            "Kernel: {}",
                            nb.kernel_display_name
                        ))),
                )
                .child(
                    div()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(format!(
                            "{} cells ({code_count} code, {md_count} markdown)",
                            nb.cells.len()
                        ))),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "{} · nbformat {}.{}",
                    nb.language, nb.nbformat, nb.nbformat_minor
                ))),
        );

    let mut cells_col = div().flex().flex_col().w_full().p(px(16.0)).gap(px(12.0));

    for cell in &nb.cells {
        match cell.kind {
            NotebookCellKind::Markdown => {
                cells_col = cells_col.child(
                    div()
                        .w_full()
                        .p(px(12.0))
                        .rounded(px(6.0))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .child(render_notebook_markdown_cell(
                            &cell.source,
                            &mono_font,
                            theme,
                        )),
                );
            }
            NotebookCellKind::Raw => {
                cells_col = cells_col.child(
                    div()
                        .w_full()
                        .p(px(10.0))
                        .rounded(px(6.0))
                        .bg(theme.bg_app)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(cell.source.clone())),
                );
            }
            NotebookCellKind::Code => {
                let exec_lbl = cell
                    .execution_count
                    .map(|n| format!("In [{n}]:"))
                    .unwrap_or_else(|| "In [ ]:".to_string());
                let copy_cb = on_copy_code.clone();
                let src_copy = cell.source.clone();

                let lines = split_lines_cr_aware(&cell.source);
                let tokenized = tokenize_lines_stateful(&lines, &nb.language);
                let mut code_lines = div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .p(px(10.0))
                    .font_family(mono_font.clone());
                for (line, (spans, _)) in lines.iter().zip(tokenized.iter()) {
                    let mut row = div().flex().flex_row().whitespace_nowrap().text_xs();
                    if spans.is_empty() {
                        row = row.child(" ");
                    } else {
                        for sp in spans {
                            row = row.child(
                                div()
                                    .text_color(token_color(sp.kind, theme))
                                    .whitespace_nowrap()
                                    .child(SharedString::from(sp.text(line).to_string())),
                            );
                        }
                    }
                    code_lines = code_lines.child(row);
                }

                let mut card = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .rounded(px(6.0))
                    .bg(theme.bg_app)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .px(px(10.0))
                            .py(px(4.0))
                            .bg(theme.bg_elevated)
                            .border_b_1()
                            .border_color(theme.border_subtle)
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_accent)
                                    .child(SharedString::from(exec_lbl)),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("nb-copy-{}", cell.index)))
                                    .px(px(6.0))
                                    .py(px(1.5))
                                    .rounded(px(3.0))
                                    .text_xs()
                                    .bg(theme.bg_input)
                                    .border_1()
                                    .border_color(theme.border_subtle)
                                    .text_color(theme.text_secondary)
                                    .cursor_pointer()
                                    .hover(|s| {
                                        s.border_color(theme.border_focus)
                                            .text_color(theme.text_primary)
                                    })
                                    .on_click(move |_ev, window, cx| {
                                        copy_cb(src_copy.clone(), window, cx);
                                    })
                                    .child("Copy"),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("nb-code-scroll-{}", cell.index)))
                            .overflow_x_scroll()
                            .child(code_lines),
                    );

                if !cell.outputs.is_empty() {
                    let mut out_box = div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .p(px(10.0))
                        .bg(theme.bg_surface)
                        .border_t_1()
                        .border_color(theme.border_subtle)
                        .font_family(mono_font.clone());

                    for output in &cell.outputs {
                        match output {
                            NotebookOutput::Stream { name, text } => {
                                out_box = out_box.child(
                                    div()
                                        .text_xs()
                                        .text_color(if name == "stderr" {
                                            theme.warning
                                        } else {
                                            theme.text_secondary
                                        })
                                        .child(SharedString::from(truncate_str(text, 4_000))),
                                );
                            }
                            NotebookOutput::Text { text } => {
                                out_box = out_box.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.text_primary)
                                        .child(SharedString::from(truncate_str(text, 4_000))),
                                );
                            }
                            NotebookOutput::Image {
                                mime_type,
                                base64_data,
                            } => {
                                if let Ok(bytes) = base64_decode(base64_data)
                                    && let Some(fmt) = detect_gpui_image_format(&bytes, None, None)
                                {
                                    let src =
                                        ImageSource::Image(Arc::new(Image::from_bytes(fmt, bytes)));
                                    out_box = out_box.child(
                                        img(src)
                                            .max_w_full()
                                            .max_h(px(360.0))
                                            .object_fit(ObjectFit::Contain),
                                    );
                                } else {
                                    out_box = out_box.child(
                                        div().text_xs().text_color(theme.text_muted).child(
                                            SharedString::from(format!(
                                                "[Embedded {mime_type} image]"
                                            )),
                                        ),
                                    );
                                }
                            }
                            NotebookOutput::Error {
                                ename,
                                evalue,
                                traceback,
                            } => {
                                let mut err_col = div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .p(px(8.0))
                                    .rounded(px(4.0))
                                    .bg(rgba(0xef44441c))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme.error)
                                            .child(SharedString::from(format!(
                                                "{ename}: {evalue}"
                                            ))),
                                    );
                                if !traceback.is_empty() {
                                    err_col = err_col.child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.text_secondary)
                                            .child(SharedString::from(traceback.join("\n"))),
                                    );
                                }
                                out_box = out_box.child(err_col);
                            }
                        }
                    }
                    card = card.child(out_box);
                }

                cells_col = cells_col.child(card);
            }
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("notebook-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(cells_col),
        )
        .into_any_element()
}

// ===========================================================================
// 7. SVG Vector Graphics Viewer (`.svg`)
// ===========================================================================

/// Preview backdrop style for [`render_svg_view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SvgBackdrop {
    #[default]
    Checkerboard,
    Dark,
    Light,
}

impl SvgBackdrop {
    pub fn label(self) -> &'static str {
        match self {
            Self::Checkerboard => "Checker",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// Options for [`render_svg_view`].
#[derive(Debug, Clone, Default)]
pub struct SvgViewOptions<'a> {
    pub backdrop: SvgBackdrop,
    pub zoom: Option<f32>,
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_svg_view`].
pub struct SvgViewCallbacks {
    pub on_backdrop: ExtrasBackdropCb,
    pub on_zoom: ExtrasZoomCb,
}

impl Default for SvgViewCallbacks {
    fn default() -> Self {
        Self {
            on_backdrop: Box::new(|_, _, _| {}),
            on_zoom: Box::new(|_, _, _| {}),
        }
    }
}

/// Extract `(width, height)` in pixels from an `<svg ...>` root tag (`width`/`height` or `viewBox`).
pub fn extract_svg_dimensions(svg_text: &str) -> Option<(f32, f32)> {
    let lower = svg_text.to_ascii_lowercase();
    let tag_start = lower.find("<svg")?;
    let tag_end_rel = svg_text[tag_start..].find('>')?;
    let tag = &svg_text[tag_start..tag_start + tag_end_rel];

    let parse_attr = |name: &str| -> Option<String> {
        let needle = format!("{name}=");
        let pos = tag.to_ascii_lowercase().find(&needle)?;
        let rest = tag[pos + needle.len()..].trim_start();
        let quote = rest.as_bytes().first().copied()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let inner = &rest[1..];
        let end = inner.find(quote as char)?;
        Some(inner[..end].trim().to_string())
    };

    let parse_len = |raw: &str| -> Option<f32> {
        let cleaned = raw
            .trim()
            .trim_end_matches("px")
            .trim_end_matches("pt")
            .trim();
        let v: f32 = cleaned.parse().ok()?;
        (v > 0.0 && v.is_finite()).then_some(v)
    };

    if let (Some(w_raw), Some(h_raw)) = (parse_attr("width"), parse_attr("height"))
        && let (Some(w), Some(h)) = (parse_len(&w_raw), parse_len(&h_raw))
    {
        return Some((w, h));
    }

    if let Some(vb) = parse_attr("viewbox") {
        let nums: Vec<f32> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
            return Some((nums[2], nums[3]));
        }
    }

    None
}

/// Render an SVG document natively via GPUI `svg().data(...)` with Dark/Light/Checkerboard
/// backdrop toggle, dimensions display, and zoom controls.
pub fn render_svg_view(
    doc: &Document,
    theme: &Theme,
    opts: SvgViewOptions<'_>,
    cb: SvgViewCallbacks,
) -> AnyElement {
    let svg_bytes = doc.text.as_bytes();
    if svg_bytes.is_empty() {
        return empty_state_card("SVG document is empty.", false, theme);
    }

    let dims = extract_svg_dimensions(&doc.text);
    let dim_text = match dims {
        Some((w, h)) => format!("{w:.0} × {h:.0} px"),
        None => "Vector SVG".to_string(),
    };

    let on_backdrop = Rc::new(cb.on_backdrop);
    let on_zoom = Rc::new(cb.on_zoom);

    let mut controls = div().flex().flex_row().items_center().gap(px(4.0));
    for bd in [
        SvgBackdrop::Checkerboard,
        SvgBackdrop::Dark,
        SvgBackdrop::Light,
    ] {
        let is_active = opts.backdrop == bd;
        let bd_cb = on_backdrop.clone();
        controls = controls.child(
            div()
                .id(SharedString::from(format!("svg-bd-{}", bd.label())))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    bd_cb(bd, window, cx);
                })
                .child(bd.label()),
        );
    }

    for (label, value) in [
        ("Fit", None),
        ("50%", Some(0.5f32)),
        ("100%", Some(1.0)),
        ("200%", Some(2.0)),
    ] {
        let is_active = match (opts.zoom, value) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 0.01,
            _ => false,
        };
        let z_cb = on_zoom.clone();
        controls = controls.child(
            div()
                .id(SharedString::from(format!("svg-zoom-{label}")))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    z_cb(value, window, cx);
                })
                .child(label),
        );
    }

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_accent)
                        .child("SVG"),
                )
                .child(
                    div()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(dim_text)),
                )
                .child(div().text_color(theme.text_muted).child(SharedString::from(
                    Document::format_size_u64(svg_bytes.len() as u64),
                ))),
        )
        .child(controls);

    let (base_w, base_h) = dims.unwrap_or((320.0, 320.0));
    let scale = opts.zoom.unwrap_or(1.0);
    let render_w = (base_w * scale).clamp(24.0, 2400.0);
    let render_h = (base_h * scale).clamp(24.0, 2400.0);

    let fg_tint = match opts.backdrop {
        SvgBackdrop::Light => rgb(0x181a1f),
        SvgBackdrop::Dark => rgb(0xf0f2f5),
        SvgBackdrop::Checkerboard => theme.text_primary,
    };

    let svg_el = svg()
        .data(svg_bytes)
        .w(px(render_w))
        .h(px(render_h))
        .text_color(fg_tint);

    let mut stage = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(theme.border_subtle)
        .overflow_hidden();

    stage = match opts.backdrop {
        SvgBackdrop::Checkerboard => stage.child(build_checkerboard_backdrop(theme.kind.is_dark())),
        SvgBackdrop::Dark => stage.bg(rgb(0x111317)),
        SvgBackdrop::Light => stage.bg(rgb(0xffffff)),
    };
    stage = stage.child(svg_el);

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("svg-preview-scroll")
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .p(px(20.0))
                .bg(theme.bg_app)
                .child(stage),
        )
        .into_any_element()
}

// ===========================================================================
// 8. Offline Dev Utility Drawer (Smart-Detect JWT/Base64/URL/Epoch/X.509/SHA-256/Hex/UUID)
// ===========================================================================

/// Active inspector tab inside [`render_devtools_drawer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DevToolTab {
    #[default]
    Auto,
    Jwt,
    Base64,
    Url,
    Epoch,
    X509,
    Sha256,
    Hex,
    Uuid,
}

impl DevToolTab {
    pub const ALL: [DevToolTab; 9] = [
        Self::Auto,
        Self::Jwt,
        Self::Base64,
        Self::Url,
        Self::Epoch,
        Self::X509,
        Self::Sha256,
        Self::Hex,
        Self::Uuid,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Jwt => "JWT",
            Self::Base64 => "Base64",
            Self::Url => "URL",
            Self::Epoch => "Epoch",
            Self::X509 => "X.509",
            Self::Sha256 => "SHA-256",
            Self::Hex => "Hex",
            Self::Uuid => "UUID",
        }
    }

    pub fn from_detected(kind: DetectedPayloadKind) -> Self {
        match kind {
            DetectedPayloadKind::Jwt => Self::Jwt,
            DetectedPayloadKind::PemCertificate => Self::X509,
            DetectedPayloadKind::Uuid => Self::Uuid,
            DetectedPayloadKind::UnixTimestamp => Self::Epoch,
            DetectedPayloadKind::UrlEncoded => Self::Url,
            DetectedPayloadKind::Base64 => Self::Base64,
            DetectedPayloadKind::Hex => Self::Hex,
        }
    }
}

/// Options for [`render_devtools_drawer`].
#[derive(Debug, Clone, Default)]
pub struct DevToolsDrawerOptions<'a> {
    pub active_tab: DevToolTab,
    pub font_family: Option<&'a str>,
}

/// Interactive callbacks for [`render_devtools_drawer`].
pub struct DevToolsDrawerCallbacks {
    pub on_select_tab: ExtrasDevTabCb,
    pub on_copy_result: ExtrasStringCb,
    pub on_focus_input: ExtrasClickCb,
    pub on_close: ExtrasClickCb,
}

impl Default for DevToolsDrawerCallbacks {
    fn default() -> Self {
        Self {
            on_select_tab: Box::new(|_, _, _| {}),
            on_copy_result: Box::new(|out, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(out));
            }),
            on_focus_input: Box::new(|_, _, _| {}),
            on_close: Box::new(|_, _, _| {}),
        }
    }
}

fn evaluate_devtool(tab: DevToolTab, input: &str) -> (String, String, Option<(String, bool)>) {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return (
            "Waiting for input".to_string(),
            "Select text in any editor or paste a JWT, Base64 string, URL, Unix timestamp, PEM certificate, Hex bytes, or UUID.".to_string(),
            None,
        );
    }

    match tab {
        DevToolTab::Auto => {
            let hits = detect_dev_payload(trimmed);
            if let Some(best) = hits.first() {
                (
                    format!("{} ({}% confidence)", best.label, best.confidence),
                    best.decoded_preview.clone(),
                    Some((best.summary.clone(), true)),
                )
            } else {
                let digest = sha256_hex(trimmed.as_bytes());
                let b64 = base64_encode(trimmed.as_bytes());
                (
                    "Plain Text".to_string(),
                    format!(
                        "SHA-256: {digest}\nBase64:  {b64}\nURL:     {}",
                        url_encode(trimmed)
                    ),
                    None,
                )
            }
        }
        DevToolTab::Jwt => match decode_jwt(trimmed) {
            Ok(jwt) => {
                let (badge, ok) = match &jwt.expiry_status {
                    JwtExpiryStatus::Valid { human, .. } => (human.clone(), true),
                    JwtExpiryStatus::Expired { human, .. } => (human.clone(), false),
                    JwtExpiryStatus::NotYetValid { human, .. } => (human.clone(), false),
                    JwtExpiryStatus::NoExpiry => ("No exp claim".to_string(), true),
                };
                let body = format!(
                    "Header:\n{}\n\nPayload:\n{}\n\nSignature (base64url):\n{}",
                    jwt.header_json, jwt.payload_json, jwt.signature_b64
                );
                ("JWT Decoded (Offline)".to_string(), body, Some((badge, ok)))
            }
            Err(err) => (
                "JWT Error".to_string(),
                err,
                Some(("Invalid JWT".to_string(), false)),
            ),
        },
        DevToolTab::Base64 => match base64_decode(trimmed) {
            Ok(bytes) => {
                let text = match String::from_utf8(bytes.clone()) {
                    Ok(s) => s,
                    Err(_) => format!(
                        "({} binary bytes)\nHex: {}",
                        bytes.len(),
                        bytes
                            .iter()
                            .take(64)
                            .map(|b| format!("{b:02X}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                };
                (
                    format!("Base64 Decoded ({} bytes)", bytes.len()),
                    text,
                    Some(("Valid Base64".to_string(), true)),
                )
            }
            Err(_) => {
                let encoded = base64_encode(trimmed.as_bytes());
                (
                    "Base64 Encoded".to_string(),
                    encoded,
                    Some(("Encoded UTF-8 → Base64".to_string(), true)),
                )
            }
        },
        DevToolTab::Url => {
            if trimmed.contains('%') {
                match url_decode(trimmed) {
                    Ok(dec) => (
                        "URL Decoded".to_string(),
                        dec,
                        Some(("Decoded".to_string(), true)),
                    ),
                    Err(e) => (
                        "URL Decode Error".to_string(),
                        e,
                        Some(("Error".to_string(), false)),
                    ),
                }
            } else {
                (
                    "URL Encoded".to_string(),
                    url_encode(trimmed),
                    Some(("Encoded".to_string(), true)),
                )
            }
        }
        DevToolTab::Epoch => {
            if let Ok(num) = trimmed.parse::<i64>() {
                let (secs, unit) = if trimmed.len() >= 13 {
                    (num / 1000, "milliseconds")
                } else {
                    (num, "seconds")
                };
                let iso = epoch_to_iso8601_utc(secs);
                (
                    format!("Unix Epoch ({unit})"),
                    format!(
                        "ISO-8601 UTC: {iso}\nUnix Seconds: {secs}\nUnix Millis:  {}",
                        secs.saturating_mul(1000)
                    ),
                    Some((iso, true)),
                )
            } else {
                match iso8601_utc_to_epoch(trimmed) {
                    Ok(secs) => (
                        "ISO-8601 → Unix Epoch".to_string(),
                        format!(
                            "Unix Seconds: {secs}\nUnix Millis:  {}",
                            secs.saturating_mul(1000)
                        ),
                        Some((format!("{secs}s"), true)),
                    ),
                    Err(e) => (
                        "Timestamp Error".to_string(),
                        e,
                        Some(("Invalid".to_string(), false)),
                    ),
                }
            }
        }
        DevToolTab::X509 => match inspect_x509_chain(trimmed.as_bytes()) {
            Ok(certs) if !certs.is_empty() => {
                let c = &certs[0];
                let ok = !c.is_expired && !c.is_not_yet_valid;
                let out = format!(
                    "Subject: {}\nIssuer:  {}\nSerial:  {}\nValid:   {} → {}\nSANs:    {}\nSHA-256: {}",
                    c.subject,
                    c.issuer,
                    c.serial_hex,
                    c.not_before,
                    c.not_after,
                    if c.sans.is_empty() {
                        "none".to_string()
                    } else {
                        c.sans.join(", ")
                    },
                    c.sha256_fingerprint
                );
                (
                    "X.509 Certificate".to_string(),
                    out,
                    Some((c.validity_status.clone(), ok)),
                )
            }
            Ok(_) => (
                "X.509".to_string(),
                "No certificates found.".to_string(),
                None,
            ),
            Err(e) => (
                "X.509 Error".to_string(),
                e,
                Some(("Invalid Cert".to_string(), false)),
            ),
        },
        DevToolTab::Sha256 => {
            let hex = sha256_hex(trimmed.as_bytes());
            let colon = sha256_fingerprint_colon(trimmed.as_bytes());
            (
                format!("SHA-256 ({} bytes input)", trimmed.len()),
                format!("Hex:   {hex}\nColon: {colon}"),
                Some(("Computed Offline".to_string(), true)),
            )
        }
        DevToolTab::Hex => match hex_decode(trimmed) {
            Ok(bytes) => {
                let utf8 = String::from_utf8_lossy(&bytes).into_owned();
                (
                    format!("Hex Decoded ({} bytes)", bytes.len()),
                    format!("UTF-8:  {utf8}\nBase64: {}", base64_encode(&bytes)),
                    Some(("Valid Hex".to_string(), true)),
                )
            }
            Err(_) => {
                let enc: String = trimmed
                    .as_bytes()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                (
                    "Hex Encoded".to_string(),
                    enc,
                    Some(("Encoded UTF-8 → Hex".to_string(), true)),
                )
            }
        },
        DevToolTab::Uuid => {
            let clean = trimmed.trim_matches(|c| c == '{' || c == '}');
            let is_uuid = clean.len() == 36
                && clean.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                });
            if is_uuid {
                let version = clean.as_bytes()[14] as char;
                (
                    format!("UUID v{version}"),
                    format!(
                        "Canonical: {}\nUppercase: {}\nSimple:    {}",
                        clean.to_ascii_lowercase(),
                        clean.to_ascii_uppercase(),
                        clean.replace('-', "")
                    ),
                    Some(("Valid UUID".to_string(), true)),
                )
            } else {
                let fresh = uuid::Uuid::new_v4().to_string();
                (
                    "UUID Generator (v4)".to_string(),
                    format!("Input is not a UUID.\nGenerated v4 UUID: {fresh}"),
                    None,
                )
            }
        }
    }
}

/// Render the 100% offline Smart-Detect Dev Utility Drawer (JWT, Base64, URL, Epoch, X.509,
/// SHA-256, Hex, UUID) with auto-detected payload badges, instant decoded output, and Copy Result.
pub fn render_devtools_drawer(
    input: &str,
    theme: &Theme,
    opts: DevToolsDrawerOptions<'_>,
    cb: DevToolsDrawerCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_select_tab = Rc::new(cb.on_select_tab);
    let detected = detect_dev_payload(input);
    let (result_title, result_body, status_badge) = evaluate_devtool(opts.active_tab, input);

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child("Dev Utility Drawer"),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(rgba(0x22c55e24))
                        .text_xs()
                        .text_color(theme.success)
                        .child("100% Offline"),
                ),
        )
        .child(
            div()
                .id("devtools-close-btn")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                })
                .on_click(cb.on_close)
                .child("Close"),
        );

    // Tool selector pills
    let mut tab_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(4.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle);

    for tab in DevToolTab::ALL {
        let is_active = opts.active_tab == tab;
        let sel_cb = on_select_tab.clone();
        tab_bar = tab_bar.child(
            div()
                .id(SharedString::from(format!("devtool-tab-{}", tab.label())))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    sel_cb(tab, window, cx);
                })
                .child(tab.label()),
        );
    }

    // Input / selection preview box
    let input_box = div()
        .id("devtools-input-box")
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(8.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle)
        .cursor_pointer()
        .hover(|s| s.border_color(theme.border_focus))
        .on_click(cb.on_focus_input)
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Input / Editor Selection")
                .child(SharedString::from(format!("{} bytes", input.len()))),
        )
        .child(
            div()
                .font_family(mono_font.clone())
                .text_xs()
                .text_color(if input.trim().is_empty() {
                    theme.text_muted
                } else {
                    theme.text_primary
                })
                .child(SharedString::from(if input.trim().is_empty() {
                    "Click to edit or highlight text in the editor...".to_string()
                } else {
                    truncate_str(input.trim(), 240)
                })),
        );

    // Auto-detected smart badges row
    let mut detected_row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));
    if !detected.is_empty() {
        detected_row = detected_row.child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Detected:"),
        );
        for (idx, hit) in detected.iter().enumerate() {
            let target_tab = DevToolTab::from_detected(hit.kind);
            let sel_cb = on_select_tab.clone();
            detected_row = detected_row.child(
                div()
                    .id(SharedString::from(format!("devtool-hit-{idx}")))
                    .px(px(7.0))
                    .py(px(2.0))
                    .rounded(px(10.0))
                    .bg(theme.bg_badge)
                    .border_1()
                    .border_color(theme.accent)
                    .text_xs()
                    .text_color(theme.text_accent)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover_bg))
                    .on_click(move |_ev, window, cx| {
                        sel_cb(target_tab, window, cx);
                    })
                    .child(SharedString::from(format!(
                        "{} ({}%)",
                        hit.label, hit.confidence
                    ))),
            );
        }
    }

    // Output panel + Copy Result button
    let copy_payload = result_body.clone();
    let on_copy = cb.on_copy_result;

    let out_header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_primary)
                        .child(SharedString::from(result_title)),
                )
                .when_some(status_badge, |el, (badge, ok)| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(if ok {
                                rgba(0x22c55e24)
                            } else {
                                rgba(0xef444426)
                            })
                            .text_xs()
                            .text_color(if ok { theme.success } else { theme.error })
                            .child(SharedString::from(badge)),
                    )
                }),
        )
        .child(
            div()
                .id("devtools-copy-result")
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| {
                    on_copy(copy_payload.clone(), window, cx);
                })
                .child("Copy Result"),
        );

    let output_card = div()
        .flex()
        .flex_col()
        .flex_1()
        .gap(px(6.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .bg(theme.bg_app)
        .border_1()
        .border_color(theme.border_subtle)
        .child(out_header)
        .child(
            div()
                .id("devtools-output-scroll")
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .font_family(mono_font)
                .text_xs()
                .text_color(theme.syn_string)
                .child(SharedString::from(result_body)),
        );

    let mut body = div()
        .flex()
        .flex_col()
        .flex_1()
        .p(px(12.0))
        .gap(px(8.0))
        .overflow_hidden()
        .child(input_box);

    if !detected.is_empty() {
        body = body.child(detected_row);
    }
    body = body.child(output_card);

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .border_t_1()
        .border_color(theme.border)
        .child(header)
        .child(tab_bar)
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_svg_dimensions_from_width_height_or_viewbox() {
        assert_eq!(
            extract_svg_dimensions(
                r#"<svg width="240px" height="120px" xmlns="http://www.w3.org/2000/svg"></svg>"#
            ),
            Some((240.0, 120.0))
        );
        assert_eq!(
            extract_svg_dimensions(r#"<svg viewBox="0 0 640 480"></svg>"#),
            Some((640.0, 480.0))
        );
        assert_eq!(extract_svg_dimensions("<svg></svg>"), None);
    }

    #[test]
    fn evaluates_offline_devtools_cleanly() {
        let (title, body, badge) = evaluate_devtool(DevToolTab::Base64, "SGVsbG8=");
        assert!(title.contains("Decoded"));
        assert_eq!(body, "Hello");
        assert!(badge.is_some());

        let (t2, b2, _) = evaluate_devtool(DevToolTab::Epoch, "1700000000");
        assert!(t2.contains("Unix Epoch"));
        assert!(b2.contains("2023-11-14T22:13:20Z"));
    }
}
