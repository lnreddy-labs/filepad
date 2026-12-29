use crate::document::{
    Document, EditKind, Encoding, FileKind, LineEnding, TabState, ViewMode, split_lines_cr_aware,
};
use crate::formats::analyze_file;
use crate::formats::archive::{
    extract_archive_all, extract_archive_entry, read_archive_entry_bytes,
};
use crate::formats::code::compute_fold_ranges;
use crate::formats::detect::{SubFormat, detect_file_kind, detect_sub_format};
use crate::formats::diff_engine::{DiffDocument, compute_text_diff};
use crate::formats::hex::{
    DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, find_hex_or_ascii_from, search_hex_in_file,
};
use crate::formats::json::{
    DEFAULT_JSON_MAX_NODES, canonicalize_json, minify_json, pretty_print_json,
};
use crate::formats::large_file::{
    STREAM_TEXT_WINDOW_BYTES, collect_folder_files, detect_large_file_encoding_and_binary,
    read_tail_delta_decoded, read_text_window_aligned, search_file_next_cancellable,
    search_file_prev, splice_file_range_with_encoding,
};
use crate::formats::log::{LogFilterSpec, LogLevelMask};
use crate::formats::markdown::{export_markdown_to_html, toggle_markdown_task};
use crate::formats::search::{
    FolderSearchHit, FolderSearchOptions, SearchMatch, SearchOptions, find_in_selection,
    next_match_index, prev_match_index, replace_match_at, replace_matches,
    search_in_folder_with_options, search_open_buffers,
};
use crate::formats::sqlite::{SqliteTableQuery, read_sqlite_blob};
use crate::formats::structured::{
    DEFAULT_STRUCTURED_MAX_NODES, convert_structured, pretty_print_toml, pretty_print_xml,
    pretty_print_yaml,
};
use crate::formats::table::{
    TableQuery, delete_csv_row, export_filtered_csv_from_text, insert_csv_column, insert_csv_row,
    parse_table, sniff_delimiter, table_to_json, table_to_markdown, update_csv_cell,
};
use crate::formats::text_nav::{
    SortLinesOptions, base64_decode_str, base64_encode_str, join_lines, move_down_sticky,
    move_left_wrapping, move_right_wrapping, move_up_sticky, remove_empty_lines, reverse_lines,
    selection_char_count, smart_home_col, sort_lines_ext, url_decode, url_encode, word_bounds_at,
    word_left_multiline, word_right_multiline,
};
use crate::session::{
    AppSettings, ExternalToolConfig, FileOpenTarget, IpcMessage, ScratchpadEntry, SessionState,
    TabSessionMeta, delete_scratchpad, derive_auto_title, generate_unique_buffer_id,
    load_external_tools, load_recovery_buffers, load_scratchpads, load_session, load_settings,
    parse_command_line_args, remove_recovery_buffer, remove_recovery_buffer_by_id,
    save_external_tools, save_recovery_buffer, save_recovery_buffer_by_id, save_scratchpad,
    save_session, save_settings, settings_file_path, should_exclude_from_recovery, tools_file_path,
};
use crate::theme::{Theme, ThemeKind};
use crate::ui::command_palette::{
    PaletteAction, PaletteCommand, filter_actions, render_command_palette_ex,
};
use crate::ui::context_menu::{ContextMenuItem, render_context_menu_clamped};
use crate::ui::find_bar::{
    FindBarCallbacks, FindBarExtra, FindBarExtraCallbacks, FindBarState, render_find_bar_ex,
};
use crate::ui::quick_open::{
    QuickOpenEntry, filter_quick_open_entries, parse_quick_open_query, render_quick_open_ex,
};
use crate::ui::settings_modal::{
    SettingsModalCallbacks, SettingsModalExtraCallbacks, SettingsModalState,
    render_settings_modal_ex,
};
use crate::ui::sidebar::{SidebarExtraCallbacks, SidebarState, render_sidebar_ex};
use crate::ui::status_bar::{
    StatusBarCallbacks, StatusBarExtra, StatusBarExtraCallbacks, render_status_bar_ex,
};
use crate::ui::tab_bar::{
    TabBarExtraCallbacks, TabBarProps, render_close_confirm_modal, render_tab_bar_ex,
};
use crate::ui::toolbar::{
    ToolbarCallbacks, ToolbarExtraCallbacks, ToolbarExtraState, render_toolbar_ex,
};
use crate::ui::welcome::render_welcome;
use crate::viewers::extras_view::render_devtools_drawer;
use crate::viewers::json_view::collect_collapsible_paths;
use crate::viewers::log_view::page_for_line_number;
use crate::viewers::sqlite_view::export_sqlite_grid;
use crate::viewers::{
    ArchiveViewCallbacks, ArchiveViewOptions, ArchiveViewSort, CertificateViewCallbacks,
    CertificateViewOptions, DEFAULT_TABLE_PAGE_SIZE, DevToolTab, DevToolsDrawerCallbacks,
    DevToolsDrawerOptions, DiffLayoutMode, DiffViewCallbacks, DiffViewOptions, EditorOptionsEx,
    EnvViewCallbacks, EnvViewOptions, FullViewerCallbacks, FullViewerState, HarViewCallbacks,
    HarViewOptions, HexCopyFormat, HexEndianness, HexViewCallbacks, HexViewMode, HexViewOptions,
    ImageViewCallbacks, ImageViewOptions, JsonViewCallbacks, JsonViewOptions, LogFilterFocus,
    LogViewCallbacks, LogViewOptions, MarkdownViewCallbacks, MarkdownViewOptions,
    NotebookViewCallbacks, NotebookViewOptions, ParquetViewCallbacks, ParquetViewOptions,
    SQLITE_ROWS_PER_PAGE, SpreadsheetViewCallbacks, SpreadsheetViewOptions, SqliteExportFormat,
    SqliteInputFocus, SqliteViewCallbacks, SqliteViewOptions, StructuredViewCallbacks,
    StructuredViewOptions, SvgBackdrop, SvgViewCallbacks, SvgViewOptions, TableFilterFocus,
    TableViewCallbacks, TableViewOptions, TextEditorCallbacks, TextEditorCallbacksEx, ViewCache,
    render_document_view_full, render_resizable_split_panes,
};
use crate::watcher::{FileWatcher, MacroOp, MacroRecorder, WatchEvent, run_external_tool};
use gpui::{
    ClipboardItem, Context, ExternalPaths, FocusHandle, Focusable, KeyDownEvent, Modifiers,
    MouseButton, ParentElement, Render, Styled, Window, div, prelude::*, px, rgba,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const STATUS_MESSAGE_TTL: Duration = Duration::from_secs(4);
const BG_POLL_INTERVAL: Duration = Duration::from_millis(250);
const RECOVERY_DEBOUNCE: Duration = Duration::from_millis(500);
const DEFAULT_FONT_SIZE: f32 = 13.5;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 24.0;
const FONT_SIZE_STEP: f32 = 1.0;
const MAX_CLOSED_TABS: usize = 30;
const MAX_PALETTE_MRU: usize = 20;

/// Startup configuration passed from `main.rs` into `FilepadApp`.
#[derive(Default)]
pub struct LaunchConfig {
    pub targets: Vec<FileOpenTarget>,
    pub diff_pair: Option<(PathBuf, PathBuf)>,
    pub read_only: bool,
    pub stdin_bytes: Option<Vec<u8>>,
    pub ipc_rx: Option<mpsc::Receiver<IpcMessage>>,
    pub restore_session: bool,
}

#[derive(Debug, Clone, Copy)]
enum ContextMenuTarget {
    Editor,
    Tab(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveViewerInput {
    SidebarFilter,
    JsonQuery,
    TableGlobalFilter,
    TableColFilter(usize),
    LogIncludeFilter,
    LogExcludeFilter,
    SqliteSqlQuery,
    SqliteTableFilter,
    StructuredFilter,
    HexSearch,
    ArchiveFilter,
    SpreadsheetFilter,
    HarFilter,
    DevToolsInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FindInFilesFocus {
    Query,
    Replace,
    IncludeGlob,
    ExcludeGlob,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingCloseAction {
    Tab(usize),
    Window,
}

#[derive(Debug, Clone)]
struct BuiltInDiffSource {
    left_label: String,
    left_text: String,
    right_label: String,
    right_text: String,
}

#[inline]
fn is_primary_mod(modifiers: &Modifiers) -> bool {
    #[cfg(target_os = "macos")]
    {
        modifiers.platform
    }
    #[cfg(not(target_os = "macos"))]
    {
        modifiers.control
    }
}

pub struct FilepadApp {
    pub tabs: Vec<TabState>,
    pub active_index: usize,
    pub next_id: u64,
    pub theme: Theme,
    pub settings: AppSettings,
    pub settings_open: bool,
    pub editing_diff_tool: bool,
    pub diff_tool_draft: String,
    pub diff_tool_cursor: usize,
    pub editing_font_family: bool,
    pub font_family_draft: String,
    pub font_family_cursor: usize,

    // Sidebar folder tree
    pub sidebar_open: bool,
    pub sidebar_root: Option<PathBuf>,
    pub sidebar_files: Vec<PathBuf>,
    pub sidebar_collapsed_dirs: HashSet<PathBuf>,
    pub sidebar_filter: String,
    pub sidebar_filter_cursor: usize,

    // Quick Open & Command Palette
    pub quick_open_open: bool,
    pub quick_open_query: String,
    pub quick_open_cursor: usize,
    pub quick_open_selected: usize,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_cursor: usize,
    pub palette_selected: usize,
    pub palette_mru: Vec<PaletteAction>,

    context_menu: Option<(f32, f32, ContextMenuTarget)>,

    // Find & Replace bar
    pub find_open: bool,
    pub find_query_cursor: usize,
    pub replace_open: bool,
    pub replace_text: String,
    pub replace_cursor: usize,
    pub active_input_is_replace: bool,
    pub search_whole_word: bool,
    pub search_use_regex: bool,
    pub search_in_selection: bool,
    pub search_preserve_case: bool,
    pub search_all_tabs: bool,

    // Find/Replace in Files & All Open Tabs panel
    pub find_in_files_open: bool,
    pub find_in_files_query: String,
    pub find_in_files_cursor: usize,
    pub find_in_files_replace: String,
    pub find_in_files_replace_cursor: usize,
    pub find_in_files_include: String,
    pub find_in_files_include_cursor: usize,
    pub find_in_files_exclude: String,
    pub find_in_files_exclude_cursor: usize,
    pub find_in_files_case: bool,
    pub find_in_files_gitignore: bool,
    pub find_in_files_all_tabs: bool,
    fif_focus: FindInFilesFocus,
    pub find_in_files_selected: usize,
    pub find_in_files_results: Vec<FolderSearchHit>,
    pub find_in_files_truncated: bool,
    pub find_in_files_root: Option<PathBuf>,

    // Navigation modals
    pub goto_line_open: bool,
    pub goto_line_query: String,
    pub goto_line_cursor: usize,
    pub jump_offset_open: bool,
    pub jump_offset_query: String,
    pub jump_offset_cursor: usize,

    // Text input select-all arming (fixes Ctrl+A / Cmd+A across all inputs)
    input_select_all: bool,
    active_viewer_input: Option<ActiveViewerInput>,

    // Editor interaction state
    pub column_drag_anchor: Option<(usize, usize)>,
    pub sticky_cursor_col: Option<usize>,
    pub is_dragging_selection: bool,

    // Close guards & session persistence
    pending_close_action: Option<PendingCloseAction>,
    force_close_window: bool,
    pub recent_files: Vec<PathBuf>,
    pub saved_tab_meta: Vec<TabSessionMeta>,
    pub pinned_paths: HashSet<String>,
    pub closed_tabs: Vec<PathBuf>,
    pub recovered_count: usize,
    pub last_window_bounds: Option<[f32; 4]>,
    pub last_window_title: String,

    // Status & async background task management
    pub status_message: Option<String>,
    pub status_message_at: Option<Instant>,
    pub bg_busy_label: Option<String>,
    bg_cancel: Option<Arc<AtomicBool>>,
    recovery_pending_at: Option<Instant>,
    recovery_dirty_ids: HashSet<u64>,

    // OS File Watcher, Single-Instance IPC, Macros
    file_watcher: Option<FileWatcher>,
    ipc_rx: Option<mpsc::Receiver<IpcMessage>>,
    pub watching_disk: bool,
    pub macro_recorder: MacroRecorder,

    // Split panes (single-tab Raw|Preview + 2-Pane Tab Split)
    pub split_ratio: f32,
    pub is_dragging_split: bool,
    pub two_pane_split: bool,
    pub secondary_tab_index: Option<usize>,
    pub two_pane_ratio: f32,
    pub is_dragging_two_pane: bool,
    pub active_pane_is_secondary: bool,

    // Viewer-specific state (JSON, Table, Log, SQLite, Markdown, Structured, Hex, Archive, Image, Diff, Extras, DevTools)
    pub json_collapsed: HashSet<String>,
    pub json_query: String,
    pub json_query_cursor: usize,
    pub json_view_as_table: bool,
    pub json_jsonl_mode: bool,
    pub json_jsonl_page: usize,
    pub json_jsonl_expanded_line: Option<usize>,
    pub json_max_nodes: usize,

    pub table_query: TableQuery,
    pub table_delimiter: Option<char>,
    pub table_page: usize,
    pub table_filter_cursor: usize,
    pub table_selected_cell: Option<(usize, usize)>,
    pub table_inspected_col: Option<usize>,
    pub table_column_widths: Vec<f32>,
    pub csv_editing_cell: Option<(usize, usize)>,
    pub csv_edit_text: String,
    pub csv_edit_cursor: usize,

    pub log_filter_spec: LogFilterSpec,
    pub log_filter_cursor: usize,
    pub log_page: usize,
    pub log_follow: bool,
    pub log_wrap: bool,
    pub log_structured_json: bool,

    pub sqlite_table: Option<String>,
    pub sqlite_page: usize,
    pub sqlite_table_query: SqliteTableQuery,
    pub sqlite_sql_query: String,
    pub sqlite_input_cursor: usize,
    pub sqlite_show_schema: bool,
    pub sqlite_show_query_results: bool,
    pub sqlite_selected_cell: Option<(usize, usize)>,

    pub md_show_toc: bool,
    pub md_frontmatter_expanded: bool,

    pub structured_collapsed: HashSet<String>,
    pub structured_query: String,
    pub structured_query_cursor: usize,

    pub hex_selected_offset: usize,
    pub hex_search_query: String,
    pub hex_search_cursor: usize,
    pub hex_search_match_offset: Option<usize>,
    pub hex_search_match_len: usize,
    pub hex_mode: HexViewMode,
    pub hex_endianness: HexEndianness,

    pub archive_query: String,
    pub archive_query_cursor: usize,
    pub archive_sort_by: ArchiveViewSort,
    pub archive_sort_asc: bool,

    pub image_zoom: Option<f32>,
    pub image_show_metadata: bool,
    pub image_show_checkerboard: bool,

    pub diff_layout: DiffLayoutMode,
    pub diff_semantic: bool,
    pub diff_active_hunk: usize,
    diff_sources: HashMap<u64, BuiltInDiffSource>,
    diff_computed: HashMap<u64, DiffDocument>,

    pub sheet_index: usize,
    pub sheet_page: usize,
    pub sheet_filter: String,
    pub sheet_filter_cursor: usize,
    pub sheet_sort: Option<(usize, bool)>,

    pub parquet_page: usize,
    pub parquet_show_schema: bool,

    pub env_mask_secrets: bool,

    pub har_selected_index: Option<usize>,
    pub har_filter: String,
    pub har_filter_cursor: usize,

    pub svg_backdrop: SvgBackdrop,
    pub svg_zoom: Option<f32>,

    pub devtools_open: bool,
    pub devtools_tab: DevToolTab,
    pub devtools_input: String,
    pub devtools_input_cursor: usize,

    // Editor display settings cached for fast render
    pub word_wrap: bool,
    pub font_size: f32,
    pub view_cache: ViewCache,
    pub focus_handle: FocusHandle,
}

impl Focusable for FilepadApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FilepadApp {
    /// Backwards-compatible constructor accepting initial CLI file paths.
    pub fn new(initial_paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let targets = initial_paths
            .into_iter()
            .map(|path| FileOpenTarget {
                path,
                line: None,
                col: None,
            })
            .collect();
        Self::new_with_launch(
            LaunchConfig {
                targets,
                restore_session: true,
                ..Default::default()
            },
            cx,
        )
    }

    /// Secondary window constructor for "New Window" and "Move Tab to New Window".
    pub fn new_secondary_window(initial_docs: Vec<Document>, cx: &mut Context<Self>) -> Self {
        let mut app = Self::new_with_launch(
            LaunchConfig {
                restore_session: false,
                ..Default::default()
            },
            cx,
        );
        for doc in initial_docs {
            let next = doc.id.saturating_add(1);
            app.next_id = app.next_id.max(next);
            app.tabs.push(TabState::new(doc));
        }
        if !app.tabs.is_empty() {
            app.active_index = 0;
        }
        app.sync_file_watcher();
        app
    }

    /// Full Phase 0-3 startup constructor handling CLI targets, `--diff`, `stdin`,
    /// single-instance IPC, crash recovery (deduplicated!), and persistent scratchpads.
    pub fn new_with_launch(cfg: LaunchConfig, cx: &mut Context<Self>) -> Self {
        let session = if cfg.restore_session {
            load_session()
        } else {
            SessionState::default()
        };
        let settings = load_settings();
        let initial_theme = if settings.theme.trim().is_empty() {
            session.theme_kind()
        } else {
            ThemeKind::from_str_name(&settings.theme)
        };
        let recovered = if cfg.restore_session {
            load_recovery_buffers()
        } else {
            Vec::new()
        };
        let recovered_count = recovered.len();
        let saved_scratchpads = if cfg.restore_session {
            load_scratchpads()
        } else {
            Vec::new()
        };

        let watcher = FileWatcher::new().ok();
        let watching_disk = watcher.is_some();

        let pinned_paths: HashSet<String> = session.pinned_paths.iter().cloned().collect();
        let closed_tabs: Vec<PathBuf> = session
            .closed_tabs
            .iter()
            .map(PathBuf::from)
            .take(MAX_CLOSED_TABS)
            .collect();
        let restored_folder = session.open_folder.as_ref().map(PathBuf::from);

        let mut app = Self {
            tabs: Vec::new(),
            active_index: 0,
            next_id: 1,
            theme: Theme::for_kind(initial_theme),
            word_wrap: settings.word_wrap,
            font_size: settings.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE),
            log_follow: settings.follow_logs_default,
            sidebar_open: settings.sidebar_open,
            sidebar_root: restored_folder.filter(|p| p.is_dir()),
            sidebar_files: Vec::new(),
            sidebar_collapsed_dirs: HashSet::new(),
            sidebar_filter: String::new(),
            sidebar_filter_cursor: 0,
            quick_open_open: false,
            quick_open_query: String::new(),
            quick_open_cursor: 0,
            quick_open_selected: 0,
            palette_open: false,
            palette_query: String::new(),
            palette_cursor: 0,
            palette_selected: 0,
            palette_mru: Vec::new(),
            context_menu: None,
            editing_diff_tool: false,
            diff_tool_draft: String::new(),
            diff_tool_cursor: 0,
            editing_font_family: false,
            font_family_draft: String::new(),
            font_family_cursor: 0,
            settings,
            settings_open: false,
            find_open: false,
            find_query_cursor: 0,
            replace_open: false,
            replace_text: String::new(),
            replace_cursor: 0,
            active_input_is_replace: false,
            search_whole_word: false,
            search_use_regex: false,
            search_in_selection: false,
            search_preserve_case: false,
            search_all_tabs: false,
            find_in_files_open: false,
            find_in_files_query: String::new(),
            find_in_files_cursor: 0,
            find_in_files_replace: String::new(),
            find_in_files_replace_cursor: 0,
            find_in_files_include: String::new(),
            find_in_files_include_cursor: 0,
            find_in_files_exclude: String::new(),
            find_in_files_exclude_cursor: 0,
            find_in_files_case: false,
            find_in_files_gitignore: true,
            find_in_files_all_tabs: false,
            fif_focus: FindInFilesFocus::Query,
            find_in_files_selected: 0,
            find_in_files_results: Vec::new(),
            find_in_files_truncated: false,
            find_in_files_root: None,
            goto_line_open: false,
            goto_line_query: String::new(),
            goto_line_cursor: 0,
            jump_offset_open: false,
            jump_offset_query: String::new(),
            jump_offset_cursor: 0,
            input_select_all: false,
            active_viewer_input: None,
            column_drag_anchor: None,
            sticky_cursor_col: None,
            is_dragging_selection: false,
            pending_close_action: None,
            force_close_window: false,
            recent_files: session.recent_files,
            saved_tab_meta: session.tab_meta,
            pinned_paths,
            closed_tabs,
            recovered_count,
            last_window_bounds: session.window_bounds,
            last_window_title: String::new(),
            status_message: None,
            status_message_at: None,
            bg_busy_label: None,
            bg_cancel: None,
            recovery_pending_at: None,
            recovery_dirty_ids: HashSet::new(),
            file_watcher: watcher,
            ipc_rx: cfg.ipc_rx,
            watching_disk,
            macro_recorder: MacroRecorder::new(),
            split_ratio: 0.5,
            is_dragging_split: false,
            two_pane_split: false,
            secondary_tab_index: None,
            two_pane_ratio: 0.5,
            is_dragging_two_pane: false,
            active_pane_is_secondary: false,
            json_collapsed: HashSet::new(),
            json_query: String::new(),
            json_query_cursor: 0,
            json_view_as_table: false,
            json_jsonl_mode: false,
            json_jsonl_page: 0,
            json_jsonl_expanded_line: None,
            json_max_nodes: DEFAULT_JSON_MAX_NODES,
            table_query: TableQuery::default(),
            table_delimiter: None,
            table_page: 0,
            table_filter_cursor: 0,
            table_selected_cell: None,
            table_inspected_col: None,
            table_column_widths: Vec::new(),
            csv_editing_cell: None,
            csv_edit_text: String::new(),
            csv_edit_cursor: 0,
            log_filter_spec: LogFilterSpec::default(),
            log_filter_cursor: 0,
            log_page: 0,
            log_wrap: false,
            log_structured_json: true,
            sqlite_table: None,
            sqlite_page: 0,
            sqlite_table_query: SqliteTableQuery::default(),
            sqlite_sql_query: String::new(),
            sqlite_input_cursor: 0,
            sqlite_show_schema: false,
            sqlite_show_query_results: false,
            sqlite_selected_cell: None,
            md_show_toc: false,
            md_frontmatter_expanded: false,
            structured_collapsed: HashSet::new(),
            structured_query: String::new(),
            structured_query_cursor: 0,
            hex_selected_offset: 0,
            hex_search_query: String::new(),
            hex_search_cursor: 0,
            hex_search_match_offset: None,
            hex_search_match_len: 0,
            hex_mode: HexViewMode::Hex,
            hex_endianness: HexEndianness::Little,
            archive_query: String::new(),
            archive_query_cursor: 0,
            archive_sort_by: ArchiveViewSort::Name,
            archive_sort_asc: true,
            image_zoom: None,
            image_show_metadata: false,
            image_show_checkerboard: true,
            diff_layout: DiffLayoutMode::SideBySide,
            diff_semantic: false,
            diff_active_hunk: 0,
            diff_sources: HashMap::new(),
            diff_computed: HashMap::new(),
            sheet_index: 0,
            sheet_page: 0,
            sheet_filter: String::new(),
            sheet_filter_cursor: 0,
            sheet_sort: None,
            parquet_page: 0,
            parquet_show_schema: true,
            env_mask_secrets: true,
            har_selected_index: None,
            har_filter: String::new(),
            har_filter_cursor: 0,
            svg_backdrop: SvgBackdrop::Checkerboard,
            svg_zoom: None,
            devtools_open: false,
            devtools_tab: DevToolTab::Auto,
            devtools_input: String::new(),
            devtools_input_cursor: 0,
            view_cache: ViewCache::default(),
            focus_handle: cx.focus_handle(),
        };

        let has_cli_input =
            !cfg.targets.is_empty() || cfg.diff_pair.is_some() || cfg.stdin_bytes.is_some();

        if cfg.restore_session && !has_cli_input {
            for path in session.open_paths {
                if path.exists() {
                    app.open_path_inner(&path, false);
                }
            }
            // Restore persistent auto-titled scratchpads
            for sp in saved_scratchpads {
                let id = app.alloc_id();
                let analysis = analyze_file(None, sp.text.as_bytes());
                let mut doc = Document::new_untitled(id);
                doc.scratchpad_id = Some(sp.id);
                doc.auto_title = Some(if sp.title.trim().is_empty() {
                    derive_auto_title(&sp.text)
                } else {
                    sp.title
                });
                doc.set_text(sp.text);
                doc.kind = analysis.kind;
                doc.line_ending = analysis.line_ending;
                doc.dirty = false;
                doc.saved_revision = doc.revision;
                app.tabs.push(TabState::new(doc));
            }
            if !app.tabs.is_empty() {
                app.active_index = session.active_tab_index.min(app.tabs.len() - 1);
            }
        } else {
            if let Some((left, right)) = cfg.diff_pair {
                app.open_diff_files_inner(&left, &right);
            }
            for target in cfg.targets {
                if target.path.is_dir() {
                    app.sidebar_root = Some(target.path);
                    app.sidebar_open = true;
                } else {
                    app.open_target_inner(&target, cfg.read_only, false);
                }
            }
            if let Some(bytes) = cfg.stdin_bytes {
                app.open_stdin_bytes_inner(bytes);
            }
            if cfg.restore_session {
                app.persist_session();
            }
        }

        // Phase 0 fix: Deduplicate crash-recovered buffers against already-open tabs!
        let mut applied_recoveries = 0usize;
        for buf in recovered {
            if let Some(ref orig_path) = buf.original_path
                && let Some(existing_idx) = app.tabs.iter().position(|t| {
                    t.document
                        .path
                        .as_deref()
                        .is_some_and(|p| Self::paths_match(p, orig_path))
                })
            {
                let tab = &mut app.tabs[existing_idx];
                tab.document.set_text(buf.text);
                tab.document.dirty = true;
                applied_recoveries += 1;
                continue;
            }
            let doc_id = buf.id.max(app.next_id);
            app.next_id = doc_id.saturating_add(1);
            let mut doc = Document::new_untitled(doc_id);
            doc.path = buf.original_path.clone();
            doc.title = buf.title;
            doc.set_text(buf.text);
            doc.dirty = true;
            if let Some(ref p) = buf.original_path {
                let analysis = analyze_file(Some(p), doc.text.as_bytes());
                doc.kind = analysis.kind;
                doc.encoding = analysis.encoding;
                doc.line_ending = analysis.line_ending;
            } else {
                doc.scratchpad_id = Some(generate_unique_buffer_id());
                doc.auto_title = Some(derive_auto_title(&doc.text));
            }
            app.tabs.push(TabState::new(doc));
            applied_recoveries += 1;
        }
        if applied_recoveries > 0 && !app.tabs.is_empty() {
            app.set_status(format!("Recovered {applied_recoveries} unsaved buffer(s)"));
        }

        app.sync_file_watcher();
        if app.sidebar_open {
            app.refresh_sidebar_files_async(cx);
        }
        app.start_background_loop(cx);

        app
    }

    fn open_stdin_bytes_inner(&mut self, bytes: Vec<u8>) {
        let id = self.alloc_id();
        let analysis = analyze_file(None, &bytes);
        let mut doc = Document::from_parts(
            id,
            None,
            bytes,
            analysis.preview_text,
            analysis.kind,
            analysis.encoding,
            analysis.line_ending,
        );
        doc.title = "stdin".to_string();
        doc.scratchpad_id = Some(generate_unique_buffer_id());
        doc.auto_title = Some(derive_auto_title(&doc.text));
        doc.release_clean_utf8_raw_bytes();
        self.tabs.push(TabState::new(doc));
        self.active_index = self.tabs.len() - 1;
        self.reset_per_tab_viewer_state();
        self.set_status("Opened buffer from stdin");
    }

    fn open_target_inner(&mut self, target: &FileOpenTarget, read_only: bool, persist: bool) {
        self.open_path_inner(&target.path, persist);
        if let Some(tab) = self.active_tab_mut() {
            if read_only {
                tab.document.read_only = true;
            }
            if let Some(line) = target.line {
                let col = target.col.unwrap_or(1);
                let lines = split_lines_cr_aware(&tab.document.text);
                let target_line = line.saturating_sub(1).min(lines.len().saturating_sub(1));
                let line_len = lines
                    .get(target_line)
                    .map(|l| l.chars().count())
                    .unwrap_or(0);
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = col.saturating_sub(1).min(line_len);
                tab.scroll_offset_lines = target_line.saturating_sub(5);
            }
        }
    }

    /// Background 250ms loop: drains OS `FileWatcher` events, Single-Instance IPC messages,
    /// streaming `tail -f` deltas, and 500ms-debounced atomic recovery/scratchpad saves — even when idle!
    fn start_background_loop(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BG_POLL_INTERVAL).await;
                let keep_going = this.update(cx, |app, cx| {
                    app.background_tick(cx);
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn background_tick(&mut self, cx: &mut Context<Self>) {
        let mut needs_notify = false;

        // 1. Drain Single-Instance IPC / macOS open-URL messages
        let mut incoming_ipc = Vec::new();
        if let Some(ref rx) = self.ipc_rx {
            while let Ok(msg) = rx.try_recv() {
                incoming_ipc.push(msg);
            }
        }
        for msg in incoming_ipc {
            self.handle_ipc_message(msg, cx);
            needs_notify = true;
        }

        // 2. Drain OS FileWatcher debounced events
        let watch_events = self
            .file_watcher
            .as_mut()
            .map(FileWatcher::drain_debounced_events)
            .unwrap_or_default();
        if !watch_events.is_empty() {
            self.handle_watch_events(watch_events, cx);
            needs_notify = true;
        }

        // 3. Streaming `tail -f` polling for active >16MB log tab
        if self.log_follow
            && let Some((idx, path, end_offset, encoding)) = self.active_tab().and_then(|t| {
                if t.document.is_streaming && !t.document.dirty {
                    let end = t
                        .document
                        .stream_offset
                        .saturating_add(t.document.stream_window_bytes as u64);
                    Some((
                        self.active_index,
                        t.document.path.clone()?,
                        end,
                        t.document.encoding,
                    ))
                } else {
                    None
                }
            })
            && let Ok(meta) = std::fs::metadata(&path)
            && meta.len() != end_offset
            && let Ok(delta) =
                read_tail_delta_decoded(&path, end_offset, STREAM_TEXT_WINDOW_BYTES, encoding)
            && (!delta.text.is_empty() || delta.truncated)
            && let Some(tab) = self.tabs.get_mut(idx)
        {
            if delta.truncated {
                tab.document.set_text(delta.text);
                tab.document.stream_offset = delta
                    .new_offset
                    .saturating_sub(tab.document.text.len() as u64);
                tab.document.stream_window_bytes = tab.document.text.len();
            } else {
                let mut combined = tab.document.text.clone();
                combined.push_str(&delta.text);
                if combined.len() > STREAM_TEXT_WINDOW_BYTES * 2 {
                    let drop_bytes = combined.len() - STREAM_TEXT_WINDOW_BYTES;
                    let mut cut = drop_bytes;
                    while cut < combined.len() && !combined.is_char_boundary(cut) {
                        cut += 1;
                    }
                    combined.drain(..cut);
                    tab.document.stream_offset =
                        tab.document.stream_offset.saturating_add(cut as u64);
                }
                tab.document.set_text(combined);
                tab.document.stream_window_bytes = tab.document.text.len();
            }
            tab.document.total_file_bytes = delta.total_file_bytes;
            tab.document.dirty = false;
            tab.document.saved_revision = tab.document.revision;
            tab.document.refresh_disk_mtime();
            tab.document.refresh_streaming_banner();
            let line_count = tab.document.line_count();
            tab.scroll_offset_lines = line_count.saturating_sub(30);
            self.log_page = line_count.div_ceil(500).saturating_sub(1);
            needs_notify = true;
        }

        // 4. 500ms-debounced async recovery & scratchpad persistence
        if let Some(pending_at) = self.recovery_pending_at
            && pending_at.elapsed() >= RECOVERY_DEBOUNCE
        {
            self.recovery_pending_at = None;
            self.flush_recovery_and_scratchpads_async(cx);
        }

        if needs_notify {
            cx.notify();
        }
    }

    fn handle_ipc_message(&mut self, msg: IpcMessage, cx: &mut Context<Self>) {
        match msg {
            IpcMessage::OpenFiles { targets, read_only } => {
                for target in targets {
                    if target.path.is_dir() {
                        self.open_folder(target.path, cx);
                    } else {
                        self.open_target_inner(&target, read_only, false);
                    }
                }
                self.sync_file_watcher();
                self.persist_session();
                self.set_status("Opened file(s) from CLI / OS");
            }
            IpcMessage::OpenDiff { left, right } => {
                self.open_diff_files_inner(&left, &right);
                self.persist_session();
            }
            IpcMessage::FocusWindow => {
                self.set_status("Focused existing FilePad window");
            }
        }
    }

    fn handle_watch_events(&mut self, events: Vec<WatchEvent>, _cx: &mut Context<Self>) {
        let auto_reload = self.settings.auto_reload_clean_files;
        let log_follow = self.log_follow;
        let active_idx = self.active_index;
        let mut reload_indices: Vec<usize> = Vec::new();
        let mut removed_names: Vec<String> = Vec::new();

        for ev in events {
            let ev_path = ev.path();
            for (idx, tab) in self.tabs.iter_mut().enumerate() {
                let Some(ref tab_path) = tab.document.path else {
                    continue;
                };
                if !Self::paths_match(tab_path, ev_path) {
                    continue;
                }
                match ev {
                    WatchEvent::Removed(_) => {
                        tab.document.externally_changed = true;
                        removed_names.push(tab.document.display_title());
                    }
                    WatchEvent::Modified(_) | WatchEvent::Created(_) => {
                        let current_mtime = std::fs::metadata(tab_path)
                            .ok()
                            .and_then(|m| m.modified().ok());
                        if current_mtime.is_some() && current_mtime == tab.document.disk_modified {
                            continue;
                        }
                        tab.document.externally_changed = true;
                        let is_clean_text = !tab.document.dirty && !tab.document.is_streaming;
                        if is_clean_text
                            && (auto_reload
                                || (idx == active_idx
                                    && log_follow
                                    && tab.document.kind == FileKind::Log))
                            && !reload_indices.contains(&idx)
                        {
                            reload_indices.push(idx);
                        }
                    }
                }
            }
        }

        for idx in reload_indices {
            let prev_scroll = self
                .tabs
                .get(idx)
                .map(|t| t.scroll_offset_lines)
                .unwrap_or(0);
            let prev_line = self
                .tabs
                .get(idx)
                .map(|t| t.document.cursor_line)
                .unwrap_or(0);
            let prev_col = self
                .tabs
                .get(idx)
                .map(|t| t.document.cursor_col)
                .unwrap_or(0);
            let name = self
                .tabs
                .get(idx)
                .map(|t| t.document.display_title())
                .unwrap_or_default();
            if self.reload_tab_inner(idx) {
                if let Some(tab) = self.tabs.get_mut(idx) {
                    let line_count = tab.document.line_count().max(1);
                    tab.document.cursor_line = prev_line.min(line_count - 1);
                    tab.document.cursor_col = prev_col;
                    tab.scroll_offset_lines = prev_scroll.min(line_count - 1);
                    if idx == active_idx && log_follow && tab.document.kind == FileKind::Log {
                        self.log_page = line_count.div_ceil(500).saturating_sub(1);
                    }
                }
                if idx == active_idx {
                    self.set_status(format!("Live-reloaded {name}"));
                }
            }
        }
        if let Some(first_removed) = removed_names.first() {
            self.set_status(format!("{first_removed} was removed on disk"));
        }
    }

    fn sync_file_watcher(&mut self) {
        let Some(ref mut watcher) = self.file_watcher else {
            return;
        };
        let paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.document.path.clone())
            .collect();
        watcher.sync_watched_files(&paths);
    }

    /// Called from `window.on_window_should_close`: persists bounds, flushes scratchpads & session,
    /// and guards against losing dirty file-backed tabs!
    pub fn handle_window_should_close(&mut self, rect: [f32; 4], cx: &mut Context<Self>) -> bool {
        self.last_window_bounds = Some(rect);
        self.flush_scratchpads_sync();
        self.persist_session();
        if self.force_close_window {
            return true;
        }
        let has_dirty_file_tab = self
            .tabs
            .iter()
            .any(|t| t.document.dirty && t.document.scratchpad_id.is_none());
        if has_dirty_file_tab {
            self.pending_close_action = Some(PendingCloseAction::Window);
            cx.notify();
            return false;
        }
        true
    }

    fn flush_scratchpads_sync(&self) {
        for tab in &self.tabs {
            if let Some(ref sp_id) = tab.document.scratchpad_id
                && (!tab.document.text.is_empty() || tab.document.dirty)
            {
                let title = tab
                    .document
                    .auto_title
                    .clone()
                    .unwrap_or_else(|| derive_auto_title(&tab.document.text));
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                let entry = ScratchpadEntry {
                    id: sp_id.clone(),
                    title,
                    text: tab.document.text.clone(),
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                    pinned: tab.document.pinned,
                };
                let _ = save_scratchpad(&entry);
            }
        }
    }

    fn schedule_debounced_recovery(&mut self) {
        let doc_id = if let Some(tab) = self.active_tab_mut() {
            if tab.document.scratchpad_id.is_some() {
                tab.document.auto_title = Some(derive_auto_title(&tab.document.text));
            }
            Some(tab.document.id)
        } else {
            None
        };
        if let Some(id) = doc_id {
            self.recovery_dirty_ids.insert(id);
            self.recovery_pending_at = Some(Instant::now());
        }
    }

    fn flush_recovery_and_scratchpads_async(&mut self, cx: &mut Context<Self>) {
        if self.recovery_dirty_ids.is_empty() {
            return;
        }
        let ids: HashSet<u64> = std::mem::take(&mut self.recovery_dirty_ids);
        let exclude_globs = self.settings.recovery_exclude_globs.clone();

        type RecoveryJob = (u64, Option<String>, String, Option<PathBuf>, String);
        let mut recovery_jobs: Vec<RecoveryJob> = Vec::new();
        let mut scratchpad_jobs: Vec<ScratchpadEntry> = Vec::new();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        for tab in &self.tabs {
            if !ids.contains(&tab.document.id) || tab.document.is_streaming {
                continue;
            }
            if let Some(ref sp_id) = tab.document.scratchpad_id {
                let title = tab
                    .document
                    .auto_title
                    .clone()
                    .unwrap_or_else(|| derive_auto_title(&tab.document.text));
                scratchpad_jobs.push(ScratchpadEntry {
                    id: sp_id.clone(),
                    title,
                    text: tab.document.text.clone(),
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                    pinned: tab.document.pinned,
                });
            } else if tab.document.dirty
                && !should_exclude_from_recovery(tab.document.path.as_deref(), &exclude_globs)
            {
                recovery_jobs.push((
                    tab.document.id,
                    None,
                    tab.document.display_title(),
                    tab.document.path.clone(),
                    tab.document.text.clone(),
                ));
            }
        }

        if recovery_jobs.is_empty() && scratchpad_jobs.is_empty() {
            return;
        }

        cx.background_executor()
            .spawn(async move {
                for entry in scratchpad_jobs {
                    let _ = save_scratchpad(&entry);
                }
                for (doc_id, buf_id, title, path, text) in recovery_jobs {
                    if let Some(bid) = buf_id {
                        let _ = save_recovery_buffer_by_id(
                            &bid,
                            doc_id,
                            &title,
                            path.as_deref(),
                            &text,
                        );
                    } else {
                        let _ = save_recovery_buffer(doc_id, &title, path.as_deref(), &text);
                    }
                }
            })
            .detach();
    }

    fn save_active_recovery(&mut self) {
        self.schedule_debounced_recovery();
    }

    fn cancel_background_op(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.bg_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        self.bg_busy_label = None;
        self.set_status("Cancelled background operation");
        cx.notify();
    }

    fn streaming_threshold_bytes(&self) -> u64 {
        let mb = self.settings.streaming_threshold_mb.clamp(1, 512) as u64;
        mb * 1024 * 1024
    }

    pub fn open_folder(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if !dir.is_dir() {
            return;
        }
        self.sidebar_root = Some(dir.clone());
        self.sidebar_open = true;
        self.settings.sidebar_open = true;
        self.sidebar_collapsed_dirs.clear();
        self.persist_settings();
        self.persist_session();
        self.refresh_sidebar_files_async(cx);
        self.set_status(format!("Opened folder {}", dir.display()));
        cx.notify();
    }

    pub fn open_folder_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dir) = rfd::FileDialog::new().pick_folder() {
            self.open_folder(dir, cx);
        }
    }

    fn refresh_sidebar_files_async(&mut self, cx: &mut Context<Self>) {
        let root = self
            .sidebar_root
            .clone()
            .or_else(|| {
                self.active_tab().and_then(|t| {
                    t.document
                        .path
                        .as_ref()
                        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                })
            })
            .or_else(|| std::env::current_dir().ok());
        let Some(dir) = root else {
            return;
        };
        self.sidebar_root = Some(dir.clone());
        let expected_dir = dir.clone();
        cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { collect_folder_files(&dir, 2_000) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.sidebar_root.as_ref() == Some(&expected_dir) {
                    app.sidebar_files = files;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn quick_open_candidates(&self) -> Vec<PathBuf> {
        let mut out = self.sidebar_files.clone();
        for p in &self.recent_files {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    fn search_opts(&self, case_sensitive: bool) -> SearchOptions {
        SearchOptions {
            case_sensitive,
            whole_word: self.search_whole_word,
            use_regex: self.search_use_regex,
        }
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_message_at = Some(Instant::now());
    }

    fn clear_status(&mut self) {
        self.status_message = None;
        self.status_message_at = None;
    }

    fn active_status_message(&self) -> Option<String> {
        if let Some(ref busy) = self.bg_busy_label {
            return Some(format!("{busy} (Esc to cancel)"));
        }
        let msg = self.status_message.as_deref()?;
        if let Some(at) = self.status_message_at
            && at.elapsed() > STATUS_MESSAGE_TTL
        {
            return None;
        }
        Some(msg.to_string())
    }

    fn persist_settings(&self) {
        let _ = save_settings(&self.settings);
    }

    fn view_mode_to_str(mode: ViewMode) -> &'static str {
        match mode {
            ViewMode::Raw => "raw",
            ViewMode::Preview => "preview",
            ViewMode::Split => "split",
            ViewMode::Hex => "hex",
        }
    }

    fn parse_view_mode(s: &str) -> Option<ViewMode> {
        match s.to_ascii_lowercase().as_str() {
            "raw" => Some(ViewMode::Raw),
            "preview" => Some(ViewMode::Preview),
            "split" => Some(ViewMode::Split),
            "hex" => Some(ViewMode::Hex),
            _ => None,
        }
    }

    fn paths_match(a: &Path, b: &Path) -> bool {
        if a == b {
            return true;
        }
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(ca), Ok(cb)) => ca == cb,
            _ => false,
        }
    }

    fn record_recent(&mut self, path: PathBuf) {
        let mut temp = SessionState::new(Vec::new(), 0, self.theme.kind);
        temp.recent_files = std::mem::take(&mut self.recent_files);
        temp.record_recent_file(path);
        self.recent_files = temp.recent_files;
    }

    fn persist_session(&self) {
        let open_paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.document.path.clone())
            .collect();
        let tab_meta: Vec<TabSessionMeta> = self
            .tabs
            .iter()
            .filter_map(|t| {
                let path = t.document.path.clone()?;
                Some(TabSessionMeta {
                    path,
                    view_mode: Self::view_mode_to_str(t.document.view_mode).to_string(),
                    cursor_line: t.document.cursor_line,
                    cursor_col: t.document.cursor_col,
                    scroll_offset_lines: t.scroll_offset_lines,
                })
            })
            .collect();
        let scratchpad_ids: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| t.document.scratchpad_id.clone())
            .collect();
        let pinned_paths: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| t.document.pinned)
            .filter_map(|t| t.document.path.as_ref().map(|p| p.display().to_string()))
            .collect();
        let closed_tabs: Vec<String> = self
            .closed_tabs
            .iter()
            .take(MAX_CLOSED_TABS)
            .map(|p| p.display().to_string())
            .collect();

        let mut state = SessionState::new(open_paths, self.active_index, self.theme.kind);
        state.recent_files = self.recent_files.clone();
        state.tab_meta = tab_meta;
        state.window_bounds = self.last_window_bounds;
        state.open_folder = self.sidebar_root.as_ref().map(|p| p.display().to_string());
        state.pinned_paths = pinned_paths;
        state.closed_tabs = closed_tabs;
        state.scratchpad_ids = scratchpad_ids;
        let _ = save_session(&state);
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn reload_tab_inner(&mut self, idx: usize) -> bool {
        let Some(path) = self.tabs.get(idx).and_then(|t| t.document.path.clone()) else {
            return false;
        };
        let is_streaming = self.tabs.get(idx).is_some_and(|t| t.document.is_streaming);
        if is_streaming {
            let (offset, encoding) = self
                .tabs
                .get(idx)
                .map(|t| (t.document.stream_offset, t.document.encoding))
                .unwrap_or((0, Encoding::Utf8));
            if let Ok(win) =
                read_text_window_aligned(&path, offset, STREAM_TEXT_WINDOW_BYTES, encoding)
                && let Some(tab) = self.tabs.get_mut(idx)
            {
                tab.document.set_text(win.text);
                tab.document.stream_offset = win.offset;
                tab.document.stream_window_bytes = win.raw_byte_len;
                tab.document.total_file_bytes = win.total_file_bytes;
                tab.document.dirty = false;
                tab.document.saved_revision = tab.document.revision;
                tab.document.undo_stack.clear();
                tab.document.redo_stack.clear();
                tab.document.clear_selection();
                tab.document.refresh_disk_mtime();
                tab.document.refresh_streaming_banner();
                return true;
            }
            return false;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return false;
        };
        let analysis = analyze_file(Some(&path), &bytes);
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.document.raw_bytes = bytes;
            tab.document.set_text(analysis.preview_text);
            tab.document.kind = analysis.kind;
            tab.document.encoding = analysis.encoding;
            tab.document.line_ending = analysis.line_ending;
            tab.document.dirty = false;
            tab.document.saved_revision = tab.document.revision;
            tab.document.undo_stack.clear();
            tab.document.redo_stack.clear();
            tab.document.clear_selection();
            tab.document.refresh_disk_mtime();
            tab.document.release_clean_utf8_raw_bytes();
            let line_count = tab.document.line_count().max(1);
            tab.document.cursor_line = tab.document.cursor_line.min(line_count.saturating_sub(1));
            tab.scroll_offset_lines = tab.scroll_offset_lines.min(line_count.saturating_sub(1));
            remove_recovery_buffer(tab.document.id);
            return true;
        }
        false
    }

    pub fn reload_active_from_disk(&mut self, cx: &mut Context<Self>) {
        if self.reload_tab_inner(self.active_index) {
            self.set_status("Reloaded from disk");
            cx.notify();
        }
    }

    pub fn toggle_streaming_edit(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_mut() else {
            return;
        };
        if !tab.document.is_streaming {
            return;
        }
        if tab.document.kind.is_binary() {
            self.set_status("Binary streaming files cannot be edited as text");
            cx.notify();
            return;
        }
        if tab.document.read_only {
            tab.document.read_only = false;
            tab.document.refresh_streaming_banner();
            self.set_status("Editing current streaming window — Save writes changes in place");
        } else if tab.document.dirty {
            self.set_status("Save or Reload to discard edits before switching to read-only");
        } else {
            tab.document.read_only = true;
            tab.document.refresh_streaming_banner();
            self.set_status("Switched streaming window to read-only");
        }
        cx.notify();
    }

    pub fn stream_step(&mut self, dir: isize, cx: &mut Context<Self>) {
        let Some((path, offset, total, is_dirty, encoding)) = self.active_tab().and_then(|t| {
            if t.document.is_streaming {
                Some((
                    t.document.path.clone()?,
                    t.document.stream_offset,
                    t.document.total_file_bytes,
                    t.document.dirty,
                    t.document.encoding,
                ))
            } else {
                None
            }
        }) else {
            return;
        };
        if is_dirty {
            self.set_status("Save or Reload to discard edits before switching windows");
            cx.notify();
            return;
        }
        let step = STREAM_TEXT_WINDOW_BYTES as u64;
        let next_offset = if dir >= 0 {
            offset
                .saturating_add(step)
                .min(total.saturating_sub(step.min(total)))
        } else {
            offset.saturating_sub(step)
        };
        match read_text_window_aligned(&path, next_offset, STREAM_TEXT_WINDOW_BYTES, encoding) {
            Ok(win) => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.document.set_text(win.text);
                    tab.document.stream_offset = win.offset;
                    tab.document.stream_window_bytes = win.raw_byte_len;
                    tab.document.total_file_bytes = win.total_file_bytes;
                    tab.document.dirty = false;
                    tab.document.saved_revision = tab.document.revision;
                    tab.document.cursor_line = 0;
                    tab.document.cursor_col = 0;
                    tab.document.undo_stack.clear();
                    tab.document.redo_stack.clear();
                    tab.document.clear_selection();
                    tab.scroll_offset_lines = 0;
                    tab.document.refresh_streaming_banner();
                }
                self.set_status(format!(
                    "Window {} – {} of {}",
                    Document::format_size_u64(win.offset),
                    Document::format_size_u64(
                        win.offset
                            .saturating_add(win.raw_byte_len as u64)
                            .min(win.total_file_bytes)
                    ),
                    Document::format_size_u64(win.total_file_bytes)
                ));
                cx.notify();
            }
            Err(e) => {
                self.set_status(format!("Stream read failed: {e}"));
                cx.notify();
            }
        }
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        let idx = if self.two_pane_split && self.active_pane_is_secondary {
            self.secondary_tab_index.unwrap_or(self.active_index)
        } else {
            self.active_index
        };
        self.tabs.get(idx)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        let idx = if self.two_pane_split && self.active_pane_is_secondary {
            self.secondary_tab_index.unwrap_or(self.active_index)
        } else {
            self.active_index
        };
        self.tabs.get_mut(idx)
    }

    fn effective_active_index(&self) -> usize {
        if self.two_pane_split && self.active_pane_is_secondary {
            self.secondary_tab_index.unwrap_or(self.active_index)
        } else {
            self.active_index
        }
    }

    fn reset_per_tab_viewer_state(&mut self) {
        self.active_viewer_input = None;
        self.sticky_cursor_col = None;
        self.table_page = 0;
        self.table_query = TableQuery::default();
        self.table_selected_cell = None;
        self.table_inspected_col = None;
        self.table_column_widths.clear();
        self.csv_editing_cell = None;
        self.csv_edit_text.clear();
        self.csv_edit_cursor = 0;
        self.log_page = 0;
        self.hex_selected_offset = 0;
        self.hex_search_match_offset = None;
        self.hex_search_match_len = 0;
        self.image_zoom = None;
        self.sqlite_table = None;
        self.sqlite_page = 0;
        self.sqlite_selected_cell = None;
        self.sqlite_show_schema = false;
        self.sqlite_show_query_results = false;
        self.sheet_index = 0;
        self.sheet_page = 0;
        self.sheet_filter.clear();
        self.sheet_sort = None;
        self.parquet_page = 0;
        self.har_selected_index = None;
        self.har_filter.clear();
        self.svg_zoom = None;
        self.json_view_as_table = false;
        self.json_jsonl_mode = false;
        self.json_jsonl_page = 0;
        self.json_jsonl_expanded_line = None;
        self.json_max_nodes = DEFAULT_JSON_MAX_NODES;
        self.diff_active_hunk = 0;
    }

    fn parse_default_eol(&self) -> LineEnding {
        match self.settings.default_eol.to_ascii_lowercase().as_str() {
            "crlf" => LineEnding::Crlf,
            "cr" => LineEnding::Cr,
            _ => LineEnding::Lf,
        }
    }

    fn parse_default_encoding(&self) -> Encoding {
        match self.settings.default_encoding.to_ascii_lowercase().as_str() {
            "utf8-bom" | "utf-8-bom" => Encoding::Utf8Bom,
            "utf16-le" | "utf-16le" => Encoding::Utf16Le,
            "utf16-be" | "utf-16be" => Encoding::Utf16Be,
            "windows-1252" | "win1252" => Encoding::Windows1252,
            _ => Encoding::Utf8,
        }
    }

    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        let id = self.alloc_id();
        let mut doc = Document::new_untitled(id);
        doc.scratchpad_id = Some(generate_unique_buffer_id());
        doc.line_ending = self.parse_default_eol();
        doc.encoding = self.parse_default_encoding();
        self.tabs.push(TabState::new(doc));
        self.active_index = self.tabs.len() - 1;
        self.active_pane_is_secondary = false;
        self.reset_per_tab_viewer_state();
        self.clear_status();
        self.persist_session();
        cx.notify();
    }

    pub fn request_close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if tab.document.pinned {
            self.set_status("Unpin tab before closing");
            cx.notify();
            return;
        }
        if tab.document.dirty {
            self.pending_close_action = Some(PendingCloseAction::Tab(idx));
            cx.notify();
        } else {
            self.close_tab(idx, cx);
        }
    }

    pub fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        if let Some(ref p) = removed.document.path {
            self.closed_tabs.retain(|c| c != p);
            self.closed_tabs.insert(0, p.clone());
            self.closed_tabs.truncate(MAX_CLOSED_TABS);
        }
        if let Some(ref sp_id) = removed.document.scratchpad_id {
            let _ = delete_scratchpad(sp_id);
            remove_recovery_buffer_by_id(sp_id);
        }
        remove_recovery_buffer(removed.document.id);
        self.view_cache.remove_doc(removed.document.id);
        self.diff_sources.remove(&removed.document.id);
        self.diff_computed.remove(&removed.document.id);

        if let Some(PendingCloseAction::Tab(pending)) = self.pending_close_action {
            if pending == idx {
                self.pending_close_action = None;
            } else if pending > idx {
                self.pending_close_action = Some(PendingCloseAction::Tab(pending - 1));
            }
        }
        if self.tabs.is_empty() {
            self.active_index = 0;
            self.two_pane_split = false;
            self.secondary_tab_index = None;
            self.active_pane_is_secondary = false;
        } else {
            if self.active_index >= self.tabs.len() {
                self.active_index = self.tabs.len() - 1;
            } else if idx < self.active_index {
                self.active_index = self.active_index.saturating_sub(1);
            }
            if let Some(sec) = self.secondary_tab_index {
                if sec == idx {
                    self.secondary_tab_index = if self.tabs.len() > 1 {
                        Some((self.active_index + 1) % self.tabs.len())
                    } else {
                        self.two_pane_split = false;
                        self.active_pane_is_secondary = false;
                        None
                    };
                } else if sec > idx {
                    self.secondary_tab_index = Some(sec - 1);
                }
            }
        }
        self.sync_file_watcher();
        self.reset_per_tab_viewer_state();
        self.persist_session();
        cx.notify();
    }

    /// Phase 0 fix: never silently discard dirty or pinned tabs!
    pub fn close_other_tabs(&mut self, keep_idx: usize, cx: &mut Context<Self>) {
        if keep_idx >= self.tabs.len() {
            return;
        }
        let keep_id = self.tabs[keep_idx].document.id;
        let mut kept = Vec::new();
        let mut skipped_protected = 0usize;
        for (i, tab) in self.tabs.drain(..).enumerate() {
            if i == keep_idx || tab.document.pinned || tab.document.dirty {
                if i != keep_idx {
                    skipped_protected += 1;
                }
                kept.push(tab);
            } else {
                if let Some(ref p) = tab.document.path {
                    self.closed_tabs.insert(0, p.clone());
                    self.closed_tabs.truncate(MAX_CLOSED_TABS);
                }
                if let Some(ref sp_id) = tab.document.scratchpad_id {
                    let _ = delete_scratchpad(sp_id);
                }
                remove_recovery_buffer(tab.document.id);
                self.view_cache.remove_doc(tab.document.id);
                self.diff_sources.remove(&tab.document.id);
                self.diff_computed.remove(&tab.document.id);
            }
        }
        self.tabs = kept;
        self.active_index = self
            .tabs
            .iter()
            .position(|t| t.document.id == keep_id)
            .unwrap_or(0);
        if self.tabs.len() < 2 {
            self.two_pane_split = false;
            self.secondary_tab_index = None;
            self.active_pane_is_secondary = false;
        }
        self.sync_file_watcher();
        self.reset_per_tab_viewer_state();
        if skipped_protected > 0 {
            self.set_status(format!("Kept {skipped_protected} unsaved/pinned tab(s)"));
        }
        self.persist_session();
        cx.notify();
    }

    /// Phase 0 fix: never silently discard dirty or pinned tabs to the right!
    pub fn close_tabs_to_right(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx + 1 >= self.tabs.len() {
            return;
        }
        let mut skipped_protected = 0usize;
        let tail: Vec<TabState> = self.tabs.drain((idx + 1)..).collect();
        for tab in tail {
            if tab.document.pinned || tab.document.dirty {
                skipped_protected += 1;
                self.tabs.push(tab);
            } else {
                if let Some(ref p) = tab.document.path {
                    self.closed_tabs.insert(0, p.clone());
                    self.closed_tabs.truncate(MAX_CLOSED_TABS);
                }
                if let Some(ref sp_id) = tab.document.scratchpad_id {
                    let _ = delete_scratchpad(sp_id);
                }
                remove_recovery_buffer(tab.document.id);
                self.view_cache.remove_doc(tab.document.id);
                self.diff_sources.remove(&tab.document.id);
                self.diff_computed.remove(&tab.document.id);
            }
        }
        if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len().saturating_sub(1);
        }
        if self.tabs.len() < 2 {
            self.two_pane_split = false;
            self.secondary_tab_index = None;
            self.active_pane_is_secondary = false;
        }
        self.sync_file_watcher();
        if skipped_protected > 0 {
            self.set_status(format!("Kept {skipped_protected} unsaved/pinned tab(s)"));
        }
        self.persist_session();
        cx.notify();
    }

    pub fn reopen_closed_tab(&mut self, cx: &mut Context<Self>) {
        while let Some(path) = self.closed_tabs.first().cloned() {
            self.closed_tabs.remove(0);
            if path.exists() {
                self.open_path_inner(&path, true);
                self.sync_file_watcher();
                self.set_status(format!(
                    "Reopened {}",
                    path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
                ));
                cx.notify();
                return;
            }
        }
        self.set_status("No recently closed files to reopen");
        cx.notify();
    }

    pub fn toggle_pin_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let new_pinned = !self.tabs[idx].document.pinned;
        self.tabs[idx].document.pinned = new_pinned;
        let doc_id = self.tabs[idx].document.id;
        // Group pinned tabs at the left of the tab strip.
        let tab = self.tabs.remove(idx);
        let insert_pos = if new_pinned {
            self.tabs.iter().take_while(|t| t.document.pinned).count()
        } else {
            self.tabs.iter().take_while(|t| t.document.pinned).count()
        };
        self.tabs.insert(insert_pos, tab);
        if let Some(new_idx) = self.tabs.iter().position(|t| t.document.id == doc_id) {
            self.active_index = new_idx;
        }
        self.set_status(if new_pinned {
            "Pinned tab"
        } else {
            "Unpinned tab"
        });
        self.persist_session();
        cx.notify();
    }

    pub fn move_tab(&mut self, idx: usize, dir: isize, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 || idx >= self.tabs.len() {
            return;
        }
        let target = (idx as isize + dir).clamp(0, (self.tabs.len() - 1) as isize) as usize;
        if target == idx {
            return;
        }
        self.tabs.swap(idx, target);
        if self.active_index == idx {
            self.active_index = target;
        } else if self.active_index == target {
            self.active_index = idx;
        }
        if self.secondary_tab_index == Some(idx) {
            self.secondary_tab_index = Some(target);
        } else if self.secondary_tab_index == Some(target) {
            self.secondary_tab_index = Some(idx);
        }
        self.persist_session();
        cx.notify();
    }

    pub fn duplicate_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some((raw, text, kind, enc, eol, display_title, in_mem)) =
            self.tabs.get(idx).map(|src| {
                (
                    src.document.raw_bytes.clone(),
                    src.document.text.clone(),
                    src.document.kind.clone(),
                    src.document.encoding,
                    src.document.line_ending,
                    src.document.display_title(),
                    src.document.in_memory_bytes.clone(),
                )
            })
        else {
            return;
        };
        let id = self.alloc_id();
        let mut doc = Document::from_parts(id, None, raw, text, kind, enc, eol);
        doc.title = format!("{display_title} (copy)");
        doc.scratchpad_id = Some(generate_unique_buffer_id());
        doc.auto_title = Some(doc.title.clone());
        doc.in_memory_bytes = in_mem;
        doc.dirty = true;
        self.tabs
            .insert((idx + 1).min(self.tabs.len()), TabState::new(doc));
        self.active_index = (idx + 1).min(self.tabs.len() - 1);
        self.set_status("Duplicated tab");
        self.schedule_debounced_recovery();
        cx.notify();
    }

    pub fn toggle_two_pane_split(&mut self, cx: &mut Context<Self>) {
        if self.tabs.len() < 2 {
            self.two_pane_split = false;
            self.secondary_tab_index = None;
            self.active_pane_is_secondary = false;
            self.set_status("Open at least 2 tabs to use 2-Pane Tab Split");
            cx.notify();
            return;
        }
        self.two_pane_split = !self.two_pane_split;
        if self.two_pane_split {
            let sec = if self.active_index + 1 < self.tabs.len() {
                self.active_index + 1
            } else {
                self.active_index.saturating_sub(1)
            };
            self.secondary_tab_index = Some(sec);
            self.active_pane_is_secondary = false;
            self.set_status("2-Pane Tab Split enabled");
        } else {
            self.secondary_tab_index = None;
            self.active_pane_is_secondary = false;
            self.set_status("2-Pane Tab Split closed");
        }
        cx.notify();
    }

    pub fn open_new_window(&mut self, cx: &mut Context<Self>) {
        cx.defer(|cx| {
            crate::open_filepad_window(cx, Vec::new());
        });
        self.set_status("Opened new window");
        cx.notify();
    }

    pub fn move_tab_to_new_window(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        let doc = removed.document;
        self.view_cache.remove_doc(doc.id);
        if self.tabs.is_empty() {
            self.active_index = 0;
            self.two_pane_split = false;
            self.secondary_tab_index = None;
        } else if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        }
        self.sync_file_watcher();
        self.persist_session();
        cx.defer(move |cx| {
            crate::open_filepad_window(cx, vec![doc]);
        });
        self.set_status("Moved tab to new window");
        cx.notify();
    }

    pub fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.tabs.len() {
            if self.two_pane_split && self.active_pane_is_secondary {
                self.secondary_tab_index = Some(idx);
            } else {
                self.active_index = idx;
            }
            self.reset_per_tab_viewer_state();
            self.sync_find_cursor();
            self.persist_session();
            cx.notify();
        }
    }

    pub fn cycle_tab(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + 1) % self.tabs.len();
            self.active_pane_is_secondary = false;
            self.reset_per_tab_viewer_state();
            self.sync_find_cursor();
            self.persist_session();
            cx.notify();
        }
    }

    fn sync_find_cursor(&mut self) {
        let len = self
            .active_tab()
            .map(|t| t.document.search_query.chars().count())
            .unwrap_or(0);
        self.find_query_cursor = self.find_query_cursor.min(len);
    }

    pub fn open_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            for path in paths {
                self.open_path_inner(&path, false);
            }
            self.sync_file_watcher();
            self.persist_session();
            cx.notify();
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_path_inner(path, true);
        self.sync_file_watcher();
    }

    fn open_path_inner(&mut self, path: &Path, persist: bool) {
        if path.is_dir() {
            self.sidebar_root = Some(path.to_path_buf());
            self.sidebar_open = true;
            return;
        }

        if let Some(existing_idx) = self.tabs.iter().position(|tab| {
            tab.document
                .path
                .as_deref()
                .is_some_and(|p| Self::paths_match(p, path))
        }) {
            self.active_index = existing_idx;
            self.active_pane_is_secondary = false;
            self.record_recent(path.to_path_buf());
            self.reset_per_tab_viewer_state();
            self.sync_find_cursor();
            if persist {
                self.persist_session();
            }
            return;
        }

        let ext_kind = detect_file_kind(Some(path), "", false);
        let ext_sub = detect_sub_format(Some(path), &[], "");
        let is_meta_viewer =
            matches!(
                ext_kind,
                FileKind::Image | FileKind::Archive | FileKind::Sqlite
            ) || matches!(ext_sub, Some(SubFormat::Spreadsheet | SubFormat::Parquet));

        if is_meta_viewer {
            let file_len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            let id = self.alloc_id();
            let mut doc = Document::from_parts(
                id,
                Some(path.to_path_buf()),
                Vec::new(),
                String::new(),
                ext_kind,
                Encoding::Utf8,
                LineEnding::Lf,
            );
            doc.total_file_bytes = file_len;
            doc.read_only = true;
            doc.view_mode = ViewMode::Preview;
            doc.pinned = self.pinned_paths.contains(&path.display().to_string());
            doc.refresh_disk_mtime();
            self.tabs.push(TabState::new(doc));
            self.active_index = self.tabs.len() - 1;
            self.active_pane_is_secondary = false;
            self.reset_per_tab_viewer_state();
            self.record_recent(path.to_path_buf());
            self.clear_status();
            if persist {
                self.persist_session();
            }
            return;
        }

        // Phase 0/1 streaming path: uses detect_large_file_encoding_and_binary + read_text_window_aligned + from_streaming_with_binary
        let threshold = self.streaming_threshold_bytes();
        if let Ok(meta) = std::fs::metadata(path)
            && meta.len() > threshold
        {
            let (encoding, is_binary) =
                detect_large_file_encoding_and_binary(path).unwrap_or((Encoding::Utf8, false));
            if is_binary {
                let id = self.alloc_id();
                let mut doc = Document::from_streaming_with_binary(
                    id,
                    path.to_path_buf(),
                    meta.len(),
                    String::new(),
                    0,
                    FileKind::Binary,
                    encoding,
                    LineEnding::Lf,
                    true,
                );
                doc.pinned = self.pinned_paths.contains(&path.display().to_string());
                doc.refresh_disk_mtime();
                self.tabs.push(TabState::new(doc));
                self.active_index = self.tabs.len() - 1;
                self.active_pane_is_secondary = false;
                self.reset_per_tab_viewer_state();
                self.record_recent(path.to_path_buf());
                self.set_status("Opened binary file in streaming Hex mode");
                if persist {
                    self.persist_session();
                }
                return;
            }
            match read_text_window_aligned(path, 0, STREAM_TEXT_WINDOW_BYTES, encoding) {
                Ok(win) => {
                    let id = self.alloc_id();
                    let line_ending = LineEnding::detect(&win.text);
                    let kind = detect_file_kind(Some(path), &win.text, false);
                    let mut doc = Document::from_streaming_with_binary(
                        id,
                        path.to_path_buf(),
                        win.total_file_bytes,
                        win.text,
                        win.raw_byte_len,
                        kind,
                        encoding,
                        line_ending,
                        false,
                    );
                    doc.pinned = self.pinned_paths.contains(&path.display().to_string());
                    doc.refresh_disk_mtime();
                    self.tabs.push(TabState::new(doc));
                    self.active_index = self.tabs.len() - 1;
                    self.active_pane_is_secondary = false;
                    self.reset_per_tab_viewer_state();
                    self.record_recent(path.to_path_buf());
                    self.set_status("Opened in streaming mode");
                    if persist {
                        self.persist_session();
                    }
                }
                Err(e) => {
                    self.set_status(format!("Failed to stream {}: {}", path.display(), e));
                }
            }
            return;
        }

        match std::fs::read(path) {
            Ok(bytes) => {
                let id = self.alloc_id();
                let analysis = analyze_file(Some(path), &bytes);
                let sub = analysis.sub_format;
                let mut doc = Document::from_parts(
                    id,
                    Some(path.to_path_buf()),
                    bytes,
                    analysis.preview_text,
                    analysis.kind,
                    analysis.encoding,
                    analysis.line_ending,
                );
                if matches!(
                    sub,
                    Some(
                        SubFormat::Env
                            | SubFormat::Certificate
                            | SubFormat::Har
                            | SubFormat::Notebook
                            | SubFormat::Svg
                            | SubFormat::Jsonl
                    )
                ) {
                    doc.view_mode = ViewMode::Split;
                }
                doc.pinned = self.pinned_paths.contains(&path.display().to_string());
                doc.refresh_disk_mtime();
                doc.release_clean_utf8_raw_bytes();

                let mut scroll_offset_lines = 0usize;
                if let Some(meta) = self
                    .saved_tab_meta
                    .iter()
                    .find(|m| Self::paths_match(&m.path, path))
                {
                    if let Some(mode) = Self::parse_view_mode(&meta.view_mode) {
                        doc.view_mode = mode;
                    }
                    let lines = split_lines_cr_aware(&doc.text);
                    let line_count = lines.len().max(1);
                    let target_line = meta.cursor_line.min(line_count.saturating_sub(1));
                    let line_len = lines
                        .get(target_line)
                        .map(|l| l.chars().count())
                        .unwrap_or(0);
                    doc.cursor_line = target_line;
                    doc.cursor_col = meta.cursor_col.min(line_len);
                    scroll_offset_lines =
                        meta.scroll_offset_lines.min(line_count.saturating_sub(1));
                }
                let mut tab = TabState::new(doc);
                tab.scroll_offset_lines = scroll_offset_lines;
                self.tabs.push(tab);
                self.active_index = self.tabs.len() - 1;
                self.active_pane_is_secondary = false;
                self.reset_per_tab_viewer_state();
                self.record_recent(path.to_path_buf());
                self.clear_status();
                if persist {
                    self.persist_session();
                }
            }
            Err(e) => {
                self.set_status(format!("Failed to open {}: {}", path.display(), e));
            }
        }
    }

    pub fn save_tab(&mut self, idx: usize, save_as: bool, cx: &mut Context<Self>) -> bool {
        // Streaming file save runs asynchronously via `splice_file_range_with_encoding`!
        if let Some((doc_id, source_path, read_only, offset, orig_len, text, encoding)) =
            self.tabs.get(idx).and_then(|t| {
                if t.document.is_streaming {
                    Some((
                        t.document.id,
                        t.document.path.clone(),
                        t.document.read_only,
                        t.document.stream_offset,
                        t.document.stream_window_bytes as u64,
                        t.document.text.clone(),
                        t.document.encoding,
                    ))
                } else {
                    None
                }
            })
        {
            if read_only && !save_as {
                self.set_status("Click 'Edit Window' to edit this streaming file");
                cx.notify();
                return false;
            }
            let Some(source_path) = source_path else {
                self.set_status("Cannot save streaming tab without a source file");
                cx.notify();
                return false;
            };
            let target_path = if save_as {
                let mut dialog = rfd::FileDialog::new();
                if let Some(tab) = self.tabs.get(idx) {
                    dialog = dialog.set_file_name(tab.document.display_name());
                }
                match dialog.save_file() {
                    Some(p) => p,
                    None => return false,
                }
            } else {
                source_path.clone()
            };

            let cancel = Arc::new(AtomicBool::new(false));
            self.bg_cancel = Some(cancel.clone());
            self.bg_busy_label = Some("Saving streaming window…".to_string());
            cx.notify();

            let dest_clone = target_path.clone();
            let text_clone = text.clone();
            cx.spawn(async move |this, cx| {
                let res = cx
                    .background_executor()
                    .spawn(async move {
                        let new_len = Document::format_size_u64(0);
                        let _ = new_len;
                        let total = splice_file_range_with_encoding(
                            &source_path,
                            &dest_clone,
                            offset,
                            orig_len,
                            &text_clone,
                            encoding,
                            Some(&cancel),
                        )?;
                        let encoded_len = match encoding {
                            Encoding::Utf16Le | Encoding::Utf16Be => {
                                text_clone.encode_utf16().count() * 2
                                    + if offset == 0 { 2 } else { 0 }
                            }
                            Encoding::Utf8Bom => text_clone.len() + if offset == 0 { 3 } else { 0 },
                            _ => text_clone.len(),
                        };
                        Ok::<(u64, usize), std::io::Error>((total, encoded_len))
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.bg_busy_label = None;
                    app.bg_cancel = None;
                    match res {
                        Ok((new_total_len, new_window_len)) => {
                            if let Some(tab) = app.tabs.iter_mut().find(|t| t.document.id == doc_id)
                            {
                                if let Some(name) = target_path.file_name().and_then(|n| n.to_str())
                                {
                                    tab.document.title = name.to_string();
                                }
                                tab.document.path = Some(target_path.clone());
                                tab.document.stream_window_bytes = new_window_len;
                                tab.document.total_file_bytes = new_total_len;
                                tab.document.dirty = false;
                                tab.document.bump_revision();
                                tab.document.saved_revision = tab.document.revision;
                                tab.document.refresh_disk_mtime();
                                tab.document.refresh_streaming_banner();
                            }
                            app.sync_file_watcher();
                            app.record_recent(target_path);
                            app.set_status(format!(
                                "Saved window ({})",
                                Document::format_size_u64(new_total_len)
                            ));
                            app.persist_session();
                        }
                        Err(e) => {
                            app.set_status(format!("Streaming save failed: {e}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
            return true;
        }

        let existing_path = self.tabs.get(idx).and_then(|t| t.document.path.clone());
        let target_path = if save_as || existing_path.is_none() {
            let mut dialog = rfd::FileDialog::new();
            if let Some(tab) = self.tabs.get(idx) {
                dialog = dialog.set_file_name(tab.document.display_title());
            }
            dialog.save_file()
        } else {
            existing_path
        };

        let Some(path) = target_path else {
            return false;
        };

        // Apply optional save-time hygiene settings (trim trailing WS / ensure final newline)
        if let Some(tab) = self.tabs.get_mut(idx)
            && !tab.document.kind.is_binary()
        {
            let eol = tab.document.line_ending.as_str().to_string();
            let mut text = tab.document.text.clone();
            let mut modified = false;
            if self.settings.trim_trailing_whitespace_on_save {
                let trimmed = split_lines_cr_aware(&text)
                    .into_iter()
                    .map(|l| l.trim_end())
                    .collect::<Vec<_>>()
                    .join(&eol);
                if trimmed != text {
                    text = trimmed;
                    modified = true;
                }
            }
            if self.settings.ensure_final_newline
                && !text.is_empty()
                && !text.ends_with('\n')
                && !text.ends_with('\r')
            {
                text.push_str(&eol);
                modified = true;
            }
            if modified {
                tab.document.set_text(text);
            }
        }

        let bytes = match self.tabs.get(idx) {
            Some(tab) => tab.document.to_save_bytes(),
            None => return false,
        };
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                if let Some(tab) = self.tabs.get_mut(idx) {
                    if let Some(sp_id) = tab.document.scratchpad_id.take() {
                        let _ = delete_scratchpad(&sp_id);
                        remove_recovery_buffer_by_id(&sp_id);
                    }
                    tab.document.auto_title = None;
                    tab.document.mark_saved(path.clone());
                    tab.document.release_clean_utf8_raw_bytes();
                    remove_recovery_buffer(tab.document.id);
                }
                self.sync_file_watcher();
                self.record_recent(path);
                self.set_status("Saved");
                self.persist_session();
                cx.notify();
                true
            }
            Err(e) => {
                self.set_status(format!("Save failed: {}", e));
                cx.notify();
                false
            }
        }
    }

    pub fn save_active(&mut self, save_as: bool, cx: &mut Context<Self>) {
        let idx = self.effective_active_index();
        let _ = self.save_tab(idx, save_as, cx);
    }

    // -----------------------------------------------------------------------
    // Built-In Diff Viewer (Tabs / Clipboard / Disk / CLI `--diff`)
    // -----------------------------------------------------------------------

    fn open_computed_diff(
        &mut self,
        title: String,
        left_label: String,
        left_text: String,
        right_label: String,
        right_text: String,
    ) {
        let diff_doc = compute_text_diff(
            &left_label,
            &left_text,
            &right_label,
            &right_text,
            self.diff_semantic,
        );
        let patch_text = diff_doc.to_unified_patch();
        let id = self.alloc_id();
        let mut doc = Document::from_parts(
            id,
            None,
            Vec::new(),
            patch_text,
            FileKind::Diff,
            Encoding::Utf8,
            LineEnding::Lf,
        );
        doc.title = title;
        doc.read_only = true;
        doc.view_mode = ViewMode::Preview;
        self.diff_sources.insert(
            id,
            BuiltInDiffSource {
                left_label,
                left_text,
                right_label,
                right_text,
            },
        );
        self.diff_computed.insert(id, diff_doc);
        self.tabs.push(TabState::new(doc));
        self.active_index = self.tabs.len() - 1;
        self.active_pane_is_secondary = false;
        self.diff_active_hunk = 0;
    }

    fn open_diff_files_inner(&mut self, left: &Path, right: &Path) {
        let left_text = std::fs::read_to_string(left).unwrap_or_default();
        let right_text = std::fs::read_to_string(right).unwrap_or_default();
        let left_label = left
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("left")
            .to_string();
        let right_label = right
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("right")
            .to_string();
        self.open_computed_diff(
            format!("Diff: {left_label} ↔ {right_label}"),
            left_label,
            left_text,
            right_label,
            right_text,
        );
        self.set_status("Opened built-in Diff view");
    }

    pub fn diff_two_tabs(&mut self, cx: &mut Context<Self>) {
        let active_idx = self.effective_active_index();
        let other_idx = self
            .tabs
            .iter()
            .enumerate()
            .find(|(i, t)| *i != active_idx && !t.document.kind.is_binary())
            .map(|(i, _)| i);
        let (Some(a), Some(b)) = (
            self.tabs.get(active_idx),
            other_idx.and_then(|i| self.tabs.get(i)),
        ) else {
            self.set_status("Open at least two text tabs to compare");
            cx.notify();
            return;
        };
        let l_label = a.document.display_title();
        let r_label = b.document.display_title();
        let l_text = a.document.text.clone();
        let r_text = b.document.text.clone();
        self.open_computed_diff(
            format!("Diff: {l_label} ↔ {r_label}"),
            l_label,
            l_text,
            r_label,
            r_text,
        );
        self.set_status("Comparing two open tabs");
        cx.notify();
    }

    pub fn diff_with_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            self.set_status("Clipboard is empty");
            cx.notify();
            return;
        };
        let Some((title, text)) = self
            .active_tab()
            .map(|t| (t.document.display_title(), t.document.text.clone()))
        else {
            return;
        };
        self.open_computed_diff(
            format!("Diff: {title} ↔ Clipboard"),
            title,
            text,
            "Clipboard".to_string(),
            clip,
        );
        self.set_status("Comparing active buffer with clipboard");
        cx.notify();
    }

    pub fn diff_vs_disk(&mut self, cx: &mut Context<Self>) {
        let Some((path, title, current)) = self.active_tab().and_then(|t| {
            Some((
                t.document.path.clone()?,
                t.document.display_title(),
                t.document.text.clone(),
            ))
        }) else {
            self.set_status("Active tab has no backing file on disk");
            cx.notify();
            return;
        };
        match std::fs::read_to_string(&path) {
            Ok(disk_text) => {
                self.open_computed_diff(
                    format!("Diff: {title} (Disk ↔ Buffer)"),
                    format!("{title} (Disk)"),
                    disk_text,
                    format!("{title} (Buffer)"),
                    current,
                );
                self.set_status("Comparing active buffer against saved disk file");
            }
            Err(e) => self.set_status(format!("Failed to read disk file: {e}")),
        }
        cx.notify();
    }

    fn toggle_semantic_diff(&mut self, cx: &mut Context<Self>) {
        self.diff_semantic = !self.diff_semantic;
        if let Some(doc_id) = self.active_tab().map(|t| t.document.id)
            && let Some(src) = self.diff_sources.get(&doc_id).cloned()
        {
            let recomputed = compute_text_diff(
                &src.left_label,
                &src.left_text,
                &src.right_label,
                &src.right_text,
                self.diff_semantic,
            );
            self.diff_computed.insert(doc_id, recomputed);
            self.diff_active_hunk = 0;
        }
        self.set_status(if self.diff_semantic {
            "Semantic JSON/YAML diff enabled"
        } else {
            "Line-by-line diff enabled"
        });
        cx.notify();
    }

    fn step_diff_hunk(&mut self, delta: isize, cx: &mut Context<Self>) {
        let hunk_count = self
            .active_tab()
            .and_then(|t| self.diff_computed.get(&t.document.id))
            .map(|d| d.hunk_indices.len())
            .unwrap_or(0);
        if hunk_count > 0 {
            if delta >= 0 {
                self.diff_active_hunk = (self.diff_active_hunk + 1) % hunk_count;
            } else if self.diff_active_hunk == 0 {
                self.diff_active_hunk = hunk_count - 1;
            } else {
                self.diff_active_hunk -= 1;
            }
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Bookmarks, Code Folding, Macros & External CLI Tools
    // -----------------------------------------------------------------------

    pub fn toggle_bookmark_at_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let added = tab.document.toggle_bookmark(line);
            self.set_status(if added {
                format!("Bookmarked line {}", line + 1)
            } else {
                format!("Removed bookmark on line {}", line + 1)
            });
            cx.notify();
        }
    }

    pub fn toggle_bookmark_current(&mut self, cx: &mut Context<Self>) {
        if let Some(line) = self.active_tab().map(|t| t.document.cursor_line) {
            self.toggle_bookmark_at_line(line, cx);
        }
    }

    pub fn jump_bookmark(&mut self, next: bool, cx: &mut Context<Self>) {
        let target = self.active_tab().and_then(|t| {
            if next {
                t.document.next_bookmark(t.document.cursor_line)
            } else {
                t.document.prev_bookmark(t.document.cursor_line)
            }
        });
        if let Some(line) = target {
            self.jump_to_line_col(line + 1, 1, cx);
            self.set_status(format!("Bookmark line {}", line + 1));
        } else {
            self.set_status("No bookmarks in current file");
            cx.notify();
        }
    }

    pub fn mark_all_search_matches(&mut self, cx: &mut Context<Self>) {
        let opts = self
            .active_tab()
            .map(|t| self.search_opts(t.document.search_case_sensitive))
            .unwrap_or_default();
        let query = self
            .active_tab()
            .map(|t| t.document.search_query.clone())
            .unwrap_or_default();
        if query.is_empty() {
            self.set_status("Enter a Find query first to mark matching lines");
            cx.notify();
            return;
        }
        let idx = self.effective_active_index();
        let search_res: Result<Vec<usize>, String> = if let Some(tab) = self.tabs.get(idx) {
            match self
                .view_cache
                .get_or_load_search_matches(&tab.document, &query, opts)
            {
                Ok((hits, _)) => Ok(hits.iter().map(|h| h.line.saturating_sub(1)).collect()),
                Err(e) => Err(e.clone()),
            }
        } else {
            return;
        };
        let lines = match search_res {
            Ok(lines) => lines,
            Err(e) => {
                self.set_status(format!("Regex error: {e}"));
                cx.notify();
                return;
            }
        };
        let count = lines.len();
        let total_bookmarks = if let Some(tab) = self.tabs.get_mut(idx) {
            tab.document.mark_lines(lines);
            Some(tab.document.bookmarks.len())
        } else {
            None
        };
        if let Some(bm_len) = total_bookmarks {
            self.set_status(format!(
                "Bookmarked {bm_len} line(s) ({count} match hit(s))"
            ));
        }
        cx.notify();
    }

    pub fn copy_bookmarked_lines(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            if tab.document.bookmarks.is_empty() {
                self.set_status("No bookmarked lines to copy");
            } else {
                let text = tab.document.bookmarked_lines_text();
                let count = tab.document.bookmarks.len();
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.set_status(format!("Copied {count} bookmarked line(s)"));
            }
            cx.notify();
        }
    }

    pub fn delete_bookmarked_lines(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let removed = tab.document.delete_bookmarked_lines();
            if removed > 0 {
                self.set_status(format!("Deleted {removed} bookmarked line(s)"));
                self.save_active_recovery();
            } else {
                self.set_status("No bookmarked lines to delete");
            }
            cx.notify();
        }
    }

    pub fn delete_unmarked_lines(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let removed = tab.document.delete_unmarked_lines();
            if removed > 0 {
                self.set_status(format!("Deleted {removed} unmarked line(s)"));
                self.save_active_recovery();
            } else {
                self.set_status("No unmarked lines deleted");
            }
            cx.notify();
        }
    }

    pub fn clear_bookmarks(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.document.clear_bookmarks();
            self.set_status("Cleared all bookmarks");
            cx.notify();
        }
    }

    pub fn toggle_fold_at_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.document.toggle_fold(line);
            cx.notify();
        }
    }

    pub fn fold_all(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let lang = match &tab.document.kind {
                FileKind::Code(l) => l.as_str(),
                FileKind::Json => "json",
                FileKind::Yaml => "yaml",
                FileKind::Xml => "xml",
                _ => "",
            };
            let lines = split_lines_cr_aware(&tab.document.text);
            let ranges = compute_fold_ranges(&lines, lang);
            for (start, _end) in ranges {
                tab.document.folded_lines.insert(start);
            }
            let count = tab.document.folded_lines.len();
            self.set_status(format!("Folded {count} block(s)"));
            cx.notify();
        }
    }

    pub fn unfold_all(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.document.clear_folds();
            self.set_status("Unfolded all blocks");
            cx.notify();
        }
    }

    pub fn toggle_macro_record(&mut self, cx: &mut Context<Self>) {
        let now_recording = self.macro_recorder.toggle_recording();
        self.set_status(if now_recording {
            "Recording macro… (Ctrl+Shift+R to stop)"
        } else {
            "Stopped macro recording"
        });
        cx.notify();
    }

    fn apply_macro_op(&mut self, op: &MacroOp, cx: &mut Context<Self>) {
        match op {
            MacroOp::InsertText(s) => self.insert_text_at_cursor_kind(s, EditKind::Other, cx),
            MacroOp::Backspace => self.backspace_at_cursor(cx),
            MacroOp::Delete => self.delete_at_cursor(cx),
            MacroOp::Enter => self.insert_newline_auto_indent(cx),
            MacroOp::Tab => self.indent_or_insert_tab(false, cx),
            MacroOp::ShiftTab => self.indent_or_insert_tab(true, cx),
            MacroOp::MoveLeft => self.move_cursor(0, -1, false, cx),
            MacroOp::MoveRight => self.move_cursor(0, 1, false, cx),
            MacroOp::MoveUp => self.move_cursor(-1, 0, false, cx),
            MacroOp::MoveDown => self.move_cursor(1, 0, false, cx),
            MacroOp::Home => self.move_home(false, cx),
            MacroOp::End => self.move_end(false, cx),
            MacroOp::SelectAll => self.select_all(cx),
        }
    }

    pub fn replay_macro(&mut self, cx: &mut Context<Self>) {
        if !self.macro_recorder.has_macro() {
            self.set_status("No macro recorded yet");
            cx.notify();
            return;
        }
        let was_rec = self.macro_recorder.is_recording();
        if was_rec {
            self.macro_recorder.stop_recording();
        }
        let ops: Vec<MacroOp> = self.macro_recorder.ops().to_vec();
        for op in &ops {
            self.apply_macro_op(op, cx);
        }
        self.set_status(format!("Replayed macro ({} ops)", ops.len()));
        cx.notify();
    }

    pub fn replay_macro_to_eof(&mut self, cx: &mut Context<Self>) {
        if !self.macro_recorder.has_macro() {
            self.set_status("No macro recorded yet");
            cx.notify();
            return;
        }
        if self.macro_recorder.is_recording() {
            self.macro_recorder.stop_recording();
        }
        let ops: Vec<MacroOp> = self.macro_recorder.ops().to_vec();
        let mut runs = 0usize;
        const MAX_EOF_RUNS: usize = 5_000;
        while runs < MAX_EOF_RUNS {
            let Some((before_line, total_lines)) = self
                .active_tab()
                .map(|t| (t.document.cursor_line, t.document.line_count()))
            else {
                break;
            };
            for op in &ops {
                self.apply_macro_op(op, cx);
            }
            runs += 1;
            let Some(after_line) = self.active_tab().map(|t| t.document.cursor_line) else {
                break;
            };
            if after_line + 1 >= total_lines && after_line <= before_line {
                break;
            }
            if after_line == before_line && runs >= 1 {
                // Guard against infinite loop if macro doesn't advance cursor line.
                break;
            }
        }
        self.set_status(format!("Replayed macro {runs} time(s)"));
        cx.notify();
    }

    pub fn run_external_tool_action(&mut self, cx: &mut Context<Self>) {
        let mut tools = load_external_tools();
        if tools.is_empty() && !self.settings.external_tools.is_empty() {
            tools = self.settings.external_tools.clone();
        }
        if tools.is_empty() {
            if let Some(path) = tools_file_path() {
                if !path.exists() {
                    let sample = vec![ExternalToolConfig {
                        name: "Word Count (wc)".to_string(),
                        command: "wc".to_string(),
                        args: vec!["-l".to_string(), "-w".to_string()],
                        pass_selection: true,
                        replace_selection: false,
                    }];
                    let _ = save_external_tools(&sample);
                }
                self.open_path_inner(&path, true);
                self.set_status("Opened tools.json — configure external CLI tools and save");
                cx.notify();
            } else {
                self.set_status("No external tools configured in tools.json");
                cx.notify();
            }
            return;
        }

        let tool = tools[0].clone();
        let active_info = self.active_tab().map(|t| {
            let sel = t.document.selection_range().map(|((sl, sc), (el, ec))| {
                let s = Self::line_col_byte_offset(&t.document.text, sl, sc);
                let e = Self::line_col_byte_offset(&t.document.text, el, ec);
                (s, e, t.document.text.get(s..e).unwrap_or("").to_string())
            });
            (
                t.document.id,
                t.document.path.clone(),
                t.document.text.clone(),
                sel,
            )
        });
        let Some((doc_id, file_path, full_text, selection)) = active_info else {
            return;
        };

        let stdin_payload = if tool.pass_selection {
            Some(
                selection
                    .as_ref()
                    .map(|(_, _, s)| s.clone())
                    .unwrap_or(full_text),
            )
        } else {
            None
        };
        let tool_name = tool.name.clone();
        let replace_sel = tool.replace_selection;
        self.bg_busy_label = Some(format!("Running {tool_name}…"));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    run_external_tool(&tool, stdin_payload.as_deref(), file_path.as_deref())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.bg_busy_label = None;
                match res {
                    Ok(out) => {
                        if !out.success {
                            let err = out.stderr.trim();
                            app.set_status(format!(
                                "{tool_name} exited ({}): {}",
                                out.exit_code,
                                if err.is_empty() { "failed" } else { err }
                            ));
                        } else if replace_sel
                            && let Some(tab) = app.tabs.iter_mut().find(|t| t.document.id == doc_id)
                            && !tab.document.read_only
                        {
                            tab.document.push_undo_kind(EditKind::Other);
                            if let Some((s, e, _)) = selection {
                                tab.document.delete_range(s, e);
                                tab.document.insert_str_at(s, &out.stdout);
                            } else {
                                tab.document.set_text(out.stdout);
                            }
                            tab.document.clear_selection();
                            app.save_active_recovery();
                            app.set_status(format!("{tool_name} replaced buffer/selection"));
                        } else {
                            let id = app.alloc_id();
                            let analysis = analyze_file(None, out.stdout.as_bytes());
                            let mut doc = Document::from_parts(
                                id,
                                None,
                                Vec::new(),
                                out.stdout,
                                analysis.kind,
                                Encoding::Utf8,
                                LineEnding::Lf,
                            );
                            doc.title = format!("{tool_name} output");
                            doc.scratchpad_id = Some(generate_unique_buffer_id());
                            doc.auto_title = Some(doc.title.clone());
                            app.tabs.push(TabState::new(doc));
                            app.active_index = app.tabs.len() - 1;
                            app.set_status(format!("{tool_name} completed"));
                        }
                    }
                    Err(e) => {
                        app.set_status(format!("{tool_name} failed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_settings_json(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = settings_file_path() {
            if !path.exists() {
                let _ = save_settings(&self.settings);
            }
            self.settings_open = false;
            self.open_path_inner(&path, true);
            self.sync_file_watcher();
            self.set_status("Opened settings.json");
            cx.notify();
        }
    }

    pub fn toggle_devtools_drawer(&mut self, cx: &mut Context<Self>) {
        self.devtools_open = !self.devtools_open;
        if self.devtools_open {
            // Seed from active editor selection if available.
            if let Some(tab) = self.active_tab()
                && let Some(((sl, sc), (el, ec))) = tab.document.selection_range()
            {
                let s = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let e = Self::line_col_byte_offset(&tab.document.text, el, ec);
                if let Some(slice) = tab.document.text.get(s..e)
                    && !slice.trim().is_empty()
                {
                    self.devtools_input = slice.trim().to_string();
                    self.devtools_input_cursor = self.devtools_input.chars().count();
                }
            }
        } else if self.active_viewer_input == Some(ActiveViewerInput::DevToolsInput) {
            self.active_viewer_input = None;
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Formatting, Transforms, Conversions & Exports
    // -----------------------------------------------------------------------

    pub fn format_active_document(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let (label, result) = match tab.document.kind {
                FileKind::Json => (
                    "JSON",
                    pretty_print_json(&tab.document.text)
                        .map_err(|e| format!("Ln {}, Col {}: {}", e.line, e.column, e.message)),
                ),
                FileKind::Xml => (
                    "XML",
                    pretty_print_xml(&tab.document.text)
                        .map_err(|e| format!("Ln {}, Col {}: {}", e.line, e.column, e.message)),
                ),
                FileKind::Yaml => (
                    "YAML",
                    pretty_print_yaml(&tab.document.text)
                        .map_err(|e| format!("Ln {}, Col {}: {}", e.line, e.column, e.message)),
                ),
                FileKind::Toml => (
                    "TOML",
                    pretty_print_toml(&tab.document.text)
                        .map_err(|e| format!("Ln {}, Col {}: {}", e.line, e.column, e.message)),
                ),
                _ => {
                    self.set_status("Format is supported for JSON, XML, YAML, and TOML");
                    cx.notify();
                    return;
                }
            };
            match result {
                Ok(text) => {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(text);
                    tab.document.clear_selection();
                    self.set_status(format!("{label} formatted"));
                }
                Err(msg) => {
                    self.set_status(format!("Cannot format invalid {label} ({msg})"));
                }
            }
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn format_active_json(&mut self, minify: bool, cx: &mut Context<Self>) {
        if !minify {
            self.format_active_document(cx);
            return;
        }
        if let Some(tab) = self.active_tab_mut() {
            match minify_json(&tab.document.text) {
                Ok(text) => {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(text);
                    tab.document.clear_selection();
                    self.set_status("JSON minified");
                }
                Err(e) => {
                    self.set_status(format!(
                        "Cannot minify invalid JSON (Ln {}, Col {})",
                        e.line, e.column
                    ));
                }
            }
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn sort_active_json_keys(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            match canonicalize_json(&tab.document.text) {
                Ok(sorted) => {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(sorted);
                    tab.document.clear_selection();
                    self.set_status("Sorted JSON keys alphabetically");
                    self.save_active_recovery();
                }
                Err(e) => self.set_status(format!("Cannot sort keys: {e}")),
            }
            cx.notify();
        }
    }

    pub fn convert_active_structured(&mut self, target_kind: FileKind, cx: &mut Context<Self>) {
        let Some((from_kind, text, title)) = self.active_tab().map(|t| {
            (
                t.document.kind.clone(),
                t.document.text.clone(),
                t.document.display_title(),
            )
        }) else {
            return;
        };
        match convert_structured(&from_kind, &target_kind, &text) {
            Ok(converted) => {
                let id = self.alloc_id();
                let mut doc = Document::from_parts(
                    id,
                    None,
                    Vec::new(),
                    converted,
                    target_kind.clone(),
                    Encoding::Utf8,
                    LineEnding::Lf,
                );
                doc.title = format!("{title}.{}", target_kind.short_badge().to_ascii_lowercase());
                doc.scratchpad_id = Some(generate_unique_buffer_id());
                doc.auto_title = Some(doc.title.clone());
                doc.view_mode = ViewMode::Split;
                self.tabs.push(TabState::new(doc));
                self.active_index = self.tabs.len() - 1;
                self.set_status(format!("Converted to {}", target_kind.label()));
            }
            Err(e) => {
                self.set_status(format!("Conversion failed: {e}"));
            }
        }
        cx.notify();
    }

    pub fn export_active_markdown_html(&mut self, cx: &mut Context<Self>) {
        let Some((title, text)) = self
            .active_tab()
            .map(|t| (t.document.display_title(), t.document.text.clone()))
        else {
            return;
        };
        let html = export_markdown_to_html(&text, &title);
        let default_name = format!(
            "{}.html",
            title.trim_end_matches(".md").trim_end_matches(".markdown")
        );
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .save_file()
        {
            match std::fs::write(&dest, html.as_bytes()) {
                Ok(()) => self.set_status(format!("Exported HTML to {}", dest.display())),
                Err(e) => self.set_status(format!("HTML export failed: {e}")),
            }
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(html));
            self.set_status("Copied exported HTML to clipboard");
        }
        cx.notify();
    }

    pub fn export_active_table_csv(&mut self, cx: &mut Context<Self>) {
        let Some((title, text)) = self
            .active_tab()
            .map(|t| (t.document.display_title(), t.document.text.clone()))
        else {
            return;
        };
        let csv_out = export_filtered_csv_from_text(&text, self.table_delimiter, &self.table_query);
        let default_name = format!("{title}_filtered.csv");
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .save_file()
        {
            match std::fs::write(&dest, csv_out.as_bytes()) {
                Ok(()) => self.set_status(format!("Exported CSV to {}", dest.display())),
                Err(e) => self.set_status(format!("CSV export failed: {e}")),
            }
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(csv_out));
            self.set_status("Copied filtered CSV to clipboard");
        }
        cx.notify();
    }

    fn export_active_sqlite(&mut self, fmt: SqliteExportFormat, cx: &mut Context<Self>) {
        let idx = self.effective_active_index();
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        let grid: Option<(Vec<String>, Vec<Vec<String>>)> =
            if self.sqlite_show_query_results && !self.sqlite_sql_query.trim().is_empty() {
                self.view_cache
                    .get_sqlite_query_result(&tab.document, &self.sqlite_sql_query, 1_000)
                    .map(|r| (r.columns.clone(), r.rows.clone()))
            } else {
                let table_name = self.sqlite_table.clone().or_else(|| {
                    self.view_cache
                        .get_sqlite_schema(&tab.document)
                        .and_then(|r| r.as_ref().ok())
                        .and_then(|s| s.tables.first().map(|t| t.name.clone()))
                });
                table_name.and_then(|tn| {
                    self.view_cache
                        .get_or_load_sqlite_page(
                            &tab.document,
                            &tn,
                            &self.sqlite_table_query,
                            self.sqlite_page,
                            SQLITE_ROWS_PER_PAGE,
                        )
                        .as_ref()
                        .ok()
                        .map(|p| (p.columns.clone(), p.rows.clone()))
                })
            };
        let Some((cols, rows)) = grid else {
            self.set_status("No SQLite table/query rows to export");
            cx.notify();
            return;
        };
        let output = export_sqlite_grid(&cols, &rows, fmt);
        cx.write_to_clipboard(ClipboardItem::new_string(output));
        let label = match fmt {
            SqliteExportFormat::Csv => "CSV",
            SqliteExportFormat::Json => "JSON",
            SqliteExportFormat::Markdown => "Markdown",
        };
        self.set_status(format!("Copied SQLite grid as {label}"));
        cx.notify();
    }

    fn run_sqlite_query(&mut self, cx: &mut Context<Self>) {
        let sql = self.sqlite_sql_query.trim().to_string();
        if sql.is_empty() {
            return;
        }
        let idx = self.effective_active_index();
        if let Some(tab) = self.tabs.get(idx) {
            let res = self
                .view_cache
                .get_or_load_sqlite_query_result(&tab.document, &sql, 1_000)
                .clone();
            self.sqlite_show_query_results = true;
            self.sqlite_show_schema = false;
            if let Some(err) = res.error {
                self.set_status(format!("SQL error: {err}"));
            } else {
                self.set_status(format!(
                    "Query returned {} row(s) in {} ms",
                    res.rows.len(),
                    res.elapsed_ms
                ));
            }
        }
        cx.notify();
    }

    fn open_sqlite_blob_in_hex(
        &mut self,
        table: &str,
        row_offset: usize,
        col: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(db_path) = self.active_tab().and_then(|t| t.document.path.clone()) else {
            return;
        };
        match read_sqlite_blob(&db_path, table, row_offset as i64, col) {
            Ok(Some(bytes)) => {
                let id = self.alloc_id();
                let mut doc = Document::from_parts(
                    id,
                    None,
                    bytes.clone(),
                    String::new(),
                    FileKind::Binary,
                    Encoding::Utf8,
                    LineEnding::Lf,
                );
                doc.title = format!("{table}.{col}[{row_offset}]");
                doc.in_memory_bytes = Some(bytes);
                doc.read_only = true;
                doc.view_mode = ViewMode::Hex;
                self.tabs.push(TabState::new(doc));
                self.active_index = self.tabs.len() - 1;
                self.set_status(format!("Opened BLOB {table}.{col} in Hex Inspector"));
            }
            Ok(None) => self.set_status("BLOB cell is NULL or empty"),
            Err(e) => self.set_status(format!("Failed to read BLOB: {e}")),
        }
        cx.notify();
    }

    pub fn copy_active_to_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            // Multi-cursor copy joins all cursor selections with newline!
            if tab.document.has_multi_cursor() {
                let mut ranges = Self::collect_multi_edit_ranges(&tab.document);
                ranges.reverse();
                let parts: Vec<&str> = ranges
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .filter_map(|(s, e)| tab.document.text.get(s..e))
                    .collect();
                if !parts.is_empty() {
                    let joined = parts.join(tab.document.line_ending.as_str());
                    cx.write_to_clipboard(ClipboardItem::new_string(joined));
                    self.set_status(format!("Copied {} selections", parts.len()));
                    cx.notify();
                    return;
                }
            }
            let (text, msg) = if let Some(((sl, sc), (el, ec))) = tab.document.selection_range() {
                let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
                let slice = tab
                    .document
                    .text
                    .get(start..end)
                    .unwrap_or(&tab.document.text)
                    .to_string();
                (slice, "Copied selection to clipboard")
            } else {
                (tab.document.text.clone(), "Copied document to clipboard")
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.set_status(msg);
            cx.notify();
        }
    }

    pub fn copy_table_as_json(&mut self, cx: &mut Context<Self>) {
        let delim = self.table_delimiter;
        if let Some(tab) = self.active_tab() {
            let table = parse_table(&tab.document.text, delim, 50_000);
            let json = table_to_json(&table);
            cx.write_to_clipboard(ClipboardItem::new_string(json));
            self.set_status("Copied table as JSON");
            cx.notify();
        }
    }

    pub fn copy_table_as_markdown(&mut self, cx: &mut Context<Self>) {
        let delim = self.table_delimiter;
        if let Some(tab) = self.active_tab() {
            let table = parse_table(&tab.document.text, delim, 50_000);
            let md = table_to_markdown(&table);
            cx.write_to_clipboard(ClipboardItem::new_string(md));
            self.set_status("Copied table as Markdown");
            cx.notify();
        }
    }

    fn commit_csv_cell_edit(&mut self, cx: &mut Context<Self>) {
        let Some((row_idx, col_idx)) = self.csv_editing_cell.take() else {
            return;
        };
        let new_val = std::mem::take(&mut self.csv_edit_text);
        self.csv_edit_cursor = 0;
        let delim_override = self.table_delimiter;
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let delim = delim_override.unwrap_or_else(|| sniff_delimiter(&tab.document.text));
            let updated = update_csv_cell(&tab.document.text, delim, row_idx, col_idx, &new_val);
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.set_text(updated);
            self.set_status("Updated CSV cell");
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn cut_active_to_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            if tab.document.has_multi_cursor() {
                let ranges = Self::collect_multi_edit_ranges(&tab.document);
                let mut asc = ranges.clone();
                asc.reverse();
                let parts: Vec<String> = asc
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .filter_map(|(s, e)| tab.document.text.get(s..e).map(str::to_string))
                    .collect();
                if !parts.is_empty() {
                    let joined = parts.join(tab.document.line_ending.as_str());
                    cx.write_to_clipboard(ClipboardItem::new_string(joined));
                    tab.document.push_undo_kind(EditKind::Other);
                    Self::apply_multi_cursor_replace(&mut tab.document, &ranges, "");
                    self.set_status(format!("Cut {} selections", parts.len()));
                    self.save_active_recovery();
                    cx.notify();
                    return;
                }
            }
            if let Some(((sl, sc), (el, ec))) = tab.document.selection_range() {
                let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
                let slice = tab.document.text.get(start..end).unwrap_or("").to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(slice));
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                self.set_status("Cut selection to clipboard");
                self.save_active_recovery();
                cx.notify();
            } else {
                let lines = split_lines_cr_aware(&tab.document.text);
                let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
                let line_text = lines.get(line_idx).copied().unwrap_or("").to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(line_text));
                let start = Self::line_col_byte_offset(&tab.document.text, line_idx, 0);
                let end = if line_idx + 1 < lines.len() {
                    Self::line_col_byte_offset(&tab.document.text, line_idx + 1, 0)
                } else {
                    tab.document.text.len()
                }
                .min(tab.document.text.len());
                if start < end {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.delete_range(start, end);
                    let new_line_count = tab.document.line_count().max(1);
                    tab.document.cursor_line = line_idx.min(new_line_count.saturating_sub(1));
                    tab.document.cursor_col = 0;
                    tab.document.clear_selection();
                    self.set_status("Cut line to clipboard");
                    self.save_active_recovery();
                    cx.notify();
                }
            }
        }
    }

    pub fn delete_current_line(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
            let start = Self::line_col_byte_offset(&tab.document.text, line_idx, 0);
            let end = if line_idx + 1 < lines.len() {
                Self::line_col_byte_offset(&tab.document.text, line_idx + 1, 0)
            } else {
                tab.document.text.len()
            }
            .min(tab.document.text.len());
            if start < end {
                tab.document.push_undo_kind(EditKind::Other);
                tab.document.delete_range(start, end);
                let new_line_count = tab.document.line_count().max(1);
                tab.document.cursor_line = line_idx.min(new_line_count.saturating_sub(1));
                tab.document.cursor_col = 0;
                tab.document.clear_selection();
                self.save_active_recovery();
                cx.notify();
            }
        }
    }

    pub fn undo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.undo()
        {
            self.set_status("Undid last edit");
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn redo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.redo()
        {
            self.set_status("Redid edit");
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let last_line = lines.len().saturating_sub(1);
            let last_col = lines.last().map(|l| l.chars().count()).unwrap_or(0);
            tab.document.selection_anchor = Some((0, 0));
            tab.document.cursor_line = last_line;
            tab.document.cursor_col = last_col;
            cx.notify();
        }
    }

    pub fn duplicate_line_or_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            if let Some(((sl, sc), (el, ec))) = tab.document.selection_range() {
                let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
                let slice = tab.document.text.get(start..end).unwrap_or("").to_string();
                if !slice.is_empty() {
                    tab.document.record_insert(end, &slice, EditKind::Other);
                    tab.document.insert_str_at(end, &slice);
                    self.save_active_recovery();
                    cx.notify();
                }
            } else {
                let eol = tab.document.line_ending.as_str().to_string();
                let lines = split_lines_cr_aware(&tab.document.text);
                let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
                let line_text = lines.get(line_idx).copied().unwrap_or("").to_string();
                let insert_pos = Self::line_col_byte_offset(
                    &tab.document.text,
                    line_idx,
                    line_text.chars().count(),
                );
                let payload = format!("{eol}{line_text}");
                tab.document
                    .record_insert(insert_pos, &payload, EditKind::Other);
                tab.document.insert_str_at(insert_pos, &payload);
                tab.document.cursor_line = line_idx + 1;
                self.save_active_recovery();
                cx.notify();
            }
        }
    }

    pub fn move_line(&mut self, dir: isize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let eol = tab.document.line_ending.as_str().to_string();
            let mut lines: Vec<String> = split_lines_cr_aware(&tab.document.text)
                .into_iter()
                .map(|s| s.to_string())
                .collect();
            if lines.len() < 2 {
                return;
            }
            let idx = tab.document.cursor_line.min(lines.len() - 1);
            let target = (idx as isize + dir).clamp(0, (lines.len() - 1) as isize) as usize;
            if target == idx {
                return;
            }
            lines.swap(idx, target);
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.set_text(lines.join(&eol));
            tab.document.cursor_line = target;
            tab.document.clear_selection();
            self.save_active_recovery();
            cx.notify();
        }
    }

    fn comment_prefix_for_kind(kind: &FileKind) -> (&'static str, &'static str) {
        match kind {
            FileKind::Yaml | FileKind::Toml => ("# ", ""),
            FileKind::Xml => ("<!-- ", " -->"),
            FileKind::Code(lang) => match lang.to_ascii_lowercase().as_str() {
                "python" | "shell" | "bash" | "sh" | "ruby" | "perl" | "ini" | "yaml" | "toml"
                | "nix" | "r" => ("# ", ""),
                "sql" | "lua" | "haskell" => ("-- ", ""),
                "html" | "xml" | "vue" | "svelte" => ("<!-- ", " -->"),
                _ => ("// ", ""),
            },
            _ => ("// ", ""),
        }
    }

    pub fn toggle_line_comment(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let (prefix, suffix) = Self::comment_prefix_for_kind(&tab.document.kind);
            let prefix_trim = prefix.trim_end();
            let eol = tab.document.line_ending.as_str().to_string();
            let mut lines: Vec<String> = split_lines_cr_aware(&tab.document.text)
                .into_iter()
                .map(|s| s.to_string())
                .collect();
            let (start_line, end_line) =
                if let Some(((sl, _), (el, _))) = tab.document.selection_range() {
                    (sl, el)
                } else {
                    (tab.document.cursor_line, tab.document.cursor_line)
                };
            let start_line = start_line.min(lines.len().saturating_sub(1));
            let end_line = end_line.min(lines.len().saturating_sub(1));
            let all_commented = (start_line..=end_line).all(|i| {
                let t = lines[i].trim_start();
                t.is_empty() || t.starts_with(prefix_trim)
            });

            for line in &mut lines[start_line..=end_line] {
                if all_commented {
                    if let Some(pos) = line.find(prefix) {
                        line.replace_range(pos..pos + prefix.len(), "");
                    } else if let Some(pos) = line.find(prefix_trim) {
                        line.replace_range(pos..pos + prefix_trim.len(), "");
                    }
                    if !suffix.is_empty() && line.ends_with(suffix) {
                        line.truncate(line.len() - suffix.len());
                    }
                } else {
                    let indent_len = line.len() - line.trim_start().len();
                    line.insert_str(indent_len, prefix);
                    if !suffix.is_empty() {
                        line.push_str(suffix);
                    }
                }
            }
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.set_text(lines.join(&eol));
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn select_next_occurrence(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if !tab.document.has_selection() {
                let lines = split_lines_cr_aware(&tab.document.text);
                let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
                let line_text = lines.get(line_idx).copied().unwrap_or("");
                let (w_start, w_end) = word_bounds_at(line_text, tab.document.cursor_col);
                if w_start < w_end {
                    tab.document.selection_anchor = Some((line_idx, w_start));
                    tab.document.cursor_line = line_idx;
                    tab.document.cursor_col = w_end;
                    cx.notify();
                }
                return;
            }
            let Some(primary_range @ ((sl, sc), (el, ec))) = tab.document.selection_range() else {
                return;
            };
            let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
            let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
            let selected = tab.document.text.get(start..end).unwrap_or("").to_string();
            if selected.is_empty() {
                return;
            }
            let mut search_from = tab
                .document
                .extra_selections
                .last()
                .map(|&(_, (elx, ecx))| Self::line_col_byte_offset(&tab.document.text, elx, ecx))
                .unwrap_or(end);
            if search_from > tab.document.text.len() {
                search_from = 0;
            }

            let find_next = |from: usize| -> Option<((usize, usize), (usize, usize))> {
                let mut pos = from;
                while pos <= tab.document.text.len() {
                    let rel = tab.document.text[pos..].find(&selected)?;
                    let abs = pos + rel;
                    let (l1, c1) = Self::byte_to_line_col(&tab.document.text, abs);
                    let (l2, c2) = Self::byte_to_line_col(&tab.document.text, abs + selected.len());
                    let range = (
                        (l1.saturating_sub(1), c1.saturating_sub(1)),
                        (l2.saturating_sub(1), c2.saturating_sub(1)),
                    );
                    if range != primary_range && !tab.document.extra_selections.contains(&range) {
                        return Some(range);
                    }
                    pos = abs + selected.len().max(1);
                }
                None
            };

            if let Some(range @ (_, end_pos)) = find_next(search_from).or_else(|| find_next(0)) {
                tab.document.extra_selections.push(range);
                if !tab.document.extra_cursors.contains(&end_pos)
                    && end_pos != (tab.document.cursor_line, tab.document.cursor_col)
                {
                    tab.document.extra_cursors.push(end_pos);
                }
                tab.scroll_offset_lines = end_pos.0.saturating_sub(5);
                cx.notify();
            }
        }
    }

    pub fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if !tab.document.has_selection() {
                let lines = split_lines_cr_aware(&tab.document.text);
                let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
                let line_text = lines.get(line_idx).copied().unwrap_or("");
                let (w_start, w_end) = word_bounds_at(line_text, tab.document.cursor_col);
                if w_start >= w_end {
                    return;
                }
                tab.document.selection_anchor = Some((line_idx, w_start));
                tab.document.cursor_line = line_idx;
                tab.document.cursor_col = w_end;
            }
            let Some(primary_range @ ((sl, sc), (el, ec))) = tab.document.selection_range() else {
                return;
            };
            let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
            let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
            let selected = tab.document.text.get(start..end).unwrap_or("").to_string();
            if selected.is_empty() {
                return;
            }
            tab.document.clear_extra_cursors();
            let mut pos = 0usize;
            while pos <= tab.document.text.len() && tab.document.extra_cursors.len() < 500 {
                let Some(rel) = tab.document.text[pos..].find(&selected) else {
                    break;
                };
                let abs = pos + rel;
                let (l1, c1) = Self::byte_to_line_col(&tab.document.text, abs);
                let (l2, c2) = Self::byte_to_line_col(&tab.document.text, abs + selected.len());
                let range = (
                    (l1.saturating_sub(1), c1.saturating_sub(1)),
                    (l2.saturating_sub(1), c2.saturating_sub(1)),
                );
                if range != primary_range {
                    tab.document.extra_selections.push(range);
                    tab.document.extra_cursors.push(range.1);
                }
                pos = abs + selected.len().max(1);
            }
            let count = tab.document.cursor_count();
            self.set_status(format!("Selected {count} occurrences"));
            cx.notify();
        }
    }

    pub fn clear_extra_cursors(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.document.clear_extra_cursors();
            self.column_drag_anchor = None;
            cx.notify();
        }
    }

    pub fn toggle_jump_offset(&mut self, cx: &mut Context<Self>) {
        self.jump_offset_open = !self.jump_offset_open;
        if self.jump_offset_open {
            self.jump_offset_query.clear();
            self.jump_offset_cursor = 0;
            self.close_other_modals("jump_offset");
        }
        cx.notify();
    }

    fn close_other_modals(&mut self, keep: &str) {
        self.input_select_all = false;
        self.active_viewer_input = None;
        self.context_menu = None;
        if keep != "palette" {
            self.palette_open = false;
        }
        if keep != "quick_open" {
            self.quick_open_open = false;
        }
        if keep != "find" {
            self.find_open = false;
        }
        if keep != "goto_line" {
            self.goto_line_open = false;
        }
        if keep != "jump_offset" {
            self.jump_offset_open = false;
        }
        if keep != "fif" {
            self.find_in_files_open = false;
        }
        if keep != "settings" {
            self.settings_open = false;
            self.editing_diff_tool = false;
            self.editing_font_family = false;
        }
    }

    fn parse_offset_or_percent(input: &str, total_bytes: u64) -> Option<u64> {
        let s = input.trim();
        if s.is_empty() {
            return None;
        }
        if let Some(pct_str) = s.strip_suffix('%') {
            let pct = pct_str.trim().parse::<f64>().ok()?;
            let clamped = pct.clamp(0.0, 100.0) / 100.0;
            Some(((total_bytes as f64) * clamped).round() as u64)
        } else if let Some(hex_str) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            u64::from_str_radix(hex_str.trim(), 16)
                .ok()
                .map(|v| v.min(total_bytes))
        } else {
            s.parse::<u64>().ok().map(|v| v.min(total_bytes))
        }
    }

    fn jump_to_byte_offset(&mut self, target: u64, cx: &mut Context<Self>) {
        let Some((path_opt, is_streaming, is_dirty, view_mode, encoding)) =
            self.active_tab().map(|t| {
                (
                    t.document.path.clone(),
                    t.document.is_streaming,
                    t.document.dirty,
                    t.document.view_mode,
                    t.document.encoding,
                )
            })
        else {
            cx.notify();
            return;
        };

        if view_mode == ViewMode::Hex {
            let page_bytes = (DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE) as u64;
            let page = (target / page_bytes) as usize;
            if let Some(tab) = self.active_tab_mut() {
                tab.document.hex_page = page;
            }
            self.hex_selected_offset = target as usize;
            self.set_status(format!("Jumped to offset 0x{target:X}"));
            cx.notify();
            return;
        }

        if is_streaming && let Some(path) = path_opt {
            if is_dirty {
                self.set_status("Save or Reload to discard edits before switching windows");
                cx.notify();
                return;
            }
            match read_text_window_aligned(&path, target, STREAM_TEXT_WINDOW_BYTES, encoding) {
                Ok(win) => {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.document.set_text(win.text);
                        tab.document.stream_offset = win.offset;
                        tab.document.stream_window_bytes = win.raw_byte_len;
                        tab.document.total_file_bytes = win.total_file_bytes;
                        tab.document.dirty = false;
                        tab.document.saved_revision = tab.document.revision;
                        tab.document.cursor_line = 0;
                        tab.document.cursor_col = 0;
                        tab.document.undo_stack.clear();
                        tab.document.redo_stack.clear();
                        tab.document.clear_selection();
                        tab.scroll_offset_lines = 0;
                        tab.document.refresh_streaming_banner();
                    }
                    self.set_status(format!(
                        "Jumped to {} (0x{:X})",
                        Document::format_size_u64(win.offset),
                        win.offset
                    ));
                }
                Err(e) => self.set_status(format!("Jump failed: {e}")),
            }
        } else {
            let target_byte = (target as usize).min(
                self.active_tab()
                    .map(|t| t.document.text.len())
                    .unwrap_or(0),
            );
            let (l, c) = self
                .active_tab()
                .map(|t| Self::byte_to_line_col(&t.document.text, target_byte))
                .unwrap_or((1, 1));
            self.jump_to_line_col(l, c, cx);
            return;
        }
        cx.notify();
    }

    fn commit_jump_offset(&mut self, cx: &mut Context<Self>) {
        let query = self.jump_offset_query.trim().to_string();
        self.jump_offset_open = false;
        self.jump_offset_query.clear();
        self.jump_offset_cursor = 0;

        let total_bytes = self
            .active_tab()
            .map(|t| t.document.byte_len_u64())
            .unwrap_or(0);
        let Some(target) = Self::parse_offset_or_percent(&query, total_bytes) else {
            self.set_status("Enter bytes (100000), hex (0x1A00), or percent (50%)");
            cx.notify();
            return;
        };
        self.jump_to_byte_offset(target, cx);
    }

    fn apply_text_transform<F>(&mut self, msg: &'static str, f: F, cx: &mut Context<Self>)
    where
        F: FnOnce(&str, &str) -> String,
    {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let eol = tab.document.line_ending.as_str().to_string();
            if let Some(((sl, sc), (el, ec))) = tab.document.selection_range() {
                let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
                if let Some(slice) = tab.document.text.get(start..end) {
                    let transformed = f(slice, &eol);
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.delete_range(start, end);
                    tab.document.insert_str_at(start, &transformed);
                    self.set_status(msg);
                    self.save_active_recovery();
                    cx.notify();
                }
            } else {
                let transformed = f(&tab.document.text, &eol);
                tab.document.push_undo_kind(EditKind::Other);
                tab.document.set_text(transformed);
                self.set_status(msg);
                self.save_active_recovery();
                cx.notify();
            }
        }
    }

    pub fn sort_lines(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Sorted lines (A–Z)",
            |text, _| sort_lines_ext(text, SortLinesOptions::default()),
            cx,
        );
    }

    pub fn sort_lines_desc(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Sorted lines (Z–A)",
            |text, _| {
                sort_lines_ext(
                    text,
                    SortLinesOptions {
                        descending: true,
                        ..Default::default()
                    },
                )
            },
            cx,
        );
    }

    pub fn sort_lines_numeric(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Sorted lines (Numeric)",
            |text, _| {
                sort_lines_ext(
                    text,
                    SortLinesOptions {
                        numeric: true,
                        ..Default::default()
                    },
                )
            },
            cx,
        );
    }

    pub fn deduplicate_lines(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Deduplicated lines",
            |text, eol| {
                let mut seen = HashSet::new();
                let lines: Vec<&str> = split_lines_cr_aware(text)
                    .into_iter()
                    .filter(|line| seen.insert(*line))
                    .collect();
                lines.join(eol)
            },
            cx,
        );
    }

    pub fn remove_empty_lines_action(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Removed empty lines",
            |text, _| remove_empty_lines(text),
            cx,
        );
    }

    pub fn join_lines_action(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("Joined lines", |text, _| join_lines(text, " "), cx);
    }

    pub fn reverse_lines_action(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("Reversed line order", |text, _| reverse_lines(text), cx);
    }

    pub fn trim_trailing_whitespace(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Trimmed trailing whitespace",
            |text, eol| {
                split_lines_cr_aware(text)
                    .into_iter()
                    .map(|l| l.trim_end())
                    .collect::<Vec<&str>>()
                    .join(eol)
            },
            cx,
        );
    }

    pub fn transform_uppercase(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("Converted to UPPERCASE", |text, _| text.to_uppercase(), cx);
    }

    pub fn transform_lowercase(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("Converted to lowercase", |text, _| text.to_lowercase(), cx);
    }

    pub fn transform_title_case(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform(
            "Converted to Title Case",
            |text, _| {
                let mut out = String::with_capacity(text.len());
                let mut cap_next = true;
                for c in text.chars() {
                    if c.is_alphanumeric() {
                        if cap_next {
                            out.extend(c.to_uppercase());
                            cap_next = false;
                        } else {
                            out.extend(c.to_lowercase());
                        }
                    } else {
                        out.push(c);
                        cap_next = true;
                    }
                }
                out
            },
            cx,
        );
    }

    pub fn encode_base64_action(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("Base64 encoded", |text, _| base64_encode_str(text), cx);
    }

    pub fn decode_base64_action(&mut self, cx: &mut Context<Self>) {
        let mut err_msg = None;
        self.apply_text_transform(
            "Base64 decoded",
            |text, _| match base64_decode_str(text.trim()) {
                Ok(decoded) => decoded,
                Err(e) => {
                    err_msg = Some(e);
                    text.to_string()
                }
            },
            cx,
        );
        if let Some(e) = err_msg {
            self.set_status(format!("Base64 decode failed: {e}"));
            cx.notify();
        }
    }

    pub fn encode_url_action(&mut self, cx: &mut Context<Self>) {
        self.apply_text_transform("URL encoded", |text, _| url_encode(text), cx);
    }

    pub fn decode_url_action(&mut self, cx: &mut Context<Self>) {
        let mut err_msg = None;
        self.apply_text_transform(
            "URL decoded",
            |text, _| match url_decode(text) {
                Ok(decoded) => decoded,
                Err(e) => {
                    err_msg = Some(e);
                    text.to_string()
                }
            },
            cx,
        );
        if let Some(e) = err_msg {
            self.set_status(format!("URL decode failed: {e}"));
            cx.notify();
        }
    }

    /// Phase 0 fix: splits `external_diff_tool` via `parse_command_line_args` so `"code --diff"` works!
    pub fn compare_external_diff(&mut self, cx: &mut Context<Self>) {
        let Some(tool) = self
            .settings
            .external_diff_tool
            .clone()
            .filter(|s| !s.trim().is_empty())
        else {
            self.set_status("Set external_diff_tool in Settings to compare files");
            cx.notify();
            return;
        };
        let parts = parse_command_line_args(&tool);
        let Some((program, extra_args)) = parts.split_first() else {
            self.set_status("Invalid external_diff_tool command");
            cx.notify();
            return;
        };
        let active_idx = self.effective_active_index();
        let active_path = self.active_tab().and_then(|t| t.document.path.clone());
        let other_path = self
            .tabs
            .iter()
            .enumerate()
            .find(|(i, t)| *i != active_idx && t.document.path.is_some())
            .and_then(|(_, t)| t.document.path.clone());
        let (Some(a), Some(b)) = (active_path, other_path) else {
            self.set_status("Open two saved files to compare with external diff tool");
            cx.notify();
            return;
        };
        match std::process::Command::new(program)
            .args(extra_args)
            .arg(&a)
            .arg(&b)
            .spawn()
        {
            Ok(_) => self.set_status(format!("Launched {tool}")),
            Err(e) => self.set_status(format!("Failed to launch {tool}: {e}")),
        }
        cx.notify();
    }

    fn is_safe_external_url(url: &str) -> bool {
        let trimmed = url.trim();
        let lower = trimmed.to_ascii_lowercase();
        let allowed_scheme = lower.starts_with("https://")
            || lower.starts_with("http://")
            || lower.starts_with("mailto:");
        if !allowed_scheme {
            return false;
        }
        if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return false;
        }
        true
    }

    fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let trimmed = url.trim();
        if !Self::is_safe_external_url(trimmed) {
            self.set_status("Blocked unsupported or unsafe link scheme");
            cx.notify();
            return;
        }
        let res = if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(trimmed).spawn()
        } else if cfg!(target_os = "windows") {
            std::process::Command::new("rundll32")
                .args(["url.dll,FileProtocolHandler", trimmed])
                .spawn()
        } else {
            std::process::Command::new("xdg-open").arg(trimmed).spawn()
        };
        if let Err(e) = res {
            self.set_status(format!("Failed to open link: {e}"));
            cx.notify();
        }
    }

    /// Phase 0 fix: properly handle Windows `explorer /select,"<path>"` with spaces/commas!
    fn reveal_in_file_manager(&mut self, path: &Path, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        let res = std::process::Command::new("open")
            .args(["-R"])
            .arg(path)
            .spawn();

        #[cfg(target_os = "windows")]
        let res = {
            use std::os::windows::process::CommandExt;
            let escaped = path.display().to_string().replace('"', "");
            std::process::Command::new("explorer")
                .raw_arg(format!("/select,\"{escaped}\""))
                .spawn()
        };

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let res = {
            let parent = path.parent().unwrap_or(path);
            std::process::Command::new("xdg-open").arg(parent).spawn()
        };

        if let Err(e) = res {
            self.set_status(format!("Failed to reveal file: {e}"));
            cx.notify();
        }
    }

    /// Binary-safe archive entry open: supports multi-format archives and in-memory images!
    fn open_archive_entry(&mut self, entry_name: &str, cx: &mut Context<Self>) {
        let Some(archive_path) = self.active_tab().and_then(|t| t.document.path.clone()) else {
            return;
        };
        match read_archive_entry_bytes(&archive_path, entry_name, 16 * 1024 * 1024) {
            Ok(bytes) => {
                let id = self.alloc_id();
                let entry_path = Path::new(entry_name);
                let analysis = analyze_file(Some(entry_path), &bytes);
                let mut doc = Document::from_parts(
                    id,
                    None,
                    bytes.clone(),
                    analysis.preview_text,
                    analysis.kind,
                    analysis.encoding,
                    analysis.line_ending,
                );
                if doc.kind == FileKind::Image || doc.kind == FileKind::Binary {
                    doc.in_memory_bytes = Some(bytes);
                }
                doc.title = entry_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(entry_name)
                    .to_string();
                doc.read_only = true;
                doc.view_mode = doc.kind.default_view_mode();
                self.tabs.push(TabState::new(doc));
                self.active_index = self.tabs.len() - 1;
                self.active_pane_is_secondary = false;
                self.reset_per_tab_viewer_state();
                self.set_status(format!("Opened {entry_name}"));
                cx.notify();
            }
            Err(e) => {
                self.set_status(format!("Failed to read {entry_name}: {e}"));
                cx.notify();
            }
        }
    }

    fn extract_archive_entry_dialog(&mut self, entry_name: &str, cx: &mut Context<Self>) {
        let Some(archive_path) = self.active_tab().and_then(|t| t.document.path.clone()) else {
            return;
        };
        let Some(dest_dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        match extract_archive_entry(&archive_path, entry_name, &dest_dir) {
            Ok(out_path) => self.set_status(format!("Extracted to {}", out_path.display())),
            Err(e) => self.set_status(format!("Extract failed: {e}")),
        }
        cx.notify();
    }

    fn extract_archive_all_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(archive_path) = self.active_tab().and_then(|t| t.document.path.clone()) else {
            return;
        };
        let Some(dest_dir) = rfd::FileDialog::new().pick_folder() else {
            return;
        };
        match extract_archive_all(&archive_path, &dest_dir) {
            Ok(res) => self.set_status(format!(
                "Extracted {} file(s) and {} folder(s) to {}",
                res.extracted_files,
                res.extracted_dirs,
                dest_dir.display()
            )),
            Err(e) => self.set_status(format!("Extract All failed: {e}")),
        }
        cx.notify();
    }

    pub fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            tab.document.view_mode = mode;
            self.persist_session();
            cx.notify();
        }
    }

    pub fn cycle_encoding(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = tab.document.encoding.next();
            tab.document.set_encoding(next);
            self.set_status(format!("Encoding set to {}", next.label()));
            cx.notify();
        }
    }

    pub fn reopen_with_next_encoding(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = tab.document.encoding.next();
            if tab.document.reopen_with_encoding(next) {
                tab.scroll_offset_lines = 0;
                self.set_status(format!("Reopened as {}", next.label()));
            } else {
                self.set_status(format!("Could not reopen as {}", next.label()));
            }
            cx.notify();
        }
    }

    pub fn cycle_file_kind(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = match tab.document.kind {
                FileKind::PlainText => FileKind::Markdown,
                FileKind::Markdown => FileKind::Json,
                FileKind::Json => FileKind::Csv,
                FileKind::Csv => FileKind::Tsv,
                FileKind::Tsv => FileKind::Yaml,
                FileKind::Yaml => FileKind::Toml,
                FileKind::Toml => FileKind::Xml,
                FileKind::Xml => FileKind::Log,
                FileKind::Log => FileKind::Diff,
                FileKind::Diff | FileKind::Code(_) => FileKind::PlainText,
                FileKind::Binary | FileKind::Image | FileKind::Archive | FileKind::Sqlite => {
                    return;
                }
            };
            let label = next.label();
            tab.document.kind = next;
            tab.document.bump_revision();
            self.set_status(format!("File mode: {label}"));
            cx.notify();
        }
    }

    pub fn cycle_line_ending(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = tab.document.line_ending.next();
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.convert_line_ending(next);
            self.set_status(format!("Line endings converted to {}", next.label()));
            self.save_active_recovery();
            cx.notify();
        }
    }

    pub fn set_theme_kind(&mut self, kind: ThemeKind, cx: &mut Context<Self>) {
        self.theme = Theme::for_kind(kind);
        self.settings.theme = kind.as_str().to_string();
        self.persist_settings();
        self.persist_session();
        self.set_status(format!("Switched to {} theme", kind.label()));
        cx.notify();
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = self.theme.kind.toggle();
        self.set_theme_kind(next, cx);
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.settings.sidebar_open = self.sidebar_open;
        self.persist_settings();
        if self.sidebar_open {
            self.refresh_sidebar_files_async(cx);
        }
        cx.notify();
    }

    pub fn toggle_quick_open(&mut self, cx: &mut Context<Self>) {
        self.quick_open_open = !self.quick_open_open;
        if self.quick_open_open {
            self.quick_open_query.clear();
            self.quick_open_cursor = 0;
            self.quick_open_selected = 0;
            self.close_other_modals("quick_open");
            self.refresh_sidebar_files_async(cx);
        }
        cx.notify();
    }

    pub fn toggle_word_wrap(&mut self, cx: &mut Context<Self>) {
        self.word_wrap = !self.word_wrap;
        self.settings.word_wrap = self.word_wrap;
        self.persist_settings();
        let state = if self.word_wrap { "on" } else { "off" };
        self.set_status(format!("Word wrap {state}"));
        cx.notify();
    }

    pub fn zoom_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.font_size = next;
        self.settings.font_size = next;
        self.persist_settings();
        self.set_status(format!("Font size {:.1}px", next));
        cx.notify();
    }

    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.font_size = DEFAULT_FONT_SIZE;
        self.settings.font_size = DEFAULT_FONT_SIZE;
        self.persist_settings();
        self.set_status(format!("Font size {:.1}px", DEFAULT_FONT_SIZE));
        cx.notify();
    }

    pub fn toggle_log_follow(&mut self, cx: &mut Context<Self>) {
        self.log_follow = !self.log_follow;
        if self.log_follow
            && let Some(tab) = self.active_tab()
        {
            let total_lines = tab.document.line_count();
            self.log_page = total_lines.div_ceil(500).saturating_sub(1);
        }
        let state = if self.log_follow { "on" } else { "off" };
        self.set_status(format!("Log follow {state}"));
        cx.notify();
    }

    pub fn toggle_find(&mut self, cx: &mut Context<Self>) {
        self.find_open = !self.find_open;
        if self.find_open {
            self.close_other_modals("find");
            self.active_input_is_replace = false;
            // Seed Find query from single-line editor selection if non-empty.
            if let Some(tab) = self.active_tab_mut()
                && let Some(((sl, sc), (el, ec))) = tab.document.selection_range()
                && sl == el
                && sc < ec
            {
                let s = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let e = Self::line_col_byte_offset(&tab.document.text, el, ec);
                if let Some(sel) = tab.document.text.get(s..e)
                    && !sel.is_empty()
                    && sel.len() <= 200
                {
                    tab.document.search_query = sel.to_string();
                    tab.document.search_match_index = 0;
                    self.find_query_cursor = sel.chars().count();
                }
            }
            self.sync_find_cursor();
        }
        cx.notify();
    }

    pub fn open_find_replace(&mut self, cx: &mut Context<Self>) {
        self.find_open = true;
        self.replace_open = true;
        self.active_input_is_replace = false;
        self.close_other_modals("find");
        self.sync_find_cursor();
        cx.notify();
    }

    pub fn open_find_in_files(&mut self, cx: &mut Context<Self>) {
        self.find_in_files_open = true;
        self.close_other_modals("fif");
        self.fif_focus = FindInFilesFocus::Query;
        let root = self
            .sidebar_root
            .clone()
            .or_else(|| {
                self.active_tab().and_then(|t| {
                    t.document
                        .path
                        .as_ref()
                        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                })
            })
            .or_else(|| std::env::current_dir().ok());
        self.find_in_files_root = root;
        self.find_in_files_cursor = self.find_in_files_query.chars().count();
        cx.notify();
    }

    fn split_globs(raw: &str) -> Vec<String> {
        raw.split([',', ';'])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Async Find in Files (or All Open Tabs) using `FolderSearchOptions` + `search_open_buffers`!
    fn run_find_in_files(&mut self, cx: &mut Context<Self>) {
        let query = self.find_in_files_query.trim().to_string();
        if query.is_empty() {
            self.find_in_files_results.clear();
            self.find_in_files_truncated = false;
            self.find_in_files_selected = 0;
            cx.notify();
            return;
        }
        let search = SearchOptions {
            case_sensitive: self.find_in_files_case,
            whole_word: self.search_whole_word,
            use_regex: self.search_use_regex,
        };

        if self.find_in_files_all_tabs {
            let owned_bufs: Vec<(PathBuf, String)> =
                self.tabs
                    .iter()
                    .filter(|t| !t.document.kind.is_binary())
                    .map(|t| {
                        let key =
                            t.document.path.clone().unwrap_or_else(|| {
                                PathBuf::from(format!("tab://{}", t.document.id))
                            });
                        (key, t.document.text.clone())
                    })
                    .collect();
            let refs: Vec<(PathBuf, &str)> = owned_bufs
                .iter()
                .map(|(p, s)| (p.clone(), s.as_str()))
                .collect();
            match search_open_buffers(&refs, &query, search, 5_000) {
                Ok((hits, trunc)) => {
                    let count = hits.len();
                    self.find_in_files_results = hits;
                    self.find_in_files_truncated = trunc;
                    self.find_in_files_selected = 0;
                    self.set_status(format!(
                        "Found {count}{} match(es) across open tabs",
                        if trunc { "+" } else { "" }
                    ));
                }
                Err(e) => self.set_status(format!("Search error: {e}")),
            }
            cx.notify();
            return;
        }

        let Some(dir) = self
            .find_in_files_root
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };

        let opts = FolderSearchOptions {
            search,
            include_globs: Self::split_globs(&self.find_in_files_include),
            exclude_globs: Self::split_globs(&self.find_in_files_exclude),
            respect_gitignore: self.find_in_files_gitignore,
            max_file_size: 4 * 1024 * 1024,
            max_hits: 2_000,
            relative_paths: true,
        };

        let cancel = Arc::new(AtomicBool::new(false));
        self.bg_cancel = Some(cancel.clone());
        self.bg_busy_label = Some("Searching folder…".to_string());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let res =
                cx.background_executor()
                    .spawn(async move {
                        search_in_folder_with_options(&dir, &query, &opts, Some(&cancel))
                    })
                    .await;
            let _ = this.update(cx, |app, cx| {
                app.bg_busy_label = None;
                app.bg_cancel = None;
                match res {
                    Ok((hits, trunc)) => {
                        let count = hits.len();
                        app.find_in_files_results = hits;
                        app.find_in_files_truncated = trunc;
                        app.find_in_files_selected = 0;
                        app.set_status(format!(
                            "Found {count}{} match(es) in files",
                            if trunc { "+" } else { "" }
                        ));
                    }
                    Err(e) => app.set_status(format!("Search error: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn replace_all_in_files(&mut self, cx: &mut Context<Self>) {
        let query = self.find_in_files_query.trim().to_string();
        if query.is_empty() || self.find_in_files_results.is_empty() {
            self.set_status("Run a search before Replace All in Files");
            cx.notify();
            return;
        }
        let replacement = self.find_in_files_replace.clone();
        let opts = SearchOptions {
            case_sensitive: self.find_in_files_case,
            whole_word: self.search_whole_word,
            use_regex: self.search_use_regex,
        };

        if self.find_in_files_all_tabs {
            let mut total_replaced = 0usize;
            let mut files_touched = 0usize;
            for tab in &mut self.tabs {
                if tab.document.read_only || tab.document.kind.is_binary() {
                    continue;
                }
                let (new_text, count) =
                    replace_matches(&tab.document.text, &query, &replacement, opts, true);
                if count > 0 {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(new_text);
                    total_replaced += count;
                    files_touched += 1;
                }
            }
            self.set_status(format!(
                "Replaced {total_replaced} match(es) across {files_touched} open tab(s)"
            ));
            self.run_find_in_files(cx);
            return;
        }

        let root = self.find_in_files_root.clone();
        let mut unique_paths: Vec<PathBuf> = Vec::new();
        for hit in &self.find_in_files_results {
            let abs = if hit.path.is_relative()
                && let Some(ref r) = root
            {
                r.join(&hit.path)
            } else {
                hit.path.clone()
            };
            if !unique_paths.contains(&abs) {
                unique_paths.push(abs);
            }
        }

        let mut total_replaced = 0usize;
        let mut files_touched = 0usize;
        for path in unique_paths {
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (new_text, count) = replace_matches(&text, &query, &replacement, opts, true);
            if count > 0 && std::fs::write(&path, new_text.as_bytes()).is_ok() {
                total_replaced += count;
                files_touched += 1;
                if let Some(idx) = self.tabs.iter().position(|t| {
                    t.document
                        .path
                        .as_deref()
                        .is_some_and(|p| Self::paths_match(p, &path))
                }) {
                    let _ = self.reload_tab_inner(idx);
                }
            }
        }
        self.set_status(format!(
            "Replaced {total_replaced} match(es) across {files_touched} file(s)"
        ));
        self.run_find_in_files(cx);
    }

    pub fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_query.clear();
            self.palette_cursor = 0;
            self.palette_selected = 0;
            self.close_other_modals("palette");
        }
        cx.notify();
    }

    pub fn toggle_goto_line(&mut self, cx: &mut Context<Self>) {
        self.goto_line_open = !self.goto_line_open;
        if self.goto_line_open {
            self.goto_line_query.clear();
            self.goto_line_cursor = 0;
            self.close_other_modals("goto_line");
        }
        cx.notify();
    }

    pub fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.editing_diff_tool = false;
        self.editing_font_family = false;
        if self.settings_open {
            self.close_other_modals("settings");
        }
        cx.notify();
    }

    fn execute_context_menu_action(
        &mut self,
        target: ContextMenuTarget,
        id: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        match target {
            ContextMenuTarget::Editor => match id {
                "cut" => self.cut_active_to_clipboard(cx),
                "copy" => self.copy_active_to_clipboard(cx),
                "paste" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.insert_text_at_cursor_kind(&text, EditKind::Other, cx);
                    }
                }
                "select_all" => self.select_all(cx),
                "duplicate" => self.duplicate_line_or_selection(cx),
                "comment" => self.toggle_line_comment(cx),
                "bookmark" => self.toggle_bookmark_current(cx),
                "devtools" => self.toggle_devtools_drawer(cx),
                "format" => self.format_active_document(cx),
                "diff_disk" => self.diff_vs_disk(cx),
                "diff_clip" => self.diff_with_clipboard(cx),
                "copy_path" => {
                    if let Some(path) = self.active_tab().and_then(|t| t.document.path.clone()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            path.display().to_string(),
                        ));
                        self.set_status("Copied file path");
                        cx.notify();
                    }
                }
                "reveal" => {
                    if let Some(path) = self.active_tab().and_then(|t| t.document.path.clone()) {
                        self.reveal_in_file_manager(&path, cx);
                    }
                }
                "diff" => self.compare_external_diff(cx),
                _ => cx.notify(),
            },
            ContextMenuTarget::Tab(idx) => match id {
                "pin" => self.toggle_pin_tab(idx, cx),
                "duplicate" => self.duplicate_tab(idx, cx),
                "move_window" => self.move_tab_to_new_window(idx, cx),
                "close" => self.request_close_tab(idx, cx),
                "close_others" => self.close_other_tabs(idx, cx),
                "close_right" => self.close_tabs_to_right(idx, cx),
                "copy_path" => {
                    if let Some(path) = self.tabs.get(idx).and_then(|t| t.document.path.clone()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            path.display().to_string(),
                        ));
                        self.set_status("Copied file path");
                        cx.notify();
                    }
                }
                "reveal" => {
                    if let Some(path) = self.tabs.get(idx).and_then(|t| t.document.path.clone()) {
                        self.reveal_in_file_manager(&path, cx);
                    }
                }
                _ => cx.notify(),
            },
        }
    }

    pub fn jump_to_line_col(
        &mut self,
        line_1based: usize,
        col_1based: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_count = lines.len().max(1);
            let target_line = line_1based
                .saturating_sub(1)
                .min(line_count.saturating_sub(1));
            let line_len = lines
                .get(target_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            let target_col = col_1based.saturating_sub(1).min(line_len);
            tab.document.cursor_line = target_line;
            tab.document.cursor_col = target_col;
            tab.document.clear_selection();
            tab.scroll_offset_lines = target_line.saturating_sub(5);
            if tab.document.view_mode == ViewMode::Preview {
                tab.document.view_mode = ViewMode::Raw;
            }
            cx.notify();
        }
    }

    /// Phase 0 fix: `Ctrl+G` accepts `line`, `line:col`, `0x...` hex offsets, AND `N%` percentages!
    fn commit_goto_line(&mut self, cx: &mut Context<Self>) {
        let query = self.goto_line_query.trim().to_string();
        self.goto_line_open = false;
        self.goto_line_query.clear();
        self.goto_line_cursor = 0;

        if query.is_empty() {
            cx.notify();
            return;
        }
        if query.starts_with("0x") || query.starts_with("0X") || query.ends_with('%') {
            let total_bytes = self
                .active_tab()
                .map(|t| t.document.byte_len_u64())
                .unwrap_or(0);
            if let Some(offset) = Self::parse_offset_or_percent(&query, total_bytes) {
                self.jump_to_byte_offset(offset, cx);
                return;
            }
        }
        if let Some((line_str, col_str)) = query.split_once(':')
            && let (Ok(line_num), Ok(col_num)) = (
                line_str.trim().parse::<usize>(),
                col_str.trim().parse::<usize>(),
            )
            && line_num >= 1
        {
            self.jump_to_line_col(line_num, col_num.max(1), cx);
            return;
        }
        if let Ok(line_num) = query.parse::<usize>()
            && line_num >= 1
        {
            self.jump_to_line_col(line_num, 1, cx);
            return;
        }
        self.set_status("Enter line (42), line:col (42:10), hex (0x1A00), or percent (50%)");
        cx.notify();
    }

    pub fn scroll_editor_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let line_count = tab.document.line_count().max(1);
            let max_scroll = line_count.saturating_sub(1) as isize;
            let next = (tab.scroll_offset_lines as isize + delta).clamp(0, max_scroll) as usize;
            if next != tab.scroll_offset_lines {
                tab.scroll_offset_lines = next;
                cx.notify();
            }
        }
    }

    pub fn scroll_editor_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let max_scroll = tab.document.line_count().saturating_sub(1);
            let target = line.min(max_scroll);
            if target != tab.scroll_offset_lines {
                tab.scroll_offset_lines = target;
                cx.notify();
            }
        }
    }

    fn record_palette_mru(&mut self, action: PaletteAction) {
        self.palette_mru.retain(|&a| a != action);
        self.palette_mru.insert(0, action);
        self.palette_mru.truncate(MAX_PALETTE_MRU);
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_cursor = 0;
        self.palette_selected = 0;
        self.record_palette_mru(action);

        match action {
            PaletteAction::Core(cmd) => self.execute_palette_command(cmd, cx),
            PaletteAction::DiffTwoTabs => self.diff_two_tabs(cx),
            PaletteAction::DiffWithClipboard => self.diff_with_clipboard(cx),
            PaletteAction::DiffVsDisk => self.diff_vs_disk(cx),
            PaletteAction::ToggleSemanticDiff => self.toggle_semantic_diff(cx),
            PaletteAction::ToggleBookmark => self.toggle_bookmark_current(cx),
            PaletteAction::NextBookmark => self.jump_bookmark(true, cx),
            PaletteAction::PrevBookmark => self.jump_bookmark(false, cx),
            PaletteAction::MarkAllMatches => self.mark_all_search_matches(cx),
            PaletteAction::CopyBookmarkedLines => self.copy_bookmarked_lines(cx),
            PaletteAction::DeleteBookmarkedLines => self.delete_bookmarked_lines(cx),
            PaletteAction::DeleteUnmarkedLines => self.delete_unmarked_lines(cx),
            PaletteAction::ClearBookmarks => self.clear_bookmarks(cx),
            PaletteAction::SortLinesDesc => self.sort_lines_desc(cx),
            PaletteAction::SortLinesNumeric => self.sort_lines_numeric(cx),
            PaletteAction::RemoveEmptyLines => self.remove_empty_lines_action(cx),
            PaletteAction::JoinLines => self.join_lines_action(cx),
            PaletteAction::ReverseLines => self.reverse_lines_action(cx),
            PaletteAction::EncodeBase64 => self.encode_base64_action(cx),
            PaletteAction::DecodeBase64 => self.decode_base64_action(cx),
            PaletteAction::UrlEncode => self.encode_url_action(cx),
            PaletteAction::UrlDecode => self.decode_url_action(cx),
            PaletteAction::ConvertToJson => self.convert_active_structured(FileKind::Json, cx),
            PaletteAction::ConvertToYaml => self.convert_active_structured(FileKind::Yaml, cx),
            PaletteAction::ConvertToToml => self.convert_active_structured(FileKind::Toml, cx),
            PaletteAction::ExportMarkdownHtml => self.export_active_markdown_html(cx),
            PaletteAction::ExportTableCsv => self.export_active_table_csv(cx),
            PaletteAction::ToggleDevToolsDrawer => self.toggle_devtools_drawer(cx),
            PaletteAction::ToggleTwoPaneSplit => self.toggle_two_pane_split(cx),
            PaletteAction::OpenFolder => self.open_folder_dialog(cx),
            PaletteAction::ReopenClosedTab => self.reopen_closed_tab(cx),
            PaletteAction::PinUnpinTab => {
                let idx = self.effective_active_index();
                self.toggle_pin_tab(idx, cx);
            }
            PaletteAction::DuplicateTab => {
                let idx = self.effective_active_index();
                self.duplicate_tab(idx, cx);
            }
            PaletteAction::MoveTabToNewWindow => {
                let idx = self.effective_active_index();
                self.move_tab_to_new_window(idx, cx);
            }
            PaletteAction::NewWindow => self.open_new_window(cx),
            PaletteAction::ToggleFold => {
                if let Some(line) = self.active_tab().map(|t| t.document.cursor_line) {
                    self.toggle_fold_at_line(line, cx);
                }
            }
            PaletteAction::FoldAll => self.fold_all(cx),
            PaletteAction::UnfoldAll => self.unfold_all(cx),
            PaletteAction::ToggleMacroRecord => self.toggle_macro_record(cx),
            PaletteAction::ReplayMacro => self.replay_macro(cx),
            PaletteAction::ReplayMacroToEof => self.replay_macro_to_eof(cx),
            PaletteAction::RunExternalTool => self.run_external_tool_action(cx),
            PaletteAction::ToggleWhitespace => {
                self.settings.show_whitespace = !self.settings.show_whitespace;
                self.persist_settings();
                self.set_status(if self.settings.show_whitespace {
                    "Show whitespace on"
                } else {
                    "Show whitespace off"
                });
                cx.notify();
            }
            PaletteAction::ToggleIndentGuides => {
                self.settings.show_indent_guides = !self.settings.show_indent_guides;
                self.persist_settings();
                self.set_status(if self.settings.show_indent_guides {
                    "Indent guides on"
                } else {
                    "Indent guides off"
                });
                cx.notify();
            }
            PaletteAction::CycleTheme => self.toggle_theme(cx),
            PaletteAction::CheckForUpdates => {
                self.set_status(format!(
                    "FilePad v{} (100% offline — visit github.com/lnreddy-labs/filepad/releases)",
                    env!("CARGO_PKG_VERSION")
                ));
                cx.notify();
            }
        }
    }

    pub fn execute_palette_command(&mut self, cmd: PaletteCommand, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_cursor = 0;
        self.palette_selected = 0;
        match cmd {
            PaletteCommand::NewTab => self.new_tab(cx),
            PaletteCommand::OpenFile => self.open_dialog(cx),
            PaletteCommand::QuickOpen => self.toggle_quick_open(cx),
            PaletteCommand::ToggleSidebar => self.toggle_sidebar(cx),
            PaletteCommand::StreamPrevChunk => self.stream_step(-1, cx),
            PaletteCommand::StreamNextChunk => self.stream_step(1, cx),
            PaletteCommand::SaveFile => self.save_active(false, cx),
            PaletteCommand::SaveAs => self.save_active(true, cx),
            PaletteCommand::CloseTab => {
                let idx = self.effective_active_index();
                self.request_close_tab(idx, cx);
            }
            PaletteCommand::ModeRaw => self.set_view_mode(ViewMode::Raw, cx),
            PaletteCommand::ModePreview => self.set_view_mode(ViewMode::Preview, cx),
            PaletteCommand::ModeSplit => self.set_view_mode(ViewMode::Split, cx),
            PaletteCommand::ModeHex => self.set_view_mode(ViewMode::Hex, cx),
            PaletteCommand::CycleEncoding => self.cycle_encoding(cx),
            PaletteCommand::ReopenWithEncoding => self.reopen_with_next_encoding(cx),
            PaletteCommand::CycleLineEnding => self.cycle_line_ending(cx),
            PaletteCommand::CycleFileKind => self.cycle_file_kind(cx),
            PaletteCommand::FormatDocument => self.format_active_json(false, cx),
            PaletteCommand::MinifyJson => self.format_active_json(true, cx),
            PaletteCommand::ToggleTheme => self.toggle_theme(cx),
            PaletteCommand::ToggleFind => self.toggle_find(cx),
            PaletteCommand::FindAndReplace => self.open_find_replace(cx),
            PaletteCommand::FindInFiles => self.open_find_in_files(cx),
            PaletteCommand::GoToLine => self.toggle_goto_line(cx),
            PaletteCommand::ToggleWordWrap => self.toggle_word_wrap(cx),
            PaletteCommand::ZoomIn => self.zoom_font(FONT_SIZE_STEP, cx),
            PaletteCommand::ZoomOut => self.zoom_font(-FONT_SIZE_STEP, cx),
            PaletteCommand::ResetZoom => self.reset_zoom(cx),
            PaletteCommand::Undo => self.undo_active(cx),
            PaletteCommand::Redo => self.redo_active(cx),
            PaletteCommand::Cut => self.cut_active_to_clipboard(cx),
            PaletteCommand::SelectAll => self.select_all(cx),
            PaletteCommand::DuplicateLine => self.duplicate_line_or_selection(cx),
            PaletteCommand::MoveLineUp => self.move_line(-1, cx),
            PaletteCommand::MoveLineDown => self.move_line(1, cx),
            PaletteCommand::ToggleComment => self.toggle_line_comment(cx),
            PaletteCommand::SelectNextOccurrence => self.select_next_occurrence(cx),
            PaletteCommand::SortLines => self.sort_lines(cx),
            PaletteCommand::DeduplicateLines => self.deduplicate_lines(cx),
            PaletteCommand::TrimWhitespace => self.trim_trailing_whitespace(cx),
            PaletteCommand::Uppercase => self.transform_uppercase(cx),
            PaletteCommand::Lowercase => self.transform_lowercase(cx),
            PaletteCommand::TitleCase => self.transform_title_case(cx),
            PaletteCommand::CompareExternalDiff => self.compare_external_diff(cx),
            PaletteCommand::OpenSettings => self.toggle_settings(cx),
            PaletteCommand::ReloadFromDisk => self.reload_active_from_disk(cx),
            PaletteCommand::CopyAsJson => self.copy_table_as_json(cx),
            PaletteCommand::CopyAsMarkdown => self.copy_table_as_markdown(cx),
            PaletteCommand::ToggleLogFollow => self.toggle_log_follow(cx),
            PaletteCommand::JumpToOffset => self.toggle_jump_offset(cx),
            PaletteCommand::ClearExtraCursors => self.clear_extra_cursors(cx),
            PaletteCommand::SelectAllOccurrences => self.select_all_occurrences(cx),
        }
    }

    // -----------------------------------------------------------------------
    // Search, Replace (Active Match + Preserve Case + Selection), Streaming & Hex Search
    // -----------------------------------------------------------------------

    fn byte_to_line_col(text: &str, byte_idx: usize) -> (usize, usize) {
        let clamped = byte_idx.min(text.len());
        let mut line = 1usize;
        let mut col = 1usize;
        let bytes = text.as_bytes();
        let mut i = 0usize;
        while i < clamped {
            match bytes[i] {
                b'\r' => {
                    if i + 1 < clamped && bytes[i + 1] == b'\n' {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    line += 1;
                    col = 1;
                }
                b'\n' => {
                    i += 1;
                    line += 1;
                    col = 1;
                }
                _ => {
                    let ch_len = text[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                    i += ch_len;
                    col += 1;
                }
            }
        }
        (line, col)
    }

    /// Compute or retrieve cached search matches for the active tab, honoring `search_in_selection`
    /// and returning `(matches, truncated, regex_error)`.
    fn active_search_matches_cached(&mut self) -> (Vec<SearchMatch>, bool, Option<String>) {
        let idx = self.effective_active_index();
        let Some(tab) = self.tabs.get(idx) else {
            return (Vec::new(), false, None);
        };
        let query = tab.document.search_query.clone();
        if query.is_empty() {
            return (Vec::new(), false, None);
        }
        let opts = SearchOptions {
            case_sensitive: tab.document.search_case_sensitive,
            whole_word: self.search_whole_word,
            use_regex: self.search_use_regex,
        };
        if self.search_in_selection
            && let Some(((sl, sc), (el, ec))) = tab.document.selection_range()
        {
            let s = Self::line_col_byte_offset(&tab.document.text, sl, sc);
            let e = Self::line_col_byte_offset(&tab.document.text, el, ec);
            return match find_in_selection(&tab.document.text, s, e, &query, opts) {
                Ok((hits, trunc)) => (hits, trunc, None),
                Err(err) => (Vec::new(), false, Some(err)),
            };
        }
        let cached = self
            .view_cache
            .get_or_load_search_matches(&tab.document, &query, opts)
            .clone();
        match cached {
            Ok((hits, trunc)) => (hits, trunc, None),
            Err(err) => (Vec::new(), false, Some(err)),
        }
    }

    fn jump_search_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        let (matches, _trunc, err) = self.active_search_matches_cached();
        if let Some(e) = err {
            self.set_status(format!("Regex error: {e}"));
            cx.notify();
            return;
        }

        let streaming_info = self.active_tab().and_then(|t| {
            if t.document.is_streaming {
                Some((
                    t.document.id,
                    t.document.path.clone()?,
                    t.document.search_query.clone(),
                    t.document.search_case_sensitive,
                    t.document.stream_offset,
                    t.document.stream_window_bytes as u64,
                    t.document.total_file_bytes,
                    t.document.dirty,
                    t.document.encoding,
                ))
            } else {
                None
            }
        });

        let mut need_stream_step = false;
        if let Some(tab) = self.active_tab_mut() {
            if matches.is_empty() {
                if tab.document.is_streaming && !tab.document.search_query.is_empty() {
                    need_stream_step = true;
                } else {
                    return;
                }
            } else if tab.document.is_streaming
                && ((delta >= 0 && tab.document.search_match_index + 1 >= matches.len())
                    || (delta < 0 && tab.document.search_match_index == 0))
            {
                need_stream_step = true;
            } else {
                let next = if delta >= 0 {
                    next_match_index(tab.document.search_match_index, matches.len())
                } else {
                    prev_match_index(tab.document.search_match_index, matches.len())
                };
                tab.document.search_match_index = next;
                let hit = &matches[next];
                let line = hit.line.saturating_sub(1);
                let col = hit.col.saturating_sub(1);
                tab.document.cursor_line = line;
                tab.document.cursor_col = col;
                tab.document.clear_selection();
                if line < tab.scroll_offset_lines {
                    tab.scroll_offset_lines = line;
                } else if line > tab.scroll_offset_lines + 30 {
                    tab.scroll_offset_lines = line.saturating_sub(10);
                }
                cx.notify();
                return;
            }
        }

        // Async forward & backward streaming search (uses `search_file_next_cancellable` / `search_file_prev`)
        if need_stream_step
            && let Some((
                doc_id,
                path,
                query,
                case_sensitive,
                stream_offset,
                window_bytes,
                total_bytes,
                is_dirty,
                encoding,
            )) = streaming_info
        {
            if is_dirty {
                self.set_status("Save or Reload to discard edits before switching windows");
                cx.notify();
                return;
            }
            let opts = SearchOptions {
                case_sensitive,
                whole_word,
                use_regex,
            };
            let forward = delta >= 0;
            let cancel = Arc::new(AtomicBool::new(false));
            self.bg_cancel = Some(cancel.clone());
            self.bg_busy_label = Some(if forward {
                "Searching forward in file…".to_string()
            } else {
                "Searching backward in file…".to_string()
            });
            cx.notify();

            cx.spawn(async move |this, cx| {
                let outcome = cx
                    .background_executor()
                    .spawn(async move {
                        let found = if forward {
                            let start = stream_offset.saturating_add(window_bytes);
                            search_file_next_cancellable(&path, &query, opts, start, Some(&cancel))
                                .ok()
                                .flatten()
                                .or_else(|| {
                                    search_file_next_cancellable(
                                        &path,
                                        &query,
                                        opts,
                                        0,
                                        Some(&cancel),
                                    )
                                    .ok()
                                    .flatten()
                                })
                        } else {
                            search_file_prev(&path, &query, opts, stream_offset, Some(&cancel))
                                .ok()
                                .flatten()
                                .or_else(|| {
                                    search_file_prev(
                                        &path,
                                        &query,
                                        opts,
                                        total_bytes,
                                        Some(&cancel),
                                    )
                                    .ok()
                                    .flatten()
                                })
                        };
                        match found {
                            Some(hit_offset) => {
                                let win_start = hit_offset.saturating_sub(256);
                                let win = read_text_window_aligned(
                                    &path,
                                    win_start,
                                    STREAM_TEXT_WINDOW_BYTES,
                                    encoding,
                                )
                                .ok();
                                (Some(hit_offset), win)
                            }
                            None => (None, None),
                        }
                    })
                    .await;

                let _ = this.update(cx, |app, cx| {
                    app.bg_busy_label = None;
                    app.bg_cancel = None;
                    match outcome {
                        (Some(hit_offset), Some(win)) => {
                            if let Some(tab) = app.tabs.iter_mut().find(|t| t.document.id == doc_id)
                            {
                                tab.document.set_text(win.text);
                                tab.document.stream_offset = win.offset;
                                tab.document.stream_window_bytes = win.raw_byte_len;
                                tab.document.total_file_bytes = win.total_file_bytes;
                                tab.document.dirty = false;
                                tab.document.saved_revision = tab.document.revision;
                                tab.document.undo_stack.clear();
                                tab.document.redo_stack.clear();
                                tab.document.search_match_index = 0;
                                tab.document.clear_selection();
                                tab.document.refresh_streaming_banner();
                            }
                            let (hits, _, _) = app.active_search_matches_cached();
                            if let Some(hit) = hits.first()
                                && let Some(tab) = app.active_tab_mut()
                            {
                                let line = hit.line.saturating_sub(1);
                                let col = hit.col.saturating_sub(1);
                                tab.document.cursor_line = line;
                                tab.document.cursor_col = col;
                                tab.scroll_offset_lines = line.saturating_sub(5);
                            }
                            app.set_status(format!("Found match at 0x{hit_offset:X}"));
                        }
                        _ => app.set_status("No more matches in file"),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Phase 0 fix: replaces ONLY the active `search_match_index` via `replace_match_at`
    /// (with `preserve_case` and `\n`/`\t` unescaping)!
    fn replace_one_match(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_text.clone();
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        let preserve_case = self.search_preserve_case;

        let (matches, _, err) = self.active_search_matches_cached();
        if let Some(e) = err {
            self.set_status(format!("Regex error: {e}"));
            cx.notify();
            return;
        }
        if matches.is_empty() {
            return;
        }

        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let active_idx = tab.document.search_match_index.min(matches.len() - 1);
            let m = &matches[active_idx];
            let opts = SearchOptions {
                case_sensitive: tab.document.search_case_sensitive,
                whole_word,
                use_regex,
            };
            if let Some((new_text, end_byte)) = replace_match_at(
                &tab.document.text,
                m.byte_start,
                m.byte_end,
                &replacement,
                &tab.document.search_query,
                opts,
                preserve_case,
            ) {
                tab.document.push_undo_kind(EditKind::Other);
                tab.document.set_text(new_text);
                let (l, c) = Self::byte_to_line_col(&tab.document.text, end_byte);
                tab.document.cursor_line = l.saturating_sub(1);
                tab.document.cursor_col = c.saturating_sub(1);
                tab.document.clear_selection();
                self.set_status("Replaced active match");
                self.save_active_recovery();
                cx.notify();
            }
        }
    }

    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_text.clone();
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        let preserve_case = self.search_preserve_case;
        let in_selection = self.search_in_selection;

        let (matches, _, err) = self.active_search_matches_cached();
        if let Some(e) = err {
            self.set_status(format!("Regex error: {e}"));
            cx.notify();
            return;
        }
        if matches.is_empty() {
            return;
        }

        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let opts = SearchOptions {
                case_sensitive: tab.document.search_case_sensitive,
                whole_word,
                use_regex,
            };
            let query = tab.document.search_query.clone();
            let count = matches.len();
            if preserve_case || in_selection {
                // Apply right-to-left using `replace_match_at` so selection & preserve_case work accurately.
                let mut text = tab.document.text.clone();
                let mut replaced = 0usize;
                for m in matches.iter().rev() {
                    if let Some((next_text, _)) = replace_match_at(
                        &text,
                        m.byte_start,
                        m.byte_end,
                        &replacement,
                        &query,
                        opts,
                        preserve_case,
                    ) {
                        text = next_text;
                        replaced += 1;
                    }
                }
                if replaced > 0 {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(text);
                    tab.document.clear_selection();
                    tab.document.search_match_index = 0;
                    self.set_status(format!("Replaced {replaced} match(es)"));
                    self.save_active_recovery();
                    cx.notify();
                }
            } else {
                let (new_text, actual_count) =
                    replace_matches(&tab.document.text, &query, &replacement, opts, true);
                if actual_count > 0 {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.set_text(new_text);
                    tab.document.clear_selection();
                    tab.document.search_match_index = 0;
                    self.set_status(format!("Replaced {} match(es)", actual_count.max(count)));
                    self.save_active_recovery();
                    cx.notify();
                }
            }
        }
    }

    fn run_hex_search(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let query = self.hex_search_query.trim().to_string();
        if query.is_empty() {
            self.hex_search_match_offset = None;
            self.hex_search_match_len = 0;
            cx.notify();
            return;
        }
        let approx_len = if query
            .split_whitespace()
            .all(|t| t == "??" || (t.len() == 2 && t.chars().all(|c| c.is_ascii_hexdigit())))
        {
            query.split_whitespace().count().max(1)
        } else {
            query.len().max(1)
        };

        let Some((doc_id, is_streaming, path_opt, in_mem, raw_bytes, text_bytes)) =
            self.active_tab().map(|t| {
                (
                    t.document.id,
                    t.document.is_streaming,
                    t.document.path.clone(),
                    t.document.in_memory_bytes.clone(),
                    t.document.raw_bytes.clone(),
                    t.document.text.as_bytes().to_vec(),
                )
            })
        else {
            return;
        };

        let start = if backwards {
            self.hex_selected_offset.saturating_sub(1)
        } else {
            self.hex_selected_offset.saturating_add(1)
        };

        if is_streaming && let Some(path) = path_opt {
            let cancel = Arc::new(AtomicBool::new(false));
            self.bg_cancel = Some(cancel.clone());
            self.bg_busy_label = Some("Searching binary file…".to_string());
            cx.notify();

            cx.spawn(async move |this, cx| {
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        search_hex_in_file(&path, &query, start as u64, backwards, Some(&cancel))
                            .ok()
                            .flatten()
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    app.bg_busy_label = None;
                    app.bg_cancel = None;
                    if let Some(off) = found {
                        let page_bytes = (DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE) as u64;
                        if let Some(tab) = app.tabs.iter_mut().find(|t| t.document.id == doc_id) {
                            tab.document.hex_page = (off / page_bytes) as usize;
                        }
                        app.hex_selected_offset = off as usize;
                        app.hex_search_match_offset = Some(off as usize);
                        app.hex_search_match_len = approx_len;
                        app.set_status(format!("Found hex match at 0x{off:X}"));
                    } else {
                        app.set_status("No hex/ASCII match found");
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let bytes: &[u8] = if let Some(ref mem) = in_mem {
            mem.as_slice()
        } else if !raw_bytes.is_empty() {
            raw_bytes.as_slice()
        } else {
            text_bytes.as_slice()
        };

        let found = find_hex_or_ascii_from(bytes, &query, start.min(bytes.len()), backwards)
            .or_else(|| {
                let wrap_start = if backwards { bytes.len() } else { 0 };
                find_hex_or_ascii_from(bytes, &query, wrap_start, backwards)
            });
        if let Some(off) = found {
            let page_bytes = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;
            if let Some(tab) = self.active_tab_mut() {
                tab.document.hex_page = off / page_bytes;
            }
            self.hex_selected_offset = off;
            self.hex_search_match_offset = Some(off);
            self.hex_search_match_len = approx_len;
            self.set_status(format!("Found match at 0x{off:X}"));
        } else {
            self.hex_search_match_offset = None;
            self.hex_search_match_len = 0;
            self.set_status("No hex/ASCII match found");
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Smart Single-Line Text Inputs (Phase 0 Ctrl+A / Cmd+A Select-All Fix!)
    // -----------------------------------------------------------------------

    fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(b, _)| b)
            .unwrap_or(s.len())
    }

    fn insert_into_input(buf: &mut String, cursor: &mut usize, text: &str) {
        let clean: String = text.chars().filter(|&c| c != '\n' && c != '\r').collect();
        if clean.is_empty() {
            return;
        }
        let byte = Self::char_to_byte_idx(buf, *cursor);
        buf.insert_str(byte, &clean);
        *cursor += clean.chars().count();
    }

    fn backspace_in_input(buf: &mut String, cursor: &mut usize) {
        if *cursor == 0 {
            return;
        }
        let end = Self::char_to_byte_idx(buf, *cursor);
        let start = Self::char_to_byte_idx(buf, *cursor - 1);
        if start < end {
            buf.drain(start..end);
            *cursor -= 1;
        }
    }

    fn delete_in_input(buf: &mut String, cursor: &mut usize) {
        let len = buf.chars().count();
        if *cursor >= len {
            return;
        }
        let start = Self::char_to_byte_idx(buf, *cursor);
        let end = Self::char_to_byte_idx(buf, *cursor + 1);
        if start < end {
            buf.drain(start..end);
        }
    }

    /// Phase 0 fix: `Ctrl+A` / `Cmd+A` arms `select_all` so subsequent typing, Paste,
    /// Backspace, or Delete replaces/clears the entire input buffer cleanly!
    fn handle_input_key(
        buf: &mut String,
        cursor: &mut usize,
        select_all: &mut bool,
        key: &str,
        key_char: Option<&str>,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let len = buf.chars().count();
        *cursor = (*cursor).min(len);
        if primary {
            match key {
                "c" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(buf.clone()));
                    return true;
                }
                "x" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(buf.clone()));
                    buf.clear();
                    *cursor = 0;
                    *select_all = false;
                    return true;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        if *select_all {
                            buf.clear();
                            *cursor = 0;
                            *select_all = false;
                        }
                        Self::insert_into_input(buf, cursor, &text);
                    }
                    return true;
                }
                "a" => {
                    *cursor = buf.chars().count();
                    *select_all = true;
                    return true;
                }
                "backspace" => {
                    buf.clear();
                    *cursor = 0;
                    *select_all = false;
                    return true;
                }
                _ => return false,
            }
        }
        match key {
            "left" => {
                *select_all = false;
                *cursor = cursor.saturating_sub(1);
                true
            }
            "right" => {
                *select_all = false;
                *cursor = (*cursor + 1).min(buf.chars().count());
                true
            }
            "home" => {
                *select_all = false;
                *cursor = 0;
                true
            }
            "end" => {
                *select_all = false;
                *cursor = buf.chars().count();
                true
            }
            "backspace" => {
                if *select_all {
                    buf.clear();
                    *cursor = 0;
                    *select_all = false;
                } else {
                    Self::backspace_in_input(buf, cursor);
                }
                true
            }
            "delete" => {
                if *select_all {
                    buf.clear();
                    *cursor = 0;
                    *select_all = false;
                } else {
                    Self::delete_in_input(buf, cursor);
                }
                true
            }
            _ => {
                if let Some(ch) = key_char {
                    if *select_all {
                        buf.clear();
                        *cursor = 0;
                        *select_all = false;
                    }
                    Self::insert_into_input(buf, cursor, ch);
                    true
                } else {
                    false
                }
            }
        }
    }

    fn handle_viewer_input_key(
        &mut self,
        target: ActiveViewerInput,
        key: &str,
        key_char: Option<&str>,
        primary: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if key == "escape" {
            self.active_viewer_input = None;
            self.input_select_all = false;
            cx.notify();
            return true;
        }
        if key == "enter" {
            match target {
                ActiveViewerInput::SqliteSqlQuery => {
                    self.run_sqlite_query(cx);
                    return true;
                }
                ActiveViewerInput::HexSearch => {
                    self.run_hex_search(shift, cx);
                    return true;
                }
                _ => {
                    self.active_viewer_input = None;
                    self.input_select_all = false;
                    cx.notify();
                    return true;
                }
            }
        }

        let handled = match target {
            ActiveViewerInput::SidebarFilter => Self::handle_input_key(
                &mut self.sidebar_filter,
                &mut self.sidebar_filter_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::JsonQuery => Self::handle_input_key(
                &mut self.json_query,
                &mut self.json_query_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::TableGlobalFilter => {
                let changed = Self::handle_input_key(
                    &mut self.table_query.global_filter,
                    &mut self.table_filter_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.table_page = 0;
                }
                changed
            }
            ActiveViewerInput::TableColFilter(col_idx) => {
                let mut val = self
                    .table_query
                    .column_filters
                    .iter()
                    .find(|(c, _)| *c == col_idx)
                    .map(|(_, s)| s.clone())
                    .unwrap_or_default();
                let changed = Self::handle_input_key(
                    &mut val,
                    &mut self.table_filter_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.table_query
                        .column_filters
                        .retain(|(c, _)| *c != col_idx);
                    if !val.is_empty() {
                        self.table_query.column_filters.push((col_idx, val));
                    }
                    self.table_page = 0;
                }
                changed
            }
            ActiveViewerInput::LogIncludeFilter => {
                let changed = Self::handle_input_key(
                    &mut self.log_filter_spec.include,
                    &mut self.log_filter_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.log_page = 0;
                }
                changed
            }
            ActiveViewerInput::LogExcludeFilter => {
                let changed = Self::handle_input_key(
                    &mut self.log_filter_spec.exclude,
                    &mut self.log_filter_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.log_page = 0;
                }
                changed
            }
            ActiveViewerInput::SqliteSqlQuery => Self::handle_input_key(
                &mut self.sqlite_sql_query,
                &mut self.sqlite_input_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::SqliteTableFilter => {
                let changed = Self::handle_input_key(
                    &mut self.sqlite_table_query.filter_text,
                    &mut self.sqlite_input_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.sqlite_page = 0;
                }
                changed
            }
            ActiveViewerInput::StructuredFilter => Self::handle_input_key(
                &mut self.structured_query,
                &mut self.structured_query_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::HexSearch => Self::handle_input_key(
                &mut self.hex_search_query,
                &mut self.hex_search_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::ArchiveFilter => Self::handle_input_key(
                &mut self.archive_query,
                &mut self.archive_query_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::SpreadsheetFilter => {
                let changed = Self::handle_input_key(
                    &mut self.sheet_filter,
                    &mut self.sheet_filter_cursor,
                    &mut self.input_select_all,
                    key,
                    key_char,
                    primary,
                    cx,
                );
                if changed {
                    self.sheet_page = 0;
                }
                changed
            }
            ActiveViewerInput::HarFilter => Self::handle_input_key(
                &mut self.har_filter,
                &mut self.har_filter_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
            ActiveViewerInput::DevToolsInput => Self::handle_input_key(
                &mut self.devtools_input,
                &mut self.devtools_input_cursor,
                &mut self.input_select_all,
                key,
                key_char,
                primary,
                cx,
            ),
        };
        if handled {
            cx.notify();
        }
        true
    }

    // -----------------------------------------------------------------------
    // Keyboard Dispatch (Cross-Platform macOS `Cmd`, Presets, Full Navigation)
    // -----------------------------------------------------------------------

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let primary = is_primary_mod(&ev.keystroke.modifiers);
        let shift = ev.keystroke.modifiers.shift;
        let alt = ev.keystroke.modifiers.alt;

        if key == "escape" && self.bg_cancel.is_some() {
            self.cancel_background_op(cx);
            return;
        }

        if self.context_menu.is_some() && key == "escape" {
            self.context_menu = None;
            cx.notify();
            return;
        }

        if self.pending_close_action.is_some() {
            if key == "escape" {
                self.pending_close_action = None;
                cx.notify();
            }
            return;
        }

        if self.settings_open {
            if self.editing_diff_tool {
                match key {
                    "escape" => {
                        self.editing_diff_tool = false;
                        self.input_select_all = false;
                        cx.notify();
                    }
                    "enter" => {
                        let trimmed = self.diff_tool_draft.trim().to_string();
                        self.settings.external_diff_tool = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        };
                        self.editing_diff_tool = false;
                        self.input_select_all = false;
                        self.persist_settings();
                        cx.notify();
                    }
                    _ => {
                        if Self::handle_input_key(
                            &mut self.diff_tool_draft,
                            &mut self.diff_tool_cursor,
                            &mut self.input_select_all,
                            key,
                            ev.keystroke.key_char.as_deref(),
                            primary,
                            cx,
                        ) {
                            cx.notify();
                        }
                    }
                }
                return;
            }
            if self.editing_font_family {
                match key {
                    "escape" => {
                        self.editing_font_family = false;
                        self.input_select_all = false;
                        cx.notify();
                    }
                    "enter" => {
                        let trimmed = self.font_family_draft.trim().to_string();
                        self.settings.font_family = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        };
                        self.editing_font_family = false;
                        self.input_select_all = false;
                        self.persist_settings();
                        cx.notify();
                    }
                    _ => {
                        if Self::handle_input_key(
                            &mut self.font_family_draft,
                            &mut self.font_family_cursor,
                            &mut self.input_select_all,
                            key,
                            ev.keystroke.key_char.as_deref(),
                            primary,
                            cx,
                        ) {
                            cx.notify();
                        }
                    }
                }
                return;
            }
            if key == "escape" {
                self.settings_open = false;
                cx.notify();
            }
            return;
        }

        if self.csv_editing_cell.is_some() {
            match key {
                "escape" => {
                    self.csv_editing_cell = None;
                    self.csv_edit_text.clear();
                    self.csv_edit_cursor = 0;
                    self.input_select_all = false;
                    cx.notify();
                }
                "enter" => {
                    self.commit_csv_cell_edit(cx);
                }
                _ => {
                    if Self::handle_input_key(
                        &mut self.csv_edit_text,
                        &mut self.csv_edit_cursor,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Alt shortcuts
        if alt && !primary {
            match key {
                "z" => {
                    self.toggle_word_wrap(cx);
                    return;
                }
                "up" => {
                    self.move_line(-1, cx);
                    return;
                }
                "down" => {
                    self.move_line(1, cx);
                    return;
                }
                _ => {}
            }
        }

        // Function keys (Bookmarks & Find Next/Prev)
        match key {
            "f3" => {
                self.jump_search_match(if shift { -1 } else { 1 }, cx);
                return;
            }
            "f2" if primary => {
                self.toggle_bookmark_current(cx);
                return;
            }
            "f2" => {
                self.jump_bookmark(!shift, cx);
                return;
            }
            _ => {}
        }

        // Global Primary (`Cmd` on macOS, `Ctrl` on Windows/Linux) shortcuts
        if primary {
            match key {
                "," => {
                    self.toggle_settings(cx);
                    return;
                }
                "n" if shift => {
                    self.open_new_window(cx);
                    return;
                }
                "n" => {
                    self.new_tab(cx);
                    return;
                }
                "o" => {
                    self.open_dialog(cx);
                    return;
                }
                "b" => {
                    self.toggle_sidebar(cx);
                    return;
                }
                "\\" => {
                    self.toggle_two_pane_split(cx);
                    return;
                }
                "j" if shift => {
                    self.toggle_devtools_drawer(cx);
                    return;
                }
                "r" if shift => {
                    self.toggle_macro_record(cx);
                    return;
                }
                "e" if shift => {
                    self.replay_macro(cx);
                    return;
                }
                "p" if shift => {
                    self.toggle_palette(cx);
                    return;
                }
                "p" => {
                    self.toggle_quick_open(cx);
                    return;
                }
                "s" => {
                    self.save_active(shift, cx);
                    return;
                }
                "w" => {
                    let idx = self.effective_active_index();
                    self.request_close_tab(idx, cx);
                    return;
                }
                "t" if shift => {
                    self.reopen_closed_tab(cx);
                    return;
                }
                "f" if shift => {
                    self.open_find_in_files(cx);
                    return;
                }
                "f" => {
                    self.toggle_find(cx);
                    return;
                }
                "h" => {
                    self.open_find_replace(cx);
                    return;
                }
                "g" => {
                    self.toggle_goto_line(cx);
                    return;
                }
                "tab" => {
                    self.cycle_tab(cx);
                    return;
                }
                "1" => {
                    self.set_view_mode(ViewMode::Raw, cx);
                    return;
                }
                "2" => {
                    self.set_view_mode(ViewMode::Preview, cx);
                    return;
                }
                "3" => {
                    self.set_view_mode(ViewMode::Split, cx);
                    return;
                }
                "4" => {
                    self.set_view_mode(ViewMode::Hex, cx);
                    return;
                }
                "=" | "+" => {
                    self.zoom_font(FONT_SIZE_STEP, cx);
                    return;
                }
                "-" => {
                    self.zoom_font(-FONT_SIZE_STEP, cx);
                    return;
                }
                "0" => {
                    self.reset_zoom(cx);
                    return;
                }
                "[" if shift => {
                    if let Some(line) = self.active_tab().map(|t| t.document.cursor_line) {
                        self.toggle_fold_at_line(line, cx);
                    }
                    return;
                }
                _ => {}
            }
        }

        // Input-scoped handling: Quick Open (`:line` jump + open tabs!)
        if self.quick_open_open {
            let candidates = self.quick_open_candidates();
            let filtered = filter_quick_open_entries(
                &self.tabs,
                &candidates,
                self.sidebar_root.as_deref(),
                &self.quick_open_query,
            );
            let (_, target_line) = parse_quick_open_query(&self.quick_open_query);
            match key {
                "escape" => {
                    self.quick_open_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "up" => {
                    if !filtered.is_empty() {
                        self.quick_open_selected = if self.quick_open_selected == 0 {
                            filtered.len() - 1
                        } else {
                            self.quick_open_selected - 1
                        };
                    }
                    cx.notify();
                }
                "down" => {
                    if !filtered.is_empty() {
                        self.quick_open_selected = (self.quick_open_selected + 1) % filtered.len();
                    }
                    cx.notify();
                }
                "enter" => {
                    if let Some(entry) = filtered
                        .get(self.quick_open_selected)
                        .or_else(|| filtered.first())
                        .cloned()
                    {
                        self.quick_open_open = false;
                        self.input_select_all = false;
                        match entry {
                            QuickOpenEntry::OpenTab { tab_index, .. } => {
                                self.select_tab(tab_index, cx);
                            }
                            QuickOpenEntry::File(path) => {
                                self.open_path_inner(&path, true);
                                self.sync_file_watcher();
                            }
                        }
                        if let Some(line) = target_line {
                            self.jump_to_line_col(line, 1, cx);
                        } else {
                            cx.notify();
                        }
                    } else if let Some(line) = target_line {
                        self.quick_open_open = false;
                        self.jump_to_line_col(line, 1, cx);
                    }
                }
                _ => {
                    let prev = self.quick_open_query.clone();
                    if Self::handle_input_key(
                        &mut self.quick_open_query,
                        &mut self.quick_open_cursor,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        if self.quick_open_query != prev {
                            self.quick_open_selected = 0;
                        }
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Command Palette (all 95+ `PaletteAction`s + MRU!)
        if self.palette_open {
            let items = filter_actions(&self.palette_query, &self.palette_mru);
            match key {
                "escape" => {
                    self.palette_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "up" => {
                    if !items.is_empty() {
                        self.palette_selected = if self.palette_selected == 0 {
                            items.len() - 1
                        } else {
                            self.palette_selected - 1
                        };
                    }
                    cx.notify();
                }
                "down" => {
                    if !items.is_empty() {
                        self.palette_selected = (self.palette_selected + 1) % items.len();
                    }
                    cx.notify();
                }
                "enter" => {
                    if let Some(&act) = items.get(self.palette_selected).or_else(|| items.first()) {
                        self.input_select_all = false;
                        self.execute_palette_action(act, cx);
                    }
                }
                _ => {
                    let prev_query = self.palette_query.clone();
                    if Self::handle_input_key(
                        &mut self.palette_query,
                        &mut self.palette_cursor,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        if self.palette_query != prev_query {
                            self.palette_selected = 0;
                        }
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Find/Replace in Files (Up/Down/Enter nav + Tab between inputs!)
        if self.find_in_files_open {
            match key {
                "escape" => {
                    self.find_in_files_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "tab" => {
                    self.input_select_all = false;
                    self.fif_focus = match self.fif_focus {
                        FindInFilesFocus::Query => FindInFilesFocus::Replace,
                        FindInFilesFocus::Replace => FindInFilesFocus::IncludeGlob,
                        FindInFilesFocus::IncludeGlob => FindInFilesFocus::ExcludeGlob,
                        FindInFilesFocus::ExcludeGlob => FindInFilesFocus::Query,
                    };
                    cx.notify();
                }
                "up" => {
                    if !self.find_in_files_results.is_empty() {
                        self.find_in_files_selected = if self.find_in_files_selected == 0 {
                            self.find_in_files_results.len() - 1
                        } else {
                            self.find_in_files_selected - 1
                        };
                        cx.notify();
                    }
                }
                "down" => {
                    if !self.find_in_files_results.is_empty() {
                        self.find_in_files_selected =
                            (self.find_in_files_selected + 1) % self.find_in_files_results.len();
                        cx.notify();
                    }
                }
                "enter" => {
                    if shift && !self.find_in_files_results.is_empty() {
                        let idx = self
                            .find_in_files_selected
                            .min(self.find_in_files_results.len() - 1);
                        let hit = self.find_in_files_results[idx].clone();
                        self.open_fif_hit(&hit, cx);
                    } else {
                        self.run_find_in_files(cx);
                    }
                }
                _ => {
                    let (buf, cur) = match self.fif_focus {
                        FindInFilesFocus::Query => (
                            &mut self.find_in_files_query,
                            &mut self.find_in_files_cursor,
                        ),
                        FindInFilesFocus::Replace => (
                            &mut self.find_in_files_replace,
                            &mut self.find_in_files_replace_cursor,
                        ),
                        FindInFilesFocus::IncludeGlob => (
                            &mut self.find_in_files_include,
                            &mut self.find_in_files_include_cursor,
                        ),
                        FindInFilesFocus::ExcludeGlob => (
                            &mut self.find_in_files_exclude,
                            &mut self.find_in_files_exclude_cursor,
                        ),
                    };
                    if Self::handle_input_key(
                        buf,
                        cur,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Go to Line / Offset / %
        if self.goto_line_open {
            match key {
                "escape" => {
                    self.goto_line_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "enter" => {
                    self.input_select_all = false;
                    self.commit_goto_line(cx);
                }
                _ => {
                    if Self::handle_input_key(
                        &mut self.goto_line_query,
                        &mut self.goto_line_cursor,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Jump to Offset / %
        if self.jump_offset_open {
            match key {
                "escape" => {
                    self.jump_offset_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "enter" => {
                    self.input_select_all = false;
                    self.commit_jump_offset(cx);
                }
                _ => {
                    if Self::handle_input_key(
                        &mut self.jump_offset_query,
                        &mut self.jump_offset_cursor,
                        &mut self.input_select_all,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        primary,
                        cx,
                    ) {
                        cx.notify();
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Find & Replace bar
        if self.find_open {
            match key {
                "escape" => {
                    self.find_open = false;
                    self.input_select_all = false;
                    cx.notify();
                }
                "tab" => {
                    self.input_select_all = false;
                    if self.replace_open {
                        self.active_input_is_replace = !self.active_input_is_replace;
                    } else {
                        self.replace_open = true;
                        self.active_input_is_replace = true;
                    }
                    cx.notify();
                }
                "enter" => {
                    if self.active_input_is_replace && self.replace_open {
                        self.replace_one_match(cx);
                    } else {
                        self.jump_search_match(if shift { -1 } else { 1 }, cx);
                    }
                }
                _ => {
                    if self.active_input_is_replace && self.replace_open {
                        if Self::handle_input_key(
                            &mut self.replace_text,
                            &mut self.replace_cursor,
                            &mut self.input_select_all,
                            key,
                            ev.keystroke.key_char.as_deref(),
                            primary,
                            cx,
                        ) {
                            cx.notify();
                        }
                    } else {
                        let idx = self.effective_active_index();
                        if let Some(tab) = self.tabs.get_mut(idx) {
                            let prev = tab.document.search_query.clone();
                            let handled = Self::handle_input_key(
                                &mut tab.document.search_query,
                                &mut self.find_query_cursor,
                                &mut self.input_select_all,
                                key,
                                ev.keystroke.key_char.as_deref(),
                                primary,
                                cx,
                            );
                            if handled {
                                if tab.document.search_query != prev {
                                    tab.document.search_match_index = 0;
                                }
                                cx.notify();
                            }
                        }
                    }
                }
            }
            return;
        }

        // Input-scoped handling: Viewer/Sidebar/DevTools inline text inputs
        if let Some(target) = self.active_viewer_input
            && self.handle_viewer_input_key(
                target,
                key,
                ev.keystroke.key_char.as_deref(),
                primary,
                shift,
                cx,
            )
        {
            return;
        }

        if key == "escape"
            && self
                .active_tab()
                .is_some_and(|t| t.document.has_multi_cursor())
        {
            self.clear_extra_cursors(cx);
            return;
        }

        // Document-scoped Primary shortcuts (with keybinding preset support!)
        let is_npp = self
            .settings
            .keybinding_preset
            .eq_ignore_ascii_case("notepadpp");
        if primary {
            match key {
                "k" if shift => {
                    self.delete_current_line(cx);
                    return;
                }
                "d" if shift => {
                    self.duplicate_line_or_selection(cx);
                    return;
                }
                "d" => {
                    if is_npp {
                        self.duplicate_line_or_selection(cx);
                    } else {
                        self.select_next_occurrence(cx);
                    }
                    return;
                }
                "l" if shift => {
                    self.select_all_occurrences(cx);
                    return;
                }
                "/" => {
                    self.toggle_line_comment(cx);
                    return;
                }
                "z" if shift => {
                    self.redo_active(cx);
                    return;
                }
                "z" => {
                    self.undo_active(cx);
                    return;
                }
                "y" => {
                    self.redo_active(cx);
                    return;
                }
                "a" => {
                    if self.macro_recorder.is_recording() {
                        self.macro_recorder.record(MacroOp::SelectAll);
                    }
                    self.select_all(cx);
                    return;
                }
                "left" => {
                    self.move_word(-1, shift, cx);
                    return;
                }
                "right" => {
                    self.move_word(1, shift, cx);
                    return;
                }
                "home" => {
                    self.move_doc_boundary(false, shift, cx);
                    return;
                }
                "end" => {
                    self.move_doc_boundary(true, shift, cx);
                    return;
                }
                "backspace" => {
                    self.delete_word(-1, cx);
                    return;
                }
                "delete" => {
                    self.delete_word(1, cx);
                    return;
                }
                "c" => {
                    self.copy_active_to_clipboard(cx);
                    return;
                }
                "x" => {
                    self.cut_active_to_clipboard(cx);
                    return;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.insert_text_at_cursor_kind(&text, EditKind::Other, cx);
                    }
                    return;
                }
                _ => {}
            }
        }

        if self.active_tab().is_none() {
            return;
        }

        match key {
            "up" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::MoveUp);
                }
                self.move_cursor(-1, 0, shift, cx);
            }
            "down" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::MoveDown);
                }
                self.move_cursor(1, 0, shift, cx);
            }
            "left" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::MoveLeft);
                }
                self.move_cursor(0, -1, shift, cx);
            }
            "right" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::MoveRight);
                }
                self.move_cursor(0, 1, shift, cx);
            }
            "pageup" => self.move_cursor(-20, 0, shift, cx),
            "pagedown" => self.move_cursor(20, 0, shift, cx),
            "home" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::Home);
                }
                self.move_home(shift, cx);
            }
            "end" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::End);
                }
                self.move_end(shift, cx);
            }
            "backspace" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::Backspace);
                }
                self.backspace_at_cursor(cx);
            }
            "delete" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::Delete);
                }
                self.delete_at_cursor(cx);
            }
            "enter" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(MacroOp::Enter);
                }
                self.insert_newline_auto_indent(cx);
            }
            "tab" => {
                if self.macro_recorder.is_recording() {
                    self.macro_recorder.record(if shift {
                        MacroOp::ShiftTab
                    } else {
                        MacroOp::Tab
                    });
                }
                self.indent_or_insert_tab(shift, cx);
            }
            _ => {
                if !primary && let Some(ch) = &ev.keystroke.key_char {
                    if self.macro_recorder.is_recording() {
                        self.macro_recorder.record(MacroOp::InsertText(ch.clone()));
                    }
                    let kind = if ch.chars().count() == 1 {
                        EditKind::InsertChar
                    } else {
                        EditKind::Other
                    };
                    self.insert_text_at_cursor_kind(ch, kind, cx);
                }
            }
        }
    }

    fn open_fif_hit(&mut self, hit: &FolderSearchHit, cx: &mut Context<Self>) {
        self.find_in_files_open = false;
        let path_str = hit.path.to_string_lossy();
        if let Some(id_str) = path_str.strip_prefix("tab://")
            && let Ok(doc_id) = id_str.parse::<u64>()
            && let Some(tab_idx) = self.tabs.iter().position(|t| t.document.id == doc_id)
        {
            self.select_tab(tab_idx, cx);
            self.jump_to_line_col(hit.line, hit.col, cx);
            return;
        }
        let target = if hit.path.is_relative()
            && let Some(ref root) = self.find_in_files_root
        {
            root.join(&hit.path)
        } else {
            hit.path.clone()
        };
        self.open_path_inner(&target, true);
        self.sync_file_watcher();
        self.jump_to_line_col(hit.line, hit.col, cx);
    }

    fn insert_newline_auto_indent(&mut self, cx: &mut Context<Self>) {
        let insert = if let Some(tab) = self.active_tab() {
            let eol = tab.document.line_ending.as_str();
            let lines = split_lines_cr_aware(&tab.document.text);
            let current_line = lines.get(tab.document.cursor_line).copied().unwrap_or("");
            let indent: String = current_line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            format!("{eol}{indent}")
        } else {
            "\n".to_string()
        };
        self.insert_text_at_cursor_kind(&insert, EditKind::Other, cx);
    }

    /// Supports `Shift+Tab` outdent AND multi-line block indent/outdent!
    fn indent_or_insert_tab(&mut self, outdent: bool, cx: &mut Context<Self>) {
        let tab_size = self.settings.tab_size.max(1);
        let tab_str = if self.settings.use_spaces {
            " ".repeat(tab_size)
        } else {
            "\t".to_string()
        };

        let multi_line_sel = self.active_tab().and_then(|t| {
            let ((sl, _), (el, _)) = t.document.selection_range()?;
            if el > sl || outdent {
                Some((sl, el))
            } else {
                None
            }
        });

        if !outdent && multi_line_sel.is_none() {
            self.insert_text_at_cursor_kind(&tab_str, EditKind::Other, cx);
            return;
        }

        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let eol = tab.document.line_ending.as_str().to_string();
            let mut lines: Vec<String> = split_lines_cr_aware(&tab.document.text)
                .into_iter()
                .map(|s| s.to_string())
                .collect();
            let (sl, el) =
                multi_line_sel.unwrap_or((tab.document.cursor_line, tab.document.cursor_line));
            let sl = sl.min(lines.len().saturating_sub(1));
            let el = el.min(lines.len().saturating_sub(1));

            for line in &mut lines[sl..=el] {
                if outdent {
                    if let Some(stripped) = line.strip_prefix('\t') {
                        *line = stripped.to_string();
                    } else {
                        let spaces = line.chars().take_while(|&c| c == ' ').count().min(tab_size);
                        if spaces > 0 {
                            line.drain(..spaces);
                        }
                    }
                } else {
                    line.insert_str(0, &tab_str);
                }
            }
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.set_text(lines.join(&eol));
            let line_len = split_lines_cr_aware(&tab.document.text)
                .get(tab.document.cursor_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            tab.document.cursor_col = tab.document.cursor_col.min(line_len);
            self.save_active_recovery();
            cx.notify();
        }
    }

    fn move_home(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        if let Some(tab) = self.active_tab_mut() {
            if shift {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_text = lines.get(tab.document.cursor_line).copied().unwrap_or("");
            tab.document.cursor_col = smart_home_col(line_text, tab.document.cursor_col);
            for (l, c) in &mut tab.document.extra_cursors {
                let lt = lines.get(*l).copied().unwrap_or("");
                *c = smart_home_col(lt, *c);
            }
            cx.notify();
        }
    }

    fn move_end(&mut self, shift: bool, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        if let Some(tab) = self.active_tab_mut() {
            if shift {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            let lines = split_lines_cr_aware(&tab.document.text);
            tab.document.cursor_col = lines
                .get(tab.document.cursor_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            for (l, c) in &mut tab.document.extra_cursors {
                *c = lines.get(*l).map(|s| s.chars().count()).unwrap_or(0);
            }
            cx.notify();
        }
    }

    fn move_doc_boundary(&mut self, to_end: bool, shift: bool, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        if let Some(tab) = self.active_tab_mut() {
            if shift {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            tab.document.clear_extra_cursors();
            if to_end {
                let lines = split_lines_cr_aware(&tab.document.text);
                let last_line = lines.len().saturating_sub(1);
                let last_col = lines.last().map(|l| l.chars().count()).unwrap_or(0);
                tab.document.cursor_line = last_line;
                tab.document.cursor_col = last_col;
                tab.scroll_offset_lines = last_line.saturating_sub(25);
            } else {
                tab.document.cursor_line = 0;
                tab.document.cursor_col = 0;
                tab.scroll_offset_lines = 0;
            }
            cx.notify();
        }
    }

    fn delete_word(&mut self, dir: isize, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                self.save_active_recovery();
                cx.notify();
                return;
            }
            let cur_pos = Self::line_col_byte_offset(
                &tab.document.text,
                tab.document.cursor_line,
                tab.document.cursor_col,
            );
            let (tl, tc) = if dir < 0 {
                word_left_multiline(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                )
            } else {
                word_right_multiline(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                )
            };
            let target_pos = Self::line_col_byte_offset(&tab.document.text, tl, tc);
            let (s, e) = if cur_pos <= target_pos {
                (cur_pos, target_pos)
            } else {
                (target_pos, cur_pos)
            };
            if s < e {
                tab.document.push_undo_kind(EditKind::Other);
                tab.document.delete_range(s, e);
                if dir < 0 {
                    tab.document.cursor_line = tl;
                    tab.document.cursor_col = tc;
                }
                self.save_active_recovery();
                cx.notify();
            }
        }
    }

    fn line_col_byte_offset(text: &str, target_line: usize, target_col: usize) -> usize {
        let bytes = text.as_bytes();
        let mut line = 0usize;
        let mut i = 0usize;
        let mut line_start = 0usize;

        while i < bytes.len() {
            if line == target_line {
                break;
            }
            match bytes[i] {
                b'\r' => {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                        i += 2;
                    } else {
                        i += 1;
                    }
                    line += 1;
                    line_start = i;
                }
                b'\n' => {
                    i += 1;
                    line += 1;
                    line_start = i;
                }
                _ => i += 1,
            }
        }

        if line != target_line {
            return text.len();
        }

        let mut line_end = line_start;
        while line_end < bytes.len() && bytes[line_end] != b'\n' && bytes[line_end] != b'\r' {
            line_end += 1;
        }
        let line_slice = &text[line_start..line_end];
        let col_byte = line_slice
            .char_indices()
            .nth(target_col)
            .map(|(b, _)| b)
            .unwrap_or(line_slice.len());
        (line_start + col_byte).min(text.len())
    }

    fn delete_active_selection_if_any(doc: &mut Document) -> bool {
        let Some(((sl, sc), (el, ec))) = doc.selection_range() else {
            return false;
        };
        let start = Self::line_col_byte_offset(&doc.text, sl, sc);
        let end = Self::line_col_byte_offset(&doc.text, el, ec);
        doc.delete_range(start, end);
        doc.cursor_line = sl;
        doc.cursor_col = sc;
        doc.clear_selection();
        true
    }

    fn collect_multi_edit_ranges(doc: &Document) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        if let Some(((sl, sc), (el, ec))) = doc.selection_range() {
            ranges.push((
                Self::line_col_byte_offset(&doc.text, sl, sc),
                Self::line_col_byte_offset(&doc.text, el, ec),
            ));
        } else {
            let p = Self::line_col_byte_offset(&doc.text, doc.cursor_line, doc.cursor_col);
            ranges.push((p, p));
        }
        for &((sl, sc), (el, ec)) in &doc.extra_selections {
            let s = Self::line_col_byte_offset(&doc.text, sl, sc);
            let e = Self::line_col_byte_offset(&doc.text, el, ec);
            if !ranges.contains(&(s, e)) {
                ranges.push((s, e));
            }
        }
        for &(l, c) in &doc.extra_cursors {
            let p = Self::line_col_byte_offset(&doc.text, l, c);
            let covered = ranges.iter().any(|&(s, e)| s <= p && p <= e);
            if !covered {
                ranges.push((p, p));
            }
        }
        ranges.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        ranges
    }

    fn apply_multi_cursor_replace(doc: &mut Document, ranges: &[(usize, usize)], insert: &str) {
        let mut new_positions: Vec<usize> = Vec::with_capacity(ranges.len());
        for &(s, e) in ranges {
            let s = s.min(doc.text.len());
            let e = e.min(doc.text.len());
            if s < e {
                doc.delete_range(s, e);
            }
            if !insert.is_empty() {
                doc.insert_str_at(s, insert);
            }
        }
        let mut ascending: Vec<(usize, usize)> = ranges
            .iter()
            .map(|&(s, e)| (s, e.saturating_sub(s)))
            .collect();
        ascending.reverse();
        let mut running_delta: isize = 0;
        for (orig_start, removed_len) in ascending {
            let new_byte =
                (orig_start as isize + running_delta + insert.len() as isize).max(0) as usize;
            new_positions.push(new_byte.min(doc.text.len()));
            running_delta += insert.len() as isize - removed_len as isize;
        }

        let mut line_cols: Vec<(usize, usize)> = new_positions
            .into_iter()
            .map(|b| {
                let (l, c) = Self::byte_to_line_col(&doc.text, b);
                (l.saturating_sub(1), c.saturating_sub(1))
            })
            .collect();
        line_cols.dedup();
        doc.clear_selection();
        doc.clear_extra_cursors();
        if let Some((first_l, first_c)) = line_cols.first().copied() {
            doc.cursor_line = first_l;
            doc.cursor_col = first_c;
            for (el, ec) in line_cols.into_iter().skip(1) {
                if (el, ec) != (first_l, first_c) {
                    doc.extra_cursors.push((el, ec));
                }
            }
        }
    }

    fn insert_text_at_cursor_kind(&mut self, insert: &str, kind: EditKind, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            if tab.document.has_multi_cursor() {
                let ranges = Self::collect_multi_edit_ranges(&tab.document);
                tab.document.push_undo_kind(EditKind::Other);
                Self::apply_multi_cursor_replace(&mut tab.document, &ranges, insert);
                self.save_active_recovery();
                cx.notify();
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                let pos = Self::line_col_byte_offset(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                );
                tab.document.insert_str_at(pos, insert);
            } else {
                let pos = Self::line_col_byte_offset(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                );
                tab.document.record_insert(pos, insert, kind);
                tab.document.insert_str_at(pos, insert);
            }
            let normalized_added = if insert.contains("\r\n") {
                insert.matches("\r\n").count()
            } else {
                insert.chars().filter(|&c| c == '\n' || c == '\r').count()
            };
            if normalized_added > 0 {
                tab.document.cursor_line += normalized_added;
                tab.document.cursor_col = if insert == "\r" {
                    0
                } else {
                    insert
                        .rsplit(['\n', '\r'])
                        .next()
                        .map(|s| s.chars().count())
                        .unwrap_or(0)
                };
            } else {
                tab.document.cursor_col += insert.chars().count();
            }
            self.save_active_recovery();
            cx.notify();
        }
    }

    fn backspace_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_multi_cursor() {
                let raw = Self::collect_multi_edit_ranges(&tab.document);
                let expanded: Vec<(usize, usize)> = raw
                    .into_iter()
                    .map(|(s, e)| {
                        if s < e {
                            (s, e)
                        } else if s == 0 {
                            (0, 0)
                        } else if s >= 2
                            && tab.document.text.as_bytes()[s - 2] == b'\r'
                            && tab.document.text.as_bytes()[s - 1] == b'\n'
                        {
                            (s - 2, s)
                        } else {
                            let prev = tab.document.text[..s]
                                .char_indices()
                                .last()
                                .map(|(i, _)| i)
                                .unwrap_or(0);
                            (prev, s)
                        }
                    })
                    .collect();
                tab.document.push_undo_kind(EditKind::Other);
                Self::apply_multi_cursor_replace(&mut tab.document, &expanded, "");
                self.save_active_recovery();
                cx.notify();
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                self.save_active_recovery();
                cx.notify();
                return;
            }
            let pos = Self::line_col_byte_offset(
                &tab.document.text,
                tab.document.cursor_line,
                tab.document.cursor_col,
            );
            if pos == 0 {
                return;
            }
            let prev = if pos >= 2
                && tab.document.text.as_bytes()[pos - 2] == b'\r'
                && tab.document.text.as_bytes()[pos - 1] == b'\n'
            {
                pos - 2
            } else {
                tab.document.text[..pos]
                    .char_indices()
                    .last()
                    .map(|(i, _)| i)
                    .unwrap_or(0)
            };
            let removed_preview = tab.document.text[prev..pos].to_string();
            let removing_newline = removed_preview.contains('\n') || removed_preview.contains('\r');
            tab.document.record_delete(
                prev,
                &removed_preview,
                if removing_newline {
                    EditKind::Other
                } else {
                    EditKind::DeleteChar
                },
            );
            let removed = tab.document.delete_range(prev, pos);
            if removed.contains('\n') || removed.contains('\r') {
                tab.document.cursor_line = tab.document.cursor_line.saturating_sub(1);
                let lines = split_lines_cr_aware(&tab.document.text);
                tab.document.cursor_col = lines
                    .get(tab.document.cursor_line)
                    .map(|l| l.chars().count())
                    .unwrap_or(0);
            } else {
                tab.document.cursor_col = tab.document.cursor_col.saturating_sub(1);
            }
            self.save_active_recovery();
            cx.notify();
        }
    }

    fn delete_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_multi_cursor() {
                let raw = Self::collect_multi_edit_ranges(&tab.document);
                let expanded: Vec<(usize, usize)> = raw
                    .into_iter()
                    .map(|(s, e)| {
                        if s < e {
                            (s, e)
                        } else if s >= tab.document.text.len() {
                            (s, s)
                        } else if s + 1 < tab.document.text.len()
                            && tab.document.text.as_bytes()[s] == b'\r'
                            && tab.document.text.as_bytes()[s + 1] == b'\n'
                        {
                            (s, s + 2)
                        } else {
                            let next = tab.document.text[s..]
                                .chars()
                                .next()
                                .map(|c| s + c.len_utf8())
                                .unwrap_or(tab.document.text.len());
                            (s, next)
                        }
                    })
                    .collect();
                tab.document.push_undo_kind(EditKind::Other);
                Self::apply_multi_cursor_replace(&mut tab.document, &expanded, "");
                self.save_active_recovery();
                cx.notify();
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                self.save_active_recovery();
                cx.notify();
                return;
            }
            let pos = Self::line_col_byte_offset(
                &tab.document.text,
                tab.document.cursor_line,
                tab.document.cursor_col,
            );
            if pos >= tab.document.text.len() {
                return;
            }
            let next = if pos + 1 < tab.document.text.len()
                && tab.document.text.as_bytes()[pos] == b'\r'
                && tab.document.text.as_bytes()[pos + 1] == b'\n'
            {
                pos + 2
            } else {
                tab.document.text[pos..]
                    .chars()
                    .next()
                    .map(|c| pos + c.len_utf8())
                    .unwrap_or(tab.document.text.len())
            };
            let removed_preview = tab.document.text[pos..next].to_string();
            let removing_newline = removed_preview.contains('\n') || removed_preview.contains('\r');
            tab.document.record_delete(
                pos,
                &removed_preview,
                if removing_newline {
                    EditKind::Other
                } else {
                    EditKind::DeleteChar
                },
            );
            tab.document.delete_range(pos, next);
            self.save_active_recovery();
            cx.notify();
        }
    }

    /// Cross-line word navigation (`word_left_multiline` / `word_right_multiline`) + multi-cursor support!
    fn move_word(&mut self, dir: isize, extend: bool, cx: &mut Context<Self>) {
        self.sticky_cursor_col = None;
        if let Some(tab) = self.active_tab_mut() {
            if extend {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            let (nl, nc) = if dir < 0 {
                word_left_multiline(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                )
            } else {
                word_right_multiline(
                    &tab.document.text,
                    tab.document.cursor_line,
                    tab.document.cursor_col,
                )
            };
            tab.document.cursor_line = nl;
            tab.document.cursor_col = nc;

            let text_clone = tab.document.text.clone();
            for (el, ec) in &mut tab.document.extra_cursors {
                let (nl2, nc2) = if dir < 0 {
                    word_left_multiline(&text_clone, *el, *ec)
                } else {
                    word_right_multiline(&text_clone, *el, *ec)
                };
                *el = nl2;
                *ec = nc2;
            }
            cx.notify();
        }
    }

    /// Full editor cursor movement: line-wrapping Left/Right, sticky Up/Down column, and multi-cursor movement!
    fn move_cursor(&mut self, dline: isize, dcol: isize, extend: bool, cx: &mut Context<Self>) {
        let mut sticky = self.sticky_cursor_col;
        if let Some(tab) = self.active_tab_mut() {
            if extend {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }

            if dline == 0 && dcol != 0 {
                sticky = None;
                let (nl, nc) = if dcol < 0 {
                    move_left_wrapping(
                        &tab.document.text,
                        tab.document.cursor_line,
                        tab.document.cursor_col,
                    )
                } else {
                    move_right_wrapping(
                        &tab.document.text,
                        tab.document.cursor_line,
                        tab.document.cursor_col,
                    )
                };
                tab.document.cursor_line = nl;
                tab.document.cursor_col = nc;
                let text_clone = tab.document.text.clone();
                for (el, ec) in &mut tab.document.extra_cursors {
                    let (nl2, nc2) = if dcol < 0 {
                        move_left_wrapping(&text_clone, *el, *ec)
                    } else {
                        move_right_wrapping(&text_clone, *el, *ec)
                    };
                    *el = nl2;
                    *ec = nc2;
                }
            } else if dline != 0 {
                let target_sticky = sticky.unwrap_or(tab.document.cursor_col);
                sticky = Some(target_sticky);
                let steps = dline.unsigned_abs();
                let mut cur_line = tab.document.cursor_line;
                let mut cur_col = tab.document.cursor_col;
                for _ in 0..steps {
                    let (nl, nc, _) = if dline < 0 {
                        move_up_sticky(&tab.document.text, cur_line, cur_col, Some(target_sticky))
                    } else {
                        move_down_sticky(&tab.document.text, cur_line, cur_col, Some(target_sticky))
                    };
                    cur_line = nl;
                    cur_col = nc;
                }
                tab.document.cursor_line = cur_line;
                tab.document.cursor_col = cur_col;

                let text_clone = tab.document.text.clone();
                for (el, ec) in &mut tab.document.extra_cursors {
                    let s_col = *ec;
                    for _ in 0..steps {
                        let (nl2, nc2, _) = if dline < 0 {
                            move_up_sticky(&text_clone, *el, *ec, Some(s_col))
                        } else {
                            move_down_sticky(&text_clone, *el, *ec, Some(s_col))
                        };
                        *el = nl2;
                        *ec = nc2;
                    }
                }
            }

            let next_line = tab.document.cursor_line;
            if next_line < tab.scroll_offset_lines {
                tab.scroll_offset_lines = next_line;
            } else if next_line >= tab.scroll_offset_lines + 40 {
                tab.scroll_offset_lines = next_line.saturating_sub(20);
            }
        }
        self.sticky_cursor_col = sticky;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Mouse Handlers
    // -----------------------------------------------------------------------

    pub fn handle_editor_mouse_down(
        &mut self,
        line: usize,
        col: usize,
        shift: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.column_drag_anchor = None;
        self.sticky_cursor_col = None;
        self.active_viewer_input = None;
        self.focus_handle.focus(window, cx);
        if let Some(tab) = self.active_tab_mut() {
            tab.document.clear_extra_cursors();
            let lines = split_lines_cr_aware(&tab.document.text);
            let target_line = line.min(lines.len().saturating_sub(1));
            let line_text = lines.get(target_line).copied().unwrap_or("");
            let line_chars = line_text.chars().count();
            let target_col = col.min(line_chars);

            if click_count >= 3 {
                tab.document.selection_anchor = Some((target_line, 0));
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = line_chars;
                self.is_dragging_selection = false;
            } else if click_count == 2 {
                let (w_start, w_end) = word_bounds_at(line_text, target_col);
                tab.document.selection_anchor = Some((target_line, w_start));
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = w_end;
                self.is_dragging_selection = false;
            } else if shift {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = target_col;
                self.is_dragging_selection = true;
            } else {
                tab.document.selection_anchor = Some((target_line, target_col));
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = target_col;
                self.is_dragging_selection = true;
            }
            cx.notify();
        }
    }

    pub fn handle_editor_alt_click(
        &mut self,
        line: usize,
        col: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.column_drag_anchor = None;
        self.active_viewer_input = None;
        self.focus_handle.focus(window, cx);
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let target_line = line.min(lines.len().saturating_sub(1));
            let line_chars = lines
                .get(target_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            let target_col = col.min(line_chars);
            tab.document.toggle_extra_cursor(target_line, target_col);
            cx.notify();
        }
    }

    pub fn handle_editor_column_drag(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        let anchor = if let Some(a) = self.column_drag_anchor {
            a
        } else if let Some(tab) = self.active_tab() {
            let a = tab
                .document
                .selection_anchor
                .unwrap_or((tab.document.cursor_line, tab.document.cursor_col));
            self.column_drag_anchor = Some(a);
            a
        } else {
            return;
        };

        if let Some(tab) = self.active_tab_mut() {
            let line_lens: Vec<usize> = split_lines_cr_aware(&tab.document.text)
                .into_iter()
                .map(|s| s.chars().count())
                .collect();
            let max_line_idx = line_lens.len().saturating_sub(1);
            let (al, ac) = anchor;
            let start_line = al.min(line).min(max_line_idx);
            let end_line = al.max(line).min(max_line_idx);
            let min_col = ac.min(col);
            let max_col = ac.max(col);

            tab.document.clear_extra_cursors();
            let mut primary_set = false;
            for l in start_line..=end_line {
                let line_len = line_lens.get(l).copied().unwrap_or(0);
                let c_start = min_col.min(line_len);
                let c_end = max_col.min(line_len);
                if !primary_set && l == line.min(max_line_idx) {
                    tab.document.selection_anchor = Some((l, c_start));
                    tab.document.cursor_line = l;
                    tab.document.cursor_col = c_end;
                    primary_set = true;
                } else {
                    if c_start < c_end {
                        tab.document
                            .extra_selections
                            .push(((l, c_start), (l, c_end)));
                    }
                    tab.document.extra_cursors.push((l, c_end));
                }
            }
            if !primary_set {
                let l = line.min(max_line_idx);
                let line_len = line_lens.get(l).copied().unwrap_or(0);
                tab.document.cursor_line = l;
                tab.document.cursor_col = max_col.min(line_len);
            }
            cx.notify();
        }
    }

    pub fn handle_editor_mouse_move(&mut self, line: usize, col: usize, cx: &mut Context<Self>) {
        if !self.is_dragging_selection {
            return;
        }
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let target_line = line.min(lines.len().saturating_sub(1));
            let line_chars = lines
                .get(target_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            let target_col = col.min(line_chars);
            if tab.document.cursor_line != target_line || tab.document.cursor_col != target_col {
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = target_col;
                cx.notify();
            }
        }
    }

    pub fn handle_editor_mouse_up(&mut self, cx: &mut Context<Self>) {
        self.column_drag_anchor = None;
        self.is_dragging_split = false;
        self.is_dragging_two_pane = false;
        if self.is_dragging_selection {
            self.is_dragging_selection = false;
            if let Some(tab) = self.active_tab_mut()
                && tab.document.selection_anchor
                    == Some((tab.document.cursor_line, tab.document.cursor_col))
            {
                tab.document.clear_selection();
            }
            cx.notify();
        }
    }

    // -----------------------------------------------------------------------
    // Modals (Phase 0 `cx.stop_propagation()` fixed on all modal cards & buttons!)
    // -----------------------------------------------------------------------

    fn render_goto_line_modal(
        &self,
        line_count: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let e_close = cx.entity().clone();
        let e_go = cx.entity().clone();
        let chars: Vec<char> = self.goto_line_query.chars().collect();
        let cur = self.goto_line_cursor.min(chars.len());
        let before: String = chars[..cur].iter().collect();
        let after: String = chars[cur..].iter().collect();

        div()
            .id("goto-line-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(80.0))
            .on_click(move |_ev, _w, cx| {
                e_close.update(cx, |this, cx| {
                    this.goto_line_open = false;
                    cx.notify();
                });
            })
            .child(
                div()
                    .id("goto-line-card")
                    .w(px(400.0))
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_focus)
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_click(|_ev, _w, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_primary)
                                    .child("Go to Line / Offset / %"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_muted)
                                    .child(format!("1–{line_count} · 0x1A00 · 50%")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(28.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .bg(theme.bg_input)
                                    .border_1()
                                    .border_color(theme.accent)
                                    .flex()
                                    .items_center()
                                    .text_sm()
                                    .text_color(theme.text_primary)
                                    .child(before)
                                    .child(div().w(px(1.5)).h(px(15.0)).bg(theme.accent))
                                    .child(after),
                            )
                            .child(
                                div()
                                    .id("goto-line-go-btn")
                                    .px(px(10.0))
                                    .h(px(28.0))
                                    .rounded(px(4.0))
                                    .bg(theme.accent)
                                    .text_color(theme.text_inverse)
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(move |_ev, _w, cx| {
                                        cx.stop_propagation();
                                        e_go.update(cx, |this, cx| {
                                            this.commit_goto_line(cx);
                                        });
                                    })
                                    .child("Go"),
                            ),
                    ),
            )
    }

    fn render_jump_offset_modal(
        &self,
        total_bytes: u64,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let e_close = cx.entity().clone();
        let e_go = cx.entity().clone();
        let chars: Vec<char> = self.jump_offset_query.chars().collect();
        let cur = self.jump_offset_cursor.min(chars.len());
        let before: String = chars[..cur].iter().collect();
        let after: String = chars[cur..].iter().collect();

        div()
            .id("jump-offset-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(80.0))
            .on_click(move |_ev, _w, cx| {
                e_close.update(cx, |this, cx| {
                    this.jump_offset_open = false;
                    cx.notify();
                });
            })
            .child(
                div()
                    .id("jump-offset-card")
                    .w(px(380.0))
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_focus)
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_click(|_ev, _w, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_primary)
                                    .child("Jump to Offset / %"),
                            )
                            .child(div().text_xs().text_color(theme.text_muted).child(format!(
                                "0 – {} (e.g. 50%, 0x1A00)",
                                Document::format_size_u64(total_bytes)
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .h(px(28.0))
                                    .px(px(8.0))
                                    .rounded(px(4.0))
                                    .bg(theme.bg_input)
                                    .border_1()
                                    .border_color(theme.accent)
                                    .flex()
                                    .items_center()
                                    .text_sm()
                                    .text_color(theme.text_primary)
                                    .child(before)
                                    .child(div().w(px(1.5)).h(px(15.0)).bg(theme.accent))
                                    .child(after),
                            )
                            .child(
                                div()
                                    .id("jump-offset-go-btn")
                                    .px(px(10.0))
                                    .h(px(28.0))
                                    .rounded(px(4.0))
                                    .bg(theme.accent)
                                    .text_color(theme.text_inverse)
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(move |_ev, _w, cx| {
                                        cx.stop_propagation();
                                        e_go.update(cx, |this, cx| {
                                            this.commit_jump_offset(cx);
                                        });
                                    })
                                    .child("Go"),
                            ),
                    ),
            )
    }

    fn render_find_in_files_modal(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let e_close = cx.entity().clone();
        let e_search = cx.entity().clone();
        let e_rep_all = cx.entity().clone();
        let e_case = cx.entity().clone();
        let e_word = cx.entity().clone();
        let e_regex = cx.entity().clone();
        let e_gi = cx.entity().clone();
        let e_tabs = cx.entity().clone();
        let e_fq = cx.entity().clone();
        let e_fr = cx.entity().clone();
        let e_fi = cx.entity().clone();
        let e_fe = cx.entity().clone();

        let root_label = if self.find_in_files_all_tabs {
            format!("All Open Tabs ({})", self.tabs.len())
        } else {
            self.find_in_files_root
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "Current folder".to_string())
        };

        type ModalClickCb = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App)>;
        let render_box = |id: &'static str,
                          val: &str,
                          cursor: usize,
                          placeholder: &'static str,
                          focused: bool,
                          on_focus: ModalClickCb| {
            let chars: Vec<char> = val.chars().collect();
            let c = cursor.min(chars.len());
            let before: String = chars[..c].iter().collect();
            let after: String = chars[c..].iter().collect();
            let mut b = div()
                .id(id)
                .flex_1()
                .h(px(26.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(if focused {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_xs()
                .cursor_text()
                .on_click(move |ev, w, cx| {
                    cx.stop_propagation();
                    on_focus(ev, w, cx);
                });
            if val.is_empty() && !focused {
                b = b.text_color(theme.text_muted).child(placeholder);
            } else {
                b = b
                    .text_color(theme.text_primary)
                    .child(before)
                    .when(focused, |d| {
                        d.child(div().w(px(1.5)).h(px(13.0)).bg(theme.accent))
                    })
                    .child(after);
            }
            b
        };

        let chip = |id: &'static str, label: &'static str, active: bool, on_click: ModalClickCb| {
            div()
                .id(id)
                .px(px(6.0))
                .h(px(24.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(if active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if active {
                    theme.bg_selection
                } else {
                    theme.bg_surface
                })
                .text_xs()
                .text_color(if active {
                    theme.text_accent
                } else {
                    theme.text_secondary
                })
                .flex()
                .items_center()
                .cursor_pointer()
                .on_click(move |ev, w, cx| {
                    cx.stop_propagation();
                    on_click(ev, w, cx);
                })
                .child(label)
        };

        let mut list = div()
            .id("fif-results-scroll")
            .max_h(px(300.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));

        if self.find_in_files_results.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(12.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(
                        "Type a query and press Enter to search (↑/↓ select, Shift+Enter jump).",
                    ),
            );
        } else {
            let sel = self
                .find_in_files_selected
                .min(self.find_in_files_results.len() - 1);
            for (i, hit) in self.find_in_files_results.iter().take(200).enumerate() {
                let e_hit = cx.entity().clone();
                let hit_clone = hit.clone();
                let is_sel = i == sel;
                let path_display = hit.path.display().to_string();
                let preview = hit.preview.trim().to_string();
                list = list.child(
                    div()
                        .id(("fif-hit", i))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(4.0))
                        .bg(if is_sel {
                            theme.bg_selection
                        } else {
                            theme.bg_elevated
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover_bg))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .on_click(move |_ev, _w, cx| {
                            cx.stop_propagation();
                            let h = hit_clone.clone();
                            e_hit.update(cx, |this, cx| {
                                this.open_fif_hit(&h, cx);
                            });
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_xs()
                                .child(div().text_color(theme.text_accent).child(path_display))
                                .child(
                                    div()
                                        .text_color(theme.text_muted)
                                        .child(format!("{}:{}", hit.line, hit.col)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(preview),
                        ),
                );
            }
        }

        div()
            .id("fif-backdrop")
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(48.0))
            .on_click(move |_ev, _w, cx| {
                e_close.update(cx, |this, cx| {
                    this.find_in_files_open = false;
                    cx.notify();
                });
            })
            .child(
                div()
                    .id("fif-card")
                    .w(px(680.0))
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_focus)
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_click(|_ev, _w, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(theme.text_primary).child(
                                if self.find_in_files_all_tabs {
                                    "Find / Replace Across All Open Tabs"
                                } else {
                                    "Find / Replace in Files"
                                },
                            ))
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(root_label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(render_box(
                                "fif-query-box",
                                &self.find_in_files_query,
                                self.find_in_files_cursor,
                                "Search pattern…",
                                self.fif_focus == FindInFilesFocus::Query,
                                Box::new(move |_ev, _w, cx| {
                                    e_fq.update(cx, |this, cx| {
                                        this.fif_focus = FindInFilesFocus::Query;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(chip(
                                "fif-case",
                                "Aa",
                                self.find_in_files_case,
                                Box::new(move |_ev, _w, cx| {
                                    e_case.update(cx, |this, cx| {
                                        this.find_in_files_case = !this.find_in_files_case;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(chip(
                                "fif-word",
                                "ab",
                                self.search_whole_word,
                                Box::new(move |_ev, _w, cx| {
                                    e_word.update(cx, |this, cx| {
                                        this.search_whole_word = !this.search_whole_word;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(chip(
                                "fif-regex",
                                ".*",
                                self.search_use_regex,
                                Box::new(move |_ev, _w, cx| {
                                    e_regex.update(cx, |this, cx| {
                                        this.search_use_regex = !this.search_use_regex;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(chip(
                                "fif-gitignore",
                                ".gitignore",
                                self.find_in_files_gitignore,
                                Box::new(move |_ev, _w, cx| {
                                    e_gi.update(cx, |this, cx| {
                                        this.find_in_files_gitignore =
                                            !this.find_in_files_gitignore;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(chip(
                                "fif-all-tabs",
                                "All Tabs",
                                self.find_in_files_all_tabs,
                                Box::new(move |_ev, _w, cx| {
                                    e_tabs.update(cx, |this, cx| {
                                        this.find_in_files_all_tabs = !this.find_in_files_all_tabs;
                                        this.run_find_in_files(cx);
                                    });
                                }),
                            ))
                            .child(
                                div()
                                    .id("fif-search-btn")
                                    .px(px(10.0))
                                    .h(px(26.0))
                                    .rounded(px(4.0))
                                    .bg(theme.accent)
                                    .text_color(theme.text_inverse)
                                    .text_xs()
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(move |_ev, _w, cx| {
                                        cx.stop_propagation();
                                        e_search.update(cx, |this, cx| {
                                            this.run_find_in_files(cx);
                                        });
                                    })
                                    .child("Search"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(render_box(
                                "fif-replace-box",
                                &self.find_in_files_replace,
                                self.find_in_files_replace_cursor,
                                "Replace with… (Tab to switch)",
                                self.fif_focus == FindInFilesFocus::Replace,
                                Box::new(move |_ev, _w, cx| {
                                    e_fr.update(cx, |this, cx| {
                                        this.fif_focus = FindInFilesFocus::Replace;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(
                                div()
                                    .id("fif-replace-all-btn")
                                    .px(px(8.0))
                                    .h(px(26.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(theme.border_subtle)
                                    .bg(theme.bg_surface)
                                    .text_xs()
                                    .text_color(theme.text_primary)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.hover_bg))
                                    .on_click(move |_ev, _w, cx| {
                                        cx.stop_propagation();
                                        e_rep_all.update(cx, |this, cx| {
                                            this.replace_all_in_files(cx);
                                        });
                                    })
                                    .child("Replace All"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(render_box(
                                "fif-include-box",
                                &self.find_in_files_include,
                                self.find_in_files_include_cursor,
                                "Include globs (e.g. *.rs, *.toml)",
                                self.fif_focus == FindInFilesFocus::IncludeGlob,
                                Box::new(move |_ev, _w, cx| {
                                    e_fi.update(cx, |this, cx| {
                                        this.fif_focus = FindInFilesFocus::IncludeGlob;
                                        cx.notify();
                                    });
                                }),
                            ))
                            .child(render_box(
                                "fif-exclude-box",
                                &self.find_in_files_exclude,
                                self.find_in_files_exclude_cursor,
                                "Exclude globs (e.g. target/*, *.min.js)",
                                self.fif_focus == FindInFilesFocus::ExcludeGlob,
                                Box::new(move |_ev, _w, cx| {
                                    e_fe.update(cx, |this, cx| {
                                        this.fif_focus = FindInFilesFocus::ExcludeGlob;
                                        cx.notify();
                                    });
                                }),
                            )),
                    )
                    .child(list),
            )
    }

    /// Build a single pane's document view (used both in 1-pane mode and each half of 2-Pane Split!).
    #[allow(clippy::too_many_arguments)]
    fn render_pane_for_tab(
        &mut self,
        tab_idx: usize,
        is_focused: bool,
        smart_highlight: Option<&str>,
        cached_search: Option<(&[SearchMatch], usize)>,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return div().size_full().into_any_element();
        };
        let doc = &tab.document;
        let scroll = tab.scroll_offset_lines;
        let live_diff = self.diff_computed.get(&doc.id);

        let table_focus = match self.active_viewer_input {
            Some(ActiveViewerInput::TableGlobalFilter) => Some(TableFilterFocus::Global),
            Some(ActiveViewerInput::TableColFilter(c)) => Some(TableFilterFocus::Column(c)),
            _ => None,
        };
        let log_focus = match self.active_viewer_input {
            Some(ActiveViewerInput::LogIncludeFilter) => Some(LogFilterFocus::Include),
            Some(ActiveViewerInput::LogExcludeFilter) => Some(LogFilterFocus::Exclude),
            _ => None,
        };
        let sqlite_focus = match self.active_viewer_input {
            Some(ActiveViewerInput::SqliteSqlQuery) => Some(SqliteInputFocus::SqlQuery),
            Some(ActiveViewerInput::SqliteTableFilter) => Some(SqliteInputFocus::TableFilter),
            _ => None,
        };

        let e_sr = cx.entity().clone();
        let e_sd = cx.entity().clone();
        let e_md = cx.entity().clone();
        let e_mm = cx.entity().clone();
        let e_mu = cx.entity().clone();
        let e_sw = cx.entity().clone();
        let e_ectx = cx.entity().clone();
        let e_alt = cx.entity().clone();
        let e_col = cx.entity().clone();
        let e_bmk = cx.entity().clone();
        let e_fld = cx.entity().clone();
        let e_stl = cx.entity().clone();

        // JSON callbacks
        let e_jfmt = cx.entity().clone();
        let e_jmin = cx.entity().clone();
        let e_jsrt = cx.entity().clone();
        let e_jtog = cx.entity().clone();
        let e_jcp = cx.entity().clone();
        let e_jcv = cx.entity().clone();
        let e_jump = cx.entity().clone();
        let e_jfq = cx.entity().clone();
        let e_jcq = cx.entity().clone();
        let e_jexp = cx.entity().clone();
        let e_jcol = cx.entity().clone();
        let e_jtbl = cx.entity().clone();
        let e_jjsonl = cx.entity().clone();
        let e_jjpg = cx.entity().clone();
        let e_jjrec = cx.entity().clone();
        let e_jmore = cx.entity().clone();

        // Table callbacks
        let e_tdel = cx.entity().clone();
        let e_tsrt = cx.entity().clone();
        let e_tpg = cx.entity().clone();
        let e_tcj = cx.entity().clone();
        let e_tcm = cx.entity().clone();
        let e_tecsv = cx.entity().clone();
        let e_tedit = cx.entity().clone();
        let e_tsel = cx.entity().clone();
        let e_tcc = cx.entity().clone();
        let e_thdr = cx.entity().clone();
        let e_tfg = cx.entity().clone();
        let e_tfc = cx.entity().clone();
        let e_tfclr = cx.entity().clone();
        let e_tadd_r = cx.entity().clone();
        let e_tdel_r = cx.entity().clone();
        let e_tadd_c = cx.entity().clone();
        let e_tres = cx.entity().clone();
        let e_tst = cx.entity().clone();

        // Log callbacks
        let e_lm = cx.entity().clone();
        let e_lpg = cx.entity().clone();
        let e_ljmp = cx.entity().clone();
        let e_lfol = cx.entity().clone();
        let e_lwrp = cx.entity().clone();
        let e_lreg = cx.entity().clone();
        let e_lcas = cx.entity().clone();
        let e_lsj = cx.entity().clone();
        let e_lfi = cx.entity().clone();
        let e_lfe = cx.entity().clone();
        let e_lclr = cx.entity().clone();

        // SQLite callbacks
        let e_sqlt = cx.entity().clone();
        let e_sqlp = cx.entity().clone();
        let e_sqls = cx.entity().clone();
        let e_sqlff = cx.entity().clone();
        let e_sqlcf = cx.entity().clone();
        let e_sqlfc = cx.entity().clone();
        let e_sqlsc = cx.entity().clone();
        let e_sqlfq = cx.entity().clone();
        let e_sqlrq = cx.entity().clone();
        let e_sqlcq = cx.entity().clone();
        let e_sqlsel = cx.entity().clone();
        let e_sqlcc = cx.entity().clone();
        let e_sqlb = cx.entity().clone();
        let e_sqlec = cx.entity().clone();
        let e_sqlej = cx.entity().clone();
        let e_sqlem = cx.entity().clone();

        // Markdown callbacks
        let e_url = cx.entity().clone();
        let e_mdtask = cx.entity().clone();
        let e_mdjmp = cx.entity().clone();
        let e_mdcopy = cx.entity().clone();
        let e_mdhtml = cx.entity().clone();
        let e_mdtoc = cx.entity().clone();
        let e_mdfm = cx.entity().clone();

        // Structured callbacks
        let e_sfmt = cx.entity().clone();
        let e_sjmp = cx.entity().clone();
        let e_stog = cx.entity().clone();
        let e_sexp = cx.entity().clone();
        let e_scol = cx.entity().clone();
        let e_scp = cx.entity().clone();
        let e_scv = cx.entity().clone();
        let e_sff = cx.entity().clone();
        let e_scf = cx.entity().clone();
        let e_sconv = cx.entity().clone();

        // Hex callbacks
        let e_hp = cx.entity().clone();
        let e_hn = cx.entity().clone();
        let e_hsel = cx.entity().clone();
        let e_hsp = cx.entity().clone();
        let e_hsn = cx.entity().clone();
        let e_hfs = cx.entity().clone();
        let e_hcs = cx.entity().clone();
        let e_hm = cx.entity().clone();
        let e_he = cx.entity().clone();
        let e_hca = cx.entity().clone();
        let e_hj = cx.entity().clone();

        // Archive callbacks
        let e_arc = cx.entity().clone();
        let e_arcex = cx.entity().clone();
        let e_arcea = cx.entity().clone();
        let e_arcs = cx.entity().clone();
        let e_arcff = cx.entity().clone();
        let e_arccf = cx.entity().clone();

        // Image & Diff callbacks
        let e_iz = cx.entity().clone();
        let e_im = cx.entity().clone();
        let e_ic = cx.entity().clone();
        let e_dl = cx.entity().clone();
        let e_ds = cx.entity().clone();
        let e_dp = cx.entity().clone();
        let e_dn = cx.entity().clone();
        let e_dc = cx.entity().clone();

        // Extras callbacks
        let e_shs = cx.entity().clone();
        let e_shsrt = cx.entity().clone();
        let e_shpg = cx.entity().clone();
        let e_shff = cx.entity().clone();
        let e_shcf = cx.entity().clone();
        let e_shec = cx.entity().clone();
        let e_shej = cx.entity().clone();
        let e_pqp = cx.entity().clone();
        let e_pqs = cx.entity().clone();
        let e_envm = cx.entity().clone();
        let e_envc = cx.entity().clone();
        let e_envj = cx.entity().clone();
        let e_certc = cx.entity().clone();
        let e_hars = cx.entity().clone();
        let e_harc = cx.entity().clone();
        let e_harff = cx.entity().clone();
        let e_harcf = cx.entity().clone();
        let e_nbc = cx.entity().clone();
        let e_svgb = cx.entity().clone();
        let e_svgz = cx.entity().clone();

        let font_family_ref = self.settings.font_family.as_deref();

        render_document_view_full(
            doc,
            &mut self.view_cache,
            theme,
            window,
            is_focused,
            scroll,
            FullViewerState {
                split_ratio: self.split_ratio,
                is_dragging_split: self.is_dragging_split,
                editor: EditorOptionsEx {
                    word_wrap: self.word_wrap,
                    font_size: self.font_size,
                    line_height_multiplier: self.settings.line_height.clamp(1.1, 2.2),
                    tab_size: self.settings.tab_size.max(1),
                    font_family: self.settings.font_family.clone(),
                    show_whitespace: self.settings.show_whitespace,
                    show_indent_guides: self.settings.show_indent_guides,
                    content_origin_x_override: None,
                    viewport_width_override: None,
                    search_matches: cached_search.map(|(m, _)| m),
                    active_match_index: cached_search.map(|(_, idx)| idx),
                    smart_highlight_token: smart_highlight,
                },
                json: JsonViewOptions {
                    collapsed: &self.json_collapsed,
                    json_query: &self.json_query,
                    query_focused: self.active_viewer_input == Some(ActiveViewerInput::JsonQuery),
                    query_cursor: self.json_query_cursor,
                    view_as_table: self.json_view_as_table,
                    jsonl_mode: self.json_jsonl_mode,
                    jsonl_page: self.json_jsonl_page,
                    jsonl_expanded_line: self.json_jsonl_expanded_line,
                    max_nodes: self.json_max_nodes,
                    font_family: font_family_ref,
                },
                table: TableViewOptions {
                    delimiter_override: self.table_delimiter,
                    query: self.table_query.clone(),
                    table_page: self.table_page,
                    rows_per_page: DEFAULT_TABLE_PAGE_SIZE,
                    editing_cell: self.csv_editing_cell,
                    editing_text: &self.csv_edit_text,
                    selected_cell: self.table_selected_cell,
                    inspected_column: self.table_inspected_col,
                    filter_focus: table_focus,
                    filter_cursor: self.table_filter_cursor,
                    column_widths: &self.table_column_widths,
                    show_column_filters: true,
                    font_family: font_family_ref,
                },
                log: LogViewOptions {
                    filter: self.log_filter_spec.clone(),
                    log_page: self.log_page,
                    log_follow: self.log_follow,
                    wrap_lines: self.log_wrap,
                    structured_json: self.log_structured_json,
                    filter_focus: log_focus,
                    filter_cursor: self.log_filter_cursor,
                    font_family: font_family_ref,
                },
                sqlite: SqliteViewOptions {
                    selected_table: self.sqlite_table.as_deref(),
                    sqlite_page: self.sqlite_page,
                    rows_per_page: SQLITE_ROWS_PER_PAGE,
                    table_query: self.sqlite_table_query.clone(),
                    sql_query_text: &self.sqlite_sql_query,
                    input_focus: sqlite_focus,
                    input_cursor: self.sqlite_input_cursor,
                    show_schema: self.sqlite_show_schema,
                    show_query_results: self.sqlite_show_query_results,
                    selected_cell: self.sqlite_selected_cell,
                    font_family: font_family_ref,
                },
                markdown: MarkdownViewOptions {
                    show_toc: self.md_show_toc,
                    frontmatter_expanded: self.md_frontmatter_expanded,
                    font_family: font_family_ref,
                },
                structured: StructuredViewOptions {
                    collapsed: &self.structured_collapsed,
                    query: &self.structured_query,
                    max_nodes: DEFAULT_STRUCTURED_MAX_NODES,
                    font_family: font_family_ref,
                },
                hex: HexViewOptions {
                    selected_offset: self.hex_selected_offset,
                    selection_len: 16,
                    stream_bytes: None,
                    search_query: &self.hex_search_query,
                    search_match_offset: self.hex_search_match_offset,
                    search_match_len: self.hex_search_match_len,
                    mode: self.hex_mode,
                    endianness: self.hex_endianness,
                    min_string_len: 4,
                    font_family: font_family_ref,
                },
                archive: ArchiveViewOptions {
                    query: &self.archive_query,
                    sort_by: self.archive_sort_by,
                    sort_asc: self.archive_sort_asc,
                    font_family: font_family_ref,
                },
                image: ImageViewOptions {
                    zoom: self.image_zoom,
                    show_metadata: self.image_show_metadata,
                    show_checkerboard: self.image_show_checkerboard,
                    font_family: font_family_ref,
                },
                diff: DiffViewOptions {
                    layout: self.diff_layout,
                    semantic_mode: self.diff_semantic,
                    active_hunk: self.diff_active_hunk,
                    font_family: font_family_ref,
                },
                live_diff_doc: live_diff,
                spreadsheet: SpreadsheetViewOptions {
                    filter: &self.sheet_filter,
                    sort: self.sheet_sort,
                    font_family: font_family_ref,
                },
                spreadsheet_sheet_index: self.sheet_index,
                spreadsheet_page: self.sheet_page,
                parquet: ParquetViewOptions {
                    show_schema: self.parquet_show_schema,
                    font_family: font_family_ref,
                },
                parquet_page: self.parquet_page,
                env: EnvViewOptions {
                    mask_secrets: self.env_mask_secrets,
                    font_family: font_family_ref,
                },
                certificate: CertificateViewOptions {
                    font_family: font_family_ref,
                },
                har: HarViewOptions {
                    selected_index: self.har_selected_index,
                    filter: &self.har_filter,
                    font_family: font_family_ref,
                },
                notebook: NotebookViewOptions {
                    font_family: font_family_ref,
                },
                svg: SvgViewOptions {
                    backdrop: self.svg_backdrop,
                    zoom: self.svg_zoom,
                    font_family: font_family_ref,
                },
            },
            FullViewerCallbacks {
                on_split_ratio: Box::new(move |ratio, _w, cx| {
                    e_sr.update(cx, |this, cx| {
                        this.split_ratio = ratio.clamp(0.2, 0.8);
                        cx.notify();
                    });
                }),
                on_split_drag: Box::new(move |dragging, _w, cx| {
                    e_sd.update(cx, |this, cx| {
                        this.is_dragging_split = dragging;
                        cx.notify();
                    });
                }),
                editor: TextEditorCallbacksEx {
                    base: TextEditorCallbacks {
                        on_mouse_down: Rc::new(move |line, col, shift, click_count, w, cx| {
                            e_md.update(cx, |this, cx| {
                                this.handle_editor_mouse_down(line, col, shift, click_count, w, cx);
                            });
                        }),
                        on_mouse_move: Rc::new(move |line, col, _w, cx| {
                            e_mm.update(cx, |this, cx| {
                                this.handle_editor_mouse_move(line, col, cx);
                            });
                        }),
                        on_mouse_up: Rc::new(move |_w, cx| {
                            e_mu.update(cx, |this, cx| {
                                this.handle_editor_mouse_up(cx);
                            });
                        }),
                        on_scroll_wheel: Rc::new(move |delta, _w, cx| {
                            e_sw.update(cx, |this, cx| {
                                this.scroll_editor_by(delta, cx);
                            });
                        }),
                        on_context_menu: Some(Rc::new(move |x, y, _w, cx| {
                            e_ectx.update(cx, |this, cx| {
                                this.context_menu = Some((x, y, ContextMenuTarget::Editor));
                                cx.notify();
                            });
                        })),
                        on_alt_click: Some(Rc::new(move |line, col, w, cx| {
                            e_alt.update(cx, |this, cx| {
                                this.handle_editor_alt_click(line, col, w, cx);
                            });
                        })),
                        on_column_drag: Some(Rc::new(move |line, col, _w, cx| {
                            e_col.update(cx, |this, cx| {
                                this.handle_editor_column_drag(line, col, cx);
                            });
                        })),
                    },
                    on_toggle_bookmark: Some(Rc::new(move |line, _w, cx| {
                        e_bmk.update(cx, |this, cx| {
                            this.toggle_bookmark_at_line(line, cx);
                        });
                    })),
                    on_toggle_fold: Some(Rc::new(move |line, _w, cx| {
                        e_fld.update(cx, |this, cx| {
                            this.toggle_fold_at_line(line, cx);
                        });
                    })),
                    on_scroll_to_line: Some(Rc::new(move |line, _w, cx| {
                        e_stl.update(cx, |this, cx| {
                            this.scroll_editor_to_line(line, cx);
                        });
                    })),
                },
                json: JsonViewCallbacks {
                    on_format: Some(Box::new(move |_ev, _w, cx| {
                        e_jfmt.update(cx, |this, cx| this.format_active_json(false, cx));
                    })),
                    on_minify: Some(Box::new(move |_ev, _w, cx| {
                        e_jmin.update(cx, |this, cx| this.format_active_json(true, cx));
                    })),
                    on_sort_keys: Some(Box::new(move |_ev, _w, cx| {
                        e_jsrt.update(cx, |this, cx| this.sort_active_json_keys(cx));
                    })),
                    on_toggle_path: Some(Box::new(move |path, _w, cx| {
                        e_jtog.update(cx, |this, cx| {
                            if !this.json_collapsed.remove(&path) {
                                this.json_collapsed.insert(path);
                            }
                            cx.notify();
                        });
                    })),
                    on_copy_path: Some(Box::new(move |path, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        e_jcp.update(cx, |this, cx| {
                            this.set_status(format!("Copied JSONPath: {path}"));
                            cx.notify();
                        });
                    })),
                    on_copy_value: Some(Box::new(move |val, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                        e_jcv.update(cx, |this, cx| {
                            this.set_status("Copied JSON value");
                            cx.notify();
                        });
                    })),
                    on_jump_to_error: Some(Box::new(move |line, col, _w, cx| {
                        e_jump.update(cx, |this, cx| this.jump_to_line_col(line, col, cx));
                    })),
                    on_focus_query: Some(Box::new(move |_ev, _w, cx| {
                        e_jfq.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::JsonQuery);
                            this.json_query_cursor = this.json_query.chars().count();
                            cx.notify();
                        });
                    })),
                    on_clear_query: Some(Box::new(move |_ev, _w, cx| {
                        e_jcq.update(cx, |this, cx| {
                            this.json_query.clear();
                            this.json_query_cursor = 0;
                            cx.notify();
                        });
                    })),
                    on_expand_all: Some(Box::new(move |_ev, _w, cx| {
                        e_jexp.update(cx, |this, cx| {
                            this.json_collapsed.clear();
                            cx.notify();
                        });
                    })),
                    on_collapse_all: Some(Box::new(move |_ev, _w, cx| {
                        e_jcol.update(cx, |this, cx| {
                            let idx = this.effective_active_index();
                            if let Some(tab) = this.tabs.get(idx)
                                && let Some(cached) = this.view_cache.get_json(&tab.document)
                                && let Ok(ref rows) = cached.tree
                            {
                                this.json_collapsed = collect_collapsible_paths(rows);
                            }
                            cx.notify();
                        });
                    })),
                    on_toggle_table_view: Some(Box::new(move |_ev, _w, cx| {
                        e_jtbl.update(cx, |this, cx| {
                            this.json_view_as_table = !this.json_view_as_table;
                            cx.notify();
                        });
                    })),
                    on_toggle_jsonl_mode: Some(Box::new(move |_ev, _w, cx| {
                        e_jjsonl.update(cx, |this, cx| {
                            this.json_jsonl_mode = !this.json_jsonl_mode;
                            this.json_jsonl_page = 0;
                            cx.notify();
                        });
                    })),
                    on_jsonl_page: Some(Box::new(move |page, _w, cx| {
                        e_jjpg.update(cx, |this, cx| {
                            this.json_jsonl_page = page;
                            cx.notify();
                        });
                    })),
                    on_jsonl_toggle_record: Some(Box::new(move |line, _w, cx| {
                        e_jjrec.update(cx, |this, cx| {
                            if this.json_jsonl_expanded_line == Some(line) {
                                this.json_jsonl_expanded_line = None;
                            } else {
                                this.json_jsonl_expanded_line = Some(line);
                            }
                            cx.notify();
                        });
                    })),
                    on_load_more: Some(Box::new(move |next_max, _w, cx| {
                        e_jmore.update(cx, |this, cx| {
                            this.json_max_nodes = next_max.min(200_000);
                            cx.notify();
                        });
                    })),
                },
                table: TableViewCallbacks {
                    on_delimiter: Some(Box::new(move |delim, _w, cx| {
                        e_tdel.update(cx, |this, cx| {
                            this.table_delimiter = delim;
                            this.table_page = 0;
                            cx.notify();
                        });
                    })),
                    on_sort: Some(Box::new(move |sort, _w, cx| {
                        e_tsrt.update(cx, |this, cx| {
                            this.table_query.sort = sort;
                            this.table_page = 0;
                            cx.notify();
                        });
                    })),
                    on_page: Some(Box::new(move |page, _w, cx| {
                        e_tpg.update(cx, |this, cx| {
                            this.table_page = page;
                            cx.notify();
                        });
                    })),
                    on_copy_json: Some(Box::new(move |_ev, _w, cx| {
                        e_tcj.update(cx, |this, cx| this.copy_table_as_json(cx));
                    })),
                    on_copy_markdown: Some(Box::new(move |_ev, _w, cx| {
                        e_tcm.update(cx, |this, cx| this.copy_table_as_markdown(cx));
                    })),
                    on_export_csv: Some(Box::new(move |_ev, _w, cx| {
                        e_tecsv.update(cx, |this, cx| this.export_active_table_csv(cx));
                    })),
                    on_edit_cell: Some(Box::new(move |row, col, val, _w, cx| {
                        e_tedit.update(cx, |this, cx| {
                            if this.active_tab().is_some_and(|t| t.document.read_only) {
                                return;
                            }
                            this.csv_editing_cell = Some((row, col));
                            this.csv_edit_cursor = val.chars().count();
                            this.csv_edit_text = val;
                            cx.notify();
                        });
                    })),
                    on_select_cell: Some(Box::new(move |row, col, _val, _w, cx| {
                        e_tsel.update(cx, |this, cx| {
                            this.table_selected_cell = Some((row, col));
                            this.table_inspected_col = Some(col);
                            cx.notify();
                        });
                    })),
                    on_copy_cell: Some(Box::new(move |val, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                        e_tcc.update(cx, |this, cx| {
                            this.set_status("Copied cell value");
                            cx.notify();
                        });
                    })),
                    on_toggle_header: Some(Box::new(move |_ev, _w, cx| {
                        e_thdr.update(cx, |this, cx| {
                            this.table_query.has_header = !this.table_query.has_header;
                            this.table_page = 0;
                            cx.notify();
                        });
                    })),
                    on_focus_global_filter: Some(Box::new(move |_ev, _w, cx| {
                        e_tfg.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::TableGlobalFilter);
                            this.table_filter_cursor =
                                this.table_query.global_filter.chars().count();
                            cx.notify();
                        });
                    })),
                    on_focus_col_filter: Some(Box::new(move |col, _w, cx| {
                        e_tfc.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::TableColFilter(col));
                            let cur_len = this
                                .table_query
                                .column_filters
                                .iter()
                                .find(|(c, _)| *c == col)
                                .map(|(_, s)| s.chars().count())
                                .unwrap_or(0);
                            this.table_filter_cursor = cur_len;
                            cx.notify();
                        });
                    })),
                    on_clear_filters: Some(Box::new(move |_ev, _w, cx| {
                        e_tfclr.update(cx, |this, cx| {
                            this.table_query.global_filter.clear();
                            this.table_query.column_filters.clear();
                            this.table_page = 0;
                            cx.notify();
                        });
                    })),
                    on_add_row: Some(Box::new(move |_ev, _w, cx| {
                        e_tadd_r.update(cx, |this, cx| {
                            let delim_ov = this.table_delimiter;
                            if let Some(tab) = this.active_tab_mut()
                                && !tab.document.read_only
                            {
                                let d =
                                    delim_ov.unwrap_or_else(|| sniff_delimiter(&tab.document.text));
                                let updated =
                                    insert_csv_row(&tab.document.text, d, usize::MAX, &[]);
                                tab.document.push_undo_kind(EditKind::Other);
                                tab.document.set_text(updated);
                                this.set_status("Added empty row");
                                this.save_active_recovery();
                                cx.notify();
                            }
                        });
                    })),
                    on_delete_row: Some(Box::new(move |row_idx, _w, cx| {
                        e_tdel_r.update(cx, |this, cx| {
                            let delim_ov = this.table_delimiter;
                            if let Some(tab) = this.active_tab_mut()
                                && !tab.document.read_only
                            {
                                let d =
                                    delim_ov.unwrap_or_else(|| sniff_delimiter(&tab.document.text));
                                let updated = delete_csv_row(&tab.document.text, d, row_idx);
                                tab.document.push_undo_kind(EditKind::Other);
                                tab.document.set_text(updated);
                                this.set_status(format!("Deleted row {}", row_idx + 1));
                                this.save_active_recovery();
                                cx.notify();
                            }
                        });
                    })),
                    on_add_column: Some(Box::new(move |_ev, _w, cx| {
                        e_tadd_c.update(cx, |this, cx| {
                            let delim_ov = this.table_delimiter;
                            if let Some(tab) = this.active_tab_mut()
                                && !tab.document.read_only
                            {
                                let d =
                                    delim_ov.unwrap_or_else(|| sniff_delimiter(&tab.document.text));
                                let updated = insert_csv_column(
                                    &tab.document.text,
                                    d,
                                    usize::MAX,
                                    "NewColumn",
                                    "",
                                );
                                tab.document.push_undo_kind(EditKind::Other);
                                tab.document.set_text(updated);
                                this.set_status("Added column 'NewColumn'");
                                this.save_active_recovery();
                                cx.notify();
                            }
                        });
                    })),
                    on_resize_column: Some(Box::new(move |col, width, _w, cx| {
                        e_tres.update(cx, |this, cx| {
                            if this.table_column_widths.len() <= col {
                                this.table_column_widths.resize(col + 1, 160.0);
                            }
                            this.table_column_widths[col] = width;
                            cx.notify();
                        });
                    })),
                    on_select_stats_col: Some(Box::new(move |col, _w, cx| {
                        e_tst.update(cx, |this, cx| {
                            this.table_inspected_col = Some(col);
                            cx.notify();
                        });
                    })),
                },
                log: LogViewCallbacks {
                    on_level_mask: Some(Box::new(move |mask, _w, cx| {
                        e_lm.update(cx, |this, cx| {
                            this.log_filter_spec.levels = mask;
                            this.log_page = 0;
                            cx.notify();
                        });
                    })),
                    on_legacy_filter: None,
                    on_page: Some(Box::new(move |page, _w, cx| {
                        e_lpg.update(cx, |this, cx| {
                            this.log_page = page;
                            this.log_follow = false;
                            cx.notify();
                        });
                    })),
                    on_jump_to_line: Some(Box::new(move |line_1based, _w, cx| {
                        e_ljmp.update(cx, |this, cx| {
                            let idx = this.effective_active_index();
                            if let Some(tab) = this.tabs.get(idx)
                                && let Some(parsed) = this.view_cache.get_log(&tab.document)
                            {
                                let all_refs: Vec<_> = parsed.lines.iter().collect();
                                this.log_page = page_for_line_number(&all_refs, line_1based, 500);
                                this.log_follow = false;
                            }
                            this.set_status(format!("Jumped to log line {line_1based}"));
                            cx.notify();
                        });
                    })),
                    on_toggle_follow: Some(Box::new(move |_ev, _w, cx| {
                        e_lfol.update(cx, |this, cx| this.toggle_log_follow(cx));
                    })),
                    on_toggle_wrap: Some(Box::new(move |_ev, _w, cx| {
                        e_lwrp.update(cx, |this, cx| {
                            this.log_wrap = !this.log_wrap;
                            cx.notify();
                        });
                    })),
                    on_toggle_regex: Some(Box::new(move |_ev, _w, cx| {
                        e_lreg.update(cx, |this, cx| {
                            this.log_filter_spec.use_regex = !this.log_filter_spec.use_regex;
                            this.log_page = 0;
                            cx.notify();
                        });
                    })),
                    on_toggle_case: Some(Box::new(move |_ev, _w, cx| {
                        e_lcas.update(cx, |this, cx| {
                            this.log_filter_spec.case_sensitive =
                                !this.log_filter_spec.case_sensitive;
                            this.log_page = 0;
                            cx.notify();
                        });
                    })),
                    on_toggle_structured_json: Some(Box::new(move |_ev, _w, cx| {
                        e_lsj.update(cx, |this, cx| {
                            this.log_structured_json = !this.log_structured_json;
                            cx.notify();
                        });
                    })),
                    on_focus_include: Some(Box::new(move |_ev, _w, cx| {
                        e_lfi.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::LogIncludeFilter);
                            this.log_filter_cursor = this.log_filter_spec.include.chars().count();
                            cx.notify();
                        });
                    })),
                    on_focus_exclude: Some(Box::new(move |_ev, _w, cx| {
                        e_lfe.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::LogExcludeFilter);
                            this.log_filter_cursor = this.log_filter_spec.exclude.chars().count();
                            cx.notify();
                        });
                    })),
                    on_clear_filters: Some(Box::new(move |_ev, _w, cx| {
                        e_lclr.update(cx, |this, cx| {
                            this.log_filter_spec.include.clear();
                            this.log_filter_spec.exclude.clear();
                            this.log_filter_spec.levels = LogLevelMask::default();
                            this.log_page = 0;
                            cx.notify();
                        });
                    })),
                },
                sqlite: SqliteViewCallbacks {
                    on_select_table: Some(Box::new(move |table, _w, cx| {
                        e_sqlt.update(cx, |this, cx| {
                            this.sqlite_table = Some(table);
                            this.sqlite_page = 0;
                            this.sqlite_show_schema = false;
                            this.sqlite_show_query_results = false;
                            cx.notify();
                        });
                    })),
                    on_page: Some(Box::new(move |page, _w, cx| {
                        e_sqlp.update(cx, |this, cx| {
                            this.sqlite_page = page;
                            cx.notify();
                        });
                    })),
                    on_sort: Some(Box::new(move |sort, _w, cx| {
                        e_sqls.update(cx, |this, cx| {
                            match sort {
                                Some((col, asc)) => {
                                    this.sqlite_table_query.sort_col = Some(col);
                                    this.sqlite_table_query.sort_asc = asc;
                                }
                                None => {
                                    this.sqlite_table_query.sort_col = None;
                                }
                            }
                            this.sqlite_page = 0;
                            cx.notify();
                        });
                    })),
                    on_focus_filter: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::SqliteTableFilter);
                            this.sqlite_input_cursor =
                                this.sqlite_table_query.filter_text.chars().count();
                            cx.notify();
                        });
                    })),
                    on_clear_filter: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlcf.update(cx, |this, cx| {
                            this.sqlite_table_query.filter_text.clear();
                            this.sqlite_page = 0;
                            cx.notify();
                        });
                    })),
                    on_toggle_fast_count: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlfc.update(cx, |this, cx| {
                            this.sqlite_table_query.skip_exact_count =
                                !this.sqlite_table_query.skip_exact_count;
                            cx.notify();
                        });
                    })),
                    on_toggle_schema: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlsc.update(cx, |this, cx| {
                            this.sqlite_show_schema = !this.sqlite_show_schema;
                            if this.sqlite_show_schema {
                                this.sqlite_show_query_results = false;
                            }
                            cx.notify();
                        });
                    })),
                    on_focus_sql_query: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlfq.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::SqliteSqlQuery);
                            this.sqlite_input_cursor = this.sqlite_sql_query.chars().count();
                            cx.notify();
                        });
                    })),
                    on_run_sql_query: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlrq.update(cx, |this, cx| this.run_sqlite_query(cx));
                    })),
                    on_clear_sql_query: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlcq.update(cx, |this, cx| {
                            this.sqlite_sql_query.clear();
                            this.sqlite_show_query_results = false;
                            cx.notify();
                        });
                    })),
                    on_select_cell: Some(Box::new(move |r, c, _w, cx| {
                        e_sqlsel.update(cx, |this, cx| {
                            this.sqlite_selected_cell = Some((r, c));
                            cx.notify();
                        });
                    })),
                    on_copy_cell: Some(Box::new(move |val, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                        e_sqlcc.update(cx, |this, cx| {
                            this.set_status("Copied SQLite cell");
                            cx.notify();
                        });
                    })),
                    on_open_blob_hex: Some(Box::new(move |table, row_off, col, _w, cx| {
                        e_sqlb.update(cx, |this, cx| {
                            this.open_sqlite_blob_in_hex(&table, row_off, &col, cx);
                        });
                    })),
                    on_export_csv: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlec.update(cx, |this, cx| {
                            this.export_active_sqlite(SqliteExportFormat::Csv, cx);
                        });
                    })),
                    on_export_json: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlej.update(cx, |this, cx| {
                            this.export_active_sqlite(SqliteExportFormat::Json, cx);
                        });
                    })),
                    on_export_markdown: Some(Box::new(move |_ev, _w, cx| {
                        e_sqlem.update(cx, |this, cx| {
                            this.export_active_sqlite(SqliteExportFormat::Markdown, cx);
                        });
                    })),
                },
                markdown: MarkdownViewCallbacks {
                    on_open_url: Box::new(move |url, _w, cx| {
                        e_url.update(cx, |this, cx| this.open_external_url(&url, cx));
                    }),
                    on_toggle_task: Box::new(move |line_idx, _w, cx| {
                        e_mdtask.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut()
                                && !tab.document.read_only
                                && let Some(updated) =
                                    toggle_markdown_task(&tab.document.text, line_idx)
                            {
                                tab.document.push_undo_kind(EditKind::Other);
                                tab.document.set_text(updated);
                                this.save_active_recovery();
                                cx.notify();
                            }
                        });
                    }),
                    on_jump_to_line: Box::new(move |line_0based, _w, cx| {
                        e_mdjmp.update(cx, |this, cx| {
                            this.jump_to_line_col(line_0based + 1, 1, cx);
                        });
                    }),
                    on_copy_code: Box::new(move |code, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code));
                        e_mdcopy.update(cx, |this, cx| {
                            this.set_status("Copied code block");
                            cx.notify();
                        });
                    }),
                    on_export_html: Box::new(move |_ev, _w, cx| {
                        e_mdhtml.update(cx, |this, cx| this.export_active_markdown_html(cx));
                    }),
                    on_toggle_toc: Box::new(move |_ev, _w, cx| {
                        e_mdtoc.update(cx, |this, cx| {
                            this.md_show_toc = !this.md_show_toc;
                            cx.notify();
                        });
                    }),
                    on_toggle_frontmatter: Box::new(move |_ev, _w, cx| {
                        e_mdfm.update(cx, |this, cx| {
                            this.md_frontmatter_expanded = !this.md_frontmatter_expanded;
                            cx.notify();
                        });
                    }),
                },
                structured: StructuredViewCallbacks {
                    on_pretty_format: Box::new(move |_ev, _w, cx| {
                        e_sfmt.update(cx, |this, cx| this.format_active_document(cx));
                    }),
                    on_jump_to_error: Box::new(move |line, col, _w, cx| {
                        e_sjmp.update(cx, |this, cx| this.jump_to_line_col(line, col, cx));
                    }),
                    on_toggle_path: Box::new(move |path, _w, cx| {
                        e_stog.update(cx, |this, cx| {
                            if !this.structured_collapsed.remove(&path) {
                                this.structured_collapsed.insert(path);
                            }
                            cx.notify();
                        });
                    }),
                    on_expand_all: Box::new(move |_ev, _w, cx| {
                        e_sexp.update(cx, |this, cx| {
                            this.structured_collapsed.clear();
                            cx.notify();
                        });
                    }),
                    on_collapse_all: Box::new(move |paths, _w, cx| {
                        e_scol.update(cx, |this, cx| {
                            this.structured_collapsed = paths.into_iter().collect();
                            cx.notify();
                        });
                    }),
                    on_copy_path: Box::new(move |path, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                        e_scp.update(cx, |this, cx| {
                            this.set_status(format!("Copied path: {path}"));
                            cx.notify();
                        });
                    }),
                    on_copy_value: Box::new(move |val, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                        e_scv.update(cx, |this, cx| {
                            this.set_status("Copied value");
                            cx.notify();
                        });
                    }),
                    on_focus_filter: Box::new(move |_ev, _w, cx| {
                        e_sff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::StructuredFilter);
                            this.structured_query_cursor = this.structured_query.chars().count();
                            cx.notify();
                        });
                    }),
                    on_clear_filter: Box::new(move |_ev, _w, cx| {
                        e_scf.update(cx, |this, cx| {
                            this.structured_query.clear();
                            this.structured_query_cursor = 0;
                            cx.notify();
                        });
                    }),
                    on_convert_format: Box::new(move |target_kind, _w, cx| {
                        e_sconv.update(cx, |this, cx| {
                            this.convert_active_structured(target_kind, cx);
                        });
                    }),
                },
                hex: HexViewCallbacks {
                    on_prev_page: Box::new(move |_ev, _w, cx| {
                        e_hp.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut() {
                                tab.document.hex_page = tab.document.hex_page.saturating_sub(1);
                                cx.notify();
                            }
                        });
                    }),
                    on_next_page: Box::new(move |_ev, _w, cx| {
                        e_hn.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut() {
                                let byte_len = tab.document.byte_len_u64();
                                let page_bytes =
                                    (DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE) as u64;
                                let max_page =
                                    byte_len.div_ceil(page_bytes).max(1).saturating_sub(1) as usize;
                                tab.document.hex_page =
                                    tab.document.hex_page.saturating_add(1).min(max_page);
                                cx.notify();
                            }
                        });
                    }),
                    on_select_offset: Box::new(move |offset, _w, cx| {
                        e_hsel.update(cx, |this, cx| {
                            this.hex_selected_offset = offset;
                            cx.notify();
                        });
                    }),
                    on_search_prev: Box::new(move |_ev, _w, cx| {
                        e_hsp.update(cx, |this, cx| this.run_hex_search(true, cx));
                    }),
                    on_search_next: Box::new(move |_ev, _w, cx| {
                        e_hsn.update(cx, |this, cx| this.run_hex_search(false, cx));
                    }),
                    on_focus_search: Box::new(move |_ev, _w, cx| {
                        e_hfs.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::HexSearch);
                            this.hex_search_cursor = this.hex_search_query.chars().count();
                            cx.notify();
                        });
                    }),
                    on_clear_search: Box::new(move |_ev, _w, cx| {
                        e_hcs.update(cx, |this, cx| {
                            this.hex_search_query.clear();
                            this.hex_search_cursor = 0;
                            this.hex_search_match_offset = None;
                            this.hex_search_match_len = 0;
                            cx.notify();
                        });
                    }),
                    on_toggle_mode: Box::new(move |mode, _w, cx| {
                        e_hm.update(cx, |this, cx| {
                            this.hex_mode = mode;
                            cx.notify();
                        });
                    }),
                    on_toggle_endian: Box::new(move |endian, _w, cx| {
                        e_he.update(cx, |this, cx| {
                            this.hex_endianness = endian;
                            cx.notify();
                        });
                    }),
                    on_copy_as: Box::new(move |fmt, text, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        e_hca.update(cx, |this, cx| {
                            let label = match fmt {
                                HexCopyFormat::HexString => "Hex string",
                                HexCopyFormat::CArray => "C array",
                                HexCopyFormat::Base64 => "Base64",
                            };
                            this.set_status(format!("Copied bytes as {label}"));
                            cx.notify();
                        });
                    }),
                    on_jump_to_offset: Box::new(move |off, _w, cx| {
                        e_hj.update(cx, |this, cx| {
                            let page_bytes = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;
                            if let Some(tab) = this.active_tab_mut() {
                                tab.document.hex_page = off / page_bytes;
                            }
                            this.hex_selected_offset = off;
                            this.hex_mode = HexViewMode::Hex;
                            cx.notify();
                        });
                    }),
                },
                archive: ArchiveViewCallbacks {
                    on_open_entry: Box::new(move |entry, _w, cx| {
                        e_arc.update(cx, |this, cx| this.open_archive_entry(&entry, cx));
                    }),
                    on_extract_entry: Box::new(move |entry, _w, cx| {
                        e_arcex.update(cx, |this, cx| {
                            this.extract_archive_entry_dialog(&entry, cx);
                        });
                    }),
                    on_extract_all: Box::new(move |_ev, _w, cx| {
                        e_arcea.update(cx, |this, cx| this.extract_archive_all_dialog(cx));
                    }),
                    on_sort: Box::new(move |sort_by, asc, _w, cx| {
                        e_arcs.update(cx, |this, cx| {
                            this.archive_sort_by = sort_by;
                            this.archive_sort_asc = asc;
                            cx.notify();
                        });
                    }),
                    on_focus_filter: Box::new(move |_ev, _w, cx| {
                        e_arcff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::ArchiveFilter);
                            this.archive_query_cursor = this.archive_query.chars().count();
                            cx.notify();
                        });
                    }),
                    on_clear_filter: Box::new(move |_ev, _w, cx| {
                        e_arccf.update(cx, |this, cx| {
                            this.archive_query.clear();
                            this.archive_query_cursor = 0;
                            cx.notify();
                        });
                    }),
                },
                image: ImageViewCallbacks {
                    on_zoom: Box::new(move |zoom, _w, cx| {
                        e_iz.update(cx, |this, cx| {
                            this.image_zoom = zoom;
                            cx.notify();
                        });
                    }),
                    on_toggle_metadata: Box::new(move |_ev, _w, cx| {
                        e_im.update(cx, |this, cx| {
                            this.image_show_metadata = !this.image_show_metadata;
                            cx.notify();
                        });
                    }),
                    on_toggle_checkerboard: Box::new(move |_ev, _w, cx| {
                        e_ic.update(cx, |this, cx| {
                            this.image_show_checkerboard = !this.image_show_checkerboard;
                            cx.notify();
                        });
                    }),
                },
                diff: DiffViewCallbacks {
                    on_toggle_layout: Box::new(move |layout, _w, cx| {
                        e_dl.update(cx, |this, cx| {
                            this.diff_layout = layout;
                            cx.notify();
                        });
                    }),
                    on_toggle_semantic: Box::new(move |_ev, _w, cx| {
                        e_ds.update(cx, |this, cx| this.toggle_semantic_diff(cx));
                    }),
                    on_prev_hunk: Box::new(move |_ev, _w, cx| {
                        e_dp.update(cx, |this, cx| this.step_diff_hunk(-1, cx));
                    }),
                    on_next_hunk: Box::new(move |_ev, _w, cx| {
                        e_dn.update(cx, |this, cx| this.step_diff_hunk(1, cx));
                    }),
                    on_copy_patch: Box::new(move |patch, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(patch));
                        e_dc.update(cx, |this, cx| {
                            this.set_status("Copied unified diff patch");
                            cx.notify();
                        });
                    }),
                },
                spreadsheet: SpreadsheetViewCallbacks {
                    on_select_sheet: Box::new(move |idx, _w, cx| {
                        e_shs.update(cx, |this, cx| {
                            this.sheet_index = idx;
                            this.sheet_page = 0;
                            cx.notify();
                        });
                    }),
                    on_sort: Box::new(move |sort, _w, cx| {
                        e_shsrt.update(cx, |this, cx| {
                            this.sheet_sort = sort;
                            this.sheet_page = 0;
                            cx.notify();
                        });
                    }),
                    on_page: Box::new(move |page, _w, cx| {
                        e_shpg.update(cx, |this, cx| {
                            this.sheet_page = page;
                            cx.notify();
                        });
                    }),
                    on_focus_filter: Box::new(move |_ev, _w, cx| {
                        e_shff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::SpreadsheetFilter);
                            this.sheet_filter_cursor = this.sheet_filter.chars().count();
                            cx.notify();
                        });
                    }),
                    on_clear_filter: Box::new(move |_ev, _w, cx| {
                        e_shcf.update(cx, |this, cx| {
                            this.sheet_filter.clear();
                            this.sheet_filter_cursor = 0;
                            this.sheet_page = 0;
                            cx.notify();
                        });
                    }),
                    on_export_csv: Box::new(move |csv, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(csv));
                        e_shec.update(cx, |this, cx| {
                            this.set_status("Copied sheet as CSV");
                            cx.notify();
                        });
                    }),
                    on_export_json: Box::new(move |json, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(json));
                        e_shej.update(cx, |this, cx| {
                            this.set_status("Copied sheet as JSON");
                            cx.notify();
                        });
                    }),
                },
                parquet: ParquetViewCallbacks {
                    on_page: Box::new(move |page, _w, cx| {
                        e_pqp.update(cx, |this, cx| {
                            this.parquet_page = page;
                            cx.notify();
                        });
                    }),
                    on_toggle_schema: Box::new(move |_ev, _w, cx| {
                        e_pqs.update(cx, |this, cx| {
                            this.parquet_show_schema = !this.parquet_show_schema;
                            cx.notify();
                        });
                    }),
                },
                env: EnvViewCallbacks {
                    on_toggle_mask: Box::new(move |_ev, _w, cx| {
                        e_envm.update(cx, |this, cx| {
                            this.env_mask_secrets = !this.env_mask_secrets;
                            cx.notify();
                        });
                    }),
                    on_copy_value: Box::new(move |val, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val));
                        e_envc.update(cx, |this, cx| {
                            this.set_status("Copied env value");
                            cx.notify();
                        });
                    }),
                    on_jump_to_line: Box::new(move |line, _w, cx| {
                        e_envj.update(cx, |this, cx| {
                            this.jump_to_line_col(line, 1, cx);
                        });
                    }),
                },
                certificate: CertificateViewCallbacks {
                    on_copy_fingerprint: Box::new(move |fp, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(fp));
                        e_certc.update(cx, |this, cx| {
                            this.set_status("Copied SHA-256 fingerprint");
                            cx.notify();
                        });
                    }),
                },
                har: HarViewCallbacks {
                    on_select_entry: Box::new(move |idx, _w, cx| {
                        e_hars.update(cx, |this, cx| {
                            this.har_selected_index = Some(idx);
                            cx.notify();
                        });
                    }),
                    on_copy_curl: Box::new(move |curl, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(curl));
                        e_harc.update(cx, |this, cx| {
                            this.set_status("Copied HAR request as cURL");
                            cx.notify();
                        });
                    }),
                    on_focus_filter: Box::new(move |_ev, _w, cx| {
                        e_harff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::HarFilter);
                            this.har_filter_cursor = this.har_filter.chars().count();
                            cx.notify();
                        });
                    }),
                    on_clear_filter: Box::new(move |_ev, _w, cx| {
                        e_harcf.update(cx, |this, cx| {
                            this.har_filter.clear();
                            this.har_filter_cursor = 0;
                            cx.notify();
                        });
                    }),
                },
                notebook: NotebookViewCallbacks {
                    on_copy_code: Box::new(move |code, _w, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(code));
                        e_nbc.update(cx, |this, cx| {
                            this.set_status("Copied notebook cell code");
                            cx.notify();
                        });
                    }),
                },
                svg: SvgViewCallbacks {
                    on_backdrop: Box::new(move |bd, _w, cx| {
                        e_svgb.update(cx, |this, cx| {
                            this.svg_backdrop = bd;
                            cx.notify();
                        });
                    }),
                    on_zoom: Box::new(move |zoom, _w, cx| {
                        e_svgz.update(cx, |this, cx| {
                            this.svg_zoom = zoom;
                            cx.notify();
                        });
                    }),
                },
            },
        )
    }

    fn selected_identifier_word(&self) -> Option<String> {
        let tab = self.active_tab()?;
        let ((sl, sc), (el, ec)) = tab.document.selection_range()?;
        if sl != el || sc >= ec {
            return None;
        }
        let s = Self::line_col_byte_offset(&tab.document.text, sl, sc);
        let e = Self::line_col_byte_offset(&tab.document.text, el, ec);
        let slice = tab.document.text.get(s..e)?.trim();
        if slice.len() >= 2
            && slice.len() <= 64
            && slice
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        {
            Some(slice.to_string())
        } else {
            None
        }
    }
}

impl Render for FilepadApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Track window bounds so resizing/moving persists cleanly on close.
        let win_bounds = window.bounds();
        let rect = [
            f32::from(win_bounds.origin.x),
            f32::from(win_bounds.origin.y),
            f32::from(win_bounds.size.width),
            f32::from(win_bounds.size.height),
        ];
        if rect[2] >= 480.0 && rect[3] >= 320.0 {
            self.last_window_bounds = Some(rect);
        }

        let theme = self.theme;
        let effective_idx = self.effective_active_index();

        // Populate search matches cache ONCE for both Find bar and TextEditor highlights!
        let (cached_hits, cached_trunc, cached_regex_err) = if self
            .active_tab()
            .is_some_and(|t| !t.document.search_query.is_empty())
        {
            self.active_search_matches_cached()
        } else {
            (Vec::new(), false, None)
        };

        let desired_title = self
            .active_tab()
            .map(|t| t.document.window_title())
            .unwrap_or_else(|| "Filepad".to_string());
        if desired_title != self.last_window_title {
            self.last_window_title = desired_title.clone();
            window.set_window_title(&desired_title);
        }

        let is_focused = self.focus_handle.is_focused(window);
        let active_meta = self.active_tab().map(|t| {
            (
                t.document.externally_changed,
                t.document.file_size_warning.clone(),
                t.document.is_streaming && !t.document.kind.is_binary(),
                t.document.is_streaming && !t.document.read_only,
                t.document.is_streaming && t.document.dirty,
                t.document.kind == FileKind::Diff,
                !t.document.bookmarks.is_empty(),
                t.document.search_match_index,
                t.document
                    .selection_range()
                    .map(|(s, e)| selection_char_count(&t.document.text, s, e)),
                t.document.line_count(),
                t.document.byte_len_u64(),
            )
        });
        let (
            externally_changed,
            size_warning,
            streaming_can_edit,
            streaming_editing,
            streaming_dirty,
            diff_active,
            has_bookmarks,
            active_match_idx,
            selection_chars,
            active_line_count,
            active_total_bytes,
        ) = match active_meta {
            Some(m) => (
                m.0,
                m.1,
                m.2,
                m.3,
                m.4,
                m.5,
                m.6,
                m.7,
                m.8.unwrap_or(0),
                m.9,
                m.10,
            ),
            None => (false, None, false, false, false, false, false, 0, 0, 1, 0),
        };

        // 1. Tab Bar (`render_tab_bar_ex` with pin, reorder left/right, disambiguated auto-titles)
        let entity_sel = cx.entity().clone();
        let entity_cls = cx.entity().clone();
        let entity_new = cx.entity().clone();
        let entity_tctx = cx.entity().clone();
        let entity_tml = cx.entity().clone();
        let entity_tmr = cx.entity().clone();
        let entity_tpin = cx.entity().clone();
        let tab_bar = render_tab_bar_ex(
            TabBarProps {
                tabs: &self.tabs,
                active_index: effective_idx,
                theme: &theme,
            },
            move |idx, _window, cx| {
                entity_sel.update(cx, |this, cx| this.select_tab(idx, cx));
            },
            move |idx, _window, cx| {
                entity_cls.update(cx, |this, cx| this.request_close_tab(idx, cx));
            },
            move |_ev, _window, cx| {
                entity_new.update(cx, |this, cx| this.new_tab(cx));
            },
            move |idx, x, y, _window, cx| {
                entity_tctx.update(cx, |this, cx| {
                    this.context_menu = Some((x, y, ContextMenuTarget::Tab(idx)));
                    cx.notify();
                });
            },
            TabBarExtraCallbacks {
                on_move_left: Some(Box::new(move |idx, _w, cx| {
                    entity_tml.update(cx, |this, cx| this.move_tab(idx, -1, cx));
                })),
                on_move_right: Some(Box::new(move |idx, _w, cx| {
                    entity_tmr.update(cx, |this, cx| this.move_tab(idx, 1, cx));
                })),
                on_toggle_pin: Some(Box::new(move |idx, _w, cx| {
                    entity_tpin.update(cx, |this, cx| this.toggle_pin_tab(idx, cx));
                })),
            },
        );

        // 2. Toolbar (`render_toolbar_ex` with Diff, 2-Pane, Bookmarks, Dev Tools, Settings)
        let e_open = cx.entity().clone();
        let e_save = cx.entity().clone();
        let e_undo = cx.entity().clone();
        let e_redo = cx.entity().clone();
        let e_fmt = cx.entity().clone();
        let e_copy = cx.entity().clone();
        let e_wrap = cx.entity().clone();
        let e_side = cx.entity().clone();
        let e_sprev = cx.entity().clone();
        let e_snext = cx.entity().clone();
        let e_sjmp = cx.entity().clone();
        let e_sedit = cx.entity().clone();
        let e_mode = cx.entity().clone();
        let e_tdiff = cx.entity().clone();
        let e_tdev = cx.entity().clone();
        let e_t2p = cx.entity().clone();
        let e_tbmk = cx.entity().clone();
        let e_tset = cx.entity().clone();

        let toolbar = render_toolbar_ex(
            self.active_tab().map(|t| &t.document),
            self.word_wrap,
            self.sidebar_open,
            ToolbarExtraState {
                diff_active,
                dev_drawer_open: self.devtools_open,
                two_pane_split: self.two_pane_split,
                has_bookmarks,
            },
            &theme,
            ToolbarCallbacks {
                on_open: Box::new(move |_ev, _w, cx| {
                    e_open.update(cx, |this, cx| this.open_dialog(cx));
                }),
                on_save: Box::new(move |_ev, _w, cx| {
                    e_save.update(cx, |this, cx| this.save_active(false, cx));
                }),
                on_undo: Box::new(move |_ev, _w, cx| {
                    e_undo.update(cx, |this, cx| this.undo_active(cx));
                }),
                on_redo: Box::new(move |_ev, _w, cx| {
                    e_redo.update(cx, |this, cx| this.redo_active(cx));
                }),
                on_format: Box::new(move |_ev, _w, cx| {
                    e_fmt.update(cx, |this, cx| this.format_active_json(false, cx));
                }),
                on_copy: Box::new(move |_ev, _w, cx| {
                    e_copy.update(cx, |this, cx| this.copy_active_to_clipboard(cx));
                }),
                on_toggle_wrap: Box::new(move |_ev, _w, cx| {
                    e_wrap.update(cx, |this, cx| this.toggle_word_wrap(cx));
                }),
                on_toggle_sidebar: Box::new(move |_ev, _w, cx| {
                    e_side.update(cx, |this, cx| this.toggle_sidebar(cx));
                }),
                on_stream_prev: Box::new(move |_ev, _w, cx| {
                    e_sprev.update(cx, |this, cx| this.stream_step(-1, cx));
                }),
                on_stream_next: Box::new(move |_ev, _w, cx| {
                    e_snext.update(cx, |this, cx| this.stream_step(1, cx));
                }),
                on_stream_jump: Box::new(move |_ev, _w, cx| {
                    e_sjmp.update(cx, |this, cx| this.toggle_jump_offset(cx));
                }),
                on_stream_edit: Box::new(move |_ev, _w, cx| {
                    e_sedit.update(cx, |this, cx| this.toggle_streaming_edit(cx));
                }),
                on_mode: Box::new(move |mode, _w, cx| {
                    e_mode.update(cx, |this, cx| this.set_view_mode(mode, cx));
                }),
            },
            ToolbarExtraCallbacks {
                on_diff: Some(Box::new(move |_ev, _w, cx| {
                    e_tdiff.update(cx, |this, cx| {
                        if this.tabs.len() >= 2 {
                            this.diff_two_tabs(cx);
                        } else {
                            this.diff_with_clipboard(cx);
                        }
                    });
                })),
                on_toggle_dev_drawer: Some(Box::new(move |_ev, _w, cx| {
                    e_tdev.update(cx, |this, cx| this.toggle_devtools_drawer(cx));
                })),
                on_toggle_two_pane_split: Some(Box::new(move |_ev, _w, cx| {
                    e_t2p.update(cx, |this, cx| this.toggle_two_pane_split(cx));
                })),
                on_bookmarks: Some(Box::new(move |_ev, _w, cx| {
                    e_tbmk.update(cx, |this, cx| this.toggle_bookmark_current(cx));
                })),
                on_open_settings: Some(Box::new(move |_ev, _w, cx| {
                    e_tset.update(cx, |this, cx| this.toggle_settings(cx));
                })),
            },
        );

        // 3. Find & Replace Bar (`render_find_bar_ex` with clickable inputs, regex errors, In Sel, Preserve Case, Mark All, All Tabs)
        let find_bar = if self.find_open {
            if let Some(tab) = self.active_tab() {
                let doc = &tab.document;
                let e_case = cx.entity().clone();
                let e_word = cx.entity().clone();
                let e_regex = cx.entity().clone();
                let e_tog_rep = cx.entity().clone();
                let e_rep_one = cx.entity().clone();
                let e_rep_all = cx.entity().clone();
                let e_fif = cx.entity().clone();
                let e_prev = cx.entity().clone();
                let e_next = cx.entity().clone();
                let e_close = cx.entity().clone();
                let e_clear = cx.entity().clone();
                let e_ffind = cx.entity().clone();
                let e_frep = cx.entity().clone();
                let e_insel = cx.entity().clone();
                let e_pcase = cx.entity().clone();
                let e_mark = cx.entity().clone();
                let e_atabs = cx.entity().clone();

                Some(render_find_bar_ex(
                    FindBarState {
                        query: &doc.search_query,
                        query_cursor: self.find_query_cursor.min(doc.search_query.chars().count()),
                        case_sensitive: doc.search_case_sensitive,
                        whole_word: self.search_whole_word,
                        use_regex: self.search_use_regex,
                        replace_open: self.replace_open,
                        replace_text: &self.replace_text,
                        replace_cursor: self.replace_cursor.min(self.replace_text.chars().count()),
                        active_input_is_replace: self.active_input_is_replace,
                        match_index: doc
                            .search_match_index
                            .min(cached_hits.len().saturating_sub(1)),
                        match_count: cached_hits.len(),
                        theme: &theme,
                    },
                    FindBarExtra {
                        regex_error: cached_regex_err.as_deref(),
                        truncated: cached_trunc,
                        find_in_selection: self.search_in_selection,
                        preserve_case: self.search_preserve_case,
                        search_all_tabs: self.search_all_tabs,
                    },
                    FindBarCallbacks {
                        on_toggle_case: Box::new(move |_ev, _w, cx| {
                            e_case.update(cx, |this, cx| {
                                if let Some(tab) = this.active_tab_mut() {
                                    tab.document.search_case_sensitive =
                                        !tab.document.search_case_sensitive;
                                    tab.document.search_match_index = 0;
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_whole_word: Box::new(move |_ev, _w, cx| {
                            e_word.update(cx, |this, cx| {
                                this.search_whole_word = !this.search_whole_word;
                                if let Some(tab) = this.active_tab_mut() {
                                    tab.document.search_match_index = 0;
                                }
                                cx.notify();
                            });
                        }),
                        on_toggle_regex: Box::new(move |_ev, _w, cx| {
                            e_regex.update(cx, |this, cx| {
                                this.search_use_regex = !this.search_use_regex;
                                if let Some(tab) = this.active_tab_mut() {
                                    tab.document.search_match_index = 0;
                                }
                                cx.notify();
                            });
                        }),
                        on_toggle_replace: Box::new(move |_ev, _w, cx| {
                            e_tog_rep.update(cx, |this, cx| {
                                this.replace_open = !this.replace_open;
                                if !this.replace_open {
                                    this.active_input_is_replace = false;
                                }
                                cx.notify();
                            });
                        }),
                        on_replace_one: Box::new(move |_ev, _w, cx| {
                            e_rep_one.update(cx, |this, cx| this.replace_one_match(cx));
                        }),
                        on_replace_all: Box::new(move |_ev, _w, cx| {
                            e_rep_all.update(cx, |this, cx| this.replace_all_matches(cx));
                        }),
                        on_open_find_in_files: Box::new(move |_ev, _w, cx| {
                            e_fif.update(cx, |this, cx| {
                                this.find_in_files_all_tabs = false;
                                this.open_find_in_files(cx);
                            });
                        }),
                        on_prev: Box::new(move |_ev, _w, cx| {
                            e_prev.update(cx, |this, cx| this.jump_search_match(-1, cx));
                        }),
                        on_next: Box::new(move |_ev, _w, cx| {
                            e_next.update(cx, |this, cx| this.jump_search_match(1, cx));
                        }),
                        on_close: Box::new(move |_ev, _w, cx| {
                            e_close.update(cx, |this, cx| {
                                this.find_open = false;
                                cx.notify();
                            });
                        }),
                        on_clear: Box::new(move |_ev, _w, cx| {
                            e_clear.update(cx, |this, cx| {
                                if let Some(tab) = this.active_tab_mut() {
                                    tab.document.search_query.clear();
                                    tab.document.search_match_index = 0;
                                }
                                this.find_query_cursor = 0;
                                cx.notify();
                            });
                        }),
                    },
                    FindBarExtraCallbacks {
                        on_focus_find: Some(Box::new(move |pos, _w, cx| {
                            e_ffind.update(cx, |this, cx| {
                                this.active_input_is_replace = false;
                                this.input_select_all = false;
                                if let Some(c) = pos {
                                    this.find_query_cursor = c;
                                }
                                cx.notify();
                            });
                        })),
                        on_focus_replace: Some(Box::new(move |pos, _w, cx| {
                            e_frep.update(cx, |this, cx| {
                                this.active_input_is_replace = true;
                                this.input_select_all = false;
                                if let Some(c) = pos {
                                    this.replace_cursor = c;
                                }
                                cx.notify();
                            });
                        })),
                        on_toggle_in_selection: Some(Box::new(move |_ev, _w, cx| {
                            e_insel.update(cx, |this, cx| {
                                this.search_in_selection = !this.search_in_selection;
                                cx.notify();
                            });
                        })),
                        on_toggle_preserve_case: Some(Box::new(move |_ev, _w, cx| {
                            e_pcase.update(cx, |this, cx| {
                                this.search_preserve_case = !this.search_preserve_case;
                                cx.notify();
                            });
                        })),
                        on_mark_all_matches: Some(Box::new(move |_ev, _w, cx| {
                            e_mark.update(cx, |this, cx| this.mark_all_search_matches(cx));
                        })),
                        on_toggle_all_tabs: Some(Box::new(move |_ev, _w, cx| {
                            e_atabs.update(cx, |this, cx| {
                                this.search_all_tabs = !this.search_all_tabs;
                                if let Some(q) = this
                                    .active_tab()
                                    .map(|t| t.document.search_query.clone())
                                    .filter(|s| !s.is_empty())
                                {
                                    this.find_in_files_query = q;
                                    this.find_in_files_cursor =
                                        this.find_in_files_query.chars().count();
                                }
                                this.find_in_files_all_tabs = true;
                                this.open_find_in_files(cx);
                                this.run_find_in_files(cx);
                            });
                        })),
                    },
                ))
            } else {
                None
            }
        } else {
            None
        };

        // 4. Main Content Area (Welcome OR 1-Pane Document OR 2-Pane Side-by-Side Tab Split with Cross-Pane Smart Highlight!)
        let smart_token = self.selected_identifier_word();
        let search_slice = if !cached_hits.is_empty() {
            Some((
                cached_hits.as_slice(),
                active_match_idx.min(cached_hits.len().saturating_sub(1)),
            ))
        } else {
            None
        };

        let content = if !self.tabs.is_empty() {
            if self.two_pane_split
                && let Some(sec_idx) = self.secondary_tab_index
                && sec_idx < self.tabs.len()
            {
                let primary_focused = is_focused && !self.active_pane_is_secondary;
                let secondary_focused = is_focused && self.active_pane_is_secondary;
                let left_el = self.render_pane_for_tab(
                    self.active_index,
                    primary_focused,
                    smart_token.as_deref(),
                    if !self.active_pane_is_secondary {
                        search_slice
                    } else {
                        None
                    },
                    &theme,
                    window,
                    cx,
                );
                let right_el = self.render_pane_for_tab(
                    sec_idx,
                    secondary_focused,
                    smart_token.as_deref(),
                    if self.active_pane_is_secondary {
                        search_slice
                    } else {
                        None
                    },
                    &theme,
                    window,
                    cx,
                );
                let e_p1 = cx.entity().clone();
                let e_p2 = cx.entity().clone();
                let e_2pr = cx.entity().clone();
                let e_2pd = cx.entity().clone();

                let left_wrap = div()
                    .id("two-pane-left")
                    .size_full()
                    .border_t_2()
                    .border_color(if !self.active_pane_is_secondary {
                        theme.accent
                    } else {
                        theme.border_subtle
                    })
                    .on_mouse_down(MouseButton::Left, move |_ev, _w, cx| {
                        e_p1.update(cx, |this, cx| {
                            if this.active_pane_is_secondary {
                                this.active_pane_is_secondary = false;
                                cx.notify();
                            }
                        });
                    })
                    .child(left_el)
                    .into_any_element();

                let right_wrap = div()
                    .id("two-pane-right")
                    .size_full()
                    .border_t_2()
                    .border_color(if self.active_pane_is_secondary {
                        theme.accent
                    } else {
                        theme.border_subtle
                    })
                    .on_mouse_down(MouseButton::Left, move |_ev, _w, cx| {
                        e_p2.update(cx, |this, cx| {
                            if !this.active_pane_is_secondary {
                                this.active_pane_is_secondary = true;
                                cx.notify();
                            }
                        });
                    })
                    .child(right_el)
                    .into_any_element();

                render_resizable_split_panes(
                    "two-pane-split",
                    left_wrap,
                    right_wrap,
                    self.two_pane_ratio,
                    self.is_dragging_two_pane,
                    &theme,
                    Box::new(move |ratio, _w, cx| {
                        e_2pr.update(cx, |this, cx| {
                            this.two_pane_ratio = ratio.clamp(0.2, 0.8);
                            cx.notify();
                        });
                    }),
                    Box::new(move |dragging, _w, cx| {
                        e_2pd.update(cx, |this, cx| {
                            this.is_dragging_two_pane = dragging;
                            cx.notify();
                        });
                    }),
                )
            } else {
                self.render_pane_for_tab(
                    self.active_index,
                    is_focused,
                    smart_token.as_deref(),
                    search_slice,
                    &theme,
                    window,
                    cx,
                )
            }
        } else {
            let e_wnew = cx.entity().clone();
            let e_wopen = cx.entity().clone();
            let e_wrec = cx.entity().clone();
            render_welcome(
                &theme,
                &self.recent_files,
                self.recovered_count,
                move |_ev, _w, cx| {
                    e_wnew.update(cx, |this, cx| this.new_tab(cx));
                },
                move |_ev, _w, cx| {
                    e_wopen.update(cx, |this, cx| this.open_dialog(cx));
                },
                move |path, _w, cx| {
                    e_wrec.update(cx, |this, cx| {
                        this.open_path_inner(&path, true);
                        this.sync_file_watcher();
                        cx.notify();
                    });
                },
            )
        };

        // 5. Collapsible Folder Tree Sidebar (`render_sidebar_ex`)
        let sidebar_el = if self.sidebar_open {
            let active_path = self.active_tab().and_then(|t| t.document.path.as_deref());
            let e_sopen = cx.entity().clone();
            let e_scls = cx.entity().clone();
            let e_sdir = cx.entity().clone();
            let e_sfld = cx.entity().clone();
            let e_sref = cx.entity().clone();
            let e_sff = cx.entity().clone();
            let e_scf = cx.entity().clone();

            Some(render_sidebar_ex(
                self.sidebar_root.as_deref(),
                &self.sidebar_files,
                active_path,
                SidebarState {
                    collapsed_dirs: Some(&self.sidebar_collapsed_dirs),
                    filter_query: &self.sidebar_filter,
                    filter_cursor: self.sidebar_filter_cursor,
                    filter_focused: self.active_viewer_input
                        == Some(ActiveViewerInput::SidebarFilter),
                },
                &theme,
                move |path, _w, cx| {
                    e_sopen.update(cx, |this, cx| {
                        this.open_path_inner(&path, true);
                        this.sync_file_watcher();
                        cx.notify();
                    });
                },
                move |_ev, _w, cx| {
                    e_scls.update(cx, |this, cx| this.toggle_sidebar(cx));
                },
                SidebarExtraCallbacks {
                    on_toggle_dir: Some(Box::new(move |dir, _w, cx| {
                        e_sdir.update(cx, |this, cx| {
                            if !this.sidebar_collapsed_dirs.remove(&dir) {
                                this.sidebar_collapsed_dirs.insert(dir);
                            }
                            cx.notify();
                        });
                    })),
                    on_open_folder: Some(Box::new(move |_ev, _w, cx| {
                        e_sfld.update(cx, |this, cx| this.open_folder_dialog(cx));
                    })),
                    on_refresh: Some(Box::new(move |_ev, _w, cx| {
                        e_sref.update(cx, |this, cx| {
                            this.refresh_sidebar_files_async(cx);
                            this.set_status("Refreshed folder tree");
                            cx.notify();
                        });
                    })),
                    on_focus_filter: Some(Box::new(move |_ev, _w, cx| {
                        e_sff.update(cx, |this, cx| {
                            this.active_viewer_input = Some(ActiveViewerInput::SidebarFilter);
                            this.sidebar_filter_cursor = this.sidebar_filter.chars().count();
                            cx.notify();
                        });
                    })),
                    on_clear_filter: Some(Box::new(move |_ev, _w, cx| {
                        e_scf.update(cx, |this, cx| {
                            this.sidebar_filter.clear();
                            this.sidebar_filter_cursor = 0;
                            cx.notify();
                        });
                    })),
                },
            ))
        } else {
            None
        };

        // 6. Toggleable Offline Dev Tools Drawer (`render_devtools_drawer`)
        let devtools_el = if self.devtools_open {
            let e_dtab = cx.entity().clone();
            let e_dcp = cx.entity().clone();
            let e_dfoc = cx.entity().clone();
            let e_dcls = cx.entity().clone();
            Some(
                div()
                    .w(px(360.0))
                    .h_full()
                    .flex_shrink_0()
                    .border_l_1()
                    .border_color(theme.border_subtle)
                    .overflow_hidden()
                    .child(render_devtools_drawer(
                        &self.devtools_input,
                        &theme,
                        DevToolsDrawerOptions {
                            active_tab: self.devtools_tab,
                            font_family: self.settings.font_family.as_deref(),
                        },
                        DevToolsDrawerCallbacks {
                            on_select_tab: Box::new(move |tab, _w, cx| {
                                e_dtab.update(cx, |this, cx| {
                                    this.devtools_tab = tab;
                                    cx.notify();
                                });
                            }),
                            on_copy_result: Box::new(move |res, _w, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(res));
                                e_dcp.update(cx, |this, cx| {
                                    this.set_status("Copied Dev Tools result");
                                    cx.notify();
                                });
                            }),
                            on_focus_input: Box::new(move |_ev, _w, cx| {
                                e_dfoc.update(cx, |this, cx| {
                                    this.active_viewer_input =
                                        Some(ActiveViewerInput::DevToolsInput);
                                    this.devtools_input_cursor =
                                        this.devtools_input.chars().count();
                                    cx.notify();
                                });
                            }),
                            on_close: Box::new(move |_ev, _w, cx| {
                                e_dcls.update(cx, |this, cx| {
                                    this.devtools_open = false;
                                    if this.active_viewer_input
                                        == Some(ActiveViewerInput::DevToolsInput)
                                    {
                                        this.active_viewer_input = None;
                                    }
                                    cx.notify();
                                });
                            }),
                        },
                    )),
            )
        } else {
            None
        };

        // 7. Status Bar (`render_status_bar_ex` with Portable badge, REC macro, Watch pill, Dev Tools pill, Settings gear)
        let status_msg = self.active_status_message();
        let e_enc = cx.entity().clone();
        let e_eol = cx.entity().clone();
        let e_kind = cx.entity().clone();
        let e_thm = cx.entity().clone();
        let e_fnd = cx.entity().clone();
        let e_rel = cx.entity().clone();
        let e_sset = cx.entity().clone();
        let e_sdev = cx.entity().clone();
        let e_swat = cx.entity().clone();
        let status_bar = render_status_bar_ex(
            self.active_tab().map(|t| &t.document),
            &theme,
            selection_chars,
            externally_changed,
            status_msg.as_deref(),
            StatusBarExtra {
                watching_disk: self.watching_disk && self.settings.auto_reload_clean_files,
                dev_drawer_open: self.devtools_open,
                macro_recording: self.macro_recorder.is_recording(),
                portable_override: None,
            },
            StatusBarCallbacks {
                on_cycle_encoding: Box::new(move |_ev, _w, cx| {
                    e_enc.update(cx, |this, cx| this.cycle_encoding(cx));
                }),
                on_cycle_line_ending: Box::new(move |_ev, _w, cx| {
                    e_eol.update(cx, |this, cx| this.cycle_line_ending(cx));
                }),
                on_cycle_kind: Box::new(move |_ev, _w, cx| {
                    e_kind.update(cx, |this, cx| this.cycle_file_kind(cx));
                }),
                on_toggle_theme: Box::new(move |_ev, _w, cx| {
                    e_thm.update(cx, |this, cx| this.toggle_theme(cx));
                }),
                on_toggle_find: Box::new(move |_ev, _w, cx| {
                    e_fnd.update(cx, |this, cx| this.toggle_find(cx));
                }),
                on_reload_disk: Box::new(move |_ev, _w, cx| {
                    e_rel.update(cx, |this, cx| this.reload_active_from_disk(cx));
                }),
            },
            StatusBarExtraCallbacks {
                on_open_settings: Some(Box::new(move |_ev, _w, cx| {
                    e_sset.update(cx, |this, cx| this.toggle_settings(cx));
                })),
                on_toggle_dev_drawer: Some(Box::new(move |_ev, _w, cx| {
                    e_sdev.update(cx, |this, cx| this.toggle_devtools_drawer(cx));
                })),
                on_toggle_watch: Some(Box::new(move |_ev, _w, cx| {
                    e_swat.update(cx, |this, cx| {
                        this.settings.auto_reload_clean_files =
                            !this.settings.auto_reload_clean_files;
                        this.persist_settings();
                        this.set_status(if this.settings.auto_reload_clean_files {
                            "Auto live-reload enabled"
                        } else {
                            "Auto live-reload paused"
                        });
                        cx.notify();
                    });
                })),
            },
        );

        // 8. Overlays: Command Palette (`render_command_palette_ex`), Quick Open (`render_quick_open_ex`),
        //    Go to Line, Jump Offset, Find in Files, Settings Modal (`render_settings_modal_ex`),
        //    Context Menu (`render_context_menu_clamped`), Close Confirmation Modal
        let palette_overlay = if self.palette_open {
            let e_psel = cx.entity().clone();
            let e_pcls = cx.entity().clone();
            Some(render_command_palette_ex(
                &self.palette_query,
                self.palette_cursor,
                self.palette_selected,
                &self.palette_mru,
                &theme,
                move |act, _w, cx| {
                    e_psel.update(cx, |this, cx| this.execute_palette_action(act, cx));
                },
                move |_ev, _w, cx| {
                    e_pcls.update(cx, |this, cx| {
                        this.palette_open = false;
                        cx.notify();
                    });
                },
            ))
        } else {
            None
        };

        let quick_open_overlay = if self.quick_open_open {
            let candidates = self.quick_open_candidates();
            let e_qsel = cx.entity().clone();
            let e_qcls = cx.entity().clone();
            Some(render_quick_open_ex(
                &self.quick_open_query,
                self.quick_open_cursor,
                &self.tabs,
                &candidates,
                self.sidebar_root.as_deref(),
                self.quick_open_selected,
                &theme,
                move |entry, target_line, _w, cx| {
                    e_qsel.update(cx, |this, cx| {
                        this.quick_open_open = false;
                        match entry {
                            QuickOpenEntry::OpenTab { tab_index, .. } => {
                                this.select_tab(tab_index, cx);
                            }
                            QuickOpenEntry::File(path) => {
                                this.open_path_inner(&path, true);
                                this.sync_file_watcher();
                            }
                        }
                        if let Some(line) = target_line {
                            this.jump_to_line_col(line, 1, cx);
                        } else {
                            cx.notify();
                        }
                    });
                },
                move |_ev, _w, cx| {
                    e_qcls.update(cx, |this, cx| {
                        this.quick_open_open = false;
                        cx.notify();
                    });
                },
            ))
        } else {
            None
        };

        let goto_overlay = if self.goto_line_open {
            Some(self.render_goto_line_modal(active_line_count, &theme, cx))
        } else {
            None
        };

        let fif_overlay = if self.find_in_files_open {
            Some(self.render_find_in_files_modal(&theme, cx))
        } else {
            None
        };

        let settings_overlay = if self.settings_open {
            let e_fd = cx.entity().clone();
            let e_fi = cx.entity().clone();
            let e_ts = cx.entity().clone();
            let e_sp = cx.entity().clone();
            let e_ww = cx.entity().clone();
            let e_fl = cx.entity().clone();
            let e_ed = cx.entity().clone();
            let e_clr = cx.entity().clone();
            let e_cl = cx.entity().clone();
            let e_eff = cx.entity().clone();
            let e_cff = cx.entity().clone();
            let e_lhd = cx.entity().clone();
            let e_lhi = cx.entity().clone();
            let e_sthm = cx.entity().clone();
            let e_sws = cx.entity().clone();
            let e_sig = cx.entity().clone();
            let e_seol = cx.entity().clone();
            let e_senc = cx.entity().clone();
            let e_strim = cx.entity().clone();
            let e_sfnl = cx.entity().clone();
            let e_sar = cx.entity().clone();
            let e_sstd = cx.entity().clone();
            let e_ssti = cx.entity().clone();
            let e_skbp = cx.entity().clone();
            let e_supd = cx.entity().clone();
            let e_sjson = cx.entity().clone();

            Some(render_settings_modal_ex(
                &self.settings,
                SettingsModalState {
                    editing_diff_tool: self.editing_diff_tool,
                    diff_tool_draft: &self.diff_tool_draft,
                    diff_tool_cursor: self.diff_tool_cursor,
                    editing_font_family: self.editing_font_family,
                    font_family_draft: &self.font_family_draft,
                    font_family_cursor: self.font_family_cursor,
                },
                &theme,
                SettingsModalCallbacks {
                    on_font_dec: Box::new(move |_ev, _w, cx| {
                        e_fd.update(cx, |this, cx| this.zoom_font(-FONT_SIZE_STEP, cx));
                    }),
                    on_font_inc: Box::new(move |_ev, _w, cx| {
                        e_fi.update(cx, |this, cx| this.zoom_font(FONT_SIZE_STEP, cx));
                    }),
                    on_tab_size: Box::new(move |size, _w, cx| {
                        e_ts.update(cx, |this, cx| {
                            this.settings.tab_size = size;
                            this.persist_settings();
                            cx.notify();
                        });
                    }),
                    on_toggle_use_spaces: Box::new(move |_ev, _w, cx| {
                        e_sp.update(cx, |this, cx| {
                            this.settings.use_spaces = !this.settings.use_spaces;
                            this.persist_settings();
                            cx.notify();
                        });
                    }),
                    on_toggle_word_wrap: Box::new(move |_ev, _w, cx| {
                        e_ww.update(cx, |this, cx| this.toggle_word_wrap(cx));
                    }),
                    on_toggle_follow_logs: Box::new(move |_ev, _w, cx| {
                        e_fl.update(cx, |this, cx| {
                            this.settings.follow_logs_default = !this.settings.follow_logs_default;
                            this.log_follow = this.settings.follow_logs_default;
                            this.persist_settings();
                            cx.notify();
                        });
                    }),
                    on_edit_diff_tool: Box::new(move |_ev, _w, cx| {
                        e_ed.update(cx, |this, cx| {
                            this.editing_font_family = false;
                            if this.editing_diff_tool {
                                let trimmed = this.diff_tool_draft.trim().to_string();
                                this.settings.external_diff_tool = if trimmed.is_empty() {
                                    None
                                } else {
                                    Some(trimmed)
                                };
                                this.editing_diff_tool = false;
                                this.persist_settings();
                            } else {
                                this.diff_tool_draft =
                                    this.settings.external_diff_tool.clone().unwrap_or_default();
                                this.diff_tool_cursor = this.diff_tool_draft.chars().count();
                                this.editing_diff_tool = true;
                            }
                            cx.notify();
                        });
                    }),
                    on_clear_diff_tool: Box::new(move |_ev, _w, cx| {
                        e_clr.update(cx, |this, cx| {
                            this.settings.external_diff_tool = None;
                            this.diff_tool_draft.clear();
                            this.diff_tool_cursor = 0;
                            this.editing_diff_tool = false;
                            this.persist_settings();
                            cx.notify();
                        });
                    }),
                    on_close: Box::new(move |_ev, _w, cx| {
                        e_cl.update(cx, |this, cx| {
                            this.settings_open = false;
                            this.editing_diff_tool = false;
                            this.editing_font_family = false;
                            cx.notify();
                        });
                    }),
                },
                SettingsModalExtraCallbacks {
                    on_edit_font_family: Some(Box::new(move |_ev, _w, cx| {
                        e_eff.update(cx, |this, cx| {
                            this.editing_diff_tool = false;
                            if this.editing_font_family {
                                let trimmed = this.font_family_draft.trim().to_string();
                                this.settings.font_family = if trimmed.is_empty() {
                                    None
                                } else {
                                    Some(trimmed)
                                };
                                this.editing_font_family = false;
                                this.persist_settings();
                            } else {
                                this.font_family_draft =
                                    this.settings.font_family.clone().unwrap_or_default();
                                this.font_family_cursor = this.font_family_draft.chars().count();
                                this.editing_font_family = true;
                            }
                            cx.notify();
                        });
                    })),
                    on_clear_font_family: Some(Box::new(move |_ev, _w, cx| {
                        e_cff.update(cx, |this, cx| {
                            this.settings.font_family = None;
                            this.font_family_draft.clear();
                            this.font_family_cursor = 0;
                            this.editing_font_family = false;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_line_height_dec: Some(Box::new(move |_ev, _w, cx| {
                        e_lhd.update(cx, |this, cx| {
                            this.settings.line_height =
                                ((this.settings.line_height - 0.1) * 10.0).round() / 10.0;
                            this.settings.line_height = this.settings.line_height.clamp(1.1, 2.2);
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_line_height_inc: Some(Box::new(move |_ev, _w, cx| {
                        e_lhi.update(cx, |this, cx| {
                            this.settings.line_height =
                                ((this.settings.line_height + 0.1) * 10.0).round() / 10.0;
                            this.settings.line_height = this.settings.line_height.clamp(1.1, 2.2);
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_select_theme: Some(Box::new(move |kind, _w, cx| {
                        e_sthm.update(cx, |this, cx| this.set_theme_kind(kind, cx));
                    })),
                    on_toggle_show_whitespace: Some(Box::new(move |_ev, _w, cx| {
                        e_sws.update(cx, |this, cx| {
                            this.settings.show_whitespace = !this.settings.show_whitespace;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_toggle_show_indent_guides: Some(Box::new(move |_ev, _w, cx| {
                        e_sig.update(cx, |this, cx| {
                            this.settings.show_indent_guides = !this.settings.show_indent_guides;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_select_default_eol: Some(Box::new(move |eol, _w, cx| {
                        e_seol.update(cx, |this, cx| {
                            this.settings.default_eol = eol;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_select_default_encoding: Some(Box::new(move |enc, _w, cx| {
                        e_senc.update(cx, |this, cx| {
                            this.settings.default_encoding = enc;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_toggle_trim_trailing_ws: Some(Box::new(move |_ev, _w, cx| {
                        e_strim.update(cx, |this, cx| {
                            this.settings.trim_trailing_whitespace_on_save =
                                !this.settings.trim_trailing_whitespace_on_save;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_toggle_ensure_final_newline: Some(Box::new(move |_ev, _w, cx| {
                        e_sfnl.update(cx, |this, cx| {
                            this.settings.ensure_final_newline =
                                !this.settings.ensure_final_newline;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_toggle_auto_reload_clean: Some(Box::new(move |_ev, _w, cx| {
                        e_sar.update(cx, |this, cx| {
                            this.settings.auto_reload_clean_files =
                                !this.settings.auto_reload_clean_files;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_streaming_threshold_dec: Some(Box::new(move |_ev, _w, cx| {
                        e_sstd.update(cx, |this, cx| {
                            this.settings.streaming_threshold_mb = this
                                .settings
                                .streaming_threshold_mb
                                .saturating_sub(4)
                                .max(4);
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_streaming_threshold_inc: Some(Box::new(move |_ev, _w, cx| {
                        e_ssti.update(cx, |this, cx| {
                            this.settings.streaming_threshold_mb =
                                (this.settings.streaming_threshold_mb + 4).min(256);
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_select_keybinding_preset: Some(Box::new(move |preset, _w, cx| {
                        e_skbp.update(cx, |this, cx| {
                            this.settings.keybinding_preset = preset;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_toggle_check_updates: Some(Box::new(move |_ev, _w, cx| {
                        e_supd.update(cx, |this, cx| {
                            this.settings.check_updates_opt_in =
                                !this.settings.check_updates_opt_in;
                            this.persist_settings();
                            cx.notify();
                        });
                    })),
                    on_open_settings_json: Some(Box::new(move |_ev, _w, cx| {
                        e_sjson.update(cx, |this, cx| this.open_settings_json(cx));
                    })),
                },
            ))
        } else {
            None
        };

        let ctx_overlay = self.context_menu.map(|(x, y, target)| {
            let has_path = match target {
                ContextMenuTarget::Editor => {
                    self.active_tab().is_some_and(|t| t.document.path.is_some())
                }
                ContextMenuTarget::Tab(i) => {
                    self.tabs.get(i).is_some_and(|t| t.document.path.is_some())
                }
            };
            let writable = self.active_tab().is_some_and(|t| !t.document.read_only);
            let is_pinned = match target {
                ContextMenuTarget::Tab(i) => self.tabs.get(i).is_some_and(|t| t.document.pinned),
                ContextMenuTarget::Editor => false,
            };
            let items: Vec<ContextMenuItem> = match target {
                ContextMenuTarget::Editor => vec![
                    ContextMenuItem {
                        id: "cut",
                        label: "Cut",
                        shortcut: "Ctrl+X",
                        enabled: writable,
                    },
                    ContextMenuItem {
                        id: "copy",
                        label: "Copy",
                        shortcut: "Ctrl+C",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "paste",
                        label: "Paste",
                        shortcut: "Ctrl+V",
                        enabled: writable,
                    },
                    ContextMenuItem {
                        id: "select_all",
                        label: "Select All",
                        shortcut: "Ctrl+A",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "duplicate",
                        label: "Duplicate Line",
                        shortcut: "Ctrl+Shift+D",
                        enabled: writable,
                    },
                    ContextMenuItem {
                        id: "comment",
                        label: "Toggle Comment",
                        shortcut: "Ctrl+/",
                        enabled: writable,
                    },
                    ContextMenuItem {
                        id: "bookmark",
                        label: "Toggle Bookmark",
                        shortcut: "Ctrl+F2",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "devtools",
                        label: "Inspect in Dev Tools",
                        shortcut: "Ctrl+Shift+J",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "format",
                        label: "Format Document",
                        shortcut: "",
                        enabled: writable,
                    },
                    ContextMenuItem {
                        id: "diff_disk",
                        label: "Diff vs Disk",
                        shortcut: "",
                        enabled: has_path,
                    },
                    ContextMenuItem {
                        id: "diff_clip",
                        label: "Diff with Clipboard",
                        shortcut: "",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "copy_path",
                        label: "Copy Path",
                        shortcut: "",
                        enabled: has_path,
                    },
                    ContextMenuItem {
                        id: "reveal",
                        label: "Reveal in File Manager",
                        shortcut: "",
                        enabled: has_path,
                    },
                    ContextMenuItem {
                        id: "diff",
                        label: "Compare External Diff",
                        shortcut: "",
                        enabled: has_path,
                    },
                ],
                ContextMenuTarget::Tab(i) => vec![
                    ContextMenuItem {
                        id: "pin",
                        label: if is_pinned { "Unpin Tab" } else { "Pin Tab" },
                        shortcut: "",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "duplicate",
                        label: "Duplicate Tab",
                        shortcut: "",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "move_window",
                        label: "Move Tab to New Window",
                        shortcut: "",
                        enabled: true,
                    },
                    ContextMenuItem {
                        id: "close",
                        label: "Close",
                        shortcut: "Ctrl+W",
                        enabled: !is_pinned,
                    },
                    ContextMenuItem {
                        id: "close_others",
                        label: "Close Others",
                        shortcut: "",
                        enabled: self.tabs.len() > 1,
                    },
                    ContextMenuItem {
                        id: "close_right",
                        label: "Close Tabs to the Right",
                        shortcut: "",
                        enabled: i + 1 < self.tabs.len(),
                    },
                    ContextMenuItem {
                        id: "copy_path",
                        label: "Copy Path",
                        shortcut: "",
                        enabled: has_path,
                    },
                    ContextMenuItem {
                        id: "reveal",
                        label: "Reveal in File Manager",
                        shortcut: "",
                        enabled: has_path,
                    },
                ],
            };
            let e_csel = cx.entity().clone();
            let e_ccls = cx.entity().clone();
            render_context_menu_clamped(
                x,
                y,
                rect[2],
                rect[3],
                &items,
                &theme,
                move |id, _w, cx| {
                    e_csel.update(cx, |this, cx| {
                        this.execute_context_menu_action(target, id, cx);
                    });
                },
                move |_ev, _w, cx| {
                    e_ccls.update(cx, |this, cx| {
                        this.context_menu = None;
                        cx.notify();
                    });
                },
            )
        });

        let close_modal = self.pending_close_action.and_then(|action| {
            let label = match action {
                PendingCloseAction::Tab(idx) => self.tabs.get(idx)?.document.display_title(),
                PendingCloseAction::Window => {
                    let count = self
                        .tabs
                        .iter()
                        .filter(|t| t.document.dirty && t.document.scratchpad_id.is_none())
                        .count();
                    format!("{count} unsaved file(s)")
                }
            };
            let e_save = cx.entity().clone();
            let e_disc = cx.entity().clone();
            let e_canc = cx.entity().clone();
            Some(render_close_confirm_modal(
                &label,
                &theme,
                move |_ev, window, cx| {
                    e_save.update(cx, |this, cx| match action {
                        PendingCloseAction::Tab(idx) => {
                            if this.save_tab(idx, false, cx) {
                                this.close_tab(idx, cx);
                            }
                        }
                        PendingCloseAction::Window => {
                            let dirty_indices: Vec<usize> = this
                                .tabs
                                .iter()
                                .enumerate()
                                .filter(|(_, t)| {
                                    t.document.dirty && t.document.scratchpad_id.is_none()
                                })
                                .map(|(i, _)| i)
                                .collect();
                            let mut all_saved = true;
                            for i in dirty_indices {
                                if !this.save_tab(i, false, cx) {
                                    all_saved = false;
                                    break;
                                }
                            }
                            this.pending_close_action = None;
                            if all_saved {
                                this.force_close_window = true;
                                window.remove_window();
                            } else {
                                cx.notify();
                            }
                        }
                    });
                },
                move |_ev, window, cx| {
                    e_disc.update(cx, |this, cx| match action {
                        PendingCloseAction::Tab(idx) => {
                            this.close_tab(idx, cx);
                        }
                        PendingCloseAction::Window => {
                            this.pending_close_action = None;
                            this.force_close_window = true;
                            window.remove_window();
                        }
                    });
                },
                move |_ev, _w, cx| {
                    e_canc.update(cx, |this, cx| {
                        this.pending_close_action = None;
                        cx.notify();
                    });
                },
            ))
        });

        let mut body = div().flex_1().w_full().overflow_hidden().flex().flex_row();
        if let Some(sb) = sidebar_el {
            body = body.child(sb);
        }
        body = body.child(
            div()
                .flex_1()
                .h_full()
                .min_w_0()
                .overflow_hidden()
                .child(content),
        );
        if let Some(dt) = devtools_el {
            body = body.child(dt);
        }

        let mut root = div()
            .id("filepad-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    if this.is_dragging_selection
                        || this.is_dragging_split
                        || this.is_dragging_two_pane
                    {
                        this.handle_editor_mouse_up(cx);
                    }
                }),
            )
            // Phase 0 fix: dropping a folder opens it in the sidebar tree!
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                let mut opened_files = false;
                for path in paths.paths() {
                    if path.is_dir() {
                        this.open_folder(path.to_path_buf(), cx);
                    } else {
                        this.open_path_inner(path, false);
                        opened_files = true;
                    }
                }
                if opened_files {
                    this.sync_file_watcher();
                    this.persist_session();
                }
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.bg_app)
            .text_color(theme.text_primary)
            .child(tab_bar)
            .child(toolbar);

        if let Some(warning) = size_warning {
            let border_col = if streaming_editing {
                theme.accent
            } else {
                theme.warning
            };
            let text_col = if streaming_editing {
                theme.accent
            } else {
                theme.warning
            };
            let mut banner = div()
                .w_full()
                .px(px(12.0))
                .py(px(5.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(border_col)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(div().text_xs().text_color(text_col).child(warning));

            if streaming_can_edit {
                let mut actions = div().flex().flex_row().items_center().gap(px(6.0));
                if streaming_editing && streaming_dirty {
                    let e_bsave = cx.entity().clone();
                    let e_bdisc = cx.entity().clone();
                    actions = actions
                        .child(
                            div()
                                .id("banner-stream-save")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(theme.accent)
                                .text_xs()
                                .text_color(theme.bg_app)
                                .cursor_pointer()
                                .on_click(move |_ev, _w, cx| {
                                    e_bsave.update(cx, |this, cx| this.save_active(false, cx));
                                })
                                .child("Save Window"),
                        )
                        .child(
                            div()
                                .id("banner-stream-discard")
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_surface).text_color(theme.text_primary))
                                .on_click(move |_ev, _w, cx| {
                                    e_bdisc.update(cx, |this, cx| this.reload_active_from_disk(cx));
                                })
                                .child("Discard"),
                        );
                } else {
                    let e_bedit = cx.entity().clone();
                    actions = actions.child(
                        div()
                            .id("banner-stream-edit")
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(if streaming_editing {
                                theme.bg_surface
                            } else {
                                theme.accent
                            })
                            .border_1()
                            .border_color(if streaming_editing {
                                theme.border_subtle
                            } else {
                                theme.accent
                            })
                            .text_xs()
                            .text_color(if streaming_editing {
                                theme.text_primary
                            } else {
                                theme.bg_app
                            })
                            .cursor_pointer()
                            .on_click(move |_ev, _w, cx| {
                                e_bedit.update(cx, |this, cx| this.toggle_streaming_edit(cx));
                            })
                            .child(if streaming_editing {
                                "Read-Only"
                            } else {
                                "Edit Window"
                            }),
                    );
                }
                banner = banner.child(actions);
            }

            root = root.child(banner);
        }

        if let Some(fb) = find_bar {
            root = root.child(fb);
        }

        root = root.child(body).child(status_bar);

        if let Some(overlay) = palette_overlay {
            root = root.child(overlay);
        }
        if let Some(overlay) = quick_open_overlay {
            root = root.child(overlay);
        }
        if let Some(overlay) = goto_overlay {
            root = root.child(overlay);
        }
        if self.jump_offset_open {
            let overlay = self.render_jump_offset_modal(active_total_bytes, &theme, cx);
            root = root.child(overlay);
        }
        if let Some(overlay) = fif_overlay {
            root = root.child(overlay);
        }
        if let Some(overlay) = settings_overlay {
            root = root.child(overlay);
        }
        if let Some(overlay) = ctx_overlay {
            root = root.child(overlay);
        }
        if let Some(modal) = close_modal {
            root = root.child(modal);
        }

        root
    }
}
