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
    // Surfaces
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
    // Borders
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
            bg_app: rgb(0x111318),
            bg_surface: rgb(0x161a22),
            bg_elevated: rgb(0x1d222c),
            bg_tab_bar: rgb(0x0d0f14),
            bg_tab_active: rgb(0x161a22),
            bg_tab_inactive: rgb(0x10131a),
            bg_tab_hover: rgb(0x1b202a),
            bg_toolbar: rgb(0x141820),
            bg_status_bar: rgb(0x0d0f14),
            bg_gutter: rgb(0x13171f),
            bg_active_line: rgb(0x1d2330),
            bg_selection: rgb(0x264f78),
            bg_input: rgb(0x0f1218),
            bg_badge: rgb(0x232a36),
            border: rgb(0x2a313e),
            border_subtle: rgb(0x1f2530),
            border_focus: rgb(0x58a6ff),
            text_primary: rgb(0xe6edf3),
            text_secondary: rgb(0xb1bac4),
            text_muted: rgb(0x6e7681),
            text_inverse: rgb(0x0d1117),
            text_accent: rgb(0x58a6ff),
            accent: rgb(0x2f81f7),
            accent_hover: rgb(0x4b93ff),
            success: rgb(0x3fb950),
            warning: rgb(0xd29922),
            error: rgb(0xf85149),
            info: rgb(0x58a6ff),
            dirty_dot: rgb(0xf0b429),
            syn_keyword: rgb(0xff7b72),
            syn_string: rgb(0xa5d6ff),
            syn_comment: rgb(0x8b949e),
            syn_number: rgb(0x79c0ff),
            syn_type: rgb(0xffa657),
            syn_operator: rgb(0xd2a8ff),
            syn_punctuation: rgb(0x9ea7b3),
            syn_attribute: rgb(0xd2a8ff),
            syn_key: rgb(0x7ee787),
            syn_bool: rgb(0x79c0ff),
            log_error: rgb(0xf85149),
            log_warn: rgb(0xd29922),
            log_info: rgb(0x58a6ff),
            log_debug: rgb(0x3fb950),
            log_trace: rgb(0x8b949e),
        }
    }

    pub fn light() -> Self {
        Self {
            kind: ThemeKind::Light,
            bg_app: rgb(0xf6f8fa),
            bg_surface: rgb(0xffffff),
            bg_elevated: rgb(0xf0f3f6),
            bg_tab_bar: rgb(0xeaeef2),
            bg_tab_active: rgb(0xffffff),
            bg_tab_inactive: rgb(0xeef1f5),
            bg_tab_hover: rgb(0xe3e8ee),
            bg_toolbar: rgb(0xf6f8fa),
            bg_status_bar: rgb(0xeaeef2),
            bg_gutter: rgb(0xf6f8fa),
            bg_active_line: rgb(0xedf2f8),
            bg_selection: rgb(0xadd6ff),
            bg_input: rgb(0xffffff),
            bg_badge: rgb(0xe1e6ec),
            border: rgb(0xd0d7de),
            border_subtle: rgb(0xe1e6ec),
            border_focus: rgb(0x0969da),
            text_primary: rgb(0x1f2328),
            text_secondary: rgb(0x424a53),
            text_muted: rgb(0x6e7781),
            text_inverse: rgb(0xffffff),
            text_accent: rgb(0x0969da),
            accent: rgb(0x0969da),
            accent_hover: rgb(0x0550ae),
            success: rgb(0x1a7f37),
            warning: rgb(0x9a6700),
            error: rgb(0xcf222e),
            info: rgb(0x0969da),
            dirty_dot: rgb(0xbf8700),
            syn_keyword: rgb(0xcf222e),
            syn_string: rgb(0x0a3069),
            syn_comment: rgb(0x6e7781),
            syn_number: rgb(0x0550ae),
            syn_type: rgb(0x953800),
            syn_operator: rgb(0x8250df),
            syn_punctuation: rgb(0x57606a),
            syn_attribute: rgb(0x8250df),
            syn_key: rgb(0x116329),
            syn_bool: rgb(0x0550ae),
            log_error: rgb(0xcf222e),
            log_warn: rgb(0x9a6700),
            log_info: rgb(0x0969da),
            log_debug: rgb(0x1a7f37),
            log_trace: rgb(0x6e7781),
        }
    }

    /// Accent color for file-type badges in the tab bar and status bar.
    pub fn badge_color(&self, kind: &FileKind) -> Rgba {
        match kind {
            FileKind::Markdown => self.info,
            FileKind::Json => self.warning,
            FileKind::Csv | FileKind::Tsv => self.success,
            FileKind::Yaml | FileKind::Toml | FileKind::Xml => self.syn_operator,
            FileKind::Log => self.error,
            FileKind::Binary => self.text_muted,
            FileKind::Code(_) => self.syn_type,
            FileKind::PlainText => self.text_secondary,
        }
    }
}
