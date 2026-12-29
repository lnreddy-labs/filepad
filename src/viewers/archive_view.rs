use crate::document::Document;
use crate::formats::archive::{
    ArchiveEntry, ArchiveListing, ArchiveSortBy, filter_archive_entries, list_archive_entries,
    sort_archive_entries,
};
use crate::theme::{Theme, font_family_fallback};
use gpui::{
    AnyElement, ClickEvent, FontWeight, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::*, px,
};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::rc::Rc;

const FALLBACK_ARCHIVE_PAGE_LIMIT: usize = 1_000;

/// Sort column selector for the archive explorer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArchiveViewSort {
    #[default]
    Name,
    Size,
    Ratio,
}

impl ArchiveViewSort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Size => "Size",
            Self::Ratio => "Ratio",
        }
    }
}

/// Filter, sort, and font options for [`render_archive_view_ex`].
#[derive(Debug, Clone)]
pub struct ArchiveViewOptions<'a> {
    pub query: &'a str,
    pub sort_by: ArchiveViewSort,
    pub sort_asc: bool,
    pub font_family: Option<&'a str>,
}

impl Default for ArchiveViewOptions<'static> {
    fn default() -> Self {
        Self {
            query: "",
            sort_by: ArchiveViewSort::Name,
            sort_asc: true,
            font_family: None,
        }
    }
}

pub type ArchiveClickCb = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type ArchiveEntryCb = Box<dyn Fn(String, &mut gpui::Window, &mut gpui::App)>;
pub type ArchiveSortCb = Box<dyn Fn(ArchiveViewSort, bool, &mut gpui::Window, &mut gpui::App)>;

/// Interactive callbacks for [`render_archive_view_ex`].
pub struct ArchiveViewCallbacks {
    pub on_open_entry: ArchiveEntryCb,
    pub on_extract_entry: ArchiveEntryCb,
    pub on_extract_all: ArchiveClickCb,
    pub on_sort: ArchiveSortCb,
    pub on_focus_filter: ArchiveClickCb,
    pub on_clear_filter: ArchiveClickCb,
}

impl Default for ArchiveViewCallbacks {
    fn default() -> Self {
        Self {
            on_open_entry: Box::new(|_, _, _| {}),
            on_extract_entry: Box::new(|_, _, _| {}),
            on_extract_all: Box::new(|_, _, _| {}),
            on_sort: Box::new(|_, _, _, _| {}),
            on_focus_filter: Box::new(|_, _, _| {}),
            on_clear_filter: Box::new(|_, _, _| {}),
        }
    }
}

fn entry_compression_ratio(entry: &ArchiveEntry) -> Option<f64> {
    if entry.is_dir || entry.uncompressed_size == 0 {
        None
    } else {
        Some((entry.compressed_size as f64 / entry.uncompressed_size as f64) * 100.0)
    }
}

fn sort_entries_by_view_sort(
    entries: &mut [ArchiveEntry],
    sort_by: ArchiveViewSort,
    ascending: bool,
) {
    match sort_by {
        ArchiveViewSort::Name => sort_archive_entries(entries, ArchiveSortBy::Name, ascending),
        ArchiveViewSort::Size => {
            sort_archive_entries(entries, ArchiveSortBy::UncompressedSize, ascending)
        }
        ArchiveViewSort::Ratio => {
            entries.sort_by(|a, b| {
                // Keep directories grouped first, consistent with ArchiveSortBy.
                match (a.is_dir, b.is_dir) {
                    (true, false) => return Ordering::Less,
                    (false, true) => return Ordering::Greater,
                    _ => {}
                }
                let ra = entry_compression_ratio(a).unwrap_or(f64::INFINITY);
                let rb = entry_compression_ratio(b).unwrap_or(f64::INFINITY);
                let ord = ra
                    .partial_cmp(&rb)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| a.name.cmp(&b.name));
                if ascending { ord } else { ord.reverse() }
            });
        }
    }
}

/// Legacy backwards-compatible archive viewer entry point.
/// Supports ZIP, TAR, TAR.GZ, TAR.ZST, GZIP, and ZSTD automatically.
pub fn render_archive_view<FOpen>(doc: &Document, theme: &Theme, on_open_entry: FOpen) -> AnyElement
where
    FOpen: Fn(String, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let cb = ArchiveViewCallbacks {
        on_open_entry: Box::new(on_open_entry),
        ..Default::default()
    };
    render_archive_view_ex(doc, None, theme, ArchiveViewOptions::default(), cb)
}

/// Full-featured archive explorer accepting a cached [`ArchiveListing`] (zero per-frame disk I/O),
/// accurate totals, format badge, search filter, Name/Size/Ratio sort chips, Extract All,
/// and per-entry Open + Extract actions.
pub fn render_archive_view_ex(
    doc: &Document,
    cached_listing: Option<&ArchiveListing>,
    theme: &Theme,
    opts: ArchiveViewOptions<'_>,
    cb: ArchiveViewCallbacks,
) -> AnyElement {
    let mono_font = SharedString::from(font_family_fallback(opts.font_family.unwrap_or("")));

    let listing: Cow<'_, ArchiveListing> = match cached_listing {
        Some(cached) => Cow::Borrowed(cached),
        None => {
            let Some(path) = doc.path.as_deref() else {
                return div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .bg(theme.bg_surface)
                    .text_sm()
                    .text_color(theme.text_muted)
                    .child("No archive path available.")
                    .into_any_element();
            };
            match list_archive_entries(path, 0, FALLBACK_ARCHIVE_PAGE_LIMIT) {
                Ok(l) => Cow::Owned(l),
                Err(err) => {
                    return div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .p(px(20.0))
                        .bg(theme.bg_surface)
                        .text_sm()
                        .text_color(theme.error)
                        .child(SharedString::from(format!("Failed to read archive: {err}")))
                        .into_any_element();
                }
            }
        }
    };

    let overall_ratio = if listing.total_uncompressed > 0 {
        format!(
            "{:.0}%",
            (listing.total_compressed as f64 / listing.total_uncompressed as f64) * 100.0
        )
    } else {
        "—".to_string()
    };

    let entries_label = if listing.truncated {
        format!(
            "{} / {} entries",
            listing.entries.len(),
            listing.total_entries
        )
    } else {
        format!("{} entries", listing.total_entries)
    };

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
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .text_xs()
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(theme.bg_badge)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_accent)
                        .child(SharedString::from(listing.format.label())),
                )
                .child(
                    div()
                        .text_color(theme.text_primary)
                        .child(SharedString::from(entries_label)),
                )
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(SharedString::from(format!(
                            "{} → {} ({overall_ratio})",
                            Document::format_size_u64(listing.total_uncompressed),
                            Document::format_size_u64(listing.total_compressed),
                        ))),
                ),
        )
        .child(
            div()
                .id("archive-extract-all-btn")
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(4.0))
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .bg(theme.bg_input)
                .border_1()
                .border_color(theme.border_subtle)
                .text_color(theme.text_primary)
                .cursor_pointer()
                .hover(|s| s.border_color(theme.border_focus))
                .on_click(cb.on_extract_all)
                .child("Extract All"),
        );

    let filtering = !opts.query.trim().is_empty();
    let mut filter_pill = div()
        .id("archive-filter-pill")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_1()
        .max_w(px(320.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if filtering {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .text_xs()
        .cursor_pointer()
        .on_click(cb.on_focus_filter)
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(if filtering {
                    theme.text_primary
                } else {
                    theme.text_muted
                })
                .child(SharedString::from(if filtering {
                    format!("Filter: {}", opts.query)
                } else {
                    "Filter archive entries...".to_string()
                })),
        );
    if filtering {
        filter_pill = filter_pill.child(
            div()
                .id("archive-filter-clear")
                .px(px(4.0))
                .rounded(px(3.0))
                .text_color(theme.text_muted)
                .hover(|s| s.bg(theme.hover_bg).text_color(theme.text_primary))
                .on_click(cb.on_clear_filter)
                .child("×"),
        );
    }

    let on_sort = Rc::new(cb.on_sort);
    let mut sort_chips = div().flex().flex_row().items_center().gap(px(5.0));
    for col in [
        ArchiveViewSort::Name,
        ArchiveViewSort::Size,
        ArchiveViewSort::Ratio,
    ] {
        let is_active = opts.sort_by == col;
        let next_asc = if is_active { !opts.sort_asc } else { true };
        let label = if is_active {
            format!("{} {}", col.label(), if opts.sort_asc { "↑" } else { "↓" })
        } else {
            col.label().to_string()
        };
        let sort_cb = on_sort.clone();
        sort_chips = sort_chips.child(
            div()
                .id(SharedString::from(format!("archive-sort-{}", col.label())))
                .px(px(7.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    theme.accent
                } else {
                    theme.border_subtle
                })
                .bg(if is_active {
                    theme.bg_badge
                } else {
                    theme.bg_input
                })
                .text_color(if is_active {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .cursor_pointer()
                .on_click(move |_ev, window, cx| {
                    sort_cb(col, next_asc, window, cx);
                })
                .child(SharedString::from(label)),
        );
    }

    let subtoolbar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(5.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border_subtle)
        .child(filter_pill)
        .child(sort_chips);

    let col_header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(6.0))
        .bg(theme.bg_toolbar)
        .border_b_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.text_muted)
        .child(div().flex_1().child("Entry"))
        .child(div().w(px(90.0)).flex_shrink_0().child("Uncompressed"))
        .child(div().w(px(90.0)).flex_shrink_0().child("Compressed"))
        .child(div().w(px(54.0)).flex_shrink_0().child("Ratio"))
        .child(div().w(px(116.0)).flex_shrink_0().child("Actions"));

    let mut visible = filter_archive_entries(&listing.entries, opts.query);
    sort_entries_by_view_sort(&mut visible, opts.sort_by, opts.sort_asc);

    let on_open_entry = Rc::new(cb.on_open_entry);
    let on_extract_entry = Rc::new(cb.on_extract_entry);

    let mut body = div().flex().flex_col().w_full().font_family(mono_font);

    if visible.is_empty() {
        body = body.child(
            div()
                .p(px(16.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(SharedString::from(if filtering {
                    format!("No entries match \"{}\".", opts.query)
                } else {
                    "Archive contains no entries.".to_string()
                })),
        );
    }

    for (idx, entry) in visible.into_iter().enumerate() {
        let ratio = entry_compression_ratio(&entry)
            .map(|r| format!("{r:.0}%"))
            .unwrap_or_else(|| "—".to_string());

        let bg = if idx % 2 == 0 {
            theme.bg_surface
        } else {
            theme.bg_app
        };

        let prefix = if entry.is_dir {
            "[dir] "
        } else if entry.is_symlink {
            "[link] "
        } else {
            ""
        };

        let mut actions_cell = div()
            .w(px(116.0))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0));

        if !entry.is_dir {
            let open_cb = on_open_entry.clone();
            let open_name = entry.name.clone();
            let extract_cb = on_extract_entry.clone();
            let extract_name = entry.name.clone();

            actions_cell = actions_cell
                .child(
                    div()
                        .id(SharedString::from(format!("arch-open-{idx}")))
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(3.0))
                        .bg(theme.bg_input)
                        .border_1()
                        .border_color(theme.border_subtle)
                        .text_color(theme.text_accent)
                        .cursor_pointer()
                        .hover(|s| s.border_color(theme.border_focus))
                        .on_click(move |_ev, window, cx| {
                            open_cb(open_name.clone(), window, cx);
                        })
                        .child("Open"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("arch-ext-{idx}")))
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(3.0))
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
                            extract_cb(extract_name.clone(), window, cx);
                        })
                        .child("Extract"),
                );
        }

        let row = div()
            .id(SharedString::from(format!("archive-entry-{idx}")))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(5.0))
            .bg(bg)
            .border_b_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .hover(|s| s.bg(theme.hover_bg))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(if entry.is_dir {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    })
                    .child(SharedString::from(format!("{prefix}{}", entry.name))),
            )
            .child(
                div()
                    .w(px(90.0))
                    .flex_shrink_0()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(if entry.is_dir {
                        "—".to_string()
                    } else {
                        Document::format_size_u64(entry.uncompressed_size)
                    })),
            )
            .child(
                div()
                    .w(px(90.0))
                    .flex_shrink_0()
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(if entry.is_dir {
                        "—".to_string()
                    } else {
                        Document::format_size_u64(entry.compressed_size)
                    })),
            )
            .child(
                div()
                    .w(px(54.0))
                    .flex_shrink_0()
                    .text_color(theme.text_muted)
                    .child(SharedString::from(ratio)),
            )
            .child(actions_cell);

        body = body.child(row);
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .bg(theme.bg_surface)
        .child(header)
        .child(subtoolbar)
        .child(col_header)
        .child(
            div()
                .id("archive-entries-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .overflow_x_scroll()
                .child(body),
        )
        .into_any_element()
}
