use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, MouseButton, ParentElement, SharedString, Styled, Window,
    div, prelude::*, px, rgba,
};
use std::rc::Rc;

const MENU_MIN_WIDTH: f32 = 220.0;
const MENU_ITEM_HEIGHT: f32 = 26.0;
const MENU_VERTICAL_PAD: f32 = 10.0;
const VIEWPORT_MARGIN: f32 = 6.0;

pub struct ContextMenuItem {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
    pub enabled: bool,
}

fn format_platform_shortcut(shortcut: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        shortcut.replace("Ctrl+", "Cmd+")
    }
    #[cfg(not(target_os = "macos"))]
    {
        shortcut.to_string()
    }
}

/// Estimate the rendered width and height of a context menu from its items.
pub fn estimate_context_menu_size(items: &[ContextMenuItem]) -> (f32, f32) {
    let max_chars = items
        .iter()
        .map(|it| it.label.chars().count() + it.shortcut.chars().count())
        .max()
        .unwrap_or(16);
    let est_width = ((max_chars as f32) * 7.2 + 52.0).max(MENU_MIN_WIDTH);
    let est_height = (items.len().max(1) as f32) * MENU_ITEM_HEIGHT + MENU_VERTICAL_PAD;
    (est_width, est_height)
}

/// Clamp popup `(x, y)` against viewport `(window_width, window_height)` so context menus
/// never render clipped off the right or bottom edge.
pub fn clamp_context_menu_pos(
    x: f32,
    y: f32,
    menu_width: f32,
    menu_height: f32,
    window_width: f32,
    window_height: f32,
) -> (f32, f32) {
    let max_x = (window_width - menu_width - VIEWPORT_MARGIN).max(VIEWPORT_MARGIN);
    let max_y = (window_height - menu_height - VIEWPORT_MARGIN).max(VIEWPORT_MARGIN);
    let clamped_x = x.clamp(VIEWPORT_MARGIN, max_x);
    let clamped_y = y.clamp(VIEWPORT_MARGIN, max_y);
    (clamped_x, clamped_y)
}

/// Backwards-compatible context menu entry point used by `workspace.rs`.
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
    render_context_menu_clamped(
        x,
        y,
        f32::INFINITY,
        f32::INFINITY,
        items,
        theme,
        on_select,
        on_close,
    )
}

/// Render a context menu automatically clamped to `window.viewport_size()`.
pub fn render_context_menu_in_window<FSelect, FClose>(
    x: f32,
    y: f32,
    window: &Window,
    items: &[ContextMenuItem],
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(&'static str, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let vp = window.viewport_size();
    render_context_menu_clamped(
        x,
        y,
        f32::from(vp.width),
        f32::from(vp.height),
        items,
        theme,
        on_select,
        on_close,
    )
}

/// Render a context menu clamped against explicit viewport `(window_width, window_height)`.
#[allow(clippy::too_many_arguments)]
pub fn render_context_menu_clamped<FSelect, FClose>(
    x: f32,
    y: f32,
    window_width: f32,
    window_height: f32,
    items: &[ContextMenuItem],
    theme: &Theme,
    on_select: FSelect,
    on_close: FClose,
) -> AnyElement
where
    FSelect: Fn(&'static str, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_select = Rc::new(on_select);
    let (est_w, est_h) = estimate_context_menu_size(items);
    let (clamped_x, clamped_y) = if window_width.is_finite() && window_height.is_finite() {
        clamp_context_menu_pos(x, y, est_w, est_h, window_width, window_height)
    } else {
        (x.max(VIEWPORT_MARGIN), y.max(VIEWPORT_MARGIN))
    };

    let mut menu = div()
        .id("context-menu-panel")
        .absolute()
        .left(px(clamped_x))
        .top(px(clamped_y))
        .min_w(px(MENU_MIN_WIDTH))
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
        let shortcut_label = format_platform_shortcut(item.shortcut);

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
            .child(
                div()
                    .whitespace_nowrap()
                    .child(SharedString::from(item.label)),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(shortcut_label)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_popup_inside_viewport_edges() {
        // Near bottom-right corner of 1280x800 viewport
        let (x, y) = clamp_context_menu_pos(1250.0, 770.0, 220.0, 260.0, 1280.0, 800.0);
        assert!(x + 220.0 <= 1280.0 - VIEWPORT_MARGIN + 0.01);
        assert!(y + 260.0 <= 800.0 - VIEWPORT_MARGIN + 0.01);

        // Negative / tiny coordinates clamp to margin
        let (x2, y2) = clamp_context_menu_pos(-20.0, 0.0, 220.0, 260.0, 1280.0, 800.0);
        assert_eq!((x2, y2), (VIEWPORT_MARGIN, VIEWPORT_MARGIN));
    }
}
