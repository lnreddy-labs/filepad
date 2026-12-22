use crate::document::{Document, FileKind, TabState, ViewMode, split_lines_cr_aware};
use crate::formats::{
    analyze_file, find_matches, minify_json, next_match_index, next_word_col, prev_match_index,
    prev_word_col, pretty_print_json, pretty_print_toml, pretty_print_xml, pretty_print_yaml,
    selection_char_count, word_bounds_at,
};
use crate::session::{SessionState, load_session, save_session};
use crate::theme::{Theme, ThemeKind};
use crate::ui::command_palette::{PaletteCommand, filter_commands, render_command_palette};
use crate::ui::find_bar::{FindBarCallbacks, FindBarState, render_find_bar};
use crate::ui::status_bar::{StatusBarCallbacks, render_status_bar};
use crate::ui::tab_bar::{TabBarProps, render_tab_bar};
use crate::ui::toolbar::{ToolbarCallbacks, render_toolbar};
use crate::ui::welcome::render_welcome;
use crate::viewers::{TextEditorCallbacks, ViewCache, ViewerCallbacks, render_document_view};
use gpui::{
    ClipboardItem, Context, ExternalPaths, FocusHandle, Focusable, KeyDownEvent, ParentElement,
    Render, Styled, Window, div, prelude::*, px,
};
use std::path::{Path, PathBuf};

pub struct FilepadApp {
    pub tabs: Vec<TabState>,
    pub active_index: usize,
    pub next_id: u64,
    pub theme: Theme,
    pub find_open: bool,
    pub palette_open: bool,
    pub palette_query: String,
    pub palette_selected: usize,
    pub status_message: Option<String>,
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
        let initial_theme = if initial_paths.is_empty() {
            session.theme_kind()
        } else {
            ThemeKind::Dark
        };

        let mut app = Self {
            tabs: Vec::new(),
            active_index: 0,
            next_id: 1,
            theme: Theme::for_kind(initial_theme),
            find_open: false,
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            status_message: None,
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

    fn persist_session(&self) {
        let open_paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| t.document.path.clone())
            .collect();
        let state = SessionState::new(open_paths, self.active_index, self.theme.kind);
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
        self.status_message = None;
        self.persist_session();
        cx.notify();
    }

    pub fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        self.view_cache.remove_doc(removed.document.id);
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
            self.persist_session();
            cx.notify();
        }
    }

    pub fn cycle_tab(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + 1) % self.tabs.len();
            self.persist_session();
            cx.notify();
        }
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
        match std::fs::read(path) {
            Ok(bytes) => {
                let id = self.alloc_id();
                let analysis = analyze_file(Some(path), &bytes);
                let doc = Document::from_parts(
                    id,
                    Some(path.to_path_buf()),
                    bytes,
                    analysis.preview_text,
                    analysis.kind,
                    analysis.encoding,
                    analysis.line_ending,
                );
                self.tabs.push(TabState::new(doc));
                self.active_index = self.tabs.len() - 1;
                self.status_message = None;
                if persist {
                    self.persist_session();
                }
            }
            Err(e) => {
                self.status_message = Some(format!("Failed to open {}: {}", path.display(), e));
            }
        }
    }

    pub fn save_active(&mut self, save_as: bool, cx: &mut Context<Self>) {
        let existing_path = self.active_tab().and_then(|t| t.document.path.clone());
        let target_path = if save_as || existing_path.is_none() {
            let mut dialog = rfd::FileDialog::new();
            if let Some(tab) = self.active_tab() {
                dialog = dialog.set_file_name(tab.document.display_name());
            }
            dialog.save_file()
        } else {
            existing_path
        };

        if let Some(path) = target_path {
            let bytes = match self.active_tab() {
                Some(tab) => tab.document.to_save_bytes(),
                None => return,
            };
            match std::fs::write(&path, &bytes) {
                Ok(()) => {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.document.mark_saved(path.clone());
                    }
                    self.status_message = Some("Saved".to_string());
                    self.persist_session();
                }
                Err(e) => {
                    self.status_message = Some(format!("Save failed: {}", e));
                }
            }
            cx.notify();
        }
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
                    self.status_message =
                        Some("Format is supported for JSON, XML, YAML, and TOML".to_string());
                    cx.notify();
                    return;
                }
            };
            match result {
                Ok(text) => {
                    tab.document.push_undo();
                    tab.document.set_text(text);
                    tab.document.clear_selection();
                    self.status_message = Some(format!("{label} formatted"));
                }
                Err(msg) => {
                    self.status_message = Some(format!("Cannot format invalid {label} ({msg})"));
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
                    tab.document.push_undo();
                    tab.document.set_text(text);
                    tab.document.clear_selection();
                    self.status_message = Some("JSON minified".to_string());
                }
                Err(e) => {
                    self.status_message = Some(format!(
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
            self.status_message = Some(msg.to_string());
            cx.notify();
        }
    }

    pub fn undo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.undo()
        {
            self.status_message = Some("Undid last edit".to_string());
            cx.notify();
        }
    }

    pub fn redo_active(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && tab.document.redo()
        {
            self.status_message = Some("Redid edit".to_string());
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
            cx.notify();
        }
    }

    pub fn cycle_encoding(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = tab.document.encoding.next();
            tab.document.set_encoding(next);
            self.status_message = Some(format!("Encoding set to {}", next.label()));
            cx.notify();
        }
    }

    pub fn cycle_line_ending(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut()
            && !tab.document.kind.is_binary()
        {
            let next = tab.document.line_ending.next();
            tab.document.push_undo();
            tab.document.convert_line_ending(next);
            self.status_message = Some(format!("Line endings converted to {}", next.label()));
            cx.notify();
        }
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = self.theme.kind.toggle();
        self.theme = Theme::for_kind(next);
        self.status_message = Some(format!("Switched to {} theme", next.label()));
        self.persist_session();
        cx.notify();
    }

    pub fn toggle_find(&mut self, cx: &mut Context<Self>) {
        self.find_open = !self.find_open;
        if self.find_open {
            self.palette_open = false;
        }
        cx.notify();
    }

    pub fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.palette_query.clear();
            self.palette_selected = 0;
            self.find_open = false;
        }
        cx.notify();
    }

    pub fn execute_palette_command(&mut self, cmd: PaletteCommand, cx: &mut Context<Self>) {
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_selected = 0;
        match cmd {
            PaletteCommand::NewTab => self.new_tab(cx),
            PaletteCommand::OpenFile => self.open_dialog(cx),
            PaletteCommand::SaveFile => self.save_active(false, cx),
            PaletteCommand::SaveAs => self.save_active(true, cx),
            PaletteCommand::CloseTab => self.close_tab(self.active_index, cx),
            PaletteCommand::ModeRaw => self.set_view_mode(ViewMode::Raw, cx),
            PaletteCommand::ModePreview => self.set_view_mode(ViewMode::Preview, cx),
            PaletteCommand::ModeSplit => self.set_view_mode(ViewMode::Split, cx),
            PaletteCommand::ModeHex => self.set_view_mode(ViewMode::Hex, cx),
            PaletteCommand::CycleEncoding => self.cycle_encoding(cx),
            PaletteCommand::CycleLineEnding => self.cycle_line_ending(cx),
            PaletteCommand::FormatDocument => self.format_active_json(false, cx),
            PaletteCommand::MinifyJson => self.format_active_json(true, cx),
            PaletteCommand::ToggleTheme => self.toggle_theme(cx),
            PaletteCommand::ToggleFind => self.toggle_find(cx),
            PaletteCommand::Undo => self.undo_active(cx),
            PaletteCommand::Redo => self.redo_active(cx),
            PaletteCommand::SelectAll => self.select_all(cx),
        }
    }

    fn jump_search_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let matches = find_matches(
                &tab.document.text,
                &tab.document.search_query,
                tab.document.search_case_sensitive,
            );
            if matches.is_empty() {
                return;
            }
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
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;

        // Global shortcuts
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
                    self.close_tab(idx, cx);
                    return;
                }
                "f" => {
                    self.toggle_find(cx);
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
                "a" if !self.find_open => {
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
                "v" => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        if !self.find_open {
                            self.insert_text_at_cursor(&text, cx);
                        } else if let Some(tab) = self.active_tab_mut() {
                            tab.document.search_query.push_str(&text);
                            tab.document.search_match_index = 0;
                            cx.notify();
                        }
                    }
                    return;
                }
                _ => {}
            }
        }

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
                    if let Some(&cmd) = items.get(self.palette_selected) {
                        self.execute_palette_command(cmd, cx);
                    } else if let Some(&cmd) = items.first() {
                        self.execute_palette_command(cmd, cx);
                    }
                }
                "backspace" => {
                    self.palette_query.pop();
                    self.palette_selected = 0;
                    cx.notify();
                }
                _ => {
                    if let Some(ch) = &ev.keystroke.key_char {
                        self.palette_query.push_str(ch);
                        self.palette_selected = 0;
                        cx.notify();
                    }
                }
            }
            return;
        }

        if key == "escape" && self.find_open {
            self.find_open = false;
            cx.notify();
            return;
        }

        // If Find bar is open, route typing into search query
        if self.find_open {
            match key {
                "backspace" => {
                    if let Some(tab) = self.active_tab_mut() {
                        tab.document.search_query.pop();
                        tab.document.search_match_index = 0;
                        cx.notify();
                    }
                }
                "enter" => {
                    self.jump_search_match(if shift { -1 } else { 1 }, cx);
                }
                _ => {
                    if let Some(ch) = &ev.keystroke.key_char
                        && let Some(tab) = self.active_tab_mut()
                    {
                        tab.document.search_query.push_str(ch);
                        tab.document.search_match_index = 0;
                        cx.notify();
                    }
                }
            }
            return;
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
                let eol = self
                    .active_tab()
                    .map(|t| t.document.line_ending.as_str())
                    .unwrap_or("\n");
                self.insert_text_at_cursor(eol, cx);
            }
            "tab" => self.insert_text_at_cursor("    ", cx),
            _ => {
                if !ctrl
                    && let Some(ch) = &ev.keystroke.key_char
                {
                    self.insert_text_at_cursor(ch, cx);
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

        // Advance `target_col` chars within the current line without crossing its terminator.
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

    fn insert_text_at_cursor(&mut self, insert: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            tab.document.push_undo();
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
                insert.chars().filter(|&c| c == '\n').count()
            };
            if added_lines > 0 {
                tab.document.cursor_line += added_lines;
                tab.document.cursor_col = if insert == "\r" {
                    0
                } else {
                    insert
                        .rsplit('\n')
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
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo();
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
            tab.document.push_undo();
            // Handle CRLF pair as a single backspace step.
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
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            if tab.document.has_selection() {
                tab.document.push_undo();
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
            tab.document.push_undo();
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
                // Triple-click: select entire line
                tab.document.selection_anchor = Some((target_line, 0));
                tab.document.cursor_line = target_line;
                tab.document.cursor_col = line_chars;
                self.is_dragging_selection = false;
            } else if click_count == 2 {
                // Double-click: select word under cursor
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
                && tab.document.selection_anchor == Some((tab.document.cursor_line, tab.document.cursor_col))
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
}

impl Render for FilepadApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        if let Some(tab) = self.tabs.get(self.active_index) {
            self.view_cache.ensure_for_doc(&tab.document);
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
                entity_cls.update(cx, |this, cx| this.close_tab(idx, cx));
            },
            move |_ev, _window, cx| {
                entity_new.update(cx, |this, cx| this.new_tab(cx));
            },
        );

        let e_open = cx.entity().clone();
        let e_save = cx.entity().clone();
        let e_fmt = cx.entity().clone();
        let e_copy = cx.entity().clone();
        let e_mode = cx.entity().clone();
        let toolbar = render_toolbar(
            active_doc,
            &theme,
            ToolbarCallbacks {
                on_open: Box::new(move |_ev, _w, cx| {
                    e_open.update(cx, |this, cx| this.open_dialog(cx));
                }),
                on_save: Box::new(move |_ev, _w, cx| {
                    e_save.update(cx, |this, cx| this.save_active(false, cx));
                }),
                on_format: Box::new(move |_ev, _w, cx| {
                    e_fmt.update(cx, |this, cx| this.format_active_json(false, cx));
                }),
                on_copy: Box::new(move |_ev, _w, cx| {
                    e_copy.update(cx, |this, cx| this.copy_active_to_clipboard(cx));
                }),
                on_mode: Box::new(move |mode, _w, cx| {
                    e_mode.update(cx, |this, cx| this.set_view_mode(mode, cx));
                }),
            },
        );

        let find_bar = if self.find_open {
            if let Some(doc) = active_doc {
                let matches = find_matches(&doc.text, &doc.search_query, doc.search_case_sensitive);
                let e_case = cx.entity().clone();
                let e_prev = cx.entity().clone();
                let e_next = cx.entity().clone();
                let e_close = cx.entity().clone();
                let e_clear = cx.entity().clone();
                Some(render_find_bar(
                    FindBarState {
                        query: &doc.search_query,
                        case_sensitive: doc.search_case_sensitive,
                        match_index: doc.search_match_index.min(matches.len().saturating_sub(1)),
                        match_count: matches.len(),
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
                                    cx.notify();
                                }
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
            let e_hp = cx.entity().clone();
            let e_hn = cx.entity().clone();
            let e_lf = cx.entity().clone();
            let e_md = cx.entity().clone();
            let e_mm = cx.entity().clone();
            let e_mu = cx.entity().clone();
            render_document_view(
                doc,
                &self.view_cache,
                &theme,
                window,
                is_focused,
                active_scroll,
                ViewerCallbacks {
                    on_format_json: Box::new(move |_ev, _w, cx| {
                        e_jfmt.update(cx, |this, cx| this.format_active_json(false, cx));
                    }),
                    on_minify_json: Box::new(move |_ev, _w, cx| {
                        e_jmin.update(cx, |this, cx| this.format_active_json(true, cx));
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
                                tab.document.hex_page = tab.document.hex_page.saturating_add(1);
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
                    editor: TextEditorCallbacks {
                        on_mouse_down: std::rc::Rc::new(
                            move |line, col, shift, click_count, w, cx| {
                                e_md.update(cx, |this, cx| {
                                    this.handle_editor_mouse_down(
                                        line,
                                        col,
                                        shift,
                                        click_count,
                                        w,
                                        cx,
                                    );
                                });
                            },
                        ),
                        on_mouse_move: std::rc::Rc::new(move |line, col, _w, cx| {
                            e_mm.update(cx, |this, cx| {
                                this.handle_editor_mouse_move(line, col, cx);
                            });
                        }),
                        on_mouse_up: std::rc::Rc::new(move |_w, cx| {
                            e_mu.update(cx, |this, cx| {
                                this.handle_editor_mouse_up(cx);
                            });
                        }),
                    },
                },
            )
        } else {
            let e_wnew = cx.entity().clone();
            let e_wopen = cx.entity().clone();
            render_welcome(
                &theme,
                move |_ev, _w, cx| {
                    e_wnew.update(cx, |this, cx| this.new_tab(cx));
                },
                move |_ev, _w, cx| {
                    e_wopen.update(cx, |this, cx| this.open_dialog(cx));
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
        let e_thm = cx.entity().clone();
        let e_fnd = cx.entity().clone();
        let status_bar = render_status_bar(
            active_doc,
            &theme,
            selection_chars,
            self.status_message.as_deref(),
            StatusBarCallbacks {
                on_cycle_encoding: Box::new(move |_ev, _w, cx| {
                    e_enc.update(cx, |this, cx| this.cycle_encoding(cx));
                }),
                on_cycle_line_ending: Box::new(move |_ev, _w, cx| {
                    e_eol.update(cx, |this, cx| this.cycle_line_ending(cx));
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

        root
    }
}
