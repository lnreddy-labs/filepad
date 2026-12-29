//! Event-driven OS file watcher, keystroke macro recorder, and external CLI tool runner.

use crate::session::{ExternalToolConfig, parse_command_line_args};
use anyhow::{Context, Result, bail};
use notify::event::{AccessKind, AccessMode, MetadataKind, ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// Default debounce window (in milliseconds) used to coalesce rapid OS save storms.
pub const DEFAULT_DEBOUNCE_MS: u64 = 150;

/// Default maximum number of operations retained in a single recorded macro.
pub const DEFAULT_MAX_MACRO_OPS: usize = 10_000;

/// Maximum number of bytes captured per stream (`stdout` / `stderr`) from an external CLI tool (16 MiB).
pub const MAX_TOOL_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Default wall-clock execution timeout for an external CLI tool invocation.
pub const DEFAULT_TOOL_TIMEOUT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// 1. Event-Driven OS File Watcher
// ---------------------------------------------------------------------------

/// High-level debounced file-system notification emitted for a watched open file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    Modified(PathBuf),
    Removed(PathBuf),
    Created(PathBuf),
}

impl WatchEvent {
    /// Return the watched file path associated with this event.
    #[allow(dead_code)]
    pub fn path(&self) -> &Path {
        match self {
            Self::Modified(p) | Self::Removed(p) | Self::Created(p) => p.as_path(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchKind {
    Modified,
    Removed,
    Created,
}

impl WatchKind {
    fn into_event(self, path: PathBuf) -> WatchEvent {
        match self {
            Self::Modified => WatchEvent::Modified(path),
            Self::Removed => WatchEvent::Removed(path),
            Self::Created => WatchEvent::Created(path),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct PendingEvent {
    kind: WatchKind,
    first_seen: Instant,
    last_seen: Instant,
}

/// Event-driven OS file watcher powered by `notify`.
///
/// Watches only the unique **parent directories** of currently open files using
/// `RecursiveMode::NonRecursive`, filters raw OS notifications down to the watched
/// file set, and coalesces rapid bursts per path within a ~150 ms debounce window.
pub struct FileWatcher {
    watcher: RecommendedWatcher,
    rx: Receiver<notify::Result<Event>>,
    /// Normalized path -> caller-supplied path.
    watched_files: HashMap<PathBuf, PathBuf>,
    /// Currently watched parent directories (normalized).
    watched_dirs: HashSet<PathBuf>,
    /// Coalesced events awaiting debounce expiry, keyed by normalized path.
    pending: HashMap<PathBuf, PendingEvent>,
    debounce: Duration,
    /// Upper bound so continuous streams (e.g. `tail -f`) are never starved by trailing debounce.
    max_coalesce: Duration,
}

impl FileWatcher {
    /// Create a new OS file watcher with the default ~150 ms debounce window.
    pub fn new() -> Result<Self> {
        Self::with_debounce(Duration::from_millis(DEFAULT_DEBOUNCE_MS))
    }

    /// Create a new OS file watcher with a custom debounce duration.
    #[allow(dead_code)]
    pub fn with_debounce(debounce: Duration) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let watcher =
            notify::recommended_watcher(tx).context("failed to initialize OS file watcher")?;
        let max_coalesce = debounce.saturating_mul(3);
        Ok(Self {
            watcher,
            rx,
            watched_files: HashMap::new(),
            watched_dirs: HashSet::new(),
            pending: HashMap::new(),
            debounce,
            max_coalesce,
        })
    }

    /// Synchronize the watcher with the exact set of currently open file paths.
    ///
    /// Only the unique existing parent directories of `paths` are watched with
    /// `RecursiveMode::NonRecursive`; directories that no longer have any open
    /// files are unwatched automatically.
    pub fn sync_watched_files(&mut self, paths: &[PathBuf]) {
        let mut next_files: HashMap<PathBuf, PathBuf> = HashMap::with_capacity(paths.len());
        let mut desired_dirs: HashSet<PathBuf> = HashSet::new();

        for path in paths {
            if path.as_os_str().is_empty() {
                continue;
            }
            let norm = normalize_watch_path(path);
            if let Some(parent) = norm.parent()
                && !parent.as_os_str().is_empty()
                && parent.is_dir()
            {
                let norm_parent =
                    std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
                desired_dirs.insert(norm_parent);
            }
            next_files.entry(norm).or_insert_with(|| path.clone());
        }

        // Unwatch directories that are no longer needed.
        let to_unwatch: Vec<PathBuf> = self
            .watched_dirs
            .difference(&desired_dirs)
            .cloned()
            .collect();
        for dir in to_unwatch {
            if let Err(err) = self.watcher.unwatch(&dir) {
                log::warn!("file watcher failed to unwatch {}: {err}", dir.display());
            }
            self.watched_dirs.remove(&dir);
        }

        // Watch newly required parent directories (strictly non-recursive).
        let to_watch: Vec<PathBuf> = desired_dirs
            .difference(&self.watched_dirs)
            .cloned()
            .collect();
        for dir in to_watch {
            match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.watched_dirs.insert(dir);
                }
                Err(err) => {
                    log::warn!("file watcher failed to watch {}: {err}", dir.display());
                }
            }
        }

        self.watched_files = next_files;
        self.pending
            .retain(|norm_path, _| self.watched_files.contains_key(norm_path));
    }

    /// Drain pending OS notifications non-blockingly and return all events whose
    /// per-path debounce window has settled.
    pub fn drain_debounced_events(&mut self) -> Vec<WatchEvent> {
        let now = Instant::now();
        loop {
            match self.rx.try_recv() {
                Ok(Ok(event)) => self.ingest_notify_event(&event, now),
                Ok(Err(err)) => {
                    log::warn!("file watcher error: {err}");
                }
                Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => break,
            }
        }
        self.flush_matured_events(now)
    }

    /// Return the number of unique parent directories currently watched.
    #[allow(dead_code)]
    pub fn watched_dir_count(&self) -> usize {
        self.watched_dirs.len()
    }

    /// Return the number of unique files currently tracked in the watch filter.
    #[allow(dead_code)]
    pub fn watched_file_count(&self) -> usize {
        self.watched_files.len()
    }

    fn ingest_notify_event(&mut self, event: &Event, now: Instant) {
        for (raw_path, kind) in classify_notify_event(event) {
            let norm_key = if self.watched_files.contains_key(&raw_path) {
                raw_path
            } else {
                let normalized = normalize_watch_path(&raw_path);
                if self.watched_files.contains_key(&normalized) {
                    normalized
                } else {
                    continue;
                }
            };

            self.pending
                .entry(norm_key)
                .and_modify(|existing| {
                    existing.kind = merge_watch_kind(existing.kind, kind);
                    existing.last_seen = now;
                })
                .or_insert(PendingEvent {
                    kind,
                    first_seen: now,
                    last_seen: now,
                });
        }
    }

    fn flush_matured_events(&mut self, now: Instant) -> Vec<WatchEvent> {
        let mut ready: Vec<(PathBuf, PendingEvent)> = Vec::new();
        self.pending.retain(|norm_path, pending| {
            let quiet_for = now.saturating_duration_since(pending.last_seen);
            let total_age = now.saturating_duration_since(pending.first_seen);
            if quiet_for >= self.debounce || total_age >= self.max_coalesce {
                ready.push((norm_path.clone(), *pending));
                false
            } else {
                true
            }
        });

        ready.sort_by(|(a_path, a_ev), (b_path, b_ev)| {
            a_ev.first_seen
                .cmp(&b_ev.first_seen)
                .then_with(|| a_path.cmp(b_path))
        });

        ready
            .into_iter()
            .map(|(norm_path, pending)| {
                let caller_path = self
                    .watched_files
                    .get(&norm_path)
                    .cloned()
                    .unwrap_or(norm_path);
                pending.kind.into_event(caller_path)
            })
            .collect()
    }
}

fn normalize_watch_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if let Some(parent) = path.parent()
        && let Some(file_name) = path.file_name()
        && !parent.as_os_str().is_empty()
        && let Ok(canon_parent) = std::fs::canonicalize(parent)
    {
        return canon_parent.join(file_name);
    }
    if path.is_relative()
        && let Ok(cwd) = std::env::current_dir()
    {
        let joined = cwd.join(path);
        if let Some(parent) = joined.parent()
            && let Some(file_name) = joined.file_name()
            && let Ok(canon_parent) = std::fs::canonicalize(parent)
        {
            return canon_parent.join(file_name);
        }
        return joined;
    }
    path.to_path_buf()
}

fn classify_notify_event(event: &Event) -> Vec<(PathBuf, WatchKind)> {
    match event.kind {
        EventKind::Create(_) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Created))
            .collect(),
        EventKind::Remove(_) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Removed))
            .collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            let mut out = Vec::new();
            if let Some(from) = event.paths.first() {
                out.push((from.clone(), WatchKind::Removed));
            }
            if let Some(to) = event.paths.get(1) {
                out.push((to.clone(), WatchKind::Modified));
            }
            out
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Removed))
            .collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Modified))
            .collect(),
        EventKind::Modify(ModifyKind::Name(_)) | EventKind::Any => event
            .paths
            .iter()
            .cloned()
            .map(|p| {
                let kind = if p.exists() {
                    WatchKind::Modified
                } else {
                    WatchKind::Removed
                };
                (p, kind)
            })
            .collect(),
        EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime)) => Vec::new(),
        EventKind::Modify(_) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Modified))
            .collect(),
        // `IN_CLOSE_WRITE` signals a write handle closed (important for truncations);
        // ignore read-only opens/closes.
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => event
            .paths
            .iter()
            .cloned()
            .map(|p| (p, WatchKind::Modified))
            .collect(),
        EventKind::Access(_) | EventKind::Other => Vec::new(),
    }
}

fn merge_watch_kind(previous: WatchKind, next: WatchKind) -> WatchKind {
    match (previous, next) {
        (_, WatchKind::Removed) => WatchKind::Removed,
        // Delete/rename-away immediately followed by create/write is an atomic save.
        (WatchKind::Removed, WatchKind::Created | WatchKind::Modified) => WatchKind::Modified,
        (WatchKind::Created, WatchKind::Created | WatchKind::Modified) => WatchKind::Created,
        (WatchKind::Modified, WatchKind::Created | WatchKind::Modified) => WatchKind::Modified,
    }
}

// ---------------------------------------------------------------------------
// 2. Keystroke Macro Recorder
// ---------------------------------------------------------------------------

/// A single replayable editor operation captured by [`MacroRecorder`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MacroOp {
    InsertText(String),
    Backspace,
    Delete,
    Enter,
    Tab,
    ShiftTab,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    Home,
    End,
    SelectAll,
}

/// Records and stores a bounded sequence of [`MacroOp`] keystrokes for replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacroRecorder {
    recording: bool,
    ops: Vec<MacroOp>,
    max_ops: usize,
}

impl Default for MacroRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl MacroRecorder {
    /// Create a new idle macro recorder with the default operation limit (`10_000`).
    pub fn new() -> Self {
        Self::with_max_ops(DEFAULT_MAX_MACRO_OPS)
    }

    /// Create a new idle macro recorder with a custom maximum operation count.
    #[allow(dead_code)]
    pub fn with_max_ops(max_ops: usize) -> Self {
        Self {
            recording: false,
            ops: Vec::new(),
            max_ops,
        }
    }

    /// Returns `true` while the recorder is actively capturing keystrokes.
    pub fn is_recording(&self) -> bool {
        self.recording
    }

    /// Start recording a new macro, discarding any previously recorded operations.
    pub fn start_recording(&mut self) {
        self.ops.clear();
        self.recording = true;
    }

    /// Stop recording while preserving the captured operations for replay.
    pub fn stop_recording(&mut self) {
        self.recording = false;
    }

    /// Toggle recording state and return the new `is_recording()` state.
    pub fn toggle_recording(&mut self) -> bool {
        if self.recording {
            self.stop_recording();
        } else {
            self.start_recording();
        }
        self.recording
    }

    /// Record an operation if recording is active and the cap has not been reached.
    pub fn record(&mut self, op: MacroOp) {
        if self.recording && self.ops.len() < self.max_ops {
            self.ops.push(op);
        }
    }

    /// Return the recorded operations slice for playback.
    pub fn ops(&self) -> &[MacroOp] {
        &self.ops
    }

    /// Returns `true` if at least one operation has been recorded.
    pub fn has_macro(&self) -> bool {
        !self.ops.is_empty()
    }

    /// Clear all recorded operations.
    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.ops.clear();
    }
}

// ---------------------------------------------------------------------------
// 3. External CLI Tools Runner
// ---------------------------------------------------------------------------

/// Captured output and exit status from running a user-configured external CLI tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalToolResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub success: bool,
}

/// Execute a user-configured external CLI tool safely (without invoking a shell).
///
/// - If `tool.args` is empty, `tool.command` is split with [`parse_command_line_args`].
/// - `{file}` and `{dir}` placeholders in arguments are substituted from `file_path`.
/// - When `tool.pass_selection` is `true`, `stdin_input` is streamed to child `stdin`.
/// - `stdout` and `stderr` are each capped at [`MAX_TOOL_OUTPUT_BYTES`] (16 MiB) and
///   execution is bounded by [`DEFAULT_TOOL_TIMEOUT`] (30 s).
pub fn run_external_tool(
    tool: &ExternalToolConfig,
    stdin_input: Option<&str>,
    file_path: Option<&Path>,
) -> Result<ExternalToolResult> {
    run_external_tool_with_limits(
        tool,
        stdin_input,
        file_path,
        DEFAULT_TOOL_TIMEOUT,
        MAX_TOOL_OUTPUT_BYTES,
    )
}

fn run_external_tool_with_limits(
    tool: &ExternalToolConfig,
    stdin_input: Option<&str>,
    file_path: Option<&Path>,
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<ExternalToolResult> {
    let (program, raw_args) = split_tool_command(tool)?;
    let resolved_args: Vec<String> = raw_args
        .into_iter()
        .map(|arg| substitute_placeholders(&arg, file_path))
        .collect();

    let mut cmd = Command::new(&program);
    cmd.args(&resolved_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let send_stdin = tool.pass_selection && stdin_input.is_some();
    if send_stdin {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    let label = if tool.name.trim().is_empty() {
        program.as_str()
    } else {
        tool.name.trim()
    };

    let mut child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn external tool '{label}' ({program})"))?;

    let stdin_handle = if send_stdin {
        let payload = stdin_input.unwrap_or_default().as_bytes().to_vec();
        child.stdin.take().map(|mut pipe| {
            thread::spawn(move || {
                let _ = pipe.write_all(&payload);
                let _ = pipe.flush();
            })
        })
    } else {
        None
    };

    let stdout_handle = child
        .stdout
        .take()
        .map(|pipe| thread::spawn(move || read_bounded(pipe, max_output_bytes)));
    let stderr_handle = child
        .stderr
        .take()
        .map(|pipe| thread::spawn(move || read_bounded(pipe, max_output_bytes)));

    let start = Instant::now();
    let mut poll_sleep = Duration::from_millis(5);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = stdin_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    bail!(
                        "external tool '{label}' timed out after {:.1}s",
                        timeout.as_secs_f64()
                    );
                }
                thread::sleep(poll_sleep);
                poll_sleep = (poll_sleep * 2).min(Duration::from_millis(25));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err)
                    .with_context(|| format!("failed waiting on external tool '{label}'"));
            }
        }
    };

    if let Some(h) = stdin_handle {
        let _ = h.join();
    }
    let stdout_bytes = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let stderr_bytes = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    Ok(ExternalToolResult {
        stdout: String::from_utf8_lossy(&stdout_bytes).into_owned(),
        stderr: String::from_utf8_lossy(&stderr_bytes).into_owned(),
        exit_code: status.code().unwrap_or(-1),
        success: status.success(),
    })
}

fn split_tool_command(tool: &ExternalToolConfig) -> Result<(String, Vec<String>)> {
    if tool.args.is_empty() {
        let mut parts = parse_command_line_args(&tool.command);
        if parts.is_empty() {
            bail!("external tool command is empty");
        }
        let program = parts.remove(0);
        Ok((program, parts))
    } else {
        let program = tool.command.trim();
        if program.is_empty() {
            bail!("external tool command is empty");
        }
        Ok((program.to_string(), tool.args.clone()))
    }
}

fn substitute_placeholders(arg: &str, file_path: Option<&Path>) -> String {
    let (file_str, dir_str) = match file_path {
        Some(path) => {
            let file = path.to_string_lossy().into_owned();
            let dir = match path.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => {
                    parent.to_string_lossy().into_owned()
                }
                Some(_) => ".".to_string(),
                None => String::new(),
            };
            (file, dir)
        }
        None => (String::new(), String::new()),
    };
    arg.replace("{file}", &file_str).replace("{dir}", &dir_str)
}

fn read_bounded<R: Read>(mut reader: R, max_bytes: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 8192];
    while out.len() < max_bytes {
        let remaining = max_bytes - out.len();
        let to_read = remaining.min(chunk.len());
        match reader.read(&mut chunk[..to_read]) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn make_temp_dir(prefix: &str) -> PathBuf {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "filepad_watcher_{prefix}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    // --- FileWatcher tests ---

    #[test]
    fn watcher_syncs_unique_parent_dirs_and_unwatches_removed_ones() {
        let dir_a = make_temp_dir("parent_a");
        let dir_b = make_temp_dir("parent_b");
        let file_a1 = dir_a.join("one.txt");
        let file_a2 = dir_a.join("two.txt");
        let file_b1 = dir_b.join("three.txt");
        std::fs::write(&file_a1, "1").unwrap();
        std::fs::write(&file_a2, "2").unwrap();
        std::fs::write(&file_b1, "3").unwrap();

        let mut watcher = FileWatcher::with_debounce(Duration::from_millis(50)).unwrap();
        watcher.sync_watched_files(&[file_a1.clone(), file_a2.clone(), file_b1.clone()]);
        assert_eq!(watcher.watched_file_count(), 3);
        assert_eq!(watcher.watched_dir_count(), 2);

        // Removing all files from dir_b should unwatch dir_b.
        watcher.sync_watched_files(std::slice::from_ref(&file_a1));
        assert_eq!(watcher.watched_file_count(), 1);
        assert_eq!(watcher.watched_dir_count(), 1);

        // Clearing all watched files unwatches everything.
        watcher.sync_watched_files(&[]);
        assert_eq!(watcher.watched_file_count(), 0);
        assert_eq!(watcher.watched_dir_count(), 0);

        let _ = std::fs::remove_dir_all(&dir_a);
        let _ = std::fs::remove_dir_all(&dir_b);
    }

    #[test]
    fn watcher_debounces_and_coalesces_save_storms_and_filters_unwatched() {
        let dir = make_temp_dir("debounce");
        let watched = dir.join("watched.txt");
        let unwatched = dir.join("other.txt");
        std::fs::write(&watched, "v0").unwrap();
        std::fs::write(&unwatched, "u0").unwrap();

        let mut watcher = FileWatcher::with_debounce(Duration::from_millis(150)).unwrap();
        watcher.sync_watched_files(std::slice::from_ref(&watched));

        let norm_watched = normalize_watch_path(&watched);
        let norm_unwatched = normalize_watch_path(&unwatched);
        let t0 = Instant::now();

        // Simulate a rapid save storm + an event on an unwatched sibling file.
        let ev_remove = Event::new(EventKind::Remove(notify::event::RemoveKind::File))
            .add_path(norm_watched.clone());
        let ev_create = Event::new(EventKind::Create(notify::event::CreateKind::File))
            .add_path(norm_watched.clone());
        let ev_mod = Event::new(EventKind::Modify(ModifyKind::Data(
            notify::event::DataChange::Content,
        )))
        .add_path(norm_watched.clone());
        let ev_other = Event::new(EventKind::Modify(ModifyKind::Data(
            notify::event::DataChange::Content,
        )))
        .add_path(norm_unwatched);

        watcher.ingest_notify_event(&ev_remove, t0);
        watcher.ingest_notify_event(&ev_create, t0 + Duration::from_millis(10));
        watcher.ingest_notify_event(&ev_mod, t0 + Duration::from_millis(20));
        watcher.ingest_notify_event(&ev_other, t0 + Duration::from_millis(25));

        // Before 150ms has elapsed since the last event, nothing is emitted.
        assert!(
            watcher
                .flush_matured_events(t0 + Duration::from_millis(100))
                .is_empty()
        );

        // After 150ms of quiet, the entire storm collapses into a single Modified event.
        let events = watcher.flush_matured_events(t0 + Duration::from_millis(175));
        assert_eq!(events, vec![WatchEvent::Modified(watched.clone())]);

        // Subsequent flush is empty.
        assert!(
            watcher
                .flush_matured_events(t0 + Duration::from_millis(400))
                .is_empty()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_detects_real_file_modify_and_remove() {
        let dir = make_temp_dir("real_fs");
        let file = dir.join("live.log");
        let sibling = dir.join("ignored.log");
        std::fs::write(&file, "initial\n").unwrap();
        std::fs::write(&sibling, "ignored\n").unwrap();

        let mut watcher = FileWatcher::with_debounce(Duration::from_millis(40)).unwrap();
        watcher.sync_watched_files(std::slice::from_ref(&file));

        // Give the OS watcher backend a moment to settle and drain any setup noise.
        thread::sleep(Duration::from_millis(50));
        let _ = watcher.drain_debounced_events();

        // Modify both watched and unwatched files; only the watched file should appear.
        std::fs::write(&sibling, "still ignored\n").unwrap();
        std::fs::write(&file, "updated line\n").unwrap();

        let mut seen_modify = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            for ev in watcher.drain_debounced_events() {
                assert_eq!(ev.path(), file.as_path());
                if matches!(ev, WatchEvent::Modified(_)) {
                    seen_modify = true;
                }
            }
            if seen_modify {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        assert!(
            seen_modify,
            "expected debounced Modified event for watched file"
        );

        // Remove the watched file and observe WatchEvent::Removed.
        std::fs::remove_file(&file).unwrap();
        let mut seen_remove = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            for ev in watcher.drain_debounced_events() {
                assert_eq!(ev.path(), file.as_path());
                if matches!(ev, WatchEvent::Removed(_)) {
                    seen_remove = true;
                }
            }
            if seen_remove {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        assert!(
            seen_remove,
            "expected debounced Removed event for watched file"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    // --- MacroRecorder tests ---

    #[test]
    fn macro_recorder_records_toggles_clears_and_caps_ops() {
        let mut rec = MacroRecorder::with_max_ops(3);
        assert!(!rec.is_recording());
        assert!(!rec.has_macro());

        // Recording while idle is ignored.
        rec.record(MacroOp::InsertText("ignored".into()));
        assert!(!rec.has_macro());

        assert!(rec.toggle_recording());
        assert!(rec.is_recording());
        rec.record(MacroOp::InsertText("hi".into()));
        rec.record(MacroOp::Enter);
        rec.record(MacroOp::MoveDown);
        rec.record(MacroOp::Backspace); // Exceeds max_ops=3, dropped.

        assert!(!rec.toggle_recording());
        assert!(!rec.is_recording());
        assert!(rec.has_macro());
        assert_eq!(
            rec.ops(),
            &[
                MacroOp::InsertText("hi".into()),
                MacroOp::Enter,
                MacroOp::MoveDown
            ]
        );

        // Serde round-trip for MacroOp.
        let json = serde_json::to_string(rec.ops()).unwrap();
        let decoded: Vec<MacroOp> = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, rec.ops());

        // Starting a fresh recording resets previous ops.
        rec.start_recording();
        assert!(rec.is_recording());
        assert!(!rec.has_macro());
        rec.record(MacroOp::SelectAll);
        rec.stop_recording();
        assert_eq!(rec.ops(), &[MacroOp::SelectAll]);

        rec.clear();
        assert!(!rec.has_macro());
    }

    // --- External CLI Tool tests ---

    #[test]
    fn external_tool_splits_command_and_substitutes_placeholders() {
        let tool = ExternalToolConfig {
            name: "echo-test".into(),
            command: r#"echo "{file}" --dir="{dir}""#.into(),
            args: Vec::new(),
            pass_selection: false,
            replace_selection: false,
        };
        let (prog, raw_args) = split_tool_command(&tool).unwrap();
        assert_eq!(prog, "echo");
        assert_eq!(raw_args, vec!["{file}", "--dir={dir}"]);

        let path = Path::new("/tmp/project/notes.md");
        let resolved: Vec<String> = raw_args
            .iter()
            .map(|a| substitute_placeholders(a, Some(path)))
            .collect();
        assert_eq!(
            resolved,
            vec!["/tmp/project/notes.md", "--dir=/tmp/project"]
        );
    }

    #[test]
    fn external_tool_rejects_empty_command() {
        let tool = ExternalToolConfig {
            name: "empty".into(),
            command: "   ".into(),
            args: Vec::new(),
            pass_selection: false,
            replace_selection: false,
        };
        assert!(run_external_tool(&tool, None, None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn external_tool_pipes_stdin_and_captures_stdout_stderr() {
        let tool = ExternalToolConfig {
            name: "upper".into(),
            command: "tr a-z A-Z".into(),
            args: Vec::new(),
            pass_selection: true,
            replace_selection: true,
        };
        let res = run_external_tool(&tool, Some("hello filepad\n"), None).unwrap();
        assert!(res.success);
        assert_eq!(res.exit_code, 0);
        assert_eq!(res.stdout, "HELLO FILEPAD\n");
        assert!(res.stderr.is_empty());

        let err_tool = ExternalToolConfig {
            name: "stderr-check".into(),
            command: "sh".into(),
            args: vec!["-c".into(), "echo out; echo boom >&2; exit 3".into()],
            pass_selection: false,
            replace_selection: false,
        };
        let err_res = run_external_tool(&err_tool, None, None).unwrap();
        assert!(!err_res.success);
        assert_eq!(err_res.exit_code, 3);
        assert_eq!(err_res.stdout.trim(), "out");
        assert_eq!(err_res.stderr.trim(), "boom");
    }

    #[cfg(unix)]
    #[test]
    fn external_tool_enforces_output_cap_and_timeout() {
        // Output cap test: emits 200 'x' bytes, capped at 32 bytes.
        let cap_tool = ExternalToolConfig {
            name: "cap".into(),
            command: "sh".into(),
            args: vec!["-c".into(), "head -c 200 /dev/zero | tr '\\0' 'x'".into()],
            pass_selection: false,
            replace_selection: false,
        };
        let res = run_external_tool_with_limits(&cap_tool, None, None, Duration::from_secs(5), 32)
            .unwrap();
        assert_eq!(res.stdout.len(), 32);
        assert!(res.stdout.chars().all(|c| c == 'x'));

        // Timeout test: `sleep 5` killed after 100ms.
        let slow_tool = ExternalToolConfig {
            name: "slow".into(),
            command: "sleep".into(),
            args: vec!["5".into()],
            pass_selection: false,
            replace_selection: false,
        };
        let err =
            run_external_tool_with_limits(&slow_tool, None, None, Duration::from_millis(100), 1024)
                .unwrap_err();
        assert!(
            err.to_string().contains("timed out"),
            "unexpected error: {err}"
        );
    }
}
