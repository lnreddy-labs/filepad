use crate::theme::Theme;
use gpui::{
    AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const VISIBLE_PALETTE_ROWS: usize = 11;

/// Platform-aware modifier prefix (`Cmd+` on macOS, `Ctrl+` on Windows/Linux).
#[inline]
pub fn platform_shortcut(ctrl_shortcut: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        ctrl_shortcut.replace("Ctrl+", "Cmd+")
    }
    #[cfg(not(target_os = "macos"))]
    {
        ctrl_shortcut.to_string()
    }
}

/// Core command palette variants (preserved unchanged for backwards compatibility with `workspace.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteCommand {
    NewTab,
    OpenFile,
    QuickOpen,
    SaveFile,
    SaveAs,
    CloseTab,
    ModeRaw,
    ModePreview,
    ModeSplit,
    ModeHex,
    CycleEncoding,
    ReopenWithEncoding,
    CycleLineEnding,
    CycleFileKind,
    FormatDocument,
    MinifyJson,
    ToggleTheme,
    ToggleSidebar,
    StreamPrevChunk,
    StreamNextChunk,
    JumpToOffset,
    ToggleFind,
    FindAndReplace,
    FindInFiles,
    GoToLine,
    ToggleWordWrap,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    Undo,
    Redo,
    Cut,
    SelectAll,
    ClearExtraCursors,
    SelectAllOccurrences,
    DuplicateLine,
    MoveLineUp,
    MoveLineDown,
    ToggleComment,
    SelectNextOccurrence,
    SortLines,
    DeduplicateLines,
    TrimWhitespace,
    Uppercase,
    Lowercase,
    TitleCase,
    CompareExternalDiff,
    OpenSettings,
    ReloadFromDisk,
    CopyAsJson,
    CopyAsMarkdown,
    ToggleLogFollow,
}

impl PaletteCommand {
    pub const ALL: &'static [PaletteCommand] = &[
        PaletteCommand::NewTab,
        PaletteCommand::OpenFile,
        PaletteCommand::QuickOpen,
        PaletteCommand::SaveFile,
        PaletteCommand::SaveAs,
        PaletteCommand::ReloadFromDisk,
        PaletteCommand::CloseTab,
        PaletteCommand::OpenSettings,
        PaletteCommand::ToggleSidebar,
        PaletteCommand::StreamPrevChunk,
        PaletteCommand::StreamNextChunk,
        PaletteCommand::JumpToOffset,
        PaletteCommand::ModeRaw,
        PaletteCommand::ModePreview,
        PaletteCommand::ModeSplit,
        PaletteCommand::ModeHex,
        PaletteCommand::CycleEncoding,
        PaletteCommand::ReopenWithEncoding,
        PaletteCommand::CycleLineEnding,
        PaletteCommand::CycleFileKind,
        PaletteCommand::FormatDocument,
        PaletteCommand::MinifyJson,
        PaletteCommand::CompareExternalDiff,
        PaletteCommand::ToggleTheme,
        PaletteCommand::ToggleFind,
        PaletteCommand::FindAndReplace,
        PaletteCommand::FindInFiles,
        PaletteCommand::GoToLine,
        PaletteCommand::ToggleWordWrap,
        PaletteCommand::ToggleLogFollow,
        PaletteCommand::ZoomIn,
        PaletteCommand::ZoomOut,
        PaletteCommand::ResetZoom,
        PaletteCommand::Undo,
        PaletteCommand::Redo,
        PaletteCommand::Cut,
        PaletteCommand::SelectAll,
        PaletteCommand::ClearExtraCursors,
        PaletteCommand::SelectAllOccurrences,
        PaletteCommand::DuplicateLine,
        PaletteCommand::MoveLineUp,
        PaletteCommand::MoveLineDown,
        PaletteCommand::ToggleComment,
        PaletteCommand::SelectNextOccurrence,
        PaletteCommand::SortLines,
        PaletteCommand::DeduplicateLines,
        PaletteCommand::TrimWhitespace,
        PaletteCommand::Uppercase,
        PaletteCommand::Lowercase,
        PaletteCommand::TitleCase,
        PaletteCommand::CopyAsJson,
        PaletteCommand::CopyAsMarkdown,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PaletteCommand::NewTab => "File: New Tab",
            PaletteCommand::OpenFile => "File: Open File…",
            PaletteCommand::QuickOpen => "File: Quick Open…",
            PaletteCommand::SaveFile => "File: Save",
            PaletteCommand::SaveAs => "File: Save As…",
            PaletteCommand::ReloadFromDisk => "File: Reload from Disk",
            PaletteCommand::CloseTab => "File: Close Active Tab",
            PaletteCommand::OpenSettings => "File: Open Settings…",
            PaletteCommand::ToggleSidebar => "View: Toggle File Sidebar",
            PaletteCommand::StreamPrevChunk => "Stream: Previous Chunk",
            PaletteCommand::StreamNextChunk => "Stream: Next Chunk",
            PaletteCommand::JumpToOffset => "View: Jump to Offset or %…",
            PaletteCommand::ModeRaw => "View: Raw / Editor Mode",
            PaletteCommand::ModePreview => "View: Preview Mode",
            PaletteCommand::ModeSplit => "View: Split Mode",
            PaletteCommand::ModeHex => "View: Hex Inspector",
            PaletteCommand::CycleEncoding => "Encoding: Cycle Save Encoding",
            PaletteCommand::ReopenWithEncoding => "Encoding: Reopen with Encoding",
            PaletteCommand::CycleLineEnding => "Line Ending: Convert LF / CRLF / CR",
            PaletteCommand::CycleFileKind => "Format: Cycle File Kind",
            PaletteCommand::FormatDocument => "Format: Pretty-Print Document",
            PaletteCommand::MinifyJson => "Format: Minify JSON",
            PaletteCommand::CompareExternalDiff => "Diff: Compare with External Diff Tool",
            PaletteCommand::ToggleTheme => "Theme: Toggle Dark / Light",
            PaletteCommand::ToggleFind => "Search: Toggle Find Bar",
            PaletteCommand::FindAndReplace => "Search: Find and Replace",
            PaletteCommand::FindInFiles => "Search: Find in Files…",
            PaletteCommand::GoToLine => "Navigation: Go to Line…",
            PaletteCommand::ToggleWordWrap => "View: Toggle Word Wrap",
            PaletteCommand::ToggleLogFollow => "Log: Toggle Follow (Tail)",
            PaletteCommand::ZoomIn => "View: Zoom In",
            PaletteCommand::ZoomOut => "View: Zoom Out",
            PaletteCommand::ResetZoom => "View: Reset Zoom",
            PaletteCommand::Undo => "Edit: Undo",
            PaletteCommand::Redo => "Edit: Redo",
            PaletteCommand::Cut => "Edit: Cut",
            PaletteCommand::SelectAll => "Edit: Select All",
            PaletteCommand::ClearExtraCursors => "Edit: Clear Extra Cursors",
            PaletteCommand::SelectAllOccurrences => "Edit: Select All Occurrences",
            PaletteCommand::DuplicateLine => "Edit: Duplicate Line",
            PaletteCommand::MoveLineUp => "Edit: Move Line Up",
            PaletteCommand::MoveLineDown => "Edit: Move Line Down",
            PaletteCommand::ToggleComment => "Edit: Toggle Line Comment",
            PaletteCommand::SelectNextOccurrence => "Edit: Select Next Occurrence",
            PaletteCommand::SortLines => "Transform: Sort Lines",
            PaletteCommand::DeduplicateLines => "Transform: Deduplicate Lines",
            PaletteCommand::TrimWhitespace => "Transform: Trim Trailing Whitespace",
            PaletteCommand::Uppercase => "Transform: UPPERCASE",
            PaletteCommand::Lowercase => "Transform: lowercase",
            PaletteCommand::TitleCase => "Transform: Title Case",
            PaletteCommand::CopyAsJson => "Table: Copy as JSON",
            PaletteCommand::CopyAsMarkdown => "Table: Copy as Markdown",
        }
    }

    pub fn shortcut(self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            match self {
                PaletteCommand::NewTab => "Cmd+N",
                PaletteCommand::OpenFile => "Cmd+O",
                PaletteCommand::QuickOpen => "Cmd+P",
                PaletteCommand::SaveFile => "Cmd+S",
                PaletteCommand::SaveAs => "Cmd+Shift+S",
                PaletteCommand::CloseTab => "Cmd+W",
                PaletteCommand::OpenSettings => "Cmd+,",
                PaletteCommand::ToggleSidebar => "Cmd+B",
                PaletteCommand::ModeRaw => "Cmd+1",
                PaletteCommand::ModePreview => "Cmd+2",
                PaletteCommand::ModeSplit => "Cmd+3",
                PaletteCommand::ModeHex => "Cmd+4",
                PaletteCommand::ToggleTheme => "Cmd+Shift+T",
                PaletteCommand::ToggleFind => "Cmd+F",
                PaletteCommand::FindAndReplace => "Cmd+H",
                PaletteCommand::FindInFiles => "Cmd+Shift+F",
                PaletteCommand::GoToLine => "Cmd+G",
                PaletteCommand::ToggleWordWrap => "Alt+Z",
                PaletteCommand::ZoomIn => "Cmd+=",
                PaletteCommand::ZoomOut => "Cmd+-",
                PaletteCommand::ResetZoom => "Cmd+0",
                PaletteCommand::Undo => "Cmd+Z",
                PaletteCommand::Redo => "Cmd+Shift+Z",
                PaletteCommand::Cut => "Cmd+X",
                PaletteCommand::SelectAll => "Cmd+A",
                PaletteCommand::ClearExtraCursors => "Esc",
                PaletteCommand::SelectAllOccurrences => "Cmd+Shift+L",
                PaletteCommand::DuplicateLine => "Cmd+Shift+D",
                PaletteCommand::MoveLineUp => "Alt+Up",
                PaletteCommand::MoveLineDown => "Alt+Down",
                PaletteCommand::ToggleComment => "Cmd+/",
                PaletteCommand::SelectNextOccurrence => "Cmd+D",
                _ => "",
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            match self {
                PaletteCommand::NewTab => "Ctrl+N",
                PaletteCommand::OpenFile => "Ctrl+O",
                PaletteCommand::QuickOpen => "Ctrl+P",
                PaletteCommand::SaveFile => "Ctrl+S",
                PaletteCommand::SaveAs => "Ctrl+Shift+S",
                PaletteCommand::CloseTab => "Ctrl+W",
                PaletteCommand::OpenSettings => "Ctrl+,",
                PaletteCommand::ToggleSidebar => "Ctrl+B",
                PaletteCommand::ModeRaw => "Ctrl+1",
                PaletteCommand::ModePreview => "Ctrl+2",
                PaletteCommand::ModeSplit => "Ctrl+3",
                PaletteCommand::ModeHex => "Ctrl+4",
                PaletteCommand::ToggleTheme => "Ctrl+Shift+T",
                PaletteCommand::ToggleFind => "Ctrl+F",
                PaletteCommand::FindAndReplace => "Ctrl+H",
                PaletteCommand::FindInFiles => "Ctrl+Shift+F",
                PaletteCommand::GoToLine => "Ctrl+G",
                PaletteCommand::ToggleWordWrap => "Alt+Z",
                PaletteCommand::ZoomIn => "Ctrl+=",
                PaletteCommand::ZoomOut => "Ctrl+-",
                PaletteCommand::ResetZoom => "Ctrl+0",
                PaletteCommand::Undo => "Ctrl+Z",
                PaletteCommand::Redo => "Ctrl+Y",
                PaletteCommand::Cut => "Ctrl+X",
                PaletteCommand::SelectAll => "Ctrl+A",
                PaletteCommand::ClearExtraCursors => "Esc",
                PaletteCommand::SelectAllOccurrences => "Ctrl+Shift+L",
                PaletteCommand::DuplicateLine => "Ctrl+Shift+D",
                PaletteCommand::MoveLineUp => "Alt+Up",
                PaletteCommand::MoveLineDown => "Alt+Down",
                PaletteCommand::ToggleComment => "Ctrl+/",
                PaletteCommand::SelectNextOccurrence => "Ctrl+D",
                _ => "",
            }
        }
    }
}

/// Unified command palette action covering all core commands (`Core(PaletteCommand)`)
/// plus all Phase 0–3 features for Wave 4 wiring in `workspace.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaletteAction {
    Core(PaletteCommand),
    // Diff
    DiffTwoTabs,
    DiffWithClipboard,
    DiffVsDisk,
    ToggleSemanticDiff,
    // Bookmarks
    ToggleBookmark,
    NextBookmark,
    PrevBookmark,
    MarkAllMatches,
    CopyBookmarkedLines,
    DeleteBookmarkedLines,
    DeleteUnmarkedLines,
    ClearBookmarks,
    // Transforms & Encoding
    SortLinesDesc,
    SortLinesNumeric,
    RemoveEmptyLines,
    JoinLines,
    ReverseLines,
    EncodeBase64,
    DecodeBase64,
    UrlEncode,
    UrlDecode,
    // Format Conversion & Export
    ConvertToJson,
    ConvertToYaml,
    ConvertToToml,
    ExportMarkdownHtml,
    ExportTableCsv,
    // Workspace / Tabs / Windows / Drawer
    ToggleDevToolsDrawer,
    ToggleTwoPaneSplit,
    OpenFolder,
    ReopenClosedTab,
    PinUnpinTab,
    DuplicateTab,
    MoveTabToNewWindow,
    NewWindow,
    // Folding & Macros
    ToggleFold,
    FoldAll,
    UnfoldAll,
    ToggleMacroRecord,
    ReplayMacro,
    ReplayMacroToEof,
    // External Tools, View Guides, Theme, Updates
    RunExternalTool,
    ToggleWhitespace,
    ToggleIndentGuides,
    CycleTheme,
    CheckForUpdates,
}

impl From<PaletteCommand> for PaletteAction {
    fn from(cmd: PaletteCommand) -> Self {
        PaletteAction::Core(cmd)
    }
}

/// All 45 new Phase 0–3 actions beyond the legacy `PaletteCommand` set.
pub fn extra_commands() -> &'static [PaletteAction] {
    PaletteAction::EXTRA
}

impl PaletteAction {
    pub const EXTRA: &'static [PaletteAction] = &[
        PaletteAction::DiffTwoTabs,
        PaletteAction::DiffWithClipboard,
        PaletteAction::DiffVsDisk,
        PaletteAction::ToggleSemanticDiff,
        PaletteAction::ToggleBookmark,
        PaletteAction::NextBookmark,
        PaletteAction::PrevBookmark,
        PaletteAction::MarkAllMatches,
        PaletteAction::CopyBookmarkedLines,
        PaletteAction::DeleteBookmarkedLines,
        PaletteAction::DeleteUnmarkedLines,
        PaletteAction::ClearBookmarks,
        PaletteAction::SortLinesDesc,
        PaletteAction::SortLinesNumeric,
        PaletteAction::RemoveEmptyLines,
        PaletteAction::JoinLines,
        PaletteAction::ReverseLines,
        PaletteAction::EncodeBase64,
        PaletteAction::DecodeBase64,
        PaletteAction::UrlEncode,
        PaletteAction::UrlDecode,
        PaletteAction::ConvertToJson,
        PaletteAction::ConvertToYaml,
        PaletteAction::ConvertToToml,
        PaletteAction::ExportMarkdownHtml,
        PaletteAction::ExportTableCsv,
        PaletteAction::ToggleDevToolsDrawer,
        PaletteAction::ToggleTwoPaneSplit,
        PaletteAction::OpenFolder,
        PaletteAction::ReopenClosedTab,
        PaletteAction::PinUnpinTab,
        PaletteAction::DuplicateTab,
        PaletteAction::MoveTabToNewWindow,
        PaletteAction::NewWindow,
        PaletteAction::ToggleFold,
        PaletteAction::FoldAll,
        PaletteAction::UnfoldAll,
        PaletteAction::ToggleMacroRecord,
        PaletteAction::ReplayMacro,
        PaletteAction::ReplayMacroToEof,
        PaletteAction::RunExternalTool,
        PaletteAction::ToggleWhitespace,
        PaletteAction::ToggleIndentGuides,
        PaletteAction::CycleTheme,
        PaletteAction::CheckForUpdates,
    ];

    /// All palette actions (core + Phase 0–3 extensions).
    pub fn all_actions() -> Vec<PaletteAction> {
        let mut all = Vec::with_capacity(PaletteCommand::ALL.len() + Self::EXTRA.len());
        all.extend(PaletteCommand::ALL.iter().copied().map(PaletteAction::Core));
        all.extend_from_slice(Self::EXTRA);
        all
    }

    pub fn label(self) -> &'static str {
        match self {
            PaletteAction::Core(cmd) => cmd.label(),
            PaletteAction::DiffTwoTabs => "Diff: Compare Two Open Tabs",
            PaletteAction::DiffWithClipboard => "Diff: Compare Active Tab with Clipboard",
            PaletteAction::DiffVsDisk => "Diff: Compare Active Buffer vs Saved Disk File",
            PaletteAction::ToggleSemanticDiff => "Diff: Toggle Semantic Diff (JSON/YAML/TOML)",
            PaletteAction::ToggleBookmark => "Bookmark: Toggle Bookmark on Current Line",
            PaletteAction::NextBookmark => "Bookmark: Next Bookmarked Line",
            PaletteAction::PrevBookmark => "Bookmark: Previous Bookmarked Line",
            PaletteAction::MarkAllMatches => "Bookmark: Mark All Search Matches",
            PaletteAction::CopyBookmarkedLines => "Bookmark: Copy Bookmarked Lines",
            PaletteAction::DeleteBookmarkedLines => "Bookmark: Delete Bookmarked Lines",
            PaletteAction::DeleteUnmarkedLines => "Bookmark: Delete Unmarked Lines",
            PaletteAction::ClearBookmarks => "Bookmark: Clear All Bookmarks",
            PaletteAction::SortLinesDesc => "Transform: Sort Lines (Descending)",
            PaletteAction::SortLinesNumeric => "Transform: Sort Lines (Numeric)",
            PaletteAction::RemoveEmptyLines => "Transform: Remove Empty Lines",
            PaletteAction::JoinLines => "Transform: Join Lines",
            PaletteAction::ReverseLines => "Transform: Reverse Line Order",
            PaletteAction::EncodeBase64 => "Encode: Base64 Encode Selection/Buffer",
            PaletteAction::DecodeBase64 => "Encode: Base64 Decode Selection/Buffer",
            PaletteAction::UrlEncode => "Encode: URL Encode Selection/Buffer",
            PaletteAction::UrlDecode => "Encode: URL Decode Selection/Buffer",
            PaletteAction::ConvertToJson => "Convert: Convert Document to JSON",
            PaletteAction::ConvertToYaml => "Convert: Convert Document to YAML",
            PaletteAction::ConvertToToml => "Convert: Convert Document to TOML",
            PaletteAction::ExportMarkdownHtml => "Export: Export Markdown to HTML",
            PaletteAction::ExportTableCsv => "Export: Export Table / Sheet to CSV",
            PaletteAction::ToggleDevToolsDrawer => "Tools: Toggle Offline Dev Tools Drawer",
            PaletteAction::ToggleTwoPaneSplit => "View: Toggle 2-Tab Side-by-Side Split",
            PaletteAction::OpenFolder => "File: Open Folder in Sidebar…",
            PaletteAction::ReopenClosedTab => "Tab: Reopen Last Closed Tab",
            PaletteAction::PinUnpinTab => "Tab: Pin / Unpin Active Tab",
            PaletteAction::DuplicateTab => "Tab: Duplicate Active Tab",
            PaletteAction::MoveTabToNewWindow => "Window: Move Active Tab to New Window",
            PaletteAction::NewWindow => "Window: New Window",
            PaletteAction::ToggleFold => "Fold: Toggle Fold at Cursor",
            PaletteAction::FoldAll => "Fold: Fold All Blocks",
            PaletteAction::UnfoldAll => "Fold: Unfold All Blocks",
            PaletteAction::ToggleMacroRecord => "Macro: Start / Stop Recording Macro",
            PaletteAction::ReplayMacro => "Macro: Replay Recorded Macro",
            PaletteAction::ReplayMacroToEof => "Macro: Replay Macro to End of File",
            PaletteAction::RunExternalTool => "Tools: Run External CLI Tool…",
            PaletteAction::ToggleWhitespace => "View: Toggle Show Whitespace",
            PaletteAction::ToggleIndentGuides => "View: Toggle Indent Guides",
            PaletteAction::CycleTheme => "Theme: Cycle Dark / Light / High Contrast / System",
            PaletteAction::CheckForUpdates => "Help: Check for Updates…",
        }
    }

    pub fn shortcut(self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            match self {
                PaletteAction::Core(cmd) => cmd.shortcut(),
                PaletteAction::ToggleBookmark => "Cmd+F2",
                PaletteAction::NextBookmark => "F2",
                PaletteAction::PrevBookmark => "Shift+F2",
                PaletteAction::ReopenClosedTab => "Cmd+Shift+T",
                PaletteAction::ToggleTwoPaneSplit => "Cmd+\\",
                PaletteAction::ToggleDevToolsDrawer => "Cmd+Shift+J",
                PaletteAction::NewWindow => "Cmd+Shift+N",
                PaletteAction::ToggleFold => "Cmd+Alt+[",
                PaletteAction::ToggleMacroRecord => "Cmd+Shift+R",
                PaletteAction::ReplayMacro => "Cmd+Shift+E",
                _ => "",
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            match self {
                PaletteAction::Core(cmd) => cmd.shortcut(),
                PaletteAction::ToggleBookmark => "Ctrl+F2",
                PaletteAction::NextBookmark => "F2",
                PaletteAction::PrevBookmark => "Shift+F2",
                PaletteAction::ReopenClosedTab => "Ctrl+Shift+T",
                PaletteAction::ToggleTwoPaneSplit => "Ctrl+\\",
                PaletteAction::ToggleDevToolsDrawer => "Ctrl+Shift+J",
                PaletteAction::NewWindow => "Ctrl+Shift+N",
                PaletteAction::ToggleFold => "Ctrl+Shift+[",
                PaletteAction::ToggleMacroRecord => "Ctrl+Shift+R",
                PaletteAction::ReplayMacro => "Ctrl+Shift+E",
                _ => "",
            }
        }
    }
}

fn is_word_start(chars: &[char], idx: usize) -> bool {
    idx == 0 || matches!(chars[idx - 1], ' ' | ':' | '/' | '-' | '_')
}

/// Case-insensitive fuzzy subsequence matcher returning `(score, matched_char_indices)`.
pub fn fuzzy_match_positions(label: &str, query: &str) -> Option<(i32, Vec<usize>)> {
    let q = query.trim().to_ascii_lowercase();
    let query_chars: Vec<char> = q.chars().collect();
    if query_chars.is_empty() {
        return Some((0, Vec::new()));
    }

    let label_lower = label.to_ascii_lowercase();
    let label_chars: Vec<char> = label_lower.chars().collect();

    let mut score = 0i32;
    let mut qi = 0usize;
    let mut prev_match: Option<usize> = None;
    let mut positions = Vec::with_capacity(query_chars.len());

    for (li, &lc) in label_chars.iter().enumerate() {
        if qi < query_chars.len() && lc == query_chars[qi] {
            score += 10;
            if is_word_start(&label_chars, li) {
                score += 15;
            }
            if prev_match == Some(li.wrapping_sub(1)) {
                score += 12;
            }
            prev_match = Some(li);
            positions.push(li);
            qi += 1;
        }
    }

    if qi != query_chars.len() {
        return None;
    }

    if label_lower.contains(&q) {
        score += 40;
    }
    score -= (label_chars.len() as i32) / 4;
    Some((score, positions))
}

pub fn filter_commands(query: &str) -> Vec<PaletteCommand> {
    filter_commands_mru(query, &[])
}

/// Filter legacy `PaletteCommand` list with optional MRU-boosted ordering (most-recent first).
pub fn filter_commands_mru(query: &str, mru: &[PaletteCommand]) -> Vec<PaletteCommand> {
    let mru_rank: HashMap<PaletteCommand, usize> = mru
        .iter()
        .copied()
        .enumerate()
        .map(|(i, c)| (c, i))
        .collect();

    let q = query.trim();
    let mut scored: Vec<(i32, usize, PaletteCommand)> = PaletteCommand::ALL
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(idx, cmd)| {
            let (mut score, _) = fuzzy_match_positions(cmd.label(), q)?;
            if let Some(&rank) = mru_rank.get(&cmd) {
                score += 120 - (rank.min(20) as i32) * 5;
            }
            Some((score, idx, cmd))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, cmd)| cmd).collect()
}

/// Filter the full `PaletteAction` catalog (core + Phase 0–3 extensions) with MRU-boosted ordering.
pub fn filter_actions(query: &str, mru: &[PaletteAction]) -> Vec<PaletteAction> {
    let mru_rank: HashMap<PaletteAction, usize> = mru
        .iter()
        .copied()
        .enumerate()
        .map(|(i, a)| (a, i))
        .collect();

    let q = query.trim();
    let all = PaletteAction::all_actions();
    let mut scored: Vec<(i32, usize, PaletteAction)> = all
        .into_iter()
        .enumerate()
        .filter_map(|(idx, act)| {
            let (mut score, _) = fuzzy_match_positions(act.label(), q)?;
            if let Some(&rank) = mru_rank.get(&act) {
                score += 120 - (rank.min(20) as i32) * 5;
            }
            Some((score, idx, act))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, act)| act).collect()
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    (chars[..idx].iter().collect(), chars[idx..].iter().collect())
}

/// Render a label with matched fuzzy-query characters highlighted distinctly.
fn render_highlighted_label(
    label: &str,
    matched_positions: &[usize],
    is_selected: bool,
    theme: &Theme,
) -> AnyElement {
    if matched_positions.is_empty() {
        return div()
            .text_xs()
            .child(SharedString::from(label.to_string()))
            .into_any_element();
    }

    let pos_set: HashSet<usize> = matched_positions.iter().copied().collect();
    let normal_color = if is_selected {
        theme.text_inverse
    } else {
        theme.text_primary
    };
    let match_color = if is_selected {
        theme.warning
    } else {
        theme.text_accent
    };

    let mut row = div().flex().flex_row().items_center().text_xs();
    let mut buf = String::new();
    let mut cur_matched = false;
    let mut first = true;

    for (idx, ch) in label.chars().enumerate() {
        let is_m = pos_set.contains(&idx);
        if first {
            cur_matched = is_m;
            buf.push(ch);
            first = false;
        } else if is_m == cur_matched {
            buf.push(ch);
        } else {
            let chunk = std::mem::take(&mut buf);
            let el = div()
                .text_color(if cur_matched {
                    match_color
                } else {
                    normal_color
                })
                .when(cur_matched, |d| d.font_weight(gpui::FontWeight::BOLD))
                .child(SharedString::from(chunk));
            row = row.child(el);
            cur_matched = is_m;
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        let el = div()
            .text_color(if cur_matched {
                match_color
            } else {
                normal_color
            })
            .when(cur_matched, |d| d.font_weight(gpui::FontWeight::BOLD))
            .child(SharedString::from(buf));
        row = row.child(el);
    }

    row.into_any_element()
}

/// Compute a scroll-into-view window `(start, end)` keeping `active_idx` visible.
fn scroll_window(total: usize, active_idx: usize, max_rows: usize) -> (usize, usize) {
    if total <= max_rows {
        return (0, total);
    }
    let start = if active_idx < max_rows / 2 {
        0
    } else if active_idx + max_rows / 2 >= total {
        total - max_rows
    } else {
        active_idx - max_rows / 2
    };
    (start, (start + max_rows).min(total))
}

/// Backwards-compatible command palette entry point used by `workspace.rs`.
pub fn render_command_palette<FSelect, FClose>(
    query: &str,
    selected_index: usize,
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(PaletteCommand, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let items = filter_commands(query);
    let cursor = query.chars().count();
    let on_select = Rc::new(on_select);
    let entries: Vec<(&'static str, &'static str, PaletteCommand)> = items
        .into_iter()
        .map(|cmd| (cmd.label(), cmd.shortcut(), cmd))
        .collect();
    render_palette_shell(
        query,
        cursor,
        selected_index,
        &entries,
        theme,
        move |cmd, w, cx| on_select(cmd, w, cx),
        on_close,
    )
}

/// Full Phase 0–3 command palette with exact `palette_cursor` rendering, matched character
/// highlights, MRU-boosted ordering, scroll-into-view, and all Phase 0–3 `PaletteAction`s.
#[allow(clippy::too_many_arguments)]
pub fn render_command_palette_ex<FSelect, FClose>(
    query: &str,
    cursor: usize,
    selected_index: usize,
    mru: &[PaletteAction],
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(PaletteAction, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let items = filter_actions(query, mru);
    let on_select = Rc::new(on_select);
    let entries: Vec<(&'static str, &'static str, PaletteAction)> = items
        .into_iter()
        .map(|act| (act.label(), act.shortcut(), act))
        .collect();
    render_palette_shell(
        query,
        cursor,
        selected_index,
        &entries,
        theme,
        move |act, w, cx| on_select(act, w, cx),
        on_close,
    )
}

fn render_palette_shell<T, FSelect, FClose>(
    query: &str,
    cursor: usize,
    selected_index: usize,
    entries: &[(&'static str, &'static str, T)],
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    T: Copy + 'static,
    FSelect: Fn(T, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let active_idx = if entries.is_empty() {
        0
    } else {
        selected_index.min(entries.len() - 1)
    };
    let on_select = Rc::new(on_select);

    let caret = || {
        div()
            .w(px(1.5))
            .h(px(16.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };

    let query_box = if query.is_empty() {
        div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .child(caret())
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_muted)
                    .child("Type a command…"),
            )
    } else {
        let (before, after) = split_at_char(query, cursor);
        let mut r = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_sm()
            .text_color(theme.text_primary);
        if !before.is_empty() {
            r = r.child(SharedString::from(before));
        }
        r = r.child(caret());
        if !after.is_empty() {
            r = r.child(SharedString::from(after));
        }
        r
    };

    let mut list = div()
        .id("palette-list")
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(360.0))
        .overflow_y_scroll()
        .py(px(4.0));

    if entries.is_empty() {
        list = list.child(
            div()
                .px(px(14.0))
                .py(px(12.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No matching commands"),
        );
    } else {
        let (win_start, win_end) = scroll_window(entries.len(), active_idx, VISIBLE_PALETTE_ROWS);
        if win_start > 0 {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(2.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!("↑ {win_start} more above"))),
            );
        }

        for (idx, &(label, shortcut, item)) in
            entries.iter().enumerate().take(win_end).skip(win_start)
        {
            let is_selected = idx == active_idx;
            let on_sel = on_select.clone();
            let matched_pos = fuzzy_match_positions(label, query)
                .map(|(_, pos)| pos)
                .unwrap_or_default();

            list = list.child(
                div()
                    .id(SharedString::from(format!("palette-cmd-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .px(px(14.0))
                    .py(px(7.0))
                    .bg(if is_selected {
                        theme.accent
                    } else {
                        theme.bg_elevated
                    })
                    .text_color(if is_selected {
                        theme.text_inverse
                    } else {
                        theme.text_primary
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        if is_selected {
                            s.bg(theme.accent_hover)
                        } else {
                            s.bg(theme.bg_tab_hover)
                        }
                    })
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        on_sel(item, window, cx);
                    })
                    .child(render_highlighted_label(
                        label,
                        &matched_pos,
                        is_selected,
                        theme,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if is_selected {
                                theme.text_inverse
                            } else {
                                theme.text_muted
                            })
                            .child(SharedString::from(shortcut)),
                    ),
            );
        }

        let below = entries.len().saturating_sub(win_end);
        if below > 0 {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(2.0))
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!("↓ {below} more below"))),
            );
        }
    }

    div()
        .id("palette-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(56.0))
        .bg(rgba(0x00000066))
        .on_click(on_close)
        .child(
            div()
                .id("palette-panel")
                .flex()
                .flex_col()
                .w(px(540.0))
                .rounded(px(8.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border_focus)
                .overflow_hidden()
                .on_click(|_ev, _w, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(10.0))
                        .bg(theme.bg_input)
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .child(div().text_xs().text_color(theme.text_accent).child(">"))
                        .child(query_box)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child(SharedString::from(format!("{} cmds", entries.len()))),
                        ),
                )
                .child(list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_phase_0_to_3_actions_exist_and_have_labels() {
        assert_eq!(extra_commands().len(), 45);
        for &act in extra_commands() {
            assert!(!act.label().is_empty());
        }
        assert_eq!(
            PaletteAction::all_actions().len(),
            PaletteCommand::ALL.len() + 45
        );
    }

    #[test]
    fn mru_boosts_recently_used_actions_to_top() {
        let mru = vec![PaletteAction::DiffTwoTabs, PaletteAction::ToggleMacroRecord];
        let ordered = filter_actions("", &mru);
        assert_eq!(ordered[0], PaletteAction::DiffTwoTabs);
        assert_eq!(ordered[1], PaletteAction::ToggleMacroRecord);
    }

    #[test]
    fn fuzzy_match_returns_accurate_positions() {
        let (_, pos) = fuzzy_match_positions("Bookmark: Mark All Search Matches", "bmk").unwrap();
        assert_eq!(pos.len(), 3);
        assert_eq!(pos[0], 0); // 'B'
    }
}
