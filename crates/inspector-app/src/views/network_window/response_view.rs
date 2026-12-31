use super::NetworkWindowView;
use super::json_tape::{
    JsonNodeKind, JsonTape, VisibleRowKind, VisibleTapeRow, format_json_string_display,
};
use super::json_tree::{
    JSON_ROW_HEIGHT, MAX_JSON_TREE_ROWS, MAX_PLAIN_DISPLAY_LINES, compute_nested_scroll_decision,
    compute_response_viewport_height, container_delims, container_summary,
    format_json_container_aria, format_json_key_literal_parts, truncate_aria_copy_preview,
};
use super::store::{CachedCurlPreview, CachedResponseBody, CurlPreviewRow};
use crate::views::theme::{GlassPalette, GlassRadius, GlassType, MONO_FONT};
use crate::views::ui::{ScrollableElement as _, ScrollbarAxis};
use gpui::{
    AnyElement, Entity, FontWeight, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, Role, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use inspector_protocol::{CurlDisplayLine, NetworkRecord, format_byte_size};
use std::sync::Arc;

pub(super) const CURL_ROW_HEIGHT: f32 = 18.0;
const CURL_SCROLL_MAX_H: f32 = 260.0;
const CURL_BOX_VPAD: f32 = 12.0;

pub(super) fn compute_curl_viewport_height(total_rows: usize) -> f32 {
    ((total_rows as f32) * CURL_ROW_HEIGHT + CURL_BOX_VPAD)
        .clamp(CURL_ROW_HEIGHT + CURL_BOX_VPAD, CURL_SCROLL_MAX_H)
}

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

fn render_curl_virtual_row(p: GlassPalette, row: &CurlPreviewRow) -> AnyElement {
    let indent_px = if row.indent { px(14.0) } else { px(0.0) };
    div()
        .h(px(CURL_ROW_HEIGHT))
        .min_w_full()
        .rounded(px(4.0))
        .pl(indent_px)
        .flex()
        .items_center()
        .gap_1p5()
        .whitespace_nowrap()
        .children(row.keyword.as_ref().map(|kw| {
            div()
                .flex_shrink_0()
                .text_color(p.purple_text)
                .child(kw.clone())
        }))
        .children((!row.value.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .text_color(p.green_text)
                .child(row.value.clone())
        }))
        .children(row.trailing_slash.then(|| {
            div()
                .flex_shrink_0()
                .text_color(p.text_secondary)
                .child("\\")
        }))
        .into_any_element()
}

pub(crate) fn format_curl_compact_value(value: &str, trailing_slash: bool) -> String {
    if trailing_slash && !value.is_empty() {
        format!("{value} \\")
    } else {
        value.to_string()
    }
}

fn render_curl_compact_lines(p: GlassPalette, lines: &[CurlDisplayLine]) -> Vec<AnyElement> {
    lines
        .iter()
        .map(|line| {
            let indent_px = if line.indent { px(14.0) } else { px(0.0) };
            let slash = line.trailing_slash;
            if line.value.contains('\n') {
                let mut value_lines = line.value.lines();
                let first_val = value_lines.next().unwrap_or("").to_string();
                let rest_lines: Vec<String> = value_lines.map(str::to_string).collect();
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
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
                            .items_start()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(p.purple_text)
                                    .child(line.keyword.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(p.green_text)
                                    .child(first_val),
                            ),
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
                let val_text = format_curl_compact_value(&line.value, slash);
                div()
                    .flex_shrink_0()
                    .w_full()
                    .min_w_0()
                    .rounded(px(4.0))
                    .pl(indent_px)
                    .flex()
                    .items_start()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(p.purple_text)
                            .child(line.keyword.clone()),
                    )
                    .children((!val_text.is_empty()).then(|| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(p.green_text)
                            .child(val_text)
                    }))
                    .children((line.value.is_empty() && slash).then(|| {
                        div()
                            .flex_shrink_0()
                            .text_color(p.text_secondary)
                            .child("\\")
                    }))
                    .into_any_element()
            }
        })
        .collect()
}

pub(super) fn render_curl_syntax_block(
    p: GlassPalette,
    preview: &CachedCurlPreview,
    curl_handle: Option<UniformListScrollHandle>,
    req_id: u64,
) -> AnyElement {
    let region_id = SharedString::from(format!("net-curl-code-{req_id}"));
    match preview {
        CachedCurlPreview::Compact(lines) => div()
            .id(region_id.clone())
            .role(Role::Region)
            .accessibility_id(region_id)
            .aria_label("完整 cURL")
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .font_family(MONO_FONT)
            .text_size(px(GlassType::BODY))
            .flex()
            .flex_col()
            .gap_0p5()
            .children(render_curl_compact_lines(p, lines))
            .into_any_element(),
        CachedCurlPreview::Virtualized {
            rows,
            truncated,
            body_bytes,
            widest_idx,
        } => {
            let total_rows = rows.len() + usize::from(*truncated);
            let viewport_h = compute_curl_viewport_height(total_rows);
            let handle = curl_handle.unwrap_or_default();
            let handle_for_wheel = handle.clone();
            let rows_for_list = rows.clone();
            let shown_rows = rows.len();
            let body_size_str = format_byte_size(*body_bytes as u64);

            div()
                .id(region_id.clone())
                .role(Role::Region)
                .accessibility_id(region_id)
                .aria_label("完整 cURL（虚拟化预览）")
                .relative()
                .flex_shrink_0()
                .w_full()
                .h(px(viewport_h))
                .overflow_hidden()
                .on_scroll(move |ev, window, cx| {
                    if handle_nested_scroll_event(&handle_for_wheel, ev, window) {
                        cx.stop_propagation();
                    }
                })
                .child(
                    uniform_list(
                        SharedString::from(format!("net-curl-scroll-{req_id}")),
                        total_rows,
                        move |range, _window, _cx| {
                            range
                                .map(|idx| {
                                    if let Some(row) = rows_for_list.get(idx) {
                                        render_curl_virtual_row(p, row)
                                    } else {
                                        div()
                                            .h(px(CURL_ROW_HEIGHT))
                                            .min_w_full()
                                            .flex()
                                            .items_center()
                                            .whitespace_nowrap()
                                            .text_color(p.amber_text)
                                            .child(format!(
                                                "… 请求体过大（{body_size_str}），预览已截断至前 {shown_rows} 行（为保障流畅），点击「复制 cURL」获取完整命令"
                                            ))
                                            .into_any_element()
                                    }
                                })
                                .collect()
                        },
                    )
                    .size_full()
                    .py_1()
                    .pr_4()
                    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
                    .with_width_from_item(Some(*widest_idx))
                    .track_scroll(&handle)
                    .font_family(MONO_FONT)
                    .text_size(px(GlassType::BODY)),
                )
                .scrollbar(&handle, ScrollbarAxis::Both)
                .into_any_element()
        }
    }
}

fn render_json_key_prefix(p: GlassPalette, key_literal: &str) -> gpui::Div {
    let (key_lit, sep) = format_json_key_literal_parts(key_literal);
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .text_color(p.purple_text)
                .child(key_lit.to_string()),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_color(p.text_secondary)
                .child(sep),
        )
}

fn render_json_tree_row(
    p: GlassPalette,
    req_id: u64,
    row_idx: usize,
    row: VisibleTapeRow,
    tape: &Arc<JsonTape>,
    view: Entity<NetworkWindowView>,
) -> AnyElement {
    let raw = tape.raw_str();
    let node_idx = row.node_idx;
    let node = tape.nodes()[node_idx as usize];
    let indent_px = px((row.depth as f32) * 16.0);
    let comma_el = row.trailing_comma().then(|| {
        div()
            .flex_shrink_0()
            .text_color(p.text_secondary)
            .child(",")
    });
    let key_lit = node.key_literal(raw);
    let key_prefix = key_lit.map(|k| render_json_key_prefix(p, k));

    match row.kind {
        VisibleRowKind::CollapsedContainer => {
            let (open_delim, close_delim, _) = container_delims(node.kind());
            let summary = container_summary(node.kind(), node.child_count());
            let aria_name =
                format_json_container_aria(key_lit, open_delim, Some((&summary, close_delim)));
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
                    view.update(cx, |this, cx| this.toggle_json_node(req_id, node_idx, cx));
                })
                .flex()
                .items_center()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(14.0))
                        .mr_0p5()
                        .text_color(p.text_tertiary)
                        .child("▸"),
                )
                .children(key_prefix)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(open_delim),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .mx_1()
                        .px_1p5()
                        .rounded(px(4.0))
                        .bg(p.subcard_bg)
                        .border_1()
                        .border_color(p.border_hairline)
                        .text_color(p.text_secondary)
                        .child(summary),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(close_delim),
                )
                .children(comma_el)
                .into_any_element()
        }
        VisibleRowKind::OpenContainer => {
            let (open_delim, _, _) = container_delims(node.kind());
            let aria_name = format_json_container_aria(key_lit, open_delim, None);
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
                    view.update(cx, |this, cx| this.toggle_json_node(req_id, node_idx, cx));
                })
                .flex()
                .items_center()
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(14.0))
                        .mr_0p5()
                        .text_color(p.text_tertiary)
                        .child("▾"),
                )
                .children(key_prefix)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(open_delim),
                )
                .into_any_element()
        }
        VisibleRowKind::CloseContainer => {
            let (_, close_delim, _) = container_delims(node.kind());
            div()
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
                        .child(close_delim),
                )
                .children(comma_el)
                .into_any_element()
        }
        VisibleRowKind::EmptyContainer => {
            let (_, _, delims) = container_delims(node.kind());
            div()
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px + px(16.0))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .children(key_prefix)
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(delims),
                )
                .children(comma_el)
                .into_any_element()
        }
        VisibleRowKind::Primitive => {
            let raw_val = node.value_raw(raw);
            let aria_copy = if node.kind() == JsonNodeKind::String && raw_val.len() > 512 {
                truncate_aria_copy_preview(raw_val)
            } else {
                truncate_aria_copy_preview(&tape.primitive_copy_value(node_idx))
            };
            let tape_for_copy = tape.clone();
            let leaf_id = SharedString::from(format!("net-json-leaf-{req_id}-{row_idx}"));
            let val_el = match node.kind() {
                JsonNodeKind::Null => div()
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child("null")
                    .into_any_element(),
                JsonNodeKind::True => div()
                    .flex_shrink_0()
                    .text_color(p.amber_text)
                    .child("true")
                    .into_any_element(),
                JsonNodeKind::False => div()
                    .flex_shrink_0()
                    .text_color(p.amber_text)
                    .child("false")
                    .into_any_element(),
                JsonNodeKind::Number => div()
                    .flex_shrink_0()
                    .text_color(p.accent_text)
                    .child(raw_val.to_string())
                    .into_any_element(),
                JsonNodeKind::String => div()
                    .flex_shrink_0()
                    .text_color(p.green_text)
                    .child(format_json_string_display(raw_val).into_owned())
                    .into_any_element(),
                JsonNodeKind::Object | JsonNodeKind::Array => div()
                    .flex_shrink_0()
                    .text_color(p.text_secondary)
                    .child(raw_val.to_string())
                    .into_any_element(),
            };
            div()
                .id(leaf_id.clone())
                .role(Role::Button)
                .accessibility_id(leaf_id)
                .aria_label(format!("复制字段值 {aria_copy}"))
                .h(px(JSON_ROW_HEIGHT))
                .min_w_full()
                .pl(indent_px + px(16.0))
                .pr_1()
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let v = tape_for_copy.primitive_copy_value(node_idx);
                    view.update(cx, |this, cx| this.copy_text(v, " JSON 值", cx));
                })
                .flex()
                .items_center()
                .whitespace_nowrap()
                .children(key_prefix)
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
    let view_copy_err = view_entity.clone();
    let view_copy_headers = view_entity.clone();
    let rec_for_expand_all = rec.clone();
    let rec_for_copy_resp = rec.clone();

    let body_el = if let Some(err_msg) = &rec.error {
        let err_for_copy = err_msg.clone();
        div()
            .w_full()
            .p_2p5()
            .rounded(px(8.0))
            .bg(p.red_soft_bg)
            .border_1()
            .border_color(p.red_soft_border)
            .flex()
            .items_start()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(p.red_text)
                    .child(format!("请求失败: {err_msg}")),
            )
            .child(
                div()
                    .id(SharedString::from(format!("btn-copy-net-err-{req_id}")))
                    .role(Role::Button)
                    .accessibility_id(SharedString::from(format!("btn-copy-net-err-{req_id}")))
                    .aria_label("复制错误")
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(p.pill_bg())
                    .border_1()
                    .border_color(p.red_soft_border)
                    .hover(move |s| s.border_color(p.border_accent))
                    .text_xs()
                    .text_color(p.red_text)
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        view_copy_err.update(cx, |this, cx| {
                            this.copy_text(err_for_copy.clone(), "错误信息", cx);
                        });
                    })
                    .child("复制错误"),
            )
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
                tape,
                rows,
                truncated,
                widest_idx,
                ..
            } => {
                let total_rows = rows.len() + usize::from(*truncated);
                let tape_for_list = tape.clone();
                let rows_for_list = rows.clone();
                let view_for_rows = view_entity;
                render_virtual_response_scroller(
                    p,
                    req_id,
                    total_rows,
                    *widest_idx,
                    resp_handle,
                    move |idx| {
                        if let Some(&row) = rows_for_list.get(idx) {
                            render_json_tree_row(
                                p,
                                req_id,
                                idx,
                                row,
                                &tape_for_list,
                                view_for_rows.clone(),
                            )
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
                raw,
                line_ranges,
                truncated,
                widest_idx,
            } => {
                let total_rows = line_ranges.len() + usize::from(*truncated);
                let raw_for_list = raw.clone();
                let ranges_for_list = line_ranges.clone();
                render_virtual_response_scroller(
                    p,
                    req_id,
                    total_rows,
                    *widest_idx,
                    resp_handle,
                    move |idx| {
                        if let Some(&(start, end)) = ranges_for_list.get(idx) {
                            let slice = &raw_for_list[start as usize..end as usize];
                            div()
                                .h(px(JSON_ROW_HEIGHT))
                                .min_w_full()
                                .flex()
                                .items_center()
                                .whitespace_nowrap()
                                .child(slice.to_string())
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
        .mx_3()
        .mb_3()
        .p_2p5()
        .rounded(px(GlassRadius::MD))
        .bg(p.subcard_bg)
        .border_1()
        .border_color(p.border_hairline)
        .flex()
        .flex_col()
        .gap_2()
        .text_size(px(GlassType::BODY))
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
                            let rec_ref = rec_for_copy_resp.clone();
                            view_copy_resp.update(cx, |this, cx| {
                                this.copy_response_body(req_id, rec_ref, cx);
                            });
                        })
                        .child("复制结果")
                })),
        )
        .children((headers_open && !headers_text.is_empty()).then(|| {
            let headers_for_copy = headers_text.clone();
            div()
                .flex_shrink_0()
                .w_full()
                .p_2p5()
                .rounded(px(8.0))
                .bg(p.subcard_bg)
                .border_1()
                .border_color(p.border_hairline)
                .flex()
                .items_start()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(MONO_FONT)
                        .text_color(p.text_secondary)
                        .child(headers_text),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("btn-copy-net-headers-{req_id}")))
                        .role(Role::Button)
                        .accessibility_id(SharedString::from(format!(
                            "btn-copy-net-headers-{req_id}"
                        )))
                        .aria_label("复制 Headers")
                        .flex_shrink_0()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.pill_bg())
                        .border_1()
                        .border_color(p.border_hairline)
                        .hover(move |s| s.border_color(p.border_accent))
                        .text_xs()
                        .text_color(p.text_primary)
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            view_copy_headers.update(cx, |this, cx| {
                                this.copy_text(headers_for_copy.clone(), "响应 Headers", cx);
                            });
                        })
                        .child("复制 Headers"),
                )
        }))
        .child(body_el)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_tree_key_and_container_formatting_has_no_leading_space_before_colon() {
        let (lit, sep) = format_json_key_literal_parts("\"data\"");
        assert_eq!(format!("{lit}{sep}"), "\"data\": ");
        assert!(!sep.starts_with(' '));

        let open_aria = format_json_container_aria(Some("\"data\""), "{", None);
        assert_eq!(open_aria, "JSON 节点 \"data\": {");
        assert!(!open_aria.contains("\" :"));

        let collapsed_aria =
            format_json_container_aria(Some("\"items\""), "[", Some(("3 items", "]")));
        assert_eq!(collapsed_aria, "JSON 节点 \"items\": [ 3 items ]");
        assert!(!collapsed_aria.contains("\" :"));
        assert_eq!(
            format_json_container_aria(None, "{", Some(("4 keys", "}"))),
            "JSON 节点 { 4 keys }"
        );
    }

    #[test]
    fn json_tape_primitive_copy_value_unquotes_strings_and_preserves_scalars() {
        let tape = JsonTape::parse(Arc::from(
            r#"{"str":"hello \"world\"","num":42.50,"flag":true,"nil":null}"#,
        ))
        .expect("valid json");
        assert_eq!(tape.primitive_copy_value(1), "hello \"world\"");
        assert_eq!(tape.primitive_copy_value(2), "42.50");
        assert_eq!(tape.primitive_copy_value(3), "true");
        assert_eq!(tape.primitive_copy_value(4), "null");
    }
}
