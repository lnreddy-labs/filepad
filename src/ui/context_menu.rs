use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, MouseButton, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgba,
};

pub struct ContextMenuItem {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub enabled: bool,
}

pub fn render_context_menu<FSelect, FClose>(
    x: f32,
    y: f32,
    items: &[ContextMenuItem],
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(&'static str, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_select = std::rc::Rc::new(on_select);

    let mut menu = div()
        .id("context-menu-panel")
        .absolute()
        .left(px(x.max(4.0)))
        .top(px(y.max(4.0)))
        .min_w(px(210.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(theme.bg_elevated)
        .border_1()
        .border_color(theme.border)
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_ev, _w, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_ev, _w, cx| cx.stop_propagation());

    for (idx, item) in items.iter().enumerate() {
        let item_id = item.id;
        let enabled = item.enabled;
        let handler = on_select.clone();

        let row = div()
            .id(SharedString::from(format!("ctx-item-{idx}-{item_id}")))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(18.0))
            .w_full()
            .px(px(12.0))
            .py(px(5.0))
            .text_xs()
            .text_color(if enabled {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .when(!enabled, |el| el.opacity(0.5))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(theme.accent).text_color(theme.text_inverse))
                    .on_click(move |_ev, window, cx| {
                        cx.stop_propagation();
                        handler(item_id, window, cx);
                    })
            })
            .child(div().whitespace_nowrap().child(SharedString::from(item.label)))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(item.shortcut)),
            );

        menu = menu.child(row);
    }

    div()
        .id("context-menu-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .bg(rgba(0x00000000))
        .on_click(move |ev, window, cx| on_close(ev, window, cx))
        .child(menu)
        .into_any_element()
}
