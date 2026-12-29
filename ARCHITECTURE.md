# FilePad Architecture (`v0.5.0`)

FilePad is a fast, cross-platform (Windows, macOS, Linux), memory-safe Rust + GPUI desktop Notepad alternative and native multi-format data inspector. It is designed to replace heavyweight Electron editors and fragmented viewer utilities with a single lean binary that stays **100% offline**, with **zero telemetry** and **zero forced AI bloat**.

---

## 1. Core Design Philosophy & Capabilities

- **Instant Everyday Editor**: Multi-tab workspace with persistent auto-titled scratchpads, pinned tabs, duplicate-filename disambiguation, reopen closed tab (`Ctrl+Shift+T` / `Cmd+Shift+T`), 2-pane side-by-side tab split, drag-and-drop files/folders, and multi-window support.
- **Scale Without Stalling**: Files above `streaming_threshold_mb` (default `16 MB`) open immediately in 256 KB UTF-8-aligned disk windows with encoding-aware decoding, line snapping, forward/backward streaming search (512 KB overlapping chunks), live `tail -f`, and atomic in-place splice saves.
- **Four View Modes + Built-In Diff**: Every buffer supports `Raw`, `Preview`, `Split` (mouse-drag resizable divider, double-click resets to 50/50), and `Hex`, plus built-in Unified & Side-by-Side Diff (open tabs, clipboard, or unsaved edits vs. disk) with key-sorted Semantic JSON/YAML comparison.
- **Unified Native Inspectors**: Smart detection via extension, shebang, content sniffing, and magic-byte headers automatically routes Plain Text, Code (25+ languages), Markdown, JSON/JSONC/JSONL, CSV/TSV, Excel/ODS spreadsheets, Apache Parquet, SQLite, Logs (multiline + ANSI + JSONL), YAML/TOML/XML, Hex/Binary, Archives (`.zip`/`.tar`/`.tar.gz`/`.tar.zst`/`.gz`/`.zst`), Images (PNG/JPEG/GIF/BMP/WebP/ICO + SVG + EXIF), `.env`, X.509 certificates, `.har`, `.ipynb`, and an offline Dev Tools Drawer.
- **True Cross-Platform & Portable**: Native platform shortcuts (`Cmd` on macOS, `Ctrl` on Windows/Linux), OS-native monospace font fallbacks (`Consolas` / `Menlo` / `DejaVu Sans Mono`), Dark / Light / WCAG AAA High-Contrast / System themes, True Portable Mode (`--portable` or `portable.flag`), CLI & `stdin` piping (`cmd | filepad -`), and Single-Instance IPC.

---

## 2. Full Module Map

### Top-Level Application Modules (`src/`)

| File | Responsibility |
| --- | --- |
| `src/main.rs` | GPUI bootstrap, CLI argument parsing (`--help`, `--version`, `--portable`, `--diff`, `-l/--line`, `-r/--read-only`, `-n/--new-window`, `-` stdin, `path:line[:col]`), portable-mode detection, Single-Instance IPC client handoff & background listener startup, window bounds restore/save, `on_window_should_close` dirty-tab confirmation, macOS `on_open_urls`, and `open_filepad_window` for multi-window creation. |
| `src/document.rs` | Core document model: `FileKind`, `Encoding` (`Utf8`, `Utf8Bom`, `Utf16Le`, `Utf16Be`, `Windows1252`), `LineEnding` (`Lf`, `Crlf`, `Cr`, `Mixed`), `ViewMode` (`Raw`, `Preview`, `Split`, `Hex`), `Document`, and `TabState`. Maintains an incrementally synchronized `ropey::Rope` alongside `text: String`, O(1) `Cell`-cached `line_count()` / `word_count()`, revision-exact `saved_revision` dirty tracking across undo/redo, Line Bookmarks (`BTreeSet<usize>`), Code Folding (`BTreeSet<usize>`), Scratchpad metadata (`scratchpad_id`, `auto_title`, `pinned`), `in_memory_bytes`, 64-bit `byte_len_u64()` / `format_size_u64()`, CR-aware EOF line splitting, and streaming window state (`from_streaming_with_binary`, `reopen_with_encoding`, `release_clean_utf8_raw_bytes`). |
| `src/session.rs` | Persistence, Portable Mode, CLI parser, and Single-Instance IPC. Routes config/state to `<exe_dir>/filepad_data/` when `--portable` or `portable.flag`/`.portable` is active. Provides `atomic_write_file` (temp sibling + Unix `0o600` + atomic rename / Windows backup-swap), sensitive-file recovery exclusion (`should_exclude_from_recovery`), collision-free recovery IDs (`generate_unique_buffer_id`), persistent auto-titled scratchpads (`ScratchpadEntry`, `derive_auto_title`), expanded `SessionState` & `AppSettings` (with `#[serde(default)]` backwards compatibility), `tools.json` external tool configs, quote-aware `parse_command_line_args`, `CliArgs`/`FileOpenTarget`, and pure-std IPC (`start_ipc_listener`, `try_send_to_running_instance`). |
| `src/theme.rs` | `ThemeKind` (`Dark`, `Light`, `HighContrast`, `System`), cross-platform `detect_system_dark_mode()` (macOS `defaults`, Windows registry / `COLORFGBG`, Linux `GTK_THEME` / `COLORFGBG`), WCAG AAA `Theme::high_contrast()` (verified >= 7.0:1 contrast ratio), complete `gpui::Rgba` color token palette, and `font_family_fallback()` resolving platform-native monospace defaults. |
| `src/watcher.rs` | Event-driven OS file watcher (`FileWatcher` using `notify 8` non-recursive parent-directory watches with ~150ms coalesced `WatchEvent` draining), keystroke macro recorder (`MacroRecorder`, `MacroOp`), and external CLI tool runner (`run_external_tool` with `{file}`/`{dir}` substitution, optional selection stdin piping, and bounded output capture). |

### Format & Data Engine (`src/formats/`)

All modules under `src/formats/` are pure Rust with zero GPUI dependencies so they remain fast, unit-testable headless, and safe to invoke from background worker threads.

| Module | Responsibility |
| --- | --- |
| `src/formats/mod.rs` | Central `analyze_file(path, bytes) -> FileAnalysis` entry point combining extension, shebang, magic-byte, encoding, line-ending, and `SubFormat` (`Jsonl`, `Svg`, `Env`, `Spreadsheet`, `Parquet`, `Certificate`, `Har`, `Notebook`, `BinaryPlist`) detection. |
| `src/formats/detect.rs` | Magic-byte header sniffing (`sniff_magic_bytes`: PNG, JPEG, GIF, WebP, ICO, BMP, ZIP, GZIP, ZSTD, TAR, SQLite, Parquet `PAR1`, X.509 PEM/DER, Binary Plist), extended encoding detection (`Shift_JIS`, `EUC-JP`, `GBK`, `Big5`, BOM-less UTF-16LE/BE), bounded 64 KB JSON content sniffing, 2-column CSV sniffing with prose guard, and 40+ extension/filename mappings. |
| `src/formats/code.rs` | Stateful multi-line syntax lexer (`LexerState`, `tokenize_line_stateful`) supporting nested `/* ... */` comments, HTML/XML tags/attributes/comments, Python triple-quoted strings, Rust `r#"..."#` raw strings & lifetimes, JS/TS template literals, CSS hex colors, and 25+ language keyword tables. Also provides `compute_fold_ranges` (brace, indent, XML tag) and string/comment-aware `find_matching_bracket_aware`. |
| `src/formats/json.rs` | JSONC stripping & validation (`strip_jsonc`, `validate_jsonc`), single-pass tree flattening with canonical JSONPath (`JsonTreeRow::path`, un-truncated `raw_value`, `DEFAULT_JSON_MAX_NODES = 5_000`), `matches_json_query` (JSONPath `$.items[*].id`, `..email` & substring), `json_array_to_table`, paginated `parse_jsonl` with invalid-line tracking, and recursive sorted-key `canonicalize_json` (compatible with `serde_json/preserve_order`). |
| `src/formats/table.rs` | RFC-4180 CSV/TSV delimiter sniffing, `has_header` toggle, global `TableQuery` (global + per-column filters and numeric-aware full-dataset sort before pagination), streaming `ColumnStats` (non-empty, null%, distinct, min/max/sum/avg), typed JSON/Markdown/CSV export, and row/column CRUD helpers. |
| `src/formats/spreadsheet.rs` | `calamine 0.41` workbook loader (`inspect_spreadsheet` / `inspect_spreadsheet_bytes`) for `.xlsx`, `.xls`, `.xlsb`, and `.ods` with multi-sheet switching, substring filtering, numeric-aware sorting, pagination, Excel serial date formatting, and CSV/JSON export. |
| `src/formats/parquet_fmt.rs` | Feature-gated (`parquet-viewer`, default on) Apache Parquet reader using `parquet 60` (`flate2-zlib-rs` + `snap`) extracting leaf schema, metadata, compression stats, and row-group-skipping paginated rows, with a clean fallback stub under `--no-default-features`. |
| `src/formats/sqlite.rs` | `rusqlite` (bundled) schema inspector (`inspect_sqlite_schema`: tables, views, indexes, triggers, `CREATE` DDL, `PRAGMA table_info`, foreign keys), safe read-only SQL runner (`execute_sqlite_query`), filtered/sorted pagination (`query_sqlite_table_filtered` with `skip_exact_count` fast path), BLOB reads, and CSV/JSON/Markdown export. |
| `src/formats/log.rs` | `LogLevelMask` bitmask and `LogFilterSpec` (multi-level toggles + regex/keyword include & exclude), multiline stack-trace continuation grouping, JSONL structured log parsing (including Pino numeric levels), ANSI SGR 16/256/RGB span parser (`parse_ansi_spans`), syslog/Apache/Nginx/epoch timestamp extraction, Error-Density Minimap bucketing (`compute_log_density_buckets`), and custom highlight rules. |
| `src/formats/markdown.rs` | `pulldown-cmark 0.13` GFM parser (`parse_markdown_document`) producing rich blocks (nested lists, task checkboxes with 0-based `source_line`/`byte_offset`, GFM table alignments, YAML frontmatter, GitHub callouts `[!NOTE]`..`[!CAUTION]`, images, TOC outline), `toggle_markdown_task`, and safe `export_markdown_to_html` with `sanitize_uri`. |
| `src/formats/structured.rs` | `quick-xml`, `serde_yaml_ng` (multi-document YAML), and `toml` validators with accurate 1-based line/column diagnostics, unified collapsible tree (`flatten_structured_tree`) + ancestor-preserving filter, real pretty-printers, `canonicalize_yaml`, and `convert_structured` (JSON ↔ YAML ↔ TOML). |
| `src/formats/diff_engine.rs` | `similar 2.7` diff engine (`compute_text_diff`) generating unified and aligned side-by-side rows with dual line numbers, inline word/char `DiffSpan` highlights, hunk indices, unified patch export, semantic JSON/YAML key-sorted canonicalization, and uncapped `parse_unified_patch`. |
| `src/formats/hex.rs` | Paginated 16-byte hex/ASCII dump, `ExtendedByteInspection` (`u8`–`u64`, `i8`–`i64`, `f32`/`f64` LE+BE, binary bits, UTF-8/UTF-16, Unix UTC timestamp, C-string), wildcard hex (`DE ?? BE`) & cancellable streaming file search, `extract_strings`, `identify_magic_header`, Copy As (Hex / C-Array / Base64), and in-memory byte patching. |
| `src/formats/archive.rs` | Multi-format archive inspection (`.zip`/`.jar`/`.whl`/`.apk`/`.epub`/`.docx`, `.tar`, `.tar.gz`/`.tgz`, `.tar.zst`/`.tzst`, `.gz`, `.zst`) with paginated `ArchiveListing`, binary-safe entry reads, folder-tree/filter/sort helpers, and zip-slip/symlink-safe extraction (`sanitize_archive_relative_path`). |
| `src/formats/image_meta.rs` | Fast header & metadata parser (`read_image_metadata` / `_from_bytes`) for PNG (`tEXt`/`iTXt`), JPEG (EXIF orientation/make/model/date), GIF, BMP, WebP (`VP8 `/`VP8L`/`VP8X`), and ICO/CUR (including `0 -> 256` and embedded PNG IHDR). |
| `src/formats/devtools.rs` | 100% offline developer inspector: confidence-ranked Smart Detect (`detect_dev_payload`), JWT decoder + `exp`/`iat`/`nbf` status check, X.509 PEM/DER chain parser (`x509-parser` + SHA-256 fingerprint), `.env` parser + secret masking, `.har` parser + shell-safe cURL generator, `.ipynb` notebook parser, Base64/URL/Hex/SHA-256, and pure-Rust epoch ↔ ISO-8601 UTC conversion. |
| `src/formats/large_file.rs` | >16 MB streaming engine: raw header sniff (`detect_large_file_encoding_and_binary`), encoding-aware & line-snapped 256 KB disk windows (`read_text_window_aligned`), exact `LossyOffsetMap`, forward/backward cancellable streaming search (512 KB overlapping chunks), encoding-aware atomic splice save (`splice_file_range_with_encoding`), and incremental `tail -f` delta reader (`read_tail_delta_decoded`). |
| `src/formats/search.rs` | Checked regex/plain/whole-word search (`find_matches_checked_limited`, 50,000-match cap), active-match replacement (`replace_match_at` with preserve-case, `\n`/`\t` unescaping, capture expansion), selection search, cancellable folder search (`FolderSearchOptions`: globs, `.gitignore`, size cap, 10,000 hit cap), and all-open-buffers search. |
| `src/formats/text_nav.rs` | Multi-line word jumps, smart `Home`, line-wrapping `Left`/`Right`, sticky-column `Up`/`Down`, and text transforms (`sort_lines_ext` for desc/numeric/natural/dedup, remove empty/whitespace lines, join/reverse lines, Base64/URL/JSON escape). |

### Viewers & Cache Layer (`src/viewers/`)

| Module | Responsibility |
| --- | --- |
| `src/viewers/mod.rs` | Central dispatcher routing `Document.kind`, `SubFormat`, and `ViewMode` into per-format viewers via `ViewCache` (zero per-frame disk/SQLite I/O) and managing the mouse-drag resizable Split pane divider (double-click resets to 50/50). |
| `src/viewers/cache.rs` | Bounded LRU + byte-budgeted `ViewCache` (`DEFAULT_MAX_CACHED_TABS = 16`, `DEFAULT_MAX_CACHE_BYTES = 64 MiB`, up to `4` query/page variants per slot), view-mode gated (skips heavy preview parsing in `Raw`/`Hex`), keyed by `(doc_id, revision, disk_mtime, query_key)`, with single-pass `CachedJson` and slots for all viewers and search matches. |
| `src/viewers/text_editor.rs` | Custom GPUI text/code editor with real painted-bounds hit-testing (`canvas` bounds), multi-segment soft word wrap, visual tab expansion + whitespace glyphs + indent guides, string/comment-aware bracket highlights, unified search + smart identifier highlighting, stateful multi-line syntax highlighting, code folding gutter chevrons & `… N lines` pills, clickable bookmark dots, and proportional draggable virtual scrollbar. |
| `src/viewers/json_view.rs` | Interactive JSON/JSONC/JSONL explorer: live JSONPath/substring query bar, JSONC badge, Array-to-Table toggle, JSONL table + pretty preview + invalid-line jumps, Expand/Collapse All, Sort Keys, Copy Path/Value, and Load More pagination. |
| `src/viewers/table_view.rs` | Query-cached CSV/TSV grid with sticky pinned headers, global + per-column filter inputs, numeric-aware global sort, No-Header toggle, adjustable column widths, full-dataset `ColumnStats` bar, full-cell inspector, row/column CRUD, and CSV/JSON/Markdown export. |
| `src/viewers/log_view.rs` | Multi-level `LogLevelMask` chips, regex include/exclude bar, wrap/horizontal-scroll toggle, multiline stack-trace `↳` guides, ANSI SGR color/style rendering, JSONL structured log toggle, and clickable Error-Density Minimap bar. |
| `src/viewers/sqlite_view.rs` | Cache-backed SQLite explorer (zero `rusqlite` calls in `render`): Tables/Views sidebar, interactive SQL Query Runner with elapsed timing, Schema/DDL/Indexes/FKs view, column sort & row filter, Open BLOB in Hex, and CSV/JSON/Markdown export. |
| `src/viewers/markdown_view.rs` | `pulldown-cmark` GFM renderer with nested lists, clickable task checkboxes, aligned tables, collapsible YAML frontmatter, GitHub callouts, GPUI local image rendering, syntax-highlighted code blocks with Copy button, collapsible TOC Outline sidebar, and Export HTML. |
| `src/viewers/structured_view.rs` | Unified collapsible YAML/TOML/XML tree explorer with filter bar, Expand/Collapse All, Copy Path/Value, error-line jump banner, and 1-click format conversion (`→ JSON` / `→ YAML` / `→ TOML`). |
| `src/viewers/hex_view.rs` | Clickable per-byte Hex & ASCII grid, Hex/ASCII/Wildcard search bar, Strings view mode with offset jump, magic-header badge, right-hand LE/BE Data Inspector sidebar, and Copy As (Hex / C-Array / Base64). |
| `src/viewers/archive_view.rs` | Cache-backed multi-format archive browser with format badge, accurate totals/compression ratio, filter & sort (`Name`/`Size`/`Ratio`), Extract All, and per-entry Open (text or in-memory image) + Extract. |
| `src/viewers/image_view.rs` | Cache-backed image viewer supporting on-disk and archive-extracted `in_memory_bytes`, WebP/ICO zoom, toggleable GPUI `canvas` transparency checkerboard, EXIF/metadata drawer, and smooth zoom controls. |
| `src/viewers/diff_view.rs` | Uncapped `DiffDocument` viewer with Unified / Side-by-Side toggle, Semantic JSON/YAML toggle, dual line gutters, inline word highlights, Prev/Next Hunk navigation, Copy Patch, and `+added`/`-removed` stats. |
| `src/viewers/extras_view.rs` | Specialized native viewers for Spreadsheets (`.xlsx`/`.ods`), Parquet, `.env` (with 1-click Mask Secrets), X.509 Certificates, `.har` (with timing bars & Copy as cURL), `.ipynb` Notebooks, SVG (with Checkerboard/Dark/Light backdrop), and the toggleable offline Dev Tools Drawer. |

### UI Shell (`src/ui/`)

| Module | Responsibility |
| --- | --- |
| `src/ui/mod.rs` | Re-exports `FilepadApp` and UI submodules. |
| `src/ui/workspace.rs` | Root `FilepadApp` entity orchestrating tabs, 2-pane split, async background tasks, OS watcher & IPC poll loop, cross-platform `Cmd`/`Ctrl` keybindings, multi-cursor actions, Find/Replace in Files, macro record/replay, external CLI tools, and modal/drawer state. |
| `src/ui/tab_bar.rs` | Tab strip with auto-titled scratchpads, duplicate-filename parent disambiguation, pinned tabs, dirty dots, middle-click close, left/right reorder buttons, and `+` new scratchpad button. |
| `src/ui/toolbar.rs` | Compact view-mode switcher, breadcrumbs, Diff, 2-Pane Split, Bookmarks, Dev Tools Drawer, and Settings triggers. |
| `src/ui/status_bar.rs` | O(1) line/word/64-bit size stats (streaming window vs. total size), Portable badge, `● REC` macro indicator, bookmark count, Watch live-reload pill, Dev Tools pill, encoding/EOL selectors, and Settings gear. |
| `src/ui/sidebar.rs` | Collapsible folder tree with file counts, explicit Open Folder button, quick filename filter (auto-expanding matches), and Refresh action. |
| `src/ui/find_bar.rs` | Clickable Find & Replace inputs with exact cursor placement, regex error banner, `50,000+` truncation display, In Selection, Preserve Case, Mark All, and All Tabs controls. |
| `src/ui/command_palette.rs` | Fuzzy command launcher supporting `PaletteCommand` + 45+ `PaletteAction` entries, matched-character highlights, MRU ordering, and platform-aware shortcut hints. |
| `src/ui/quick_open.rs` | Workspace & open-tab/scratchpad quick opener supporting `:line` jump syntax (Windows drive-letter safe) and matched-character highlights. |
| `src/ui/settings_modal.rs` | Scrollable preferences modal covering font, size, line height, tab/indent, themes (`Dark`/`Light`/`High Contrast`/`System`), whitespace/guides, save hygiene, streaming threshold, external diff tool, keybinding preset, and "Open `settings.json`". |
| `src/ui/context_menu.rs` | Viewport-clamped context menu with platform-aware shortcut labels. |
| `src/ui/welcome.rs` | Empty-workspace landing screen with platform-aware shortcuts and capability cards. |

---

## 3. Architectural & Security Invariants

1. **100% Offline, Zero Telemetry, Zero Forced AI**
   - FilePad makes no background network calls, ships no analytics/telemetry SDKs, and embeds no cloud or local AI runtimes. Update checks are strictly disabled by default (`check_updates_opt_in: false`).
   - All Dev Tools (JWT decoding, X.509 certificate inspection, Base64/URL/Hex/SHA-256, `.env` masking, `.har` cURL export) run completely locally.

2. **Non-Blocking Async Background Execution**
   - Heavy I/O and CPU scans—streaming splice saves (`splice_file_range_with_encoding`), streaming file search (`search_file_next_cancellable` / `search_file_prev`), folder search (`search_in_folder_with_options`), directory tree scans, 500ms-debounced atomic recovery/scratchpad persistence, and external CLI tools—execute on GPUI's background executor (`cx.background_executor()` / `cx.spawn()`) with `AtomicBool` cancellation so typing and scrolling never block.

3. **Bounded View Caching & Zero Per-Frame Disk I/O**
   - `ViewCache` enforces both a tab LRU cap (`16` documents) and a memory budget (`64 MiB`), with up to `4` query/page variants per document.
   - Heavy preview parsers are skipped when a document is in `ViewMode::Raw` or `ViewMode::Hex`.
   - Viewers (`sqlite_view`, `archive_view`, `image_view`, `table_view`, `json_view`, `markdown_view`, `structured_view`, `log_view`, `diff_view`) read exclusively from cached snapshots during `render()`—never issuing blocking disk reads or `rusqlite` queries per frame.

4. **Atomic Writes & Sensitive-File Recovery Hygiene**
   - `session::atomic_write_file` writes to a PID/sequence-unique sibling temp file (setting `0o600` permissions on Unix *before* writing), flushes, and atomically replaces the target (with backup-swap fallback on Windows).
   - Crash recovery skips files matching sensitive globs (`.env`, `.env.*`, `*.pem`, `*.key`, `id_rsa`, `*.p12`, `*.pfx`, plus user-configured `recovery_exclude_globs`) so secrets are not copied into recovery folders.

5. **Safe Markdown HTML Export (`sanitize_uri`)**
   - `formats::markdown::export_markdown_to_html` escapes raw HTML and validates every link/image URI against a strict allowlist (`http://`, `https://`, `mailto:`, `#`, and safe relative paths), explicitly blocking `javascript:`, `vbscript:`, `data:`, `file:`, `ms-msdt:`, protocol-relative/UNC paths, and ASCII control characters.

6. **Zip-Slip & Symlink-Escape Archive Defense**
   - `formats::archive::sanitize_archive_relative_path` rejects absolute paths, `..` parent traversal, Windows drive prefixes, null bytes, and symlinks resolving outside the destination directory before extracting any `.zip` or `.tar*` entry.

7. **Read-Only SQLite Query Execution**
   - Both schema/table inspection and the interactive ad-hoc SQL runner open databases with `OpenFlags::SQLITE_OPEN_READ_ONLY` and immediately execute `PRAGMA query_only = ON`, preventing accidental mutation of production databases.

8. **Hardened Single-Instance IPC**
   - On Unix, the IPC socket is created with `0o600` permissions and verifies live listeners before cleaning stale sockets. On Windows/fallback, the TCP listener binds strictly to `127.0.0.1:0` and authenticates connections using a random per-session nonce stored in a `0o600` `ipc.lock` file verified in constant time.

9. **Lean Release Binary Profile**
   - Curated dependencies use minimal feature flags (`zip` with `deflate` only; `pulldown-cmark` with `html` only; `notify` without polling bloat; `parquet` optional via `parquet-viewer` with `flate2-zlib-rs` + `snap`).
   - `[profile.release]` enables `lto = "thin"`, `strip = true`, and `codegen-units = 1` for compact, fast native binaries.

---

## 4. Dependency Highlights (`Cargo.toml`)

- **UI & Platform**: `gpui 0.3.0`, `gpui_platform 0.3.0` (`x11`, `wayland`), `rfd 0.15.4`
- **Text, Diff, Markdown & Watching**: `ropey 1.6`, `pulldown-cmark 0.13`, `similar 2` (`inline`, `unicode`), `notify 8` (`macos_fsevent`)
- **Formats & Data**: `serde` / `serde_json` (`preserve_order`), `encoding_rs`, `regex`, `toml 1.2`, `quick-xml 0.42`, `serde_yaml_ng 0.10`, `rusqlite 0.44` (`bundled`), `calamine 0.41`, `parquet 60` (optional `parquet-viewer` feature)
- **Archives**: `zip 9` (`deflate`), `tar 0.4`, `flate2 1.1`, `ruzstd 0.9`
- **Offline Dev Tools & IDs**: `base64 0.23`, `sha2 0.11`, `x509-parser 0.18`, `uuid 1` (`v4`)

---

## 5. Build, Test & Packaging Layout

### Local Build & Verification

```bash
# Run full unit test suite (default features including parquet-viewer)
cargo test

# Verify lean build without Parquet support
cargo test --no-default-features

# Lint & formatting checks (matching CI)
cargo fmt --all -- --check
cargo clippy --all-targets --no-deps -- -D warnings

# Optimized release binary (thin LTO + stripped)
cargo build --release

# Ultra-lean release binary (without Parquet)
cargo build --release --no-default-features
```

> **Linux build prerequisites**: `pkg-config`, `libx11-dev`, `libxcb1-dev`, `libxkbcommon-dev`, `libxkbcommon-x11-dev`, `libwayland-dev`, `libvulkan-dev`, `libfontconfig1-dev`, `libgtk-3-dev`, `libasound2-dev`.

### Windows Resource Embedding (`build.rs` & `assets/`)

- `build.rs` invokes MSVC `rc.exe` or GNU `windres` on Windows targets to compile `assets/app.rc`, passing `CARGO_PKG_VERSION` macros dynamically.
- Embeds `VS_VERSION_INFO`, `assets/icon.ico`, and `assets/filepad.manifest` (PerMonitorV2 DPI awareness, `longPathAware`, UTF-8 `activeCodePage`, Common Controls v6).

### Cross-Platform Packaging (`packaging/` & `.github/workflows/release.yml`)

| Path | Platform & Purpose |
| --- | --- |
| `packaging/windows/filepad.iss` | Inno Setup 6 installer script (Explorer right-click "Open with FilePad", `PATH` registration, optional text/config file associations). |
| `packaging/macos/Info.plist` | macOS `FilePad.app` bundle manifest (Retina high-DPI, automatic graphics switching, UTI/document type associations). |
| `packaging/linux/filepad.desktop` | FreeDesktop `.desktop` launcher entry with multi-format `MimeType` declarations. |
| `packaging/linux/io.github.lnreddy_labs.filepad.metainfo.xml` | AppStream metadata for Linux software centers and packaging pipelines. |
| `.github/workflows/release.yml` | Least-privilege GitHub Actions workflow (`contents: read` default; `contents: write` only on tag-gated `publish-release`). Runs Linux `ci` (`fmt`, `test`, `clippy`) and builds/checksums release archives for Windows (`x86_64` `.zip`), macOS (`aarch64` & `x86_64` `.app` `.tar.gz`), and Linux (`x86_64` `.tar.gz`). |

### Marketing & Interactive Demo Site (`site/`)

- `site/server.js`: Zero-dependency Node.js static & API server with strict `Content-Security-Policy` headers, ETag caching, and dynamic Markdown release-highlight parsing from GitHub Releases (`/api/release`).
- `site/index.html`, `site/app.js`, `site/styles.css`: Self-hosted-font landing page featuring an interactive in-browser workspace demo (streaming 214 MB log windows + minimap, CSV table, collapsible JSON tree, Hex/Strings inspector, Markdown preview, and live overlay editing).
