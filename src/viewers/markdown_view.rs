use crate::document::Document;
use crate::formats::{MarkdownBlock, parse_markdown};
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};

/// Rendered Markdown preview backed by `crate::formats::parse_markdown`.
pub fn render_markdown_view(doc: &Document, theme: &Theme) -> AnyElement {
    let mut container = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .w_full()
        .p(px(24.0))
        .bg(theme.bg_surface);

    for block in parse_markdown(&doc.text) {
        let el = match block {
            MarkdownBlock::Heading { level, text } => {
                let mut h = div().text_color(theme.text_primary);
                h = match level {
                    1 => h.text_2xl().pb(px(6.0)).border_b_1().border_color(theme.border),
                    2 => h
                        .text_lg()
                        .mt(px(8.0))
                        .pb(px(4.0))
                        .border_b_1()
                        .border_color(theme.border_subtle),
                    3 => h.text_base().mt(px(6.0)),
                    _ => h.text_sm().text_color(theme.text_secondary).mt(px(4.0)),
                };
                h.child(SharedString::from(text)).into_any_element()
            }
            MarkdownBlock::Paragraph { text } => div()
                .text_sm()
                .text_color(theme.text_primary)
                .child(SharedString::from(text))
                .into_any_element(),
            MarkdownBlock::BulletList { items } => {
                let mut list = div().flex().flex_col().gap(px(4.0)).pl(px(12.0));
                for item in items {
                    list = list.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .text_sm()
                            .text_color(theme.text_primary)
                            .child(div().text_color(theme.accent).child("•"))
                            .child(SharedString::from(item)),
                    );
                }
                list.into_any_element()
            }
            MarkdownBlock::OrderedList { start, items } => {
                let mut list = div().flex().flex_col().gap(px(4.0)).pl(px(12.0));
                for (offset, item) in items.into_iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .text_sm()
                            .text_color(theme.text_primary)
                            .child(
                                div()
                                    .text_color(theme.text_muted)
                                    .child(SharedString::from(format!("{}.", start + offset))),
                            )
                            .child(SharedString::from(item)),
                    );
                }
                list.into_any_element()
            }
            MarkdownBlock::CodeBlock { lang, code } => {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(6.0))
                    .bg(theme.bg_app)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .font_family("Consolas");
                if let Some(l) = lang {
                    block = block.child(
                        div()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .mb(px(4.0))
                            .child(SharedString::from(l)),
                    );
                }
                block
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.syn_string)
                            .child(SharedString::from(code)),
                    )
                    .into_any_element()
            }
            MarkdownBlock::Blockquote { lines } => div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .pl(px(12.0))
                .py(px(6.0))
                .border_l_2()
                .border_color(theme.accent)
                .bg(theme.bg_elevated)
                .text_sm()
                .text_color(theme.text_secondary)
                .child(SharedString::from(lines.join("\n")))
                .into_any_element(),
            MarkdownBlock::Table { headers, rows } => {
                let mut table_el = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_1()
                    .border_color(theme.border_subtle)
                    .rounded(px(4.0))
                    .overflow_hidden();

                let mut header_row = div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .bg(theme.bg_elevated)
                    .border_b_1()
                    .border_color(theme.border);
                for h in headers {
                    header_row = header_row.child(
                        div()
                            .flex_1()
                            .px(px(10.0))
                            .py(px(6.0))
                            .text_xs()
                            .text_color(theme.text_primary)
                            .child(SharedString::from(h)),
                    );
                }
                table_el = table_el.child(header_row);

                for (r_idx, row) in rows.into_iter().enumerate() {
                    let mut row_el = div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .bg(if r_idx % 2 == 0 {
                            theme.bg_surface
                        } else {
                            theme.bg_app
                        })
                        .border_b_1()
                        .border_color(theme.border_subtle);
                    for cell in row {
                        row_el = row_el.child(
                            div()
                                .flex_1()
                                .px(px(10.0))
                                .py(px(5.0))
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .child(SharedString::from(cell)),
                        );
                    }
                    table_el = table_el.child(row_el);
                }
                table_el.into_any_element()
            }
            MarkdownBlock::HorizontalRule => div()
                .w_full()
                .h(px(1.0))
                .my(px(4.0))
                .bg(theme.border)
                .into_any_element(),
        };
        container = container.child(el);
    }

    div()
        .id("markdown-preview-scroll")
        .flex()
        .flex_col()
        .size_full()
        .overflow_y_scroll()
        .bg(theme.bg_surface)
        .child(container)
        .into_any_element()
}
