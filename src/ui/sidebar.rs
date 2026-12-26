use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use std::path::{Path, PathBuf};

fn format_rel_parent(path: &Path, root: Option<&Path>) -> String {
    let parent = match path.parent() {
        Some(p) => p,
        None => return String::new(),
    };
    if let Some(root) = root {
        if let Ok(rel) = parent.strip_prefix(root) {
            let s = rel.display().to_string();
            return if s == "." { String::new() } else { s };
        }
    }
    parent
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}

pub fn render_sidebar<FOpen, FClose>(
    root: Option<&Path>,
    files: &[PathBuf],
    active_path: Option<&Path>,
    theme: &Theme,
    on_open: FOpen,
    on_close: FClose,
) -> AnyElement
where
    FOpen: Fn(PathBuf, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let header_title = root
        .and_then(|r| r.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Files");

    let on_open = std::rc::Rc::new(on_open);

    let mut list = div()
        .id("sidebar-file-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .py(px(4.0));

    if files.is_empty() {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No files found"),
        );
    } else {
        for (idx, path) in files.iter().enumerate() {
            let is_active = active_path == Some(path.as_path());
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let rel_parent = format_rel_parent(path, root);
            let path_clone = path.clone();
            let handler = on_open.clone();

            list = list.child(
                div()
                    .id(SharedString::from(format!("sidebar-file-{idx}")))
                    .flex()
                    .flex_col()
                    .w_full()
                    .px(px(10.0))
                    .py(px(4.0))
                    .bg(if is_active {
                        theme.bg_elevated
                    } else {
                        theme.bg_surface
                    })
                    .border_l_2()
                    .border_color(if is_active {
                        theme.accent
                    } else {
                        theme.bg_surface
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        if is_active {
                            s
                        } else {
                            s.bg(theme.hover_bg)
                        }
                    })
                    .on_click(move |_ev, window, cx| {
                        handler(path_clone.clone(), window, cx);
                    })
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(if is_active {
                                theme.text_primary
                            } else {
                                theme.text_secondary
                            })
                            .child(SharedString::from(name)),
                    )
                    .when(!rel_parent.is_empty(), |el| {
                        el.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(rel_parent)),
                        )
                    }),
            );
        }
    }

    div()
        .id("file-sidebar")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(220.0))
        .h_full()
        .bg(theme.bg_surface)
        .border_r_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(px(30.0))
                .px(px(10.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(header_title.to_string())),
                )
                .child(
                    div()
                        .id("sidebar-close")
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .text_xs()
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                        .on_click(on_close)
                        .child("×"),
                ),
        )
        .child(list)
        .into_any_element()
}
