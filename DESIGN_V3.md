# Filepad v0.3 — Enterprise Minimalist Design Language

This specification defines the visual and interaction refinements for Filepad v0.3, moving from a proof-of-concept aesthetic to a quiet, crisp, enterprise-grade desktop editor inspired by **Zed**, **Linear**, and **modern VS Code**.

## Core Principles

1. **Layered Surface Elevation**: Separate chrome from content through subtle luminance steps rather than heavy boxes or drop shadows.
   - Chrome (`bg_tab_bar`, `bg_status_bar`) sits slightly deeper (Dark) or slightly cooler/darker (Light) than the active editor surface (`bg_surface`).
   - Floating overlays (`bg_elevated`, command palette, popovers) step one level above the surface with a hairline border.
2. **Hairline Borders**: Use 1px `border_subtle` dividers between chrome bands and tabs. Reserve `border` for focused containers and overlays, and `border_focus` for active input focus rings.
3. **Quiet Chrome**: Controls should recede until needed. Ghost buttons hover softly via `hover_bg`. Never display noisy internal diagnostics, initialization messages, or full raw OS paths in persistent chrome.

## Component Specifications

### Tab Bar (`34px–36px`)
- **No loud text badges**: Replace `[JSON]`, `[MD]`, `[CSV]`, `[TXT]` pills with a subtle **6px circular colored dot** using `theme.badge_color(&kind)`.
- **Tab label**: Clean filename with ellipsis truncation for long names. Active tab uses `bg_tab_active` with a crisp top hairline accent (`accent`) and `text_primary`. Inactive tabs use `text_muted`/`text_secondary`.
- **Dirty indicator**: Quiet dot (`dirty_dot`) next to the filename; subtle `×` close button that becomes prominent on hover.
- **New tab**: Minimal `+` ghost button aligned cleanly on the right edge of the tab strip.

### Toolbar / File Header (`38px`)
- **Compact breadcrumb path**: Display `parent / filename` (e.g. `samples / README.md`) or just the filename for untitled buffers — never a sprawling `C:\Users\...\file.ext` absolute path.
- **Segmented view-mode control**: Compact `Raw | Preview | Split | Hex` pill group sitting on `bg_input` with `bg_elevated` active segment.
- **Ghost action buttons**: Quiet `Open`, `Save`, `Format` (enabled for JSON/XML/YAML/TOML), and `Copy` controls.

### Status Bar / Footer (`24px`, hairline top border)
- **Zero tech/init spam**: No `"Buffer initialized"`, `"Ready"`, or raw `"Opened C:\..."` dumps. Transient status text is empty by default and only shows concise confirmations (`"Saved"`) or real error messages.
- **Left cluster**: `Ln 1, Col 1` (plus `· N sel` only when text is selected, computed by `formats::selection_char_count`).
- **Right cluster**: `UTF-8` · `LF` · `Markdown` · `Find` · `Dark`/`Light` — quiet, evenly spaced clickable metadata.

### Welcome Screen
- Centered minimalist identity (`Filepad`), concise subtitle, two crisp primary/secondary actions (`Open File`, `New File`), and a subtle horizontal keyboard shortcut strip. No bulky POC feature-card grids.

## Mouse-Driven Editing & Selection Specification

- **Monospace hit testing**: Measure monospace glyph advance width via `window.text_system()` (with safe fallback) so clicking any screen X maps accurately to the nearest character column, including scrolled lines and clicks past end-of-line.
- **Single click (`MouseDown`)**: Focus editor key context immediately, place caret at `(line, col)`. With `Shift`, extend from existing `selection_anchor`. Without `Shift`, clear selection and begin a potential drag anchor at `(line, col)`.
- **Drag select (`MouseMove` while left button pressed)**: Continuously update `(cursor_line, cursor_col)` relative to `selection_anchor` across characters and lines.
- **Mouse up (`MouseUp`)**: End drag; clear `selection_anchor` if anchor equals cursor.
- **Double-click (`click_count == 2`)**: Select word/token under cursor using `formats::word_bounds_at(line, col_chars)`.
- **Triple-click (`click_count >= 3`)**: Select the entire clicked line.
- **Word navigation**: `Ctrl+Left` / `Ctrl+Right` (and `Ctrl+Shift+Left` / `Ctrl+Shift+Right`) using `formats::prev_word_col` and `formats::next_word_col`.
- **Inline caret & selection rendering**:
  - Render a crisp 2px vertical caret (`theme.caret_color`) directly between the glyphs before and after `cursor_col`.
  - Render inline selection highlight (`theme.bg_selection`) spanning the exact selected character slice on each line.

## Theme Token Refinements (`src/theme.rs`)

- **Dark**: Deep neutral slate/charcoal layers (`#0c0d10` chrome, `#111317` editor surface, `#17191f` elevated, `#1d2028` hover, `#22262f` hairline border, `#234168` selection tint, `#589df6` caret).
- **Light**: Crisp neutral paper/fog layers (`#f3f4f6` chrome, `#ffffff` editor surface, `#f7f8fa` elevated, `#ebedf0` hover, `#e5e7eb` hairline border, `#cde3ff` selection tint, `#0969da` caret).
- **Backwards compatibility**: All existing `Theme` field names remain intact. Added `hover_bg` and `caret_color` helpers for interactive ghost controls and the inline editor caret.
