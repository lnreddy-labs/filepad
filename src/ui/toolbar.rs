use crate::document::{Document, FileKind, ViewMode};
use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};

pub type ToolbarAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type ToolbarModeAction = Box<dyn Fn(ViewMode, &mut gpui::Window, &mut gpui::App)>;

pub struct ToolbarCallbacks {
    pub on_toggle_sidebar: ToolbarAction,
    pub on_open: ToolbarAction,
    pub on_save: ToolbarAction,
    pub on_undo: ToolbarAction,
    pub on_redo: ToolbarAction,
    pub on_format: ToolbarAction,
    pub on_copy: ToolbarAction,
    pub on_toggle_wrap: ToolbarAction,
    pub on_stream_prev: ToolbarAction,
    pub on_stream_jump: ToolbarAction,
    pub on_stream_next: ToolbarAction,
    pub on_stream_edit: ToolbarAction,
    pub on_mode: ToolbarModeAction,
}

/// Optional Phase 0–3 toolbar toggle states.
#[derive(Debug, Clone, Default)]
pub struct ToolbarExtraState {
    pub diff_active: bool,
    pub dev_drawer_open: bool,
    pub two_pane_split: bool,
    pub has_bookmarks: bool,
}

/// Optional Phase 0–3 toolbar callbacks (Diff, Dev Tools Drawer, 2-Tab Split, Bookmarks, Settings).
#[derive(Default)]
pub struct ToolbarExtraCallbacks {
    pub on_diff: Option<ToolbarAction>,
    pub on_toggle_dev_drawer: Option<ToolbarAction>,
    pub on_toggle_two_pane_split: Option<ToolbarAction>,
    pub on_bookmarks: Option<ToolbarAction>,
    pub on_open_settings: Option<ToolbarAction>,
}

/// Produce a quiet, compact breadcrumb (`parent / file.ext`) instead of a sprawling absolute path.
fn compact_breadcrumb(doc: &Document) -> String {
    let Some(path) = &doc.path else {
        return doc.display_title();
    };
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&doc.title);
    match path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
    {
        Some(parent) if !parent.is_empty() => format!("{parent} / {name}"),
        _ => name.to_string(),
    }
}

/// Backwards-compatible toolbar entry point.
pub fn render_toolbar(
    doc: Option<&Document>,
    word_wrap: bool,
    sidebar_open: bool,
    theme: &Theme,
    cb: ToolbarCallbacks,
) -> AnyElement {
    render_toolbar_ex(
        doc,
        word_wrap,
        sidebar_open,
        ToolbarExtraState::default(),
        theme,
        cb,
        ToolbarExtraCallbacks::default(),
    )
}

/// Full Phase 0–3 toolbar with compact, low-clutter buttons for Diff, Dev Tools Drawer,
/// 2-Tab Split, Bookmarks, and Settings alongside file/edit/view controls.
pub fn render_toolbar_ex(
    doc: Option<&Document>,
    word_wrap: bool,
    sidebar_open: bool,
    extra: ToolbarExtraState,
    theme: &Theme,
    cb: ToolbarCallbacks,
    extra_cb: ToolbarExtraCallbacks,
) -> AnyElement {
    let path_label = doc
        .map(compact_breadcrumb)
        .unwrap_or_else(|| "Filepad".to_string());

    let can_format = doc
        .map(|d| {
            !d.read_only
                && matches!(
                    d.kind,
                    FileKind::Json | FileKind::Xml | FileKind::Yaml | FileKind::Toml
                )
        })
        .unwrap_or(false);
    let can_undo = doc.map(|d| d.can_undo()).unwrap_or(false);
    let can_redo = doc.map(|d| d.can_redo()).unwrap_or(false);
    let supports_preview = doc.map(|d| d.kind.supports_preview()).unwrap_or(false);
    let is_streaming = doc.map(|d| d.is_streaming).unwrap_or(false);
    let streaming_can_edit = doc
        .map(|d| d.is_streaming && !d.kind.is_binary())
        .unwrap_or(false);
    let streaming_editing = doc.map(|d| d.is_streaming && !d.read_only).unwrap_or(false);
    let has_bookmarks = extra.has_bookmarks || doc.is_some_and(|d| !d.bookmarks.is_empty());
    let stream_pct = doc
        .map(|d| {
            let pct = (d.stream_offset.saturating_mul(100)) / d.total_file_bytes.max(1);
            format!("{pct}%")
        })
        .unwrap_or_else(|| "0%".to_string());

    let active_mode = doc.map(|d| d.view_mode);

    let on_toggle_sidebar = cb.on_toggle_sidebar;
    let on_open = cb.on_open;
    let on_save = cb.on_save;
    let on_undo = cb.on_undo;
    let on_redo = cb.on_redo;
    let on_format = cb.on_format;
    let on_copy = cb.on_copy;
    let on_toggle_wrap = cb.on_toggle_wrap;
    let on_stream_prev = cb.on_stream_prev;
    let on_stream_jump = cb.on_stream_jump;
    let on_stream_next = cb.on_stream_next;
    let on_stream_edit = cb.on_stream_edit;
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
        let mode_supported = match mode {
            ViewMode::Preview | ViewMode::Split => supports_preview,
            ViewMode::Raw | ViewMode::Hex => true,
        };
        let on_mode_click = on_mode.clone();
        let pill = div()
            .id(SharedString::from(format!("mode-{}", mode.label())))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if is_active {
                theme.bg_elevated
            } else {
                theme.bg_input
            })
            .text_color(if is_active {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .when(!mode_supported, |el| el.opacity(0.42))
            .when(mode_supported, |el| {
                el.cursor_pointer()
                    .hover(|s| {
                        if is_active {
                            s
                        } else {
                            s.text_color(theme.text_secondary)
                        }
                    })
                    .on_click(move |_ev, window, cx| {
                        on_mode_click(mode, window, cx);
                    })
            })
            .child(SharedString::from(mode.label()));
        mode_pills = mode_pills.child(pill);
    }

    let action_btn = |id: &'static str,
                      label: &'static str,
                      enabled: bool,
                      active: bool,
                      handler: ToolbarAction| {
        let base = div()
            .id(id)
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(4.0))
            .text_xs()
            .whitespace_nowrap()
            .when(active, |el| el.bg(theme.bg_elevated))
            .text_color(if active {
                theme.text_accent
            } else if enabled {
                theme.text_secondary
            } else {
                theme.text_muted
            })
            .when(!enabled, |el| el.opacity(0.5));
        if enabled {
            base.cursor_pointer()
                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| handler(ev, window, cx))
                .child(label)
        } else {
            base.child(label)
        }
    };

    let opt_action_btn = |id: &'static str,
                          label: &'static str,
                          enabled: bool,
                          active: bool,
                          handler: Option<ToolbarAction>| {
        let clickable = enabled && handler.is_some();
        let base = div()
            .id(id)
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(4.0))
            .text_xs()
            .whitespace_nowrap()
            .when(active, |el| el.bg(theme.bg_elevated))
            .text_color(if active {
                theme.text_accent
            } else if clickable {
                theme.text_secondary
            } else {
                theme.text_muted
            })
            .when(!clickable, |el| el.opacity(0.5));
        if let Some(cb) = handler.filter(|_| enabled) {
            base.cursor_pointer()
                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child(label)
        } else {
            base.child(label)
        }
    };

    let divider = || {
        div()
            .w(px(1.0))
            .h(px(14.0))
            .mx(px(3.0))
            .bg(theme.border_subtle)
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .h(px(34.0))
        .w_full()
        .px(px(10.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(action_btn(
                    "tb-sidebar",
                    "Files",
                    true,
                    sidebar_open,
                    on_toggle_sidebar,
                ))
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
                .flex_shrink_0()
                .gap(px(2.0))
                .when(is_streaming, |el| {
                    el.child(action_btn(
                        "tb-stream-prev",
                        "◀",
                        true,
                        false,
                        on_stream_prev,
                    ))
                    .child(
                        div()
                            .id("tb-stream-jump")
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .text_xs()
                            .text_color(theme.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                            .on_click(move |ev, window, cx| on_stream_jump(ev, window, cx))
                            .child(SharedString::from(stream_pct)),
                    )
                    .child(action_btn(
                        "tb-stream-next",
                        "▶",
                        true,
                        false,
                        on_stream_next,
                    ))
                    .when(streaming_can_edit, |el| {
                        el.child(action_btn(
                            "tb-stream-edit",
                            if streaming_editing {
                                "Editing"
                            } else {
                                "Edit Window"
                            },
                            true,
                            streaming_editing,
                            on_stream_edit,
                        ))
                    })
                    .child(divider())
                })
                .child(action_btn("tb-open", "Open", true, false, on_open))
                .child(action_btn("tb-save", "Save", doc.is_some(), false, on_save))
                .child(action_btn("tb-undo", "Undo", can_undo, false, on_undo))
                .child(action_btn("tb-redo", "Redo", can_redo, false, on_redo))
                .child(action_btn(
                    "tb-format",
                    "Format",
                    can_format,
                    false,
                    on_format,
                ))
                .child(action_btn("tb-copy", "Copy", doc.is_some(), false, on_copy))
                .child(action_btn(
                    "tb-wrap",
                    "Wrap",
                    doc.is_some(),
                    word_wrap,
                    on_toggle_wrap,
                ))
                .child(divider())
                .child(opt_action_btn(
                    "tb-diff",
                    "Diff",
                    doc.is_some(),
                    extra.diff_active,
                    extra_cb.on_diff,
                ))
                .child(opt_action_btn(
                    "tb-two-pane",
                    "2-Pane",
                    doc.is_some(),
                    extra.two_pane_split,
                    extra_cb.on_toggle_two_pane_split,
                ))
                .child(opt_action_btn(
                    "tb-bookmarks",
                    if has_bookmarks { "★ Mark" } else { "Mark" },
                    doc.is_some(),
                    has_bookmarks,
                    extra_cb.on_bookmarks,
                ))
                .child(opt_action_btn(
                    "tb-dev-drawer",
                    "Dev",
                    true,
                    extra.dev_drawer_open,
                    extra_cb.on_toggle_dev_drawer,
                ))
                .child(opt_action_btn(
                    "tb-settings",
                    "⚙",
                    true,
                    false,
                    extra_cb.on_open_settings,
                )),
        )
        .when(doc.is_some(), |el| el.child(mode_pills))
        .into_any_element()
}
