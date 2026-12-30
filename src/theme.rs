use crate::document::FileKind;
use gpui::{Rgba, rgb};

/// Active application color scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemeKind {
    #[default]
    Dark,
    Light,
    HighContrast,
    System,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 4] = [
        ThemeKind::Dark,
        ThemeKind::Light,
        ThemeKind::HighContrast,
        ThemeKind::System,
    ];

    /// Cycle through available themes: Dark -> Light -> HighContrast -> System -> Dark.
    pub fn toggle(self) -> Self {
        match self {
            ThemeKind::Dark => ThemeKind::Light,
            ThemeKind::Light => ThemeKind::HighContrast,
            ThemeKind::HighContrast => ThemeKind::System,
            ThemeKind::System => ThemeKind::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Dark => "Dark",
            ThemeKind::Light => "Light",
            ThemeKind::HighContrast => "High Contrast",
            ThemeKind::System => "System",
        }
    }

    /// Stable serialized string identifier for settings and session persistence.
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeKind::Dark => "dark",
            ThemeKind::Light => "light",
            ThemeKind::HighContrast => "high_contrast",
            ThemeKind::System => "system",
        }
    }

    /// Parse a theme name (case-insensitive) with safe fallback to [`ThemeKind::Dark`].
    pub fn from_str_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "dark" => ThemeKind::Dark,
            "light" => ThemeKind::Light,
            "high_contrast" | "high-contrast" | "highcontrast" | "high contrast" | "hc" => {
                ThemeKind::HighContrast
            }
            "system" | "auto" => ThemeKind::System,
            _ => ThemeKind::Dark,
        }
    }

    /// Resolve [`ThemeKind::System`] to the effective concrete theme (`Dark` or `Light`).
    pub fn resolved(self) -> Self {
        match self {
            ThemeKind::System => {
                if detect_system_dark_mode() {
                    ThemeKind::Dark
                } else {
                    ThemeKind::Light
                }
            }
            other => other,
        }
    }

    /// Returns `true` when this theme renders on a dark background.
    pub fn is_dark(self) -> bool {
        match self {
            ThemeKind::Dark | ThemeKind::HighContrast => true,
            ThemeKind::Light => false,
            ThemeKind::System => detect_system_dark_mode(),
        }
    }
}

/// Parse a `GTK_THEME` string (e.g. `"Adwaita:dark"`, `"Yaru-light"`) into an optional dark-mode hint.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
fn parse_gtk_theme_is_dark(value: &str) -> Option<bool> {
    let lower = value.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("dark") {
        Some(true)
    } else if lower.contains("light") {
        Some(false)
    } else {
        None
    }
}

/// Parse a terminal `COLORFGBG` string (e.g. `"15;0"` or `"0;15"`) into an optional dark-mode hint.
///
/// The final `;`-delimited numeric token represents the background ANSI color index:
/// `0..=6` and `8` indicate a dark background; `7` and `9..=15` indicate a light background.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn parse_colorfgbg_is_dark(value: &str) -> Option<bool> {
    let bg_str = value.trim().rsplit(';').next()?.trim();
    let bg: u8 = bg_str.parse().ok()?;
    match bg {
        0..=6 | 8 => Some(true),
        7 | 9..=15 => Some(false),
        _ => None,
    }
}

/// Parse `reg query` output for Windows `AppsUseLightTheme` (`0x0` = dark, `0x1` = light).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_apps_use_light_theme(output: &str) -> Option<bool> {
    for line in output.lines() {
        if line.contains("AppsUseLightTheme") {
            let token = line.split_whitespace().last()?;
            let val = if let Some(hex) = token
                .strip_prefix("0x")
                .or_else(|| token.strip_prefix("0X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                token.parse::<u32>().ok()?
            };
            return Some(val == 0);
        }
    }
    None
}

/// Detect whether the host OS currently prefers dark appearance.
///
/// - **macOS**: checks `defaults read -g AppleInterfaceStyle` (`"Dark"` => `true`, missing key => `false`).
/// - **Windows**: queries `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize`
///   (`AppsUseLightTheme == 0` => `true`), with `COLORFGBG` env fallback.
/// - **Linux/Unix**: inspects `GTK_THEME` and `COLORFGBG`.
/// - Falls back safely to `true` (dark mode) if no platform hint is available.
pub fn detect_system_dark_mode() -> bool {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleInterfaceStyle"])
            .output()
        {
            if output.status.success() {
                let stdout = String::from_utf8_lossy(&output.stdout);
                return stdout.trim().eq_ignore_ascii_case("dark");
            }
            // On macOS, `AppleInterfaceStyle` does not exist when Light mode is active (exit code 1).
            if output.status.code() == Some(1) {
                return false;
            }
        }
        true
    }

    #[cfg(target_os = "windows")]
    {
        if let Ok(output) = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ])
            .output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(is_dark) = parse_windows_apps_use_light_theme(&stdout) {
                return is_dark;
            }
        }
        if let Ok(colorfgbg) = std::env::var("COLORFGBG")
            && let Some(is_dark) = parse_colorfgbg_is_dark(&colorfgbg)
        {
            return is_dark;
        }
        true
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Ok(gtk_theme) = std::env::var("GTK_THEME")
            && let Some(is_dark) = parse_gtk_theme_is_dark(&gtk_theme)
        {
            return is_dark;
        }
        if let Ok(colorfgbg) = std::env::var("COLORFGBG")
            && let Some(is_dark) = parse_colorfgbg_is_dark(&colorfgbg)
        {
            return is_dark;
        }
        true
    }

    #[cfg(not(any(unix, target_os = "windows")))]
    {
        true
    }
}

/// Platform-appropriate default monospace font family.
pub fn default_mono_font_family() -> &'static str {
    default_mono_font_family_for_os(std::env::consts::OS)
}

/// Platform-appropriate default monospace font family for an explicit `std::env::consts::OS` name.
pub fn default_mono_font_family_for_os(os: &str) -> &'static str {
    match os {
        "windows" => "Consolas",
        "macos" => "Menlo",
        _ => "DejaVu Sans Mono",
    }
}

/// Resolve a configured monospace font family with platform-appropriate fallback.
///
/// Empty/generic values (`""`, `"default"`, `"system"`, `"auto"`, `"monospace"`) and
/// platform-mismatched defaults (such as Windows-only `"Consolas"` on macOS/Linux, or
/// macOS-only `"Menlo"` / `"SF Mono"` on Windows/Linux) resolve to the host OS's native
/// monospace font (`"Consolas"` on Windows, `"Menlo"` on macOS, `"DejaVu Sans Mono"` on Linux).
pub fn font_family_fallback(configured: &str) -> String {
    font_family_fallback_for_os(configured, std::env::consts::OS)
}

/// OS-parameterized implementation of [`font_family_fallback`] for cross-platform testing.
pub fn font_family_fallback_for_os(configured: &str, os: &str) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("system")
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("monospace")
    {
        return default_mono_font_family_for_os(os).to_string();
    }
    if os != "windows" && trimmed.eq_ignore_ascii_case("consolas") {
        return default_mono_font_family_for_os(os).to_string();
    }
    if os != "macos"
        && (trimmed.eq_ignore_ascii_case("menlo") || trimmed.eq_ignore_ascii_case("sf mono"))
    {
        return default_mono_font_family_for_os(os).to_string();
    }
    trimmed.to_string()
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
            ThemeKind::HighContrast => Self::high_contrast(),
            ThemeKind::System => {
                if detect_system_dark_mode() {
                    Self::dark()
                } else {
                    Self::light()
                }
            }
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

    /// WCAG AAA high-contrast dark palette: pure black (`#000000`) canvas, crisp white
    /// (`#ffffff`) text, vivid cyan/yellow/green/magenta syntax & selection highlights,
    /// and high-visibility borders (all foreground tokens >= 7:1 contrast against `#000000`).
    pub fn high_contrast() -> Self {
        Self {
            kind: ThemeKind::HighContrast,
            bg_app: rgb(0x000000),
            bg_surface: rgb(0x000000),
            bg_elevated: rgb(0x0a0a0a),
            bg_tab_bar: rgb(0x000000),
            bg_tab_active: rgb(0x121212),
            bg_tab_inactive: rgb(0x000000),
            bg_tab_hover: rgb(0x1f1f1f),
            bg_toolbar: rgb(0x000000),
            bg_status_bar: rgb(0x000000),
            bg_gutter: rgb(0x000000),
            bg_active_line: rgb(0x141428),
            bg_selection: rgb(0x004c99),
            bg_input: rgb(0x000000),
            bg_badge: rgb(0x1a1a1a),
            hover_bg: rgb(0x262626),
            caret_color: rgb(0xffff00),
            border: rgb(0xffffff),
            border_subtle: rgb(0xb3b3b3),
            border_focus: rgb(0x00ffff),
            text_primary: rgb(0xffffff),
            text_secondary: rgb(0xe6e6e6),
            text_muted: rgb(0xb8b8b8),
            text_inverse: rgb(0x000000),
            text_accent: rgb(0x00ffff),
            accent: rgb(0x00ffff),
            accent_hover: rgb(0x66ffff),
            success: rgb(0x00ff66),
            warning: rgb(0xffff00),
            error: rgb(0xff6666),
            info: rgb(0x00ffff),
            dirty_dot: rgb(0xffff00),
            syn_keyword: rgb(0xff66ff),
            syn_string: rgb(0x00ff66),
            syn_comment: rgb(0xa8a8a8),
            syn_number: rgb(0xffff00),
            syn_type: rgb(0x00ffff),
            syn_operator: rgb(0xffffff),
            syn_punctuation: rgb(0xe0e0e0),
            syn_attribute: rgb(0xff80ff),
            syn_key: rgb(0x66e0ff),
            syn_bool: rgb(0xffff66),
            log_error: rgb(0xff6666),
            log_warn: rgb(0xffff00),
            log_info: rgb(0x00ffff),
            log_debug: rgb(0x00ff66),
            log_trace: rgb(0xb8b8b8),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn relative_luminance(c: Rgba) -> f64 {
        fn linearize(v: f32) -> f64 {
            let v = f64::from(v);
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(c.r) + 0.7152 * linearize(c.g) + 0.0722 * linearize(c.b)
    }

    fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
        let la = relative_luminance(a);
        let lb = relative_luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn theme_kind_roundtrip_and_aliases() {
        for kind in ThemeKind::ALL {
            assert_eq!(ThemeKind::from_str_name(kind.as_str()), kind);
        }
        assert_eq!(ThemeKind::from_str_name("DARK"), ThemeKind::Dark);
        assert_eq!(ThemeKind::from_str_name("Light"), ThemeKind::Light);
        assert_eq!(
            ThemeKind::from_str_name("high-contrast"),
            ThemeKind::HighContrast
        );
        assert_eq!(
            ThemeKind::from_str_name("High Contrast"),
            ThemeKind::HighContrast
        );
        assert_eq!(ThemeKind::from_str_name("hc"), ThemeKind::HighContrast);
        assert_eq!(ThemeKind::from_str_name("auto"), ThemeKind::System);
        assert_eq!(ThemeKind::from_str_name("unknown-value"), ThemeKind::Dark);
    }

    #[test]
    fn theme_kind_toggle_cycles_all_variants() {
        assert_eq!(ThemeKind::Dark.toggle(), ThemeKind::Light);
        assert_eq!(ThemeKind::Light.toggle(), ThemeKind::HighContrast);
        assert_eq!(ThemeKind::HighContrast.toggle(), ThemeKind::System);
        assert_eq!(ThemeKind::System.toggle(), ThemeKind::Dark);
    }

    #[test]
    fn high_contrast_theme_meets_wcag_aaa() {
        let hc = Theme::high_contrast();
        assert_eq!(hc.kind, ThemeKind::HighContrast);
        assert_eq!(hc.bg_app, rgb(0x000000));
        assert_eq!(hc.bg_surface, rgb(0x000000));
        assert_eq!(hc.text_primary, rgb(0xffffff));
        assert_eq!(hc.border, rgb(0xffffff));
        assert_eq!(hc.border_focus, rgb(0x00ffff));

        let fg_tokens = [
            ("text_primary", hc.text_primary),
            ("text_secondary", hc.text_secondary),
            ("text_muted", hc.text_muted),
            ("text_accent", hc.text_accent),
            ("accent", hc.accent),
            ("success", hc.success),
            ("warning", hc.warning),
            ("error", hc.error),
            ("info", hc.info),
            ("caret_color", hc.caret_color),
            ("syn_keyword", hc.syn_keyword),
            ("syn_string", hc.syn_string),
            ("syn_comment", hc.syn_comment),
            ("syn_number", hc.syn_number),
            ("syn_type", hc.syn_type),
            ("syn_operator", hc.syn_operator),
            ("syn_punctuation", hc.syn_punctuation),
            ("syn_attribute", hc.syn_attribute),
            ("syn_key", hc.syn_key),
            ("syn_bool", hc.syn_bool),
            ("log_error", hc.log_error),
            ("log_warn", hc.log_warn),
            ("log_info", hc.log_info),
            ("log_debug", hc.log_debug),
            ("log_trace", hc.log_trace),
        ];

        for (name, color) in fg_tokens {
            let ratio = contrast_ratio(color, hc.bg_surface);
            assert!(
                ratio >= 7.0,
                "HighContrast token `{name}` contrast ratio {ratio:.2} is below WCAG AAA 7.0:1"
            );
        }

        // Primary white text over selection background must also maintain WCAG AAA (>= 7.0:1).
        let sel_ratio = contrast_ratio(hc.text_primary, hc.bg_selection);
        assert!(
            sel_ratio >= 7.0,
            "HighContrast selection text contrast {sel_ratio:.2} < 7.0"
        );
    }

    #[test]
    fn theme_for_kind_dispatches_all_variants() {
        assert_eq!(Theme::for_kind(ThemeKind::Dark).kind, ThemeKind::Dark);
        assert_eq!(Theme::for_kind(ThemeKind::Light).kind, ThemeKind::Light);
        assert_eq!(
            Theme::for_kind(ThemeKind::HighContrast).kind,
            ThemeKind::HighContrast
        );
        let sys = Theme::for_kind(ThemeKind::System);
        assert!(matches!(sys.kind, ThemeKind::Dark | ThemeKind::Light));
    }

    #[test]
    fn system_dark_mode_parsers() {
        assert_eq!(parse_gtk_theme_is_dark("Adwaita:dark"), Some(true));
        assert_eq!(parse_gtk_theme_is_dark("Yaru-Light"), Some(false));
        assert_eq!(parse_gtk_theme_is_dark("Adwaita"), None);
        assert_eq!(parse_gtk_theme_is_dark(""), None);

        assert_eq!(parse_colorfgbg_is_dark("15;0"), Some(true));
        assert_eq!(parse_colorfgbg_is_dark("15;default;0"), Some(true));
        assert_eq!(parse_colorfgbg_is_dark("0;15"), Some(false));
        assert_eq!(parse_colorfgbg_is_dark("0;7"), Some(false));
        assert_eq!(parse_colorfgbg_is_dark("invalid"), None);

        let win_dark =
            "HKEY_CURRENT_USER\\...\\Personalize\n    AppsUseLightTheme    REG_DWORD    0x0\n";
        let win_light =
            "HKEY_CURRENT_USER\\...\\Personalize\n    AppsUseLightTheme    REG_DWORD    0x1\n";
        assert_eq!(parse_windows_apps_use_light_theme(win_dark), Some(true));
        assert_eq!(parse_windows_apps_use_light_theme(win_light), Some(false));
        assert_eq!(parse_windows_apps_use_light_theme("empty"), None);
    }

    #[test]
    fn font_family_fallback_resolves_per_platform() {
        assert_eq!(font_family_fallback_for_os("", "windows"), "Consolas");
        assert_eq!(font_family_fallback_for_os("", "macos"), "Menlo");
        assert_eq!(font_family_fallback_for_os("", "linux"), "DejaVu Sans Mono");
        assert_eq!(font_family_fallback_for_os("monospace", "macos"), "Menlo");
        // Never leak Windows-only Consolas onto macOS or Linux.
        assert_eq!(font_family_fallback_for_os("Consolas", "macos"), "Menlo");
        assert_eq!(
            font_family_fallback_for_os("Consolas", "linux"),
            "DejaVu Sans Mono"
        );
        assert_eq!(
            font_family_fallback_for_os("Consolas", "windows"),
            "Consolas"
        );
        // Never leak macOS-only Menlo/SF Mono onto Windows or Linux.
        assert_eq!(font_family_fallback_for_os("Menlo", "windows"), "Consolas");
        assert_eq!(
            font_family_fallback_for_os("SF Mono", "linux"),
            "DejaVu Sans Mono"
        );
        // Custom cross-platform fonts pass through verbatim (trimmed).
        assert_eq!(
            font_family_fallback_for_os("  JetBrains Mono  ", "linux"),
            "JetBrains Mono"
        );
        assert_eq!(
            font_family_fallback_for_os("Fira Code", "macos"),
            "Fira Code"
        );
        // Host helper returns a non-empty font name.
        assert!(!font_family_fallback("").is_empty());
    }
}
