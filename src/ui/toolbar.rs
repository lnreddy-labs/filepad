use crate::document::{Document, FileKind, ViewMode};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub struct ToolbarCallbacks {
    pub on_open: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_save: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_format: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_copy: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>,
    pub on_mode: Box<dyn Fn(ViewMode, &mut gpui::Window, &mut gpui::App)>,
}

pub fn render_toolbar(
    doc: Option<&Document>,
    theme: &Theme,
    cb: ToolbarCallbacks,
) -> AnyElement {
    let path_label = doc
        .map(|d| d.display_path())
        .unwrap_or_else(|| "Filepad — No file open".to_string());

    let can_format = doc
        .map(|d| matches!(d.kind, FileKind::Json))
        .unwrap_or(false);

    let active_mode = doc.map(|d| d.view_mode);

    let on_open = cb.on_open;
    let on_save = cb.on_save;
    let on_format = cb.on_format;
    let on_copy = cb.on_copy;
    let on_mode = std::rc::Rc::new(cb.on_mode);

    let mut mode_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(6.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);

    for mode in ViewMode::ALL {
        let is_active = active_mode == Some(mode);
        let on_mode_click = on_mode.clone();
        let pill = div()
            .id(SharedString::from(format!("mode-{}", mode.label())))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(4.0))
            .text_xs()
            .cursor_pointer()
            .bg(if is_active {
                theme.accent
            } else {
                theme.bg_input
            })
            .text_color(if is_active {
                theme.text_inverse
            } else {
                theme.text_secondary
            })
            .hover(|s| {
                if is_active {
                    s.bg(theme.accent_hover)
                } else {
                    s.bg(theme.bg_elevated).text_color(theme.text_primary)
                }
            })
            .on_click(move |_ev, window, cx| {
                on_mode_click(mode, window, cx);
            })
            .child(SharedString::from(mode.label()));
        mode_pills = mode_pills.child(pill);
    }

    let action_btn = |id: &'static str,
                      label: &'static str,
                      enabled: bool,
                      handler: Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>| {
        let base = div()
            .id(id)
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .text_xs()
            .border_1()
            .border_color(theme.border_subtle)
            .bg(theme.bg_elevated)
            .text_color(if enabled {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .cursor_pointer();
        if enabled {
            base.hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child(label)
        } else {
            base.child(label)
        }
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .h(px(38.0))
        .w_full()
        .px(px(10.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .flex_1()
                .overflow_hidden()
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(path_label)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(action_btn("tb-open", "Open", true, on_open))
                .child(action_btn("tb-save", "Save", doc.is_some(), on_save))
                .child(action_btn("tb-format", "Format", can_format, on_format))
                .child(action_btn("tb-copy", "Copy", doc.is_some(), on_copy)),
        )
        .child(mode_pills)
        .into_any_element()
}
