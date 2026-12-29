//! Session persistence, portable mode, atomic/hardened storage, scratchpads,
//! CLI argument parsing, and pure-std single-instance IPC.

use crate::theme::ThemeKind;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum number of recent file paths retained in the session.
pub const MAX_RECENT_FILES: usize = 10;

/// Maximum length (in Unicode scalar values) for auto-derived scratchpad titles.
const AUTO_TITLE_MAX_CHARS: usize = 36;

/// Maximum size in bytes accepted for a single IPC message frame (1 MiB).
const MAX_IPC_MESSAGE_BYTES: usize = 1024 * 1024;

/// Default sensitive filename/path globs excluded from crash recovery snapshots.
pub const DEFAULT_RECOVERY_EXCLUDE_GLOBS: &[&str] = &[
    ".env", ".env.*", "*.pem", "*.key", "id_rsa", "*.p12", "*.pfx",
];

static PORTABLE_MODE_FLAG: AtomicBool = AtomicBool::new(false);
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);
static BUFFER_ID_COUNTER: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// Portable mode & path resolution
// ---------------------------------------------------------------------------

/// Explicitly enable or disable the CLI-requested portable mode flag.
///
/// Note that [`is_portable_mode`] also returns `true` whenever a `portable.flag`
/// or `.portable` marker file exists next to the running executable.
pub fn set_portable_mode(enabled: bool) {
    PORTABLE_MODE_FLAG.store(enabled, Ordering::SeqCst);
}

/// Returns `true` if portable mode is active, either because [`set_portable_mode(true)`]
/// was called (e.g. via `--portable`) or because `portable.flag` / `.portable` exists
/// in the directory containing the current executable.
pub fn is_portable_mode() -> bool {
    if PORTABLE_MODE_FLAG.load(Ordering::SeqCst) {
        return true;
    }
    current_exe_dir()
        .map(|dir| has_portable_marker(&dir))
        .unwrap_or(false)
}

/// Check whether `dir` contains a portable mode marker file (`portable.flag` or `.portable`).
pub fn has_portable_marker(dir: &Path) -> bool {
    dir.join("portable.flag").exists() || dir.join(".portable").exists()
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

/// Resolve the base configuration/data directory given explicit portable state and exe dir.
///
/// When `portable` is `true`, returns `<exe_dir>/filepad_data` and never inspects
/// `%APPDATA%`, `$XDG_CONFIG_HOME`, or `$HOME`.
pub fn resolve_config_dir(portable: bool, exe_dir: Option<&Path>) -> Option<PathBuf> {
    if portable {
        return exe_dir.map(|d| d.join("filepad_data"));
    }
    if let Some(appdata) = std::env::var_os("APPDATA")
        && !appdata.is_empty()
    {
        return Some(PathBuf::from(appdata).join("filepad"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("filepad"));
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
        && !home.is_empty()
    {
        return Some(PathBuf::from(home).join(".filepad"));
    }
    None
}

/// Resolve the active FilePad data directory (portable `<exe_dir>/filepad_data/` or OS config dir).
pub fn config_dir() -> Option<PathBuf> {
    let exe_dir = current_exe_dir();
    let portable = PORTABLE_MODE_FLAG.load(Ordering::SeqCst)
        || exe_dir.as_deref().map(has_portable_marker).unwrap_or(false);
    resolve_config_dir(portable, exe_dir.as_deref())
}

/// Resolve the path to `session.json`.
pub fn session_file_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("session.json"))
}

/// Resolve the path to `settings.json` next to `session.json`.
pub fn settings_file_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("settings.json"))
}

/// Resolve the crash recovery directory (`<data_dir>/recovery/`).
pub fn recovery_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("recovery"))
}

/// Resolve the persistent scratchpads directory (`<data_dir>/scratchpads/`).
pub fn scratchpads_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("scratchpads"))
}

/// Resolve the path to `tools.json` (`<data_dir>/tools.json`).
pub fn tools_file_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("tools.json"))
}

/// Resolve the path to `ipc.lock` (`<data_dir>/ipc.lock`).
pub fn ipc_lock_path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("ipc.lock"))
}

// ---------------------------------------------------------------------------
// Atomic writes & security hardening
// ---------------------------------------------------------------------------

/// Atomically write `bytes` to `path` via a sibling temporary file
/// (`<path>.tmp.<pid>.<counter>`), flushing before renaming into place.
///
/// When `restrict_perms` is `true` on Unix, the file mode is set to `0o600`
/// (owner read/write only) before any data is written and verified prior to rename.
pub fn atomic_write_file(path: &Path, bytes: &[u8], restrict_perms: bool) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let pid = std::process::id();
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_string());
    let tmp_name = format!("{file_name}.tmp.{pid}.{counter}");
    let tmp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };

    let write_res: Result<()> = (|| {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            if restrict_perms {
                opts.mode(0o600);
            }
        }

        let mut file = opts
            .open(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;

        #[cfg(unix)]
        if restrict_perms {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))?;
        }

        #[cfg(not(unix))]
        let _ = restrict_perms;

        file.write_all(bytes)?;
        file.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    #[cfg(windows)]
    {
        if let Err(err) = std::fs::rename(&tmp_path, path) {
            if path.exists() {
                let backup_name = format!("{file_name}.bak.{pid}.{counter}");
                let backup_path = match path.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => parent.join(backup_name),
                    _ => PathBuf::from(backup_name),
                };
                let _ = std::fs::remove_file(&backup_path);
                if std::fs::rename(path, &backup_path).is_ok() {
                    match std::fs::rename(&tmp_path, path) {
                        Ok(()) => {
                            let _ = std::fs::remove_file(&backup_path);
                        }
                        Err(rename_err) => {
                            let _ = std::fs::rename(&backup_path, path);
                            let _ = std::fs::remove_file(&tmp_path);
                            return Err(rename_err.into());
                        }
                    }
                } else {
                    if let Err(rm_err) = std::fs::remove_file(path) {
                        let _ = std::fs::remove_file(&tmp_path);
                        return Err(rm_err.into());
                    }
                    if let Err(rename_err) = std::fs::rename(&tmp_path, path) {
                        let _ = std::fs::remove_file(&tmp_path);
                        return Err(rename_err.into());
                    }
                }
            } else {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err.into());
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Err(err) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err.into());
        }
    }

    Ok(())
}

/// Return the default list of sensitive recovery exclusion glob patterns.
pub fn default_recovery_exclude_globs() -> Vec<String> {
    DEFAULT_RECOVERY_EXCLUDE_GLOBS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

/// Returns `true` if `path` matches any built-in sensitive pattern (`.env`, `.env.*`,
/// `*.pem`, `*.key`, `id_rsa`, `*.p12`, `*.pfx`) or any user-supplied glob in `globs`.
pub fn should_exclude_from_recovery(path: Option<&Path>, globs: &[String]) -> bool {
    let Some(path) = path else {
        return false;
    };

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let full_normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();

    let matches_pattern = |raw_pat: &str| -> bool {
        let pat = raw_pat.trim().replace('\\', "/").to_ascii_lowercase();
        if pat.is_empty() {
            return false;
        }
        if pat.contains('/') {
            // Match against full normalized path or any path suffix starting at a segment boundary.
            if glob_match(&pat, &full_normalized) {
                return true;
            }
            let pat_trimmed = pat.trim_start_matches('/');
            for (idx, ch) in full_normalized.char_indices() {
                if ch == '/' && glob_match(pat_trimmed, &full_normalized[idx + 1..]) {
                    return true;
                }
            }
            false
        } else {
            !file_name.is_empty() && glob_match(&pat, &file_name)
        }
    };

    DEFAULT_RECOVERY_EXCLUDE_GLOBS
        .iter()
        .any(|p| matches_pattern(p))
        || globs.iter().any(|p| matches_pattern(p))
}

/// Simple iterative glob matcher supporting `*` (zero or more chars) and `?` (single char).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

// ---------------------------------------------------------------------------
// SessionState, AppSettings, ExternalToolConfig
// ---------------------------------------------------------------------------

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

/// Persisted workspace state stored in `session.json`.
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
    #[serde(default)]
    pub window_bounds: Option<[f32; 4]>,
    #[serde(default)]
    pub open_folder: Option<String>,
    #[serde(default)]
    pub pinned_paths: Vec<String>,
    #[serde(default)]
    pub closed_tabs: Vec<String>,
    #[serde(default)]
    pub scratchpad_ids: Vec<String>,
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
            window_bounds: None,
            open_folder: None,
            pinned_paths: Vec::new(),
            closed_tabs: Vec::new(),
            scratchpad_ids: Vec::new(),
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
            window_bounds: None,
            open_folder: None,
            pinned_paths: Vec::new(),
            closed_tabs: Vec::new(),
            scratchpad_ids: Vec::new(),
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

/// Configuration for a user-defined external CLI tool pipeline entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ExternalToolConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub pass_selection: bool,
    #[serde(default)]
    pub replace_selection: bool,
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
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_line_height")]
    pub line_height: f32,
    #[serde(default)]
    pub show_whitespace: bool,
    #[serde(default)]
    pub show_indent_guides: bool,
    #[serde(default = "default_eol")]
    pub default_eol: String,
    #[serde(default = "default_encoding")]
    pub default_encoding: String,
    #[serde(default)]
    pub trim_trailing_whitespace_on_save: bool,
    #[serde(default)]
    pub ensure_final_newline: bool,
    #[serde(default = "default_auto_reload_clean_files")]
    pub auto_reload_clean_files: bool,
    #[serde(default = "default_streaming_threshold_mb")]
    pub streaming_threshold_mb: usize,
    #[serde(default = "default_recovery_exclude_globs")]
    pub recovery_exclude_globs: Vec<String>,
    #[serde(default)]
    pub external_tools: Vec<ExternalToolConfig>,
    #[serde(default = "default_keybinding_preset")]
    pub keybinding_preset: String,
    #[serde(default)]
    pub check_updates_opt_in: bool,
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

fn default_theme() -> String {
    "dark".to_string()
}

fn default_line_height() -> f32 {
    1.45
}

fn default_eol() -> String {
    "lf".to_string()
}

fn default_encoding() -> String {
    "utf-8".to_string()
}

fn default_auto_reload_clean_files() -> bool {
    true
}

fn default_streaming_threshold_mb() -> usize {
    16
}

fn default_keybinding_preset() -> String {
    "default".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: default_font_size(),
            word_wrap: false,
            tab_size: default_tab_size(),
            use_spaces: default_use_spaces(),
            external_diff_tool: None,
            follow_logs_default: false,
            sidebar_open: false,
            theme: default_theme(),
            line_height: default_line_height(),
            show_whitespace: false,
            show_indent_guides: false,
            default_eol: default_eol(),
            default_encoding: default_encoding(),
            trim_trailing_whitespace_on_save: false,
            ensure_final_newline: false,
            auto_reload_clean_files: default_auto_reload_clean_files(),
            streaming_threshold_mb: default_streaming_threshold_mb(),
            recovery_exclude_globs: default_recovery_exclude_globs(),
            external_tools: Vec::new(),
            keybinding_preset: default_keybinding_preset(),
            check_updates_opt_in: false,
        }
    }
}

/// Split a command line string into argv-style tokens, respecting single and double quotes
/// while preserving Windows-style backslash paths (e.g. `"C:\Program Files\App\tool.exe" --diff`).
pub fn parse_command_line_args(cmd: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;

    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        match quote {
            Some('\'') => {
                if ch == '\'' {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            Some('"') => {
                if ch == '"' {
                    quote = None;
                } else if ch == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    if next == '"' || next == '\\' {
                        current.push(next);
                        i += 1;
                    } else {
                        current.push(ch);
                    }
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch.is_whitespace() {
                    if in_token {
                        args.push(std::mem::take(&mut current));
                        in_token = false;
                    }
                } else if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                    in_token = true;
                } else if ch == '\\' && i + 1 < chars.len() {
                    let next = chars[i + 1];
                    if next.is_whitespace() || next == '"' || next == '\'' {
                        current.push(next);
                        in_token = true;
                        i += 1;
                    } else {
                        current.push(ch);
                        in_token = true;
                    }
                } else {
                    current.push(ch);
                    in_token = true;
                }
            }
            Some(_) => unreachable!(),
        }
        i += 1;
    }

    if in_token {
        args.push(current);
    }

    args
}

// ---------------------------------------------------------------------------
// Session, settings, and external tools persistence
// ---------------------------------------------------------------------------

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

/// Save the session state atomically as pretty-printed JSON.
pub fn save_session(state: &SessionState) -> Result<()> {
    let Some(path) = session_file_path() else {
        return Ok(());
    };
    let json = serde_json::to_string_pretty(state)?;
    atomic_write_file(&path, json.as_bytes(), true)?;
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

/// Save application settings atomically as pretty-printed JSON to `settings.json`.
pub fn save_settings(settings: &AppSettings) -> Result<()> {
    let Some(path) = settings_file_path() else {
        return Ok(());
    };
    let json = serde_json::to_string_pretty(settings)?;
    atomic_write_file(&path, json.as_bytes(), true)?;
    Ok(())
}

/// Load external tool definitions from `tools.json`, returning an empty list if missing or invalid.
pub fn load_external_tools() -> Vec<ExternalToolConfig> {
    let Some(path) = tools_file_path() else {
        return Vec::new();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

/// Save external tool definitions atomically to `tools.json`.
pub fn save_external_tools(tools: &[ExternalToolConfig]) -> Result<()> {
    let Some(path) = tools_file_path() else {
        return Ok(());
    };
    let json = serde_json::to_string_pretty(tools)?;
    atomic_write_file(&path, json.as_bytes(), true)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Collision-free recovery IDs, crash recovery, & persistent scratchpads
// ---------------------------------------------------------------------------

fn now_epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Generate a collision-free, filesystem-safe buffer identifier combining
/// UTC epoch milliseconds, process ID, and an atomic counter.
pub fn generate_unique_buffer_id() -> String {
    let millis = now_epoch_millis();
    let pid = std::process::id();
    let seq = BUFFER_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{millis}-{pid}-{seq}")
}

fn sanitize_storage_id(id: &str) -> String {
    let sanitized: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        generate_unique_buffer_id()
    } else {
        sanitized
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
    #[serde(default)]
    pub buffer_id: Option<String>,
}

/// Persist an unsaved buffer to the crash recovery directory using a legacy numeric ID.
pub fn save_recovery_buffer(
    id: u64,
    title: &str,
    original_path: Option<&Path>,
    text: &str,
) -> Result<()> {
    let Some(dir) = recovery_dir() else {
        return Ok(());
    };
    save_recovery_buffer_in_dir(&dir, None, id, title, original_path, text)
}

/// Persist an unsaved buffer to the crash recovery directory using a collision-free string ID.
pub fn save_recovery_buffer_by_id(
    buffer_id: &str,
    id: u64,
    title: &str,
    original_path: Option<&Path>,
    text: &str,
) -> Result<()> {
    let Some(dir) = recovery_dir() else {
        return Ok(());
    };
    save_recovery_buffer_in_dir(&dir, Some(buffer_id), id, title, original_path, text)
}

fn save_recovery_buffer_in_dir(
    dir: &Path,
    buffer_id: Option<&str>,
    id: u64,
    title: &str,
    original_path: Option<&Path>,
    text: &str,
) -> Result<()> {
    let file_stem = match buffer_id {
        Some(bid) => sanitize_storage_id(bid),
        None => id.to_string(),
    };
    let entry = RecoveredBuffer {
        id,
        title: title.to_string(),
        original_path: original_path.map(Path::to_path_buf),
        text: text.to_string(),
        buffer_id: buffer_id.map(ToString::to_string),
    };
    let json = serde_json::to_string(&entry)?;
    atomic_write_file(
        &dir.join(format!("{file_stem}.json")),
        json.as_bytes(),
        true,
    )?;
    Ok(())
}

/// Load all persisted crash recovery buffers, sorted by `(id, buffer_id)`.
pub fn load_recovery_buffers() -> Vec<RecoveredBuffer> {
    let Some(dir) = recovery_dir() else {
        return Vec::new();
    };
    load_recovery_buffers_in_dir(&dir)
}

fn load_recovery_buffers_in_dir(dir: &Path) -> Vec<RecoveredBuffer> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut buffers = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(buf) = serde_json::from_str::<RecoveredBuffer>(&raw)
        {
            buffers.push(buf);
        }
    }
    buffers.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.buffer_id.cmp(&b.buffer_id)));
    buffers
}

/// Remove a single persisted crash recovery buffer by legacy numeric document `id`.
pub fn remove_recovery_buffer(id: u64) {
    if let Some(dir) = recovery_dir() {
        let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
    }
}

/// Remove a single persisted crash recovery buffer by collision-free string `buffer_id`.
pub fn remove_recovery_buffer_by_id(buffer_id: &str) {
    if let Some(dir) = recovery_dir() {
        let safe = sanitize_storage_id(buffer_id);
        let _ = std::fs::remove_file(dir.join(format!("{safe}.json")));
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

/// Persistent auto-titled scratchpad buffer stored under `<data_dir>/scratchpads/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScratchpadEntry {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub pinned: bool,
}

impl ScratchpadEntry {
    /// Create a new scratchpad with a collision-free ID and auto-derived title.
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        let now = now_epoch_millis();
        Self {
            id: generate_unique_buffer_id(),
            title: derive_auto_title(&text),
            text,
            created_at_ms: now,
            updated_at_ms: now,
            pinned: false,
        }
    }
}

/// Derive a concise display title from the first non-empty line of `text`,
/// trimmed to at most 36 characters (with a trailing `…` if truncated).
pub fn derive_auto_title(text: &str) -> String {
    let Some(first_line) = text.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return "Untitled".to_string();
    };

    // Collapse internal whitespace (tabs/spaces) into single spaces for clean tab labels.
    let collapsed: String = first_line.split_whitespace().collect::<Vec<_>>().join(" ");
    let char_count = collapsed.chars().count();
    if char_count <= AUTO_TITLE_MAX_CHARS {
        return collapsed;
    }

    let truncated: String = collapsed
        .chars()
        .take(AUTO_TITLE_MAX_CHARS.saturating_sub(1))
        .collect();
    format!("{}…", truncated.trim_end())
}

/// Save a scratchpad atomically to `<data_dir>/scratchpads/<id>.json`.
pub fn save_scratchpad(entry: &ScratchpadEntry) -> Result<()> {
    let Some(dir) = scratchpads_dir() else {
        return Ok(());
    };
    save_scratchpad_in_dir(&dir, entry)
}

fn save_scratchpad_in_dir(dir: &Path, entry: &ScratchpadEntry) -> Result<()> {
    let safe_id = sanitize_storage_id(&entry.id);
    let json = serde_json::to_string_pretty(entry)?;
    atomic_write_file(&dir.join(format!("{safe_id}.json")), json.as_bytes(), true)?;
    Ok(())
}

/// Load all persisted scratchpads, sorted by `updated_at_ms` descending (newest first).
pub fn load_scratchpads() -> Vec<ScratchpadEntry> {
    let Some(dir) = scratchpads_dir() else {
        return Vec::new();
    };
    load_scratchpads_in_dir(&dir)
}

fn load_scratchpads_in_dir(dir: &Path) -> Vec<ScratchpadEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(pad) = serde_json::from_str::<ScratchpadEntry>(&raw)
        {
            items.push(pad);
        }
    }
    items.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.id.cmp(&b.id))
    });
    items
}

/// Delete a persisted scratchpad by its ID. Succeeds if the file does not exist.
pub fn delete_scratchpad(id: &str) -> Result<()> {
    let Some(dir) = scratchpads_dir() else {
        return Ok(());
    };
    delete_scratchpad_in_dir(&dir, id)
}

fn delete_scratchpad_in_dir(dir: &Path, id: &str) -> Result<()> {
    let safe_id = sanitize_storage_id(id);
    let path = dir.join(format!("{safe_id}.json"));
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

// ---------------------------------------------------------------------------
// CLI Argument Parser
// ---------------------------------------------------------------------------

/// A positional file or folder target parsed from CLI arguments, with optional
/// 1-based line and column jump coordinates (`path:line[:col]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileOpenTarget {
    pub path: PathBuf,
    #[serde(default)]
    pub line: Option<usize>,
    #[serde(default)]
    pub col: Option<usize>,
}

/// Parsed command-line options for FilePad.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CliArgs {
    pub show_help: bool,
    pub show_version: bool,
    pub diff_pair: Option<(PathBuf, PathBuf)>,
    pub goto_line: Option<usize>,
    pub read_only: bool,
    pub new_window: bool,
    pub portable: bool,
    pub read_stdin: bool,
    pub targets: Vec<FileOpenTarget>,
}

/// Parse a single path string that may optionally end with `:line` or `:line:col`,
/// without breaking Windows drive letters such as `C:\foo\bar.rs:42` or `C:\path:12:4`.
pub fn parse_file_open_target(raw: &str) -> FileOpenTarget {
    // If an exact file/folder with this literal name exists on disk, open it directly.
    if !raw.is_empty() && Path::new(raw).exists() {
        return FileOpenTarget {
            path: PathBuf::from(raw),
            line: None,
            col: None,
        };
    }

    // Protect Windows drive prefix (e.g. "C:" at bytes 0..2).
    let min_split_idx =
        if raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':' {
            2
        } else {
            0
        };

    if let Some((prefix1, num1)) = split_trailing_positive_int(raw, min_split_idx) {
        if let Some((prefix2, num2)) = split_trailing_positive_int(prefix1, min_split_idx) {
            return FileOpenTarget {
                path: PathBuf::from(prefix2),
                line: Some(num2),
                col: Some(num1),
            };
        }
        return FileOpenTarget {
            path: PathBuf::from(prefix1),
            line: Some(num1),
            col: None,
        };
    }

    FileOpenTarget {
        path: PathBuf::from(raw),
        line: None,
        col: None,
    }
}

fn split_trailing_positive_int(s: &str, min_split_idx: usize) -> Option<(&str, usize)> {
    let colon_idx = s.rfind(':')?;
    if colon_idx <= min_split_idx {
        return None;
    }
    let suffix = &s[colon_idx + 1..];
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: usize = suffix.parse().ok()?;
    if value == 0 {
        return None;
    }
    Some((&s[..colon_idx], value))
}

fn parse_positive_line_arg(val: &str, flag: &str) -> Result<usize, String> {
    let n: usize = val
        .parse()
        .map_err(|_| format!("Invalid line number for {flag}: '{val}' (expected integer >= 1)"))?;
    if n == 0 {
        return Err(format!(
            "Invalid line number for {flag}: '0' (line numbers start at 1)"
        ));
    }
    Ok(n)
}

/// Parse CLI arguments (excluding `argv[0]`, e.g. `std::env::args().skip(1)`).
pub fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let items: Vec<String> = args.into_iter().map(|s| s.as_ref().to_string()).collect();
    let mut cli = CliArgs::default();
    let mut i = 0;
    let mut positional_only = false;

    while i < items.len() {
        let arg = &items[i];

        if positional_only {
            cli.targets.push(parse_file_open_target(arg));
            i += 1;
            continue;
        }

        match arg.as_str() {
            "--" => {
                positional_only = true;
            }
            "--help" | "-h" => {
                cli.show_help = true;
            }
            "--version" | "-V" => {
                cli.show_version = true;
            }
            "--read-only" | "-r" => {
                cli.read_only = true;
            }
            "--new-window" | "-n" => {
                cli.new_window = true;
            }
            "--portable" => {
                cli.portable = true;
            }
            "-" => {
                cli.read_stdin = true;
            }
            "--diff" => {
                if i + 2 >= items.len() {
                    return Err("--diff requires two file paths: --diff <file_a> <file_b>".into());
                }
                cli.diff_pair = Some((PathBuf::from(&items[i + 1]), PathBuf::from(&items[i + 2])));
                i += 2;
            }
            "--line" | "-l" => {
                if i + 1 >= items.len() {
                    return Err(format!("{arg} requires a line number argument"));
                }
                let line = parse_positive_line_arg(&items[i + 1], arg)?;
                cli.goto_line = Some(line);
                i += 1;
            }
            s if s.starts_with("--line=") => {
                let val = &s["--line=".len()..];
                cli.goto_line = Some(parse_positive_line_arg(val, "--line")?);
            }
            s if s.starts_with("-l=") => {
                let val = &s["-l=".len()..];
                cli.goto_line = Some(parse_positive_line_arg(val, "-l")?);
            }
            s if s.starts_with('-') => {
                return Err(format!("Unknown option: {s}"));
            }
            _ => {
                cli.targets.push(parse_file_open_target(arg));
            }
        }

        i += 1;
    }

    if let Some(line) = cli.goto_line {
        for target in &mut cli.targets {
            if target.line.is_none() {
                target.line = Some(line);
            }
        }
    }

    Ok(cli)
}

/// Format CLI usage/help text for `--help` / `-h`.
pub fn format_cli_help(version: &str) -> String {
    format!(
        "FilePad {version} — Fast, multi-format desktop Notepad alternative\n\
         \n\
         USAGE:\n\
         \x20   filepad [OPTIONS] [FILE[:LINE[:COL]] ...]\n\
         \x20   filepad --diff <FILE_A> <FILE_B>\n\
         \x20   <command> | filepad -\n\
         \n\
         OPTIONS:\n\
         \x20   -h, --help                Show this help message and exit\n\
         \x20   -V, --version             Show version information and exit\n\
         \x20       --diff <A> <B>        Open two files side-by-side in diff view\n\
         \x20   -l, --line <N>            Jump to 1-based line number N\n\
         \x20   -r, --read-only           Open files in read-only mode\n\
         \x20   -n, --new-window          Launch a new window instead of reusing an existing instance\n\
         \x20       --portable            Store config, session, recovery, and scratchpads next to executable\n\
         \x20   -                         Read buffer content from standard input (stdin)\n\
         \n\
         EXAMPLES:\n\
         \x20   filepad README.md src/main.rs:42:10\n\
         \x20   filepad --diff old.json new.json\n\
         \x20   git diff | filepad -\n"
    )
}

// ---------------------------------------------------------------------------
// Single-Instance IPC (pure std: Unix domain socket + TCP loopback with nonce)
// ---------------------------------------------------------------------------

/// Message sent from a secondary CLI invocation to the running FilePad instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IpcMessage {
    OpenFiles {
        targets: Vec<FileOpenTarget>,
        #[serde(default)]
        read_only: bool,
    },
    OpenDiff {
        left: PathBuf,
        right: PathBuf,
    },
    FocusWindow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IpcEnvelope {
    #[serde(default)]
    nonce: Option<String>,
    message: IpcMessage,
}

#[derive(Debug, Clone)]
enum WakeTarget {
    Tcp(SocketAddr),
    #[cfg(unix)]
    Unix(PathBuf),
}

/// Handle to a running background single-instance IPC listener.
///
/// Dropping the handle signals the listener thread to shut down and removes
/// the associated socket or lock file.
pub struct IpcListenerHandle {
    shutdown: Arc<AtomicBool>,
    wake_target: WakeTarget,
    cleanup_path: PathBuf,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

impl IpcListenerHandle {
    /// Stop the IPC listener thread and clean up its endpoint file.
    pub fn stop(&mut self) {
        let Some(handle) = self.join_handle.take() else {
            return;
        };
        self.shutdown.store(true, Ordering::SeqCst);
        match &self.wake_target {
            WakeTarget::Tcp(addr) => {
                let _ = TcpStream::connect_timeout(addr, Duration::from_millis(200));
            }
            #[cfg(unix)]
            WakeTarget::Unix(path) => {
                let _ = std::os::unix::net::UnixStream::connect(path);
            }
        }
        let _ = handle.join();
        let _ = std::fs::remove_file(&self.cleanup_path);
    }
}

impl Drop for IpcListenerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Resolve the Unix domain socket path for single-instance IPC.
#[cfg(unix)]
pub fn ipc_socket_path() -> Option<PathBuf> {
    if is_portable_mode() {
        return config_dir().map(|d| d.join("filepad.sock"));
    }
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return Some(PathBuf::from(runtime_dir).join("filepad.sock"));
    }
    config_dir().map(|d| d.join("filepad.sock"))
}

fn generate_ipc_nonce() -> String {
    let mut out = String::with_capacity(64);
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    for round in 0u64..4 {
        let state = RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u64(round);
        hasher.write_u32(pid);
        hasher.write_u128(nanos);
        hasher.write_u64(TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed));
        let h = hasher.finish();
        out.push_str(&format!("{h:016x}"));
    }
    out
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn read_ipc_line<R: Read>(reader: R) -> Option<String> {
    let mut limited = BufReader::new(reader.take(MAX_IPC_MESSAGE_BYTES as u64));
    let mut line = String::new();
    match limited.read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line),
    }
}

/// Try sending an [`IpcMessage`] to an already-running FilePad instance.
///
/// Returns `true` if a running instance accepted the message.
pub fn try_send_to_running_instance(msg: &IpcMessage) -> bool {
    #[cfg(unix)]
    {
        if let Some(sock_path) = ipc_socket_path()
            && try_send_unix_ipc_at(&sock_path, msg)
        {
            return true;
        }
    }

    if let Some(lock_path) = ipc_lock_path() {
        return try_send_tcp_ipc_at(&lock_path, msg);
    }

    false
}

/// Start a single-instance IPC listener on the platform-appropriate local transport.
///
/// - On Unix: binds a `0o600` Unix domain socket in `$XDG_RUNTIME_DIR` (or `config_dir`),
///   automatically removing a stale socket file if connect fails. Falls back to TCP loopback
///   with a `0o600` nonce file if Unix socket binding fails.
/// - On Windows: binds `127.0.0.1:0` and writes `port:nonce` to `<config_dir>/ipc.lock`.
pub fn start_ipc_listener<F>(on_message: F) -> Result<IpcListenerHandle>
where
    F: Fn(IpcMessage) + Send + 'static,
{
    #[cfg(unix)]
    {
        if let Some(sock_path) = ipc_socket_path() {
            match start_unix_ipc_listener_at(sock_path, on_message) {
                Ok(handle) => return Ok(handle),
                Err((err, on_message)) => {
                    // If another live instance owns the socket, propagate that error;
                    // otherwise fall back to TCP loopback + nonce.
                    if err.to_string().contains("already listening") {
                        return Err(err);
                    }
                    if let Some(lock_path) = ipc_lock_path() {
                        return start_tcp_ipc_listener_at(lock_path, on_message);
                    }
                    return Err(err);
                }
            }
        }
    }

    let lock_path = ipc_lock_path().context("unable to resolve config dir for IPC lock")?;
    start_tcp_ipc_listener_at(lock_path, on_message)
}

/// Start a Unix domain socket IPC listener at `socket_path`.
#[cfg(unix)]
pub fn start_unix_ipc_listener_at<F>(
    socket_path: PathBuf,
    on_message: F,
) -> std::result::Result<IpcListenerHandle, (anyhow::Error, F)>
where
    F: Fn(IpcMessage) + Send + 'static,
{
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};

    if let Some(parent) = socket_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err((e.into(), on_message));
    }

    if socket_path.exists() {
        if UnixStream::connect(&socket_path).is_ok() {
            return Err((
                anyhow::anyhow!("another FilePad instance is already listening"),
                on_message,
            ));
        }
        // Stale socket from a previous crashed process — remove before binding.
        let _ = std::fs::remove_file(&socket_path);
    }

    let listener = match UnixListener::bind(&socket_path) {
        Ok(l) => l,
        Err(e) => return Err((e.into(), on_message)),
    };
    let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));

    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_thread = Arc::clone(&shutdown);
    let cleanup_path = socket_path.clone();

    let join_handle = std::thread::spawn(move || {
        for incoming in listener.incoming() {
            if shutdown_thread.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut stream) = incoming else {
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

            if let Some(line) = read_ipc_line(&stream)
                && let Ok(env) = serde_json::from_str::<IpcEnvelope>(&line)
            {
                on_message(env.message);
                let _ = stream.write_all(b"OK\n");
                let _ = stream.flush();
            }
        }
    });

    Ok(IpcListenerHandle {
        shutdown,
        wake_target: WakeTarget::Unix(socket_path),
        cleanup_path,
        join_handle: Some(join_handle),
    })
}

/// Send an [`IpcMessage`] directly to a Unix domain socket at `socket_path`.
#[cfg(unix)]
pub fn try_send_unix_ipc_at(socket_path: &Path, msg: &IpcMessage) -> bool {
    use std::os::unix::net::UnixStream;

    let Ok(mut stream) = UnixStream::connect(socket_path) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let env = IpcEnvelope {
        nonce: None,
        message: msg.clone(),
    };
    let Ok(mut payload) = serde_json::to_string(&env) else {
        return false;
    };
    payload.push('\n');

    if stream.write_all(payload.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }

    let Some(reply) = read_ipc_line(&stream) else {
        return false;
    };
    reply.trim() == "OK"
}

/// Start a TCP loopback (`127.0.0.1:0`) IPC listener authenticated with a private
/// per-session nonce written to `lock_path` (`port:nonce`).
pub fn start_tcp_ipc_listener_at<F>(lock_path: PathBuf, on_message: F) -> Result<IpcListenerHandle>
where
    F: Fn(IpcMessage) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("failed to bind localhost TCP listener for IPC")?;
    let local_addr = listener.local_addr()?;
    let nonce = generate_ipc_nonce();

    let lock_body = format!("{}:{nonce}\n", local_addr.port());
    atomic_write_file(&lock_path, lock_body.as_bytes(), true)?;

    let shutdown = Arc::new(AtomicBool::new(false));
    let shutdown_thread = Arc::clone(&shutdown);

    let join_handle = std::thread::spawn(move || {
        for incoming in listener.incoming() {
            if shutdown_thread.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut stream) = incoming else {
                continue;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

            if let Some(line) = read_ipc_line(&stream)
                && let Ok(env) = serde_json::from_str::<IpcEnvelope>(&line)
            {
                let valid = env
                    .nonce
                    .as_deref()
                    .map(|n| constant_time_eq(n, &nonce))
                    .unwrap_or(false);
                if valid {
                    on_message(env.message);
                    let _ = stream.write_all(b"OK\n");
                } else {
                    let _ = stream.write_all(b"ERR\n");
                }
                let _ = stream.flush();
            }
        }
    });

    Ok(IpcListenerHandle {
        shutdown,
        wake_target: WakeTarget::Tcp(local_addr),
        cleanup_path: lock_path,
        join_handle: Some(join_handle),
    })
}

/// Send an [`IpcMessage`] to a TCP loopback IPC listener described by `lock_path` (`port:nonce`).
pub fn try_send_tcp_ipc_at(lock_path: &Path, msg: &IpcMessage) -> bool {
    let Ok(raw) = std::fs::read_to_string(lock_path) else {
        return false;
    };
    let trimmed = raw.trim();
    let Some((port_str, nonce)) = trimmed.split_once(':') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    if nonce.is_empty() {
        return false;
    }

    try_send_tcp_ipc_raw(port, nonce, msg)
}

fn try_send_tcp_ipc_raw(port: u16, nonce: &str, msg: &IpcMessage) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));

    let env = IpcEnvelope {
        nonce: Some(nonce.to_string()),
        message: msg.clone(),
    };
    let Ok(mut payload) = serde_json::to_string(&env) else {
        return false;
    };
    payload.push('\n');

    if stream.write_all(payload.as_bytes()).is_err() || stream.flush().is_err() {
        return false;
    }

    let Some(reply) = read_ipc_line(&stream) else {
        return false;
    };
    reply.trim() == "OK"
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, mpsc};

    static PORTABLE_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "filepad_session_test_{label}_{}_{}",
            std::process::id(),
            TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn portable_mode_flag_and_marker_detection() {
        let _guard = PORTABLE_TEST_LOCK.lock().unwrap();
        set_portable_mode(false);
        assert!(!is_portable_mode());

        set_portable_mode(true);
        assert!(is_portable_mode());
        let data_dir = config_dir().expect("portable config_dir");
        assert_eq!(
            data_dir.file_name().and_then(|n| n.to_str()),
            Some("filepad_data")
        );
        assert!(
            session_file_path()
                .unwrap()
                .ends_with(Path::new("filepad_data").join("session.json"))
        );
        assert!(
            settings_file_path()
                .unwrap()
                .ends_with(Path::new("filepad_data").join("settings.json"))
        );
        assert!(
            recovery_dir()
                .unwrap()
                .ends_with(Path::new("filepad_data").join("recovery"))
        );
        assert!(
            scratchpads_dir()
                .unwrap()
                .ends_with(Path::new("filepad_data").join("scratchpads"))
        );
        assert!(
            tools_file_path()
                .unwrap()
                .ends_with(Path::new("filepad_data").join("tools.json"))
        );

        set_portable_mode(false);

        // Test marker file detection in an isolated directory.
        let dir = make_temp_dir("portable_marker");
        assert!(!has_portable_marker(&dir));

        std::fs::write(dir.join("portable.flag"), b"").unwrap();
        assert!(has_portable_marker(&dir));
        assert_eq!(
            resolve_config_dir(true, Some(&dir)),
            Some(dir.join("filepad_data"))
        );

        std::fs::remove_file(dir.join("portable.flag")).unwrap();
        assert!(!has_portable_marker(&dir));

        std::fs::write(dir.join(".portable"), b"").unwrap();
        assert!(has_portable_marker(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_creates_replaces_and_restricts_perms() {
        let dir = make_temp_dir("atomic");
        let target = dir.join("nested").join("secret.json");

        atomic_write_file(&target, b"{\"v\":1}", true).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{\"v\":1}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Overwrite existing file cleanly and verify no temp files remain.
        atomic_write_file(&target, b"{\"v\":2}", true).unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "{\"v\":2}");

        let entries: Vec<_> = std::fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(entries.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sensitive_recovery_exclusions() {
        let no_custom: Vec<String> = Vec::new();
        assert!(!should_exclude_from_recovery(None, &no_custom));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/project/.env")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/project/.env.production")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/certs/server.pem")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("C:\\keys\\private.KEY")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/home/user/.ssh/id_rsa")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/certs/bundle.p12")),
            &no_custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/certs/client.pfx")),
            &no_custom
        ));
        assert!(!should_exclude_from_recovery(
            Some(Path::new("/project/src/main.rs")),
            &no_custom
        ));

        // Custom globs (filename and path-scoped)
        let custom = vec!["*.secret".to_string(), "vault/*.txt".to_string()];
        assert!(should_exclude_from_recovery(
            Some(Path::new("/tmp/token.secret")),
            &custom
        ));
        assert!(should_exclude_from_recovery(
            Some(Path::new("/home/user/vault/creds.txt")),
            &custom
        ));
        assert!(!should_exclude_from_recovery(
            Some(Path::new("/home/user/notes/creds.txt")),
            &custom
        ));
    }

    #[test]
    fn unique_buffer_ids_and_scratchpad_roundtrip() {
        let id1 = generate_unique_buffer_id();
        let id2 = generate_unique_buffer_id();
        assert_ne!(id1, id2);
        assert!(id1.contains('-'));

        let dir = make_temp_dir("scratchpads");
        let mut p1 = ScratchpadEntry::new("First note\nbody");
        p1.updated_at_ms = 1000;
        let mut p2 = ScratchpadEntry::new("\n   Second note   \nmore");
        p2.updated_at_ms = 2000;

        save_scratchpad_in_dir(&dir, &p1).unwrap();
        save_scratchpad_in_dir(&dir, &p2).unwrap();

        let loaded = load_scratchpads_in_dir(&dir);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, p2.id); // newest first
        assert_eq!(loaded[1].id, p1.id);

        delete_scratchpad_in_dir(&dir, &p1.id).unwrap();
        let after_del = load_scratchpads_in_dir(&dir);
        assert_eq!(after_del.len(), 1);
        assert_eq!(after_del[0].id, p2.id);

        // Deleting a non-existent scratchpad is a no-op.
        delete_scratchpad_in_dir(&dir, "nonexistent-id").unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derive_auto_title_handles_blank_short_and_long_lines() {
        assert_eq!(derive_auto_title(""), "Untitled");
        assert_eq!(derive_auto_title("   \n\t\n  "), "Untitled");
        assert_eq!(
            derive_auto_title("\n  # Meeting Notes  \nDetails"),
            "# Meeting Notes"
        );
        assert_eq!(derive_auto_title("  foo\t\tbar   baz  "), "foo bar baz");

        let long = "This is a very long first line that should be truncated cleanly at thirty-six characters";
        let title = derive_auto_title(long);
        assert!(title.chars().count() <= 36);
        assert!(title.ends_with('…'));

        // Multi-byte Unicode safety (> 36 chars)
        let unicode = "日本語のタイトルがとても長い場合でもパニックせずに安全かつ正確に切り詰められるべきです";
        assert!(unicode.chars().count() > 36);
        let utitle = derive_auto_title(unicode);
        assert!(utitle.chars().count() <= 36);
        assert!(utitle.ends_with('…'));
    }

    #[test]
    fn backwards_compatible_serde_defaults() {
        // Legacy minimal session.json
        let old_session = r#"{"open_paths":["/tmp/a.rs"],"active_tab_index":0,"dark_theme":false}"#;
        let session: SessionState = serde_json::from_str(old_session).unwrap();
        assert_eq!(session.open_paths, vec![PathBuf::from("/tmp/a.rs")]);
        assert!(!session.dark_theme);
        assert!(session.window_bounds.is_none());
        assert!(session.open_folder.is_none());
        assert!(session.pinned_paths.is_empty());
        assert!(session.closed_tabs.is_empty());
        assert!(session.scratchpad_ids.is_empty());

        // Legacy minimal settings.json
        let old_settings = r#"{"font_size":15.0,"word_wrap":true}"#;
        let settings: AppSettings = serde_json::from_str(old_settings).unwrap();
        assert_eq!(settings.font_size, 15.0);
        assert!(settings.word_wrap);
        assert_eq!(settings.theme, "dark");
        assert!((settings.line_height - 1.45).abs() < 1e-6);
        assert!(!settings.show_whitespace);
        assert!(!settings.show_indent_guides);
        assert_eq!(settings.default_eol, "lf");
        assert_eq!(settings.default_encoding, "utf-8");
        assert!(!settings.trim_trailing_whitespace_on_save);
        assert!(!settings.ensure_final_newline);
        assert!(settings.auto_reload_clean_files);
        assert_eq!(settings.streaming_threshold_mb, 16);
        assert!(!settings.recovery_exclude_globs.is_empty());
        assert!(settings.external_tools.is_empty());
        assert_eq!(settings.keybinding_preset, "default");
        assert!(!settings.check_updates_opt_in);

        // Legacy recovery JSON without buffer_id
        let old_rec = r#"{"id":7,"title":"Untitled","text":"hello"}"#;
        let rec: RecoveredBuffer = serde_json::from_str(old_rec).unwrap();
        assert_eq!(rec.id, 7);
        assert!(rec.buffer_id.is_none());
    }

    #[test]
    fn parse_command_line_args_handles_quotes_and_windows_paths() {
        assert_eq!(
            parse_command_line_args("code --diff"),
            vec!["code", "--diff"]
        );
        assert_eq!(
            parse_command_line_args(r#""/path with spaces/tool" --arg "hello world""#),
            vec!["/path with spaces/tool", "--arg", "hello world"]
        );
        assert_eq!(
            parse_command_line_args(r#""C:\Program Files\VS Code\Code.exe" --diff"#),
            vec![r#"C:\Program Files\VS Code\Code.exe"#, "--diff"]
        );
        assert_eq!(
            parse_command_line_args(r#"tool 'single quoted' "escaped \"quote\"""#),
            vec!["tool", "single quoted", r#"escaped "quote""#]
        );
        assert!(parse_command_line_args("   \t  ").is_empty());
    }

    #[test]
    fn parse_cli_args_flags_and_windows_path_line_col() {
        let parsed = parse_cli_args([
            "--portable",
            "-r",
            "-n",
            "src/main.rs:42",
            "src/lib.rs:10:5",
            r"C:\foo\bar.rs:42",
            r"C:\path:12:4",
            r"C:\plain\file.txt",
            "C:123",
            "-",
        ])
        .unwrap();

        assert!(parsed.portable);
        assert!(parsed.read_only);
        assert!(parsed.new_window);
        assert!(parsed.read_stdin);
        assert_eq!(parsed.targets.len(), 6);

        assert_eq!(
            parsed.targets[0],
            FileOpenTarget {
                path: PathBuf::from("src/main.rs"),
                line: Some(42),
                col: None,
            }
        );
        assert_eq!(
            parsed.targets[1],
            FileOpenTarget {
                path: PathBuf::from("src/lib.rs"),
                line: Some(10),
                col: Some(5),
            }
        );
        assert_eq!(
            parsed.targets[2],
            FileOpenTarget {
                path: PathBuf::from(r"C:\foo\bar.rs"),
                line: Some(42),
                col: None,
            }
        );
        assert_eq!(
            parsed.targets[3],
            FileOpenTarget {
                path: PathBuf::from(r"C:\path"),
                line: Some(12),
                col: Some(4),
            }
        );
        assert_eq!(
            parsed.targets[4],
            FileOpenTarget {
                path: PathBuf::from(r"C:\plain\file.txt"),
                line: None,
                col: None,
            }
        );
        assert_eq!(
            parsed.targets[5],
            FileOpenTarget {
                path: PathBuf::from("C:123"),
                line: None,
                col: None,
            }
        );

        // --diff, --line, --help, --version
        let diff_cli =
            parse_cli_args(["--diff", "a.txt", "b.txt", "-l", "99", "extra.rs"]).unwrap();
        assert_eq!(
            diff_cli.diff_pair,
            Some((PathBuf::from("a.txt"), PathBuf::from("b.txt")))
        );
        assert_eq!(diff_cli.goto_line, Some(99));
        assert_eq!(diff_cli.targets[0].line, Some(99));

        let help_cli = parse_cli_args(["-h", "-V"]).unwrap();
        assert!(help_cli.show_help);
        assert!(help_cli.show_version);
        assert!(format_cli_help("0.5.0").contains("FilePad 0.5.0"));

        // Errors
        assert!(parse_cli_args(["--diff", "only_one.txt"]).is_err());
        assert!(parse_cli_args(["--line", "0"]).is_err());
        assert!(parse_cli_args(["--line", "abc"]).is_err());
        assert!(parse_cli_args(["--unknown-flag"]).is_err());
    }

    #[test]
    fn ipc_tcp_loopback_roundtrip_and_nonce_auth() {
        let dir = make_temp_dir("ipc_tcp");
        let lock_path = dir.join("ipc.lock");
        let (tx, rx) = mpsc::channel();

        let mut handle = start_tcp_ipc_listener_at(lock_path.clone(), move |msg| {
            let _ = tx.send(msg);
        })
        .expect("start TCP IPC listener");

        let msg = IpcMessage::OpenFiles {
            targets: vec![FileOpenTarget {
                path: PathBuf::from("/tmp/demo.rs"),
                line: Some(12),
                col: Some(3),
            }],
            read_only: true,
        };

        assert!(try_send_tcp_ipc_at(&lock_path, &msg));
        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive IPC msg");
        assert_eq!(received, msg);

        // Verify wrong nonce is rejected!
        let lock_content = std::fs::read_to_string(&lock_path).unwrap();
        let port: u16 = lock_content
            .trim()
            .split_once(':')
            .unwrap()
            .0
            .parse()
            .unwrap();
        assert!(!try_send_tcp_ipc_raw(
            port,
            "wrong-nonce",
            &IpcMessage::FocusWindow
        ));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());

        handle.stop();
        assert!(!lock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn ipc_unix_socket_roundtrip_and_stale_cleanup() {
        let dir = make_temp_dir("ipc_unix");
        let sock_path = dir.join("filepad.sock");

        // Create a stale file at the socket path to verify automatic cleanup.
        std::fs::write(&sock_path, b"stale").unwrap();

        let (tx, rx) = mpsc::channel();
        let mut handle = start_unix_ipc_listener_at(sock_path.clone(), move |msg| {
            let _ = tx.send(msg);
        })
        .map_err(|(e, _)| e)
        .expect("start Unix IPC listener");

        let msg = IpcMessage::OpenDiff {
            left: PathBuf::from("/tmp/a.txt"),
            right: PathBuf::from("/tmp/b.txt"),
        };
        assert!(try_send_unix_ipc_at(&sock_path, &msg));

        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive Unix IPC msg");
        assert_eq!(received, msg);

        // A second listener on the same live socket must fail without clobbering it.
        let conflict = start_unix_ipc_listener_at(sock_path.clone(), |_| {});
        assert!(conflict.is_err());
        assert!(try_send_unix_ipc_at(&sock_path, &IpcMessage::FocusWindow));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            IpcMessage::FocusWindow
        );

        handle.stop();
        assert!(!sock_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recovery_legacy_and_unique_ids_coexist() {
        let dir = make_temp_dir("recovery_coexist");
        let uid_a = generate_unique_buffer_id();
        let uid_b = generate_unique_buffer_id();

        save_recovery_buffer_in_dir(&dir, None, 1, "Legacy", None, "legacy body").unwrap();
        save_recovery_buffer_in_dir(&dir, Some(&uid_a), 1, "Inst A", None, "body A").unwrap();
        save_recovery_buffer_in_dir(&dir, Some(&uid_b), 1, "Inst B", None, "body B").unwrap();

        let loaded = load_recovery_buffers_in_dir(&dir);
        assert_eq!(loaded.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_cli_args_equals_syntax_and_double_dash_separator() {
        let cli = parse_cli_args(["--line=17", "--", "-weird-name.txt", "file.rs:3:8"]).unwrap();
        assert_eq!(cli.goto_line, Some(17));
        assert_eq!(cli.targets.len(), 2);
        assert_eq!(cli.targets[0].path, PathBuf::from("-weird-name.txt"));
        assert_eq!(cli.targets[0].line, Some(17));
        assert_eq!(cli.targets[1].path, PathBuf::from("file.rs"));
        assert_eq!(cli.targets[1].line, Some(3));
        assert_eq!(cli.targets[1].col, Some(8));

        let short_eq = parse_cli_args(["-l=5", "notes.md"]).unwrap();
        assert_eq!(short_eq.goto_line, Some(5));
        assert_eq!(short_eq.targets[0].line, Some(5));
    }
}
