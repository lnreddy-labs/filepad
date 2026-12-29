use crate::document::Document;
use crate::formats::image_meta::{
    ImageMetadata, read_image_metadata, read_image_metadata_from_bytes,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, Bounds, ClickEvent, FontWeight, Image, ImageFormat, ImageSource, IntoElement,
    ObjectFit, ParentElement, SharedString, Styled, canvas, div, fill, img, point, prelude::*, px,
    rgb, size,
};
use std::borrow::Cow;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

const ZOOM_PRESETS: [(&str, Option<f32>); 6] = [
    ("Fit", None),
    ("25%", Some(0.25)),
    ("50%", Some(0.5)),
    ("100%", Some(1.0)),
    ("200%", Some(2.0)),
    ("400%", Some(4.0)),
];

/// Options for [`render_image_view_ex`].
#[derive(Debug, Clone)]
pub struct ImageViewOptions<'a> {
    pub zoom: Option<f32>,
    pub show_metadata: bool,
    pub show_checkerboard: bool,
    pub font_family: Option<&'a str>,
}

impl Default for ImageViewOptions<'static> {
    fn default() -> Self {
        Self {
            zoom: None,
            show_metadata: false,
            show_checkerboard: true,
            font_family: None,
        }
    }
}

pub type ImageClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type ImageZoomCb = Box<dyn Fn(Option<f32>, &mut gpui::Window, &mut gpui::App)>;

/// Interactive callbacks for [`render_image_view_ex`].
pub struct ImageViewCallbacks {
    pub on_zoom: ImageZoomCb,
    pub on_toggle_metadata: ImageClickCb,
    pub on_toggle_checkerboard: ImageClickCb,
}

impl Default for ImageViewCallbacks {
    fn default() -> Self {
        Self {
            on_zoom: Box::new(|_, _, _| {}),
            on_toggle_metadata: Box::new(|_, _, _| {}),
            on_toggle_checkerboard: Box::new(|_, _, _| {}),
        }
    }
}

/// Detect GPUI [`ImageFormat`] for an in-memory byte slice using magic bytes, metadata format,
/// or optional filename extension.
pub fn detect_gpui_image_format(
    bytes: &[u8],
    meta_format: Option<&str>,
    title_or_path: Option<&str>,
) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    if bytes.len() >= 4
        && bytes[0] == 0
        && bytes[1] == 0
        && (bytes[2] == 1 || bytes[2] == 2)
        && bytes[3] == 0
    {
        return Some(ImageFormat::Ico);
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some(ImageFormat::Tiff);
    }

    if let Some(fmt) = meta_format {
        match fmt.to_ascii_uppercase().as_str() {
            "PNG" => return Some(ImageFormat::Png),
            "JPEG" | "JPG" => return Some(ImageFormat::Jpeg),
            "WEBP" => return Some(ImageFormat::Webp),
            "GIF" => return Some(ImageFormat::Gif),
            "BMP" => return Some(ImageFormat::Bmp),
            "ICO" | "CUR" => return Some(ImageFormat::Ico),
            "TIFF" | "TIF" => return Some(ImageFormat::Tiff),
            "SVG" => return Some(ImageFormat::Svg),
            _ => {}
        }
    }

    if let Some(name) = title_or_path
        && let Some(ext) = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
    {
        return match ext.as_str() {
            "png" => Some(ImageFormat::Png),
            "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
            "webp" => Some(ImageFormat::Webp),
            "gif" => Some(ImageFormat::Gif),
            "bmp" => Some(ImageFormat::Bmp),
            "ico" | "cur" => Some(ImageFormat::Ico),
            "tif" | "tiff" => Some(ImageFormat::Tiff),
            "svg" => Some(ImageFormat::Svg),
            _ => None,
        };
    }

    None
}

fn build_checkerboard_canvas(is_dark: bool) -> AnyElement {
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

            // Paint solid base then alternating tiles (cuts quad count in half).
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

fn meta_row(label: &str, value: String, mono_font: &SharedString, theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .py(px(3.0))
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .w(px(90.0))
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
                .child(SharedString::from(value)),
        )
        .into_any_element()
}

fn render_metadata_drawer(
    meta: Option<&ImageMetadata>,
    size_text: &str,
    source_kind: &str,
    mono_font: &SharedString,
    theme: &Theme,
) -> AnyElement {
    let mut drawer = div()
        .id("image-meta-drawer")
        .flex()
        .flex_col()
        .w(px(260.0))
        .flex_shrink_0()
        .h_full()
        .bg(theme.bg_elevated)
        .border_l_1()
        .border_color(theme.border_subtle)
        .overflow_y_scroll()
        .p(px(10.0))
        .gap(px(4.0))
        .child(
            div()
                .pb(px(6.0))
                .mb(px(4.0))
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child("Image Metadata / EXIF"),
        )
        .child(meta_row(
            "Source",
            source_kind.to_string(),
            mono_font,
            theme,
        ))
        .child(meta_row(
            "File Size",
            size_text.to_string(),
            mono_font,
            theme,
        ));

    if let Some(m) = meta {
        drawer = drawer
            .child(meta_row("Format", m.format.clone(), mono_font, theme))
            .child(meta_row(
                "Dimensions",
                format!("{} × {} px", m.width, m.height),
                mono_font,
                theme,
            ));

        if m.width > 0 && m.height > 0 {
            let ratio = m.width as f64 / m.height as f64;
            drawer = drawer.child(meta_row(
                "Aspect Ratio",
                format!("{ratio:.3}:1"),
                mono_font,
                theme,
            ));
        }
        if let Some(bits) = m.bit_depth {
            drawer = drawer.child(meta_row(
                "Bit Depth",
                format!("{bits}-bit"),
                mono_font,
                theme,
            ));
        }
        if let Some(ref ct) = m.color_type {
            drawer = drawer.child(meta_row("Color", ct.clone(), mono_font, theme));
        }
        if let Some(orient) = m.orientation {
            drawer = drawer.child(meta_row(
                "Orientation",
                format!("EXIF #{orient}"),
                mono_font,
                theme,
            ));
        }
        if let Some(ref make) = m.camera_make {
            drawer = drawer.child(meta_row("Camera Make", make.clone(), mono_font, theme));
        }
        if let Some(ref model) = m.camera_model {
            drawer = drawer.child(meta_row("Camera Model", model.clone(), mono_font, theme));
        }
        if let Some(ref dt) = m.date_taken {
            drawer = drawer.child(meta_row("Date Taken", dt.clone(), mono_font, theme));
        }

        if !m.text_entries.is_empty() {
            drawer = drawer.child(
                div()
                    .pt(px(8.0))
                    .pb(px(3.0))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(format!(
                        "Embedded Text ({})",
                        m.text_entries.len()
                    ))),
            );
            for (k, v) in &m.text_entries {
                drawer = drawer.child(meta_row(k, v.clone(), mono_font, theme));
            }
        }
    } else {
        drawer = drawer.child(
            div()
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No header metadata available."),
        );
    }

    drawer.into_any_element()
}

fn next_zoom_step(current: Option<f32>, zoom_in: bool) -> Option<f32> {
    let steps = [0.25f32, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];
    let cur = current.unwrap_or(1.0);
    if zoom_in {
        steps
            .iter()
            .copied()
            .find(|&s| s > cur + 0.02)
            .or(Some(4.0))
    } else {
        steps
            .iter()
            .rev()
            .copied()
            .find(|&s| s < cur - 0.02)
            .or(Some(0.25))
    }
}

/// Legacy backwards-compatible GPUI image preview entry point.
/// Now supports WebP/ICO zoom, in-memory archive images, and transparency checkerboard.
pub fn render_image_view<FZoom>(
    doc: &Document,
    theme: &Theme,
    image_zoom: Option<f32>,
    on_zoom: FZoom,
) -> AnyElement
where
    FZoom: Fn(Option<f32>, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let opts = ImageViewOptions {
        zoom: image_zoom,
        ..Default::default()
    };
    let cb = ImageViewCallbacks {
        on_zoom: Box::new(on_zoom),
        ..Default::default()
    };
    render_image_view_ex(doc, None, theme, opts, cb)
}

/// Full-featured GPUI image preview accepting cached [`ImageMetadata`] (zero per-frame disk I/O),
/// supporting both disk paths and in-memory bytes (`doc.in_memory_bytes` / archive entries),
/// smooth zoom (`Fit`, `25%`, `50%`, `100%`, `200%`, `400%`, `−`/`+`), transparency checkerboard,
/// and toggleable Metadata/EXIF drawer.
pub fn render_image_view_ex(
    doc: &Document,
    cached_meta: Option<&ImageMetadata>,
    theme: &Theme,
    opts: ImageViewOptions<'_>,
    cb: ImageViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));

    let mem_bytes: Option<&[u8]> = doc.in_memory_bytes.as_deref().or_else(|| {
        if doc.path.is_none() && !doc.raw_bytes.is_empty() {
            Some(doc.raw_bytes.as_slice())
        } else {
            None
        }
    });

    // Never touch disk when `cached_meta` is supplied!
    let meta: Option<Cow<'_, ImageMetadata>> = match cached_meta {
        Some(m) => Some(Cow::Borrowed(m)),
        None => {
            if let Some(bytes) = mem_bytes {
                read_image_metadata_from_bytes(bytes).map(Cow::Owned)
            } else if let Some(path) = doc.path.as_deref() {
                read_image_metadata(path).map(Cow::Owned)
            } else {
                None
            }
        }
    };

    let (image_source, source_kind): (Option<ImageSource>, &'static str) =
        if let Some(bytes) = mem_bytes {
            let fmt = detect_gpui_image_format(
                bytes,
                meta.as_ref().map(|m| m.format.as_str()),
                Some(doc.title.as_str()),
            );
            (
                fmt.map(|f| ImageSource::Image(Arc::new(Image::from_bytes(f, bytes.to_vec())))),
                "In-Memory",
            )
        } else if let Some(path) = doc.path.clone() {
            (Some(ImageSource::from(path)), "Disk File")
        } else {
            (None, "None")
        };

    let Some(source) = image_source else {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("No image data or path available.")
            .into_any_element();
    };

    let dims = meta
        .as_ref()
        .filter(|m| m.width > 0 && m.height > 0)
        .map(|m| (m.width, m.height));

    let dim_text = match dims {
        Some((w, h)) => format!("{w} × {h} px"),
        None => "Unknown dimensions".to_string(),
    };
    let byte_size = mem_bytes
        .map(|b| b.len() as u64)
        .unwrap_or_else(|| doc.byte_len_u64());
    let size_text = Document::format_size_u64(byte_size);

    let on_zoom = Rc::new(cb.on_zoom);
    let mut zoom_bar = div().flex().flex_row().items_center().gap(px(4.0));

    // Smooth step-out (-) button
    let z_out = on_zoom.clone();
    let step_down = next_zoom_step(opts.zoom, false);
    zoom_bar = zoom_bar.child(
        div()
            .id("img-zoom-minus")
            .px(px(6.0))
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
                z_out(step_down, window, cx);
            })
            .child("−"),
    );

    for (label, value) in ZOOM_PRESETS {
        let is_active = match (opts.zoom, value) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 0.01,
            _ => false,
        };
        let on_z = on_zoom.clone();
        zoom_bar = zoom_bar.child(
            div()
                .id(SharedString::from(format!("img-zoom-{label}")))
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
                    on_z(value, window, cx);
                })
                .child(label),
        );
    }

    // Smooth step-in (+) button
    let z_in = on_zoom;
    let step_up = next_zoom_step(opts.zoom, true);
    zoom_bar = zoom_bar
        .child(
            div()
                .id("img-zoom-plus")
                .px(px(6.0))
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
                    z_in(step_up, window, cx);
                })
                .child("+"),
        )
        .child(
            div()
                .id("img-toggle-checker")
                .ml(px(4.0))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if opts.show_checkerboard {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if opts.show_checkerboard {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if opts.show_checkerboard {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(cb.on_toggle_checkerboard)
                .child("Grid"),
        )
        .child(
            div()
                .id("img-toggle-meta")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if opts.show_metadata {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if opts.show_metadata {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if opts.show_metadata {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(cb.on_toggle_metadata)
                .child("EXIF / Info"),
        );

    let mut left_info = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .text_xs();

    if let Some(m) = meta.as_deref()
        && !m.format.is_empty()
    {
        left_info = left_info.child(
            div()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(4.0))
                .bg(theme.bg_badge)
                .border_1()
                .border_color(theme.border_subtle)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_accent)
                .child(SharedString::from(m.format.clone())),
        );
    }

    left_info = left_info
        .child(
            div()
                .text_color(theme.text_primary)
                .child(SharedString::from(dim_text)),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(size_text.clone())),
        );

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
        .child(left_info)
        .child(zoom_bar);

    let image_el = match (opts.zoom, dims) {
        (Some(z), Some((w, h))) => img(source)
            .w(px((w as f32 * z).max(1.0)))
            .h(px((h as f32 * z).max(1.0)))
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        _ => img(source)
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
    };

    let mut stage = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .border_1()
        .border_color(theme.border_subtle)
        .overflow_hidden();

    if opts.show_checkerboard {
        stage = stage.child(build_checkerboard_canvas(theme.kind.is_dark()));
    }
    stage = stage.child(image_el);

    let canvas_scroll = div()
        .id("image-preview-scroll")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .overflow_y_scroll()
        .overflow_x_scroll()
        .p(px(20.0))
        .bg(theme.bg_app)
        .child(stage);

    let mut body_row = div()
        .flex()
        .flex_row()
        .flex_1()
        .w_full()
        .overflow_hidden()
        .child(canvas_scroll);

    if opts.show_metadata {
        body_row = body_row.child(render_metadata_drawer(
            meta.as_deref(),
            &size_text,
            source_kind,
            &mono_font,
            theme,
        ));
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(body_row)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_gpui_image_format_from_magic_bytes() {
        assert_eq!(
            detect_gpui_image_format(
                &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
                None,
                None
            ),
            Some(ImageFormat::Png)
        );
        assert_eq!(
            detect_gpui_image_format(b"RIFF\x24\x00\x00\x00WEBPVP8L", None, None),
            Some(ImageFormat::Webp)
        );
        assert_eq!(
            detect_gpui_image_format(&[0x00, 0x00, 0x01, 0x00, 0x01, 0x00], None, None),
            Some(ImageFormat::Ico)
        );
        assert_eq!(
            detect_gpui_image_format(&[0xFF, 0xD8, 0xFF, 0xE0], None, None),
            Some(ImageFormat::Jpeg)
        );
    }

    #[test]
    fn zoom_steps_progress_smoothly() {
        assert_eq!(next_zoom_step(Some(1.0), true), Some(1.5));
        assert_eq!(next_zoom_step(Some(1.0), false), Some(0.75));
        assert_eq!(next_zoom_step(Some(4.0), true), Some(4.0));
        assert_eq!(next_zoom_step(Some(0.25), false), Some(0.25));
    }
}
