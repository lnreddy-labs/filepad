use crate::document::FileKind;
use gpui::{Rgba, rgb};

/// Active application color scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
}

impl ThemeKind {
    pub fn toggle(self) -> Self {
        match self {
            ThemeKind::Dark => ThemeKind::Light,
            ThemeKind::Light => ThemeKind::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Dark => "Dark",
            ThemeKind::Light => "Light",
        }
    }
}

/// Complete color palette used across Filepad UI and viewers.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub kind: ThemeKind,
    // Surfaces (layered elevation)
    pub bg_app: Rgba,
    pub bg_surface: Rgba,
    pub bg_elevated: Rgba,
    pub bg_tab_bar: Rgba,
    pub bg_tab_active: Rgba,
    pub bg_tab_inactive: Rgba,
    pub bg_tab_hover: Rgba,
    pub bg_toolbar: Rgba,
    pub bg_status_bar: Rgba,
    pub bg_gutter: Rgba,
    pub bg_active_line: Rgba,
    pub bg_selection: Rgba,
    pub bg_input: Rgba,
    pub bg_badge: Rgba,
    pub hover_bg: Rgba,
    pub caret_color: Rgba,
    // Borders (hairline hierarchy)
    pub border: Rgba,
    pub border_subtle: Rgba,
    pub border_focus: Rgba,
    // Text
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub text_inverse: Rgba,
    pub text_accent: Rgba,
    // Semantic
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub error: Rgba,
    pub info: Rgba,
    pub dirty_dot: Rgba,
    // Syntax highlighting
    pub syn_keyword: Rgba,
    pub syn_string: Rgba,
    pub syn_comment: Rgba,
    pub syn_number: Rgba,
    pub syn_type: Rgba,
    pub syn_operator: Rgba,
    pub syn_punctuation: Rgba,
    pub syn_attribute: Rgba,
    pub syn_key: Rgba,
    pub syn_bool: Rgba,
    // Log levels
    pub log_error: Rgba,
    pub log_warn: Rgba,
    pub log_info: Rgba,
    pub log_debug: Rgba,
    pub log_trace: Rgba,
}

impl Theme {
    pub fn for_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Dark => Self::dark(),
            ThemeKind::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            kind: ThemeKind::Dark,
            bg_app: rgb(0x0c0d10),
            bg_surface: rgb(0x111317),
            bg_elevated: rgb(0x17191f),
            bg_tab_bar: rgb(0x0c0d10),
            bg_tab_active: rgb(0x111317),
            bg_tab_inactive: rgb(0x0c0d10),
            bg_tab_hover: rgb(0x16181e),
            bg_toolbar: rgb(0x111317),
            bg_status_bar: rgb(0x0c0d10),
            bg_gutter: rgb(0x111317),
            bg_active_line: rgb(0x161920),
            bg_selection: rgb(0x234168),
            bg_input: rgb(0x0e1014),
            bg_badge: rgb(0x1d2028),
            hover_bg: rgb(0x1d2028),
            caret_color: rgb(0x589df6),
            border: rgb(0x292d36),
            border_subtle: rgb(0x1f222a),
            border_focus: rgb(0x4c8bf5),
            text_primary: rgb(0xe8eaed),
            text_secondary: rgb(0xa5abb6),
            text_muted: rgb(0x6c7380),
            text_inverse: rgb(0x0c0d10),
            text_accent: rgb(0x69a7f8),
            accent: rgb(0x3b82f6),
            accent_hover: rgb(0x589df6),
            success: rgb(0x4ade80),
            warning: rgb(0xe5b567),
            error: rgb(0xf07178),
            info: rgb(0x69a7f8),
            dirty_dot: rgb(0xe5b567),
            syn_keyword: rgb(0xc792ea),
            syn_string: rgb(0xa3d49b),
            syn_comment: rgb(0x5c6370),
            syn_number: rgb(0xd19a66),
            syn_type: rgb(0xe5c07b),
            syn_operator: rgb(0x56b6c2),
            syn_punctuation: rgb(0x8c93a0),
            syn_attribute: rgb(0xc792ea),
            syn_key: rgb(0x7aa2f7),
            syn_bool: rgb(0xd19a66),
            log_error: rgb(0xf07178),
            log_warn: rgb(0xe5b567),
            log_info: rgb(0x69a7f8),
            log_debug: rgb(0x4ade80),
            log_trace: rgb(0x6c7380),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            bg_app: rgb(0xf3f4f6),
            bg_surface: rgb(0xffffff),
            bg_elevated: rgb(0xf7f8fa),
            bg_tab_bar: rgb(0xf3f4f6),
            bg_tab_active: rgb(0xffffff),
            bg_tab_inactive: rgb(0xf3f4f6),
            bg_tab_hover: rgb(0xeaebee),
            bg_toolbar: rgb(0xffffff),
            bg_status_bar: rgb(0xf3f4f6),
            bg_gutter: rgb(0xffffff),
            bg_active_line: rgb(0xf5f7fa),
            bg_selection: rgb(0xcde3ff),
            bg_input: rgb(0xf3f4f6),
            bg_badge: rgb(0xeaebee),
            hover_bg: rgb(0xebedf0),
            caret_color: rgb(0x0969da),
            border: rgb(0xd6d9df),
            border_subtle: rgb(0xe5e7eb),
            border_focus: rgb(0x0969da),
            text_primary: rgb(0x181a1f),
            text_secondary: rgb(0x4b5263),
            text_muted: rgb(0x7a818e),
            text_inverse: rgb(0xffffff),
            text_accent: rgb(0x0969da),
            accent: rgb(0x0969da),
            accent_hover: rgb(0x0550ae),
            success: rgb(0x1a7f37),
            warning: rgb(0x9a6700),
            error: rgb(0xcf222e),
            info: rgb(0x0969da),
            dirty_dot: rgb(0xc48b1c),
            syn_keyword: rgb(0x8250df),
            syn_string: rgb(0x116329),
            syn_comment: rgb(0x8c959f),
            syn_number: rgb(0x953800),
            syn_type: rgb(0x7d4e00),
            syn_operator: rgb(0x0550ae),
            syn_punctuation: rgb(0x57606a),
            syn_attribute: rgb(0x8250df),
            syn_key: rgb(0x0550ae),
            syn_bool: rgb(0x953800),
            log_error: rgb(0xcf222e),
            log_warn: rgb(0x9a6700),
            log_info: rgb(0x0969da),
            log_debug: rgb(0x1a7f37),
            log_trace: rgb(0x7a818e),
        }
    }

    /// Subtle accent color for file-type indicator dots (6px) and status bar metadata.
    pub fn badge_color(&self, kind: &FileKind) -> Rgba {
        match kind {
            FileKind::Markdown => self.info,
            FileKind::Json => self.warning,
            FileKind::Csv | FileKind::Tsv => self.success,
            FileKind::Yaml | FileKind::Toml | FileKind::Xml => self.syn_keyword,
            FileKind::Diff => self.info,
            FileKind::Image => self.syn_string,
            FileKind::Archive => self.syn_number,
            FileKind::Sqlite => self.syn_key,
            FileKind::Log => self.error,
            FileKind::Binary => self.text_muted,
            FileKind::Code(_) => self.syn_type,
            FileKind::PlainText => self.text_muted,
        }
    }
}
