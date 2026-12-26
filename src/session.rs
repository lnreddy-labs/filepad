//! Lightweight session persistence for open tabs, active index, and theme.

use crate::theme::ThemeKind;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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

/// User-configurable application settings stored in `settings.json` next to `session.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub font_family: Option<String>,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default)]
    pub word_wrap: bool,
    #[serde(default = "default_tab_size")]
    pub tab_size: usize,
    #[serde(default = "default_use_spaces")]
    pub use_spaces: bool,
    #[serde(default)]
    pub external_diff_tool: Option<String>,
    #[serde(default)]
    pub follow_logs_default: bool,
    #[serde(default)]
    pub sidebar_open: bool,
}

fn default_font_size() -> f32 {
    13.5
}

fn default_tab_size() -> usize {
    4
}

fn default_use_spaces() -> bool {
    true
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 13.5,
            word_wrap: false,
            tab_size: 4,
            use_spaces: true,
            external_diff_tool: None,
            follow_logs_default: false,
            sidebar_open: false,
        }
    }
}

/// Unsaved buffer persisted for crash recovery.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveredBuffer {
    pub id: u64,
    pub title: String,
    #[serde(default)]
    pub original_path: Option<PathBuf>,
    pub text: String,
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

/// Resolve the path to `settings.json` next to `session.json`.
pub fn settings_file_path() -> Option<PathBuf> {
    session_file_path()?
        .parent()
        .map(|dir| dir.join("settings.json"))
}

/// Resolve the crash recovery directory (`<config_dir>/filepad/recovery/`).
pub fn recovery_dir() -> Option<PathBuf> {
    session_file_path()?
        .parent()
        .map(|dir| dir.join("recovery"))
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

/// Load application settings from `settings.json`, returning defaults if missing or invalid.
pub fn load_settings() -> AppSettings {
    let Some(path) = settings_file_path() else {
        return AppSettings::default();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return AppSettings::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Save application settings as pretty-printed JSON to `settings.json`.
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    let Some(path) = settings_file_path() else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(settings)?;
    std::fs::write(path, json)?;
    Ok(())
}

/// Persist an unsaved buffer to the crash recovery directory.
pub fn save_recovery_buffer(
    id: u64,
    title: &str,
    original_path: Option<&Path>,
    text: &str,
) -> Result<()> {
    let Some(dir) = recovery_dir() else {
        return Ok(());
    };
    std::fs::create_dir_all(&dir)?;
    let entry = RecoveredBuffer {
        id,
        title: title.to_string(),
        original_path: original_path.map(Path::to_path_buf),
        text: text.to_string(),
    };
    let json = serde_json::to_string(&entry)?;
    std::fs::write(dir.join(format!("{id}.json")), json)?;
    Ok(())
}

/// Load all persisted crash recovery buffers, sorted by `id`.
pub fn load_recovery_buffers() -> Vec<RecoveredBuffer> {
    let Some(dir) = recovery_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut buffers = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(buf) = serde_json::from_str::<RecoveredBuffer>(&raw) {
                buffers.push(buf);
            }
        }
    }
    buffers.sort_by_key(|b| b.id);
    buffers
}

/// Remove a single persisted crash recovery buffer by document `id`.
pub fn remove_recovery_buffer(id: u64) {
    if let Some(dir) = recovery_dir() {
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
}

/// Remove all persisted crash recovery buffers.
pub fn clear_all_recovery_buffers() {
    let Some(dir) = recovery_dir() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            let _ = std::fs::remove_file(path);
        }
    }
}
