use crate::document::Document;
use crate::formats::read_image_dimensions;
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ObjectFit, ParentElement, SharedString, Styled, div, img, prelude::*, px};
use std::rc::Rc;

/// Native GPUI image preview with dimensions header, file size, and zoom pills.
pub fn render_image_view<FZoom>(
    doc: &Document,
    theme: &Theme,
    image_zoom: Option<f32>,
    on_zoom: FZoom,
) -> AnyElement
where
    FZoom: Fn(Option<f32>, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let Some(path) = doc.path.clone() else {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("No image path available.")
            .into_any_element();
    };

    let dims = read_image_dimensions(&path);
    let dim_text = match dims {
        Some((w, h)) => format!("{w} × {h} px"),
        None => "Unknown dimensions".to_string(),
    };
    let size_text = Document::format_size(doc.byte_len());

    let on_zoom = Rc::new(on_zoom);
    let zoom_options: [(&str, Option<f32>); 4] = [
        ("Fit", None),
        ("50%", Some(0.5)),
        ("100%", Some(1.0)),
        ("200%", Some(2.0)),
    ];

    let mut zoom_bar = div().flex().flex_row().items_center().gap(px(4.0));
    for (label, value) in zoom_options {
        let is_active = match (image_zoom, value) {
            (None, None) => true,
            (Some(a), Some(b)) => (a - b).abs() < 0.01,
            _ => false,
        };
        let on_z = on_zoom.clone();
        zoom_bar = zoom_bar.child(
            div()
                .id(SharedString::from(format!("img-zoom-{label}")))
                .px(px(8.0))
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
                .gap(px(12.0))
                .text_xs()
                .child(
                    div()
                        .text_color(theme.text_primary)
                        .child("Image Preview"),
                )
                .child(
                    div()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(dim_text)),
                )
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(size_text)),
                ),
        )
        .child(zoom_bar);

    let image_el = match (image_zoom, dims) {
        (Some(z), Some((w, h))) => img(path)
            .w(px((w as f32 * z).max(1.0)))
            .h(px((h as f32 * z).max(1.0)))
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
        _ => img(path)
            .max_w_full()
            .max_h_full()
            .object_fit(ObjectFit::Contain)
            .into_any_element(),
    };

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("image-preview-scroll")
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .p(px(20.0))
                .bg(theme.bg_app)
                .child(image_el),
        )
        .into_any_element()
}
