use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub fn render_welcome<FNew, FOpen>(theme: &Theme, on_new: FNew, on_open: FOpen) -> AnyElement
where
    FNew: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FOpen: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let shortcuts = [
        ("New File", "Ctrl+N"),
        ("Open File", "Ctrl+O"),
        ("Find", "Ctrl+F"),
        ("Commands", "Ctrl+Shift+P"),
        ("Theme", "Ctrl+Shift+T"),
    ];

    let mut shortcut_list = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .w(px(260.0))
        .pt(px(12.0))
        .border_t_1()
        .border_color(theme.border_subtle);

    for (label, key) in shortcuts {
        shortcut_list = shortcut_list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(label)),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(key)),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .size_full()
        .gap(px(24.0))
        .bg(theme.bg_app)
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .text_2xl()
                        .text_color(theme.text_primary)
                        .child("Filepad"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child("Drop any file here, or start a new buffer."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(
                    div()
                        .id("welcome-open")
                        .px(px(16.0))
                        .py(px(7.0))
                        .rounded(px(5.0))
                        .bg(theme.accent)
                        .text_xs()
                        .text_color(theme.text_inverse)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.accent_hover))
                        .on_click(on_open)
                        .child("Open File"),
                )
                .child(
                    div()
                        .id("welcome-new")
                        .px(px(16.0))
                        .py(px(7.0))
                        .rounded(px(5.0))
                        .bg(theme.bg_surface)
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_elevated))
                        .on_click(on_new)
                        .child("New File"),
                ),
        )
        .child(shortcut_list)
        .into_any_element()
}
