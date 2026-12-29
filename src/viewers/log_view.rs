use std::borrow::Cow;
use std::rc::Rc;

use gpui::{
    AnyElement, ClickEvent, FontWeight, IntoElement, ParentElement, Rgba, SharedString, Styled,
    Window, div, prelude::*, px, rgb, rgba,
};

use crate::document::Document;
use crate::formats::log::{
    AnsiColor, LogDensityBucket, LogFilterSpec, LogLevel, LogLevelMask, LogLine, ParsedLog,
    compute_log_density_buckets, filter_log_lines_ex, parse_ansi_spans, parse_log,
};
use crate::theme::{Theme, font_family_fallback};

pub const MAX_LOG_LINES: usize = 500;
pub const LOG_DENSITY_BUCKETS: usize = 64;

pub type LogClickCb = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;
pub type LogMaskCb = Box<dyn Fn(LogLevelMask, &mut Window, &mut gpui::App)>;
pub type LogUsizeCb = Box<dyn Fn(usize, &mut Window, &mut gpui::App)>;
pub type LogLegacyFilterCb = Box<dyn Fn(Option<String>, &mut Window, &mut gpui::App)>;

/// Which text box currently holds focus in [`render_log_view_ex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFilterFocus {
    Include,
    Exclude,
}

/// Full configuration options for [`render_log_view_ex`].
#[derive(Debug, Clone)]
pub struct LogViewOptions<'a> {
    pub filter: LogFilterSpec,
    pub log_page: usize,
    pub log_follow: bool,
    pub wrap_lines: bool,
    pub structured_json: bool,
    pub filter_focus: Option<LogFilterFocus>,
    pub filter_cursor: usize,
    pub font_family: Option<&'a str>,
}

impl Default for LogViewOptions<'static> {
    fn default() -> Self {
        Self {
            filter: LogFilterSpec::default(),
            log_page: 0,
            log_follow: false,
            wrap_lines: false,
            structured_json: true,
            filter_focus: None,
            filter_cursor: 0,
            font_family: None,
        }
    }
}

/// Interactive callbacks for [`render_log_view_ex`].
#[derive(Default)]
pub struct LogViewCallbacks {
    pub on_level_mask: Option<LogMaskCb>,
    pub on_legacy_filter: Option<LogLegacyFilterCb>,
    pub on_page: Option<LogUsizeCb>,
    pub on_jump_to_line: Option<LogUsizeCb>,
    pub on_toggle_follow: Option<LogClickCb>,
    pub on_toggle_wrap: Option<LogClickCb>,
    pub on_toggle_regex: Option<LogClickCb>,
    pub on_toggle_case: Option<LogClickCb>,
    pub on_toggle_structured_json: Option<LogClickCb>,
    pub on_focus_include: Option<LogClickCb>,
    pub on_focus_exclude: Option<LogClickCb>,
    pub on_clear_filters: Option<LogClickCb>,
}

/// Convert an [`AnsiColor`] to a GPUI [`Rgba`] color.
pub fn ansi_color_to_rgba(color: AnsiColor, theme: &Theme) -> Rgba {
    match color {
        AnsiColor::Black => rgb(0x1f2328),
        AnsiColor::Red => theme.log_error,
        AnsiColor::Green => theme.success,
        AnsiColor::Yellow => theme.log_warn,
        AnsiColor::Blue => theme.log_info,
        AnsiColor::Magenta => theme.syn_keyword,
        AnsiColor::Cyan => theme.syn_operator,
        AnsiColor::White => theme.text_primary,
        AnsiColor::BrightBlack => theme.text_muted,
        AnsiColor::BrightRed => rgb(0xff7b72),
        AnsiColor::BrightGreen => rgb(0x56d364),
        AnsiColor::BrightYellow => rgb(0xe3b341),
        AnsiColor::BrightBlue => rgb(0x79c0ff),
        AnsiColor::BrightMagenta => rgb(0xd2a8ff),
        AnsiColor::BrightCyan => rgb(0x76e3ea),
        AnsiColor::BrightWhite => rgb(0xffffff),
        AnsiColor::Indexed(idx) => xterm_256_to_rgba(idx, theme),
        AnsiColor::Rgb(r, g, b) => rgb(((r as u32) << 16) | ((g as u32) << 8) | (b as u32)),
    }
}

fn xterm_256_to_rgba(idx: u8, theme: &Theme) -> Rgba {
    match idx {
        0 => ansi_color_to_rgba(AnsiColor::Black, theme),
        1 => ansi_color_to_rgba(AnsiColor::Red, theme),
        2 => ansi_color_to_rgba(AnsiColor::Green, theme),
        3 => ansi_color_to_rgba(AnsiColor::Yellow, theme),
        4 => ansi_color_to_rgba(AnsiColor::Blue, theme),
        5 => ansi_color_to_rgba(AnsiColor::Magenta, theme),
        6 => ansi_color_to_rgba(AnsiColor::Cyan, theme),
        7 => ansi_color_to_rgba(AnsiColor::White, theme),
        8 => ansi_color_to_rgba(AnsiColor::BrightBlack, theme),
        9 => ansi_color_to_rgba(AnsiColor::BrightRed, theme),
        10 => ansi_color_to_rgba(AnsiColor::BrightGreen, theme),
        11 => ansi_color_to_rgba(AnsiColor::BrightYellow, theme),
        12 => ansi_color_to_rgba(AnsiColor::BrightBlue, theme),
        13 => ansi_color_to_rgba(AnsiColor::BrightMagenta, theme),
        14 => ansi_color_to_rgba(AnsiColor::BrightCyan, theme),
        15 => ansi_color_to_rgba(AnsiColor::BrightWhite, theme),
        16..=231 => {
            let n = idx - 16;
            let r = (n / 36) % 6;
            let g = (n / 6) % 6;
            let b = n % 6;
            let to_ch = |v: u8| if v == 0 { 0u32 } else { 55 + v as u32 * 40 };
            rgb((to_ch(r) << 16) | (to_ch(g) << 8) | to_ch(b))
        }
        232..=255 => {
            let v = (8 + (idx - 232) as u32 * 10).min(255);
            rgb((v << 16) | (v << 8) | v)
        }
    }
}

/// Convert a legacy single-level string filter (`doc.log_filter`) into a [`LogLevelMask`].
pub fn legacy_filter_to_mask(filter: Option<&str>) -> LogLevelMask {
    let Some(f) = filter else {
        return LogLevelMask::all();
    };
    match f.trim().to_ascii_uppercase().as_str() {
        "" | "ALL" => LogLevelMask::all(),
        "ERROR" => LogLevelMask::from_level(LogLevel::Error),
        "WARN" => LogLevelMask::from_level(LogLevel::Warn),
        "INFO" => LogLevelMask::from_level(LogLevel::Info),
        "DEBUG" => LogLevelMask::from_level(LogLevel::Debug),
        "TRACE" => LogLevelMask::from_level(LogLevel::Trace),
        "OTHER" => LogLevelMask::from_level(LogLevel::Unknown),
        _ => LogLevelMask::all(),
    }
}

fn level_color(level: LogLevel, theme: &Theme) -> Rgba {
    match level {
        LogLevel::Error => theme.log_error,
        LogLevel::Warn => theme.log_warn,
        LogLevel::Info => theme.log_info,
        LogLevel::Debug => theme.log_debug,
        LogLevel::Trace => theme.log_trace,
        LogLevel::Unknown => theme.text_muted,
    }
}

fn chip_el(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    active_color: Rgba,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id.into())
        .px(px(7.0))
        .py(px(2.5))
        .rounded(px(8.0))
        .text_xs()
        .border_1()
        .border_color(if active {
            active_color
        } else {
            theme.border_subtle
        })
        .bg(if active {
            theme.bg_badge
        } else {
            theme.bg_input
        })
        .text_color(if active {
            active_color
        } else {
            theme.text_muted
        })
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|s| s.border_color(theme.border_focus))
        .child(label.into())
}

fn render_input_text(
    text: &str,
    placeholder: &str,
    focused: bool,
    cursor: usize,
    theme: &Theme,
) -> AnyElement {
    if text.is_empty() && !focused {
        return div()
            .text_xs()
            .text_color(theme.text_muted)
            .child(SharedString::from(placeholder.to_string()))
            .into_any_element();
    }
    if !focused {
        return div()
            .text_xs()
            .text_color(theme.text_primary)
            .child(SharedString::from(text.to_string()))
            .into_any_element();
    }
    let chars: Vec<char> = text.chars().collect();
    let pos = cursor.min(chars.len());
    let before: String = chars[..pos].iter().collect();
    let after: String = chars[pos..].iter().collect();
    let mut row = div().flex().flex_row().items_center().text_xs();
    if !before.is_empty() {
        row = row.child(
            div()
                .text_color(theme.text_primary)
                .child(SharedString::from(before)),
        );
    }
    row = row.child(div().w(px(1.5)).h(px(12.0)).bg(theme.caret_color));
    if !after.is_empty() {
        row = row.child(
            div()
                .text_color(theme.text_primary)
                .child(SharedString::from(after)),
        );
    }
    row.into_any_element()
}

fn render_log_line_content(
    line: &LogLine,
    base_color: Rgba,
    wrap_lines: bool,
    structured_json: bool,
    theme: &Theme,
) -> AnyElement {
    // JSONL structured log rendering.
    if structured_json && line.is_json {
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .when(wrap_lines, |el| el.flex_wrap())
            .when(!wrap_lines, |el| el.whitespace_nowrap());

        if let Some(ts) = &line.timestamp {
            row = row.child(
                div()
                    .text_color(theme.text_accent)
                    .flex_shrink_0()
                    .child(SharedString::from(ts.clone())),
            );
        }
        if let Some(msg) = &line.structured_message {
            row = row.child(
                div()
                    .text_color(base_color)
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(msg.clone())),
            );
        }
        for (k, v) in line.structured_fields.iter().take(8) {
            row = row.child(
                div()
                    .px(px(5.0))
                    .py(px(0.5))
                    .rounded(px(3.0))
                    .bg(theme.bg_elevated)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .flex()
                    .flex_row()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_color(theme.syn_key)
                            .child(SharedString::from(format!("{k}="))),
                    )
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(SharedString::from(v.clone())),
                    ),
            );
        }
        if line.structured_fields.len() > 8 {
            row = row.child(
                div()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!(
                        "+{} fields",
                        line.structured_fields.len() - 8
                    ))),
            );
        }
        return row.into_any_element();
    }

    // ANSI SGR colored spans (never strip colors or clip with overflow_hidden!).
    if line.text.contains('\x1b') {
        let spans = parse_ansi_spans(&line.text);
        let mut row = div()
            .flex()
            .flex_row()
            .when(wrap_lines, |el| el.flex_wrap())
            .when(!wrap_lines, |el| el.whitespace_nowrap());

        for span in spans {
            let fg = span
                .style
                .fg
                .map(|c| ansi_color_to_rgba(c, theme))
                .unwrap_or(if span.style.dim {
                    theme.text_muted
                } else {
                    base_color
                });
            let mut el = div()
                .text_color(fg)
                .when(!wrap_lines, |e| e.whitespace_nowrap());
            if let Some(bg_c) = span.style.bg {
                el = el.bg(ansi_color_to_rgba(bg_c, theme));
            }
            if span.style.bold {
                el = el.font_weight(FontWeight::BOLD);
            }
            if span.style.italic {
                el = el.italic();
            }
            if span.style.underline {
                el = el.underline();
            }
            row = row.child(el.child(SharedString::from(span.text)));
        }
        return row.into_any_element();
    }

    // Plain log line with timestamp highlight — never uses `overflow_hidden()`.
    if let Some(ts) = line.timestamp.as_deref()
        && let Some(pos) = line.text.find(ts)
    {
        let prefix = &line.text[..pos];
        let matched = &line.text[pos..pos + ts.len()];
        let suffix = &line.text[pos + ts.len()..];
        let mut row = div()
            .flex()
            .flex_row()
            .when(wrap_lines, |el| el.flex_wrap())
            .when(!wrap_lines, |el| el.whitespace_nowrap());
        if !prefix.is_empty() {
            row = row.child(
                div()
                    .text_color(base_color)
                    .when(!wrap_lines, |e| e.whitespace_nowrap())
                    .child(SharedString::from(prefix.to_string())),
            );
        }
        row = row.child(
            div()
                .text_color(theme.text_accent)
                .when(!wrap_lines, |e| e.whitespace_nowrap())
                .child(SharedString::from(matched.to_string())),
        );
        if !suffix.is_empty() {
            row = row.child(
                div()
                    .text_color(base_color)
                    .when(!wrap_lines, |e| e.whitespace_nowrap())
                    .child(SharedString::from(suffix.to_string())),
            );
        }
        return row.into_any_element();
    }

    div()
        .text_color(base_color)
        .when(!wrap_lines, |e| e.whitespace_nowrap())
        .child(SharedString::from(line.text.clone()))
        .into_any_element()
}

/// Compute target 0-based page index for a 1-based line number inside `filtered`.
pub fn page_for_line_number(filtered: &[&LogLine], line_number: usize, page_size: usize) -> usize {
    let rpp = page_size.max(1);
    let idx = filtered
        .iter()
        .position(|l| l.line_number >= line_number)
        .unwrap_or_else(|| filtered.len().saturating_sub(1));
    idx / rpp
}

/// Backwards-compatible log viewer entry point (delegates to [`render_log_view_ex`]).
#[allow(clippy::too_many_arguments)]
pub fn render_log_view<FFilter, FPage, FFollow>(
    doc: &Document,
    cached: Option<&ParsedLog>,
    theme: &Theme,
    log_query: &str,
    log_page: usize,
    log_follow: bool,
    on_filter: FFilter,
    on_page: FPage,
    on_toggle_follow: FFollow,
) -> AnyElement
where
    FFilter: Fn(Option<String>, &mut Window, &mut gpui::App) + 'static,
    FPage: Fn(usize, &mut Window, &mut gpui::App) + 'static,
    FFollow: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let opts = LogViewOptions {
        filter: LogFilterSpec {
            levels: legacy_filter_to_mask(doc.log_filter.as_deref()),
            include: log_query.to_string(),
            ..LogFilterSpec::default()
        },
        log_page,
        log_follow,
        ..LogViewOptions::default()
    };
    let cb = LogViewCallbacks {
        on_legacy_filter: Some(Box::new(on_filter)),
        on_page: Some(Box::new(on_page)),
        on_toggle_follow: Some(Box::new(on_toggle_follow)),
        ..LogViewCallbacks::default()
    };
    render_log_view_ex(doc, cached, None, theme, opts, cb)
}

/// Full-featured log viewer with multi-level [`LogLevelMask`] toggles, include & exclude
/// keyword/regex filter bars, wrap/horizontal-scroll toggle, multiline stack-trace grouping,
/// ANSI SGR color rendering, JSONL structured log display, and clickable Error-Density Minimap.
pub fn render_log_view_ex(
    doc: &Document,
    cached: Option<&ParsedLog>,
    cached_buckets: Option<&[LogDensityBucket]>,
    theme: &Theme,
    options: LogViewOptions<'_>,
    cb: LogViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(options.font_family.unwrap_or("")));
    let on_level_mask = cb.on_level_mask.map(Rc::new);
    let on_legacy_filter = cb.on_legacy_filter.map(Rc::new);
    let on_page = cb.on_page.map(Rc::new);
    let on_jump_to_line = cb.on_jump_to_line.map(Rc::new);

    let parsed: Cow<'_, ParsedLog> = match cached {
        Some(p) => Cow::Borrowed(p),
        None => Cow::Owned(parse_log(&doc.text)),
    };
    let s = &parsed.summary;

    let (filtered, filter_error): (Vec<&LogLine>, Option<String>) =
        match filter_log_lines_ex(&parsed, &options.filter) {
            Ok(lines) => (lines, None),
            Err(err) => (parsed.lines.iter().collect(), Some(err)),
        };

    let total_filtered = filtered.len();
    let total_pages = total_filtered.div_ceil(MAX_LOG_LINES).max(1);
    let current_page = if options.log_follow {
        total_pages.saturating_sub(1)
    } else {
        options.log_page.min(total_pages.saturating_sub(1))
    };
    let start_idx = current_page * MAX_LOG_LINES;
    let end_idx = (start_idx + MAX_LOG_LINES).min(total_filtered);

    // Multi-level filter toggle chips (`ALL`, `ERROR`, `WARN`, `INFO`, `DEBUG`, `TRACE`, `OTHER`).
    let mask = options.filter.levels;
    let mut chips_group = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(5.0));

    {
        let all_active = mask.is_all();
        let mut all_chip = chip_el(
            "log-chip-ALL",
            format!("ALL ({})", s.total),
            all_active,
            theme.text_primary,
            theme,
        );
        if let Some(ref on_m) = on_level_mask {
            let m_cb = on_m.clone();
            all_chip = all_chip.on_click(move |_ev, window, cx| {
                m_cb(LogLevelMask::all(), window, cx);
            });
        } else if let Some(ref on_leg) = on_legacy_filter {
            let l_cb = on_leg.clone();
            all_chip = all_chip.on_click(move |_ev, window, cx| {
                l_cb(None, window, cx);
            });
        }
        chips_group = chips_group.child(all_chip);
    }

    let level_specs: [(LogLevel, usize, Rgba); 6] = [
        (LogLevel::Error, s.error, theme.log_error),
        (LogLevel::Warn, s.warn, theme.log_warn),
        (LogLevel::Info, s.info, theme.log_info),
        (LogLevel::Debug, s.debug, theme.log_debug),
        (LogLevel::Trace, s.trace, theme.log_trace),
        (LogLevel::Unknown, s.unknown, theme.text_muted),
    ];

    for (lvl, count, color) in level_specs {
        let label = lvl.label();
        let is_on = mask.contains(lvl);
        let mut chip = chip_el(
            format!("log-chip-{label}"),
            format!("{label} ({count})"),
            is_on,
            color,
            theme,
        );
        if let Some(ref on_m) = on_level_mask {
            let m_cb = on_m.clone();
            let next_mask = if mask.is_all() {
                LogLevelMask::from_level(lvl)
            } else {
                let toggled = mask.toggle(lvl);
                if toggled.is_empty() {
                    LogLevelMask::all()
                } else {
                    toggled
                }
            };
            chip = chip.on_click(move |_ev, window, cx| {
                m_cb(next_mask, window, cx);
            });
        } else if let Some(ref on_leg) = on_legacy_filter {
            let l_cb = on_leg.clone();
            let next_val = Some(label.to_string());
            chip = chip.on_click(move |_ev, window, cx| {
                l_cb(next_val.clone(), window, cx);
            });
        }
        chips_group = chips_group.child(chip);
    }

    // Right controls: Wrap, JSONL toggle, Follow, Pagination.
    let mut right_group = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0();

    if parsed.is_jsonl
        && let Some(on_json_tog) = cb.on_toggle_structured_json
    {
        right_group = right_group.child(
            chip_el(
                "log-jsonl-mode",
                if options.structured_json {
                    "JSONL: Pretty"
                } else {
                    "JSONL: Raw"
                },
                options.structured_json,
                theme.accent,
                theme,
            )
            .on_click(on_json_tog),
        );
    }

    if let Some(on_wrap) = cb.on_toggle_wrap {
        right_group = right_group.child(
            chip_el(
                "log-wrap-toggle",
                if options.wrap_lines {
                    "Wrap"
                } else {
                    "No Wrap"
                },
                options.wrap_lines,
                theme.accent,
                theme,
            )
            .on_click(on_wrap),
        );
    }

    if let Some(on_follow) = cb.on_toggle_follow {
        right_group = right_group.child(
            chip_el(
                "log-follow-toggle",
                if options.log_follow {
                    "● Follow"
                } else {
                    "Follow"
                },
                options.log_follow,
                theme.accent,
                theme,
            )
            .on_click(on_follow),
        );
    }

    if total_pages > 1 {
        let can_prev = current_page > 0;
        let can_next = current_page + 1 < total_pages;

        let mut prev_btn = div()
            .id("log-page-prev")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_prev {
                theme.bg_input
            } else {
                theme.bg_elevated
            })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_prev {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child("Prev");
        if can_prev && let Some(ref on_p) = on_page {
            let p_cb = on_p.clone();
            let target = current_page.saturating_sub(1);
            prev_btn = prev_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| p_cb(target, window, cx));
        }

        let mut next_btn = div()
            .id("log-page-next")
            .px(px(7.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_xs()
            .bg(if can_next {
                theme.bg_input
            } else {
                theme.bg_elevated
            })
            .border_1()
            .border_color(theme.border_subtle)
            .text_color(if can_next {
                theme.text_primary
            } else {
                theme.text_muted
            })
            .child("Next");
        if can_next && let Some(ref on_p) = on_page {
            let p_cb = on_p.clone();
            let target = current_page + 1;
            next_btn = next_btn
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(move |_ev, window, cx| p_cb(target, window, cx));
        }

        right_group = right_group
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(format!(
                        "Page {} / {}",
                        current_page + 1,
                        total_pages
                    ))),
            )
            .child(prev_btn)
            .child(next_btn);
    }

    let level_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_elevated)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(chips_group)
        .child(right_group);

    // Interactive Include & Exclude filter bar (keyword/regex).
    let inc_focused = options.filter_focus == Some(LogFilterFocus::Include);
    let exc_focused = options.filter_focus == Some(LogFilterFocus::Exclude);

    let mut include_box = div()
        .id("log-include-input")
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if inc_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_input_text(
            &options.filter.include,
            "Include keyword or regex...",
            inc_focused,
            options.filter_cursor,
            theme,
        ));
    if let Some(on_fi) = cb.on_focus_include {
        include_box = include_box.cursor_text().on_click(on_fi);
    }

    let mut exclude_box = div()
        .id("log-exclude-input")
        .flex()
        .flex_row()
        .items_center()
        .flex_1()
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if exc_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .font_family(mono_font.clone())
        .overflow_hidden()
        .child(render_input_text(
            &options.filter.exclude,
            "Exclude keyword or regex...",
            exc_focused,
            options.filter_cursor,
            theme,
        ));
    if let Some(on_fe) = cb.on_focus_exclude {
        exclude_box = exclude_box.cursor_text().on_click(on_fe);
    }

    let mut query_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Include:"),
        )
        .child(include_box)
        .child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Exclude:"),
        )
        .child(exclude_box);

    if let Some(on_re) = cb.on_toggle_regex {
        query_bar = query_bar.child(
            chip_el(
                "log-regex-toggle",
                ".*",
                options.filter.use_regex,
                theme.accent,
                theme,
            )
            .on_click(on_re),
        );
    }
    if let Some(on_cs) = cb.on_toggle_case {
        query_bar = query_bar.child(
            chip_el(
                "log-case-toggle",
                "Aa",
                options.filter.case_sensitive,
                theme.accent,
                theme,
            )
            .on_click(on_cs),
        );
    }
    if (!options.filter.include.is_empty() || !options.filter.exclude.is_empty())
        && let Some(on_clear) = cb.on_clear_filters
    {
        query_bar = query_bar.child(
            chip_el(
                "log-clear-filters",
                "Clear",
                false,
                theme.text_primary,
                theme,
            )
            .on_click(on_clear),
        );
    }

    // Clickable Error-Density Minimap bar across the entire file.
    let buckets_cow: Cow<'_, [LogDensityBucket]> = match cached_buckets {
        Some(b) => Cow::Borrowed(b),
        None => Cow::Owned(compute_log_density_buckets(&parsed, LOG_DENSITY_BUCKETS)),
    };

    let minimap_bar = if !buckets_cow.is_empty() {
        let max_severity = buckets_cow
            .iter()
            .map(|b| b.error.saturating_mul(2) + b.warn)
            .max()
            .unwrap_or(1)
            .max(1);

        let mut strip = div()
            .flex()
            .flex_row()
            .items_end()
            .gap(px(1.0))
            .flex_1()
            .h(px(18.0));

        for bucket in buckets_cow.iter() {
            let sev = bucket.error.saturating_mul(2) + bucket.warn;
            let bar_color = if bucket.error > 0 {
                theme.log_error
            } else if bucket.warn > 0 {
                theme.log_warn
            } else {
                theme.border_subtle
            };
            let height_px = if sev == 0 {
                3.0
            } else {
                4.0 + ((sev as f32) / (max_severity as f32)) * 14.0
            };
            let target_line = bucket.start_line;
            let target_page = page_for_line_number(&filtered, target_line, MAX_LOG_LINES);
            let on_jump = on_jump_to_line.clone();
            let on_p = on_page.clone();

            let mut seg = div()
                .id(SharedString::from(format!(
                    "log-minimap-{}",
                    bucket.bucket_index
                )))
                .flex_1()
                .h(px(height_px))
                .rounded(px(1.0))
                .bg(bar_color)
                .cursor_pointer()
                .hover(|s| s.bg(theme.accent));

            if on_jump.is_some() || on_p.is_some() {
                seg = seg.on_click(move |_ev, window, cx| {
                    if let Some(ref jump_cb) = on_jump {
                        jump_cb(target_line, window, cx);
                    } else if let Some(ref page_cb) = on_p {
                        page_cb(target_page, window, cx);
                    }
                });
            }
            strip = strip.child(seg);
        }

        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(4.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .flex_shrink_0()
                        .child("Density:"),
                )
                .child(strip)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.text_muted)
                        .flex_shrink_0()
                        .child(SharedString::from(format!(
                            "{} err · {} warn",
                            s.error, s.warn
                        ))),
                ),
        )
    } else {
        None
    };

    // Main log lines body (no `overflow_hidden` clipping!).
    let mut body = div()
        .flex()
        .flex_col()
        .min_w_full()
        .p(px(8.0))
        .gap(px(1.0))
        .font_family(mono_font);

    for line in filtered.iter().skip(start_idx).take(MAX_LOG_LINES) {
        let effective_lvl = line.effective_level();
        let badge_color = level_color(effective_lvl, theme);
        let text_color = if effective_lvl == LogLevel::Error {
            theme.log_error
        } else if line.is_continuation {
            theme.text_secondary
        } else {
            theme.text_primary
        };

        let row_bg = if line.level == LogLevel::Error {
            rgba(0xf0717812)
        } else if line.level == LogLevel::Warn {
            rgba(0xe5b56710)
        } else {
            rgba(0x00000000)
        };

        let mut row = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(10.0))
            .px(px(6.0))
            .py(px(2.0))
            .bg(row_bg)
            .text_xs()
            .when(!options.wrap_lines, |el| el.whitespace_nowrap())
            .child(
                div()
                    .w(px(46.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(line.line_number.to_string())),
            );

        if line.is_continuation {
            // Stack-trace visual indentation + colored vertical continuation guide.
            row = row
                .child(
                    div()
                        .w(px(48.0))
                        .flex_shrink_0()
                        .pl(px(14.0))
                        .border_l_2()
                        .border_color(badge_color)
                        .text_color(badge_color)
                        .child("↳"),
                )
                .child(div().pl(px(12.0)).child(render_log_line_content(
                    line,
                    text_color,
                    options.wrap_lines,
                    options.structured_json,
                    theme,
                )));
        } else {
            row = row
                .child(
                    div()
                        .w(px(48.0))
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(badge_color)
                        .child(SharedString::from(line.level.label())),
                )
                .child(render_log_line_content(
                    line,
                    text_color,
                    options.wrap_lines,
                    options.structured_json,
                    theme,
                ));
        }

        body = body.child(row);
    }

    if total_filtered == 0 {
        body = body.child(
            div()
                .px(px(8.0))
                .py(px(12.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child("No log lines match the active filters."),
        );
    }

    if total_pages > 1 {
        body = body.child(
            div()
                .mt(px(8.0))
                .px(px(6.0))
                .py(px(4.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(format!(
                    "Showing lines {}–{} of {total_filtered} matching lines{}",
                    start_idx + 1,
                    end_idx,
                    if options.log_follow {
                        " (tailing latest)"
                    } else {
                        ""
                    }
                ))),
        );
    }

    let mut scroll = div()
        .id("log-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll();
    if !options.wrap_lines {
        scroll = scroll.overflow_x_scroll();
    }
    scroll = scroll.child(body);

    let mut root = div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(level_bar)
        .child(query_bar);

    if let Some(err) = filter_error {
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(4.0))
                .bg(theme.bg_elevated)
                .border_b_1()
                .border_color(theme.error)
                .text_xs()
                .text_color(theme.error)
                .child(SharedString::from(err)),
        );
    }

    if let Some(minimap) = minimap_bar {
        root = root.child(minimap);
    }

    root.child(scroll).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_filter_converts_to_level_mask() {
        assert!(legacy_filter_to_mask(None).is_all());
        assert!(legacy_filter_to_mask(Some("ALL")).is_all());
        let err = legacy_filter_to_mask(Some("ERROR"));
        assert!(err.contains(LogLevel::Error));
        assert!(!err.contains(LogLevel::Warn));
    }

    #[test]
    fn ansi_colors_map_cleanly() {
        let theme = Theme::dark();
        assert_eq!(ansi_color_to_rgba(AnsiColor::Red, &theme), theme.log_error);
        assert_eq!(
            ansi_color_to_rgba(AnsiColor::Rgb(0x12, 0x34, 0x56), &theme),
            rgb(0x123456)
        );
        // 256-color grayscale ramp shouldn't panic at boundaries.
        let _ = ansi_color_to_rgba(AnsiColor::Indexed(16), &theme);
        let _ = ansi_color_to_rgba(AnsiColor::Indexed(231), &theme);
        let _ = ansi_color_to_rgba(AnsiColor::Indexed(232), &theme);
        let _ = ansi_color_to_rgba(AnsiColor::Indexed(255), &theme);
    }
}
