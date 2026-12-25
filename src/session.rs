//! Lightweight session persistence for open tabs, active index, and theme.

use crate::theme::ThemeKind;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Maximum number of recent file paths retained in the session.
pub const MAX_RECENT_FILES: usize = 10;

/// Per-tab metadata persisted across sessions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSessionMeta {
    pub path: PathBuf,
    #[serde(default)]
    pub view_mode: String,
    #[serde(default)]
    pub cursor_line: usize,
    #[serde(default)]
    pub cursor_col: usize,
    #[serde(default)]
    pub scroll_offset_lines: usize,
}

/// Persisted workspace state stored in `%APPDATA%\filepad\session.json` (or fallback config dir).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    #[serde(default)]
    pub open_paths: Vec<PathBuf>,
    #[serde(default)]
    pub active_tab_index: usize,
    #[serde(default = "default_dark_theme")]
    pub dark_theme: bool,
    #[serde(default)]
    pub recent_files: Vec<PathBuf>,
    #[serde(default)]
    pub tab_meta: Vec<TabSessionMeta>,
}

fn default_dark_theme() -> bool {
    true
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            open_paths: Vec::new(),
            active_tab_index: 0,
            dark_theme: true,
            recent_files: Vec::new(),
            tab_meta: Vec::new(),
        }
    }
}

impl SessionState {
    pub fn new(open_paths: Vec<PathBuf>, active_tab_index: usize, theme: ThemeKind) -> Self {
        Self {
            open_paths,
            active_tab_index,
            dark_theme: matches!(theme, ThemeKind::Dark),
            recent_files: Vec::new(),
            tab_meta: Vec::new(),
        }
    }

    pub fn theme_kind(&self) -> ThemeKind {
        if self.dark_theme {
            ThemeKind::Dark
        } else {
            ThemeKind::Light
        }
    }

    /// Record a file path in `recent_files` (deduplicated, newest first, capped at 10).
    pub fn record_recent_file(&mut self, path: PathBuf) {
        self.recent_files.retain(|p| p != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(MAX_RECENT_FILES);
    }
}

/// Resolve the path to `session.json`.
pub fn session_file_path() -> Option<PathBuf> {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return Some(PathBuf::from(appdata).join("filepad").join("session.json"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(xdg).join("filepad").join("session.json"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return Some(PathBuf::from(home).join(".filepad").join("session.json"));
    }
    None
}

/// Load the last saved session state, returning defaults if missing or invalid.
pub fn load_session() -> SessionState {
    let Some(path) = session_file_path() else {
        return SessionState::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return SessionState::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Save the session state as pretty-printed JSON.
pub fn save_session(state: &SessionState) -> Result<()> {
    let Some(path) = session_file_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(state)?;
    std::fs::write(path, json)?;
    Ok(())
}
