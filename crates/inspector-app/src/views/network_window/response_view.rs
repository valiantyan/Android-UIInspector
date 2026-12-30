use super::NetworkWindowView;
use super::json_tree::{
    JSON_ROW_HEIGHT, JsonPrimitive, JsonRowKind, JsonTreeRow, MAX_JSON_TREE_ROWS,
    MAX_PLAIN_DISPLAY_LINES, compute_nested_scroll_decision, compute_response_viewport_height,
    format_json_string_display,
};
use super::store::CachedResponseBody;
use crate::views::theme::GlassPalette;
use gpui::{
    AnyElement, Entity, FontWeight, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::scroll::{ScrollableElement as _, ScrollbarAxis};
use inspector_protocol::{CurlDisplayLine, NetworkRecord};
use std::sync::Arc;

#[cfg(target_os = "macos")]
pub(super) const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub(super) const MONO_FONT: &str = "monospace";

fn handle_nested_scroll_event(
    handle: &UniformListScrollHandle,
    event: &ScrollEvent,
    window: &Window,
) -> bool {
    let base = handle.0.borrow().base_handle.clone();
    let max = base.max_offset();
    let cur = base.offset();
    let delta = event.delta.pixel_delta(window.line_height());
    let decision = compute_nested_scroll_decision(cur, max, delta);
    if let Some(clamped) = decision.clamped_offset {
        base.set_offset(clamped);
    }
    decision.consume
}

pub(super) fn render_curl_syntax_block(
    p: GlassPalette,
    lines: &[CurlDisplayLine],
    req_id: u64,
    highlight_card: bool,
) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("net-curl-code-{req_id}")))
        .role(Role::Region)
        .accessibility_id(SharedString::from(format!("net-curl-code-{req_id}")))
        .aria_label("完整 cURL")
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .font_family(MONO_FONT)
        .text_xs()
        .flex()
        .flex_col()
        .gap_0p5()
        .children(lines.iter().enumerate().map(|(line_idx, line)| {
            let indent_px = if line.indent { px(14.0) } else { px(0.0) };
            let slash = line.trailing_slash;
            let line_bg = if highlight_card && line_idx == 0 {
                p.amber_soft_border
            } else {
                gpui::rgba(0x00000000)
            };
            if line.value.contains('\n') {
                let mut value_lines = line.value.lines();
                let first_val = value_lines.next().unwrap_or("").to_string();
                let rest_lines: Vec<String> = value_lines.map(str::to_string).collect();
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .bg(line_bg)
                    .pl(indent_px)
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(p.purple_text)
                                    .child(line.keyword.clone()),
                            )
                            .child(div().min_w_0().text_color(p.green_text).child(first_val)),
                    )
                    .children(rest_lines.into_iter().map(move |body_line| {
                        div()
                            .flex_shrink_0()
                            .w_full()
                            .min_w_0()
                            .text_color(p.green_text)
                            .child(body_line)
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .bg(line_bg)
                    .pl(indent_px)
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.purple_text)
                            .child(line.keyword.clone()),
                    )
                    .children((!line.value.is_empty()).then(|| {
                        div()
                            .min_w_0()
                            .text_color(p.green_text)
                            .child(line.value.clone())
                    }))
                    .children(slash.then(|| {
                        div()
                            .flex_shrink_0()
                            .text_color(p.text_secondary)
                            .child("\\")
                    }))
                    .into_any_element()
            }
        }))
}

fn render_json_tree_row(
    p: GlassPalette,
    req_id: u64,
    row_idx: usize,
    row: &JsonTreeRow,
    view: Entity<NetworkWindowView>,
) -> AnyElement {
    let indent_px = px((row.depth as f32) * 16.0);
    let comma_el = row.trailing_comma.then(|| {
        div()
            .flex_shrink_0()
            .text_color(p.text_secondary)
            .child(",")
    });
    let key_pair = row.key.as_ref().map(|k| {
        let key_lit = serde_json::to_string(k).unwrap_or_else(|_| format!("\"{k}\""));
        (
            div()
                .flex_shrink_0()
                .text_color(p.purple_text)
                .child(key_lit),
            div()
                .flex_shrink_0()
                .text_color(p.text_secondary)
                .child(": "),
        )
    });

    match &row.kind {
        JsonRowKind::CollapsedContainer {
            open_delim,
            close_delim,
            summary,
        } => {
            let toggle_path = row.path.clone();
            let aria_name = match &row.key {
                Some(k) => format!("JSON 节点 {k} {open_delim} {summary} {close_delim}"),
                None => format!("JSON 节点 {open_delim} {summary} {close_delim}"),
            };
            let node_id = SharedString::from(format!("net-json-node-{req_id}-{row_idx}"));
            div()
                .id(node_id.clone())
                .role(Role::Button)
                .accessibility_id(node_id)
                .aria_label(aria_name)
                .aria_expanded(false)
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px)
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let path = toggle_path.clone();
                    view.update(cx, |this, cx| this.toggle_json_node(req_id, path, cx));
                })
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(12.0))
                        .text_color(p.text_tertiary)
                        .child("▸"),
                )
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(*open_delim),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .rounded(px(4.0))
                        .bg(p.subcard_bg)
                        .border_1()
                        .border_color(p.border_hairline)
                        .text_color(p.text_secondary)
                        .child(summary.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(*close_delim),
                )
                .children(comma_el)
                .into_any_element()
        }
        JsonRowKind::OpenContainer { open_delim } => {
            let toggle_path = row.path.clone();
            let aria_name = match &row.key {
                Some(k) => format!("JSON 节点 {k} {open_delim}"),
                None => format!("JSON 节点 {open_delim}"),
            };
            let node_id = SharedString::from(format!("net-json-node-{req_id}-{row_idx}"));
            div()
                .id(node_id.clone())
                .role(Role::Button)
                .accessibility_id(node_id)
                .aria_label(aria_name)
                .aria_expanded(true)
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px)
                .px_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let path = toggle_path.clone();
                    view.update(cx, |this, cx| this.toggle_json_node(req_id, path, cx));
                })
                .flex()
                .items_center()
                .gap_1()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(12.0))
                        .text_color(p.text_tertiary)
                        .child("▾"),
                )
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(*open_delim),
                )
                .into_any_element()
        }
        JsonRowKind::CloseContainer { close_delim } => div()
            .h(px(JSON_ROW_HEIGHT))
            .min_w_full()
            .pl(indent_px + px(16.0))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(*close_delim),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::EmptyContainer { delims } => div()
            .h(px(JSON_ROW_HEIGHT))
            .min_w_full()
            .pl(indent_px + px(16.0))
            .flex()
            .items_center()
            .whitespace_nowrap()
            .when_some(key_pair, |d, (k_el, colon_el)| {
                d.child(k_el).child(colon_el)
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(*delims),
            )
            .children(comma_el)
            .into_any_element(),
        JsonRowKind::Primitive(prim) => {
            let val_el = match prim {
                JsonPrimitive::Null => div()
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child("null")
                    .into_any_element(),
                JsonPrimitive::Bool(b) => div()
                    .flex_shrink_0()
                    .text_color(p.amber_text)
                    .child(if *b { "true" } else { "false" })
                    .into_any_element(),
                JsonPrimitive::Number(n) => div()
                    .flex_shrink_0()
                    .text_color(p.accent_text)
                    .child(n.clone())
                    .into_any_element(),
                JsonPrimitive::StringLiteral(s) => div()
                    .flex_shrink_0()
                    .text_color(p.green_text)
                    .child(format_json_string_display(s))
                    .into_any_element(),
            };
            div()
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px + px(16.0))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when_some(key_pair, |d, (k_el, colon_el)| {
                    d.child(k_el).child(colon_el)
                })
                .child(val_el)
                .children(comma_el)
                .into_any_element()
        }
    }
}

/// Shared virtualized response scroller for both JSON trees and plain-text lines.
/// Deliberately avoids `.occlude()` and hands off edge scroll deltas to the outer request list (ADR-0005).
fn render_virtual_response_scroller(
    p: GlassPalette,
    req_id: u64,
    total_rows: usize,
    widest_idx: usize,
    resp_handle: UniformListScrollHandle,
    render_row: impl Fn(usize) -> AnyElement + 'static,
) -> AnyElement {
    let viewport_h = compute_response_viewport_height(total_rows);
    let scroll_handle_for_wheel = resp_handle.clone();

    div()
        .id(SharedString::from(format!("net-resp-body-wrap-{req_id}")))
        .role(Role::Region)
        .accessibility_id(SharedString::from(format!("net-resp-body-wrap-{req_id}")))
        .aria_label("响应内容滚动区")
        .relative()
        .flex_shrink_0()
        .w_full()
        .h(px(viewport_h))
        .rounded(px(8.0))
        .bg(p.input_bg)
        .border_1()
        .border_color(p.border_hairline)
        .overflow_hidden()
        .on_scroll(move |ev, window, cx| {
            if handle_nested_scroll_event(&scroll_handle_for_wheel, ev, window) {
                cx.stop_propagation();
            }
        })
        .child(
            uniform_list(
                SharedString::from(format!("net-resp-scroll-{req_id}")),
                total_rows,
                move |range, _window, _cx| range.map(&render_row).collect(),
            )
            .size_full()
            .py_2()
            .pl_2p5()
            .pr_4()
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(Some(widest_idx))
            .track_scroll(&resp_handle)
            .font_family(MONO_FONT)
            .text_xs()
            .text_color(p.text_primary),
        )
        .scrollbar(&resp_handle, ScrollbarAxis::Both)
        .into_any_element()
}

fn render_truncation_row(p: GlassPalette, msg: String, padded: bool) -> AnyElement {
    div()
        .h(px(JSON_ROW_HEIGHT))
        .min_w_full()
        .when(padded, |d| d.px_1())
        .flex()
        .items_center()
        .whitespace_nowrap()
        .text_color(p.amber_text)
        .child(msg)
        .into_any_element()
}

pub(super) fn render_response_drawer(
    p: GlassPalette,
    rec: &Arc<NetworkRecord>,
    resp_body: &CachedResponseBody,
    resp_handle: UniformListScrollHandle,
    headers_open: bool,
    view_entity: Entity<NetworkWindowView>,
) -> AnyElement {
    let req_id = rec.request_id;
    let has_resp = rec.has_response();
    let resp_header_count = rec.response_headers.len();
    let has_copyable_resp = !rec.response_body_binary && rec.response_body.is_some();
    let has_json_tree = matches!(resp_body, CachedResponseBody::Json { .. });
    let binary_summary = rec.binary_response_summary();
    let headers_text: String = if headers_open {
        rec.response_headers
            .iter()
            .map(|h| format!("{}: {}", h.name, h.value))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    };

    let view_headers = view_entity.clone();
    let view_expand_all = view_entity.clone();
    let view_collapse_all = view_entity.clone();
    let view_copy_resp = view_entity.clone();
    let rec_for_expand_all = rec.clone();
    let rec_for_copy_resp = rec.clone();

    let body_el = if let Some(err_msg) = &rec.error {
        div()
            .w_full()
            .p_2p5()
            .rounded(px(8.0))
            .bg(p.red_soft_bg)
            .border_1()
            .border_color(p.red_soft_border)
            .text_color(p.red_text)
            .child(format!("请求失败: {err_msg}"))
            .into_any_element()
    } else if !has_resp {
        div()
            .py_1()
            .text_color(p.text_tertiary)
            .child("请求尚未返回响应结果…")
            .into_any_element()
    } else if let Some(summary) = binary_summary {
        div()
            .w_full()
            .p_2p5()
            .rounded(px(8.0))
            .bg(p.subcard_bg)
            .border_1()
            .border_color(p.border_hairline)
            .text_color(p.text_secondary)
            .child(summary)
            .into_any_element()
    } else {
        match resp_body {
            CachedResponseBody::Json {
                rows,
                truncated,
                widest_idx,
                ..
            } => {
                let total_rows = rows.len() + usize::from(*truncated);
                let rows_for_list = rows.clone();
                let view_for_rows = view_entity;
                render_virtual_response_scroller(
                    p,
                    req_id,
                    total_rows,
                    *widest_idx,
                    resp_handle,
                    move |idx| {
                        if let Some(row) = rows_for_list.get(idx) {
                            render_json_tree_row(p, req_id, idx, row, view_for_rows.clone())
                        } else {
                            render_truncation_row(
                                p,
                                format!(
                                    "… 已展开前 {MAX_JSON_TREE_ROWS} 行（为保障流畅已截断，可收起部分分支或点击「复制结果」查看完整 JSON）"
                                ),
                                true,
                            )
                        }
                    },
                )
            }
            CachedResponseBody::Plain {
                lines,
                truncated,
                widest_idx,
            } => {
                let total_rows = lines.len() + usize::from(*truncated);
                let lines_for_list = lines.clone();
                render_virtual_response_scroller(
                    p,
                    req_id,
                    total_rows,
                    *widest_idx,
                    resp_handle,
                    move |idx| {
                        if let Some(line) = lines_for_list.get(idx) {
                            div()
                                .h(px(JSON_ROW_HEIGHT))
                                .min_w_full()
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .child(line.clone())
                                .into_any_element()
                        } else {
                            render_truncation_row(
                                p,
                                format!(
                                    "… 已展示前 {MAX_PLAIN_DISPLAY_LINES} 行（为保障流畅已截断，请点击「复制结果」查看完整内容）"
                                ),
                                false,
                            )
                        }
                    },
                )
            }
            CachedResponseBody::Parsing => div()
                .py_1()
                .text_color(p.text_secondary)
                .child("正在后台解析大响应体...")
                .into_any_element(),
            CachedResponseBody::Empty => div()
                .py_1()
                .text_color(p.text_tertiary)
                .child("(空响应体)")
                .into_any_element(),
        }
    };

    div()
        .id(SharedString::from(format!("net-resp-panel-{req_id}")))
        .role(Role::Region)
        .accessibility_id(SharedString::from(format!("net-resp-panel-{req_id}")))
        .aria_label("响应结果")
        .flex_shrink_0()
        .w_full()
        .px_3()
        .pb_3()
        .pt_2p5()
        .bg(p.drawer_bg)
        .border_t_1()
        .border_color(p.divider)
        .flex()
        .flex_col()
        .gap_2()
        .text_xs()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id(SharedString::from(format!("net-resp-heading-{req_id}")))
                                .role(Role::Heading)
                                .accessibility_id(SharedString::from(format!(
                                    "net-resp-heading-{req_id}"
                                )))
                                .aria_label("响应结果")
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("响应结果"),
                        )
                        .children((resp_header_count > 0).then(|| {
                            div()
                                .id(SharedString::from(format!("btn-net-headers-{req_id}")))
                                .cursor_pointer()
                                .text_color(p.accent_text)
                                .hover(move |s| s.text_color(p.text_primary))
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    view_headers
                                        .update(cx, |this, cx| this.toggle_headers(req_id, cx));
                                })
                                .child(if headers_open {
                                    "隐藏响应 Headers".to_string()
                                } else {
                                    format!("查看响应 Headers ({resp_header_count})")
                                })
                        }))
                        .children(has_json_tree.then(|| {
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "btn-net-json-expand-all-{req_id}"
                                        )))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "btn-net-json-expand-all-{req_id}"
                                        )))
                                        .aria_label("全部展开")
                                        .cursor_pointer()
                                        .text_color(p.text_secondary)
                                        .hover(move |s| s.text_color(p.text_primary))
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let rec_ref = rec_for_expand_all.clone();
                                            view_expand_all.update(cx, |this, cx| {
                                                this.expand_all_json(req_id, &rec_ref, cx);
                                            });
                                        })
                                        .child("全部展开"),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "btn-net-json-collapse-all-{req_id}"
                                        )))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "btn-net-json-collapse-all-{req_id}"
                                        )))
                                        .aria_label("全部收起")
                                        .cursor_pointer()
                                        .text_color(p.text_secondary)
                                        .hover(move |s| s.text_color(p.text_primary))
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            view_collapse_all.update(cx, |this, cx| {
                                                this.collapse_all_json(req_id, cx);
                                            });
                                        })
                                        .child("全部收起"),
                                )
                        })),
                )
                .children(has_copyable_resp.then(|| {
                    div()
                        .id(SharedString::from(format!("btn-copy-resp-{req_id}")))
                        .role(Role::Button)
                        .accessibility_id(SharedString::from(format!("btn-copy-resp-{req_id}")))
                        .aria_label("复制结果")
                        .px_2p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.pill_bg())
                        .border_1()
                        .border_color(p.border_hairline)
                        .hover(move |s| s.bg(p.pill_hover_bg()).border_color(p.border_accent))
                        .text_color(p.text_primary)
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            if let Some(pretty) = rec_for_copy_resp.pretty_response_body() {
                                view_copy_resp.update(cx, |this, cx| {
                                    this.copy_text(pretty, "响应结果", cx);
                                });
                            }
                        })
                        .child("复制结果")
                })),
        )
        .children((headers_open && !headers_text.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .w_full()
                .p_2p5()
                .rounded(px(8.0))
                .bg(p.subcard_bg)
                .border_1()
                .border_color(p.border_hairline)
                .font_family(MONO_FONT)
                .text_color(p.text_secondary)
                .child(headers_text)
        }))
        .child(body_el)
        .into_any_element()
}
