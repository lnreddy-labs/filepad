use crate::theme::Theme;
use gpui::{
    AnyElement, ClickEvent, IntoElement, ParentElement, SharedString, Styled, div, prelude::*, px,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type SidebarClickAction = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App)>;
pub type SidebarPathAction = Box<dyn Fn(PathBuf, &mut gpui::Window, &mut gpui::App)>;

/// Flattened row in the collapsible folder sidebar tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarTreeNode {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
    pub child_count: usize,
}

/// Optional Phase 0–3 sidebar state (collapsed folders + quick filename filter input).
#[derive(Debug, Clone, Default)]
pub struct SidebarState<'a> {
    pub collapsed_dirs: Option<&'a HashSet<PathBuf>>,
    pub filter_query: &'a str,
    pub filter_cursor: usize,
    pub filter_focused: bool,
}

/// Optional Phase 0–3 sidebar callbacks (folder collapse toggle, Open Folder, Refresh, filter focus/clear).
#[derive(Default)]
pub struct SidebarExtraCallbacks {
    pub on_toggle_dir: Option<SidebarPathAction>,
    pub on_open_folder: Option<SidebarClickAction>,
    pub on_refresh: Option<SidebarClickAction>,
    pub on_focus_filter: Option<SidebarClickAction>,
    pub on_clear_filter: Option<SidebarClickAction>,
}

#[derive(Default)]
struct DirNode {
    path: PathBuf,
    subdirs: BTreeMap<String, DirNode>,
    files: Vec<(String, PathBuf)>,
}

impl DirNode {
    fn total_files(&self) -> usize {
        self.files.len()
            + self
                .subdirs
                .values()
                .map(DirNode::total_files)
                .sum::<usize>()
    }

    fn flatten(
        &self,
        depth: usize,
        collapsed: &HashSet<PathBuf>,
        force_expand: bool,
        out: &mut Vec<SidebarTreeNode>,
    ) {
        // Directories first (sorted case-insensitively by key)
        let mut dir_entries: Vec<(&String, &DirNode)> = self.subdirs.iter().collect();
        dir_entries.sort_by(|a, b| {
            a.0.to_ascii_lowercase()
                .cmp(&b.0.to_ascii_lowercase())
                .then_with(|| a.0.cmp(b.0))
        });

        for (dir_name, child_dir) in dir_entries {
            let count = child_dir.total_files();
            let is_collapsed = !force_expand && collapsed.contains(&child_dir.path);
            out.push(SidebarTreeNode {
                path: child_dir.path.clone(),
                name: dir_name.clone(),
                is_dir: true,
                depth,
                child_count: count,
            });
            if !is_collapsed {
                child_dir.flatten(depth + 1, collapsed, force_expand, out);
            }
        }

        // Files second (sorted case-insensitively)
        let mut files = self.files.clone();
        files.sort_by(|a, b| {
            a.0.to_ascii_lowercase()
                .cmp(&b.0.to_ascii_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });
        for (name, path) in files {
            out.push(SidebarTreeNode {
                path,
                name,
                is_dir: false,
                depth,
                child_count: 0,
            });
        }
    }
}

/// Build a sorted, depth-annotated collapsible folder tree from a flat file list.
/// When `filter_query` is non-empty, matching files and their ancestor directories are auto-expanded.
pub fn build_sidebar_tree(
    root: Option<&Path>,
    files: &[PathBuf],
    collapsed_dirs: &HashSet<PathBuf>,
    filter_query: &str,
) -> Vec<SidebarTreeNode> {
    let q = filter_query.trim().to_ascii_lowercase();
    let filtering = !q.is_empty();

    let mut tree_root = DirNode {
        path: root.map(Path::to_path_buf).unwrap_or_default(),
        ..DirNode::default()
    };

    for path in files {
        let rel = root
            .and_then(|r| path.strip_prefix(r).ok())
            .unwrap_or(path.as_path());
        if filtering {
            let rel_str = rel.to_string_lossy().to_ascii_lowercase();
            let fname_str = path
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !rel_str.contains(&q) && !fname_str.contains(&q) {
                continue;
            }
        }

        let components: Vec<String> = rel
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();

        if components.is_empty() {
            continue;
        }

        let mut cursor = &mut tree_root;
        let mut accum_path = root.map(Path::to_path_buf).unwrap_or_default();
        for dir_seg in &components[..components.len().saturating_sub(1)] {
            accum_path = accum_path.join(dir_seg);
            let dir_path = accum_path.clone();
            cursor = cursor
                .subdirs
                .entry(dir_seg.clone())
                .or_insert_with(|| DirNode {
                    path: dir_path,
                    ..DirNode::default()
                });
        }
        let file_name = components
            .last()
            .cloned()
            .unwrap_or_else(|| path.display().to_string());
        cursor.files.push((file_name, path.clone()));
    }

    let mut out = Vec::new();
    tree_root.flatten(0, collapsed_dirs, filtering, &mut out);
    out
}

fn split_at_char(text: &str, char_idx: usize) -> (String, String) {
    let chars: Vec<char> = text.chars().collect();
    let idx = char_idx.min(chars.len());
    (chars[..idx].iter().collect(), chars[idx..].iter().collect())
}

/// Backwards-compatible file sidebar entry point.
pub fn render_sidebar<FOpen, FClose>(
    root: Option<&Path>,
    files: &[PathBuf],
    active_path: Option<&Path>,
    theme: &Theme,
    on_open: FOpen,
    on_close: FClose,
) -> AnyElement
where
    FOpen: Fn(PathBuf, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    render_sidebar_ex(
        root,
        files,
        active_path,
        SidebarState::default(),
        theme,
        on_open,
        on_close,
        SidebarExtraCallbacks::default(),
    )
}

/// Full Phase 0–3 collapsible folder tree sidebar with explicit "Open Folder" button,
/// quick filename filter input, and Refresh button.
#[allow(clippy::too_many_arguments)]
pub fn render_sidebar_ex<FOpen, FClose>(
    root: Option<&Path>,
    files: &[PathBuf],
    active_path: Option<&Path>,
    state: SidebarState<'_>,
    theme: &Theme,
    on_open: FOpen,
    on_close: FClose,
    extra_cb: SidebarExtraCallbacks,
) -> AnyElement
where
    FOpen: Fn(PathBuf, &mut gpui::Window, &mut gpui::App) + 'static,
    FClose: Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
{
    let header_title = root
        .and_then(|r| r.file_name())
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Files");

    let empty_collapsed = HashSet::new();
    let collapsed_ref = state.collapsed_dirs.unwrap_or(&empty_collapsed);
    let nodes = build_sidebar_tree(root, files, collapsed_ref, state.filter_query);

    let on_open = Rc::new(on_open);
    let on_toggle_dir = extra_cb.on_toggle_dir.map(Rc::new);

    let mut list = div()
        .id("sidebar-file-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .py(px(4.0));

    if nodes.is_empty() {
        let msg = if !state.filter_query.trim().is_empty() {
            "No matching files"
        } else {
            "No files found"
        };
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .text_xs()
                .text_color(theme.text_muted)
                .child(msg),
        );
    } else {
        for (idx, node) in nodes.into_iter().enumerate() {
            let indent_px = 10.0 + (node.depth as f32) * 14.0;
            if node.is_dir {
                let is_collapsed =
                    state.filter_query.trim().is_empty() && collapsed_ref.contains(&node.path);
                let chevron = if is_collapsed { "▸" } else { "▾" };
                let dir_path = node.path.clone();
                let toggle_cb = on_toggle_dir.clone();
                let mut row = div()
                    .id(SharedString::from(format!("sidebar-dir-{idx}")))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .w_full()
                    .pl(px(indent_px))
                    .pr(px(10.0))
                    .py(px(4.0))
                    .bg(theme.bg_surface)
                    .hover(|s| s.bg(theme.hover_bg))
                    .cursor_pointer();
                if let Some(cb) = toggle_cb {
                    row = row.on_click(move |_ev, window, cx| {
                        cb(dir_path.clone(), window, cx);
                    });
                }
                row = row
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .w(px(10.0))
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.text_muted)
                                    .child(chevron),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_xs()
                                    .text_color(theme.text_secondary)
                                    .child(SharedString::from(node.name)),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(theme.text_muted)
                            .child(SharedString::from(node.child_count.to_string())),
                    );
                list = list.child(row);
            } else {
                let is_active = active_path == Some(node.path.as_path());
                let path_clone = node.path.clone();
                let handler = on_open.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("sidebar-file-{idx}")))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .w_full()
                        .pl(px(indent_px + 10.0))
                        .pr(px(10.0))
                        .py(px(3.5))
                        .bg(if is_active {
                            theme.bg_elevated
                        } else {
                            theme.bg_surface
                        })
                        .border_l_2()
                        .border_color(if is_active {
                            theme.accent
                        } else {
                            theme.bg_surface
                        })
                        .cursor_pointer()
                        .hover(|s| if is_active { s } else { s.bg(theme.hover_bg) })
                        .on_click(move |_ev, window, cx| {
                            handler(path_clone.clone(), window, cx);
                        })
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_xs()
                                .text_color(if is_active {
                                    theme.text_primary
                                } else {
                                    theme.text_secondary
                                })
                                .child(SharedString::from(node.name)),
                        ),
                );
            }
        }
    }

    // Quick filename filter bar
    let caret = || {
        div()
            .w(px(1.5))
            .h(px(12.0))
            .flex_shrink_0()
            .bg(theme.caret_color)
    };
    let filter_content = if state.filter_query.is_empty() {
        let mut r = div().flex().flex_row().items_center().flex_1().min_w_0();
        if state.filter_focused {
            r = r.child(caret());
        }
        r.child(
            div()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Filter files…"),
        )
    } else {
        let (before, after) = split_at_char(state.filter_query, state.filter_cursor);
        let mut r = div()
            .flex()
            .flex_row()
            .items_center()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_xs()
            .text_color(theme.text_primary);
        if !before.is_empty() {
            r = r.child(SharedString::from(before));
        }
        if state.filter_focused {
            r = r.child(caret());
        }
        if !after.is_empty() {
            r = r.child(SharedString::from(after));
        }
        r
    };

    let on_focus_filter = extra_cb.on_focus_filter;
    let on_clear_filter = extra_cb.on_clear_filter;
    let mut filter_box = div()
        .id("sidebar-filter-input")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(4.0))
        .bg(theme.bg_input)
        .border_1()
        .border_color(if state.filter_focused {
            theme.border_focus
        } else {
            theme.border_subtle
        })
        .overflow_hidden()
        .cursor_text()
        .child(filter_content);

    if let Some(cb) = on_focus_filter {
        filter_box = filter_box.on_click(move |ev, window, cx| cb(ev, window, cx));
    }
    if !state.filter_query.is_empty()
        && let Some(cb) = on_clear_filter
    {
        filter_box = filter_box.child(
            div()
                .id("sidebar-filter-clear")
                .px(px(3.0))
                .text_xs()
                .text_color(theme.text_muted)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.text_primary))
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    cb(ev, window, cx);
                })
                .child("×"),
        );
    }

    let open_folder_btn = {
        let base = div()
            .id("sidebar-open-folder")
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(3.0))
            .bg(theme.bg_input)
            .border_1()
            .border_color(theme.border_subtle)
            .text_xs()
            .text_color(theme.text_secondary)
            .whitespace_nowrap();
        if let Some(cb) = extra_cb.on_open_folder {
            base.cursor_pointer()
                .hover(|s| {
                    s.border_color(theme.border_focus)
                        .text_color(theme.text_primary)
                })
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child("Open Folder")
        } else {
            base.opacity(0.65).child("Open Folder")
        }
    };

    let refresh_btn = {
        let base = div()
            .id("sidebar-refresh")
            .px(px(4.0))
            .py(px(1.0))
            .rounded(px(3.0))
            .text_xs()
            .text_color(theme.text_muted);
        if let Some(cb) = extra_cb.on_refresh {
            base.cursor_pointer()
                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                .on_click(move |ev, window, cx| cb(ev, window, cx))
                .child("↻")
        } else {
            base.opacity(0.6).child("↻")
        }
    };

    div()
        .id("file-sidebar")
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(236.0))
        .h_full()
        .bg(theme.bg_surface)
        .border_r_1()
        .border_color(theme.border_subtle)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(4.0))
                .h(px(30.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(theme.text_secondary)
                        .child(SharedString::from(header_title.to_string())),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_shrink_0()
                        .gap(px(3.0))
                        .child(open_folder_btn)
                        .child(refresh_btn)
                        .child(
                            div()
                                .id("sidebar-close")
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .text_xs()
                                .text_color(theme.text_muted)
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.bg_elevated).text_color(theme.text_primary))
                                .on_click(on_close)
                                .child("×"),
                        ),
                ),
        )
        .child(
            div()
                .px(px(8.0))
                .py(px(6.0))
                .border_b_1()
                .border_color(theme.border_subtle)
                .child(filter_box),
        )
        .child(list)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_nested_collapsible_and_filterable_tree() {
        let root = Path::new("/proj");
        let files = vec![
            PathBuf::from("/proj/Cargo.toml"),
            PathBuf::from("/proj/src/main.rs"),
            PathBuf::from("/proj/src/ui/sidebar.rs"),
            PathBuf::from("/proj/src/ui/toolbar.rs"),
        ];

        let expanded = build_sidebar_tree(Some(root), &files, &HashSet::new(), "");
        // Order: src/ (depth 0), ui/ (depth 1), sidebar.rs (depth 2), toolbar.rs (depth 2), main.rs (depth 1), Cargo.toml (depth 0)
        assert_eq!(expanded.len(), 6);
        assert!(expanded[0].is_dir && expanded[0].name == "src" && expanded[0].depth == 0);
        assert_eq!(expanded[0].child_count, 3);
        assert!(expanded[1].is_dir && expanded[1].name == "ui" && expanded[1].depth == 1);
        assert!(!expanded[2].is_dir && expanded[2].name == "sidebar.rs" && expanded[2].depth == 2);
        assert!(!expanded[5].is_dir && expanded[5].name == "Cargo.toml" && expanded[5].depth == 0);

        // Collapsing /proj/src hides all children under src
        let mut collapsed = HashSet::new();
        collapsed.insert(PathBuf::from("/proj/src"));
        let folded = build_sidebar_tree(Some(root), &files, &collapsed, "");
        assert_eq!(folded.len(), 2);
        assert_eq!(folded[0].name, "src");
        assert_eq!(folded[1].name, "Cargo.toml");

        // Filtering auto-expands collapsed directories to reveal matches
        let filtered = build_sidebar_tree(Some(root), &files, &collapsed, "side");
        assert_eq!(filtered.len(), 3);
        assert_eq!(filtered[0].name, "src");
        assert_eq!(filtered[1].name, "ui");
        assert_eq!(filtered[2].name, "sidebar.rs");
    }
}
