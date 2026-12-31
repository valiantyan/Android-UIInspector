use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::state::{CanvasHoverState, InspectorApp};
use crate::views::theme::{GlassRadius, GlassType, MONO_FONT};
use gpui::{
    BoxShadow, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, div, point, px,
};
use inspector_protocol::Rect;
use std::cell::Cell;
use std::rc::Rc;

pub const COLOR_READOUT_WIDTH_PX: f32 = 84.0;
pub const COLOR_READOUT_HEIGHT_PX: f32 = 22.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct CanvasOverlayGeometry {
    pub screen_w: f32,
    pub screen_h: f32,
    pub disp_w: f32,
    pub disp_h: f32,
    pub scale: f32,
    pub density: f32,
    pub use_dp_unit: bool,
    pub selected_bounds: Option<Rect>,
}

/// Isolated overlay view allocated ONCE in `InspectorApp::new`, observing only `hover_node_id`
/// changes on `CanvasHoverState` so hovering the phone screen or tree never triggers a
/// full-window re-render.
pub struct CanvasHoverOverlay {
    app: Entity<InspectorApp>,
    hover: Entity<CanvasHoverState>,
    geom: Rc<Cell<CanvasOverlayGeometry>>,
    last_hover_id: Option<u64>,
}

impl CanvasHoverOverlay {
    pub fn new(
        app: Entity<InspectorApp>,
        hover: Entity<CanvasHoverState>,
        geom: Rc<Cell<CanvasOverlayGeometry>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = hover.read(cx).hover_node_id;
        cx.observe(&hover, |this, hover, cx| {
            let next = hover.read(cx).hover_node_id;
            if next != this.last_hover_id {
                this.last_hover_id = next;
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            hover,
            geom,
            last_hover_id: initial,
        }
    }
}

impl Render for CanvasHoverOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::CanvasHoverOverlay);
        let g = self.geom.get();
        let hover_id = self.hover.read(cx).hover_node_id;
        let app_ref = self.app.read(cx);
        let selected_id = app_ref.selection.selected_node_id;
        let hover_bounds = hover_id
            .filter(|&hid| Some(hid) != selected_id)
            .and_then(|hid| {
                let snap = app_ref.snapshot.snapshot.as_ref()?;
                let n = if let Some(idx) = &app_ref.snapshot.snapshot_index {
                    idx.get_node(snap, hid)?
                } else {
                    snap.find_node(hid)?
                };
                Some((n.bounds, n.simple_name.clone()))
            });

        let ruler_guides = match (g.selected_bounds, hover_bounds.as_ref()) {
            (Some(sel), Some((hov, _))) => {
                compute_spacing_guides(sel, *hov, g.density, g.use_dp_unit)
            }
            _ => Vec::new(),
        };

        let co = app_ref.palette().canvas_overlay;
        let screen_w = g.screen_w;
        let screen_h = g.screen_h;
        let disp_w = g.disp_w;
        let disp_h = g.disp_h;
        let scale = g.scale;

        let hover_halo = vec![BoxShadow {
            color: co.hover_halo.into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        }];
        let ruler_halo = vec![BoxShadow {
            color: co.ruler_halo.into(),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        }];

        let overlay = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(hover_bounds.and_then(|(r, name)| {
                let (x, y, w, h) = clip_rect_to_stage(r, screen_w, screen_h, scale)?;
                let label_y = if y >= 20.0 {
                    -18.0
                } else if y + h + 20.0 <= disp_h {
                    h + 2.0
                } else {
                    2.0
                };
                let align_right = x > disp_w * 0.55;
                let mut badge = div()
                    .absolute()
                    .top(px(label_y))
                    .px_1()
                    .py_0p5()
                    .rounded(px(GlassRadius::SM))
                    .bg(co.hover_badge_bg)
                    .border_1()
                    .border_color(co.hover_halo)
                    .text_color(co.hover_badge_fg)
                    .text_size(px(GlassType::CAPTION))
                    .whitespace_nowrap();
                badge = if align_right {
                    badge.right_0()
                } else {
                    badge.left_0()
                };
                Some(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w.max(2.0)))
                        .h(px(h.max(2.0)))
                        .border_1()
                        .border_color(co.hover_stroke)
                        .shadow(hover_halo)
                        .child(badge.child(name)),
                )
            }))
            .children(ruler_guides.into_iter().map(|guide| {
                let x1 = guide.x1 * scale;
                let y1 = guide.y1 * scale;
                let x2 = guide.x2 * scale;
                let y2 = guide.y2 * scale;
                let is_horiz = (y2 - y1).abs() < 0.5;
                let len = if is_horiz {
                    (x2 - x1).abs().max(1.0)
                } else {
                    (y2 - y1).abs().max(1.0)
                };
                let lx = x1.min(x2);
                let ly = y1.min(y2);
                div()
                    .absolute()
                    .left(px(lx))
                    .top(px(ly))
                    .w(px(if is_horiz { len } else { 1.5 }))
                    .h(px(if is_horiz { 1.5 } else { len }))
                    .bg(co.ruler_line)
                    .shadow(ruler_halo.clone())
                    .child(
                        div()
                            .absolute()
                            .left(px(if is_horiz {
                                (len * 0.5 - 14.0).max(0.0)
                            } else {
                                3.0
                            }))
                            .top(px(if is_horiz {
                                -15.0
                            } else {
                                (len * 0.5 - 8.0).max(0.0)
                            }))
                            .px_1()
                            .rounded(px(GlassRadius::SM))
                            .bg(co.ruler_badge_bg)
                            .border_1()
                            .border_color(co.ruler_halo)
                            .text_color(co.ruler_badge_fg)
                            .text_size(px(GlassType::CAPTION))
                            .whitespace_nowrap()
                            .child(guide.label),
                    )
            }));

        RenderPhaseProbe::wrap(PanelId::CanvasHoverOverlay, overlay)
    }
}

/// Isolated fixed-size `.cached()` color readout badge observing only color-picker updates on
/// `CanvasHoverState` so pixel-sampling mouse moves never notify `InspectorApp` or sibling panels.
pub struct ColorReadoutBadge {
    app: Entity<InspectorApp>,
    hover: Entity<CanvasHoverState>,
    last_active: bool,
    last_hex: Option<String>,
}

impl ColorReadoutBadge {
    pub fn new(
        app: Entity<InspectorApp>,
        hover: Entity<CanvasHoverState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial = hover.read(cx).clone();
        cx.observe(&hover, |this, hover, cx| {
            let s = hover.read(cx);
            if s.color_picker_active != this.last_active || s.picked_color_hex != this.last_hex {
                this.last_active = s.color_picker_active;
                this.last_hex = s.picked_color_hex.clone();
                cx.notify();
            }
        })
        .detach();
        Self {
            app,
            hover,
            last_active: initial.color_picker_active,
            last_hex: initial.picked_color_hex,
        }
    }
}

impl Render for ColorReadoutBadge {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::ColorReadoutBadge);
        let p = self.app.read(cx).palette();
        let hex_txt = self
            .hover
            .read(cx)
            .picked_color_hex
            .clone()
            .unwrap_or_else(|| "移动吸色".into());

        let badge = div()
            .id("color-readout-badge")
            .role(Role::Status)
            .accessibility_id("color-readout-badge")
            .aria_label(hex_txt.clone())
            .size_full()
            .px_2()
            .rounded_full()
            .bg(p.amber_soft_bg)
            .border_1()
            .border_color(p.amber_soft_border)
            .flex()
            .items_center()
            .justify_center()
            .font_family(MONO_FONT)
            .text_size(px(GlassType::CAPTION))
            .text_color(p.amber_text)
            .whitespace_nowrap()
            .child(hex_txt);

        RenderPhaseProbe::wrap(PanelId::ColorReadoutBadge, badge)
    }
}

pub fn clip_rect_to_stage(
    r: Rect,
    screen_w: f32,
    screen_h: f32,
    scale: f32,
) -> Option<(f32, f32, f32, f32)> {
    let left = (r.left as f32).clamp(0.0, screen_w);
    let top = (r.top as f32).clamp(0.0, screen_h);
    let right = (r.right as f32).clamp(0.0, screen_w);
    let bottom = (r.bottom as f32).clamp(0.0, screen_h);
    let w = right - left;
    let h = bottom - top;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    Some((left * scale, top * scale, w * scale, h * scale))
}

pub struct RulerGuide {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub label: String,
}

fn rect_contains_rect(outer: Rect, inner: Rect) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
        && outer != inner
}

pub fn compute_spacing_guides(a: Rect, b: Rect, density: f32, use_dp: bool) -> Vec<RulerGuide> {
    let mut guides = Vec::new();
    let d = if density > 0.0 { density } else { 3.0 };
    let fmt_dist = |px_dist: i32| {
        if use_dp {
            format!("{}dp", (px_dist.abs() as f32 / d).round() as i32)
        } else {
            format!("{}px", px_dist.abs())
        }
    };

    let containment = if rect_contains_rect(a, b) {
        Some((a, b))
    } else if rect_contains_rect(b, a) {
        Some((b, a))
    } else {
        None
    };
    if let Some((outer, inner)) = containment {
        let mid_x = ((inner.left + inner.right) / 2) as f32;
        let mid_y = ((inner.top + inner.bottom) / 2) as f32;
        if inner.left > outer.left {
            guides.push(RulerGuide {
                x1: outer.left as f32,
                y1: mid_y,
                x2: inner.left as f32,
                y2: mid_y,
                label: fmt_dist(inner.left - outer.left),
            });
        }
        if outer.right > inner.right {
            guides.push(RulerGuide {
                x1: inner.right as f32,
                y1: mid_y,
                x2: outer.right as f32,
                y2: mid_y,
                label: fmt_dist(outer.right - inner.right),
            });
        }
        if inner.top > outer.top {
            guides.push(RulerGuide {
                x1: mid_x,
                y1: outer.top as f32,
                x2: mid_x,
                y2: inner.top as f32,
                label: fmt_dist(inner.top - outer.top),
            });
        }
        if outer.bottom > inner.bottom {
            guides.push(RulerGuide {
                x1: mid_x,
                y1: inner.bottom as f32,
                x2: mid_x,
                y2: outer.bottom as f32,
                label: fmt_dist(outer.bottom - inner.bottom),
            });
        }
        return guides;
    }

    if a.right < b.left {
        let mid_y = ((a.top.max(b.top) + a.bottom.min(b.bottom)) / 2) as f32;
        guides.push(RulerGuide {
            x1: a.right as f32,
            y1: mid_y,
            x2: b.left as f32,
            y2: mid_y,
            label: fmt_dist(b.left - a.right),
        });
    } else if b.right < a.left {
        let mid_y = ((a.top.max(b.top) + a.bottom.min(b.bottom)) / 2) as f32;
        guides.push(RulerGuide {
            x1: b.right as f32,
            y1: mid_y,
            x2: a.left as f32,
            y2: mid_y,
            label: fmt_dist(a.left - b.right),
        });
    }

    if a.bottom < b.top {
        let mid_x = ((a.left.max(b.left) + a.right.min(b.right)) / 2) as f32;
        guides.push(RulerGuide {
            x1: mid_x,
            y1: a.bottom as f32,
            x2: mid_x,
            y2: b.top as f32,
            label: fmt_dist(b.top - a.bottom),
        });
    } else if b.bottom < a.top {
        let mid_x = ((a.left.max(b.left) + a.right.min(b.right)) / 2) as f32;
        guides.push(RulerGuide {
            x1: mid_x,
            y1: b.bottom as f32,
            x2: mid_x,
            y2: a.top as f32,
            label: fmt_dist(a.top - b.bottom),
        });
    }
    guides
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_rect_to_stage_scales_clamps_and_rejects_offscreen_or_empty() {
        let r = Rect {
            left: 100,
            top: 200,
            right: 500,
            bottom: 600,
        };
        assert_eq!(
            clip_rect_to_stage(r, 1080.0, 2400.0, 0.25),
            Some((25.0, 50.0, 100.0, 100.0))
        );

        let partial = Rect {
            left: -50,
            top: 2300,
            right: 200,
            bottom: 2600,
        };
        assert_eq!(
            clip_rect_to_stage(partial, 1080.0, 2400.0, 0.5),
            Some((0.0, 1150.0, 100.0, 50.0))
        );

        assert_eq!(
            clip_rect_to_stage(
                Rect {
                    left: 1200,
                    top: 0,
                    right: 1500,
                    bottom: 100,
                },
                1080.0,
                2400.0,
                0.5
            ),
            None
        );
        assert_eq!(
            clip_rect_to_stage(
                Rect {
                    left: 100,
                    top: 100,
                    right: 100,
                    bottom: 200,
                },
                1080.0,
                2400.0,
                0.5
            ),
            None
        );
    }

    #[test]
    fn compute_spacing_guides_handles_all_directions_overlap_and_density_fallback() {
        let a = Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let b_right = Rect {
            left: 148,
            top: 20,
            right: 248,
            bottom: 80,
        };
        let g_r = compute_spacing_guides(a, b_right, 3.0, true);
        assert_eq!(g_r.len(), 1);
        assert_eq!(g_r[0].x1, 100.0);
        assert_eq!(g_r[0].x2, 148.0);
        assert_eq!(g_r[0].label, "16dp");
        assert_eq!(
            compute_spacing_guides(a, b_right, 3.0, false)[0].label,
            "48px"
        );

        let g_l = compute_spacing_guides(b_right, a, 3.0, true);
        assert_eq!(g_l.len(), 1);
        assert_eq!(g_l[0].label, "16dp");

        let b_diag = Rect {
            left: 130,
            top: 160,
            right: 230,
            bottom: 260,
        };
        let g_diag = compute_spacing_guides(a, b_diag, 3.0, true);
        assert_eq!(g_diag.len(), 2);
        assert_eq!(g_diag[0].label, "10dp");
        assert_eq!(g_diag[1].label, "20dp");

        let parent = Rect {
            left: 0,
            top: 0,
            right: 300,
            bottom: 200,
        };
        let child = Rect {
            left: 30,
            top: 15,
            right: 240,
            bottom: 140,
        };
        let insets_dp: Vec<String> = compute_spacing_guides(parent, child, 3.0, true)
            .into_iter()
            .map(|g| g.label)
            .collect();
        assert_eq!(insets_dp, vec!["10dp", "20dp", "5dp", "20dp"]);
        let insets_px: Vec<String> = compute_spacing_guides(child, parent, 3.0, false)
            .into_iter()
            .map(|g| g.label)
            .collect();
        assert_eq!(insets_px, vec!["30px", "60px", "15px", "60px"]);

        let overlap = Rect {
            left: 50,
            top: 50,
            right: 150,
            bottom: 150,
        };
        assert!(compute_spacing_guides(a, overlap, 3.0, true).is_empty());
        assert_eq!(
            compute_spacing_guides(a, b_right, 0.0, true)[0].label,
            "16dp"
        );
    }
}
