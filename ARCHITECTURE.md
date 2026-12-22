# Filepad Architecture

Filepad is a fast, modern Rust + GPUI desktop Notepad alternative designed to handle every common file format cleanly out of the box—plain text/code, Markdown, JSON, CSV/TSV, YAML/TOML/XML, logs, and binary/hex.

## Vision & Feature Scope

- **Multi-tab workspace** with file-type badges, dirty indicator dots, close buttons, and new-tab button.
- **Smart file-type detection** using extension, shebang, and content sniffing (no relying solely on `.txt`).
- **Four view modes** per document: `Raw`, `Preview`, `Split`, `Hex` (with sensible defaults per file kind).
- **Encoding & line-ending inspection/conversion**: UTF-8, UTF-8 BOM, UTF-16 LE, UTF-16 BE, Windows-1252; LF, CRLF, CR, Mixed.
- **Built-in format viewers**:
  - Editable plain text & syntax-highlighted code editor with line numbers and active-line highlight.
  - Rendered Markdown preview (headings, paragraphs, lists, code blocks, blockquotes, tables, rules).
  - Structured JSON viewer with line/column validation error banner, pretty-print, and minify actions.
  - Scrollable CSV/TSV table viewer with sticky header, row numbers, alternating stripes, and column stats.
  - Color-coded log viewer with level filter chips (`ALL`/`ERROR`/`WARN`/`INFO`/`DEBUG`/`TRACE`) and counts.
  - Paginated Hex + ASCII inspector for binary or large files.
- **In-file search** (case-sensitive/insensitive, match count, prev/next navigation).
- **Native open/save dialogs** (`rfd`), drag-and-drop & CLI file open support.
- **Dark & Light themes** toggleable from the status bar or `Ctrl+Shift+T`.
- **Keyboard shortcuts**:
  - `Ctrl+N` New tab
  - `Ctrl+O` Open file
  - `Ctrl+S` / `Ctrl+Shift+S` Save / Save As
  - `Ctrl+W` Close tab
  - `Ctrl+F` Toggle Find bar
  - `Ctrl+Tab` Next tab
  - `Ctrl+1..4` Switch view mode (`Raw` / `Preview` / `Split` / `Hex`)
  - `Ctrl+Shift+T` Toggle dark/light theme

## Module Layout & Ownership

| Path | Owner | Responsibility |
| --- | --- | --- |
| `ARCHITECTURE.md` | `@architect` | Design doc, module layout, shared API contracts |
| `Cargo.toml`, `Cargo.lock` | `@architect` | Dependencies and build config |
| `src/main.rs` | `@architect` | GPUI app bootstrap and root window mounting |
| `src/document.rs` | `@architect` | Core types: `FileKind`, `Encoding`, `LineEnding`, `ViewMode`, `Document`, `TabState` |
| `src/theme.rs` | `@architect` | Dark/Light `ThemeKind` and `Theme` palette (`gpui::Rgba`) |
| `src/formats/` | `@formats` | Pure-Rust detection, parsing, formatting, syntax tokens, hex dump, search, unit tests |
| `src/ui/` | `@ui-shell` | Root `FilepadApp` workspace, tab bar, toolbar, status bar, find bar, welcome screen |
| `src/viewers/` | `@ui-shell` | Dispatcher and per-format viewers (text/code, Markdown, JSON, table, hex, log) |

## Dependency Choices

All dependencies are intentionally lean and verified to be compatible with Windows + Rust 1.100.1 + GPUI 0.3.0:
- `gpui = "0.3.0"` & `gpui_platform = "0.3.0"` — desktop UI framework (Direct3D 11 / Windows native backend).
- `serde`, `serde_json` — JSON validation, formatting, minifying, and tree inspection.
- `encoding_rs` — standards-compliant UTF-16 / Windows-1252 / UTF-8 decoding and encoding.
- `rfd = "0.15.4"` — native Windows Open/Save file dialogs.
- `anyhow`, `log` — error handling and diagnostics.

CSV/TSV parsing and Markdown block parsing are implemented in pure Rust inside `src/formats/` (zero extra dependencies, panic-free, full control over ragged rows and table ASTs).

## Shared Public API Contracts

### `src/document.rs`
- `FileKind`: `PlainText`, `Code(String)`, `Markdown`, `Json`, `Csv`, `Tsv`, `Yaml`, `Toml`, `Xml`, `Log`, `Binary`
- `Encoding`: `Utf8`, `Utf8Bom`, `Utf16Le`, `Utf16Be`, `Windows1252` (with `decode`, `encode`, `label`, `next`)
- `LineEnding`: `Lf`, `Crlf`, `Cr`, `Mixed` (with `detect`, `convert`, `as_str`, `label`, `next`)
- `ViewMode`: `Raw`, `Preview`, `Split`, `Hex` (with `ALL`, `label`)
- `Document`: holds `id`, `path`, `title`, `raw_bytes`, `text`, `kind`, `encoding`, `line_ending`, `dirty`, `read_only`, `view_mode`, `cursor_line`, `cursor_col`, `search_query`, `search_case_sensitive`, `search_match_index`, `hex_page`, `log_filter`.
- `TabState`: wraps `Document` and per-tab scroll state.

### `src/theme.rs`
- `ThemeKind`: `Dark`, `Light` (with `toggle`)
- `Theme`: complete `gpui::Rgba` palette for surfaces, borders, text, semantic accents, syntax highlighting, and log levels.

### `src/formats/` (implemented by `@formats`)
Expected submodules and primary public entry points:
- `mod.rs`: `pub struct FileAnalysis { pub kind: FileKind, pub encoding: Encoding, pub line_ending: LineEnding, pub is_binary: bool, pub preview_text: String }`, `pub fn analyze_file(path: Option<&Path>, bytes: &[u8]) -> FileAnalysis`
- `detect.rs`: file-type, encoding, line-ending, and binary detection helpers
- `json.rs`: JSON validation (line/col error), pretty-print, minify, flattened tree nodes
- `table.rs`: CSV/TSV delimiter sniffing, header/rows parsing, column stats (safe on ragged/quoted rows)
- `markdown.rs`: Markdown block AST (headings, paragraphs, bullet/ordered lists, fenced code blocks, blockquotes, tables, horizontal rules)
- `hex.rs`: paginated/windowed Hex + ASCII dump generator
- `log.rs`: log level classification (`ERROR`/`WARN`/`INFO`/`DEBUG`/`TRACE`), timestamp detection, summary counts
- `code.rs`: lightweight tokenizer producing typed tokens (`Keyword`, `String`, `Comment`, `Number`, `Type`, `Operator`, `Punctuation`, `Attribute`, `Key`, `Bool`, `Plain`)
- `search.rs`: in-buffer search returning line/col/byte offsets for case-sensitive or insensitive queries

### `src/ui/` & `src/viewers/` (implemented by `@ui-shell`)
- `src/ui/mod.rs` exports `pub use workspace::FilepadApp;`
- `FilepadApp::new(window: &mut Window, cx: &mut Context<Self>, initial_paths: Vec<PathBuf>) -> Self` (or `FilepadApp::new(initial_paths, cx)`) so `src/main.rs` can mount it in one line.
- `src/viewers/mod.rs` dispatches rendering based on `Document.kind` and `Document.view_mode`.
