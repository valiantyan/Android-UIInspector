use super::NetworkWindowView;
use super::json_tree::format_timestamp_hms;
use super::response_view::{MONO_FONT, render_curl_syntax_block, render_response_drawer};
use super::store::{CachedCurlPreview, CachedResponseBody, DisplayRow, should_copy_curl_async};
use crate::views::theme::GlassPalette;
use gpui::{
    AnyElement, ClipboardItem, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Rgba, Role, SharedString, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, div, prelude::FluentBuilder as _, px,
};
use inspector_protocol::{NetworkRecord, NetworkState, RequestHeadersStage, format_byte_size};
use std::sync::Arc;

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
    pub(super) curl_preview: Option<&'a CachedCurlPreview>,
    pub(super) curl_handle: Option<UniformListScrollHandle>,
    pub(super) cached_resp: Option<&'a CachedResponseBody>,
    pub(super) resp_handle: Option<UniformListScrollHandle>,
    pub(super) headers_open: bool,
    pub(super) view_entity: Entity<NetworkWindowView>,
}

impl NetworkWindowView {
    pub(super) fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.store
            .set_toast(format!("✓ 已复制{label}到剪贴板"), false);
        cx.notify();
    }

    pub(super) fn toggle_curl(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.store.toggle_curl(request_id) {
            self.curl_scroll_handles.remove(&request_id);
        }
        cx.notify();
    }

    pub(super) fn toggle_response(&mut self, request_id: u64, cx: &mut Context<Self>) {
        if !self.store.toggle_response(request_id) {
            self.resp_scroll_handles.remove(&request_id);
        }
        cx.notify();
    }

    pub(super) fn toggle_headers(&mut self, id: u64, cx: &mut Context<Self>) {
        self.store.toggle_headers(id);
        cx.notify();
    }

    pub(super) fn toggle_json_node(&mut self, id: u64, path: String, cx: &mut Context<Self>) {
        self.store.toggle_json_node(id, path);
        cx.notify();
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
            self.store.set_toast("正在后台生成完整 cURL...", false);
            cx.notify();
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

fn method_badge_style(p: GlassPalette, method: &str) -> (Rgba, Rgba, Rgba) {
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

fn status_badge(p: GlassPalette, rec: &NetworkRecord) -> (String, Rgba, Rgba, Rgba) {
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

fn badge_pill(bg: Rgba, border: Rgba, fg: Rgba, text: String, weight: FontWeight) -> gpui::Div {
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
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1p5()
        .p_6()
        .text_center()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(title),
        )
        .child(div().text_xs().text_color(p.text_secondary).child(subtitle))
        .into_any_element()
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

    let card_bg = if is_match {
        gpui::Background::from(p.amber_soft_bg)
    } else {
        p.surface_bg()
    };
    let card_border = if is_pinned {
        p.border_accent
    } else if is_active_match {
        p.amber_text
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
    let rec_for_copy_curl = rec.clone();

    let match_badge = is_match.then(|| {
        let ord = ctx.row.match_ordinal.unwrap_or(0) + 1;
        let text = if is_active_match {
            format!("🔍 匹配 {ord}/{}", ctx.match_count)
        } else {
            format!("🔍 匹配 #{ord}")
        };
        let id = SharedString::from(format!("net-match-badge-{req_id}"));
        badge_pill(
            p.amber_soft_bg,
            if is_active_match {
                p.amber_text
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
    let curl_body = if let Some(preview) = ctx.curl_preview {
        let header_count_label = if pre_wire_notice.is_some() {
            format!("{req_header_count} 应用层头")
        } else {
            format!("{req_header_count} Headers")
        };
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .w_full()
                    .pb_1()
                    .border_b_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("▾ 完整 cURL（点击收起为 URL）")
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
                    .rounded(px(6.0))
                    .bg(p.amber_soft_bg)
                    .border_1()
                    .border_color(p.amber_soft_border)
                    .text_xs()
                    .text_color(p.amber_text)
                    .child(notice)
            }))
            .child(render_curl_syntax_block(
                p,
                preview,
                ctx.curl_handle,
                req_id,
                is_match,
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
        div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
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
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("▸"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(MONO_FONT)
                            .text_xs()
                            .text_color(p.green_text)
                            .truncate()
                            .child(rec.url.clone()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_xs()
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
            ctx.view_entity,
        )
    });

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
                .flex_col()
                .rounded(px(12.0))
                .bg(card_bg)
                .border_2()
                .border_color(card_border)
                .overflow_hidden()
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
                                .text_xs()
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
                                        .child(div().text_color(p.text_tertiary).child(time_text))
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
                                                .id(SharedString::from(format!(
                                                    "btn-net-pin-{req_id}"
                                                )))
                                                .role(Role::Button)
                                                .accessibility_id(SharedString::from(format!(
                                                    "btn-net-pin-{req_id}"
                                                )))
                                                .aria_label(if is_pinned {
                                                    "已固定"
                                                } else {
                                                    "固定"
                                                })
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
                                                    p.border_accent
                                                } else {
                                                    p.border_hairline
                                                })
                                                .hover(move |s| s.border_color(p.border_accent))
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
                                                    view_pin.update(cx, |this, cx| {
                                                        this.toggle_pin(req_id, cx);
                                                    });
                                                })
                                                .child(if is_pinned {
                                                    "📌 已固定"
                                                } else {
                                                    "📌 固定"
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "btn-net-resp-{req_id}"
                                                )))
                                                .role(Role::Button)
                                                .accessibility_id(SharedString::from(format!(
                                                    "btn-net-resp-{req_id}"
                                                )))
                                                .aria_label(resp_btn_aria)
                                                .aria_expanded(is_resp_open)
                                                .px_2p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(if is_resp_open {
                                                    gpui::Background::from(p.accent_soft_bg)
                                                } else {
                                                    p.pill_bg()
                                                })
                                                .border_1()
                                                .border_color(if is_resp_open {
                                                    p.accent_soft_border
                                                } else {
                                                    p.border_hairline
                                                })
                                                .text_color(if !has_resp {
                                                    p.text_tertiary
                                                } else if is_resp_open {
                                                    p.accent_text
                                                } else {
                                                    p.text_primary
                                                })
                                                .font_weight(FontWeight::MEDIUM)
                                                .cursor_pointer()
                                                .hover(move |s| s.border_color(p.border_accent))
                                                .on_click(move |_, _, cx| {
                                                    cx.stop_propagation();
                                                    view_resp.update(cx, |this, cx| {
                                                        this.toggle_response(req_id, cx);
                                                    });
                                                })
                                                .child(resp_btn_label),
                                        )
                                        .child(
                                            div()
                                                .id(SharedString::from(format!(
                                                    "btn-copy-curl-{req_id}"
                                                )))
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
                                                    s.bg(p.pill_hover_bg())
                                                        .border_color(p.border_accent)
                                                })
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
                        .child(
                            div()
                                .id(SharedString::from(format!("net-curl-trigger-{req_id}")))
                                .role(Role::Button)
                                .accessibility_id(SharedString::from(format!(
                                    "net-curl-trigger-{req_id}"
                                )))
                                .aria_label(format!("{} {}", rec.method, rec.url))
                                .aria_expanded(is_curl_open)
                                .flex_shrink_0()
                                .w_full()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .rounded(px(8.0))
                                .bg(if is_match {
                                    p.amber_soft_bg
                                } else {
                                    p.input_bg
                                })
                                .border_1()
                                .border_color(if is_match {
                                    p.amber_soft_border
                                } else if is_curl_open {
                                    p.border_accent
                                } else {
                                    p.border_hairline
                                })
                                .hover(move |s| s.border_color(p.border_accent))
                                .cursor_pointer()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .on_click(move |_, _, cx| {
                                    view_curl_toggle
                                        .update(cx, |this, cx| this.toggle_curl(req_id, cx));
                                })
                                .child(curl_body),
                        ),
                )
                .children(drawer),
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
}
