use super::NetworkWindowView;
use super::json_tree::format_timestamp_hms;
use super::request_card::{badge_pill, method_badge_style, pre_wire_headers_notice, status_badge};
use super::response_view::{ResponseHeightMode, render_curl_syntax_block, render_response_drawer};
use super::store::{CachedCurlPreview, CachedResponseBody};
use crate::views::action_btn;
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassRadius, GlassType, MONO_FONT};
use gpui::{
    AnyElement, Context, CursorStyle, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, UniformListScrollHandle, div, px,
};
use inspector_protocol::NetworkRecord;
use std::sync::Arc;

pub(super) const DEFAULT_DOCK_RATIO: f32 = 0.55;
pub(super) const MIN_DOCK_RATIO: f32 = 0.30;
pub(super) const MAX_DOCK_RATIO: f32 = 0.85;
pub(super) const MAXIMIZED_DOCK_RATIO: f32 = 0.84;
pub(super) const MIN_DOCK_PX: f32 = 160.0;
pub(super) const MIN_LOWER_LIST_PX: f32 = 96.0;
pub(super) const DOCK_DIVIDER_PX: f32 = 10.0;

/// Tracks vertical split ratio, maximize/restore memory, and interactive drag state for the
/// Network Window's sticky pinned request dock.
#[derive(Debug, Clone)]
pub(super) struct StickyDockHeightState {
    pub(super) ratio: f32,
    pre_max_ratio: f32,
    drag_start: Option<(f32, f32)>,
}

impl Default for StickyDockHeightState {
    fn default() -> Self {
        Self {
            ratio: DEFAULT_DOCK_RATIO,
            pre_max_ratio: DEFAULT_DOCK_RATIO,
            drag_start: None,
        }
    }
}

impl StickyDockHeightState {
    pub(super) fn is_maximized(&self) -> bool {
        self.ratio >= 0.80
    }

    pub(super) fn is_dragging(&self) -> bool {
        self.drag_start.is_some()
    }

    pub(super) fn toggle_maximize(&mut self) {
        if self.is_maximized() {
            let target = self.pre_max_ratio.clamp(MIN_DOCK_RATIO, 0.72);
            self.ratio = target;
        } else {
            self.pre_max_ratio = self.ratio.clamp(MIN_DOCK_RATIO, 0.72);
            self.ratio = MAXIMIZED_DOCK_RATIO;
        }
    }

    pub(super) fn begin_drag(&mut self, mouse_y: f32) {
        self.drag_start = Some((mouse_y, self.ratio));
    }

    pub(super) fn update_drag(&mut self, mouse_y: f32, avail_height: f32) -> bool {
        let Some((start_y, start_ratio)) = self.drag_start else {
            return false;
        };
        if avail_height <= 1.0 {
            return false;
        }
        let delta_ratio = (mouse_y - start_y) / avail_height;
        let next = (start_ratio + delta_ratio).clamp(MIN_DOCK_RATIO, MAX_DOCK_RATIO);
        if (next - self.ratio).abs() > 0.001 {
            self.ratio = next;
            true
        } else {
            false
        }
    }

    pub(super) fn end_drag(&mut self) -> bool {
        self.drag_start.take().is_some()
    }

    /// Computes exact sticky dock height in pixels, clamping cleanly so neither the dock nor the
    /// live request stream below collapses on compact windows.
    pub(super) fn dock_height_px(&self, avail_height: f32) -> f32 {
        let usable = (avail_height - DOCK_DIVIDER_PX).max(MIN_DOCK_PX);
        let max_px = (usable - MIN_LOWER_LIST_PX).max(MIN_DOCK_PX);
        (usable * self.ratio.clamp(MIN_DOCK_RATIO, MAX_DOCK_RATIO)).clamp(MIN_DOCK_PX, max_px)
    }
}

impl NetworkWindowView {
    pub(super) fn toggle_pin(&mut self, rec: Arc<NetworkRecord>, cx: &mut Context<Self>) {
        let req_id = rec.request_id;
        let needs_boost =
            rec.response_body_bytes > 0 && rec.response_body.is_none() && !rec.response_body_binary;
        if let Some(gen_id) = self.store.toggle_pin(rec) {
            self.dock_height.end_drag();
            self.schedule_toast_dismiss(gen_id, cx);
        } else {
            self.pinned_resp_scroll = UniformListScrollHandle::new();
            self.pinned_curl_scroll = UniformListScrollHandle::new();
            if needs_boost {
                self.app.read(cx).prioritize_network_body(req_id, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn unpin(&mut self, cx: &mut Context<Self>) {
        self.dock_height.end_drag();
        let gen_id = self.store.unpin();
        self.schedule_toast_dismiss(gen_id, cx);
        cx.notify();
    }

    pub(super) fn toggle_pinned_curl(&mut self, cx: &mut Context<Self>) {
        self.store.toggle_pinned_curl();
        if self.store.pinned_curl_open
            && let Some(rec) = &self.store.pinned_record
            && rec.request_body_bytes > 0
            && rec.request_body.is_none()
            && !rec.request_body_binary
        {
            self.app
                .read(cx)
                .prioritize_network_body(rec.request_id, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_pin_maximize(&mut self, cx: &mut Context<Self>) {
        self.dock_height.toggle_maximize();
        cx.notify();
    }

    pub(super) fn begin_dock_drag(&mut self, mouse_y: f32, cx: &mut Context<Self>) {
        self.dock_height.begin_drag(mouse_y);
        cx.notify();
    }

    pub(super) fn handle_dock_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dock_height.is_dragging() {
            return;
        }
        let y: f32 = ev.position.y.into();
        if self.dock_height.update_drag(y, self.body_avail_height) {
            cx.notify();
        }
    }

    pub(super) fn handle_dock_mouse_up(&mut self, _ev: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.dock_height.end_drag() {
            cx.notify();
        }
    }
}

pub(super) struct StickyPinDockCtx<'a> {
    pub(super) p: GlassPalette,
    pub(super) rec: &'a Arc<NetworkRecord>,
    pub(super) dock_height_px: f32,
    pub(super) is_maximized: bool,
    pub(super) is_dragging: bool,
    pub(super) curl_preview: Option<&'a CachedCurlPreview>,
    pub(super) curl_handle: UniformListScrollHandle,
    pub(super) resp_body: &'a CachedResponseBody,
    pub(super) resp_handle: UniformListScrollHandle,
    pub(super) headers_open: bool,
    pub(super) view_entity: Entity<NetworkWindowView>,
}

pub(super) fn render_sticky_pin_dock(ctx: StickyPinDockCtx<'_>) -> AnyElement {
    let p = ctx.p;
    let rec = ctx.rec;
    let req_id = rec.request_id;
    let (m_bg, m_border, m_fg) = method_badge_style(p, &rec.method);
    let (st_text, st_bg, st_border, st_fg) = status_badge(p, rec);
    let dur_text = rec
        .duration_ms
        .map(|ms| format!("{ms}ms"))
        .unwrap_or_else(|| "请求中...".into());
    let time_text = format_timestamp_hms(rec.started_at_ms, rec.tz_offset_ms);
    let curl_open = ctx.curl_preview.is_some();

    let view_curl = ctx.view_entity.clone();
    let view_max = ctx.view_entity.clone();
    let view_copy = ctx.view_entity.clone();
    let view_unpin = ctx.view_entity.clone();
    let view_drag = ctx.view_entity.clone();
    let rec_for_copy = rec.clone();

    let banner_aria = format!("已固定 {} {}", rec.method, rec.url);
    let max_label = if ctx.is_maximized {
        "还原 ⤡"
    } else {
        "放大 ⤢"
    };
    let max_aria = if ctx.is_maximized {
        "还原固定槽高度"
    } else {
        "放大固定槽结果区"
    };

    let curl_block = ctx.curl_preview.map(|preview| {
        let notice = pre_wire_headers_notice(rec);
        div()
            .id(SharedString::from(format!("pin-dock-curl-wrap-{req_id}")))
            .flex_shrink_0()
            .w_full()
            .max_h(px(164.0))
            .overflow_y_scroll()
            .px_2p5()
            .py_1p5()
            .rounded(px(GlassRadius::MD))
            .bg(p.input_bg)
            .border_1()
            .border_color(p.border_accent)
            .flex()
            .flex_col()
            .gap_1()
            .children(notice.map(|msg| {
                div()
                    .w_full()
                    .px_2()
                    .py_0p5()
                    .rounded(px(GlassRadius::SM))
                    .bg(p.amber_soft_bg)
                    .border_1()
                    .border_color(p.amber_soft_border)
                    .text_size(px(GlassType::CAPTION))
                    .text_color(p.amber_text)
                    .child(msg)
            }))
            .child(render_curl_syntax_block(
                p,
                "pin",
                preview,
                Some(ctx.curl_handle),
                req_id,
            ))
    });

    let response_pane = render_response_drawer(
        p,
        rec,
        ctx.resp_body,
        ctx.resp_handle,
        ctx.headers_open,
        ResponseHeightMode::FillParent,
        "pin",
        ctx.view_entity,
    );

    let header = div()
        .id("net-pin-banner")
        .role(Role::Status)
        .accessibility_id("net-pin-banner")
        .aria_label(banner_aria)
        .flex_shrink_0()
        .w_full()
        .px_3()
        .py_1p5()
        .bg(p.accent_soft_bg)
        .border_b_1()
        .border_color(p.accent_soft_border)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(px(GlassType::BODY))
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
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.accent)
                        .text_size(px(GlassType::CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_on_accent)
                        .child("● 已固定"),
                )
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
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(dur_text),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(GlassType::CAPTION))
                        .text_color(p.text_tertiary)
                        .child(time_text),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(MONO_FONT)
                        .text_color(p.accent_text)
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(rec.url.clone()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1p5()
                .child(action_btn(
                    p,
                    "btn-pin-toggle-curl",
                    if curl_open { "收起 cURL" } else { "cURL" },
                    if curl_open {
                        GlassBtnKind::TintBlue
                    } else {
                        GlassBtnKind::Secondary
                    },
                    true,
                    move |_, _, cx| {
                        view_curl.update(cx, |this, cx| this.toggle_pinned_curl(cx));
                    },
                ))
                .child(
                    action_btn(
                        p,
                        "btn-pin-maximize",
                        max_label,
                        if ctx.is_maximized {
                            GlassBtnKind::TintBlue
                        } else {
                            GlassBtnKind::Secondary
                        },
                        true,
                        move |_, _, cx| {
                            view_max.update(cx, |this, cx| this.toggle_pin_maximize(cx));
                        },
                    )
                    .aria_label(max_aria),
                )
                .child(action_btn(
                    p,
                    "btn-pin-copy-curl",
                    "复制 cURL",
                    GlassBtnKind::Secondary,
                    true,
                    move |_, _, cx| {
                        let rec_ref = rec_for_copy.clone();
                        view_copy.update(cx, |this, cx| this.copy_curl(rec_ref, cx));
                    },
                ))
                .child(action_btn(
                    p,
                    "btn-net-unpin-banner",
                    "取消固定",
                    GlassBtnKind::Secondary,
                    true,
                    move |_, _, cx| {
                        view_unpin.update(cx, |this, cx| this.unpin(cx));
                    },
                )),
        );

    let divider_bar = div()
        .id("net-pin-dock-divider")
        .role(Role::Splitter)
        .accessibility_id("net-pin-dock-divider")
        .aria_label("拖拽调节固定槽高度")
        .flex_shrink_0()
        .w_full()
        .h(px(DOCK_DIVIDER_PX))
        .bg(if ctx.is_dragging {
            p.accent_soft_bg
        } else {
            p.drawer_header_bg
        })
        .border_b_1()
        .border_color(if ctx.is_dragging {
            p.border_accent
        } else {
            p.divider
        })
        .hover(move |s| s.bg(p.accent_soft_bg))
        .cursor(CursorStyle::ResizeUpDown)
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Left, move |ev, _, cx| {
            let y: f32 = ev.position.y.into();
            view_drag.update(cx, |this, cx| this.begin_dock_drag(y, cx));
        })
        .child(
            div()
                .w(px(44.0))
                .h(px(3.0))
                .rounded_full()
                .bg(if ctx.is_dragging {
                    p.accent
                } else {
                    p.border_strong
                }),
        );

    div()
        .id("net-pin-dock-shell")
        .flex_shrink_0()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .id("net-pin-dock")
                .role(Role::Region)
                .accessibility_id("net-pin-dock")
                .aria_label("吸顶固定请求区")
                .w_full()
                .h(px(ctx.dock_height_px))
                .bg(p.surface_bg())
                .border_b_1()
                .border_color(p.border_accent)
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(header)
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .p_2p5()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .overflow_hidden()
                        .children(curl_block)
                        .child(response_pane),
                ),
        )
        .child(divider_bar)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_dock_height_clamps_drag_ratios_and_preserves_lower_list_floor() {
        let mut st = StickyDockHeightState::default();
        assert!(!st.is_maximized());
        let h700 = st.dock_height_px(600.0);
        assert!((h700 - (590.0 * DEFAULT_DOCK_RATIO)).abs() < 1.0);

        // Dragging down expands up to MAX_DOCK_RATIO and never collapses lower list
        st.begin_drag(300.0);
        assert!(st.is_dragging());
        assert!(st.update_drag(700.0, 600.0));
        assert!((st.ratio - MAX_DOCK_RATIO).abs() < 1e-4);
        assert!(st.is_maximized());
        assert!(st.dock_height_px(600.0) <= 600.0 - DOCK_DIVIDER_PX - MIN_LOWER_LIST_PX + 0.5);

        // Dragging far up clamps at MIN_DOCK_RATIO and >= MIN_DOCK_PX
        assert!(st.update_drag(-400.0, 600.0));
        assert!((st.ratio - MIN_DOCK_RATIO).abs() < 1e-4);
        assert!(st.dock_height_px(600.0) >= MIN_DOCK_PX);
        assert!(st.end_drag());
        assert!(!st.is_dragging());
    }

    #[test]
    fn sticky_dock_toggle_maximize_remembers_and_restores_prior_ratio() {
        let mut st = StickyDockHeightState {
            ratio: 0.48,
            ..Default::default()
        };
        st.toggle_maximize();
        assert!(st.is_maximized());
        assert!((st.ratio - MAXIMIZED_DOCK_RATIO).abs() < 1e-4);
        assert!(st.dock_height_px(600.0) > 450.0);

        st.toggle_maximize();
        assert!(!st.is_maximized());
        assert!((st.ratio - 0.48).abs() < 1e-4);
    }
}
