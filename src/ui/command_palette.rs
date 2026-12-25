use crate::theme::Theme;
use gpui::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba,
};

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
    ReopenWithEncoding,
    CycleLineEnding,
    CycleFileKind,
    FormatDocument,
    MinifyJson,
    ToggleTheme,
    ToggleFind,
    FindAndReplace,
    GoToLine,
    ToggleWordWrap,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Undo,
    Redo,
    Cut,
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
        PaletteCommand::ReopenWithEncoding,
        PaletteCommand::CycleLineEnding,
        PaletteCommand::CycleFileKind,
        PaletteCommand::FormatDocument,
        PaletteCommand::MinifyJson,
        PaletteCommand::ToggleTheme,
        PaletteCommand::ToggleFind,
        PaletteCommand::FindAndReplace,
        PaletteCommand::GoToLine,
        PaletteCommand::ToggleWordWrap,
        PaletteCommand::ZoomIn,
        PaletteCommand::ZoomOut,
        PaletteCommand::ResetZoom,
        PaletteCommand::Undo,
        PaletteCommand::Redo,
        PaletteCommand::Cut,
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
            PaletteCommand::ReopenWithEncoding => "Encoding: Reopen with Encoding",
            PaletteCommand::CycleLineEnding => "Line Ending: Convert LF / CRLF / CR",
            PaletteCommand::CycleFileKind => "Format: Cycle File Kind",
            PaletteCommand::FormatDocument => "Format: Pretty-Print Document",
            PaletteCommand::MinifyJson => "Format: Minify JSON",
            PaletteCommand::ToggleTheme => "Theme: Toggle Dark / Light",
            PaletteCommand::ToggleFind => "Search: Toggle Find Bar",
            PaletteCommand::FindAndReplace => "Search: Find and Replace",
            PaletteCommand::GoToLine => "Navigation: Go to Line…",
            PaletteCommand::ToggleWordWrap => "View: Toggle Word Wrap",
            PaletteCommand::ZoomIn => "View: Zoom In",
            PaletteCommand::ZoomOut => "View: Zoom Out",
            PaletteCommand::ResetZoom => "View: Reset Zoom",
            PaletteCommand::Undo => "Edit: Undo",
            PaletteCommand::Redo => "Edit: Redo",
            PaletteCommand::Cut => "Edit: Cut",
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
            PaletteCommand::ReopenWithEncoding => "",
            PaletteCommand::CycleLineEnding => "",
            PaletteCommand::CycleFileKind => "",
            PaletteCommand::FormatDocument => "",
            PaletteCommand::MinifyJson => "",
            PaletteCommand::ToggleTheme => "Ctrl+Shift+T",
            PaletteCommand::ToggleFind => "Ctrl+F",
            PaletteCommand::FindAndReplace => "Ctrl+H",
            PaletteCommand::GoToLine => "Ctrl+G",
            PaletteCommand::ToggleWordWrap => "Alt+Z",
            PaletteCommand::ZoomIn => "Ctrl+=",
            PaletteCommand::ZoomOut => "Ctrl+-",
            PaletteCommand::ResetZoom => "Ctrl+0",
            PaletteCommand::Undo => "Ctrl+Z",
            PaletteCommand::Redo => "Ctrl+Y",
            PaletteCommand::Cut => "Ctrl+X",
            PaletteCommand::SelectAll => "Ctrl+A",
        }
    }
}

fn is_word_start(chars: &[char], idx: usize) -> bool {
    idx == 0 || matches!(chars[idx - 1], ' ' | ':' | '/' | '-' | '_')
}

/// Case-insensitive fuzzy subsequence matcher scoring word-start, contiguous, and substring matches higher.
fn fuzzy_score(label: &str, query: &str) -> Option<i32> {
    let label_lower = label.to_ascii_lowercase();
    let label_chars: Vec<char> = label_lower.chars().collect();
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.is_empty() {
        return Some(0);
    }

    let mut score = 0i32;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;

    for (li, &lc) in label_chars.iter().enumerate() {
        if qi < query_chars.len() && lc == query_chars[qi] {
            score += 10;
            if is_word_start(&label_chars, li) {
                score += 15;
            }
            if prev_match == Some(li.wrapping_sub(1)) {
                score += 12;
            }
            prev_match = Some(li);
            qi += 1;
        }
    }

    if qi != query_chars.len() {
        return None;
    }

    if label_lower.contains(query) {
        score += 40;
    }
    // Slight preference for shorter labels on ties.
    score -= (label_chars.len() as i32) / 4;
    Some(score)
}

pub fn filter_commands(query: &str) -> Vec<PaletteCommand> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return PaletteCommand::ALL.to_vec();
    }

    let mut scored: Vec<(i32, usize, PaletteCommand)> = PaletteCommand::ALL
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(idx, cmd)| fuzzy_score(cmd.label(), &q).map(|s| (s, idx, cmd)))
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, cmd)| cmd).collect()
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

    let caret = || {
        div()
            .w(px(1.5))
            .h(px(16.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };

    let query_box = if query.is_empty() {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .child(caret())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_muted)
                    .child("Type a command…"),
            )
    } else {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .text_color(theme.text_primary)
            .child(SharedString::from(query.to_string()))
            .child(caret())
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
                        .child(query_box),
                )
                .child(list),
        )
        .into_any_element()
}
