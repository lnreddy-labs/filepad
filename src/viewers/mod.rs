pub mod archive_view;
pub mod cache;
pub mod diff_view;
pub mod extras_view;
pub mod hex_view;
pub mod image_view;
pub mod json_view;
pub mod log_view;
pub mod markdown_view;
pub mod sqlite_view;
pub mod structured_view;
pub mod table_view;
pub mod text_editor;

pub use archive_view::{ArchiveViewCallbacks, ArchiveViewOptions, ArchiveViewSort};
pub use cache::{DEFAULT_JSONL_PAGE_SIZE, DEFAULT_TABLE_PAGE_SIZE, SpreadsheetCacheKey, ViewCache};
pub use diff_view::{DiffLayoutMode, DiffViewCallbacks, DiffViewOptions};
pub use extras_view::{
    CertificateViewCallbacks, CertificateViewOptions, DevToolTab, DevToolsDrawerCallbacks,
    DevToolsDrawerOptions, EnvViewCallbacks, EnvViewOptions, HarViewCallbacks, HarViewOptions,
    NotebookViewCallbacks, NotebookViewOptions, ParquetViewCallbacks, ParquetViewOptions,
    SpreadsheetViewCallbacks, SpreadsheetViewOptions, SvgBackdrop, SvgViewCallbacks,
    SvgViewOptions,
};
pub use hex_view::{HexCopyFormat, HexEndianness, HexViewCallbacks, HexViewMode, HexViewOptions};
pub use image_view::{ImageViewCallbacks, ImageViewOptions};
pub use json_view::{JsonViewCallbacks, JsonViewOptions};
pub use log_view::{LOG_DENSITY_BUCKETS, LogFilterFocus, LogViewCallbacks, LogViewOptions};
pub use markdown_view::{MarkdownViewCallbacks, MarkdownViewOptions};
pub use sqlite_view::{
    SQLITE_ROWS_PER_PAGE, SqliteExportFormat, SqliteInputFocus, SqliteViewCallbacks,
    SqliteViewOptions,
};
pub use structured_view::{StructuredViewCallbacks, StructuredViewOptions};
pub use table_view::{TableFilterFocus, TableViewCallbacks, TableViewOptions};
pub use text_editor::{
    EditorAltClickFn, EditorColumnDragFn, EditorContextMenuFn, EditorLineActionFn,
    EditorMouseDownFn, EditorMouseMoveFn, EditorMouseUpFn, EditorOptions, EditorOptionsEx,
    EditorScrollWheelFn, TextEditorCallbacks, TextEditorCallbacksEx,
};

use crate::document::{Document, FileKind, ViewMode};
use crate::formats::detect::{SubFormat, detect_sub_format};
use crate::formats::diff_engine::{DiffDocument, parse_unified_patch};
use crate::formats::hex::{DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE};
use crate::theme::Theme;
use gpui::{
    AnyElement, Bounds, ClickEvent, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, Styled, Window, canvas, div, prelude::*, px, relative,
};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

pub type ViewerClickAction = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type ViewerFilterAction = Box<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;
pub type ViewerPathAction = Box<dyn Fn(String, &mut Window, &mut gpui::App)>;
pub type ViewerJumpAction = Box<dyn Fn(usize, usize, &mut Window, &mut gpui::App)>;
pub type ViewerDelimiterAction = Box<dyn Fn(Option<char>, &mut Window, &mut gpui::App)>;
pub type ViewerSortAction = Box<dyn Fn(Option<(usize, bool)>, &mut Window, &mut gpui::App)>;
pub type ViewerSplitAction = Box<dyn Fn(f32, &mut Window, &mut gpui::App)>;
pub type ViewerSplitDragAction = Box<dyn Fn(bool, &mut Window, &mut gpui::App)>;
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

/// Full Phase 0-3 viewer state for [`render_document_view_full`].
pub struct FullViewerState<'a> {
    pub split_ratio: f32,
    pub is_dragging_split: bool,
    pub editor: EditorOptionsEx<'a>,
    pub json: JsonViewOptions<'a>,
    pub table: TableViewOptions<'a>,
    pub log: LogViewOptions<'a>,
    pub sqlite: SqliteViewOptions<'a>,
    pub markdown: MarkdownViewOptions<'a>,
    pub structured: StructuredViewOptions<'a>,
    pub hex: HexViewOptions<'a>,
    pub archive: ArchiveViewOptions<'a>,
    pub image: ImageViewOptions<'a>,
    pub diff: DiffViewOptions<'a>,
    /// Optional pre-computed live diff document (e.g. Diff Two Tabs / Diff Clipboard / Diff vs Disk).
    pub live_diff_doc: Option<&'a DiffDocument>,
    pub spreadsheet: SpreadsheetViewOptions<'a>,
    pub spreadsheet_sheet_index: usize,
    pub spreadsheet_page: usize,
    pub parquet: ParquetViewOptions<'a>,
    pub parquet_page: usize,
    pub env: EnvViewOptions<'a>,
    pub certificate: CertificateViewOptions<'a>,
    pub har: HarViewOptions<'a>,
    pub notebook: NotebookViewOptions<'a>,
    pub svg: SvgViewOptions<'a>,
}

/// Full Phase 0-3 viewer callbacks for [`render_document_view_full`].
pub struct FullViewerCallbacks {
    pub on_split_ratio: ViewerSplitAction,
    pub on_split_drag: ViewerSplitDragAction,
    pub editor: TextEditorCallbacksEx,
    pub json: JsonViewCallbacks,
    pub table: TableViewCallbacks,
    pub log: LogViewCallbacks,
    pub sqlite: SqliteViewCallbacks,
    pub markdown: MarkdownViewCallbacks,
    pub structured: StructuredViewCallbacks,
    pub hex: HexViewCallbacks,
    pub archive: ArchiveViewCallbacks,
    pub image: ImageViewCallbacks,
    pub diff: DiffViewCallbacks,
    pub spreadsheet: SpreadsheetViewCallbacks,
    pub parquet: ParquetViewCallbacks,
    pub env: EnvViewCallbacks,
    pub certificate: CertificateViewCallbacks,
    pub har: HarViewCallbacks,
    pub notebook: NotebookViewCallbacks,
    pub svg: SvgViewCallbacks,
}

/// Render a real mouse-drag resizable horizontal split pane with double-click reset to `0.5`.
#[allow(clippy::too_many_arguments)]
pub fn render_resizable_split_panes(
    id_prefix: &'static str,
    left: AnyElement,
    right: AnyElement,
    split_ratio: f32,
    is_dragging: bool,
    theme: &Theme,
    on_split_ratio: ViewerSplitAction,
    on_split_drag: ViewerSplitDragAction,
) -> AnyElement {
    let ratio = split_ratio.clamp(0.2, 0.8);
    let container_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
    let on_ratio = Rc::new(on_split_ratio);
    let on_drag = Rc::new(on_split_drag);

    let bounds_capture = container_bounds.clone();
    let bounds_tracker = canvas(
        move |bounds, _window, _cx| {
            bounds_capture.set(Some(bounds));
        },
        |_bounds, _, _window, _cx| {},
    )
    .absolute()
    .inset_0();

    let on_ratio_dbl = on_ratio.clone();
    let on_drag_down = on_drag.clone();
    let divider = div()
        .id((id_prefix, 1usize))
        .flex()
        .items_center()
        .justify_center()
        .w(px(6.0))
        .h_full()
        .flex_shrink_0()
        .cursor_col_resize()
        .bg(if is_dragging {
            theme.hover_bg
        } else {
            theme.bg_app
        })
        .hover(|s| s.bg(theme.hover_bg))
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            if ev.click_count >= 2 {
                on_drag_down(false, window, cx);
                on_ratio_dbl(0.5, window, cx);
            } else {
                on_drag_down(true, window, cx);
            }
        })
        .child(
            div()
                .w(px(if is_dragging { 2.0 } else { 1.0 }))
                .h_full()
                .bg(if is_dragging {
                    theme.accent
                } else {
                    theme.border_subtle
                }),
        );

    let bounds_move = container_bounds;
    let on_ratio_move = on_ratio;
    let on_drag_up = on_drag;
    let mut container = div()
        .id((id_prefix, 0usize))
        .relative()
        .flex()
        .flex_row()
        .size_full()
        .child(bounds_tracker)
        .child(
            div()
                .w(relative(ratio))
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .child(left),
        )
        .child(divider)
        .child(
            div()
                .w(relative(1.0 - ratio))
                .flex_1()
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .child(right),
        );

    if is_dragging {
        container = container
            .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
                if let Some(b) = bounds_move.get() {
                    let width = f32::from(b.size.width);
                    if width > 10.0 {
                        let rel = ((f32::from(ev.position.x) - f32::from(b.origin.x)) / width)
                            .clamp(0.2, 0.8);
                        on_ratio_move(rel, window, cx);
                    }
                }
            })
            .on_mouse_up(MouseButton::Left, move |_ev: &MouseUpEvent, window, cx| {
                on_drag_up(false, window, cx);
            });
    }

    container.into_any_element()
}

/// Detect the effective [`SubFormat`] for a document using its path, bytes, and text.
pub fn doc_sub_format(doc: &Document) -> Option<SubFormat> {
    let bytes: &[u8] = if let Some(ref mem) = doc.in_memory_bytes {
        mem.as_slice()
    } else if !doc.raw_bytes.is_empty() {
        doc.raw_bytes.as_slice()
    } else {
        doc.text.as_bytes()
    };
    detect_sub_format(doc.path.as_deref(), bytes, &doc.text)
}

/// Full Phase 0-3 document viewer router backed by `ViewCache` (zero per-frame disk/SQLite I/O)
/// and supporting all Wave 3 `render_*_ex` viewers plus `extras_view` sub-formats and drag-resizable splits.
#[allow(clippy::too_many_arguments)]
pub fn render_document_view_full(
    doc: &Document,
    cache: &mut ViewCache,
    theme: &Theme,
    window: &Window,
    is_editor_focused: bool,
    scroll_offset: usize,
    state: FullViewerState<'_>,
    cb: FullViewerCallbacks,
) -> AnyElement {
    match doc.view_mode {
        ViewMode::Hex => render_hex_full(doc, cache, theme, state.hex, cb.hex),
        ViewMode::Raw => text_editor::render_text_editor_ex(
            doc,
            theme,
            window,
            is_editor_focused,
            scroll_offset,
            state.editor,
            cb.editor,
        ),
        ViewMode::Preview => render_preview_full(doc, cache, theme, state, cb),
        ViewMode::Split => {
            let ratio = state.split_ratio;
            let dragging = state.is_dragging_split;
            let on_split_ratio = cb.on_split_ratio;
            let on_split_drag = cb.on_split_drag;

            let left = text_editor::render_text_editor_ex(
                doc,
                theme,
                window,
                is_editor_focused,
                scroll_offset,
                state.editor.clone(),
                TextEditorCallbacksEx {
                    base: TextEditorCallbacks {
                        on_mouse_down: cb.editor.base.on_mouse_down.clone(),
                        on_mouse_move: cb.editor.base.on_mouse_move.clone(),
                        on_mouse_up: cb.editor.base.on_mouse_up.clone(),
                        on_scroll_wheel: cb.editor.base.on_scroll_wheel.clone(),
                        on_context_menu: cb.editor.base.on_context_menu.clone(),
                        on_alt_click: cb.editor.base.on_alt_click.clone(),
                        on_column_drag: cb.editor.base.on_column_drag.clone(),
                    },
                    on_toggle_bookmark: cb.editor.on_toggle_bookmark.clone(),
                    on_toggle_fold: cb.editor.on_toggle_fold.clone(),
                    on_scroll_to_line: cb.editor.on_scroll_to_line.clone(),
                },
            );
            let right_cb = FullViewerCallbacks {
                on_split_ratio: Box::new(|_, _, _| {}),
                on_split_drag: Box::new(|_, _, _| {}),
                editor: cb.editor,
                json: cb.json,
                table: cb.table,
                log: cb.log,
                sqlite: cb.sqlite,
                markdown: cb.markdown,
                structured: cb.structured,
                hex: cb.hex,
                archive: cb.archive,
                image: cb.image,
                diff: cb.diff,
                spreadsheet: cb.spreadsheet,
                parquet: cb.parquet,
                env: cb.env,
                certificate: cb.certificate,
                har: cb.har,
                notebook: cb.notebook,
                svg: cb.svg,
            };
            let right = render_preview_full(doc, cache, theme, state, right_cb);

            render_resizable_split_panes(
                "doc-split",
                left,
                right,
                ratio,
                dragging,
                theme,
                on_split_ratio,
                on_split_drag,
            )
        }
    }
}

fn render_hex_full(
    doc: &Document,
    cache: &mut ViewCache,
    theme: &Theme,
    opts: HexViewOptions<'_>,
    cb: HexViewCallbacks,
) -> AnyElement {
    if doc.is_streaming && opts.stream_bytes.is_none() {
        let page_bytes = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;
        let offset = (doc.hex_page as u64).saturating_mul(page_bytes as u64);
        let stream_owned: Option<Vec<u8>> = cache
            .get_or_load_hex_stream_page(doc, offset, page_bytes)
            .map(|b| b.to_vec());
        let local_opts = HexViewOptions {
            stream_bytes: stream_owned.as_deref(),
            ..opts
        };
        return hex_view::render_hex_view_ex(doc, theme, local_opts, cb);
    }
    hex_view::render_hex_view_ex(doc, theme, opts, cb)
}

fn render_preview_full(
    doc: &Document,
    cache: &mut ViewCache,
    theme: &Theme,
    state: FullViewerState<'_>,
    cb: FullViewerCallbacks,
) -> AnyElement {
    // 1. Live in-memory DiffDocument (e.g. Diff Two Tabs / Clipboard / Disk)
    if doc.kind == FileKind::Diff {
        if let Some(live) = state.live_diff_doc {
            return diff_view::render_diff_document(live, theme, state.diff, cb.diff);
        }
        let query_key = if state.diff.semantic_mode {
            "patch:semantic"
        } else {
            "patch:raw"
        };
        let cached = cache
            .get_or_load_diff_doc(doc, query_key, || parse_unified_patch(&doc.text))
            .clone();
        return diff_view::render_diff_view_ex(doc, Some(&cached), theme, state.diff, cb.diff);
    }

    // 2. Specialized SubFormats (Spreadsheet, Parquet, Env, Certificate, HAR, Notebook, SVG, JSONL)
    if let Some(sub) = doc_sub_format(doc) {
        match sub {
            SubFormat::Spreadsheet => {
                let key = SpreadsheetCacheKey {
                    sheet_index: state.spreadsheet_sheet_index,
                    page: state.spreadsheet_page,
                    page_size: 200,
                    filter: state.spreadsheet.filter.to_string(),
                    sort_col: state.spreadsheet.sort.map(|(c, _)| c),
                    sort_asc: state.spreadsheet.sort.map(|(_, a)| a).unwrap_or(true),
                };
                let res = cache.get_or_load_spreadsheet(doc, key).clone();
                return match res {
                    Ok(ref view) => extras_view::render_spreadsheet_view(
                        Some(view),
                        None,
                        theme,
                        state.spreadsheet,
                        cb.spreadsheet,
                    ),
                    Err(ref err) => extras_view::render_spreadsheet_view(
                        None,
                        Some(err.as_str()),
                        theme,
                        state.spreadsheet,
                        cb.spreadsheet,
                    ),
                };
            }
            SubFormat::Parquet => {
                let res = cache
                    .get_or_load_parquet(doc, state.parquet_page, 100)
                    .clone();
                return match res {
                    Ok(ref preview) => extras_view::render_parquet_view(
                        Some(preview),
                        None,
                        theme,
                        state.parquet,
                        cb.parquet,
                    ),
                    Err(ref err) => extras_view::render_parquet_view(
                        None,
                        Some(err.as_str()),
                        theme,
                        state.parquet,
                        cb.parquet,
                    ),
                };
            }
            SubFormat::Env => {
                return extras_view::render_env_view(doc, None, theme, state.env, cb.env);
            }
            SubFormat::Certificate => {
                return extras_view::render_certificate_view(
                    doc,
                    None,
                    theme,
                    state.certificate,
                    cb.certificate,
                );
            }
            SubFormat::Har => {
                return extras_view::render_har_view(doc, None, theme, state.har, cb.har);
            }
            SubFormat::Notebook => {
                return extras_view::render_notebook_view(
                    doc,
                    None,
                    theme,
                    state.notebook,
                    cb.notebook,
                );
            }
            SubFormat::Svg => {
                return extras_view::render_svg_view(doc, theme, state.svg, cb.svg);
            }
            SubFormat::Jsonl => {
                let mut json_opts = state.json;
                json_opts.jsonl_mode = true;
                let cached_jsonl = cache
                    .get_or_load_jsonl(doc, json_opts.jsonl_page, DEFAULT_JSONL_PAGE_SIZE)
                    .clone();
                return json_view::render_json_view_ex(
                    doc,
                    None,
                    Some(&cached_jsonl),
                    theme,
                    json_opts,
                    cb.json,
                );
            }
            SubFormat::BinaryPlist => {
                // Fall through to Hex viewer below.
            }
        }
    }

    // 3. Standard FileKinds routed to Wave 3 `render_*_ex` viewers via `ViewCache`
    match doc.kind {
        FileKind::Markdown => {
            let parsed = cache.get_or_load_rich_markdown(doc).clone();
            markdown_view::render_markdown_view_ex(
                doc,
                Some(&parsed),
                theme,
                state.markdown,
                cb.markdown,
            )
        }
        FileKind::Json => {
            let max_nodes = state.json.max_nodes;
            if state.json.jsonl_mode {
                let cached_jsonl = cache
                    .get_or_load_jsonl(doc, state.json.jsonl_page, DEFAULT_JSONL_PAGE_SIZE)
                    .clone();
                let cached_json = cache.get_or_load_json(doc, max_nodes).clone();
                json_view::render_json_view_ex(
                    doc,
                    Some(&cached_json),
                    Some(&cached_jsonl),
                    theme,
                    state.json,
                    cb.json,
                )
            } else {
                let cached_json = cache.get_or_load_json(doc, max_nodes).clone();
                json_view::render_json_view_ex(
                    doc,
                    Some(&cached_json),
                    None,
                    theme,
                    state.json,
                    cb.json,
                )
            }
        }
        FileKind::Yaml | FileKind::Toml | FileKind::Xml => {
            cache.ensure_for_doc_force(doc);
            let cached_val = cache.get_structured(doc).cloned();
            let cached_tree = cache
                .get_or_load_structured_tree(doc, state.structured.max_nodes)
                .clone();
            structured_view::render_structured_view_ex(
                doc,
                cached_val.as_ref(),
                Some(&cached_tree),
                theme,
                state.structured,
                cb.structured,
            )
        }
        FileKind::Csv | FileKind::Tsv => {
            let cached_table = cache
                .get_or_load_table(
                    doc,
                    state.table.delimiter_override,
                    &state.table.query,
                    state.table.table_page,
                    state.table.rows_per_page,
                )
                .clone();
            table_view::render_table_view_ex(doc, Some(&cached_table), theme, state.table, cb.table)
        }
        FileKind::Log => {
            let cached_log = cache.get_or_load_log(doc).clone();
            let cached_buckets = cache
                .get_or_load_log_density_buckets(doc, LOG_DENSITY_BUCKETS)
                .to_vec();
            log_view::render_log_view_ex(
                doc,
                Some(&cached_log),
                Some(&cached_buckets),
                theme,
                state.log,
                cb.log,
            )
        }
        FileKind::Diff => {
            let cached = cache
                .get_or_load_diff_doc(doc, "patch:raw", || parse_unified_patch(&doc.text))
                .clone();
            diff_view::render_diff_view_ex(doc, Some(&cached), theme, state.diff, cb.diff)
        }
        FileKind::Image => {
            let meta = cache.get_or_load_image_meta(doc).clone();
            image_view::render_image_view_ex(doc, meta.as_ref(), theme, state.image, cb.image)
        }
        FileKind::Archive => {
            let listing = cache.get_or_load_archive_listing(doc, 0, 2_000).clone();
            archive_view::render_archive_view_ex(
                doc,
                listing.as_ref().ok(),
                theme,
                state.archive,
                cb.archive,
            )
        }
        FileKind::Sqlite => {
            let schema_res = cache.get_or_load_sqlite_schema(doc).clone();
            let active_table: Option<String> = state
                .sqlite
                .selected_table
                .map(|s| s.to_string())
                .or_else(|| {
                    schema_res
                        .as_ref()
                        .ok()
                        .and_then(|s| s.tables.first().map(|t| t.name.clone()))
                });
            let page_res = active_table.as_deref().map(|table_name| {
                cache
                    .get_or_load_sqlite_page(
                        doc,
                        table_name,
                        &state.sqlite.table_query,
                        state.sqlite.sqlite_page,
                        state.sqlite.rows_per_page,
                    )
                    .clone()
            });
            let query_res = if state.sqlite.show_query_results
                && !state.sqlite.sql_query_text.trim().is_empty()
            {
                cache
                    .get_sqlite_query_result(doc, state.sqlite.sql_query_text, 1_000)
                    .cloned()
            } else {
                None
            };
            sqlite_view::render_sqlite_view_ex(
                doc,
                Some(&schema_res),
                page_res.as_ref(),
                query_res.as_ref(),
                theme,
                state.sqlite,
                cb.sqlite,
            )
        }
        FileKind::Binary => render_hex_full(doc, cache, theme, state.hex, cb.hex),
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

// ---------------------------------------------------------------------------
// Backwards-compatible legacy entry points
// ---------------------------------------------------------------------------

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

            render_resizable_split_panes(
                "legacy-split",
                left,
                right,
                ratio,
                false,
                theme,
                on_split,
                Box::new(|_, _, _| {}),
            )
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
        FileKind::Markdown => {
            markdown_view::render_markdown_view(doc, cache.get_markdown(doc), theme, cb.on_open_url)
        }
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
