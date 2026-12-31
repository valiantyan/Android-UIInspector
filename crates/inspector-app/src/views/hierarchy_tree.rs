use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::state::tree_model::{TreeRowItem, ensure_tree_model};
use crate::state::{CanvasHoverState, InspectorApp, PanelMask, TreeQuickFilter};
use crate::views::glass_chrome::{glass_empty_state, glass_icon_btn};
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassType, glass_chip};
use crate::views::{panel_frame, window_kind_style};
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ListHorizontalSizingBehavior, ParentElement, Render, Role, ScrollStrategy, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgba, uniform_list,
};
use gpui_component::Sizable as _;
use gpui_component::input::Input;
use gpui_component::scroll::{ScrollableElement as _, ScrollbarAxis};
use inspector_protocol::{NodeKind, Snapshot, SnapshotIndex, WindowKind};
use std::sync::Arc;

const TREE_ROW_HEIGHT: f32 = 26.0;

/// Isolated definite-size `.cached()` hierarchy tree panel backed by compact 8-byte
/// `TreeRowItem(node_idx, depth, flags)` descriptors with zero per-row string cloning.
pub struct HierarchyTreePanel {
    app: Entity<InspectorApp>,
}

impl HierarchyTreePanel {
    pub fn new(app: Entity<InspectorApp>) -> Self {
        Self { app }
    }
}

impl Render for HierarchyTreePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::HierarchyTree);

        let app_entity = self.app.clone();
        let (
            p,
            query,
            filtering,
            is_truncated,
            selected_id,
            has_source,
            compact_system_tree,
            hide_invisible_nodes,
            tree_quick_filter,
            items,
            row_node_ids,
            window_root_ids,
            match_count,
            widest_idx,
            snapshot_arc,
            index_arc,
            dirty_nodes,
            hover_entity,
            tree_uniform_scroll,
            tree_search_input,
            breadcrumb_items,
        ) = self.app.update(cx, |app, _cx| {
            let p = app.palette();
            let query = app.selection.tree_filter_text.trim().to_ascii_lowercase();
            let filtering = app.is_tree_filtering();
            let is_truncated = app.snapshot.snapshot.as_ref().is_some_and(|s| s.truncated);
            let selected_id = app.selection.selected_node_id;
            let has_source = app.has_valid_source_root();
            let compact_system_tree = app.selection.compact_system_tree;
            let hide_invisible_nodes = app.selection.hide_invisible_nodes;
            let tree_quick_filter = app.selection.tree_quick_filter;

            let model = {
                let params = crate::state::tree_model::TreeBuildParams {
                    snapshot: app.snapshot.snapshot.as_deref(),
                    snapshot_index: app.snapshot.snapshot_index.as_deref(),
                    snapshot_gen: app.snapshot.snapshot_gen,
                    collapsed_gen: app.selection.collapsed_gen,
                    collapsed_nodes: &app.selection.collapsed_nodes,
                    selected_node_id: app.selection.selected_node_id,
                    filter_text: &app.selection.tree_filter_text,
                    compact_system_tree: app.selection.compact_system_tree,
                    hide_invisible_nodes: app.selection.hide_invisible_nodes,
                    quick_filter: app.selection.tree_quick_filter,
                };
                ensure_tree_model(&mut app.selection.cached_tree, &params)
            };
            let (items, row_node_ids, window_root_ids, match_count) = (
                model.rows,
                model.row_node_ids,
                model.window_root_ids,
                model.match_count,
            );
            let widest_idx = app.selection.cached_tree.widest_idx;

            if app.selection.pending_scroll_to_selected {
                app.selection.pending_scroll_to_selected = false;
                if let Some(sel) = selected_id
                    && let Some(&ix) = app.selection.cached_tree.node_id_to_row_idx.get(&sel)
                {
                    app.tree_uniform_scroll
                        .scroll_to_item(ix, ScrollStrategy::Center);
                }
            }

            let breadcrumb_items: Vec<(u64, String)> = app
                .selection
                .selected_node_id
                .and_then(|id| {
                    let snap = app.snapshot.snapshot.as_ref()?;
                    if let Some(idx) = &app.snapshot.snapshot_index {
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

            (
                p,
                query,
                filtering,
                is_truncated,
                selected_id,
                has_source,
                compact_system_tree,
                hide_invisible_nodes,
                tree_quick_filter,
                items,
                row_node_ids,
                window_root_ids,
                match_count,
                widest_idx,
                app.snapshot.snapshot.clone(),
                app.snapshot.snapshot_index.clone(),
                Arc::clone(&app.edits.dirty_nodes),
                app.canvas_hover.clone(),
                app.tree_uniform_scroll.clone(),
                app.tree_search_input.clone(),
                breadcrumb_items,
            )
        });

        let total_rows = items.len();
        let hover_for_leave = hover_entity.clone();
        let tree_list_el: AnyElement = if filtering && match_count == 0 {
            let empty_title = if !query.is_empty() {
                format!("没有匹配 \"{query}\" 的控件")
            } else {
                "当前快捷筛选下没有匹配的控件".to_string()
            };
            glass_empty_state(p, empty_title, "按 Esc 清除搜索与快捷筛选").into_any_element()
        } else {
            let items_for_list = items.clone();
            let row_ids_for_list = row_node_ids.clone();
            let win_roots_for_list = window_root_ids.clone();
            let app_for_list = app_entity.clone();
            let snap_for_list = snapshot_arc.clone();
            let idx_for_list = index_arc.clone();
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
                            let Some(snap) = snap_for_list.as_deref() else {
                                return range
                                    .map(|_| div().h(px(TREE_ROW_HEIGHT)).into_any_element())
                                    .collect();
                            };
                            range
                                .map(|ix| {
                                    let Some(&item) = items_for_list.get(ix) else {
                                        return div().h(px(TREE_ROW_HEIGHT)).into_any_element();
                                    };
                                    render_indexed_row(
                                        p,
                                        item,
                                        snap,
                                        idx_for_list.as_deref(),
                                        &row_ids_for_list,
                                        &win_roots_for_list,
                                        selected_id,
                                        &dirty_nodes,
                                        filtering,
                                        has_source,
                                        app_for_list.clone(),
                                        hover_entity.clone(),
                                    )
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(widest_idx)
                    .track_scroll(&tree_uniform_scroll)
                    .size_full()
                    .pr_3()
                    .pb_3(),
                )
                .scrollbar(&tree_uniform_scroll, ScrollbarAxis::Both)
                .into_any_element()
        };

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
                        let app_crumb = app_entity.clone();
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(
                                (idx > 0).then(|| div().text_color(p.text_tertiary).child("›")),
                            )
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
                                    .on_click(move |_, window, cx| {
                                        app_crumb.update(cx, |this, cx| {
                                            this.select_node(nid, window, cx);
                                        });
                                    })
                                    .child(name),
                            )
                    },
                ))
        });

        let app_compact = app_entity.clone();
        let app_vis = app_entity.clone();
        let app_clear = app_entity.clone();

        let panel = panel_frame(p)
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
                                    compact_system_tree,
                                )
                                .on_click(move |_, _, cx| {
                                    app_compact.update(cx, |this, cx| {
                                        this.selection.compact_system_tree =
                                            !this.selection.compact_system_tree;
                                        this.config.source_config.compact_system_tree =
                                            this.selection.compact_system_tree;
                                        this.save_source_config(cx);
                                        this.notify_panels(PanelMask::TREE, cx);
                                    });
                                }),
                            )
                            .child(
                                glass_chip(
                                    p,
                                    "toggle-hide-invisible",
                                    "仅可见",
                                    hide_invisible_nodes,
                                )
                                .on_click(move |_, _, cx| {
                                    app_vis.update(cx, |this, cx| {
                                        this.selection.hide_invisible_nodes =
                                            !this.selection.hide_invisible_nodes;
                                        this.config.source_config.hide_invisible_nodes =
                                            this.selection.hide_invisible_nodes;
                                        this.save_source_config(cx);
                                        this.notify_panels(PanelMask::TREE, cx);
                                    });
                                }),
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
                                    let app_qf = app_entity.clone();
                                    glass_chip(p, id, lbl, tree_quick_filter == target).on_click(
                                        move |_, _, cx| {
                                            app_qf.update(cx, |this, cx| {
                                                this.selection.tree_quick_filter =
                                                    if this.selection.tree_quick_filter == target {
                                                        TreeQuickFilter::All
                                                    } else {
                                                        target
                                                    };
                                                this.notify_panels(PanelMask::TREE, cx);
                                            });
                                        },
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
                                    .child(Input::new(&tree_search_input).small()),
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
                                .on_click(move |_, window, cx| {
                                    app_clear.update(cx, |this, cx| {
                                        this.clear_tree_filter(window, cx);
                                    });
                                })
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
            .children(breadcrumb_bar);

        RenderPhaseProbe::wrap(PanelId::HierarchyTree, panel)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_indexed_row(
    p: GlassPalette,
    item: TreeRowItem,
    snap: &Snapshot,
    index: Option<&SnapshotIndex>,
    row_node_ids: &[u64],
    window_root_ids: &[u64],
    selected_id: Option<u64>,
    dirty_nodes: &std::collections::HashSet<u64>,
    filtering: bool,
    has_source: bool,
    app_entity: Entity<InspectorApp>,
    hover_entity: Entity<CanvasHoverState>,
) -> AnyElement {
    if item.is_window_header() {
        let w_idx = item.node_idx as usize;
        let Some(win) = snap.windows.get(w_idx) else {
            return div().h(px(TREE_ROW_HEIGHT)).into_any_element();
        };
        let root_id = window_root_ids
            .get(w_idx)
            .copied()
            .unwrap_or(win.root.node_id);
        let fqcn = inspector_source::normalize_fqcn(&win.title);
        return render_window_header(
            p, w_idx, root_id, win.kind, &win.title, &fqcn, has_source, app_entity,
        )
        .into_any_element();
    }

    let Some(&node_id) = row_node_ids.get(item.node_idx as usize) else {
        return div().h(px(TREE_ROW_HEIGHT)).into_any_element();
    };
    let node = match index {
        Some(idx) => idx.get_node(snap, node_id),
        None => snap.find_node(node_id),
    };
    let Some(node) = node else {
        return div().h(px(TREE_ROW_HEIGHT)).into_any_element();
    };

    render_row(
        p,
        node_id,
        item.depth as usize,
        &node.simple_name,
        node.res_id_name.as_deref(),
        node.fragment_name.as_deref(),
        node.text_preview.as_deref(),
        node.kind,
        item.is_visible(),
        item.has_children(),
        item.is_collapsed(),
        item.is_direct_match(),
        selected_id == Some(node_id),
        dirty_nodes.contains(&node_id),
        filtering,
        app_entity,
        hover_entity,
    )
    .into_any_element()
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
    app_entity: Entity<InspectorApp>,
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
    app_entity: Entity<InspectorApp>,
    hover_entity: Entity<CanvasHoverState>,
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
            // Update only the isolated canvas hover entity — zero sibling panel re-renders!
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
