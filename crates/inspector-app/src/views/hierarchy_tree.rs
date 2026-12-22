use crate::state::InspectorApp;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::input::Input;
use inspector_protocol::{NodeKind, UiNode, WindowKind};
use std::collections::HashSet;

struct FlatRow<'a> {
    node: &'a UiNode,
    depth: usize,
    has_children: bool,
    collapsed: bool,
}

pub fn render(app: &mut InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let query = app.tree_filter_text.trim().to_ascii_lowercase();
    let selected_id = app.selected_node_id;

    // Flatten headers + tree rows as direct children of the scroll container so
    // `ScrollHandle::scroll_to_item(ix)` jumps straight to the selected row.
    let mut flat_items: Vec<AnyElement> = Vec::new();
    let mut selected_item_index: Option<usize> = None;

    if let Some(snap) = &app.snapshot {
        for (w_idx, win) in snap.windows.iter().enumerate() {
            let mut rows = Vec::new();
            flatten_tree(&win.root, 0, &app.collapsed_nodes, &query, &mut rows);
            if !query.is_empty() && rows.is_empty() {
                continue;
            }
            let (win_tag, win_color) = match win.kind {
                WindowKind::Activity => ("Activity", rgb(0x2563eb)),
                WindowKind::Dialog => ("Dialog", rgb(0xd97706)),
                WindowKind::PopupWindow => ("PopupWindow", rgb(0x9333ea)),
                WindowKind::Toast => ("Toast", rgb(0x0d9488)),
                WindowKind::Other => ("Window", rgb(0x475569)),
            };

            let win_fqcn = win
                .title
                .rsplit('/')
                .next()
                .unwrap_or(&win.title)
                .to_string();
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.jump_to_fqcn(&win_fqcn, win_tag, cx);
                }))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0x7dd3fc))
                        .truncate()
                        .child(format!("Window #{} · {} ↗", w_idx + 1, win.title)),
                )
                .child(
                    div()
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
                flat_items.push(render_row(r, is_sel, cx).into_any_element());
            }
        }
    }

    if app.pending_scroll_to_selected {
        app.pending_scroll_to_selected = false;
        if let Some(ix) = selected_item_index {
            app.tree_scroll_handle.scroll_to_item(ix);
        }
    }

    div()
        .flex_1()
        .min_w(px(320.0))
        .h_full()
        .bg(rgb(0x111827))
        .border_1()
        .border_color(rgb(0x1e293b))
        .rounded_lg()
        .p_2()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pb_1()
                .border_b_1()
                .border_color(rgb(0x1e293b))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("多窗口页面与控件树"),
                )
                .child(div().w(px(210.0)).child(Input::new(&app.tree_search_input))),
        )
        .child(
            div()
                .id("hierarchy-scroll")
                .track_scroll(&app.tree_scroll_handle)
                .flex_1()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_0p5()
                .children(flat_items),
        )
}

fn render_row(
    row: FlatRow<'_>,
    selected: bool,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let node_id = row.node.node_id;
    // Cap deep Android layout nesting indentation so labels stay readable
    let indent = (row.depth.min(14) as f32) * 10.0;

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

    let (kind_tag, kind_bg) = match row.node.kind {
        NodeKind::XmlView => ("XML", rgb(0x1e3a8a)),
        NodeKind::CustomView => ("Custom", rgb(0x9a3412)),
        NodeKind::ComposeNode => ("Compose", rgb(0x065f46)),
    };

    let row_el = div()
        .id(SharedString::from(format!("tree-node-{node_id}")))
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

    styled_row
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .min_w_0()
                .child(
                    div()
                        .id(SharedString::from(format!("toggle-{node_id}")))
                        .w(px(14.0))
                        .text_color(if selected {
                            rgb(0x86efac)
                        } else {
                            rgb(0x94a3b8)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_collapse(node_id, cx);
                        }))
                        .child(if !row.has_children {
                            "·"
                        } else if row.collapsed {
                            "▸"
                        } else {
                            "▾"
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .font_weight(if selected {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if selected {
                            rgb(0xffffff)
                        } else if row.node.visible {
                            rgb(0xe2e8f0)
                        } else {
                            rgb(0x64748b)
                        })
                        .child(label),
                ),
        )
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(if selected { rgb(0x16a34a) } else { kind_bg })
                .font_weight(if selected {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(0xffffff))
                .child(kind_tag),
        )
}

fn flatten_tree<'a>(
    node: &'a UiNode,
    depth: usize,
    collapsed: &HashSet<u64>,
    query: &str,
    out: &mut Vec<FlatRow<'a>>,
) {
    let is_collapsed = collapsed.contains(&node.node_id) && query.is_empty();
    let matches = query.is_empty() || node_matches(node, query);
    if matches {
        out.push(FlatRow {
            node,
            depth,
            has_children: !node.children.is_empty(),
            collapsed: is_collapsed,
        });
    }
    if !is_collapsed {
        for c in &node.children {
            flatten_tree(c, depth + 1, collapsed, query, out);
        }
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
