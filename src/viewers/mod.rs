pub mod archive_view;
pub mod cache;
pub mod diff_view;
pub mod hex_view;
pub mod image_view;
pub mod json_view;
pub mod log_view;
pub mod markdown_view;
pub mod sqlite_view;
pub mod structured_view;
pub mod table_view;
pub mod text_editor;

pub use cache::ViewCache;
pub use text_editor::{
    EditorAltClickFn, EditorColumnDragFn, EditorContextMenuFn, EditorMouseDownFn,
    EditorMouseMoveFn, EditorMouseUpFn, EditorOptions, EditorScrollWheelFn, TextEditorCallbacks,
};

use crate::document::{Document, FileKind, ViewMode};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, Styled, Window, div, prelude::*, px, relative};
use std::collections::HashSet;
use std::sync::OnceLock;

pub type ViewerClickAction = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type ViewerFilterAction = Box<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;
pub type ViewerPathAction = Box<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type ViewerJumpAction = Box<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type ViewerDelimiterAction = Box<dyn Fn(Option<char>, &mut Window, &mut gpui::App)>;
pub type ViewerSortAction = Box<dyn Fn(Option<(usize, bool)>, &mut Window, &mut gpui::App)>;
pub type ViewerSplitAction = Box<dyn Fn(f32, &mut Window, &mut gpui::App)>;
pub type ViewerOffsetAction = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type ViewerPageAction = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type ViewerZoomAction = Box<dyn Fn(Option<f32>, &mut Window, &mut gpui::App)>;
pub type ViewerTableEditAction = Box<dyn Fn(usize, usize, String, &mut Window, &mut gpui::App)>;

fn empty_collapsed_set() -> &'static HashSet<String> {
    static EMPTY: OnceLock<HashSet<String>> = OnceLock::new();
    EMPTY.get_or_init(HashSet::new)
}

pub struct ViewerState<'a> {
    pub split_ratio: f32,
    pub json_collapsed: &'a HashSet<String>,
    pub json_query: &'a str,
    pub table_sort: Option<(usize, bool)>,
    pub table_delimiter: Option<char>,
    pub table_page: usize,
    pub table_editing_cell: Option<(usize, usize)>,
    pub table_editing_text: &'a str,
    pub log_query: &'a str,
    pub log_page: usize,
    pub log_follow: bool,
    pub hex_selected_offset: usize,
    pub hex_stream_bytes: Option<&'a [u8]>,
    pub image_zoom: Option<f32>,
    pub sqlite_table: Option<&'a str>,
    pub sqlite_page: usize,
    pub editor_word_wrap: bool,
    pub editor_font_size: f32,
    pub editor_tab_size: usize,
    pub editor_font_family: Option<String>,
}

impl Default for ViewerState<'static> {
    fn default() -> Self {
        Self {
            split_ratio: 0.5,
            json_collapsed: empty_collapsed_set(),
            json_query: "",
            table_sort: None,
            table_delimiter: None,
            table_page: 0,
            table_editing_cell: None,
            table_editing_text: "",
            log_query: "",
            log_page: 0,
            log_follow: false,
            hex_selected_offset: 0,
            hex_stream_bytes: None,
            image_zoom: None,
            sqlite_table: None,
            sqlite_page: 0,
            editor_word_wrap: false,
            editor_font_size: 13.5,
            editor_tab_size: 4,
            editor_font_family: None,
        }
    }
}

pub struct ViewerCallbacks {
    pub on_format_json: ViewerClickAction,
    pub on_minify_json: ViewerClickAction,
    pub on_json_toggle_path: ViewerPathAction,
    pub on_json_copy_path: ViewerPathAction,
    pub on_jump_to_error: ViewerJumpAction,
    pub on_pretty_format_structured: ViewerClickAction,
    pub on_table_delimiter: ViewerDelimiterAction,
    pub on_table_sort: ViewerSortAction,
    pub on_table_page: ViewerPageAction,
    pub on_table_copy_json: ViewerClickAction,
    pub on_table_copy_markdown: ViewerClickAction,
    pub on_table_edit_cell: ViewerTableEditAction,
    pub on_hex_prev: ViewerClickAction,
    pub on_hex_next: ViewerClickAction,
    pub on_hex_select_offset: ViewerOffsetAction,
    pub on_log_filter: ViewerFilterAction,
    pub on_log_page: ViewerPageAction,
    pub on_log_toggle_follow: ViewerClickAction,
    pub on_image_zoom: ViewerZoomAction,
    pub on_archive_open_entry: ViewerPathAction,
    pub on_sqlite_select_table: ViewerPathAction,
    pub on_sqlite_page: ViewerPageAction,
    pub on_open_url: ViewerPathAction,
    pub on_split_ratio: ViewerSplitAction,
    pub editor: TextEditorCallbacks,
}

pub fn render_document_view(
    doc: &Document,
    cache: &ViewCache,
    theme: &Theme,
    window: &Window,
    is_editor_focused: bool,
    scroll_offset: usize,
    cb: ViewerCallbacks,
) -> AnyElement {
    render_document_view_ex(
        doc,
        cache,
        theme,
        window,
        is_editor_focused,
        scroll_offset,
        ViewerState::default(),
        cb,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn render_document_view_ex(
    doc: &Document,
    cache: &ViewCache,
    theme: &Theme,
    window: &Window,
    is_editor_focused: bool,
    scroll_offset: usize,
    state: ViewerState<'_>,
    cb: ViewerCallbacks,
) -> AnyElement {
    let editor_opts = EditorOptions {
        word_wrap: state.editor_word_wrap,
        font_size: state.editor_font_size,
        tab_size: state.editor_tab_size,
        font_family: state.editor_font_family.clone(),
    };

    match doc.view_mode {
        ViewMode::Hex => hex_view::render_hex_view(
            doc,
            theme,
            state.hex_selected_offset,
            state.hex_stream_bytes,
            cb.on_hex_prev,
            cb.on_hex_next,
            cb.on_hex_select_offset,
        ),
        ViewMode::Raw => text_editor::render_text_editor_with_options(
            doc,
            theme,
            window,
            is_editor_focused,
            scroll_offset,
            editor_opts,
            cb.editor,
        ),
        ViewMode::Preview => render_preview(doc, cache, theme, &state, cb),
        ViewMode::Split => {
            let ratio = state.split_ratio.clamp(0.2, 0.8);
            let next_ratio = if (ratio - 0.5).abs() > 0.02 {
                0.5
            } else {
                0.62
            };
            let on_split = cb.on_split_ratio;
            let left = text_editor::render_text_editor_with_options(
                doc,
                theme,
                window,
                is_editor_focused,
                scroll_offset,
                editor_opts,
                TextEditorCallbacks {
                    on_mouse_down: cb.editor.on_mouse_down.clone(),
                    on_mouse_move: cb.editor.on_mouse_move.clone(),
                    on_mouse_up: cb.editor.on_mouse_up.clone(),
                    on_scroll_wheel: cb.editor.on_scroll_wheel.clone(),
                    on_context_menu: cb.editor.on_context_menu.clone(),
                    on_alt_click: cb.editor.on_alt_click.clone(),
                    on_column_drag: cb.editor.on_column_drag.clone(),
                },
            );
            let right_cb = ViewerCallbacks {
                on_format_json: cb.on_format_json,
                on_minify_json: cb.on_minify_json,
                on_json_toggle_path: cb.on_json_toggle_path,
                on_json_copy_path: cb.on_json_copy_path,
                on_jump_to_error: cb.on_jump_to_error,
                on_pretty_format_structured: cb.on_pretty_format_structured,
                on_table_delimiter: cb.on_table_delimiter,
                on_table_sort: cb.on_table_sort,
                on_table_page: cb.on_table_page,
                on_table_copy_json: cb.on_table_copy_json,
                on_table_copy_markdown: cb.on_table_copy_markdown,
                on_table_edit_cell: cb.on_table_edit_cell,
                on_hex_prev: cb.on_hex_prev,
                on_hex_next: cb.on_hex_next,
                on_hex_select_offset: cb.on_hex_select_offset,
                on_log_filter: cb.on_log_filter,
                on_log_page: cb.on_log_page,
                on_log_toggle_follow: cb.on_log_toggle_follow,
                on_image_zoom: cb.on_image_zoom,
                on_archive_open_entry: cb.on_archive_open_entry,
                on_sqlite_select_table: cb.on_sqlite_select_table,
                on_sqlite_page: cb.on_sqlite_page,
                on_open_url: cb.on_open_url,
                on_split_ratio: Box::new(|_, _, _| {}),
                editor: cb.editor,
            };
            let right = render_preview(doc, cache, theme, &state, right_cb);

            let divider = div()
                .id("split-divider")
                .flex()
                .items_center()
                .justify_center()
                .w(px(5.0))
                .h_full()
                .flex_shrink_0()
                .cursor_col_resize()
                .hover(|s| s.bg(theme.hover_bg))
                .on_click(move |_ev, window, cx| {
                    on_split(next_ratio, window, cx);
                })
                .child(div().w(px(1.0)).h_full().bg(theme.border_subtle));

            div()
                .flex()
                .flex_row()
                .size_full()
                .child(div().w(relative(ratio)).h_full().overflow_hidden().child(left))
                .child(divider)
                .child(
                    div()
                        .w(relative(1.0 - ratio))
                        .flex_1()
                        .h_full()
                        .overflow_hidden()
                        .child(right),
                )
                .into_any_element()
        }
    }
}

fn render_preview(
    doc: &Document,
    cache: &ViewCache,
    theme: &Theme,
    state: &ViewerState<'_>,
    cb: ViewerCallbacks,
) -> AnyElement {
    match doc.kind {
        FileKind::Markdown => markdown_view::render_markdown_view(
            doc,
            cache.get_markdown(doc),
            theme,
            cb.on_open_url,
        ),
        FileKind::Json => json_view::render_json_view(
            doc,
            cache.get_json(doc),
            theme,
            state.json_collapsed,
            state.json_query,
            cb.on_format_json,
            cb.on_minify_json,
            cb.on_json_toggle_path,
            cb.on_json_copy_path,
            cb.on_jump_to_error,
        ),
        FileKind::Yaml | FileKind::Toml | FileKind::Xml => structured_view::render_structured_view(
            doc,
            cache.get_structured(doc),
            theme,
            cb.on_pretty_format_structured,
            cb.on_jump_to_error,
        ),
        FileKind::Csv | FileKind::Tsv => table_view::render_table_view(
            doc,
            cache.get_table(doc),
            theme,
            state.table_delimiter,
            state.table_sort,
            state.table_page,
            state.table_editing_cell,
            state.table_editing_text,
            cb.on_table_delimiter,
            cb.on_table_sort,
            cb.on_table_page,
            cb.on_table_copy_json,
            cb.on_table_copy_markdown,
            cb.on_table_edit_cell,
        ),
        FileKind::Log => log_view::render_log_view(
            doc,
            cache.get_log(doc),
            theme,
            state.log_query,
            state.log_page,
            state.log_follow,
            cb.on_log_filter,
            cb.on_log_page,
            cb.on_log_toggle_follow,
        ),
        FileKind::Diff => diff_view::render_diff_view(doc, theme),
        FileKind::Image => {
            image_view::render_image_view(doc, theme, state.image_zoom, cb.on_image_zoom)
        }
        FileKind::Archive => {
            archive_view::render_archive_view(doc, theme, cb.on_archive_open_entry)
        }
        FileKind::Sqlite => sqlite_view::render_sqlite_view(
            doc,
            theme,
            state.sqlite_table,
            state.sqlite_page,
            cb.on_sqlite_select_table,
            cb.on_sqlite_page,
        ),
        FileKind::Binary => hex_view::render_hex_view(
            doc,
            theme,
            state.hex_selected_offset,
            state.hex_stream_bytes,
            cb.on_hex_prev,
            cb.on_hex_next,
            cb.on_hex_select_offset,
        ),
        FileKind::PlainText | FileKind::Code(_) => div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(theme.bg_surface)
            .text_sm()
            .text_color(theme.text_muted)
            .child("No preview available for this format — switch to Raw or Hex.")
            .into_any_element(),
    }
}
