use crate::state::InspectorApp;
use crate::views::{panel_frame, window_kind_style};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::input::Input;
use inspector_protocol::{NodeKind, UiNode};
use std::collections::HashSet;

struct FlatRow<'a> {
    node: &'a UiNode,
    depth: usize,
    has_children: bool,
    collapsed: bool,
    /// False when included only as an ancestor providing structural context for a matching child.
    is_direct_match: bool,
}

/// Returns all currently visible tree node IDs in display order (used by keyboard navigation & canvas sync).
pub fn visible_node_ids(app: &InspectorApp) -> Vec<u64> {
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let mut ids = Vec::new();
    let Some(snap) = &app.snapshot else {
        return ids;
    };
    for win in &snap.windows {
        let root = effective_window_root(&win.root, app.compact_system_tree, app.selected_node_id);
        let mut rows = Vec::new();
        collect_window_rows(
            root,
            &app.collapsed_nodes,
            &query,
            app.hide_invisible_nodes,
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
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let selected_id = app.selected_node_id;

    let mut flat_items: Vec<AnyElement> = Vec::new();
    let mut selected_item_index: Option<usize> = None;
    let mut match_count: usize = 0;

    if let Some(snap) = &app.snapshot {
        for (w_idx, win) in snap.windows.iter().enumerate() {
            let root = effective_window_root(&win.root, app.compact_system_tree, selected_id);
            let mut rows = Vec::new();
            collect_window_rows(
                root,
                &app.collapsed_nodes,
                &query,
                app.hide_invisible_nodes,
                &mut rows,
            );
            if !query.is_empty() && rows.is_empty() {
                continue;
            }
            if !query.is_empty() {
                match_count += rows.iter().filter(|r| r.is_direct_match).count();
            }

            let (win_tag, win_color) = window_kind_style(win.kind);
            let win_fqcn = inspector_source::normalize_fqcn(&win.title);
            let header = div()
                .id(SharedString::from(format!("win-hdr-{w_idx}")))
                .px_2()
                .py_1()
                .mt(if w_idx == 0 { px(0.0) } else { px(6.0) })
                .rounded_sm()
                .bg(rgb(0x1e293b))
                .hover(|s| s.bg(rgb(0x334155)))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.jump_to_fqcn(&win_fqcn, win_tag, window, cx);
                }))
                .child(
                    div()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x7dd3fc))
                        .truncate()
                        .child(format!("Window #{} · {} ↗", w_idx + 1, win.title)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(win_color)
                        .text_color(rgb(0xffffff))
                        .child(win_tag),
                );
            flat_items.push(header.into_any_element());

            for r in rows {
                let is_sel = selected_id == Some(r.node.node_id);
                if is_sel {
                    selected_item_index = Some(flat_items.len());
                }
                flat_items.push(render_row(r, is_sel, !query.is_empty(), cx).into_any_element());
            }
        }
    }

    if app.pending_scroll_to_selected {
        app.pending_scroll_to_selected = false;
        if let Some(ix) = selected_item_index {
            app.tree_scroll_handle.scroll_to_item(ix);
        }
    }

    if !query.is_empty() && match_count == 0 {
        flat_items.push(
            div()
                .p_4()
                .text_xs()
                .text_color(rgb(0x94a3b8))
                .child(format!("没有匹配 \"{query}\" 的控件（按 Esc 清除搜索）"))
                .into_any_element(),
        );
    }

    let toggle_chip = |id: &'static str, label: &'static str, active: bool| {
        div()
            .id(id)
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(label)
            .aria_selected(active)
            .px_1p5()
            .py_0p5()
            .rounded_sm()
            .bg(if active { rgb(0x0369a1) } else { rgb(0x1e293b) })
            .text_color(if active { rgb(0xffffff) } else { rgb(0x94a3b8) })
            .hover(|s| s.text_color(rgb(0xffffff)))
            .cursor_pointer()
            .text_xs()
            .child(label)
    };

    panel_frame()
        .size_full()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_1p5()
                .pb_1()
                .border_b_1()
                .border_color(rgb(0x1e293b))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("控件树"),
                        )
                        .child(
                            toggle_chip(
                                "toggle-compact-tree",
                                "精简系统层",
                                app.compact_system_tree,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.compact_system_tree = !this.compact_system_tree;
                                cx.notify();
                            })),
                        )
                        .child(
                            toggle_chip(
                                "toggle-hide-invisible",
                                "仅可见",
                                app.hide_invisible_nodes,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hide_invisible_nodes = !this.hide_invisible_nodes;
                                cx.notify();
                            })),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children((!query.is_empty()).then(|| {
                            let text = format!("{match_count} 项");
                            div()
                                .id("tree-match-count")
                                .role(Role::Status)
                                .accessibility_id("tree-match-count")
                                .aria_label(text.clone())
                                .text_xs()
                                .text_color(rgb(0x38bdf8))
                                .child(text)
                        }))
                        .child(div().w(px(196.0)).child(Input::new(&app.tree_search_input)))
                        .children((!query.is_empty()).then(|| {
                            div()
                                .id("btn-clear-tree-search")
                                .role(Role::Button)
                                .accessibility_id("btn-clear-tree-search")
                                .aria_label("清除搜索")
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x334155))
                                .hover(|s| s.bg(rgb(0x475569)))
                                .cursor_pointer()
                                .text_xs()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_tree_filter(window, cx);
                                }))
                                .child("×")
                        })),
                ),
        )
        .child(
            div()
                .id("hierarchy-scroll")
                .track_scroll(&app.tree_scroll_handle)
                .flex_1()
                .min_h(px(0.0))
                .overflow_scroll()
                .flex()
                .flex_col()
                .gap_0p5()
                .children(flat_items),
        )
}

fn render_row(
    row: FlatRow<'_>,
    selected: bool,
    searching: bool,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let node_id = row.node.node_id;
    let indent = (row.depth as f32) * 12.0;

    let mut label = String::new();
    if selected {
        label.push_str("● ");
    }
    label.push_str(&row.node.simple_name);
    if let Some(id) = &row.node.res_id_name {
        label.push_str(&format!("  @id/{id}"));
    }
    if let Some(frag) = &row.node.fragment_name {
        let short_frag = frag.rsplit('.').next().unwrap_or(frag);
        label.push_str(&format!("  [Fragment:{short_frag}]"));
    }
    if let Some(txt) = &row.node.text_preview {
        label.push_str(&format!("  \"{txt}\""));
    }

    // Only highlight non-standard node kinds (Custom / Compose); omit noisy XML badge on 90% of rows
    let special_badge = match row.node.kind {
        NodeKind::XmlView => None,
        NodeKind::CustomView => Some(("Custom", rgb(0x9a3412))),
        NodeKind::ComposeNode => Some(("Compose", rgb(0x065f46))),
    };

    let row_id = SharedString::from(format!("tree-node-{node_id}"));
    let row_el = div()
        .id(row_id.clone())
        .role(Role::TreeItem)
        .accessibility_id(row_id)
        .aria_label(label.clone())
        .aria_selected(selected)
        .pl(px(6.0 + indent))
        .pr_2()
        .py_1()
        .rounded_sm()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .on_click(cx.listener(move |this, _, window, cx| {
            this.select_node(node_id, window, cx);
        }));

    let styled_row = if selected {
        row_el
            .bg(rgb(0x1d4ed8))
            .border_1()
            .border_l_4()
            .border_color(rgb(0x22c55e))
    } else {
        row_el.bg(rgb(0x111827)).hover(|s| s.bg(rgb(0x1e293b)))
    };

    let toggle_glyph = if !row.has_children {
        "·"
    } else if searching {
        "▾"
    } else if row.collapsed {
        "▸"
    } else {
        "▾"
    };

    let toggle_base = div()
        .id(SharedString::from(format!("toggle-{node_id}")))
        .w(px(14.0))
        .flex_shrink_0()
        .text_color(if selected {
            rgb(0x86efac)
        } else {
            rgb(0x94a3b8)
        });
    let toggle_el = if row.has_children && !searching {
        toggle_base
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_collapse(node_id, cx);
            }))
            .child(toggle_glyph)
    } else {
        toggle_base.child(toggle_glyph)
    };

    let text_color = if selected {
        rgb(0xffffff)
    } else if searching && !row.is_direct_match {
        rgb(0x64748b)
    } else if searching && row.is_direct_match {
        rgb(0x7dd3fc)
    } else if row.node.visible {
        rgb(0xe2e8f0)
    } else {
        rgb(0x64748b)
    };

    styled_row
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
                .child(toggle_el)
                .child(
                    div()
                        .font_weight(if selected || (searching && row.is_direct_match) {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(text_color)
                        .child(label),
                ),
        )
        .children(special_badge.map(|(tag, bg)| {
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(if selected { rgb(0x16a34a) } else { bg })
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(0xffffff))
                .child(tag)
        }))
}

fn collect_window_rows<'a>(
    root: &'a UiNode,
    collapsed: &HashSet<u64>,
    query: &str,
    hide_invisible: bool,
    out: &mut Vec<FlatRow<'a>>,
) {
    if query.is_empty() {
        flatten_normal(root, 0, collapsed, hide_invisible, out);
    } else {
        let mut direct_matches = HashSet::new();
        let mut include_ids = HashSet::new();
        mark_search_subtree(
            root,
            query,
            hide_invisible,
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
    direct_matches: &mut HashSet<u64>,
    include_ids: &mut HashSet<u64>,
) -> bool {
    if hide_invisible && !node.visible {
        return false;
    }
    let self_match = node_matches(node, query);
    if self_match {
        direct_matches.insert(node.node_id);
    }
    let mut child_match = false;
    for c in &node.children {
        if mark_search_subtree(c, query, hide_invisible, direct_matches, include_ids) {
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
    node.simple_name.to_ascii_lowercase().contains(q)
        || node.class_name.to_ascii_lowercase().contains(q)
        || node
            .res_id_name
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(q))
        || node
            .fragment_name
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(q))
        || node
            .text_preview
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(q))
        || node
            .compose_source
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains(q))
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
}
