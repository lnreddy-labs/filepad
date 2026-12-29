use crate::document::TabState;
use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, MouseButton, ParentElement, SharedString, Styled, div,
    prelude::*, px, rgba,
};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

pub type TabIndexAction = Box<dyn Fn(usize, &mut gpui::Window, &mut gpui::App)>;

pub struct TabBarProps<'a> {
    pub tabs: &'a [TabState],
    pub active_index: usize,
    pub theme: &'a Theme,
}

/// Optional Phase 0–3 callbacks for tab reordering and pin toggling.
#[derive(Default)]
pub struct TabBarExtraCallbacks {
    pub on_move_left: Option<TabIndexAction>,
    pub on_move_right: Option<TabIndexAction>,
    pub on_toggle_pin: Option<TabIndexAction>,
}

/// Compute tab display labels using `doc.display_title()` (supporting scratchpad auto-titles)
/// and disambiguating duplicate filenames with their parent folder names (e.g. `src/mod.rs` vs `ui/mod.rs`).
pub fn compute_tab_display_labels(tabs: &[TabState]) -> Vec<String> {
    // Count how many path-backed tabs share the same lowercase file name.
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for tab in tabs {
        if let Some(ref p) = tab.document.path
            && let Some(fname) = p.file_name().and_then(|n| n.to_str())
        {
            *name_counts.entry(fname.to_ascii_lowercase()).or_insert(0) += 1;
        }
    }

    let mut labels: Vec<String> = tabs
        .iter()
        .map(|tab| {
            if let Some(ref p) = tab.document.path
                && let Some(fname) = p.file_name().and_then(|n| n.to_str())
                && name_counts
                    .get(&fname.to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    > 1
            {
                return format_with_parent_depth(p, 1);
            }
            tab.document.display_title()
        })
        .collect();

    // If depth 1 still collides (e.g. `a/src/mod.rs` vs `b/src/mod.rs`), deepen up to 3 levels.
    for depth in 2..=3 {
        let mut label_counts: HashMap<String, usize> = HashMap::new();
        for l in &labels {
            *label_counts.entry(l.to_ascii_lowercase()).or_insert(0) += 1;
        }
        let mut changed = false;
        for (idx, tab) in tabs.iter().enumerate() {
            if let Some(ref p) = tab.document.path
                && label_counts
                    .get(&labels[idx].to_ascii_lowercase())
                    .copied()
                    .unwrap_or(0)
                    > 1
            {
                let deeper = format_with_parent_depth(p, depth);
                if deeper != labels[idx] {
                    labels[idx] = deeper;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    labels
}

fn format_with_parent_depth(path: &Path, parent_depth: usize) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return path.display().to_string();
    }
    let keep = (parent_depth + 1).min(parts.len());
    parts[parts.len() - keep..].join("/")
}

/// Crisp geometric pin glyph built with pure GPUI primitives (consistent across all platforms/fonts).
fn render_pin_icon(theme: &Theme, is_active: bool) -> AnyElement {
    let color = if is_active {
        theme.accent
    } else {
        theme.text_muted
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .w(px(10.0))
        .h(px(12.0))
        .flex_shrink_0()
        .child(div().w(px(6.0)).h(px(5.0)).rounded(px(2.0)).bg(color))
        .child(div().w(px(1.5)).h(px(4.0)).bg(color))
        .into_any_element()
}

/// Backwards-compatible tab bar entry point.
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
    render_tab_bar_ex(
        props,
        on_select,
        on_close,
        on_new,
        on_context_menu,
        TabBarExtraCallbacks::default(),
    )
}

/// Full Phase 0–3 tab bar with scratchpad auto-titles, duplicate-filename parent disambiguation,
/// pinned tab badges, middle-click close, left/right tab reorder affordance, and `+` new scratchpad button.
pub fn render_tab_bar_ex<FSelect, FClose, FNew, FCtx>(
    props: TabBarProps<'_>,
    on_select: FSelect,
    on_close: FClose,
    on_new: FNew,
    on_context_menu: FCtx,
    extra_cb: TabBarExtraCallbacks,
) -> AnyElement
where
    FSelect: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
    FClose: Fn(usize, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
    FNew: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
    FCtx: Fn(usize, f32, f32, &mut gpui::Window, &mut gpui::App) + 'static + Clone,
{
    let theme = props.theme;
    let labels = compute_tab_display_labels(props.tabs);
    let tab_count = props.tabs.len();
    let active_index = props.active_index;
    let on_toggle_pin = extra_cb.on_toggle_pin.map(Rc::new);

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
        let is_active = idx == active_index;
        let is_pinned = tab.document.pinned;
        let dot_color = theme.badge_color(&tab.document.kind);
        let title = SharedString::from(labels[idx].clone());
        let dirty = tab.document.dirty;
        let bg = if is_active {
            theme.bg_tab_active
        } else {
            theme.bg_tab_inactive
        };
        let top_bar_color = if is_active {
            theme.accent
        } else if is_pinned {
            theme.border_focus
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
        let on_pin_click = on_toggle_pin.clone();

        let tab_el = div()
            .id(SharedString::from(format!("tab-{}", tab.id)))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .h(px(35.0))
            .max_w(px(230.0))
            .min_w(if is_pinned { px(92.0) } else { px(108.0) })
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
                    .gap(px(7.0))
                    .px(px(10.0))
                    .when(is_pinned, |el| {
                        let pin_btn = div()
                            .id(SharedString::from(format!("tab-pin-{}", tab.id)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(render_pin_icon(theme, is_active));
                        if let Some(cb) = on_pin_click {
                            el.child(pin_btn.cursor_pointer().on_mouse_down(
                                MouseButton::Left,
                                move |_ev, window, cx| {
                                    cx.stop_propagation();
                                    cb(idx, window, cx);
                                },
                            ))
                        } else {
                            el.child(pin_btn)
                        }
                    })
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
                    .when(!is_pinned, |el| {
                        el.child(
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
                        )
                    }),
            );

        tab_strip = tab_strip.child(tab_el);
    }

    let can_move_left = tab_count > 1 && active_index > 0;
    let can_move_right = tab_count > 1 && active_index + 1 < tab_count;
    let on_move_left = extra_cb.on_move_left;
    let on_move_right = extra_cb.on_move_right;

    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .gap(px(2.0))
        .ml(px(4.0));

    if tab_count > 1 && (on_move_left.is_some() || on_move_right.is_some()) {
        let left_btn = {
            let base = div()
                .id("tab-move-left")
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(22.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(if can_move_left {
                    theme.text_secondary
                } else {
                    theme.text_muted
                })
                .when(!can_move_left, |el| el.opacity(0.4));
            if let Some(cb) = on_move_left.filter(|_| can_move_left) {
                base.cursor_pointer()
                    .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                    .on_click(move |_ev, window, cx| cb(active_index, window, cx))
                    .child("‹")
            } else {
                base.child("‹")
            }
        };
        let right_btn = {
            let base = div()
                .id("tab-move-right")
                .flex()
                .items_center()
                .justify_center()
                .w(px(20.0))
                .h(px(22.0))
                .rounded(px(4.0))
                .text_xs()
                .text_color(if can_move_right {
                    theme.text_secondary
                } else {
                    theme.text_muted
                })
                .when(!can_move_right, |el| el.opacity(0.4));
            if let Some(cb) = on_move_right.filter(|_| can_move_right) {
                base.cursor_pointer()
                    .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
                    .on_click(move |_ev, window, cx| cb(active_index, window, cx))
                    .child("›")
            } else {
                base.child("›")
            }
        };
        actions = actions.child(left_btn).child(right_btn);
    }

    actions = actions.child(
        div()
            .id("new-tab-btn")
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .w(px(26.0))
            .h(px(24.0))
            .rounded(px(4.0))
            .text_sm()
            .text_color(theme.text_muted)
            .cursor_pointer()
            .hover(|s| s.bg(theme.bg_tab_hover).text_color(theme.text_primary))
            .on_click(on_new)
            .child("+"),
    );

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
        .child(actions)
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
    let on_cancel = Rc::new(on_cancel);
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
                        .child(div().text_sm().text_color(theme.text_primary).child(title))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Encoding, FileKind, LineEnding};
    use std::path::PathBuf;

    #[test]
    fn disambiguates_duplicate_filenames_and_uses_scratchpad_auto_title() {
        let doc1 = Document::from_parts(
            1,
            Some(PathBuf::from("/proj/src/mod.rs")),
            Vec::new(),
            String::new(),
            FileKind::Code("Rust".into()),
            Encoding::Utf8,
            LineEnding::Lf,
        );
        let doc2 = Document::from_parts(
            2,
            Some(PathBuf::from("/proj/ui/mod.rs")),
            Vec::new(),
            String::new(),
            FileKind::Code("Rust".into()),
            Encoding::Utf8,
            LineEnding::Lf,
        );
        let mut scratch = Document::new_untitled(3);
        scratch.auto_title = Some("Meeting Notes".to_string());

        let tabs = vec![
            TabState::new(doc1),
            TabState::new(doc2),
            TabState::new(scratch),
        ];
        let labels = compute_tab_display_labels(&tabs);
        assert_eq!(labels, vec!["src/mod.rs", "ui/mod.rs", "Meeting Notes"]);
    }
}
