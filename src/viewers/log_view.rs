use crate::document::Document;
use crate::formats::{LogLevel, ParsedLog, filter_log_lines, parse_log};
use crate::theme::Theme;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px};
use std::borrow::Cow;

const MAX_LOG_LINES: usize = 500;

fn render_log_text(
    text: &str,
    timestamp: Option<&str>,
    text_color: gpui::Rgba,
    theme: &Theme,
) -> AnyElement {
    if let Some(ts) = timestamp
        && let Some(pos) = text.find(ts)
    {
        let prefix = &text[..pos];
        let matched = &text[pos..pos + ts.len()];
        let suffix = &text[pos + ts.len()..];
        let mut row = div().flex().flex_row().flex_1().overflow_hidden();
        if !prefix.is_empty() {
            row = row.child(
                div()
                    .text_color(text_color)
                    .child(SharedString::from(prefix.to_string())),
            );
        }
        row = row.child(
            div()
                .text_color(theme.text_accent)
                .child(SharedString::from(matched.to_string())),
        );
        if !suffix.is_empty() {
            row = row.child(
                div()
                    .flex_1()
                    .text_color(text_color)
                    .child(SharedString::from(suffix.to_string())),
            );
        }
        return row.into_any_element();
    }

    div()
        .flex_1()
        .text_color(text_color)
        .child(SharedString::from(text.to_string()))
        .into_any_element()
}

pub fn render_log_view<FFilter>(
    doc: &Document,
    cached: Option<&ParsedLog>,
    theme: &Theme,
    log_query: &str,
    on_filter: FFilter,
) -> AnyElement
where
    FFilter: Fn(Option<String>, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let on_filter = std::rc::Rc::new(on_filter);
    let parsed: Cow<'_, ParsedLog> = match cached {
        Some(p) => Cow::Borrowed(p),
        None => Cow::Owned(parse_log(&doc.text)),
    };
    let s = &parsed.summary;

    let active_filter = doc.log_filter.as_deref();
    let chips: [(&str, Option<&str>, usize, gpui::Rgba); 6] = [
        ("ALL", None, s.total, theme.text_primary),
        ("ERROR", Some("ERROR"), s.error, theme.log_error),
        ("WARN", Some("WARN"), s.warn, theme.log_warn),
        ("INFO", Some("INFO"), s.info, theme.log_info),
        ("DEBUG", Some("DEBUG"), s.debug, theme.log_debug),
        ("TRACE", Some("TRACE"), s.trace, theme.log_trace),
    ];

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle);

    for (label, value, count, color) in chips {
        let is_selected = active_filter == value;
        let on_f = on_filter.clone();
        let next_val = value.map(ToOwned::to_owned);
        bar = bar.child(
            div()
                .id(SharedString::from(format!("log-chip-{label}")))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(10.0))
                .text_xs()
                .border_1()
                .border_color(if is_selected {
                    color
                } else {
                    theme.border_subtle
                })
                .bg(if is_selected {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(color)
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    on_f(next_val.clone(), window, cx);
                })
                .child(SharedString::from(format!("{label} ({count})"))),
        );
    }

    let query_lower = log_query.trim().to_ascii_lowercase();
    if !query_lower.is_empty() {
        bar = bar.child(
            div()
                .ml(px(8.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_focus)
                .text_color(theme.text_secondary)
                .child(SharedString::from(format!("Filter: \"{log_query}\""))),
        );
    }

    let filtered: Vec<_> = filter_log_lines(&parsed, active_filter)
        .into_iter()
        .filter(|line| {
            query_lower.is_empty() || line.text.to_ascii_lowercase().contains(&query_lower)
        })
        .collect();
    let total_filtered = filtered.len();
    let truncated = total_filtered > MAX_LOG_LINES;

    let mut body = div()
        .flex()
        .flex_col()
        .w_full()
        .p(px(8.0))
        .gap(px(1.0))
        .font_family("Consolas");

    for line in filtered.into_iter().take(MAX_LOG_LINES) {
        let color = match line.level {
            LogLevel::Error => theme.log_error,
            LogLevel::Warn => theme.log_warn,
            LogLevel::Info => theme.log_info,
            LogLevel::Debug => theme.log_debug,
            LogLevel::Trace | LogLevel::Unknown => theme.log_trace,
        };
        let text_color = if line.level == LogLevel::Error {
            theme.log_error
        } else {
            theme.text_primary
        };
        body = body.child(
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .px(px(6.0))
                .py(px(2.0))
                .text_xs()
                .child(
                    div()
                        .w(px(40.0))
                        .flex_shrink_0()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(line.line_number.to_string())),
                )
                .child(
                    div()
                        .w(px(46.0))
                        .flex_shrink_0()
                        .text_color(color)
                        .child(SharedString::from(line.level.label())),
                )
                .child(render_log_text(
                    &line.text,
                    line.timestamp.as_deref(),
                    text_color,
                    theme,
                )),
        );
    }

    if truncated {
        body = body.child(
            div()
                .mt(px(8.0))
                .px(px(6.0))
                .py(px(4.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Showing first {MAX_LOG_LINES} of {total_filtered} matching lines — narrow the filter or switch to Raw."
                ))),
        );
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(bar)
        .child(
            div()
                .id("log-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}
