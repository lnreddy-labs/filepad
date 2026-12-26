use crate::session::AppSettings;
use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
    rgba,
};

pub type SettingsAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type SettingsTabSizeAction = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;

pub struct SettingsModalCallbacks {
    pub on_font_dec: SettingsAction,
    pub on_font_inc: SettingsAction,
    pub on_tab_size: SettingsTabSizeAction,
    pub on_toggle_use_spaces: SettingsAction,
    pub on_toggle_word_wrap: SettingsAction,
    pub on_toggle_follow_logs: SettingsAction,
    pub on_close: SettingsAction,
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

fn setting_row(label: &'static str, theme: &Theme, control: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .py(px(8.0))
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

pub fn render_settings_modal(
    settings: &AppSettings,
    theme: &Theme,
    cb: SettingsModalCallbacks,
) -> AnyElement {
    let on_close = std::rc::Rc::new(cb.on_close);
    let on_close_backdrop = on_close.clone();
    let on_close_header = on_close.clone();
    let on_close_footer = on_close;

    let on_font_dec = cb.on_font_dec;
    let on_font_inc = cb.on_font_inc;
    let on_tab_size = std::rc::Rc::new(cb.on_tab_size);

    let font_control = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .id("settings-font-dec")
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| on_font_dec(ev, window, cx))
                .child("−"),
        )
        .child(
            div()
                .min_w(px(52.0))
                .text_center()
                .text_xs()
                .text_color(theme.text_primary)
                .child(SharedString::from(format!("{:.1} px", settings.font_size))),
        )
        .child(
            div()
                .id("settings-font-inc")
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_xs()
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |ev, window, cx| on_font_inc(ev, window, cx))
                .child("+"),
        )
        .into_any_element();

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

    let diff_tool_label = settings
        .external_diff_tool
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Not configured (set in settings.json)");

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
                .w(px(440.0))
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
                        .flex()
                        .flex_col()
                        .px(px(16.0))
                        .py(px(6.0))
                        .child(setting_row("Font Size", theme, font_control))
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
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .py(px(10.0))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.text_secondary)
                                        .child("External Diff Tool"),
                                )
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(4.0))
                                        .bg(theme.bg_input)
                                        .border_1()
                                        .border_color(theme.border_subtle)
                                        .text_xs()
                                        .text_color(if settings.external_diff_tool.is_some() {
                                            theme.text_primary
                                        } else {
                                            theme.text_muted
                                        })
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(SharedString::from(diff_tool_label.to_string())),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .px(px(16.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(theme.border_subtle)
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
