use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

pub fn render_welcome<FNew, FOpen>(theme: &Theme, on_new: FNew, on_open: FOpen) -> AnyElement
where
    FNew: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FOpen: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let formats = [
        ("TXT / CODE", "Syntax-highlighted text & source files", theme.syn_type),
        ("MARKDOWN", "Live rendered headings, tables & code", theme.info),
        ("JSON", "Tree view, validation, format & minify", theme.warning),
        ("CSV / TSV", "Scrollable table with stats & stripes", theme.success),
        ("LOG", "Color-coded levels & instant filtering", theme.error),
        ("BINARY / HEX", "Offset gutter, Hex + ASCII inspector", theme.text_muted),
    ];

    let mut grid = div().flex().flex_row().flex_wrap().gap(px(10.0)).w(px(620.0));
    for (badge, desc, color) in formats {
        grid = grid.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w(px(200.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(theme.bg_surface)
                .border_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .text_xs()
                        .text_color(color)
                        .child(SharedString::from(badge)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(desc)),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .size_full()
        .gap(px(20.0))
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
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child("A fast, format-smart Notepad alternative for every file type."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .child(
                    div()
                        .id("welcome-new")
                        .px(px(18.0))
                        .py(px(9.0))
                        .rounded(px(6.0))
                        .bg(theme.accent)
                        .text_sm()
                        .text_color(theme.text_inverse)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.accent_hover))
                        .on_click(on_new)
                        .child("New File  (Ctrl+N)"),
                )
                .child(
                    div()
                        .id("welcome-open")
                        .px(px(18.0))
                        .py(px(9.0))
                        .rounded(px(6.0))
                        .bg(theme.bg_elevated)
                        .border_1()
                        .border_color(theme.border)
                        .text_sm()
                        .text_color(theme.text_primary)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_click(on_open)
                        .child("Open File  (Ctrl+O)"),
                ),
        )
        .child(grid)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Drop any file onto this window or pass a path on the command line."),
        )
        .into_any_element()
}
