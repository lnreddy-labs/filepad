use crate::document::{Document, split_lines_cr_aware};
use crate::theme::Theme;
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px, rgba};

const MAX_DIFF_LINES: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffLineKind {
    Header,
    Hunk,
    Add,
    Remove,
    Context,
}

fn classify_diff_line(line: &str) -> DiffLineKind {
    if line.starts_with("diff --git")
        || line.starts_with("index ")
        || line.starts_with("--- ")
        || line.starts_with("+++ ")
        || line.starts_with("new file mode")
        || line.starts_with("deleted file mode")
        || line.starts_with("rename ")
        || line.starts_with("similarity index")
    {
        DiffLineKind::Header
    } else if line.starts_with("@@") {
        DiffLineKind::Hunk
    } else if line.starts_with('+') {
        DiffLineKind::Add
    } else if line.starts_with('-') {
        DiffLineKind::Remove
    } else {
        DiffLineKind::Context
    }
}

/// Clean read-only syntax-colored viewer for `.diff` / `.patch` files.
pub fn render_diff_view(doc: &Document, theme: &Theme) -> AnyElement {
    let lines = split_lines_cr_aware(&doc.text);
    let total_lines = lines.len();

    let mut added = 0usize;
    let mut removed = 0usize;
    for line in &lines {
        match classify_diff_line(line) {
            DiffLineKind::Add => added += 1,
            DiffLineKind::Remove => removed += 1,
            _ => {}
        }
    }

    let truncated = total_lines > MAX_DIFF_LINES;

    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(12.0))
        .py(px(7.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .text_xs()
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child("Diff Preview"),
        )
        .child(
            div()
                .text_color(theme.success)
                .child(SharedString::from(format!("+{added} added"))),
        )
        .child(
            div()
                .text_color(theme.error)
                .child(SharedString::from(format!("-{removed} removed"))),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!("{total_lines} lines"))),
        );

    let add_bg = rgba(0x22c55e1c);
    let remove_bg = rgba(0xef44441c);
    let hunk_bg = rgba(0x38bdf81a);

    let mut body = div()
        .flex()
        .flex_col()
        .min_w_full()
        .py(px(6.0))
        .font_family("Consolas");

    for (idx, line) in lines.into_iter().take(MAX_DIFF_LINES).enumerate() {
        let kind = classify_diff_line(line);
        let (bg, fg, bold) = match kind {
            DiffLineKind::Header => (theme.bg_elevated, theme.text_primary, true),
            DiffLineKind::Hunk => (hunk_bg, theme.info, false),
            DiffLineKind::Add => (add_bg, theme.success, false),
            DiffLineKind::Remove => (remove_bg, theme.error, false),
            DiffLineKind::Context => (theme.bg_surface, theme.text_secondary, false),
        };

        let mut content = div()
            .flex_1()
            .whitespace_nowrap()
            .text_xs()
            .text_color(fg);
        if bold {
            content = content.font_weight(FontWeight::BOLD);
        }
        content = content.child(SharedString::from(if line.is_empty() {
            " ".to_string()
        } else {
            line.to_string()
        }));

        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .px(px(10.0))
                .py(px(1.5))
                .bg(bg)
                .child(
                    div()
                        .w(px(42.0))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .child(SharedString::from((idx + 1).to_string())),
                )
                .child(content),
        );
    }

    if truncated {
        body = body.child(
            div()
                .mt(px(8.0))
                .px(px(12.0))
                .py(px(6.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Diff preview truncated: showing first {MAX_DIFF_LINES} of {total_lines} lines — switch to Raw to view the full file."
                ))),
        );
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
