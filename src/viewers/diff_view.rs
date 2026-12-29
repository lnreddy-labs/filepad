use crate::document::Document;
use crate::formats::diff_engine::{
    DiffDocument, DiffLineKind, DiffRow, DiffSpan, SideBySideCell, SideBySideRow,
    parse_unified_patch,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, FontWeight, IntoElement, ParentElement, Rgba,
    SharedString, Styled, div, prelude::*, px, rgba,
};
use std::borrow::Cow;

/// Diff presentation layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffLayoutMode {
    #[default]
    Unified,
    SideBySide,
}

/// Options for [`render_diff_view_ex`] and [`render_diff_document`].
#[derive(Debug, Clone, Default)]
pub struct DiffViewOptions<'a> {
    pub layout: DiffLayoutMode,
    pub semantic_mode: bool,
    /// 0-based active hunk index used for the `Hunk X / Y` counter and active hunk highlight.
    pub active_hunk: usize,
    pub font_family: Option<&'a str>,
}

pub type DiffClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type DiffLayoutCb = Box<dyn Fn(DiffLayoutMode, &mut gpui::Window, &mut gpui::App)>;
pub type DiffPatchCb = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;

/// Interactive callbacks for [`render_diff_view_ex`] and [`render_diff_document`].
pub struct DiffViewCallbacks {
    pub on_toggle_layout: DiffLayoutCb,
    pub on_toggle_semantic: DiffClickCb,
    pub on_prev_hunk: DiffClickCb,
    pub on_next_hunk: DiffClickCb,
    pub on_copy_patch: DiffPatchCb,
}

impl Default for DiffViewCallbacks {
    fn default() -> Self {
        Self {
            on_toggle_layout: Box::new(|_, _, _| {}),
            on_toggle_semantic: Box::new(|_, _, _| {}),
            on_prev_hunk: Box::new(|_, _, _| {}),
            on_next_hunk: Box::new(|_, _, _| {}),
            on_copy_patch: Box::new(|patch, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(patch));
            }),
        }
    }
}

fn line_colors(kind: DiffLineKind, theme: &Theme) -> (Rgba, Rgba, Rgba, &'static str) {
    match kind {
        DiffLineKind::Header => (
            theme.bg_elevated,
            theme.text_primary,
            theme.bg_elevated,
            " ",
        ),
        DiffLineKind::Hunk => (rgba(0x38bdf81c), theme.info, rgba(0x38bdf833), "@"),
        DiffLineKind::Add => (rgba(0x22c55e1c), theme.success, rgba(0x22c55e44), "+"),
        DiffLineKind::Remove => (rgba(0xef44441c), theme.error, rgba(0xef444444), "-"),
        DiffLineKind::Context => (
            theme.bg_surface,
            theme.text_secondary,
            theme.bg_surface,
            " ",
        ),
    }
}

fn render_diff_spans(
    text: &str,
    spans: &[DiffSpan],
    fg: Rgba,
    emph_bg: Rgba,
    bold: bool,
) -> AnyElement {
    if spans.is_empty() {
        let mut el = div().flex_1().whitespace_nowrap().text_xs().text_color(fg);
        if bold {
            el = el.font_weight(FontWeight::BOLD);
        }
        return el
            .child(SharedString::from(if text.is_empty() {
                " ".to_string()
            } else {
                text.to_string()
            }))
            .into_any_element();
    }

    let mut row = div()
        .flex()
        .flex_row()
        .flex_1()
        .whitespace_nowrap()
        .text_xs()
        .text_color(fg);
    for span in spans {
        let mut seg = div().whitespace_nowrap().text_color(fg);
        if span.emphasized {
            seg = seg
                .bg(emph_bg)
                .rounded(px(2.0))
                .font_weight(FontWeight::SEMIBOLD);
        } else if bold {
            seg = seg.font_weight(FontWeight::BOLD);
        }
        row = row.child(seg.child(SharedString::from(span.text.clone())));
    }
    row.into_any_element()
}

fn format_line_no(n: Option<usize>) -> SharedString {
    match n {
        Some(v) => SharedString::from(v.to_string()),
        None => SharedString::from(""),
    }
}

fn render_unified_row(row: &DiffRow, is_active_hunk: bool, theme: &Theme) -> AnyElement {
    let (bg, fg, emph_bg, marker) = line_colors(row.kind, theme);
    let bold = row.kind == DiffLineKind::Header;

    let mut line_el = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(1.5))
        .bg(bg);

    if is_active_hunk {
        line_el = line_el.border_l_2().border_color(theme.accent);
    }

    line_el
        .child(
            div()
                .w(px(40.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format_line_no(row.old_line)),
        )
        .child(
            div()
                .w(px(40.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format_line_no(row.new_line)),
        )
        .child(
            div()
                .w(px(12.0))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(fg)
                .child(marker),
        )
        .child(render_diff_spans(&row.text, &row.spans, fg, emph_bg, bold))
        .into_any_element()
}

fn render_sbs_cell(cell: Option<&SideBySideCell>, theme: &Theme) -> AnyElement {
    let Some(cell) = cell else {
        return div()
            .flex()
            .flex_row()
            .flex_1()
            .px(px(8.0))
            .py(px(1.5))
            .bg(theme.bg_app)
            .text_xs()
            .child(" ")
            .into_any_element();
    };

    let (bg, fg, emph_bg, marker) = line_colors(cell.kind, theme);
    let bold = cell.kind == DiffLineKind::Header;

    div()
        .flex()
        .flex_row()
        .flex_1()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(1.5))
        .bg(bg)
        .overflow_hidden()
        .child(
            div()
                .w(px(38.0))
                .flex_shrink_0()
                .text_xs()
                .text_color(theme.text_muted)
                .child(format_line_no(cell.line_no)),
        )
        .child(
            div()
                .w(px(10.0))
                .flex_shrink_0()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(fg)
                .child(marker),
        )
        .child(render_diff_spans(
            &cell.text,
            &cell.spans,
            fg,
            emph_bg,
            bold,
        ))
        .into_any_element()
}

fn render_sbs_row(row: &SideBySideRow, is_active_hunk: bool, theme: &Theme) -> AnyElement {
    if row.is_hunk_header {
        let mut h = div()
            .flex()
            .flex_row()
            .w_full()
            .px(px(12.0))
            .py(px(3.0))
            .bg(rgba(0x38bdf81c))
            .text_xs()
            .text_color(theme.info)
            .child(SharedString::from(
                row.hunk_header.clone().unwrap_or_else(|| "@@".to_string()),
            ));
        if is_active_hunk {
            h = h.border_l_2().border_color(theme.accent);
        }
        return h.into_any_element();
    }

    let mut wrapper = div()
        .flex()
        .flex_row()
        .w_full()
        .border_b_1()
        .border_color(theme.border_subtle);
    if is_active_hunk {
        wrapper = wrapper.border_l_2().border_color(theme.accent);
    }

    wrapper
        .child(render_sbs_cell(row.left.as_ref(), theme))
        .child(div().w(px(1.0)).flex_shrink_0().bg(theme.border_subtle))
        .child(render_sbs_cell(row.right.as_ref(), theme))
        .into_any_element()
}

/// Legacy backwards-compatible entry point for `.diff` / `.patch` documents.
/// Powered by `parse_unified_patch` with NO 1,000-line truncation and inline word diffs.
pub fn render_diff_view(doc: &Document, theme: &Theme) -> AnyElement {
    render_diff_view_ex(
        doc,
        None,
        theme,
        DiffViewOptions::default(),
        DiffViewCallbacks::default(),
    )
}

/// Upgraded diff viewer for `.diff`/`.patch` documents with optional cached `DiffDocument`.
pub fn render_diff_view_ex(
    doc: &Document,
    cached_diff: Option<&DiffDocument>,
    theme: &Theme,
    opts: DiffViewOptions<'_>,
    cb: DiffViewCallbacks,
) -> AnyElement {
    let diff: Cow<'_, DiffDocument> = match cached_diff {
        Some(d) => Cow::Borrowed(d),
        None => Cow::Owned(parse_unified_patch(&doc.text)),
    };
    render_diff_document(&diff, theme, opts, cb)
}

/// Render any [`DiffDocument`] (from `parse_unified_patch` or `compute_text_diff` for Compare Tabs)
/// with Unified / Side-by-Side toggle, Semantic JSON/YAML Diff toggle, dual gutters,
/// inline word-level diff highlights, Prev/Next Hunk navigation, and `+added`/`-removed` stats.
pub fn render_diff_document(
    diff: &DiffDocument,
    theme: &Theme,
    opts: DiffViewOptions<'_>,
    cb: DiffViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));
    let on_toggle_layout = std::rc::Rc::new(cb.on_toggle_layout);

    let total_hunks = match opts.layout {
        DiffLayoutMode::Unified => diff.hunk_indices.len(),
        DiffLayoutMode::SideBySide => diff.side_by_side_hunk_indices.len(),
    };
    let clamped_hunk = if total_hunks == 0 {
        0
    } else {
        opts.active_hunk.min(total_hunks - 1)
    };
    let active_row_idx = match opts.layout {
        DiffLayoutMode::Unified => diff.hunk_indices.get(clamped_hunk).copied(),
        DiffLayoutMode::SideBySide => diff.side_by_side_hunk_indices.get(clamped_hunk).copied(),
    };

    let hunk_label = if total_hunks == 0 {
        "0 hunks".to_string()
    } else {
        format!("Hunk {} / {}", clamped_hunk + 1, total_hunks)
    };

    let stats_left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(SharedString::from(format!(
                    "{} ↔ {}",
                    diff.left_label, diff.right_label
                ))),
        )
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.success)
                .child(SharedString::from(format!("+{}", diff.added_lines))),
        )
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.error)
                .child(SharedString::from(format!("-{}", diff.removed_lines))),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!("{} equal", diff.equal_lines))),
        );

    let on_unified = on_toggle_layout.clone();
    let on_sbs = on_toggle_layout.clone();
    let is_unified = opts.layout == DiffLayoutMode::Unified;
    let is_semantic = opts.semantic_mode || diff.semantic_mode;

    let patch_text = diff.to_unified_patch();
    let on_copy_patch = cb.on_copy_patch;

    let controls_right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(
            div()
                .id("diff-mode-unified")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_unified {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_unified {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_unified {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    on_unified(DiffLayoutMode::Unified, window, cx);
                })
                .child("Unified"),
        )
        .child(
            div()
                .id("diff-mode-sbs")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if !is_unified {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if !is_unified {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if !is_unified {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    on_sbs(DiffLayoutMode::SideBySide, window, cx);
                })
                .child("Side-by-Side"),
        )
        .child(
            div()
                .id("diff-semantic-toggle")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_semantic {
                    theme.syn_keyword
                } else {
                    theme.border_subtle
                })
                .bg(if is_semantic {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_semantic {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(cb.on_toggle_semantic)
                .child("Semantic JSON/YAML"),
        )
        .child(
            div()
                .px(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(hunk_label)),
        )
        .child(
            div()
                .id("diff-prev-hunk")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(if total_hunks > 0 {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_prev_hunk)
                .child("Prev Hunk"),
        )
        .child(
            div()
                .id("diff-next-hunk")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(if total_hunks > 0 {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_next_hunk)
                .child("Next Hunk"),
        )
        .child(
            div()
                .id("diff-copy-patch")
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_secondary)
                .cursor_pointer()
                .hover(|s| {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                })
                .on_click(move |_ev, window, cx| {
                    on_copy_patch(patch_text.clone(), window, cx);
                })
                .child("Copy Patch"),
        );

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(stats_left)
        .child(controls_right);

    let mut body = div()
        .flex()
        .flex_col()
        .min_w_full()
        .py(px(4.0))
        .font_family(mono_font);

    if diff.is_identical() && diff.unified_rows.is_empty() {
        body = body.child(
            div()
                .p(px(20.0))
                .text_sm()
                .text_color(theme.text_muted)
                .child("No differences found."),
        );
    } else {
        match opts.layout {
            DiffLayoutMode::Unified => {
                for (idx, row) in diff.unified_rows.iter().enumerate() {
                    let is_active = active_row_idx == Some(idx);
                    body = body.child(render_unified_row(row, is_active, theme));
                }
            }
            DiffLayoutMode::SideBySide => {
                for (idx, row) in diff.side_by_side_rows.iter().enumerate() {
                    let is_active = active_row_idx == Some(idx);
                    body = body.child(render_sbs_row(row, is_active, theme));
                }
            }
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(
            div()
                .id("diff-preview-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(body),
        )
        .into_any_element()
}
