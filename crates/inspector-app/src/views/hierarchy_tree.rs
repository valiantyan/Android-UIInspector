use crate::state::{InspectorApp, TreeQuickFilter};
use crate::views::glass_chrome::{glass_empty_state, glass_icon_btn};
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassType, glass_chip};
use crate::views::{panel_frame, window_kind_style};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, Role, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, div, px,
    rgba, uniform_list,
};
use gpui_component::Sizable as _;
use gpui_component::input::Input;
use gpui_component::scroll::{ScrollableElement as _, ScrollbarAxis};
use inspector_protocol::{NodeKind, UiNode, WindowKind};
use std::collections::HashSet;
use std::sync::Arc;

const TREE_ROW_HEIGHT: f32 = 26.0;

#[derive(Debug, Clone)]
pub(crate) enum TreeRowItem {
    WindowHeader {
        w_idx: usize,
        root_id: u64,
        kind: WindowKind,
        title: String,
        fqcn: String,
    },
    Node {
        node_id: u64,
        depth: usize,
        simple_name: String,
        res_id_name: Option<String>,
        fragment_name: Option<String>,
        text_preview: Option<String>,
        kind: NodeKind,
        visible: bool,
        has_children: bool,
        collapsed: bool,
        is_direct_match: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TreeCacheKey {
    snapshot_gen: u64,
    collapsed_gen: u64,
    query: String,
    compact_system: bool,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    selected_wrapper_id: Option<u64>,
}

#[derive(Default)]
pub(crate) struct CachedTreeModel {
    key: Option<TreeCacheKey>,
    rows: Arc<Vec<TreeRowItem>>,
    match_count: usize,
    widest_idx: Option<usize>,
    node_id_to_row_idx: std::collections::HashMap<u64, usize>,
}

struct FlatRow<'a> {
    node: &'a UiNode,
    depth: usize,
    has_children: bool,
    collapsed: bool,
    is_direct_match: bool,
}

fn compute_selected_wrapper_id(app: &InspectorApp) -> Option<u64> {
    if !app.compact_system_tree {
        return None;
    }
    let sel = app.selected_node_id?;
    let snap = app.snapshot.as_ref()?;
    if let Some(idx) = &app.snapshot_index {
        let win_idx = idx.window_idx(sel)?;
        let content_id = idx.android_content_id(win_idx)?;
        if !idx.is_descendant_of(content_id, sel) {
            return Some(sel);
        }
        return None;
    }
    snap.windows
        .iter()
        .any(|win| {
            find_android_content(&win.root).is_some_and(|content| {
                content.find_node(sel).is_none() && win.root.find_node(sel).is_some()
            })
        })
        .then_some(sel)
}

fn current_tree_cache_key(app: &InspectorApp, query: String) -> TreeCacheKey {
    TreeCacheKey {
        snapshot_gen: app.snapshot_gen,
        collapsed_gen: app.collapsed_gen,
        query,
        compact_system: app.compact_system_tree,
        hide_invisible: app.hide_invisible_nodes,
        quick_filter: app.tree_quick_filter,
        selected_wrapper_id: compute_selected_wrapper_id(app),
    }
}

fn ensure_tree_model(app: &mut InspectorApp) -> (Arc<Vec<TreeRowItem>>, usize) {
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let next_key = current_tree_cache_key(app, query.clone());

    if app.cached_tree.key.as_ref() == Some(&next_key) {
        return (app.cached_tree.rows.clone(), app.cached_tree.match_count);
    }

    let mut items: Vec<TreeRowItem> = Vec::new();
    let mut node_id_to_row_idx = std::collections::HashMap::new();
    let mut match_count = 0usize;
    let mut widest_idx = None;
    let mut widest_score = 0usize;
    let filtering = app.is_tree_filtering();

    if let Some(snap) = &app.snapshot {
        for (w_idx, win) in snap.windows.iter().enumerate() {
            let root =
                effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
            let mut rows = Vec::new();
            collect_window_rows_filtered(
                root,
                &app.collapsed_nodes,
                &query,
                app.hide_invisible_nodes,
                app.tree_quick_filter,
                &mut rows,
            );
            if filtering && rows.is_empty() {
                continue;
            }
            if filtering {
                match_count += rows.iter().filter(|r| r.is_direct_match).count();
            }
            items.push(TreeRowItem::WindowHeader {
                w_idx,
                root_id: root.node_id,
                kind: win.kind,
                title: win.title.clone(),
                fqcn: inspector_source::normalize_fqcn(&win.title),
            });
            for r in rows {
                let row_ix = items.len();
                let score = r.depth * 2
                    + r.node.simple_name.len()
                    + r.node.res_id_name.as_deref().map_or(0, |s| s.len() + 6)
                    + r.node.fragment_name.as_deref().map_or(0, |s| s.len() + 12)
                    + r.node.text_preview.as_deref().map_or(0, |s| s.len() + 4)
                    + 12;
                if score > widest_score {
                    widest_score = score;
                    widest_idx = Some(row_ix);
                }
                node_id_to_row_idx.insert(r.node.node_id, row_ix);
                items.push(TreeRowItem::Node {
                    node_id: r.node.node_id,
                    depth: r.depth,
                    simple_name: r.node.simple_name.clone(),
                    res_id_name: r.node.res_id_name.clone(),
                    fragment_name: r.node.fragment_name.clone(),
                    text_preview: r.node.text_preview.clone(),
                    kind: r.node.kind,
                    visible: r.node.visible,
                    has_children: r.has_children,
                    collapsed: r.collapsed,
                    is_direct_match: r.is_direct_match,
                });
            }
        }
    }

    let arc_items = Arc::new(items);
    app.cached_tree = CachedTreeModel {
        key: Some(next_key),
        rows: arc_items.clone(),
        match_count,
        widest_idx,
        node_id_to_row_idx,
    };
    (arc_items, match_count)
}

/// Returns direct search hit node IDs in display order (used by Cmd+G / Shift+Cmd+G cycling).
pub fn matching_node_ids(app: &InspectorApp) -> Vec<u64> {
    if !app.is_tree_filtering() {
        return Vec::new();
    }
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let key = current_tree_cache_key(app, query.clone());
    if app.cached_tree.key.as_ref() == Some(&key) {
        return app
            .cached_tree
            .rows
            .iter()
            .filter_map(|item| match item {
                TreeRowItem::Node {
                    node_id,
                    is_direct_match: true,
                    ..
                } => Some(*node_id),
                _ => None,
            })
            .collect();
    }
    let mut ids = Vec::new();
    let Some(snap) = &app.snapshot else {
        return ids;
    };
    for win in &snap.windows {
        let root = effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
        let mut rows = Vec::new();
        collect_window_rows_filtered(
            root,
            &app.collapsed_nodes,
            &query,
            app.hide_invisible_nodes,
            app.tree_quick_filter,
            &mut rows,
        );
        ids.extend(
            rows.into_iter()
                .filter(|r| r.is_direct_match)
                .map(|r| r.node.node_id),
        );
    }
    ids
}

/// Returns all currently visible tree node IDs in display order (used by keyboard navigation & canvas sync).
pub fn visible_node_ids(app: &InspectorApp) -> Vec<u64> {
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let key = current_tree_cache_key(app, query.clone());
    if app.cached_tree.key.as_ref() == Some(&key) {
        return app
            .cached_tree
            .rows
            .iter()
            .filter_map(|item| match item {
                TreeRowItem::Node { node_id, .. } => Some(*node_id),
                _ => None,
            })
            .collect();
    }
    let mut ids = Vec::new();
    let Some(snap) = &app.snapshot else {
        return ids;
    };
    for win in &snap.windows {
        let root = effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
        let mut rows = Vec::new();
        collect_window_rows_filtered(
            root,
            &app.collapsed_nodes,
            &query,
            app.hide_invisible_nodes,
            app.tree_quick_filter,
            &mut rows,
        );
        ids.extend(rows.into_iter().map(|r| r.node.node_id));
    }
    ids
}

pub fn has_visible_children(node: &UiNode, hide_invisible: bool) -> bool {
    node.children.iter().any(|c| !hide_invisible || c.visible)
}

pub fn first_visible_child_id(node: &UiNode, hide_invisible: bool) -> Option<u64> {
    node.children
        .iter()
        .find(|c| !hide_invisible || c.visible)
        .map(|c| c.node_id)
}

pub fn visible_parent_id(app: &InspectorApp, node_id: u64) -> Option<u64> {
    let snap = app.snapshot.as_ref()?;
    if let Some(idx) = &app.snapshot_index {
        let pid = idx.parent_id(node_id)?;
        let win_idx = idx.window_idx(node_id)?;
        let win = snap.windows.get(win_idx)?;
        let eff_root =
            effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
        if eff_root.node_id == node_id {
            return None;
        }
        return Some(pid);
    }
    for win in &snap.windows {
        let eff_root =
            effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
        let mut chain = Vec::new();
        if eff_root.collect_ancestors(node_id, &mut chain) {
            return chain.first().copied();
        }
    }
    None
}

fn effective_window_root(root: &UiNode, compact_system: bool, selected_id: Option<u64>) -> &UiNode {
    if !compact_system {
        return root;
    }
    // Skip DecorView..ContentFrameLayout system boilerplate unless user explicitly selected a wrapper
    if let Some(content) = find_android_content(root) {
        if let Some(sel) = selected_id
            && content.find_node(sel).is_none()
            && root.find_node(sel).is_some()
        {
            return root;
        }
        return content;
    }
    root
}

fn find_android_content(node: &UiNode) -> Option<&UiNode> {
    if node.res_id_name.as_deref() == Some("android:content") {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_android_content(c) {
            return Some(found);
        }
    }
    None
}

pub fn render(app: &mut InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let filtering = app.is_tree_filtering();
    let is_truncated = app.snapshot.as_ref().is_some_and(|s| s.truncated);
    let selected_id = app.selected_node_id;
    let has_source = app.has_valid_source_root();

    let (items, match_count) = ensure_tree_model(app);
    let total_rows = items.len();
    let widest_idx = app.cached_tree.widest_idx;

    if app.pending_scroll_to_selected {
        app.pending_scroll_to_selected = false;
        if let Some(sel) = selected_id
            && let Some(&ix) = app.cached_tree.node_id_to_row_idx.get(&sel)
        {
            app.tree_uniform_scroll
                .scroll_to_item(ix, ScrollStrategy::Center);
        }
    }

    let app_entity = cx.entity();
    let hover_entity = app.canvas_hover.clone();
    let dirty_nodes = Arc::clone(&app.dirty_nodes);
    let items_for_list = items.clone();

    let tree_list_el: AnyElement = if filtering && match_count == 0 {
        let empty_title = if !query.is_empty() {
            format!("没有匹配 \"{query}\" 的控件")
        } else {
            "当前快捷筛选下没有匹配的控件".to_string()
        };
        glass_empty_state(p, empty_title, "按 Esc 清除搜索与快捷筛选").into_any_element()
    } else {
        div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .child(
                uniform_list(
                    "hierarchy-scroll",
                    total_rows,
                    move |range, _window, _cx| {
                        range
                            .map(|ix| {
                                let Some(item) = items_for_list.get(ix) else {
                                    return div().h(px(TREE_ROW_HEIGHT)).into_any_element();
                                };
                                match item {
                                    TreeRowItem::WindowHeader {
                                        w_idx,
                                        root_id,
                                        kind,
                                        title,
                                        fqcn,
                                    } => render_window_header(
                                        p,
                                        *w_idx,
                                        *root_id,
                                        *kind,
                                        title,
                                        fqcn,
                                        has_source,
                                        app_entity.clone(),
                                    )
                                    .into_any_element(),
                                    TreeRowItem::Node {
                                        node_id,
                                        depth,
                                        simple_name,
                                        res_id_name,
                                        fragment_name,
                                        text_preview,
                                        kind,
                                        visible,
                                        has_children,
                                        collapsed,
                                        is_direct_match,
                                    } => render_row(
                                        p,
                                        *node_id,
                                        *depth,
                                        simple_name,
                                        res_id_name.as_deref(),
                                        fragment_name.as_deref(),
                                        text_preview.as_deref(),
                                        *kind,
                                        *visible,
                                        *has_children,
                                        *collapsed,
                                        *is_direct_match,
                                        selected_id == Some(*node_id),
                                        dirty_nodes.contains(node_id),
                                        filtering,
                                        app_entity.clone(),
                                        hover_entity.clone(),
                                    )
                                    .into_any_element(),
                                }
                            })
                            .collect::<Vec<_>>()
                    },
                )
                .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                .with_width_from_item(widest_idx)
                .track_scroll(&app.tree_uniform_scroll)
                .size_full()
                .pr_3()
                .pb_3(),
            )
            .scrollbar(&app.tree_uniform_scroll, ScrollbarAxis::Both)
            .into_any_element()
    };

    let breadcrumb_items: Vec<(u64, String)> = app
        .selected_node_id
        .and_then(|id| {
            let snap = app.snapshot.as_ref()?;
            if let Some(idx) = &app.snapshot_index {
                idx.node_path_with_window(snap, id)
            } else {
                snap.node_path_with_window(id)
            }
        })
        .map(|(_, chain)| {
            chain
                .into_iter()
                .rev()
                .map(|n| (n.node_id, n.simple_name.clone()))
                .collect()
        })
        .unwrap_or_default();

    let breadcrumb_bar = (!breadcrumb_items.is_empty()).then(|| {
        let len = breadcrumb_items.len();
        let skip = len.saturating_sub(5);
        div()
            .id("tree-breadcrumb")
            .pt_1p5()
            .border_t_1()
            .border_color(p.divider)
            .flex()
            .items_center()
            .gap_1()
            .overflow_x_scroll()
            .text_xs()
            .children(breadcrumb_items.into_iter().skip(skip).enumerate().map(
                |(idx, (nid, name))| {
                    let is_last = idx + skip + 1 == len;
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children((idx > 0).then(|| div().text_color(p.text_tertiary).child("›")))
                        .child(
                            div()
                                .id(SharedString::from(format!("crumb-{nid}")))
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(if is_last {
                                    p.accent_soft_bg
                                } else {
                                    rgba(0x00000000)
                                })
                                .cursor_pointer()
                                .text_color(if is_last {
                                    p.accent_text
                                } else {
                                    p.text_secondary
                                })
                                .font_weight(if is_last {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .hover(move |s| s.text_color(p.text_primary))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_node(nid, window, cx);
                                }))
                                .child(name),
                        )
                },
            ))
    });

    let hover_for_leave = app.canvas_hover.clone();
    panel_frame(p)
        .size_full()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_1p5()
                .pb_2()
                .border_b_1()
                .border_color(p.divider)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(GlassType::TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("控件树"),
                        )
                        .children(is_truncated.then(|| {
                            div()
                                .id("tree-truncated-badge")
                                .role(Role::Status)
                                .accessibility_id("tree-truncated-badge")
                                .aria_label("节点超 1500 已截断")
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.amber_soft_bg)
                                .border_1()
                                .border_color(p.amber_soft_border)
                                .text_size(px(GlassType::CAPTION))
                                .text_color(p.amber_text)
                                .child("已截断")
                        }))
                        .child(
                            glass_chip(
                                p,
                                "toggle-compact-tree",
                                "精简系统层",
                                app.compact_system_tree,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.compact_system_tree = !this.compact_system_tree;
                                this.source_config.compact_system_tree = this.compact_system_tree;
                                this.save_source_config(cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            glass_chip(
                                p,
                                "toggle-hide-invisible",
                                "仅可见",
                                app.hide_invisible_nodes,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hide_invisible_nodes = !this.hide_invisible_nodes;
                                this.source_config.hide_invisible_nodes = this.hide_invisible_nodes;
                                this.save_source_config(cx);
                                cx.notify();
                            })),
                        )
                        .child(div().w(px(1.0)).h(px(14.0)).mx_0p5().bg(p.divider))
                        .children(
                            [
                                ("filter-custom", "Custom", TreeQuickFilter::Custom),
                                ("filter-compose", "Compose", TreeQuickFilter::Compose),
                                ("filter-zero", "0×0", TreeQuickFilter::ZeroSize),
                            ]
                            .into_iter()
                            .map(|(id, lbl, target)| {
                                glass_chip(p, id, lbl, app.tree_quick_filter == target).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.tree_quick_filter = if this.tree_quick_filter == target
                                        {
                                            TreeQuickFilter::All
                                        } else {
                                            target
                                        };
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .children(filtering.then(|| {
                            let text = format!("{match_count} 项");
                            div()
                                .id("tree-match-count")
                                .role(Role::Status)
                                .accessibility_id("tree-match-count")
                                .aria_label(text.clone())
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.accent_soft_bg)
                                .text_xs()
                                .text_color(p.accent_text)
                                .child(text)
                        }))
                        .child(
                            div()
                                .w(px(196.0))
                                .child(Input::new(&app.tree_search_input).small()),
                        )
                        .children(filtering.then(|| {
                            glass_icon_btn(
                                p,
                                "btn-clear-tree-search",
                                "×",
                                "清除搜索",
                                GlassBtnKind::Secondary,
                                true,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.clear_tree_filter(window, cx);
                                },
                            ))
                        })),
                ),
        )
        .child(
            div()
                .id("hierarchy-scroll-host")
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .on_hover(move |hovered: &bool, _window, cx| {
                    if !*hovered {
                        hover_for_leave.update(cx, |s, cx| {
                            if s.hover_node_id.is_some() {
                                s.hover_node_id = None;
                                cx.notify();
                            }
                        });
                    }
                })
                .child(tree_list_el),
        )
        .children(breadcrumb_bar)
}

#[allow(clippy::too_many_arguments)]
fn render_window_header(
    p: GlassPalette,
    w_idx: usize,
    win_root_id: u64,
    kind: WindowKind,
    title: &str,
    win_fqcn: &str,
    has_source: bool,
    app_entity: gpui::Entity<InspectorApp>,
) -> impl IntoElement {
    let (win_tag, win_bg, win_border, win_fg) = window_kind_style(p, kind);
    let win_fqcn_owned = win_fqcn.to_string();
    let app_for_click = app_entity.clone();
    let app_for_jump = app_entity;
    div()
        .id(SharedString::from(format!("win-hdr-{w_idx}")))
        .h(px(TREE_ROW_HEIGHT))
        .w_full()
        .px_2p5()
        .rounded(px(8.0))
        .bg(p.subcard_bg)
        .border_1()
        .border_color(p.border_hairline)
        .hover(move |s| s.bg(p.subcard_hover).border_color(p.border_strong))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .on_click(move |_, window, cx| {
            app_for_click.update(cx, |this, cx| {
                this.select_node(win_root_id, window, cx);
            });
        })
        .child(
            div()
                .min_w_0()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.accent_text)
                .truncate()
                .child(format!("Window #{} · {title}", w_idx + 1)),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .children(has_source.then(|| {
                    div()
                        .id(SharedString::from(format!("win-jump-{w_idx}")))
                        .px_1p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.accent_soft_bg)
                        .border_1()
                        .border_color(p.accent_soft_border)
                        .hover(move |s| s.bg(p.accent_soft_border))
                        .text_color(p.accent_text)
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            let fqcn = win_fqcn_owned.clone();
                            app_for_jump.update(cx, |this, cx| {
                                this.jump_to_fqcn(&fqcn, win_tag, window, cx);
                            });
                        })
                        .child("↗")
                }))
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(win_bg)
                        .border_1()
                        .border_color(win_border)
                        .text_color(win_fg)
                        .font_weight(FontWeight::MEDIUM)
                        .child(win_tag),
                ),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_row(
    p: GlassPalette,
    node_id: u64,
    depth: usize,
    simple_name: &str,
    res_id_name: Option<&str>,
    fragment_name: Option<&str>,
    text_preview: Option<&str>,
    kind: NodeKind,
    visible: bool,
    has_children: bool,
    collapsed: bool,
    is_direct_match: bool,
    selected: bool,
    dirty: bool,
    searching: bool,
    app_entity: gpui::Entity<InspectorApp>,
    hover_entity: gpui::Entity<crate::state::CanvasHoverState>,
) -> impl IntoElement {
    let indent = (depth as f32) * 12.0;

    let mut label = String::new();
    if selected {
        label.push_str("● ");
    }
    label.push_str(simple_name);
    if let Some(id) = res_id_name {
        label.push_str(&format!("  @id/{id}"));
    }
    if let Some(frag) = fragment_name {
        let short_frag = frag.rsplit('.').next().unwrap_or(frag);
        label.push_str(&format!("  [Fragment:{short_frag}]"));
    }
    if let Some(txt) = text_preview {
        label.push_str(&format!("  \"{txt}\""));
    }

    let special_badge = match kind {
        NodeKind::XmlView => None,
        NodeKind::CustomView => {
            Some(("Custom", p.amber_soft_bg, p.amber_soft_border, p.amber_text))
        }
        NodeKind::ComposeNode => Some((
            "Compose",
            p.green_soft_bg,
            p.green_soft_border,
            p.green_text,
        )),
    };

    let row_id = SharedString::from(format!("tree-node-{node_id}"));
    let app_for_select = app_entity.clone();
    let app_for_toggle = app_entity;
    let row_el = div()
        .id(row_id.clone())
        .role(Role::TreeItem)
        .accessibility_id(row_id)
        .aria_label(label)
        .aria_selected(selected)
        .h(px(TREE_ROW_HEIGHT))
        .min_w_full()
        .pl(px(8.0 + indent))
        .pr_2p5()
        .rounded(px(8.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .whitespace_nowrap()
        .on_hover(move |hovered: &bool, _window, cx| {
            // Update only the isolated canvas hover entity — zero full-window re-renders!
            hover_entity.update(cx, |s, cx| {
                if *hovered {
                    if s.hover_node_id != Some(node_id) {
                        s.hover_node_id = Some(node_id);
                        cx.notify();
                    }
                } else if s.hover_node_id == Some(node_id) {
                    s.hover_node_id = None;
                    cx.notify();
                }
            });
        })
        .on_click(move |_, window, cx| {
            app_for_select.update(cx, |this, cx| {
                this.select_node(node_id, window, cx);
            });
        });

    let styled_row = if selected {
        row_el
            .bg(p.row_selected_bg)
            .border_1()
            .border_color(p.row_selected_border)
    } else {
        row_el.hover(move |s| s.bg(p.row_hover_bg))
    };

    let toggle_glyph = if !has_children {
        "·"
    } else if searching || !collapsed {
        "▾"
    } else {
        "▸"
    };

    let toggle_base = div()
        .id(SharedString::from(format!("toggle-{node_id}")))
        .w(px(14.0))
        .flex_shrink_0()
        .text_color(if selected {
            p.accent_text
        } else {
            p.text_tertiary
        });
    let toggle_el = if has_children && !searching {
        toggle_base
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                app_for_toggle.update(cx, |this, cx| {
                    this.toggle_collapse(node_id, cx);
                });
            })
            .child(toggle_glyph)
    } else {
        toggle_base.child(toggle_glyph)
    };

    let name_color = if selected {
        p.text_primary
    } else if searching && !is_direct_match {
        p.text_tertiary
    } else if searching && is_direct_match {
        p.accent_text
    } else if visible {
        p.text_primary
    } else {
        p.text_tertiary
    };

    let mut label_row = div()
        .flex()
        .items_center()
        .gap_1p5()
        .whitespace_nowrap()
        .child(toggle_el)
        .children(dirty.then(|| {
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(p.amber)
        }))
        .child(
            div()
                .font_weight(if selected || (searching && is_direct_match) {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(name_color)
                .child(simple_name.to_string()),
        );
    if let Some(id) = res_id_name {
        label_row = label_row.child(div().text_color(p.accent_text).child(format!("@id/{id}")));
    }
    if let Some(frag) = fragment_name {
        let short_frag = frag.rsplit('.').next().unwrap_or(frag);
        label_row = label_row.child(
            div()
                .text_color(p.teal_text)
                .child(format!("[Fragment:{short_frag}]")),
        );
    }
    if let Some(txt) = text_preview {
        label_row = label_row.child(div().text_color(p.amber_text).child(format!("\"{txt}\"")));
    }

    styled_row
        .child(label_row)
        .children(special_badge.map(|(tag, bg, border, fg)| {
            div()
                .flex_shrink_0()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(bg)
                .border_1()
                .border_color(border)
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .child(tag)
        }))
}

#[cfg(test)]
fn collect_window_rows<'a>(
    root: &'a UiNode,
    collapsed: &HashSet<u64>,
    query: &str,
    hide_invisible: bool,
    out: &mut Vec<FlatRow<'a>>,
) {
    collect_window_rows_filtered(
        root,
        collapsed,
        query,
        hide_invisible,
        TreeQuickFilter::All,
        out,
    );
}

fn collect_window_rows_filtered<'a>(
    root: &'a UiNode,
    collapsed: &HashSet<u64>,
    query: &str,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    out: &mut Vec<FlatRow<'a>>,
) {
    if query.is_empty() && quick_filter == TreeQuickFilter::All {
        flatten_normal(root, 0, collapsed, hide_invisible, out);
    } else {
        let mut direct_matches = HashSet::new();
        let mut include_ids = HashSet::new();
        mark_search_subtree(
            root,
            query,
            hide_invisible,
            quick_filter,
            &mut direct_matches,
            &mut include_ids,
        );
        flatten_search(root, 0, &direct_matches, &include_ids, out);
    }
}

fn flatten_normal<'a>(
    node: &'a UiNode,
    depth: usize,
    collapsed: &HashSet<u64>,
    hide_invisible: bool,
    out: &mut Vec<FlatRow<'a>>,
) {
    if hide_invisible && !node.visible && depth > 0 {
        return;
    }
    let has_visible_children = if hide_invisible {
        node.children.iter().any(|c| c.visible)
    } else {
        !node.children.is_empty()
    };
    let is_collapsed = collapsed.contains(&node.node_id);
    out.push(FlatRow {
        node,
        depth,
        has_children: has_visible_children,
        collapsed: is_collapsed,
        is_direct_match: true,
    });
    if !is_collapsed {
        for c in &node.children {
            flatten_normal(c, depth + 1, collapsed, hide_invisible, out);
        }
    }
}

fn mark_search_subtree(
    node: &UiNode,
    query: &str,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    direct_matches: &mut HashSet<u64>,
    include_ids: &mut HashSet<u64>,
) -> bool {
    if hide_invisible && !node.visible {
        return false;
    }
    let kind_match = match quick_filter {
        TreeQuickFilter::All => true,
        TreeQuickFilter::Custom => node.kind == NodeKind::CustomView,
        TreeQuickFilter::Compose => node.kind == NodeKind::ComposeNode,
        TreeQuickFilter::ZeroSize => node.bounds.width() == 0 || node.bounds.height() == 0,
    };
    let text_match = query.is_empty() || node_matches(node, query);
    let self_match = kind_match && text_match;
    if self_match {
        direct_matches.insert(node.node_id);
    }
    let mut child_match = false;
    for c in &node.children {
        if mark_search_subtree(
            c,
            query,
            hide_invisible,
            quick_filter,
            direct_matches,
            include_ids,
        ) {
            child_match = true;
        }
    }
    if self_match || child_match {
        include_ids.insert(node.node_id);
        true
    } else {
        false
    }
}

fn flatten_search<'a>(
    node: &'a UiNode,
    depth: usize,
    direct_matches: &HashSet<u64>,
    include_ids: &HashSet<u64>,
    out: &mut Vec<FlatRow<'a>>,
) {
    if !include_ids.contains(&node.node_id) {
        return;
    }
    let has_matching_children = node
        .children
        .iter()
        .any(|c| include_ids.contains(&c.node_id));
    out.push(FlatRow {
        node,
        depth,
        has_children: has_matching_children,
        collapsed: false,
        is_direct_match: direct_matches.contains(&node.node_id),
    });
    for c in &node.children {
        flatten_search(c, depth + 1, direct_matches, include_ids, out);
    }
}

fn node_matches(node: &UiNode, q: &str) -> bool {
    q.split_whitespace()
        .all(|tok| node_matches_token(node, tok))
}

fn node_matches_token(node: &UiNode, q: &str) -> bool {
    use inspector_protocol::contains_ignore_ascii_case as ci;
    ci(&node.simple_name, q)
        || ci(&node.class_name, q)
        || node.res_id_name.as_deref().is_some_and(|s| ci(s, q))
        || node.source_layout_res.as_deref().is_some_and(|s| ci(s, q))
        || node.fragment_name.as_deref().is_some_and(|s| ci(s, q))
        || node.text_preview.as_deref().is_some_and(|s| ci(s, q))
        || node.content_desc.as_deref().is_some_and(|s| ci(s, q))
        || node.compose_source.as_deref().is_some_and(|s| ci(s, q))
        || node
            .properties
            .iter()
            .any(|p| p.key == "content_desc" && ci(&p.value.display_text(), q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::Rect;

    fn mk(id: u64, simple: &str, res_id: Option<&str>, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: format!("android.widget.{simple}"),
            simple_name: simple.into(),
            res_id_name: res_id.map(str::to_string),
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect::default(),
            visible: true,
            properties: Vec::new(),
            children,
        }
    }

    #[test]
    fn search_preserves_ancestors_and_compact_skips_decor_boilerplate() {
        let target = mk(4, "TextView", Some("tv_price"), vec![]);
        let unrelated = mk(5, "ImageView", Some("iv_bg"), vec![]);
        let card = mk(3, "LinearLayout", Some("card"), vec![target, unrelated]);
        let content = mk(2, "ContentFrameLayout", Some("android:content"), vec![card]);
        let decor = mk(1, "DecorView", None, vec![content]);

        let compact = effective_window_root(&decor, true, Some(4));
        assert_eq!(compact.node_id, 2);

        let mut rows = Vec::new();
        collect_window_rows(compact, &HashSet::new(), "tv_price", false, &mut rows);
        let ids: Vec<(u64, bool)> = rows
            .iter()
            .map(|r| (r.node.node_id, r.is_direct_match))
            .collect();
        assert_eq!(ids, vec![(2, false), (3, false), (4, true)]);
    }

    #[test]
    fn skeleton_content_desc_matches_search_without_properties() {
        let mut icon = mk(9, "ImageView", None, vec![]);
        icon.content_desc = Some("Back Button".into());
        assert!(node_matches(&icon, "back button"));
    }

    #[test]
    fn quick_filters_collapse_and_hide_invisible_nodes_accurately() {
        let mut custom = mk(10, "PriceBadgeView", Some("badge"), vec![]);
        custom.kind = NodeKind::CustomView;
        custom.bounds = Rect {
            left: 0,
            top: 0,
            right: 80,
            bottom: 40,
        };

        let mut compose = mk(11, "BuyButton", Some("cta_buy"), vec![]);
        compose.kind = NodeKind::ComposeNode;
        compose.bounds = Rect {
            left: 0,
            top: 50,
            right: 200,
            bottom: 110,
        };

        let mut zero_w = mk(12, "Divider", Some("line"), vec![]);
        zero_w.bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 20,
        };

        let mut hidden_custom = mk(13, "HiddenCustom", Some("secret"), vec![]);
        hidden_custom.kind = NodeKind::CustomView;
        hidden_custom.visible = false;
        hidden_custom.bounds = Rect {
            left: 0,
            top: 0,
            right: 50,
            bottom: 50,
        };

        let mut group = mk(
            2,
            "LinearLayout",
            Some("container"),
            vec![custom, compose, zero_w, hidden_custom],
        );
        group.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        let mut root = mk(1, "FrameLayout", None, vec![group]);
        root.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };

        // 1. Custom filter + hide_invisible skips hidden_custom (#13)
        let mut rows = Vec::new();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            true,
            TreeQuickFilter::Custom,
            &mut rows,
        );
        let custom_ids: Vec<(u64, bool)> = rows
            .iter()
            .map(|r| (r.node.node_id, r.is_direct_match))
            .collect();
        assert_eq!(custom_ids, vec![(1, false), (2, false), (10, true)]);

        // 2. Compose filter keeps only ComposeNode (#11) + ancestors
        rows.clear();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::Compose,
            &mut rows,
        );
        let compose_ids: Vec<(u64, bool)> = rows
            .iter()
            .map(|r| (r.node.node_id, r.is_direct_match))
            .collect();
        assert_eq!(compose_ids, vec![(1, false), (2, false), (11, true)]);

        // 3. ZeroSize filter keeps only width==0 or height==0 (#12) + ancestors
        rows.clear();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::ZeroSize,
            &mut rows,
        );
        let zero_ids: Vec<(u64, bool)> = rows
            .iter()
            .map(|r| (r.node.node_id, r.is_direct_match))
            .collect();
        assert_eq!(zero_ids, vec![(1, false), (2, false), (12, true)]);

        // 4. Combined quick filter + query uses AND semantics
        rows.clear();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "cta_buy",
            false,
            TreeQuickFilter::Custom,
            &mut rows,
        );
        assert!(rows.is_empty());
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "cta_buy",
            false,
            TreeQuickFilter::Compose,
            &mut rows,
        );
        assert_eq!(rows.last().unwrap().node.node_id, 11);

        // 5. Normal flatten respects collapsed nodes and hide_invisible
        rows.clear();
        let collapsed = HashSet::from([2u64]);
        collect_window_rows_filtered(&root, &collapsed, "", true, TreeQuickFilter::All, &mut rows);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].collapsed && rows[1].has_children);
    }
}
