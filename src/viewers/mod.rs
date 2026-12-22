pub mod cache;
pub mod hex_view;
pub mod json_view;
pub mod log_view;
pub mod markdown_view;
pub mod table_view;
pub mod text_editor;

pub use cache::ViewCache;
pub use text_editor::{EditorMouseDownFn, EditorMouseMoveFn, EditorMouseUpFn, TextEditorCallbacks};

use crate::document::{Document, FileKind, ViewMode};
use crate::theme::Theme;
use gpui::{AnyElement, ClickEvent, IntoElement, ParentElement, Styled, Window, div, px};

pub type ViewerClickAction = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type ViewerFilterAction = Box<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;

pub struct ViewerCallbacks {
    pub on_format_json: ViewerClickAction,
    pub on_minify_json: ViewerClickAction,
    pub on_hex_prev: ViewerClickAction,
    pub on_hex_next: ViewerClickAction,
    pub on_log_filter: ViewerFilterAction,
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
    match doc.view_mode {
        ViewMode::Hex => hex_view::render_hex_view(doc, theme, cb.on_hex_prev, cb.on_hex_next),
        ViewMode::Raw => text_editor::render_text_editor(
            doc,
            theme,
            window,
            is_editor_focused,
            scroll_offset,
            cb.editor,
        ),
        ViewMode::Preview => {
            render_preview(doc, cache, theme, window, is_editor_focused, scroll_offset, cb)
        }
        ViewMode::Split => {
            let left = text_editor::render_text_editor(
                doc,
                theme,
                window,
                is_editor_focused,
                scroll_offset,
                TextEditorCallbacks {
                    on_mouse_down: cb.editor.on_mouse_down.clone(),
                    on_mouse_move: cb.editor.on_mouse_move.clone(),
                    on_mouse_up: cb.editor.on_mouse_up.clone(),
                },
            );
            let right = render_preview(doc, cache, theme, window, false, scroll_offset, cb);
            div()
                .flex()
                .flex_row()
                .size_full()
                .child(div().flex_1().h_full().child(left))
                .child(div().w(px(1.0)).h_full().bg(theme.border_subtle))
                .child(div().flex_1().h_full().child(right))
                .into_any_element()
        }
    }
}

fn render_preview(
    doc: &Document,
    cache: &ViewCache,
    theme: &Theme,
    window: &Window,
    is_editor_focused: bool,
    scroll_offset: usize,
    cb: ViewerCallbacks,
) -> AnyElement {
    match doc.kind {
        FileKind::Markdown => markdown_view::render_markdown_view(doc, cache.get_markdown(doc), theme),
        FileKind::Json => json_view::render_json_view(
            doc,
            cache.get_json(doc),
            theme,
            cb.on_format_json,
            cb.on_minify_json,
        ),
        FileKind::Csv | FileKind::Tsv => {
            table_view::render_table_view(doc, cache.get_table(doc), theme)
        }
        FileKind::Log => log_view::render_log_view(doc, cache.get_log(doc), theme, cb.on_log_filter),
        FileKind::Binary => hex_view::render_hex_view(doc, theme, cb.on_hex_prev, cb.on_hex_next),
        _ => text_editor::render_text_editor(
            doc,
            theme,
            window,
            is_editor_focused,
            scroll_offset,
            cb.editor,
        ),
    }
}
