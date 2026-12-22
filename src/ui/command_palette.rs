use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCommand {
    NewTab,
    OpenFile,
    SaveFile,
    SaveAs,
    CloseTab,
    ModeRaw,
    ModePreview,
    ModeSplit,
    ModeHex,
    CycleEncoding,
    CycleLineEnding,
    FormatDocument,
    MinifyJson,
    ToggleTheme,
    ToggleFind,
    Undo,
    Redo,
    SelectAll,
}

impl PaletteCommand {
    pub const ALL: &'static [PaletteCommand] = &[
        PaletteCommand::NewTab,
        PaletteCommand::OpenFile,
        PaletteCommand::SaveFile,
        PaletteCommand::SaveAs,
        PaletteCommand::CloseTab,
        PaletteCommand::ModeRaw,
        PaletteCommand::ModePreview,
        PaletteCommand::ModeSplit,
        PaletteCommand::ModeHex,
        PaletteCommand::CycleEncoding,
        PaletteCommand::CycleLineEnding,
        PaletteCommand::FormatDocument,
        PaletteCommand::MinifyJson,
        PaletteCommand::ToggleTheme,
        PaletteCommand::ToggleFind,
        PaletteCommand::Undo,
        PaletteCommand::Redo,
        PaletteCommand::SelectAll,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PaletteCommand::NewTab => "File: New Tab",
            PaletteCommand::OpenFile => "File: Open File…",
            PaletteCommand::SaveFile => "File: Save",
            PaletteCommand::SaveAs => "File: Save As…",
            PaletteCommand::CloseTab => "File: Close Active Tab",
            PaletteCommand::ModeRaw => "View: Raw / Editor Mode",
            PaletteCommand::ModePreview => "View: Preview Mode",
            PaletteCommand::ModeSplit => "View: Split Mode",
            PaletteCommand::ModeHex => "View: Hex Inspector",
            PaletteCommand::CycleEncoding => "Encoding: Cycle Save Encoding",
            PaletteCommand::CycleLineEnding => "Line Ending: Convert LF / CRLF / CR",
            PaletteCommand::FormatDocument => "Format: Pretty-Print Document",
            PaletteCommand::MinifyJson => "Format: Minify JSON",
            PaletteCommand::ToggleTheme => "Theme: Toggle Dark / Light",
            PaletteCommand::ToggleFind => "Search: Toggle Find Bar",
            PaletteCommand::Undo => "Edit: Undo",
            PaletteCommand::Redo => "Edit: Redo",
            PaletteCommand::SelectAll => "Edit: Select All",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            PaletteCommand::NewTab => "Ctrl+N",
            PaletteCommand::OpenFile => "Ctrl+O",
            PaletteCommand::SaveFile => "Ctrl+S",
            PaletteCommand::SaveAs => "Ctrl+Shift+S",
            PaletteCommand::CloseTab => "Ctrl+W",
            PaletteCommand::ModeRaw => "Ctrl+1",
            PaletteCommand::ModePreview => "Ctrl+2",
            PaletteCommand::ModeSplit => "Ctrl+3",
            PaletteCommand::ModeHex => "Ctrl+4",
            PaletteCommand::CycleEncoding => "",
            PaletteCommand::CycleLineEnding => "",
            PaletteCommand::FormatDocument => "",
            PaletteCommand::MinifyJson => "",
            PaletteCommand::ToggleTheme => "Ctrl+Shift+T",
            PaletteCommand::ToggleFind => "Ctrl+F",
            PaletteCommand::Undo => "Ctrl+Z",
            PaletteCommand::Redo => "Ctrl+Y",
            PaletteCommand::SelectAll => "Ctrl+A",
        }
    }
}

pub fn filter_commands(query: &str) -> Vec<PaletteCommand> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return PaletteCommand::ALL.to_vec();
    }
    PaletteCommand::ALL
        .iter()
        .copied()
        .filter(|cmd| cmd.label().to_ascii_lowercase().contains(&q))
        .collect()
}

pub fn render_command_palette<FSelect, FClose>(
    query: &str,
    selected_index: usize,
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(PaletteCommand, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let items = filter_commands(query);
    let active_idx = if items.is_empty() {
        0
    } else {
        selected_index.min(items.len() - 1)
    };
    let on_select = std::rc::Rc::new(on_select);

    let query_display = if query.is_empty() {
        SharedString::from("Type a command…")
    } else {
        SharedString::from(query.to_string())
    };
    let query_color = if query.is_empty() {
        theme.text_muted
    } else {
        theme.text_primary
    };

    let mut list = div()
        .id("palette-list")
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(340.0))
        .overflow_y_scroll()
        .py(px(4.0));

    if items.is_empty() {
        list = list.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching commands"),
        );
    } else {
        for (idx, cmd) in items.into_iter().enumerate() {
            let is_selected = idx == active_idx;
            let on_sel = on_select.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-cmd-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .px(px(14.0))
                    .py(px(7.0))
                    .bg(if is_selected {
                        theme.accent
                    } else {
                        theme.bg_elevated
                    })
                    .text_color(if is_selected {
                        theme.text_inverse
                    } else {
                        theme.text_primary
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        if is_selected {
                            s.bg(theme.accent_hover)
                        } else {
                            s.bg(theme.bg_tab_hover)
                        }
                    })
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        on_sel(cmd, window, cx);
                    })
                    .child(div().text_xs().child(SharedString::from(cmd.label())))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if is_selected {
                                theme.text_inverse
                            } else {
                                theme.text_muted
                            })
                            .child(SharedString::from(cmd.shortcut())),
                    ),
            );
        }
    }

    div()
        .id("palette-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(56.0))
        .bg(rgba(0x00000066))
        .on_click(on_close)
        .child(
            div()
                .id("palette-panel")
                .flex()
                .flex_col()
                .w(px(520.0))
                .rounded(px(8.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_focus)
                .overflow_hidden()
                .on_click(|_ev, _w, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(10.0))
                        .bg(theme.bg_input)
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_accent)
                                .child(">"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .text_color(query_color)
                                .child(query_display),
                        ),
                )
                .child(list),
        )
        .into_any_element()
}
