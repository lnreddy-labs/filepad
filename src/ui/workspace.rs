use crate::document::{Document, EditKind, FileKind, TabState, ViewMode, split_lines_cr_aware};
use crate::formats::{
    DEFAULT_BYTES_PER_ROW, DEFAULT_ROWS_PER_PAGE, analyze_file, minify_json, next_match_index,
    next_word_col, prev_match_index, prev_word_col, pretty_print_json, pretty_print_toml,
    pretty_print_xml, pretty_print_yaml, selection_char_count, word_bounds_at,
};
use crate::session::{SessionState, TabSessionMeta, load_session, save_session};
use crate::theme::Theme;
use crate::ui::command_palette::{PaletteCommand, filter_commands, render_command_palette};
use crate::ui::find_bar::{FindBarCallbacks, FindBarState, render_find_bar};
use crate::ui::status_bar::{StatusBarCallbacks, render_status_bar};
use crate::ui::tab_bar::{TabBarProps, render_close_confirm_modal, render_tab_bar};
use crate::ui::toolbar::{ToolbarCallbacks, render_toolbar};
use crate::ui::welcome::render_welcome;
use crate::viewers::{
    TextEditorCallbacks, ViewCache, ViewerCallbacks, ViewerState, render_document_view_ex,
};
use gpui::{
    ClipboardItem, Context, ExternalPaths, FocusHandle, Focusable, KeyDownEvent, ParentElement,
    Render, Styled, Window, div, prelude::*, px, rgba,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

const STATUS_MESSAGE_TTL: Duration = Duration::from_secs(3);
const DEFAULT_FONT_SIZE: f32 = 13.5;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 24.0;
const FONT_SIZE_STEP: f32 = 1.0;

#[derive(Debug, Clone, Copy)]
struct SearchHit {
    byte_start: usize,
    byte_end: usize,
    line: usize, // 1-based
    col: usize,  // 1-based
}

pub struct FilepadApp {
    pub tabs: Vec<TabState>,
    pub active_index: usize,
    pub next_id: u64,
    pub theme: Theme,
    pub find_open: bool,
    pub find_query_cursor: usize,
    pub replace_open: bool,
    pub replace_text: String,
    pub replace_cursor: usize,
    pub active_input_is_replace: bool,
    pub search_whole_word: bool,
    pub search_use_regex: bool,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_cursor: usize,
    pub palette_selected: usize,
    pub goto_line_open: bool,
    pub goto_line_query: String,
    pub goto_line_cursor: usize,
    pub pending_close_tab: Option<usize>,
    pub status_message: Option<String>,
    pub status_message_at: Option<Instant>,
    pub recent_files: Vec<PathBuf>,
    pub saved_tab_meta: Vec<TabSessionMeta>,
    pub split_ratio: f32,
    pub json_collapsed: HashSet<String>,
    pub table_sort: Option<(usize, bool)>,
    pub table_delimiter: Option<char>,
    pub log_query: String,
    pub word_wrap: bool,
    pub font_size: f32,
    pub last_window_title: String,
    pub view_cache: ViewCache,
    pub is_dragging_selection: bool,
    pub focus_handle: FocusHandle,
}

impl Focusable for FilepadApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FilepadApp {
    pub fn new(initial_paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let session = load_session();
        let initial_theme = session.theme_kind();

        let mut app = Self {
            tabs: Vec::new(),
            active_index: 0,
            next_id: 1,
            theme: Theme::for_kind(initial_theme),
            find_open: false,
            find_query_cursor: 0,
            replace_open: false,
            replace_text: String::new(),
            replace_cursor: 0,
            active_input_is_replace: false,
            search_whole_word: false,
            search_use_regex: false,
            palette_open: false,
            palette_query: String::new(),
            palette_cursor: 0,
            palette_selected: 0,
            goto_line_open: false,
            goto_line_query: String::new(),
            goto_line_cursor: 0,
            pending_close_tab: None,
            status_message: None,
            status_message_at: None,
            recent_files: session.recent_files,
            saved_tab_meta: session.tab_meta,
            split_ratio: 0.5,
            json_collapsed: HashSet::new(),
            table_sort: None,
            table_delimiter: None,
            log_query: String::new(),
            word_wrap: false,
            font_size: DEFAULT_FONT_SIZE,
            last_window_title: String::new(),
            view_cache: ViewCache::default(),
            is_dragging_selection: false,
            focus_handle: cx.focus_handle(),
        };

        if initial_paths.is_empty() {
            for path in session.open_paths {
                if path.exists() {
                    app.open_path_inner(&path, false);
                }
            }
            if !app.tabs.is_empty() {
                app.active_index = session.active_tab_index.min(app.tabs.len() - 1);
            }
        } else {
            for path in initial_paths {
                app.open_path_inner(&path, false);
            }
            app.persist_session();
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_message = Some(msg.into());
        self.status_message_at = Some(Instant::now());
    }

    fn clear_status(&mut self) {
        self.status_message = None;
        self.status_message_at = None;
    }

    fn active_status_message(&self) -> Option<&str> {
        let msg = self.status_message.as_deref()?;
        if let Some(at) = self.status_message_at
            && at.elapsed() > STATUS_MESSAGE_TTL
        {
            return None;
        }
        Some(msg)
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
        let mut state = SessionState::new(open_paths, self.active_index, self.theme.kind);
        state.recent_files = self.recent_files.clone();
        state.tab_meta = tab_meta;
        let _ = save_session(&state);
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        self.tabs.get(self.active_index)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_index)
    }

    pub fn new_tab(&mut self, cx: &mut Context<Self>) {
        let id = self.alloc_id();
        let doc = Document::new_untitled(id);
        self.tabs.push(TabState::new(doc));
        self.active_index = self.tabs.len() - 1;
        self.clear_status();
        self.persist_session();
        cx.notify();
    }

    pub fn request_close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(idx) else {
            return;
        };
        if tab.document.dirty {
            self.pending_close_tab = Some(idx);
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
        self.view_cache.remove_doc(removed.document.id);
        if self.pending_close_tab == Some(idx) {
            self.pending_close_tab = None;
        } else if let Some(pending) = self.pending_close_tab
            && pending > idx
        {
            self.pending_close_tab = Some(pending - 1);
        }
        if self.tabs.is_empty() {
            self.active_index = 0;
        } else if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        }
        self.persist_session();
        cx.notify();
    }

    pub fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.tabs.len() {
            self.active_index = idx;
            self.sync_find_cursor();
            self.persist_session();
            cx.notify();
        }
    }

    pub fn cycle_tab(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + 1) % self.tabs.len();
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
            self.persist_session();
            cx.notify();
        }
    }

    pub fn open_path(&mut self, path: &Path) {
        self.open_path_inner(path, true);
    }

    fn open_path_inner(&mut self, path: &Path, persist: bool) {
        // Prevent duplicate tabs for the same file path.
        if let Some(existing_idx) = self.tabs.iter().position(|tab| {
            tab.document
                .path
                .as_deref()
                .is_some_and(|p| Self::paths_match(p, path))
        }) {
            self.active_index = existing_idx;
            self.record_recent(path.to_path_buf());
            self.sync_find_cursor();
            if persist {
                self.persist_session();
            }
            return;
        }

        match std::fs::read(path) {
            Ok(bytes) => {
                let id = self.alloc_id();
                let analysis = analyze_file(Some(path), &bytes);
                let mut doc = Document::from_parts(
                    id,
                    Some(path.to_path_buf()),
                    bytes,
                    analysis.preview_text,
                    analysis.kind,
                    analysis.encoding,
                    analysis.line_ending,
                );
                let mut scroll_offset_lines = 0usize;
                if let Some(meta) = self
                    .saved_tab_meta
                    .iter()
                    .find(|m| Self::paths_match(&m.path, path))
                {
                    if let Some(mode) = Self::parse_view_mode(&meta.view_mode) {
                        doc.view_mode = mode;
                    }
                    let line_count = split_lines_cr_aware(&doc.text).len().max(1);
                    let target_line = meta.cursor_line.min(line_count.saturating_sub(1));
                    let lines = split_lines_cr_aware(&doc.text);
                    let line_len = lines
                        .get(target_line)
                        .map(|l| l.chars().count())
                        .unwrap_or(0);
                    doc.cursor_line = target_line;
                    doc.cursor_col = meta.cursor_col.min(line_len);
                    scroll_offset_lines = meta.scroll_offset_lines.min(line_count.saturating_sub(1));
                }
                let mut tab = TabState::new(doc);
                tab.scroll_offset_lines = scroll_offset_lines;
                self.tabs.push(tab);
                self.active_index = self.tabs.len() - 1;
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
        let existing_path = self.tabs.get(idx).and_then(|t| t.document.path.clone());
        let target_path = if save_as || existing_path.is_none() {
            let mut dialog = rfd::FileDialog::new();
            if let Some(tab) = self.tabs.get(idx) {
                dialog = dialog.set_file_name(tab.document.display_name());
            }
            dialog.save_file()
        } else {
            existing_path
        };

        let Some(path) = target_path else {
            return false;
        };
        let bytes = match self.tabs.get(idx) {
            Some(tab) => tab.document.to_save_bytes(),
            None => return false,
        };
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                if let Some(tab) = self.tabs.get_mut(idx) {
                    tab.document.mark_saved(path.clone());
                }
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
        let idx = self.active_index;
        let _ = self.save_tab(idx, save_as, cx);
    }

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
            cx.notify();
        }
    }

    pub fn copy_active_to_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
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

    pub fn cut_active_to_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            if let Some(((sl, sc), (el, ec))) = tab.document.selection_range() {
                let start = Self::line_col_byte_offset(&tab.document.text, sl, sc);
                let end = Self::line_col_byte_offset(&tab.document.text, el, ec);
                let slice = tab
                    .document
                    .text
                    .get(start..end)
                    .unwrap_or("")
                    .to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(slice));
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
                self.set_status("Cut selection to clipboard");
                cx.notify();
            } else {
                // Cut entire current line when nothing is selected.
                let lines = split_lines_cr_aware(&tab.document.text);
                let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
                let line_text = lines.get(line_idx).copied().unwrap_or("").to_string();
                cx.write_to_clipboard(ClipboardItem::new_string(line_text));
                let start = Self::line_col_byte_offset(&tab.document.text, line_idx, 0);
                let mut end = if line_idx + 1 < lines.len() {
                    Self::line_col_byte_offset(&tab.document.text, line_idx + 1, 0)
                } else {
                    tab.document.text.len()
                };
                if end > tab.document.text.len() {
                    end = tab.document.text.len();
                }
                if start < end {
                    tab.document.push_undo_kind(EditKind::Other);
                    tab.document.delete_range(start, end);
                    let new_line_count = split_lines_cr_aware(&tab.document.text).len().max(1);
                    tab.document.cursor_line = line_idx.min(new_line_count.saturating_sub(1));
                    tab.document.cursor_col = 0;
                    tab.document.clear_selection();
                    self.set_status("Cut line to clipboard");
                    cx.notify();
                }
            }
        }
    }

    pub fn undo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.undo()
        {
            self.set_status("Undid last edit");
            cx.notify();
        }
    }

    pub fn redo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.redo()
        {
            self.set_status("Redid edit");
            cx.notify();
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let last_line = lines.len().saturating_sub(1);
            let last_col = lines
                .last()
                .map(|l| l.chars().count())
                .unwrap_or(0);
            tab.document.selection_anchor = Some((0, 0));
            tab.document.cursor_line = last_line;
            tab.document.cursor_col = last_col;
            cx.notify();
        }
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
            tab.document.reopen_with_encoding(next);
            tab.scroll_offset_lines = 0;
            self.set_status(format!("Reopened as {}", next.label()));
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
                FileKind::Log | FileKind::Code(_) => FileKind::PlainText,
                FileKind::Binary => FileKind::Binary,
            };
            let label = next.label();
            tab.document.kind = next;
            tab.document.revision = tab.document.revision.wrapping_add(1);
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
            cx.notify();
        }
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = self.theme.kind.toggle();
        self.theme = Theme::for_kind(next);
        self.set_status(format!("Switched to {} theme", next.label()));
        self.persist_session();
        cx.notify();
    }

    pub fn toggle_word_wrap(&mut self, cx: &mut Context<Self>) {
        self.word_wrap = !self.word_wrap;
        let state = if self.word_wrap { "on" } else { "off" };
        self.set_status(format!("Word wrap {state}"));
        cx.notify();
    }

    pub fn zoom_font(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.font_size = next;
        self.set_status(format!("Font size {:.1}px", next));
        cx.notify();
    }

    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.font_size = DEFAULT_FONT_SIZE;
        self.set_status(format!("Font size {:.1}px", DEFAULT_FONT_SIZE));
        cx.notify();
    }

    fn close_find(&mut self) {
        self.find_open = false;
        if let Some(tab) = self.active_tab_mut() {
            tab.document.search_query.clear();
            tab.document.search_match_index = 0;
        }
        self.find_query_cursor = 0;
    }

    pub fn toggle_find(&mut self, cx: &mut Context<Self>) {
        if self.find_open {
            self.close_find();
        } else {
            self.find_open = true;
            self.palette_open = false;
            self.goto_line_open = false;
            self.active_input_is_replace = false;
            self.sync_find_cursor();
        }
        cx.notify();
    }

    pub fn open_find_replace(&mut self, cx: &mut Context<Self>) {
        self.find_open = true;
        self.replace_open = true;
        self.active_input_is_replace = false;
        self.palette_open = false;
        self.goto_line_open = false;
        self.sync_find_cursor();
        cx.notify();
    }

    pub fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_query.clear();
            self.palette_cursor = 0;
            self.palette_selected = 0;
            self.find_open = false;
            self.goto_line_open = false;
        }
        cx.notify();
    }

    pub fn toggle_goto_line(&mut self, cx: &mut Context<Self>) {
        self.goto_line_open = !self.goto_line_open;
        if self.goto_line_open {
            self.goto_line_query.clear();
            self.goto_line_cursor = 0;
            self.palette_open = false;
            self.find_open = false;
        }
        cx.notify();
    }

    pub fn jump_to_line_col(&mut self, line_1based: usize, col_1based: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_count = lines.len().max(1);
            let target_line = line_1based.saturating_sub(1).min(line_count.saturating_sub(1));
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

    fn commit_goto_line(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.goto_line_query.trim();
        let parsed = trimmed.parse::<usize>();
        self.goto_line_open = false;
        self.goto_line_query.clear();
        self.goto_line_cursor = 0;
        if let Ok(line_num) = parsed
            && line_num >= 1
        {
            self.jump_to_line_col(line_num, 1, cx);
        } else {
            cx.notify();
        }
    }

    pub fn scroll_editor_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let line_count = split_lines_cr_aware(&tab.document.text).len().max(1);
            let max_scroll = line_count.saturating_sub(1) as isize;
            let next = (tab.scroll_offset_lines as isize + delta).clamp(0, max_scroll) as usize;
            if next != tab.scroll_offset_lines {
                tab.scroll_offset_lines = next;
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
            PaletteCommand::SaveFile => self.save_active(false, cx),
            PaletteCommand::SaveAs => self.save_active(true, cx),
            PaletteCommand::CloseTab => self.request_close_tab(self.active_index, cx),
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
            PaletteCommand::GoToLine => self.toggle_goto_line(cx),
            PaletteCommand::ToggleWordWrap => self.toggle_word_wrap(cx),
            PaletteCommand::ZoomIn => self.zoom_font(FONT_SIZE_STEP, cx),
            PaletteCommand::ZoomOut => self.zoom_font(-FONT_SIZE_STEP, cx),
            PaletteCommand::ResetZoom => self.reset_zoom(cx),
            PaletteCommand::Undo => self.undo_active(cx),
            PaletteCommand::Redo => self.redo_active(cx),
            PaletteCommand::Cut => self.cut_active_to_clipboard(cx),
            PaletteCommand::SelectAll => self.select_all(cx),
        }
    }

    fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_'
    }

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

    fn find_search_hits(
        text: &str,
        query: &str,
        case_sensitive: bool,
        whole_word: bool,
        use_regex: bool,
    ) -> Vec<SearchHit> {
        if query.is_empty() || text.is_empty() {
            return Vec::new();
        }
        let max_hits = 5000usize;
        let mut hits = Vec::new();

        // Safe wildcard/regex fallback without external regex crate:
        // when `use_regex` is enabled and query contains `.*`, split into ordered literal parts
        // matched on the same line; otherwise fall back to safe literal substring matching.
        if use_regex && query.contains(".*") {
            let parts: Vec<&str> = query.split(".*").filter(|p| !p.is_empty()).collect();
            if !parts.is_empty() {
                let mut line_start = 0usize;
                let mut line_num = 1usize;
                for raw_line in split_lines_cr_aware(text) {
                    let line_text = raw_line;
                    let hay = if case_sensitive {
                        line_text.to_string()
                    } else {
                        line_text.to_lowercase()
                    };
                    let mut search_from = 0usize;
                    while search_from <= hay.len() && hits.len() < max_hits {
                        let first_needle = if case_sensitive {
                            parts[0].to_string()
                        } else {
                            parts[0].to_lowercase()
                        };
                        let Some(rel_start) = hay[search_from..].find(&first_needle) else {
                            break;
                        };
                        let abs_start = search_from + rel_start;
                        let mut cursor = abs_start + first_needle.len();
                        let mut matched_all = true;
                        for part in &parts[1..] {
                            let needle = if case_sensitive {
                                (*part).to_string()
                            } else {
                                part.to_lowercase()
                            };
                            if let Some(rel) = hay[cursor..].find(&needle) {
                                cursor += rel + needle.len();
                            } else {
                                matched_all = false;
                                break;
                            }
                        }
                        if matched_all {
                            let col = line_text[..abs_start.min(line_text.len())].chars().count() + 1;
                            let byte_start = line_start + abs_start;
                            let byte_end = line_start + cursor.min(line_text.len());
                            hits.push(SearchHit {
                                byte_start,
                                byte_end,
                                line: line_num,
                                col,
                            });
                            search_from = cursor.max(abs_start + 1);
                        } else {
                            break;
                        }
                    }
                    line_start += line_text.len();
                    if line_start < text.len() {
                        let b = text.as_bytes()[line_start];
                        if b == b'\r' {
                            line_start += 1;
                            if line_start < text.len() && text.as_bytes()[line_start] == b'\n' {
                                line_start += 1;
                            }
                        } else if b == b'\n' {
                            line_start += 1;
                        }
                    }
                    line_num += 1;
                }
                return hits;
            }
        }

        let (hay, needle) = if case_sensitive {
            (text.to_string(), query.to_string())
        } else {
            (text.to_lowercase(), query.to_lowercase())
        };
        if needle.is_empty() {
            return Vec::new();
        }
        let mut offset = 0usize;
        while offset <= hay.len() && hits.len() < max_hits {
            let Some(rel) = hay[offset..].find(&needle) else {
                break;
            };
            let start = offset + rel;
            let end = start + needle.len();
            let boundary_ok = if whole_word {
                let prev_ok = hay[..start]
                    .chars()
                    .last()
                    .map(|c| !Self::is_word_char(c))
                    .unwrap_or(true);
                let next_ok = hay[end..]
                    .chars()
                    .next()
                    .map(|c| !Self::is_word_char(c))
                    .unwrap_or(true);
                prev_ok && next_ok
            } else {
                true
            };
            if boundary_ok && start <= text.len() && end <= text.len() {
                let (line, col) = Self::byte_to_line_col(text, start);
                hits.push(SearchHit {
                    byte_start: start,
                    byte_end: end,
                    line,
                    col,
                });
            }
            offset = start + needle.len().max(1);
        }
        hits
    }

    fn jump_search_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        if let Some(tab) = self.active_tab_mut() {
            let hits = Self::find_search_hits(
                &tab.document.text,
                &tab.document.search_query,
                tab.document.search_case_sensitive,
                whole_word,
                use_regex,
            );
            if hits.is_empty() {
                return;
            }
            let next = if delta >= 0 {
                next_match_index(tab.document.search_match_index, hits.len())
            } else {
                prev_match_index(tab.document.search_match_index, hits.len())
            };
            tab.document.search_match_index = next;
            let hit = hits[next];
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
        }
    }

    fn replace_one_match(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_text.clone();
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let hits = Self::find_search_hits(
                &tab.document.text,
                &tab.document.search_query,
                tab.document.search_case_sensitive,
                whole_word,
                use_regex,
            );
            if hits.is_empty() {
                return;
            }
            let idx = tab.document.search_match_index.min(hits.len() - 1);
            let hit = hits[idx];
            if hit.byte_start <= hit.byte_end && hit.byte_end <= tab.document.text.len() {
                tab.document.push_undo_kind(EditKind::Other);
                tab.document.delete_range(hit.byte_start, hit.byte_end);
                tab.document.insert_str_at(hit.byte_start, &replacement);
                let (new_line, new_col) =
                    Self::byte_to_line_col(&tab.document.text, hit.byte_start + replacement.len());
                tab.document.cursor_line = new_line.saturating_sub(1);
                tab.document.cursor_col = new_col.saturating_sub(1);
                tab.document.clear_selection();
                self.set_status("Replaced 1 match");
                cx.notify();
            }
        }
    }

    fn replace_all_matches(&mut self, cx: &mut Context<Self>) {
        let replacement = self.replace_text.clone();
        let whole_word = self.search_whole_word;
        let use_regex = self.search_use_regex;
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let hits = Self::find_search_hits(
                &tab.document.text,
                &tab.document.search_query,
                tab.document.search_case_sensitive,
                whole_word,
                use_regex,
            );
            if hits.is_empty() {
                return;
            }
            let count = hits.len();
            let mut new_text = String::with_capacity(tab.document.text.len());
            let mut last = 0usize;
            for hit in &hits {
                if hit.byte_start >= last && hit.byte_end <= tab.document.text.len() {
                    new_text.push_str(&tab.document.text[last..hit.byte_start]);
                    new_text.push_str(&replacement);
                    last = hit.byte_end;
                }
            }
            new_text.push_str(&tab.document.text[last..]);
            tab.document.push_undo_kind(EditKind::Other);
            tab.document.set_text(new_text);
            tab.document.clear_selection();
            tab.document.search_match_index = 0;
            self.set_status(format!("Replaced {count} matches"));
            cx.notify();
        }
    }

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

    fn handle_input_key(
        buf: &mut String,
        cursor: &mut usize,
        key: &str,
        key_char: Option<&str>,
        ctrl: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let len = buf.chars().count();
        *cursor = (*cursor).min(len);
        if ctrl {
            match key {
                "c" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(buf.clone()));
                    return true;
                }
                "x" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(buf.clone()));
                    buf.clear();
                    *cursor = 0;
                    return true;
                }
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        Self::insert_into_input(buf, cursor, &text);
                    }
                    return true;
                }
                "a" => {
                    *cursor = buf.chars().count();
                    return true;
                }
                _ => return false,
            }
        }
        match key {
            "left" => {
                *cursor = cursor.saturating_sub(1);
                true
            }
            "right" => {
                *cursor = (*cursor + 1).min(buf.chars().count());
                true
            }
            "home" => {
                *cursor = 0;
                true
            }
            "end" => {
                *cursor = buf.chars().count();
                true
            }
            "backspace" => {
                Self::backspace_in_input(buf, cursor);
                true
            }
            "delete" => {
                Self::delete_in_input(buf, cursor);
                true
            }
            _ => {
                if let Some(ch) = key_char {
                    Self::insert_into_input(buf, cursor, ch);
                    true
                } else {
                    false
                }
            }
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;
        let alt = ev.keystroke.modifiers.alt;

        // Escape cancels pending close confirmation modal first.
        if self.pending_close_tab.is_some() {
            if key == "escape" {
                self.pending_close_tab = None;
                cx.notify();
            }
            return;
        }

        // Alt+Z toggles word wrap.
        if alt && key == "z" {
            self.toggle_word_wrap(cx);
            return;
        }

        // Global shortcuts (except editing clipboard/undo keys which are scoped when an overlay input is active).
        if ctrl {
            match key {
                "n" => {
                    self.new_tab(cx);
                    return;
                }
                "o" => {
                    self.open_dialog(cx);
                    return;
                }
                "s" => {
                    self.save_active(shift, cx);
                    return;
                }
                "w" => {
                    let idx = self.active_index;
                    self.request_close_tab(idx, cx);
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
                "p" if shift => {
                    self.toggle_palette(cx);
                    return;
                }
                "t" if shift => {
                    self.toggle_theme(cx);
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
                _ => {}
            }
        }

        // Input-scoped handling: Command Palette
        if self.palette_open {
            match key {
                "escape" => {
                    self.palette_open = false;
                    cx.notify();
                }
                "up" => {
                    let count = filter_commands(&self.palette_query).len();
                    if count > 0 {
                        self.palette_selected = if self.palette_selected == 0 {
                            count - 1
                        } else {
                            self.palette_selected - 1
                        };
                    }
                    cx.notify();
                }
                "down" => {
                    let count = filter_commands(&self.palette_query).len();
                    if count > 0 {
                        self.palette_selected = (self.palette_selected + 1) % count;
                    }
                    cx.notify();
                }
                "enter" => {
                    let items = filter_commands(&self.palette_query);
                    if let Some(&cmd) = items.get(self.palette_selected).or_else(|| items.first()) {
                        self.execute_palette_command(cmd, cx);
                    }
                }
                _ => {
                    let prev_query = self.palette_query.clone();
                    if Self::handle_input_key(
                        &mut self.palette_query,
                        &mut self.palette_cursor,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        ctrl,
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

        // Input-scoped handling: Go to Line
        if self.goto_line_open {
            match key {
                "escape" => {
                    self.goto_line_open = false;
                    cx.notify();
                }
                "enter" => {
                    self.commit_goto_line(cx);
                }
                _ => {
                    if Self::handle_input_key(
                        &mut self.goto_line_query,
                        &mut self.goto_line_cursor,
                        key,
                        ev.keystroke.key_char.as_deref(),
                        ctrl,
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
                    self.close_find();
                    cx.notify();
                }
                "tab" => {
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
                            key,
                            ev.keystroke.key_char.as_deref(),
                            ctrl,
                            cx,
                        ) {
                            cx.notify();
                        }
                    } else {
                        let mut query_changed = false;
                        if let Some(tab) = self.tabs.get_mut(self.active_index) {
                            let prev = tab.document.search_query.clone();
                            let handled = Self::handle_input_key(
                                &mut tab.document.search_query,
                                &mut self.find_query_cursor,
                                key,
                                ev.keystroke.key_char.as_deref(),
                                ctrl,
                                cx,
                            );
                            if handled {
                                if tab.document.search_query != prev {
                                    tab.document.search_match_index = 0;
                                    query_changed = true;
                                }
                                cx.notify();
                            }
                        }
                        let _ = query_changed;
                    }
                }
            }
            return;
        }

        // Document-scoped Ctrl shortcuts
        if ctrl {
            match key {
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
            "up" => self.move_cursor(-1, 0, shift, cx),
            "down" => self.move_cursor(1, 0, shift, cx),
            "left" => self.move_cursor(0, -1, shift, cx),
            "right" => self.move_cursor(0, 1, shift, cx),
            "pageup" => self.move_cursor(-20, 0, shift, cx),
            "pagedown" => self.move_cursor(20, 0, shift, cx),
            "home" => {
                if let Some(tab) = self.active_tab_mut() {
                    if shift {
                        if tab.document.selection_anchor.is_none() {
                            tab.document.selection_anchor =
                                Some((tab.document.cursor_line, tab.document.cursor_col));
                        }
                    } else {
                        tab.document.clear_selection();
                    }
                    tab.document.cursor_col = 0;
                    cx.notify();
                }
            }
            "end" => {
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
                    let len = lines
                        .get(tab.document.cursor_line)
                        .map(|l| l.chars().count())
                        .unwrap_or(0);
                    tab.document.cursor_col = len;
                    cx.notify();
                }
            }
            "backspace" => self.backspace_at_cursor(cx),
            "delete" => self.delete_at_cursor(cx),
            "enter" => {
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
            "tab" => self.insert_text_at_cursor_kind("    ", EditKind::Other, cx),
            _ => {
                if !ctrl
                    && let Some(ch) = &ev.keystroke.key_char
                {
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

    /// Compute the byte offset for `(target_line, target_col)` handling CRLF, pure CR, and LF.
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

    fn insert_text_at_cursor_kind(
        &mut self,
        insert: &str,
        kind: EditKind,
        cx: &mut Context<Self>,
    ) {
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let effective_kind = if tab.document.has_selection() {
                EditKind::Other
            } else {
                kind
            };
            tab.document.push_undo_kind(effective_kind);
            Self::delete_active_selection_if_any(&mut tab.document);
            let pos = Self::line_col_byte_offset(
                &tab.document.text,
                tab.document.cursor_line,
                tab.document.cursor_col,
            );
            tab.document.insert_str_at(pos, insert);
            let added_lines = if insert == "\r" {
                1
            } else {
                insert.chars().filter(|&c| c == '\n' || c == '\r').count()
            };
            let normalized_added = if insert.contains("\r\n") {
                insert.matches("\r\n").count()
            } else {
                added_lines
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
            cx.notify();
        }
    }

    fn backspace_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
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
            let removing_newline = tab.document.text[prev..pos].contains('\n')
                || tab.document.text[prev..pos].contains('\r');
            tab.document.push_undo_kind(if removing_newline {
                EditKind::Other
            } else {
                EditKind::DeleteChar
            });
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
            cx.notify();
        }
    }

    fn delete_at_cursor(&mut self, cx: &mut Context<Self>) {
        self.clear_status();
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo_kind(EditKind::Other);
                Self::delete_active_selection_if_any(&mut tab.document);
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
            let removing_newline = tab.document.text[pos..next].contains('\n')
                || tab.document.text[pos..next].contains('\r');
            tab.document.push_undo_kind(if removing_newline {
                EditKind::Other
            } else {
                EditKind::DeleteChar
            });
            tab.document.delete_range(pos, next);
            cx.notify();
        }
    }

    fn move_word(&mut self, dir: isize, extend: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if extend {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_idx = tab.document.cursor_line.min(lines.len().saturating_sub(1));
            let line_text = lines.get(line_idx).copied().unwrap_or("");
            let next_col = if dir < 0 {
                prev_word_col(line_text, tab.document.cursor_col)
            } else {
                next_word_col(line_text, tab.document.cursor_col)
            };
            tab.document.cursor_line = line_idx;
            tab.document.cursor_col = next_col;
            cx.notify();
        }
    }

    pub fn handle_editor_mouse_down(
        &mut self,
        line: usize,
        col: usize,
        shift: bool,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        if let Some(tab) = self.active_tab_mut() {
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

    pub fn handle_editor_mouse_move(
        &mut self,
        line: usize,
        col: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.is_dragging_selection {
            return;
        }
        if let Some(tab) = self.active_tab_mut() {
            let lines = split_lines_cr_aware(&tab.document.text);
            let target_line = line.min(lines.len().saturating_sub(1));
            let line_chars = lines.get(target_line).map(|l| l.chars().count()).unwrap_or(0);
            let target_col = col.min(line_chars);
            if tab.document.cursor_line != target_line || tab.document.cursor_col != target_col {
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = target_col;
                cx.notify();
            }
        }
    }

    pub fn handle_editor_mouse_up(&mut self, cx: &mut Context<Self>) {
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

    fn move_cursor(&mut self, dline: isize, dcol: isize, extend: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if extend {
                if tab.document.selection_anchor.is_none() {
                    tab.document.selection_anchor =
                        Some((tab.document.cursor_line, tab.document.cursor_col));
                }
            } else {
                tab.document.clear_selection();
            }
            let lines = split_lines_cr_aware(&tab.document.text);
            let line_count = lines.len().max(1);
            let next_line = (tab.document.cursor_line as isize + dline)
                .clamp(0, line_count.saturating_sub(1) as isize) as usize;
            let line_len = lines
                .get(next_line)
                .map(|l| l.chars().count())
                .unwrap_or(0);
            let next_col = (tab.document.cursor_col as isize + dcol)
                .clamp(0, line_len as isize) as usize;
            tab.document.cursor_line = next_line;
            tab.document.cursor_col = next_col;
            if next_line < tab.scroll_offset_lines {
                tab.scroll_offset_lines = next_line;
            } else if next_line >= tab.scroll_offset_lines + 40 {
                tab.scroll_offset_lines = next_line.saturating_sub(20);
            }
            cx.notify();
        }
    }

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
                    .w(px(360.0))
                    .rounded(px(8.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_focus)
                    .p(px(12.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_click(|_ev, _w, _cx| {})
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_primary)
                                    .child("Go to Line"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_muted)
                                    .child(format!("1–{line_count}")),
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
                                        e_go.update(cx, |this, cx| {
                                            this.commit_goto_line(cx);
                                        });
                                    })
                                    .child("Go"),
                            ),
                    ),
            )
    }
}

impl Render for FilepadApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        if let Some(tab) = self.tabs.get(self.active_index) {
            self.view_cache.ensure_for_doc(&tab.document);
        }

        let desired_title = self
            .active_tab()
            .map(|t| t.document.window_title())
            .unwrap_or_else(|| "Filepad".to_string());
        if desired_title != self.last_window_title {
            self.last_window_title = desired_title.clone();
            window.set_window_title(&desired_title);
        }

        let active_doc = self.active_tab().map(|t| &t.document);
        let active_scroll = self
            .active_tab()
            .map(|t| t.scroll_offset_lines)
            .unwrap_or(0);
        let is_focused = self.focus_handle.is_focused(window);
        let size_warning = active_doc.and_then(|d| d.file_size_warning.clone());

        let entity_sel = cx.entity().clone();
        let entity_cls = cx.entity().clone();
        let entity_new = cx.entity().clone();
        let tab_bar = render_tab_bar(
            TabBarProps {
                tabs: &self.tabs,
                active_index: self.active_index,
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
        );

        let e_open = cx.entity().clone();
        let e_save = cx.entity().clone();
        let e_undo = cx.entity().clone();
        let e_redo = cx.entity().clone();
        let e_fmt = cx.entity().clone();
        let e_copy = cx.entity().clone();
        let e_wrap = cx.entity().clone();
        let e_mode = cx.entity().clone();
        let toolbar = render_toolbar(
            active_doc,
            self.word_wrap,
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
                on_mode: Box::new(move |mode, _w, cx| {
                    e_mode.update(cx, |this, cx| this.set_view_mode(mode, cx));
                }),
            },
        );

        let find_bar = if self.find_open {
            if let Some(doc) = active_doc {
                let hits = Self::find_search_hits(
                    &doc.text,
                    &doc.search_query,
                    doc.search_case_sensitive,
                    self.search_whole_word,
                    self.search_use_regex,
                );
                let e_case = cx.entity().clone();
                let e_word = cx.entity().clone();
                let e_regex = cx.entity().clone();
                let e_tog_rep = cx.entity().clone();
                let e_rep_one = cx.entity().clone();
                let e_rep_all = cx.entity().clone();
                let e_prev = cx.entity().clone();
                let e_next = cx.entity().clone();
                let e_close = cx.entity().clone();
                let e_clear = cx.entity().clone();
                Some(render_find_bar(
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
                        match_index: doc.search_match_index.min(hits.len().saturating_sub(1)),
                        match_count: hits.len(),
                        theme: &theme,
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
                        on_prev: Box::new(move |_ev, _w, cx| {
                            e_prev.update(cx, |this, cx| this.jump_search_match(-1, cx));
                        }),
                        on_next: Box::new(move |_ev, _w, cx| {
                            e_next.update(cx, |this, cx| this.jump_search_match(1, cx));
                        }),
                        on_close: Box::new(move |_ev, _w, cx| {
                            e_close.update(cx, |this, cx| {
                                this.close_find();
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
                ))
            } else {
                None
            }
        } else {
            None
        };

        let content = if let Some(doc) = active_doc {
            let e_jfmt = cx.entity().clone();
            let e_jmin = cx.entity().clone();
            let e_jtog = cx.entity().clone();
            let e_jump = cx.entity().clone();
            let e_sfmt = cx.entity().clone();
            let e_tdel = cx.entity().clone();
            let e_tsrt = cx.entity().clone();
            let e_hp = cx.entity().clone();
            let e_hn = cx.entity().clone();
            let e_lf = cx.entity().clone();
            let e_sr = cx.entity().clone();
            let e_md = cx.entity().clone();
            let e_mm = cx.entity().clone();
            let e_mu = cx.entity().clone();
            let e_sw = cx.entity().clone();
            render_document_view_ex(
                doc,
                &self.view_cache,
                &theme,
                window,
                is_focused,
                active_scroll,
                ViewerState {
                    split_ratio: self.split_ratio,
                    json_collapsed: &self.json_collapsed,
                    table_sort: self.table_sort,
                    table_delimiter: self.table_delimiter,
                    log_query: &self.log_query,
                    editor_word_wrap: self.word_wrap,
                    editor_font_size: self.font_size,
                },
                ViewerCallbacks {
                    on_format_json: Box::new(move |_ev, _w, cx| {
                        e_jfmt.update(cx, |this, cx| this.format_active_json(false, cx));
                    }),
                    on_minify_json: Box::new(move |_ev, _w, cx| {
                        e_jmin.update(cx, |this, cx| this.format_active_json(true, cx));
                    }),
                    on_json_toggle_path: Box::new(move |path, _w, cx| {
                        e_jtog.update(cx, |this, cx| {
                            if !this.json_collapsed.remove(&path) {
                                this.json_collapsed.insert(path);
                            }
                            cx.notify();
                        });
                    }),
                    on_jump_to_error: Box::new(move |line, col, _w, cx| {
                        e_jump.update(cx, |this, cx| this.jump_to_line_col(line, col, cx));
                    }),
                    on_pretty_format_structured: Box::new(move |_ev, _w, cx| {
                        e_sfmt.update(cx, |this, cx| this.format_active_document(cx));
                    }),
                    on_table_delimiter: Box::new(move |delim, _w, cx| {
                        e_tdel.update(cx, |this, cx| {
                            this.table_delimiter = delim;
                            cx.notify();
                        });
                    }),
                    on_table_sort: Box::new(move |sort, _w, cx| {
                        e_tsrt.update(cx, |this, cx| {
                            this.table_sort = sort;
                            cx.notify();
                        });
                    }),
                    on_hex_prev: Box::new(move |_ev, _w, cx| {
                        e_hp.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut() {
                                tab.document.hex_page = tab.document.hex_page.saturating_sub(1);
                                cx.notify();
                            }
                        });
                    }),
                    on_hex_next: Box::new(move |_ev, _w, cx| {
                        e_hn.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut() {
                                let byte_len = if tab.document.kind.is_binary() {
                                    tab.document.raw_bytes.len()
                                } else {
                                    tab.document.text.len()
                                };
                                let page_bytes = DEFAULT_BYTES_PER_ROW * DEFAULT_ROWS_PER_PAGE;
                                let total_pages = byte_len.div_ceil(page_bytes).max(1);
                                let max_page = total_pages.saturating_sub(1);
                                tab.document.hex_page =
                                    tab.document.hex_page.saturating_add(1).min(max_page);
                                cx.notify();
                            }
                        });
                    }),
                    on_log_filter: Box::new(move |filter, _w, cx| {
                        e_lf.update(cx, |this, cx| {
                            if let Some(tab) = this.active_tab_mut() {
                                tab.document.log_filter = filter;
                                cx.notify();
                            }
                        });
                    }),
                    on_split_ratio: Box::new(move |ratio, _w, cx| {
                        e_sr.update(cx, |this, cx| {
                            this.split_ratio = ratio.clamp(0.2, 0.8);
                            cx.notify();
                        });
                    }),
                    editor: TextEditorCallbacks {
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
                    },
                },
            )
        } else {
            let e_wnew = cx.entity().clone();
            let e_wopen = cx.entity().clone();
            let e_wrec = cx.entity().clone();
            render_welcome(
                &theme,
                &self.recent_files,
                move |_ev, _w, cx| {
                    e_wnew.update(cx, |this, cx| this.new_tab(cx));
                },
                move |_ev, _w, cx| {
                    e_wopen.update(cx, |this, cx| this.open_dialog(cx));
                },
                move |path, _w, cx| {
                    e_wrec.update(cx, |this, cx| {
                        this.open_path_inner(&path, true);
                        cx.notify();
                    });
                },
            )
        };

        let selection_chars = active_doc
            .and_then(|d| {
                d.selection_range()
                    .map(|(s, e)| selection_char_count(&d.text, s, e))
            })
            .unwrap_or(0);
        let e_enc = cx.entity().clone();
        let e_eol = cx.entity().clone();
        let e_kind = cx.entity().clone();
        let e_thm = cx.entity().clone();
        let e_fnd = cx.entity().clone();
        let status_bar = render_status_bar(
            active_doc,
            &theme,
            selection_chars,
            self.active_status_message(),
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
            },
        );

        let palette_overlay = if self.palette_open {
            let e_psel = cx.entity().clone();
            let e_pcls = cx.entity().clone();
            Some(render_command_palette(
                &self.palette_query,
                self.palette_selected,
                &theme,
                move |cmd, _w, cx| {
                    e_psel.update(cx, |this, cx| this.execute_palette_command(cmd, cx));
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

        let goto_overlay = if self.goto_line_open {
            let line_count = active_doc
                .map(|d| split_lines_cr_aware(&d.text).len().max(1))
                .unwrap_or(1);
            Some(self.render_goto_line_modal(line_count, &theme, cx))
        } else {
            None
        };

        let close_modal = self.pending_close_tab.and_then(|idx| {
            let doc_title = self.tabs.get(idx)?.document.display_name().to_string();
            let e_save = cx.entity().clone();
            let e_disc = cx.entity().clone();
            let e_canc = cx.entity().clone();
            Some(render_close_confirm_modal(
                &doc_title,
                &theme,
                move |_ev, _w, cx| {
                    e_save.update(cx, |this, cx| {
                        if this.save_tab(idx, false, cx) {
                            this.close_tab(idx, cx);
                        }
                    });
                },
                move |_ev, _w, cx| {
                    e_disc.update(cx, |this, cx| {
                        this.close_tab(idx, cx);
                    });
                },
                move |_ev, _w, cx| {
                    e_canc.update(cx, |this, cx| {
                        this.pending_close_tab = None;
                        cx.notify();
                    });
                },
            ))
        });

        let mut root = div()
            .id("filepad-root")
            .relative()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                for path in paths.paths() {
                    this.open_path_inner(path, false);
                }
                this.persist_session();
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
            root = root.child(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(5.0))
                    .bg(theme.bg_elevated)
                    .border_b_1()
                    .border_color(theme.warning)
                    .text_xs()
                    .text_color(theme.warning)
                    .child(warning),
            );
        }

        if let Some(fb) = find_bar {
            root = root.child(fb);
        }

        root = root
            .child(div().flex_1().w_full().overflow_hidden().child(content))
            .child(status_bar);

        if let Some(overlay) = palette_overlay {
            root = root.child(overlay);
        }

        if let Some(overlay) = goto_overlay {
            root = root.child(overlay);
        }

        if let Some(modal) = close_modal {
            root = root.child(modal);
        }

        root
    }
}
