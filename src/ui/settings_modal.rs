use crate::session::AppSettings;
use crate::theme::{Theme, ThemeKind, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
    rgba,
};
use std::rc::Rc;

pub type SettingsAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type SettingsTabSizeAction = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;
pub type SettingsThemeAction = Box<dyn Fn(ThemeKind, &mut gpui::Window, &mut gpui::App)>;
pub type SettingsStringAction = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;

pub struct SettingsModalCallbacks {
    pub on_font_dec: SettingsAction,
    pub on_font_inc: SettingsAction,
    pub on_tab_size: SettingsTabSizeAction,
    pub on_toggle_use_spaces: SettingsAction,
    pub on_toggle_word_wrap: SettingsAction,
    pub on_toggle_follow_logs: SettingsAction,
    pub on_edit_diff_tool: SettingsAction,
    pub on_clear_diff_tool: SettingsAction,
    pub on_close: SettingsAction,
}

/// Interactive editing state for text inputs inside the Settings modal.
#[derive(Debug, Clone, Default)]
pub struct SettingsModalState<'a> {
    pub editing_diff_tool: bool,
    pub diff_tool_draft: &'a str,
    pub diff_tool_cursor: usize,
    pub editing_font_family: bool,
    pub font_family_draft: &'a str,
    pub font_family_cursor: usize,
}

/// Extended callbacks for all Phase 0–3 `AppSettings` controls.
#[derive(Default)]
pub struct SettingsModalExtraCallbacks {
    pub on_edit_font_family: Option<SettingsAction>,
    pub on_clear_font_family: Option<SettingsAction>,
    pub on_line_height_dec: Option<SettingsAction>,
    pub on_line_height_inc: Option<SettingsAction>,
    pub on_select_theme: Option<SettingsThemeAction>,
    pub on_toggle_show_whitespace: Option<SettingsAction>,
    pub on_toggle_show_indent_guides: Option<SettingsAction>,
    pub on_select_default_eol: Option<SettingsStringAction>,
    pub on_select_default_encoding: Option<SettingsStringAction>,
    pub on_toggle_trim_trailing_ws: Option<SettingsAction>,
    pub on_toggle_ensure_final_newline: Option<SettingsAction>,
    pub on_toggle_auto_reload_clean: Option<SettingsAction>,
    pub on_streaming_threshold_dec: Option<SettingsAction>,
    pub on_streaming_threshold_inc: Option<SettingsAction>,
    pub on_select_keybinding_preset: Option<SettingsStringAction>,
    pub on_toggle_check_updates: Option<SettingsAction>,
    pub on_open_settings_json: Option<SettingsAction>,
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    (chars[..idx].iter().collect(), chars[idx..].iter().collect())
}

fn render_cursor_text(text: &str, cursor: usize, placeholder: &str, theme: &Theme) -> AnyElement {
    let caret = || {
        div()
            .w(px(1.5))
            .h(px(13.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };

    let mut inner = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap();

    if text.is_empty() {
        inner = inner.child(caret()).child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(placeholder.to_string())),
        );
    } else {
        let (before, after) = split_at_char(text, cursor);
        if !before.is_empty() {
            inner = inner.child(
                div()
                    .text_xs()
                    .text_color(theme.text_primary)
                    .child(SharedString::from(before)),
            );
        }
        inner = inner.child(caret());
        if !after.is_empty() {
            inner = inner.child(
                div()
                    .text_xs()
                    .text_color(theme.text_primary)
                    .child(SharedString::from(after)),
            );
        }
    }
    inner.into_any_element()
}

fn render_toggle_pill(
    id: &'static str,
    active: bool,
    on_label: &'static str,
    off_label: &'static str,
    theme: &Theme,
    handler: SettingsAction,
) -> AnyElement {
    div()
        .id(id)
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .text_xs()
        .border_1()
        .border_color(if active {
            theme.accent
        } else {
            theme.border_subtle
        })
        .bg(if active { theme.accent } else { theme.bg_input })
        .text_color(if active {
            theme.text_inverse
        } else {
            theme.text_secondary
        })
        .cursor_pointer()
        .on_click(move |ev, window, cx| handler(ev, window, cx))
        .child(if active { on_label } else { off_label })
        .into_any_element()
}

fn render_optional_toggle_pill(
    id: &'static str,
    active: bool,
    on_label: &'static str,
    off_label: &'static str,
    theme: &Theme,
    handler: Option<SettingsAction>,
) -> AnyElement {
    let base = div()
        .id(id)
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .text_xs()
        .border_1()
        .border_color(if active {
            theme.accent
        } else {
            theme.border_subtle
        })
        .bg(if active { theme.accent } else { theme.bg_input })
        .text_color(if active {
            theme.text_inverse
        } else {
            theme.text_secondary
        });
    if let Some(cb) = handler {
        base.cursor_pointer()
            .on_click(move |ev, window, cx| cb(ev, window, cx))
            .child(if active { on_label } else { off_label })
            .into_any_element()
    } else {
        base.opacity(0.65)
            .child(if active { on_label } else { off_label })
            .into_any_element()
    }
}

fn render_stepper(
    dec_id: &'static str,
    inc_id: &'static str,
    value_label: String,
    theme: &Theme,
    on_dec: Option<SettingsAction>,
    on_inc: Option<SettingsAction>,
) -> AnyElement {
    let dec_btn = {
        let base = div()
            .id(dec_id)
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(theme.bg_input)
            .border_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .text_color(theme.text_primary);
        if let Some(cb) = on_dec {
            base.cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child("−")
        } else {
            base.opacity(0.6).child("−")
        }
    };
    let inc_btn = {
        let base = div()
            .id(inc_id)
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(theme.bg_input)
            .border_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .text_color(theme.text_primary);
        if let Some(cb) = on_inc {
            base.cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child("+")
        } else {
            base.opacity(0.6).child("+")
        }
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(dec_btn)
        .child(
            div()
                .min_w(px(56.0))
                .text_center()
                .text_xs()
                .text_color(theme.text_primary)
                .child(SharedString::from(value_label)),
        )
        .child(inc_btn)
        .into_any_element()
}

fn section_header(title: &'static str, theme: &Theme) -> AnyElement {
    div()
        .pt(px(12.0))
        .pb(px(4.0))
        .text_xs()
        .text_color(theme.text_accent)
        .child(title)
        .into_any_element()
}

fn setting_row(label: &'static str, theme: &Theme, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .py(px(7.0))
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_secondary)
                .child(label),
        )
        .child(control)
        .into_any_element()
}

/// Backwards-compatible Settings modal entry point.
pub fn render_settings_modal(
    settings: &AppSettings,
    editing_diff_tool: bool,
    diff_tool_draft: &str,
    theme: &Theme,
    cb: SettingsModalCallbacks,
) -> AnyElement {
    let state = SettingsModalState {
        editing_diff_tool,
        diff_tool_draft,
        diff_tool_cursor: diff_tool_draft.chars().count(),
        ..SettingsModalState::default()
    };
    render_settings_modal_ex(
        settings,
        state,
        theme,
        cb,
        SettingsModalExtraCallbacks::default(),
    )
}

/// Full scrollable Settings modal exposing all Phase 0–3 `AppSettings` fields,
/// accurate text-input cursor rendering, and an "Open `settings.json`" button.
pub fn render_settings_modal_ex(
    settings: &AppSettings,
    state: SettingsModalState<'_>,
    theme: &Theme,
    cb: SettingsModalCallbacks,
    extra_cb: SettingsModalExtraCallbacks,
) -> AnyElement {
    let on_close = Rc::new(cb.on_close);
    let on_close_backdrop = on_close.clone();
    let on_close_header = on_close.clone();
    let on_close_footer = on_close;

    let on_edit_diff_tool = cb.on_edit_diff_tool;
    let on_clear_diff_tool = cb.on_clear_diff_tool;
    let on_tab_size = Rc::new(cb.on_tab_size);

    // Theme segmented selector (Dark / Light / High Contrast / System)
    let active_theme_kind = ThemeKind::from_str_name(&settings.theme);
    let on_select_theme = extra_cb.on_select_theme.map(Rc::new);
    let mut theme_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);
    for kind in ThemeKind::ALL {
        let active = active_theme_kind == kind;
        let handler = on_select_theme.clone();
        let pill = div()
            .id(SharedString::from(format!(
                "settings-theme-{}",
                kind.as_str()
            )))
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .text_xs()
            .whitespace_nowrap()
            .bg(if active { theme.accent } else { theme.bg_input })
            .text_color(if active {
                theme.text_inverse
            } else {
                theme.text_muted
            });
        let pill = if let Some(cb) = handler {
            pill.cursor_pointer()
                .hover(|s| {
                    if active {
                        s
                    } else {
                        s.text_color(theme.text_primary)
                    }
                })
                .on_click(move |_ev, window, cx| cb(kind, window, cx))
        } else {
            pill.opacity(0.75)
        };
        theme_pills = theme_pills.child(pill.child(kind.label()));
    }

    // Font family input
    let resolved_default_font = font_family_fallback("");
    let configured_font = settings
        .font_family
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let has_font_or_draft = configured_font.is_some() || !state.font_family_draft.trim().is_empty();
    let font_placeholder = format!("Default ({resolved_default_font})");
    let font_family_inner = if state.editing_font_family {
        render_cursor_text(
            state.font_family_draft,
            state.font_family_cursor,
            &font_placeholder,
            theme,
        )
    } else {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs()
            .text_color(if configured_font.is_some() {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child(SharedString::from(
                configured_font
                    .map(font_family_fallback)
                    .unwrap_or_else(|| font_placeholder.clone()),
            ))
            .into_any_element()
    };

    let on_edit_font = extra_cb.on_edit_font_family;
    let on_clear_font = extra_cb.on_clear_font_family;
    let font_family_control = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .w(px(230.0))
        .child({
            let box_el = div()
                .id("settings-font-family-input")
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .min_w_0()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(if state.editing_font_family {
                    theme.border_focus
                } else {
                    theme.border_subtle
                });
            if let Some(cb) = on_edit_font {
                box_el
                    .cursor_pointer()
                    .hover(|s| s.border_color(theme.border_focus))
                    .on_click(move |ev, window, cx| cb(ev, window, cx))
                    .child(font_family_inner)
            } else {
                box_el.child(font_family_inner)
            }
        })
        .when(has_font_or_draft && on_clear_font.is_some(), |el| {
            let cb = on_clear_font.unwrap();
            el.child(
                div()
                    .id("settings-font-family-clear")
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme.bg_input)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .text_xs()
                    .text_color(theme.text_muted)
                    .cursor_pointer()
                    .hover(|s| {
                        s.border_color(theme.border_focus)
                            .text_color(theme.text_primary)
                    })
                    .on_click(move |ev, window, cx| cb(ev, window, cx))
                    .child("Reset"),
            )
        })
        .into_any_element();

    let font_size_control = render_stepper(
        "settings-font-dec",
        "settings-font-inc",
        format!("{:.1} px", settings.font_size),
        theme,
        Some(cb.on_font_dec),
        Some(cb.on_font_inc),
    );

    let line_height_control = render_stepper(
        "settings-lh-dec",
        "settings-lh-inc",
        format!("{:.2}×", settings.line_height),
        theme,
        extra_cb.on_line_height_dec,
        extra_cb.on_line_height_inc,
    );

    // Tab size segmented pills
    let mut tab_size_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);
    for size in [2usize, 4usize, 8usize] {
        let active = settings.tab_size == size;
        let handler = on_tab_size.clone();
        tab_size_pills = tab_size_pills.child(
            div()
                .id(SharedString::from(format!("settings-tab-{size}")))
                .px(px(9.0))
                .py(px(2.0))
                .rounded(px(3.0))
                .text_xs()
                .bg(if active {
                    theme.bg_elevated
                } else {
                    theme.bg_input
                })
                .text_color(if active {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |_ev, window, cx| handler(size, window, cx))
                .child(SharedString::from(size.to_string())),
        );
    }

    // Default EOL selector
    let on_select_eol = extra_cb.on_select_default_eol.map(Rc::new);
    let mut eol_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);
    for (val, label) in [("lf", "LF"), ("crlf", "CRLF"), ("cr", "CR")] {
        let active = settings.default_eol.eq_ignore_ascii_case(val);
        let handler = on_select_eol.clone();
        let pill = div()
            .id(SharedString::from(format!("settings-eol-{val}")))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .text_xs()
            .bg(if active {
                theme.bg_elevated
            } else {
                theme.bg_input
            })
            .text_color(if active {
                theme.text_primary
            } else {
                theme.text_muted
            });
        let pill = if let Some(cb) = handler {
            let v = val.to_string();
            pill.cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |_ev, window, cx| cb(v.clone(), window, cx))
        } else {
            pill.opacity(0.75)
        };
        eol_pills = eol_pills.child(pill.child(label));
    }

    // Default Encoding selector
    let on_select_enc = extra_cb.on_select_default_encoding.map(Rc::new);
    let mut enc_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);
    for (val, label) in [
        ("utf-8", "UTF-8"),
        ("utf-8-bom", "BOM"),
        ("utf-16le", "UTF-16LE"),
        ("windows-1252", "1252"),
    ] {
        let active = settings.default_encoding.eq_ignore_ascii_case(val);
        let handler = on_select_enc.clone();
        let pill = div()
            .id(SharedString::from(format!("settings-enc-{val}")))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .text_xs()
            .whitespace_nowrap()
            .bg(if active {
                theme.bg_elevated
            } else {
                theme.bg_input
            })
            .text_color(if active {
                theme.text_primary
            } else {
                theme.text_muted
            });
        let pill = if let Some(cb) = handler {
            let v = val.to_string();
            pill.cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |_ev, window, cx| cb(v.clone(), window, cx))
        } else {
            pill.opacity(0.75)
        };
        enc_pills = enc_pills.child(pill.child(label));
    }

    // Streaming threshold stepper
    let streaming_control = render_stepper(
        "settings-stream-dec",
        "settings-stream-inc",
        format!("{} MB", settings.streaming_threshold_mb.max(1)),
        theme,
        extra_cb.on_streaming_threshold_dec,
        extra_cb.on_streaming_threshold_inc,
    );

    // Keybinding preset selector
    let on_select_kb = extra_cb.on_select_keybinding_preset.map(Rc::new);
    let mut kb_pills = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(5.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(theme.border_subtle);
    for (val, label) in [
        ("default", "Default"),
        ("vscode", "VS Code"),
        ("notepadpp", "Notepad++"),
        ("sublime", "Sublime"),
    ] {
        let active = settings.keybinding_preset.eq_ignore_ascii_case(val);
        let handler = on_select_kb.clone();
        let pill = div()
            .id(SharedString::from(format!("settings-kb-{val}")))
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .text_xs()
            .whitespace_nowrap()
            .bg(if active {
                theme.bg_elevated
            } else {
                theme.bg_input
            })
            .text_color(if active {
                theme.text_primary
            } else {
                theme.text_muted
            });
        let pill = if let Some(cb) = handler {
            let v = val.to_string();
            pill.cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |_ev, window, cx| cb(v.clone(), window, cx))
        } else {
            pill.opacity(0.75)
        };
        kb_pills = kb_pills.child(pill.child(label));
    }

    // External diff tool text input with accurate cursor position
    let configured_tool = settings
        .external_diff_tool
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    let has_tool_or_draft = configured_tool.is_some() || !state.diff_tool_draft.trim().is_empty();

    let diff_tool_box = if state.editing_diff_tool {
        render_cursor_text(
            state.diff_tool_draft,
            state.diff_tool_cursor,
            "e.g. meld, code --diff, bcomp",
            theme,
        )
    } else {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs()
            .text_color(if configured_tool.is_some() {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child(SharedString::from(
                configured_tool
                    .unwrap_or("Click to set (e.g. meld, code --diff)")
                    .to_string(),
            ))
            .into_any_element()
    };

    let on_open_json = extra_cb.on_open_settings_json;

    div()
        .id("settings-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000066))
        .on_click(move |ev, window, cx| on_close_backdrop(ev, window, cx))
        .child(
            div()
                .id("settings-panel")
                .flex()
                .flex_col()
                .w(px(520.0))
                .max_h(px(600.0))
                .rounded(px(8.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .on_click(|_ev, _w, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .flex_shrink_0()
                        .px(px(16.0))
                        .py(px(12.0))
                        .bg(theme.bg_input)
                        .border_b_1()
                        .border_color(theme.border_subtle)
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.text_primary)
                                .child("Settings"),
                        )
                        .child(
                            div()
                                .id("settings-close-x")
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .text_xs()
                                .text_color(theme.text_muted)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                                .on_click(move |ev, window, cx| on_close_header(ev, window, cx))
                                .child("×"),
                        ),
                )
                .child(
                    div()
                        .id("settings-scroll-body")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(16.0))
                        .pb(px(12.0))
                        .child(section_header("Appearance", theme))
                        .child(setting_row("Theme", theme, theme_pills.into_any_element()))
                        .child(setting_row("Font Family", theme, font_family_control))
                        .child(setting_row("Font Size", theme, font_size_control))
                        .child(setting_row("Line Height", theme, line_height_control))
                        .child(section_header("Editor", theme))
                        .child(setting_row(
                            "Tab Size",
                            theme,
                            tab_size_pills.into_any_element(),
                        ))
                        .child(setting_row(
                            "Indentation",
                            theme,
                            render_toggle_pill(
                                "settings-use-spaces",
                                settings.use_spaces,
                                "Spaces",
                                "Tabs",
                                theme,
                                cb.on_toggle_use_spaces,
                            ),
                        ))
                        .child(setting_row(
                            "Word Wrap (default)",
                            theme,
                            render_toggle_pill(
                                "settings-word-wrap",
                                settings.word_wrap,
                                "On",
                                "Off",
                                theme,
                                cb.on_toggle_word_wrap,
                            ),
                        ))
                        .child(setting_row(
                            "Show Whitespace",
                            theme,
                            render_optional_toggle_pill(
                                "settings-show-ws",
                                settings.show_whitespace,
                                "On",
                                "Off",
                                theme,
                                extra_cb.on_toggle_show_whitespace,
                            ),
                        ))
                        .child(setting_row(
                            "Show Indent Guides",
                            theme,
                            render_optional_toggle_pill(
                                "settings-indent-guides",
                                settings.show_indent_guides,
                                "On",
                                "Off",
                                theme,
                                extra_cb.on_toggle_show_indent_guides,
                            ),
                        ))
                        .child(setting_row(
                            "Keybinding Preset",
                            theme,
                            kb_pills.into_any_element(),
                        ))
                        .child(section_header("Files & Saving", theme))
                        .child(setting_row(
                            "Default Line Ending",
                            theme,
                            eol_pills.into_any_element(),
                        ))
                        .child(setting_row(
                            "Default Encoding",
                            theme,
                            enc_pills.into_any_element(),
                        ))
                        .child(setting_row(
                            "Trim Trailing Whitespace on Save",
                            theme,
                            render_optional_toggle_pill(
                                "settings-trim-ws-save",
                                settings.trim_trailing_whitespace_on_save,
                                "On",
                                "Off",
                                theme,
                                extra_cb.on_toggle_trim_trailing_ws,
                            ),
                        ))
                        .child(setting_row(
                            "Ensure Final Newline on Save",
                            theme,
                            render_optional_toggle_pill(
                                "settings-final-newline",
                                settings.ensure_final_newline,
                                "On",
                                "Off",
                                theme,
                                extra_cb.on_toggle_ensure_final_newline,
                            ),
                        ))
                        .child(setting_row(
                            "Auto-Reload Clean Files",
                            theme,
                            render_optional_toggle_pill(
                                "settings-auto-reload",
                                settings.auto_reload_clean_files,
                                "On",
                                "Off",
                                theme,
                                extra_cb.on_toggle_auto_reload_clean,
                            ),
                        ))
                        .child(setting_row(
                            "Follow Logs (default)",
                            theme,
                            render_toggle_pill(
                                "settings-follow-logs",
                                settings.follow_logs_default,
                                "On",
                                "Off",
                                theme,
                                cb.on_toggle_follow_logs,
                            ),
                        ))
                        .child(section_header("Large Files, Tools & Updates", theme))
                        .child(setting_row("Streaming Threshold", theme, streaming_control))
                        .child(setting_row(
                            "Check for Updates (opt-in)",
                            theme,
                            render_optional_toggle_pill(
                                "settings-check-updates",
                                settings.check_updates_opt_in,
                                "Enabled",
                                "Off (Offline)",
                                theme,
                                extra_cb.on_toggle_check_updates,
                            ),
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .py(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.text_secondary)
                                                .child("External Diff Tool"),
                                        )
                                        .when(state.editing_diff_tool, |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.text_muted)
                                                    .child("Enter to save · Esc to cancel"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .id("settings-diff-tool-input")
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(26.0))
                                                .px(px(8.0))
                                                .rounded(px(4.0))
                                                .bg(theme.bg_input)
                                                .border_1()
                                                .border_color(if state.editing_diff_tool {
                                                    theme.border_focus
                                                } else {
                                                    theme.border_subtle
                                                })
                                                .cursor_pointer()
                                                .hover(|s| s.border_color(theme.border_focus))
                                                .on_click(move |ev, window, cx| {
                                                    on_edit_diff_tool(ev, window, cx)
                                                })
                                                .child(diff_tool_box),
                                        )
                                        .when(has_tool_or_draft, |el| {
                                            el.child(
                                                div()
                                                    .id("settings-diff-tool-clear")
                                                    .px(px(8.0))
                                                    .py(px(4.0))
                                                    .rounded(px(4.0))
                                                    .bg(theme.bg_input)
                                                    .border_1()
                                                    .border_color(theme.border_subtle)
                                                    .text_xs()
                                                    .text_color(theme.text_muted)
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.border_color(theme.border_focus)
                                                            .text_color(theme.text_primary)
                                                    })
                                                    .on_click(move |ev, window, cx| {
                                                        on_clear_diff_tool(ev, window, cx)
                                                    })
                                                    .child("Clear"),
                                            )
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .flex_shrink_0()
                        .px(px(16.0))
                        .py(px(10.0))
                        .bg(theme.bg_input)
                        .border_t_1()
                        .border_color(theme.border_subtle)
                        .child({
                            let btn = div()
                                .id("settings-open-json")
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(theme.bg_surface)
                                .border_1()
                                .border_color(theme.border_subtle)
                                .text_xs()
                                .text_color(theme.text_secondary);
                            if let Some(cb) = on_open_json {
                                btn.cursor_pointer()
                                    .hover(|s| {
                                        s.border_color(theme.border_focus)
                                            .text_color(theme.text_primary)
                                    })
                                    .on_click(move |ev, window, cx| cb(ev, window, cx))
                                    .child("Open settings.json")
                            } else {
                                btn.opacity(0.7).child("Open settings.json")
                            }
                        })
                        .child(
                            div()
                                .id("settings-done")
                                .px(px(14.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(theme.accent)
                                .text_xs()
                                .text_color(theme.text_inverse)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.accent_hover))
                                .on_click(move |ev, window, cx| on_close_footer(ev, window, cx))
                                .child("Close"),
                        ),
                ),
        )
        .into_any_element()
}
