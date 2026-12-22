use crate::document::{Document, TabState, ViewMode};
use crate::formats::{
    analyze_file, find_matches, minify_json, next_match_index, pretty_print_json, prev_match_index,
};
use crate::theme::{Theme, ThemeKind};
use crate::ui::find_bar::{FindBarCallbacks, FindBarState, render_find_bar};
use crate::ui::status_bar::{StatusBarCallbacks, render_status_bar};
use crate::ui::tab_bar::{TabBarProps, render_tab_bar};
use crate::ui::toolbar::{ToolbarCallbacks, render_toolbar};
use crate::ui::welcome::render_welcome;
use crate::viewers::{ViewerCallbacks, render_document_view};
use gpui::{
    ClipboardItem, Context, ExternalPaths, FocusHandle, Focusable, KeyDownEvent, ParentElement,
    Render, Styled, Window, div, prelude::*,
};
use std::path::{Path, PathBuf};

pub struct FilepadApp {
    pub tabs: Vec<TabState>,
    pub active_index: usize,
    pub next_id: u64,
    pub theme: Theme,
    pub find_open: bool,
    pub status_message: Option<String>,
    pub focus_handle: FocusHandle,
}

impl Focusable for FilepadApp {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FilepadApp {
    pub fn new(initial_paths: Vec<PathBuf>, cx: &mut Context<Self>) -> Self {
        let mut app = Self {
            tabs: Vec::new(),
            active_index: 0,
            next_id: 1,
            theme: Theme::for_kind(ThemeKind::Dark),
            find_open: false,
            status_message: None,
            focus_handle: cx.focus_handle(),
        };
        for path in initial_paths {
            app.open_path(&path);
        }
        app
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
        self.status_message = Some("New buffer created".to_string());
        cx.notify();
    }

    pub fn close_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.active_index = 0;
        } else if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        }
        cx.notify();
    }

    pub fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.tabs.len() {
            self.active_index = idx;
            cx.notify();
        }
    }

    pub fn cycle_tab(&mut self, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.active_index = (self.active_index + 1) % self.tabs.len();
            cx.notify();
        }
    }

    pub fn open_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(paths) = rfd::FileDialog::new().pick_files() {
            for path in paths {
                self.open_path(&path);
            }
            cx.notify();
        }
    }

    pub fn open_path(&mut self, path: &Path) {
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
                self.status_message = Some(format!("Opened {}", path.display()));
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
                    self.status_message = Some(format!("Saved {}", path.display()));
                }
                Err(e) => {
                    self.status_message = Some(format!("Save failed: {}", e));
                }
            }
            cx.notify();
        }
    }

    pub fn format_active_json(&mut self, minify: bool, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let result = if minify {
                minify_json(&tab.document.text)
            } else {
                pretty_print_json(&tab.document.text)
            };
            match result {
                Ok(text) => {
                    tab.document.set_text(text);
                    self.status_message = Some(if minify {
                        "JSON minified".to_string()
                    } else {
                        "JSON formatted".to_string()
                    });
                }
                Err(e) => {
                    self.status_message = Some(format!(
                        "Cannot format invalid JSON (Ln {}, Col {})",
                        e.line, e.column
                    ));
                }
            }
            cx.notify();
        }
    }

    pub fn copy_active_to_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            let text = tab.document.text.clone();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.status_message = Some("Copied document to clipboard".to_string());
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
        if let Some(tab) = self.active_tab_mut() {
            if !tab.document.kind.is_binary() {
                let next = tab.document.encoding.next();
                tab.document.set_encoding(next);
                self.status_message = Some(format!("Encoding set to {}", next.label()));
                cx.notify();
            }
        }
    }

    pub fn cycle_line_ending(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if !tab.document.kind.is_binary() {
                let next = tab.document.line_ending.next();
                tab.document.convert_line_ending(next);
                self.status_message = Some(format!("Line endings converted to {}", next.label()));
                cx.notify();
            }
        }
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let next = self.theme.kind.toggle();
        self.theme = Theme::for_kind(next);
        self.status_message = Some(format!("Switched to {} theme", next.label()));
        cx.notify();
    }

    pub fn toggle_find(&mut self, cx: &mut Context<Self>) {
        self.find_open = !self.find_open;
        cx.notify();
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
                "t" if shift => {
                    self.toggle_theme(cx);
                    return;
                }
                "c" => {
                    self.copy_active_to_clipboard(cx);
                    return;
                }
                "v" => {
                    if !self.find_open {
                        if let Some(item) = cx.read_from_clipboard() {
                            if let Some(text) = item.text() {
                                self.insert_text_at_cursor(&text, cx);
                            }
                        }
                    } else if let Some(item) = cx.read_from_clipboard() {
                        if let Some(text) = item.text() {
                            if let Some(tab) = self.active_tab_mut() {
                                tab.document.search_query.push_str(&text);
                                tab.document.search_match_index = 0;
                                cx.notify();
                            }
                        }
                    }
                    return;
                }
                _ => {}
            }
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
                    if let Some(ch) = &ev.keystroke.key_char {
                        if let Some(tab) = self.active_tab_mut() {
                            tab.document.search_query.push_str(ch);
                            tab.document.search_match_index = 0;
                            cx.notify();
                        }
                    }
                }
            }
            return;
        }

        // Navigation & editing in active document
        if self.active_tab().is_none() {
            return;
        }

        match key {
            "up" => self.move_cursor(-1, 0, cx),
            "down" => self.move_cursor(1, 0, cx),
            "left" => self.move_cursor(0, -1, cx),
            "right" => self.move_cursor(0, 1, cx),
            "pageup" => self.move_cursor(-20, 0, cx),
            "pagedown" => self.move_cursor(20, 0, cx),
            "home" => {
                if let Some(tab) = self.active_tab_mut() {
                    tab.document.cursor_col = 0;
                    cx.notify();
                }
            }
            "end" => {
                if let Some(tab) = self.active_tab_mut() {
                    let len = tab
                        .document
                        .text
                        .split('\n')
                        .nth(tab.document.cursor_line)
                        .map(|l| l.strip_suffix('\r').unwrap_or(l).chars().count())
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
                if !ctrl {
                    if let Some(ch) = &ev.keystroke.key_char {
                        self.insert_text_at_cursor(ch, cx);
                    }
                }
            }
        }
    }

    fn cursor_byte_offset(doc: &Document) -> usize {
        let mut offset = 0usize;
        for (i, line) in doc.text.split('\n').enumerate() {
            let line_clean = line.strip_suffix('\r').unwrap_or(line);
            if i == doc.cursor_line {
                let col_byte = line_clean
                    .char_indices()
                    .nth(doc.cursor_col)
                    .map(|(b, _)| b)
                    .unwrap_or(line_clean.len());
                return (offset + col_byte).min(doc.text.len());
            }
            offset += line.len() + 1;
        }
        doc.text.len()
    }

    fn insert_text_at_cursor(&mut self, insert: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only {
                return;
            }
            let pos = Self::cursor_byte_offset(&tab.document);
            let mut text = tab.document.text.clone();
            let pos = pos.min(text.len());
            text.insert_str(pos, insert);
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
            tab.document.set_text(text);
            cx.notify();
        }
    }

    fn backspace_at_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            let pos = Self::cursor_byte_offset(&tab.document);
            if pos == 0 {
                return;
            }
            let mut text = tab.document.text.clone();
            let prev = text[..pos]
                .char_indices()
                .last()
                .map(|(i, _)| i)
                .unwrap_or(0);
            let removed = text.remove(prev);
            if removed == '\n' {
                tab.document.cursor_line = tab.document.cursor_line.saturating_sub(1);
                tab.document.cursor_col = text
                    .split('\n')
                    .nth(tab.document.cursor_line)
                    .map(|l| l.strip_suffix('\r').unwrap_or(l).chars().count())
                    .unwrap_or(0);
            } else {
                tab.document.cursor_col = tab.document.cursor_col.saturating_sub(1);
            }
            tab.document.set_text(text);
            cx.notify();
        }
    }

    fn delete_at_cursor(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            if tab.document.read_only || tab.document.text.is_empty() {
                return;
            }
            let pos = Self::cursor_byte_offset(&tab.document);
            if pos >= tab.document.text.len() {
                return;
            }
            let mut text = tab.document.text.clone();
            text.remove(pos);
            tab.document.set_text(text);
            cx.notify();
        }
    }

    fn move_cursor(&mut self, dline: isize, dcol: isize, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab_mut() {
            let line_count = tab.document.text.split('\n').count().max(1);
            let next_line = (tab.document.cursor_line as isize + dline)
                .clamp(0, line_count.saturating_sub(1) as isize) as usize;
            let line_len = tab
                .document
                .text
                .split('\n')
                .nth(next_line)
                .map(|l| l.strip_suffix('\r').unwrap_or(l).chars().count())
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
        let active_doc = self.active_tab().map(|t| &t.document);
        let active_scroll = self
            .active_tab()
            .map(|t| t.scroll_offset_lines)
            .unwrap_or(0);
        let is_focused = self.focus_handle.is_focused(window);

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
            render_document_view(
                doc,
                &theme,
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

        let e_enc = cx.entity().clone();
        let e_eol = cx.entity().clone();
        let e_thm = cx.entity().clone();
        let e_fnd = cx.entity().clone();
        let status_bar = render_status_bar(
            active_doc,
            &theme,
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

        let mut root = div()
            .id("filepad-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                for path in paths.paths() {
                    this.open_path(path);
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

        if let Some(fb) = find_bar {
            root = root.child(fb);
        }

        root.child(div().flex_1().w_full().overflow_hidden().child(content))
            .child(status_bar)
    }
}
