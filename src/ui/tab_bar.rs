use crate::document::TabState;
use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, MouseButton, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgba,
};

pub struct TabBarProps<'a> {
    pub tabs: &'a [TabState],
    pub active_index: usize,
    pub theme: &'a Theme,
}

pub fn render_tab_bar<FSelect, FClose, FNew, FCtx>(
    props: TabBarProps<'_>,
    on_select: FSelect,
    on_close: FClose,
    on_new: FNew,
    on_context_menu: FCtx,
) -> AnyElement
where
    FSelect: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
    FClose: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
    FNew: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FCtx: Fn(usize, f32, f32, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
{
    let theme = props.theme;

    let mut tab_strip = div()
        .id("tab-strip-scroll")
        .flex()
        .flex_row()
        .items_end()
        .h_full()
        .flex_1()
        .min_w_0()
        .overflow_x_scroll();

    for (idx, tab) in props.tabs.iter().enumerate() {
        let is_active = idx == props.active_index;
        let dot_color = theme.badge_color(&tab.document.kind);
        let title = SharedString::from(tab.document.display_name().to_string());
        let dirty = tab.document.dirty;
        let bg = if is_active {
            theme.bg_tab_active
        } else {
            theme.bg_tab_inactive
        };
        let top_bar_color = if is_active {
            theme.accent
        } else {
            theme.bg_tab_bar
        };
        let text_color = if is_active {
            theme.text_primary
        } else {
            theme.text_muted
        };

        let on_select_tab = on_select.clone();
        let on_close_tab = on_close.clone();
        let on_middle_close = on_close.clone();
        let on_ctx_tab = on_context_menu.clone();

        let tab_el = div()
            .id(SharedString::from(format!("tab-{}", tab.id)))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h(px(35.0))
            .max_w(px(210.0))
            .min_w(px(104.0))
            .bg(bg)
            .border_r_1()
            .border_color(theme.border_subtle)
            .cursor_pointer()
            .hover(|s| {
                if is_active {
                    s
                } else {
                    s.bg(theme.bg_tab_hover).text_color(theme.text_secondary)
                }
            })
            .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                on_select_tab(idx, window, cx);
            })
            .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
                cx.stop_propagation();
                on_middle_close(idx, window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |ev, window, cx| {
                cx.stop_propagation();
                on_ctx_tab(
                    idx,
                    f32::from(ev.position.x),
                    f32::from(ev.position.y),
                    window,
                    cx,
                );
            })
            .child(div().w_full().h(px(2.0)).bg(top_bar_color))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_1()
                    .w_full()
                    .gap(px(8.0))
                    .px(px(12.0))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .text_color(text_color)
                            .child(title),
                    )
                    .when(dirty, |el| {
                        el.child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .flex_shrink_0()
                                .bg(theme.dirty_dot),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{}", tab.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(18.0))
                            .h(px(18.0))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(if is_active {
                                theme.text_secondary
                            } else {
                                theme.text_muted
                            })
                            .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                            .on_mouse_down(MouseButton::Left, move |_ev, window, cx| {
                                cx.stop_propagation();
                                on_close_tab(idx, window, cx);
                            })
                            .child("×"),
                    ),
            );

        tab_strip = tab_strip.child(tab_el);
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(35.0))
        .w_full()
        .bg(theme.bg_tab_bar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .pr(px(6.0))
        .child(tab_strip)
        .child(
            div()
                .id("new-tab-btn")
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .w(px(26.0))
                .h(px(24.0))
                .ml(px(4.0))
                .rounded(px(4.0))
                .text_sm()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                .on_click(on_new)
                .child("+"),
        )
        .into_any_element()
}

/// Modal confirmation dialog shown when attempting to close a dirty tab.
pub fn render_close_confirm_modal<FSave, FDiscard, FCancel>(
    doc_title: &str,
    theme: &Theme,
    on_save: FSave,
    on_discard: FDiscard,
    on_cancel: FCancel,
) -> AnyElement
where
    FSave: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FDiscard: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FCancel: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_cancel = std::rc::Rc::new(on_cancel);
    let on_cancel_backdrop = on_cancel.clone();
    let on_cancel_btn = on_cancel;

    let title = SharedString::from(format!("Save changes to \"{doc_title}\"?"));

    div()
        .id("close-confirm-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000066))
        .on_click(move |ev, window, cx| on_cancel_backdrop(ev, window, cx))
        .child(
            div()
                .id("close-confirm-panel")
                .flex()
                .flex_col()
                .w(px(400.0))
                .gap(px(14.0))
                .p(px(18.0))
                .rounded(px(8.0))
                .bg(theme.bg_elevated)
                .border_1()
                .border_color(theme.border)
                .on_click(|_ev, _w, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_muted)
                                .child("Your changes will be lost if you don't save them."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("close-confirm-cancel")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(theme.bg_surface)
                                .border_1()
                                .border_color(theme.border)
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                                .on_click(move |ev, window, cx| on_cancel_btn(ev, window, cx))
                                .child("Cancel"),
                        )
                        .child(
                            div()
                                .id("close-confirm-discard")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(theme.bg_surface)
                                .border_1()
                                .border_color(theme.error)
                                .text_xs()
                                .text_color(theme.error)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_tab_hover))
                                .on_click(on_discard)
                                .child("Don't Save"),
                        )
                        .child(
                            div()
                                .id("close-confirm-save")
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(4.0))
                                .bg(theme.accent)
                                .text_xs()
                                .text_color(theme.text_inverse)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.accent_hover))
                                .on_click(on_save)
                                .child("Save"),
                        ),
                ),
        )
        .into_any_element()
}
