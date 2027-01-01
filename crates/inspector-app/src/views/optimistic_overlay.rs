use crate::state::optimistic::{OptimisticOverlayState, OptimisticVisualPrediction};
use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::views::canvas_overlay::{CanvasOverlayGeometry, clip_rect_to_stage};
use crate::views::theme::{GlassRadius, GlassType, MONO_FONT};
use gpui::{
    AnyElement, BorderStyle, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, Window, canvas, div, outline,
    point, px, rgba, size,
};
use inspector_protocol::Rect;
use std::cell::Cell;
use std::rc::Rc;

/// Isolated `< 1 ms` DevTools-style optimistic preview overlay mounted directly on the phone stage.
/// Observes ONLY `OptimisticOverlayState` so rapid `+1dp` / color / transform nudges paint dashed
/// prediction boxes, padding/margin color bands, and color swatches immediately without waiting for
/// the 100 ms debounced dirty-rect calibration or re-rendering sibling panels.
pub struct OptimisticCanvasOverlay {
    state: Entity<OptimisticOverlayState>,
    geom: Rc<Cell<CanvasOverlayGeometry>>,
    last_version: u64,
}

impl OptimisticCanvasOverlay {
    pub fn new(
        state: Entity<OptimisticOverlayState>,
        geom: Rc<Cell<CanvasOverlayGeometry>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_ver = state.read(cx).version;
        cx.observe(&state, |this, st, cx| {
            let next_ver = st.read(cx).version;
            if next_ver != this.last_version {
                this.last_version = next_ver;
                cx.notify();
            }
        })
        .detach();
        Self {
            state,
            geom,
            last_version: initial_ver,
        }
    }
}

impl Render for OptimisticCanvasOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::OptimisticCanvasOverlay);
        let preds = self.state.read(cx).predictions.clone();
        if preds.is_empty() {
            return RenderPhaseProbe::wrap(PanelId::OptimisticCanvasOverlay, div().size_0());
        }
        let g = self.geom.get();
        let screen_w = g.screen_w.max(1.0);
        let screen_h = g.screen_h.max(1.0);
        let scale = g.scale.max(0.01);
        let density = if g.density > 0.0 { g.density } else { 3.0 };
        let use_dp = g.use_dp_unit;

        let preds_for_canvas = preds.clone();
        let dashed_canvas = canvas(
            |_bounds, _window, _cx| {},
            move |stage_bounds, _, window, _cx| {
                for pred in &preds_for_canvas {
                    if let Some((x, y, w, h)) =
                        clip_rect_to_stage(pred.predicted_bounds, screen_w, screen_h, scale)
                    {
                        let box_bounds = Bounds {
                            origin: point(
                                stage_bounds.origin.x + px(x),
                                stage_bounds.origin.y + px(y),
                            ),
                            size: size(px(w.max(2.0)), px(h.max(2.0))),
                        };
                        let stroke = if pred.hidden_state.is_some() {
                            rgba(0xF871_71EE)
                        } else if pred.transform_summary.is_some() {
                            rgba(0xA855_F7EE)
                        } else {
                            rgba(0x38BD_F8EE)
                        };
                        window.paint_quad(outline(box_bounds, stroke, BorderStyle::Dashed));
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .top_0()
        .left_0();

        let items: Vec<AnyElement> = preds
            .iter()
            .filter_map(|pred| {
                render_prediction_item(
                    pred, screen_w, screen_h, g.disp_w, g.disp_h, scale, density, use_dp,
                )
            })
            .collect();

        let summary_label = format!("乐观预览 ({} 个控件待校准)", preds.len());
        let overlay = div()
            .id("optimistic-canvas-overlay")
            .role(Role::Status)
            .accessibility_id("optimistic-canvas-overlay")
            .aria_label(summary_label)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(items)
            .child(dashed_canvas);

        RenderPhaseProbe::wrap(PanelId::OptimisticCanvasOverlay, overlay)
    }
}

#[allow(clippy::too_many_arguments)]
fn render_prediction_item(
    pred: &OptimisticVisualPrediction,
    screen_w: f32,
    screen_h: f32,
    disp_w: f32,
    disp_h: f32,
    scale: f32,
    density: f32,
    use_dp: bool,
) -> Option<AnyElement> {
    let (x, y, w, h) = clip_rect_to_stage(pred.predicted_bounds, screen_w, screen_h, scale)?;
    let w = w.max(2.0);
    let h = h.max(2.0);

    // 1. Margin outer amber bands
    let margin_el = pred.has_margin_edit.then(|| {
        let ml = (pred.margin[0].max(0) as f32 * scale).min(64.0);
        let mt = (pred.margin[1].max(0) as f32 * scale).min(64.0);
        let mr = (pred.margin[2].max(0) as f32 * scale).min(64.0);
        let mb = (pred.margin[3].max(0) as f32 * scale).min(64.0);
        let band_color = rgba(0xF59E_0B4A);
        div()
            .absolute()
            .left(px((x - ml).max(0.0)))
            .top(px((y - mt).max(0.0)))
            .w(px((w + ml + mr).min(disp_w)))
            .h(px((h + mt + mb).min(disp_h)))
            .bg(band_color)
            .border_1()
            .border_color(rgba(0xF59E_0BAA))
    });

    // 2. Padding inner emerald bands
    let padding_bands = pred.has_padding_edit.then(|| {
        let pl = (pred.padding[0].max(0) as f32 * scale).min(w * 0.5);
        let pt = (pred.padding[1].max(0) as f32 * scale).min(h * 0.5);
        let pr = (pred.padding[2].max(0) as f32 * scale).min(w * 0.5);
        let pb = (pred.padding[3].max(0) as f32 * scale).min(h * 0.5);
        let pad_bg = rgba(0x10B9_8155);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children((pl > 0.5).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(pl))
                    .h_full()
                    .bg(pad_bg)
            }))
            .children((pr > 0.5).then(|| {
                div()
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(pr))
                    .h_full()
                    .bg(pad_bg)
            }))
            .children((pt > 0.5).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w_full()
                    .h(px(pt))
                    .bg(pad_bg)
            }))
            .children((pb > 0.5).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .bottom_0()
                    .w_full()
                    .h(px(pb))
                    .bg(pad_bg)
            }))
    });

    // 3. Background color swatch or alpha/hidden preview fill
    let fill_color = if pred.hidden_state.is_some() {
        Some(rgba(0x0F17_2AB8))
    } else if let Some(col) = pred.bg_color_rgba {
        Some(rgba(col))
    } else if let Some(a) = pred.alpha {
        let inv_alpha = ((1.0 - a).clamp(0.08, 0.85) * 255.0).round() as u32;
        Some(rgba(0x0B12_2000 | inv_alpha))
    } else {
        Some(rgba(0x38BD_F81C))
    };

    let badge_text = format_prediction_badge(pred, pred.predicted_bounds, density, use_dp);
    let badge_top = if y >= 22.0 {
        -20.0
    } else if y + h + 22.0 <= disp_h {
        h + 2.0
    } else {
        2.0
    };
    let align_right = x > disp_w * 0.52;
    let mut badge = div()
        .absolute()
        .top(px(badge_top))
        .px_1p5()
        .py_0p5()
        .rounded(px(GlassRadius::SM))
        .bg(rgba(0x0C4A_6EE8))
        .border_1()
        .border_color(rgba(0x38BD_F8DD))
        .font_family(MONO_FONT)
        .text_size(px(GlassType::CAPTION))
        .text_color(rgba(0xF0F9_FFFF))
        .whitespace_nowrap()
        .child(badge_text);
    badge = if align_right {
        badge.right_0()
    } else {
        badge.left_0()
    };

    let mut box_el = div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h));
    if let Some(bg) = fill_color {
        box_el = box_el.bg(bg);
    }

    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(margin_el)
            .child(box_el.children(padding_bands).child(badge))
            .into_any_element(),
    )
}

fn format_prediction_badge(
    pred: &OptimisticVisualPrediction,
    r: Rect,
    density: f32,
    use_dp: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(hid) = &pred.hidden_state {
        parts.push(hid.clone());
    }
    if let Some(a) = pred.alpha {
        parts.push(format!("α={a:.2}"));
    }
    if let Some(t) = &pred.transform_summary {
        parts.push(t.clone());
    }
    if parts.is_empty() {
        if use_dp {
            parts.push(format!(
                "⚡ {}×{}dp",
                (r.width() as f32 / density).round() as i32,
                (r.height() as f32 / density).round() as i32
            ));
        } else {
            parts.push(format!("⚡ {}×{}px", r.width(), r.height()));
        }
    }
    parts.join(" · ")
}
