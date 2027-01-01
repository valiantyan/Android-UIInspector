use super::NetworkWindowView;
use super::json_tape::JsonTape;
use super::json_tree::format_timestamp_hms;
use super::response_view::{ResponseHeightMode, render_curl_syntax_block, render_response_drawer};
use super::store::{CachedCurlPreview, CachedResponseBody, DisplayRow, should_copy_curl_async};
use crate::views::glass_chrome::{ToastTone, glass_empty_state};
use crate::views::theme::{GlassPalette, GlassRadius, GlassType, MONO_FONT};
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Rgba, Role, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, div, prelude::FluentBuilder as _, px,
};
use inspector_protocol::{NetworkRecord, NetworkState, RequestHeadersStage, format_byte_size};
use std::sync::Arc;

/// Splits `url` into `(text, is_highlighted)` spans for case-insensitive multi-token search
/// highlighting so matched URL segments get local amber contrast without tinting the whole card.
pub(super) fn split_url_highlight_spans(url: &str, query: &str) -> Vec<(String, bool)> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() || url.is_empty() {
        return vec![(url.to_string(), false)];
    }

    let lower = url.to_ascii_lowercase();
    let mut intervals: Vec<(usize, usize)> = Vec::new();
    for tok in &tokens {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(tok.as_str()) {
            let start = search_from + rel;
            let end = start + tok.len();
            if url.is_char_boundary(start) && url.is_char_boundary(end) {
                intervals.push((start, end));
            }
            search_from = end;
        }
    }
    if intervals.is_empty() {
        return vec![(url.to_string(), false)];
    }

    intervals.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(intervals.len());
    for (s, e) in intervals {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }

    let mut spans = Vec::with_capacity(merged.len() * 2 + 1);
    let mut cursor = 0usize;
    for (s, e) in merged {
        if s > cursor {
            spans.push((url[cursor..s].to_string(), false));
        }
        spans.push((url[s..e].to_string(), true));
        cursor = e;
    }
    if cursor < url.len() {
        spans.push((url[cursor..].to_string(), false));
    }
    spans
}

pub(super) fn pre_wire_headers_notice(rec: &NetworkRecord) -> Option<&'static str> {
    if rec.request_headers_stage != RequestHeadersStage::Application {
        return None;
    }
    Some(match rec.state {
        NetworkState::Failed => {
            "未达网络层（建连/TLS 失败，Bridge 与 networkInterceptors 未执行）· 以下为应用层请求头"
        }
        NetworkState::Pending => "尚未到达网络层 · 以下为应用层请求头，响应后自动更新为最终发包头",
        NetworkState::Completed => "未经过网络层（缓存命中或拦截器短路）· 以下为应用层请求头",
    })
}

pub(super) struct CardRenderCtx<'a> {
    pub(super) p: GlassPalette,
    pub(super) row: &'a DisplayRow,
    pub(super) row_idx: usize,
    pub(super) match_count: usize,
    pub(super) active_row_idx: Option<usize>,
    pub(super) pinned_request_id: Option<u64>,
    pub(super) search_query: &'a str,
    pub(super) curl_preview: Option<&'a CachedCurlPreview>,
    pub(super) curl_handle: Option<UniformListScrollHandle>,
    pub(super) cached_resp: Option<&'a CachedResponseBody>,
    pub(super) resp_handle: Option<UniformListScrollHandle>,
    pub(super) resp_max_h: f32,
    pub(super) headers_open: bool,
    pub(super) view_entity: Entity<NetworkWindowView>,
}

impl NetworkWindowView {
    pub(super) fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(format!("已复制{label}到剪贴板"), ToastTone::Success, cx);
    }

    pub(super) fn toggle_curl(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if self.store.toggle_curl(request_id) {
            let needs_boost = self
                .app
                .read(cx)
                .network_records_snapshot()
                .into_iter()
                .find(|r| r.request_id == request_id)
                .is_some_and(|r| {
                    r.request_body_bytes > 0 && r.request_body.is_none() && !r.request_body_binary
                });
            if needs_boost {
                self.app.read(cx).prioritize_network_body(request_id, cx);
            }
        } else {
            self.curl_scroll_handles.remove(&request_id);
        }
        cx.notify();
    }

    pub(super) fn toggle_response(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if self.store.toggle_response(request_id) {
            let needs_boost = self
                .app
                .read(cx)
                .network_records_snapshot()
                .into_iter()
                .find(|r| r.request_id == request_id)
                .is_some_and(|r| {
                    r.response_body_bytes > 0
                        && r.response_body.is_none()
                        && !r.response_body_binary
                });
            if needs_boost {
                self.app.read(cx).prioritize_network_body(request_id, cx);
            }
        } else {
            self.resp_scroll_handles.remove(&request_id);
        }
        cx.notify();
    }

    pub(super) fn toggle_headers(&mut self, id: u64, cx: &mut Context<Self>) {
        self.store.toggle_headers(id);
        cx.notify();
    }

    pub(super) fn toggle_json_node(&mut self, id: u64, node_idx: u32, cx: &mut Context<Self>) {
        self.store.toggle_json_node(id, node_idx);
        cx.notify();
    }

    pub(super) fn copy_response_body(
        &mut self,
        req_id: u64,
        rec: Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) {
        if rec.response_body_binary {
            return;
        }
        let tape_opt = self.store.cached_json_tape(req_id, &rec);
        let raw_opt = rec.response_body.clone();
        if tape_opt.is_none() && raw_opt.is_none() {
            return;
        }
        let task = cx.background_executor().spawn(async move {
            if let Some(tape) = tape_opt {
                Some(tape.format_pretty())
            } else {
                raw_opt.map(|raw| {
                    JsonTape::parse(Arc::clone(&raw))
                        .map(|tape| tape.format_pretty())
                        .unwrap_or_else(|| raw.to_string())
                })
            }
        });
        cx.spawn(async move |this, cx| {
            if let Some(pretty) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.copy_text(pretty, "响应结果", cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn expand_all_json(
        &mut self,
        id: u64,
        rec: &Arc<NetworkRecord>,
        cx: &mut Context<Self>,
    ) {
        self.store.expand_all_json(id, rec);
        cx.notify();
    }

    pub(super) fn collapse_all_json(&mut self, id: u64, cx: &mut Context<Self>) {
        self.store.collapse_all_json(id);
        cx.notify();
    }

    pub(super) fn copy_curl(&mut self, rec: Arc<NetworkRecord>, cx: &mut Context<Self>) {
        if should_copy_curl_async(&rec) {
            self.show_toast("正在后台生成完整 cURL...", ToastTone::Info, cx);
            let task = cx
                .background_executor()
                .spawn(async move { rec.format_curl() });
            cx.spawn(async move |this, cx| {
                let curl_text = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.copy_text(curl_text, " cURL ", cx);
                });
            })
            .detach();
        } else {
            self.copy_text(rec.format_curl(), " cURL ", cx);
        }
    }
}

pub(super) fn method_badge_style(p: GlassPalette, method: &str) -> (Rgba, Rgba, Rgba) {
    if method.eq_ignore_ascii_case("GET") {
        (p.accent_soft_bg, p.accent_soft_border, p.accent_text)
    } else if method.eq_ignore_ascii_case("POST") {
        (p.green_soft_bg, p.green_soft_border, p.green_text)
    } else if method.eq_ignore_ascii_case("PUT") || method.eq_ignore_ascii_case("PATCH") {
        (p.amber_soft_bg, p.amber_soft_border, p.amber_text)
    } else if method.eq_ignore_ascii_case("DELETE") {
        (p.red_soft_bg, p.red_soft_border, p.red_text)
    } else {
        (p.purple_soft_bg, p.purple_soft_border, p.purple_text)
    }
}

pub(super) fn status_badge(p: GlassPalette, rec: &NetworkRecord) -> (String, Rgba, Rgba, Rgba) {
    if rec.state == NetworkState::Failed || rec.error.is_some() {
        return ("ERR".into(), p.red_soft_bg, p.red_soft_border, p.red_text);
    }
    match rec.status_code {
        None => (
            "PENDING".into(),
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        Some(code) if (200..300).contains(&code) => (
            code.to_string(),
            p.green_soft_bg,
            p.green_soft_border,
            p.green_text,
        ),
        Some(code) if (300..400).contains(&code) => (
            code.to_string(),
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        Some(code) => (
            code.to_string(),
            p.red_soft_bg,
            p.red_soft_border,
            p.red_text,
        ),
    }
}

pub(super) fn badge_pill(
    bg: Rgba,
    border: Rgba,
    fg: Rgba,
    text: String,
    weight: FontWeight,
) -> gpui::Div {
    div()
        .px_1p5()
        .py_0p5()
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_color(fg)
        .font_weight(weight)
        .child(text)
}

pub(super) fn render_empty_list(p: GlassPalette, no_records_yet: bool) -> AnyElement {
    let (title, subtitle) = if no_records_yet {
        (
            "暂无捕获的网络请求",
            "在目标 Debug App 中触发 OkHttp / Retrofit / HttpURLConnection 请求后将自动捕获 URL 与 cURL（不支持 WebView / Flutter / 纯 Native 流量）。",
        )
    } else {
        (
            "没有匹配当前筛选条件的请求",
            "尝试清空搜索关键词或切换方法筛选查看全部请求。",
        )
    };
    glass_empty_state(p, title, subtitle).into_any_element()
}

pub(super) fn render_request_card(ctx: CardRenderCtx<'_>) -> AnyElement {
    let p = ctx.p;
    let rec = &ctx.row.rec;
    let is_match = ctx.row.is_match;
    let req_id = rec.request_id;
    let is_curl_open = ctx.curl_preview.is_some();
    let is_resp_open = ctx.cached_resp.is_some();
    let is_pinned = ctx.pinned_request_id == Some(req_id);
    let is_active_match = ctx.active_row_idx == Some(ctx.row_idx);
    let (m_bg, m_border, m_fg) = method_badge_style(p, &rec.method);
    let (st_text, st_bg, st_border, st_fg) = status_badge(p, rec);
    let dur_text = rec
        .duration_ms
        .map(|ms| format!("{ms}ms"))
        .unwrap_or_else(|| "请求中...".into());
    let time_text = format_timestamp_hms(rec.started_at_ms, rec.tz_offset_ms);
    let has_resp = rec.has_response();
    let req_header_count = rec.request_headers.len();

    let card_border = if is_pinned {
        p.border_accent
    } else if is_active_match {
        p.amber_hover_border
    } else if is_match {
        p.amber_soft_border
    } else if is_curl_open || is_resp_open {
        p.border_strong
    } else {
        p.border_hairline
    };

    let (resp_btn_label, resp_btn_aria) = if !has_resp {
        ("等待响应", "等待响应")
    } else if is_resp_open {
        ("▾ 收起结果", "收起结果")
    } else {
        ("▸ 查看结果", "查看结果")
    };

    let view_pin = ctx.view_entity.clone();
    let view_resp = ctx.view_entity.clone();
    let view_copy_curl = ctx.view_entity.clone();
    let view_curl_toggle = ctx.view_entity.clone();
    let rec_for_pin = rec.clone();
    let rec_for_copy_curl = rec.clone();

    let match_badge = is_match.then(|| {
        let ord = ctx.row.match_ordinal.unwrap_or(0) + 1;
        let text = if is_active_match {
            format!("匹配 {ord}/{}", ctx.match_count)
        } else {
            format!("匹配 #{ord}")
        };
        let id = SharedString::from(format!("net-match-badge-{req_id}"));
        badge_pill(
            p.amber_soft_bg,
            if is_active_match {
                p.amber_hover_border
            } else {
                p.amber_soft_border
            },
            p.amber_text,
            text.clone(),
            if is_active_match {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            },
        )
        .id(id.clone())
        .role(Role::Status)
        .accessibility_id(id)
        .aria_label(text)
    });

    let pre_wire_notice = pre_wire_headers_notice(rec);
    let curl_section: AnyElement = if let Some(preview) = ctx.curl_preview {
        let header_count_label = if pre_wire_notice.is_some() {
            format!("{req_header_count} 应用层头")
        } else {
            format!("{req_header_count} Headers")
        };
        div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .rounded(px(GlassRadius::MD))
            .bg(p.input_bg)
            .border_1()
            .border_color(p.border_accent)
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .id(SharedString::from(format!("net-curl-trigger-{req_id}")))
                    .role(Role::Button)
                    .accessibility_id(SharedString::from(format!("net-curl-trigger-{req_id}")))
                    .aria_label(format!("{} {}", rec.method, rec.url))
                    .aria_expanded(true)
                    .w_full()
                    .pb_1()
                    .border_b_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .cursor_pointer()
                    .text_size(px(GlassType::CAPTION))
                    .text_color(p.text_tertiary)
                    .hover(move |s| s.text_color(p.text_primary))
                    .on_click(move |_, _, cx| {
                        view_curl_toggle.update(cx, |this, cx| this.toggle_curl(req_id, cx));
                    })
                    .child("▾ 完整 cURL（点击此栏收起）")
                    .child(header_count_label),
            )
            .children(pre_wire_notice.map(|notice| {
                let id = SharedString::from(format!("net-prewire-notice-{req_id}"));
                div()
                    .id(id.clone())
                    .role(Role::Status)
                    .accessibility_id(id)
                    .aria_label(notice)
                    .w_full()
                    .px_2()
                    .py_1()
                    .rounded(px(GlassRadius::SM))
                    .bg(p.amber_soft_bg)
                    .border_1()
                    .border_color(p.amber_soft_border)
                    .text_size(px(GlassType::BODY))
                    .text_color(p.amber_text)
                    .child(notice)
            }))
            .child(render_curl_syntax_block(
                p,
                "net",
                preview,
                ctx.curl_handle,
                req_id,
            ))
            .into_any_element()
    } else {
        let hint = if req_header_count > 0 {
            if pre_wire_notice.is_some() {
                format!("展开 cURL ({req_header_count} 应用层头)")
            } else {
                format!("展开 cURL ({req_header_count} Headers)")
            }
        } else {
            "展开 cURL".to_string()
        };
        let url_display: AnyElement = if is_match && !ctx.search_query.trim().is_empty() {
            let spans = split_url_highlight_spans(&rec.url, ctx.search_query);
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .font_family(MONO_FONT)
                .text_size(px(GlassType::BODY))
                .children(spans.into_iter().map(|(seg, hit)| {
                    if hit {
                        div()
                            .flex_shrink_0()
                            .px_0p5()
                            .rounded(px(3.0))
                            .bg(p.amber_soft_bg)
                            .text_color(p.amber_text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(seg)
                    } else {
                        div().flex_shrink_0().text_color(p.green_text).child(seg)
                    }
                }))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .font_family(MONO_FONT)
                .text_size(px(GlassType::BODY))
                .text_color(p.green_text)
                .truncate()
                .child(rec.url.clone())
                .into_any_element()
        };
        div()
            .id(SharedString::from(format!("net-curl-trigger-{req_id}")))
            .role(Role::Button)
            .accessibility_id(SharedString::from(format!("net-curl-trigger-{req_id}")))
            .aria_label(format!("{} {}", rec.method, rec.url))
            .aria_expanded(false)
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .px_3()
            .py_2()
            .rounded(px(GlassRadius::MD))
            .bg(p.input_bg)
            .border_1()
            .border_color(p.border_hairline)
            .hover(move |s| s.border_color(p.border_accent))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .on_click(move |_, _, cx| {
                view_curl_toggle.update(cx, |this, cx| this.toggle_curl(req_id, cx));
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(GlassType::BODY))
                            .text_color(p.text_tertiary)
                            .child("▸"),
                    )
                    .child(url_display),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(GlassType::CAPTION))
                    .text_color(p.text_tertiary)
                    .child(hint),
            )
            .into_any_element()
    };

    let drawer = ctx.cached_resp.map(|resp_body| {
        render_response_drawer(
            p,
            rec,
            resp_body,
            ctx.resp_handle.unwrap_or_default(),
            ctx.headers_open,
            ResponseHeightMode::FixedMax(ctx.resp_max_h),
            "net",
            ctx.view_entity,
        )
    });

    let card_inner = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .p_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_size(px(GlassType::BODY))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(badge_pill(
                                    m_bg,
                                    m_border,
                                    m_fg,
                                    rec.method.clone(),
                                    FontWeight::SEMIBOLD,
                                ))
                                .child(badge_pill(
                                    st_bg,
                                    st_border,
                                    st_fg,
                                    st_text,
                                    FontWeight::MEDIUM,
                                ))
                                .child(div().text_color(p.text_secondary).child(dur_text))
                                .child(
                                    div()
                                        .text_size(px(GlassType::CAPTION))
                                        .text_color(p.text_tertiary)
                                        .child(time_text),
                                )
                                .children((!rec.stack.is_empty()).then(|| {
                                    badge_pill(
                                        p.subcard_bg,
                                        p.border_hairline,
                                        p.text_tertiary,
                                        rec.stack.clone(),
                                        FontWeight::NORMAL,
                                    )
                                }))
                                .children(match_badge)
                                .children(rec.response_body_truncated.then(|| {
                                    badge_pill(
                                        p.amber_soft_bg,
                                        p.amber_soft_border,
                                        p.amber_text,
                                        format!(
                                            "已截断 2MB (原始 {})",
                                            format_byte_size(rec.response_body_bytes)
                                        ),
                                        FontWeight::NORMAL,
                                    )
                                })),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("btn-net-pin-{req_id}")))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "btn-net-pin-{req_id}"
                                        )))
                                        .aria_label(if is_pinned { "已固定" } else { "固定" })
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(if is_pinned {
                                            gpui::Background::from(p.accent_soft_bg)
                                        } else {
                                            p.pill_bg()
                                        })
                                        .border_1()
                                        .border_color(if is_pinned {
                                            p.accent_soft_border
                                        } else {
                                            p.border_hairline
                                        })
                                        .hover(move |s| {
                                            s.bg(if is_pinned {
                                                gpui::Background::from(p.accent_hover_bg)
                                            } else {
                                                p.pill_hover_bg()
                                            })
                                            .border_color(if is_pinned {
                                                p.accent_hover_border
                                            } else {
                                                p.border_strong
                                            })
                                        })
                                        .active(|s| s.opacity(0.84))
                                        .text_color(if is_pinned {
                                            p.accent_text
                                        } else {
                                            p.text_primary
                                        })
                                        .font_weight(if is_pinned {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .cursor_pointer()
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let rec_ref = rec_for_pin.clone();
                                            view_pin.update(cx, |this, cx| {
                                                this.toggle_pin(rec_ref, cx);
                                            });
                                        })
                                        .child(if is_pinned { "● 已固定" } else { "固定" }),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("btn-net-resp-{req_id}")))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "btn-net-resp-{req_id}"
                                        )))
                                        .aria_label(resp_btn_aria)
                                        .aria_expanded(is_resp_open)
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(if !has_resp {
                                            gpui::Background::from(p.pill_disabled_bg)
                                        } else if is_resp_open {
                                            gpui::Background::from(p.accent_soft_bg)
                                        } else {
                                            p.pill_bg()
                                        })
                                        .border_1()
                                        .border_color(if !has_resp {
                                            p.divider
                                        } else if is_resp_open {
                                            p.accent_soft_border
                                        } else {
                                            p.border_hairline
                                        })
                                        .text_color(if !has_resp {
                                            p.text_disabled
                                        } else if is_resp_open {
                                            p.accent_text
                                        } else {
                                            p.text_primary
                                        })
                                        .font_weight(FontWeight::MEDIUM)
                                        .when(has_resp, |d| {
                                            d.cursor_pointer()
                                                .hover(move |s| {
                                                    s.bg(if is_resp_open {
                                                        gpui::Background::from(p.accent_hover_bg)
                                                    } else {
                                                        p.pill_hover_bg()
                                                    })
                                                    .border_color(if is_resp_open {
                                                        p.accent_hover_border
                                                    } else {
                                                        p.border_strong
                                                    })
                                                })
                                                .active(|s| s.opacity(0.84))
                                                .on_click(move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    view_resp.update(cx, |this, cx| {
                                                        this.toggle_response(req_id, cx);
                                                    });
                                                })
                                        })
                                        .child(resp_btn_label),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("btn-copy-curl-{req_id}")))
                                        .role(Role::Button)
                                        .accessibility_id(SharedString::from(format!(
                                            "btn-copy-curl-{req_id}"
                                        )))
                                        .aria_label("复制 cURL")
                                        .px_2p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(p.pill_bg())
                                        .border_1()
                                        .border_color(p.border_hairline)
                                        .hover(move |s| {
                                            s.bg(p.pill_hover_bg()).border_color(p.border_strong)
                                        })
                                        .active(|s| s.opacity(0.84))
                                        .text_color(p.text_primary)
                                        .font_weight(FontWeight::MEDIUM)
                                        .cursor_pointer()
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let rec_ref = rec_for_copy_curl.clone();
                                            view_copy_curl.update(cx, |this, cx| {
                                                this.copy_curl(rec_ref, cx);
                                            });
                                        })
                                        .child("复制 cURL"),
                                ),
                        ),
                )
                .child(curl_section),
        )
        .children(drawer);

    div()
        .w_full()
        .px_3()
        .when(ctx.row_idx == 0, |d| d.pt_3())
        .pb_2p5()
        .child(
            div()
                .id(SharedString::from(format!("net-card-{req_id}")))
                .w_full()
                .flex()
                .flex_row()
                .rounded(px(GlassRadius::LG))
                .bg(p.surface_bg())
                .border_1()
                .border_color(card_border)
                .shadow(p.panel_shadows())
                .overflow_hidden()
                .children(is_match.then(|| {
                    div()
                        .id(SharedString::from(format!("net-match-stripe-{req_id}")))
                        .w(px(3.0))
                        .flex_shrink_0()
                        .bg(if is_active_match {
                            p.amber
                        } else {
                            p.amber_soft_border
                        })
                }))
                .child(card_inner),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(state: NetworkState, stage: RequestHeadersStage) -> NetworkRecord {
        NetworkRecord {
            request_id: 1,
            started_at_ms: 1_700_000_000_000,
            tz_offset_ms: 0,
            duration_ms: Some(10),
            state,
            stack: "OkHttp".into(),
            method: "GET".into(),
            url: "https://10.90.1.50:30402/api/messages/unread/stats".into(),
            request_headers: vec![],
            request_headers_stage: stage,
            request_body: None,
            request_body_bytes: 0,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: None,
            status_code: None,
            status_message: None,
            response_headers: vec![],
            response_body: None,
            response_body_bytes: 0,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: None,
            error: None,
            delta_update: false,
        }
    }

    #[test]
    fn split_url_highlight_spans_marks_case_insensitive_tokens_without_dropping_chars() {
        let spans = split_url_highlight_spans(
            "https://127.0.0.1:8080/api/Workspace/Tokens?mode=dark",
            "workspace tokens",
        );
        let rejoined: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(
            rejoined,
            "https://127.0.0.1:8080/api/Workspace/Tokens?mode=dark"
        );
        let highlighted: Vec<&str> = spans
            .iter()
            .filter_map(|(s, hit)| hit.then_some(s.as_str()))
            .collect();
        assert_eq!(highlighted, vec!["Workspace", "Tokens"]);
    }

    #[test]
    fn pre_wire_notice_distinguishes_application_headers_from_wire_headers() {
        assert!(
            pre_wire_headers_notice(&sample(NetworkState::Completed, RequestHeadersStage::Wire))
                .is_none()
        );
        assert!(
            pre_wire_headers_notice(&sample(NetworkState::Failed, RequestHeadersStage::Wire))
                .is_none()
        );

        let failed_notice = pre_wire_headers_notice(&sample(
            NetworkState::Failed,
            RequestHeadersStage::Application,
        ))
        .expect("pre-connect failed request must warn about application headers");
        assert!(failed_notice.contains("networkInterceptors"));

        let pending_notice = pre_wire_headers_notice(&sample(
            NetworkState::Pending,
            RequestHeadersStage::Application,
        ))
        .expect("pending request must warn about application headers");
        assert!(pending_notice.contains("应用层"));

        let cache_notice = pre_wire_headers_notice(&sample(
            NetworkState::Completed,
            RequestHeadersStage::Application,
        ))
        .expect("cache-only completed request must warn about application headers");
        assert!(cache_notice.contains("缓存"));
    }

    #[test]
    fn format_curl_compact_value_attaches_trailing_slash_inline_without_orphan_line() {
        use super::super::response_view::format_curl_compact_value;

        assert_eq!(
            format_curl_compact_value("'X-AK: very-long-token'", true),
            "'X-AK: very-long-token' \\"
        );
        assert_eq!(
            format_curl_compact_value("'X-AK: very-long-token'", false),
            "'X-AK: very-long-token'"
        );
        assert_eq!(format_curl_compact_value("", true), "");
    }
}
