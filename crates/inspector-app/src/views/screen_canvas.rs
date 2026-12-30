use crate::state::{CanvasHoverState, InspectorApp};
use crate::views::theme::{glass_chip, glass_segment_track};
use crate::views::{panel_frame, popover_surface};
use gpui::{
    Anchor, BorderStyle, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div, img, outline, point, px,
    rgb, rgba, size,
};
use inspector_protocol::Rect;
use std::cell::Cell;
use std::rc::Rc;

const FALLBACK_PREVIEW_W: f32 = 340.0;
const FALLBACK_PREVIEW_H: f32 = 620.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct CanvasOverlayGeometry {
    pub screen_w: f32,
    pub screen_h: f32,
    pub disp_w: f32,
    pub disp_h: f32,
    pub scale: f32,
    pub density: f32,
    pub selected_bounds: Option<Rect>,
}

/// Isolated overlay view allocated ONCE in `InspectorApp::new`, observing only `CanvasHoverState`
/// so hovering the phone screen never triggers a full-window `InspectorApp` re-render or entity churn.
pub struct CanvasHoverOverlay {
    app: Entity<InspectorApp>,
    hover: Entity<CanvasHoverState>,
    geom: Rc<Cell<CanvasOverlayGeometry>>,
}

impl CanvasHoverOverlay {
    pub fn new(
        app: Entity<InspectorApp>,
        hover: Entity<CanvasHoverState>,
        geom: Rc<Cell<CanvasOverlayGeometry>>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&hover, |_, _, cx| cx.notify()).detach();
        Self { app, hover, geom }
    }
}

impl Render for CanvasHoverOverlay {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let g = self.geom.get();
        let hover_id = self.hover.read(cx).hover_node_id;
        let app_ref = self.app.read(cx);
        let selected_id = app_ref.selected_node_id;
        let hover_bounds = hover_id
            .filter(|&hid| Some(hid) != selected_id)
            .and_then(|hid| {
                let snap = app_ref.snapshot.as_ref()?;
                let n = if let Some(idx) = &app_ref.snapshot_index {
                    idx.get_node(snap, hid)?
                } else {
                    snap.find_node(hid)?
                };
                Some((n.bounds, n.simple_name.clone()))
            });

        let ruler_guides = match (g.selected_bounds, hover_bounds.as_ref()) {
            (Some(sel), Some((hov, _))) => compute_spacing_guides(sel, *hov, g.density),
            _ => Vec::new(),
        };

        let screen_w = g.screen_w;
        let screen_h = g.screen_h;
        let disp_w = g.disp_w;
        let disp_h = g.disp_h;
        let scale = g.scale;

        div()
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
                    .rounded_sm()
                    .bg(rgba(0x0284c7dd))
                    .text_color(rgb(0xffffff))
                    .text_xs()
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
                        .border_color(rgb(0x38bdf8))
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
                    .bg(rgb(0xf43f5e))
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
                            .rounded_sm()
                            .bg(rgb(0xe11d48))
                            .text_color(rgb(0xffffff))
                            .text_xs()
                            .whitespace_nowrap()
                            .child(guide.label),
                    )
            }))
    }
}

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let (screen_w, screen_h) = app
        .snapshot
        .as_ref()
        .map(|s| (s.screen_width.max(1) as f32, s.screen_height.max(1) as f32))
        .unwrap_or((1080.0, 2400.0));

    let (avail_w, avail_h) = app
        .canvas_container_bounds
        .get()
        .map(|b| {
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            ((w - 12.0).max(160.0), (h - 12.0).max(180.0))
        })
        .unwrap_or((FALLBACK_PREVIEW_W, FALLBACK_PREVIEW_H));

    let fit_scale = (avail_w / screen_w).min(avail_h / screen_h);
    let scale = app.canvas_zoom.unwrap_or(fit_scale).clamp(0.15, 3.0);
    let disp_w = (screen_w * scale).round().max(1.0);
    let disp_h = (screen_h * scale).round().max(1.0);

    let density = app
        .snapshot
        .as_ref()
        .map(|s| s.density)
        .filter(|&d| d > 0.0)
        .unwrap_or(3.0);

    let selected_bounds = app
        .selected_node()
        .map(|n| (n.bounds, n.simple_name.clone()));

    let bounds_overlay = app.show_all_bounds.then(|| {
        let rects = app.cached_visible_rects.clone();
        canvas(
            |_bounds, _window, _cx| {},
            move |stage_bounds, _, window, _cx| {
                let border = rgba(0x38bdf855);
                for &r in rects.iter() {
                    if let Some((x, y, w, h)) = clip_rect_to_stage(r, screen_w, screen_h, scale) {
                        let quad_bounds = Bounds {
                            origin: point(
                                stage_bounds.origin.x + px(x),
                                stage_bounds.origin.y + px(y),
                            ),
                            size: size(px(w.max(1.0)), px(h.max(1.0))),
                        };
                        window.paint_quad(outline(quad_bounds, border, BorderStyle::Solid));
                    }
                }
            },
        )
        .size_full()
        .absolute()
        .top_0()
        .left_0()
    });

    let bounds_store = app.screen_render_bounds.clone();
    let bounds_tracker = canvas(
        move |bounds, _window, _cx| {
            bounds_store.set(Some(bounds));
        },
        |_bounds, _, _window, _cx| {},
    )
    .size_full()
    .absolute()
    .top_0()
    .left_0();

    app.canvas_overlay_geom.set(CanvasOverlayGeometry {
        screen_w,
        screen_h,
        disp_w,
        disp_h,
        scale,
        density,
        selected_bounds: selected_bounds.as_ref().map(|(r, _)| *r),
    });
    let hover_overlay = app.canvas_hover_overlay.clone();

    let hover_for_leave = app.canvas_hover.clone();
    let hover_for_move = app.canvas_hover.clone();
    let stage = div()
        .id("phone-screen-stage")
        .role(Role::Image)
        .accessibility_id("phone-screen-stage")
        .aria_label(format!("手机画面 {}x{}", screen_w as i32, screen_h as i32))
        .relative()
        .w(px(disp_w))
        .h(px(disp_h))
        .rounded(px(16.0))
        .overflow_hidden()
        .bg(p.phone_stage_bg)
        .cursor_crosshair()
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
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
            let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                return;
            };
            let local_x: f32 = (ev.position.x - origin.x).into();
            let local_y: f32 = (ev.position.y - origin.y).into();
            if this.color_picker_active {
                let next_hex =
                    if local_x >= 0.0 && local_y >= 0.0 && local_x <= disp_w && local_y <= disp_h {
                        this.screenshot_image.as_ref().and_then(|img| {
                            sample_bgra_hex(img, local_x / disp_w, local_y / disp_h)
                        })
                    } else {
                        None
                    };
                let changed = this.canvas_hover.read(cx).picked_color_hex != next_hex;
                if changed {
                    hover_for_move.update(cx, |s, cx| {
                        s.picked_color_hex = next_hex;
                        cx.notify();
                    });
                    // Color readout badge in header displays live hex only when picker is active
                    cx.notify();
                }
                return;
            }
            let next_hover =
                if local_x >= 0.0 && local_y >= 0.0 && local_x <= disp_w && local_y <= disp_h {
                    let dev_x = (local_x / scale).round() as i32;
                    let dev_y = (local_y / scale).round() as i32;
                    this.snapshot
                        .as_ref()
                        .and_then(|s| s.hit_test(dev_x, dev_y))
                } else {
                    None
                };
            // Update ONLY the isolated hover overlay entity — zero full-window re-renders!
            hover_for_move.update(cx, |s, cx| {
                if s.hover_node_id != next_hover {
                    s.hover_node_id = next_hover;
                    cx.notify();
                }
            });
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, ev: &MouseDownEvent, _window, cx| {
                let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                    return;
                };
                let local_x: f32 = (ev.position.x - origin.x).into();
                let local_y: f32 = (ev.position.y - origin.y).into();
                if this.color_picker_active {
                    if let Some(hex) = this
                        .screenshot_image
                        .as_ref()
                        .and_then(|img| sample_bgra_hex(img, local_x / disp_w, local_y / disp_h))
                    {
                        this.canvas_hover.update(cx, |s, cx| {
                            s.picked_color_hex = Some(hex.clone());
                            cx.notify();
                        });
                        this.copy_to_clipboard(&hex, "像素色值", cx);
                    }
                    return;
                }
                let dev_x = (local_x / scale).round() as i32;
                let dev_y = (local_y / scale).round() as i32;
                if let Some(stack) = this
                    .snapshot
                    .as_ref()
                    .map(|s| s.hit_test_stack(dev_x, dev_y))
                    .filter(|st| !st.is_empty())
                {
                    let menu_x = local_x.clamp(0.0, disp_w);
                    let menu_y = local_y.clamp(0.0, disp_h);
                    this.close_popovers();
                    this.canvas_hit_menu = Some((menu_x, menu_y, stack));
                    cx.notify();
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                if this.canvas_hit_menu.is_some() {
                    this.canvas_hit_menu = None;
                }
                let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                    return;
                };
                let local_x: f32 = (ev.position.x - origin.x).into();
                let local_y: f32 = (ev.position.y - origin.y).into();
                if this.color_picker_active {
                    if let Some(hex) = this
                        .screenshot_image
                        .as_ref()
                        .and_then(|img| sample_bgra_hex(img, local_x / disp_w, local_y / disp_h))
                    {
                        this.canvas_hover.update(cx, |s, cx| {
                            s.picked_color_hex = Some(hex.clone());
                            cx.notify();
                        });
                        this.copy_to_clipboard(&hex, "像素色值", cx);
                    }
                    return;
                }
                let dev_x = (local_x / scale).round() as i32;
                let dev_y = (local_y / scale).round() as i32;
                if let Some(hit_id) = this
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.hit_test(dev_x, dev_y))
                {
                    this.select_node_from_canvas(hit_id, window, cx);
                    this.set_status(
                        crate::state::StatusLevel::Info,
                        format!("画面拾取 ({dev_x}, {dev_y}) → 节点 #{hit_id}"),
                    );
                    cx.notify();
                }
            }),
        )
        .children(app.screenshot_image.clone().map(|image| {
            img(image)
                .w(px(disp_w))
                .h(px(disp_h))
                .object_fit(ObjectFit::Fill)
        }))
        .child(bounds_tracker)
        .children(bounds_overlay)
        .child(hover_overlay)
        .children(app.canvas_hit_menu.as_ref().and_then(|(mx, my, ids)| {
            let snap = app.snapshot.as_ref()?;
            let can_hide_views = !snap.read_only_mode
                && app.session.is_some()
                && !matches!(
                    app.connection_mode(),
                    Some(inspector_adb::ConnectionMode::ReadOnlyFallback { .. })
                );
            let items: Vec<_> = ids
                .iter()
                .take(10)
                .filter_map(|&nid| {
                    let n = if let Some(idx) = &app.snapshot_index {
                        idx.get_node(snap, nid)?
                    } else {
                        snap.find_node(nid)?
                    };
                    let can_hide_node =
                        can_hide_views && n.kind != inspector_protocol::NodeKind::ComposeNode;
                    let label = n
                        .res_id_name
                        .as_deref()
                        .map(|id| format!("{} @id/{id}", n.simple_name))
                        .unwrap_or_else(|| n.simple_name.clone());
                    Some(
                        div()
                            .id(gpui::SharedString::from(format!("hit-stack-item-{nid}")))
                            .px_2p5()
                            .py_1()
                            .rounded(px(8.0))
                            .text_color(p.text_primary)
                            .hover(move |s| s.bg(p.row_hover_bg))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_xs()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.select_node_from_canvas(nid, window, cx);
                            }))
                            .child(div().min_w_0().truncate().child(label))
                            .children(can_hide_node.then(|| {
                                div()
                                    .id(gpui::SharedString::from(format!("hit-stack-hide-{nid}")))
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(p.amber_soft_bg)
                                    .border_1()
                                    .border_color(p.amber_soft_border)
                                    .hover(move |s| s.bg(p.red_soft_bg))
                                    .text_color(p.amber_text)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.canvas_hit_menu = None;
                                        this.apply_property_edit(
                                            nid,
                                            "visibility".into(),
                                            inspector_protocol::PropertyValue::String(
                                                "GONE".into(),
                                            ),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("隐藏")
                            })),
                    )
                })
                .collect();
            let menu = div()
                .id("popover-canvas-hit-stack")
                .role(Role::Dialog)
                .accessibility_id("popover-canvas-hit-stack")
                .w(px(230.0))
                .max_h(px(320.0))
                .overflow_y_scroll()
                .p_1p5()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_tertiary)
                        .child("重叠控件（顶→底）"),
                )
                .children(items);
            Some(
                div()
                    .absolute()
                    .left(px(*mx))
                    .top(px(*my))
                    .child(popover_surface(
                        p,
                        Anchor::TopLeft,
                        point(px(0.0), px(0.0)),
                        menu,
                        cx.listener(|this, _, _, cx| {
                            this.canvas_hit_menu = None;
                            cx.notify();
                        }),
                    )),
            )
        }))
        .children(selected_bounds.and_then(|(r, name)| {
            let (x, y, w, h) = clip_rect_to_stage(r, screen_w, screen_h, scale)?;
            let coverage = (w * h) / (disp_w * disp_h).max(1.0);
            let align_right = x > disp_w * 0.52;
            let label_top = if y >= 22.0 {
                -20.0
            } else if y + h + 22.0 <= disp_h {
                h + 2.0
            } else {
                2.0
            };

            let mut label_el = div()
                .absolute()
                .top(px(label_top))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(rgb(0x16a34a))
                .text_color(rgb(0xffffff))
                .text_xs()
                .whitespace_nowrap();
            label_el = if align_right {
                label_el.right(px(2.0))
            } else {
                label_el.left(px(2.0))
            };

            let box_el = div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w.max(2.0)))
                .h(px(h.max(2.0)))
                .border_2()
                .border_color(rgb(0x22c55e));

            let box_el = if coverage > 0.8 {
                box_el
            } else {
                box_el.bg(rgba(0x22c55e24))
            };

            let badge_size_text = if app.use_dp_unit {
                format!(
                    "{name} {}×{}dp",
                    (r.width() as f32 / density).round() as i32,
                    (r.height() as f32 / density).round() as i32
                )
            } else {
                format!("{name} {}×{}", r.width(), r.height())
            };
            Some(box_el.child(label_el.child(badge_size_text)))
        }));

    let framed_stage = div()
        .rounded(px(20.0))
        .border_2()
        .border_color(p.phone_bezel_border)
        .shadow(p.panel_shadows())
        .p_0()
        .child(stage);

    let container_bounds_store = app.canvas_container_bounds.clone();
    let container_tracker = canvas(
        move |bounds, _window, _cx| {
            container_bounds_store.set(Some(bounds));
        },
        |_bounds, _, _window, _cx| {},
    )
    .size_full()
    .absolute()
    .top_0()
    .left_0();

    let picked_hex = app.color_picker_active.then(|| {
        app.canvas_hover
            .read(cx)
            .picked_color_hex
            .clone()
            .unwrap_or_else(|| "移动吸色".into())
    });

    panel_frame(p)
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child("实时画面"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .children(picked_hex.map(|hex_txt| {
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.amber_soft_bg)
                                .border_1()
                                .border_color(p.amber_soft_border)
                                .font_family("Menlo")
                                .text_xs()
                                .text_color(p.amber_text)
                                .child(hex_txt)
                        }))
                        .child(
                            div()
                                .id("btn-color-picker")
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(if app.color_picker_active {
                                    p.amber_soft_bg
                                } else {
                                    p.subcard_bg
                                })
                                .border_1()
                                .border_color(if app.color_picker_active {
                                    p.amber_soft_border
                                } else {
                                    p.border_hairline
                                })
                                .text_color(if app.color_picker_active {
                                    p.amber_text
                                } else {
                                    p.text_secondary
                                })
                                .hover(move |s| s.border_color(p.border_accent))
                                .cursor_pointer()
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.color_picker_active = !this.color_picker_active;
                                    if !this.color_picker_active {
                                        this.canvas_hover.update(cx, |s, cx| {
                                            s.picked_color_hex = None;
                                            cx.notify();
                                        });
                                    }
                                    cx.notify();
                                }))
                                .child("取色"),
                        )
                        .child(
                            glass_segment_track(p)
                                .child(
                                    div()
                                        .id("btn-zoom-out")
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .text_color(p.text_secondary)
                                        .hover(move |s| {
                                            s.bg(p.row_hover_bg).text_color(p.text_primary)
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cur = this.canvas_zoom.unwrap_or(fit_scale);
                                            this.canvas_zoom = Some((cur * 0.8).max(0.2));
                                            cx.notify();
                                        }))
                                        .child("−"),
                                )
                                .child(
                                    div()
                                        .id("btn-zoom-fit")
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(if app.canvas_zoom.is_none() {
                                            p.segment_active_bg
                                        } else {
                                            rgba(0x00000000)
                                        })
                                        .text_color(if app.canvas_zoom.is_none() {
                                            p.text_primary
                                        } else {
                                            p.text_secondary
                                        })
                                        .font_weight(if app.canvas_zoom.is_none() {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.canvas_zoom = None;
                                            cx.notify();
                                        }))
                                        .child("适应"),
                                )
                                .child(
                                    div()
                                        .id("btn-zoom-in")
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .text_color(p.text_secondary)
                                        .hover(move |s| {
                                            s.bg(p.row_hover_bg).text_color(p.text_primary)
                                        })
                                        .cursor_pointer()
                                        .text_xs()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let cur = this.canvas_zoom.unwrap_or(fit_scale);
                                            this.canvas_zoom = Some((cur * 1.25).min(2.5));
                                            cx.notify();
                                        }))
                                        .child("+"),
                                ),
                        )
                        .child(
                            glass_chip(p, "toggle-all-bounds", "全部边框", app.show_all_bounds)
                                .aria_label(if app.show_all_bounds {
                                    "全部边框: 开"
                                } else {
                                    "全部边框: 关"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_all_bounds = !this.show_all_bounds;
                                    this.source_config.show_all_bounds = this.show_all_bounds;
                                    this.save_source_config(cx);
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(
            div()
                .id("canvas-scroll")
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_scroll()
                .flex()
                .items_center()
                .justify_center()
                .child(container_tracker)
                .child(if app.snapshot.is_some() {
                    framed_stage.into_any_element()
                } else {
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("等待连接设备并同步手机画面...")
                        .into_any_element()
                }),
        )
}

fn clip_rect_to_stage(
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

fn sample_bgra_hex(img: &gpui::RenderImage, norm_x: f32, norm_y: f32) -> Option<String> {
    let bytes = img.as_bytes(0)?;
    let dim = img.size(0);
    let w: i32 = dim.width.into();
    let h: i32 = dim.height.into();
    sample_bgra_pixel(bytes, w, h, norm_x, norm_y)
}

fn sample_bgra_pixel(bytes: &[u8], w: i32, h: i32, norm_x: f32, norm_y: f32) -> Option<String> {
    if w <= 0 || h <= 0 {
        return None;
    }
    let px_x = (norm_x.clamp(0.0, 0.9999) * w as f32) as usize;
    let px_y = (norm_y.clamp(0.0, 0.9999) * h as f32) as usize;
    let off = (px_y * w as usize + px_x) * 4;
    if off + 3 >= bytes.len() {
        return None;
    }
    let b = bytes[off];
    let g = bytes[off + 1];
    let r = bytes[off + 2];
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}

struct RulerGuide {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    label: String,
}

fn compute_spacing_guides(a: Rect, b: Rect, density: f32) -> Vec<RulerGuide> {
    let mut guides = Vec::new();
    let d = if density > 0.0 { density } else { 3.0 };
    let fmt_dp = |px_dist: i32| format!("{}dp", (px_dist.abs() as f32 / d).round() as i32);

    if a.right < b.left {
        let mid_y = ((a.top.max(b.top) + a.bottom.min(b.bottom)) / 2) as f32;
        guides.push(RulerGuide {
            x1: a.right as f32,
            y1: mid_y,
            x2: b.left as f32,
            y2: mid_y,
            label: fmt_dp(b.left - a.right),
        });
    } else if b.right < a.left {
        let mid_y = ((a.top.max(b.top) + a.bottom.min(b.bottom)) / 2) as f32;
        guides.push(RulerGuide {
            x1: b.right as f32,
            y1: mid_y,
            x2: a.left as f32,
            y2: mid_y,
            label: fmt_dp(a.left - b.right),
        });
    }

    if a.bottom < b.top {
        let mid_x = ((a.left.max(b.left) + a.right.min(b.right)) / 2) as f32;
        guides.push(RulerGuide {
            x1: mid_x,
            y1: a.bottom as f32,
            x2: mid_x,
            y2: b.top as f32,
            label: fmt_dp(b.top - a.bottom),
        });
    } else if b.bottom < a.top {
        let mid_x = ((a.left.max(b.left) + a.right.min(b.right)) / 2) as f32;
        guides.push(RulerGuide {
            x1: mid_x,
            y1: b.bottom as f32,
            x2: mid_x,
            y2: a.top as f32,
            label: fmt_dp(a.top - b.bottom),
        });
    }
    guides
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_rect_to_stage_scales_clamps_and_rejects_offscreen_or_empty() {
        // Interior rect scaled by 0.25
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

        // Partially offscreen rect clamped to [0, screen]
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

        // Completely offscreen or zero/negative area -> None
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
        // Horizontally right of a (gap 48px = 16dp @ 3.0)
        let b_right = Rect {
            left: 148,
            top: 20,
            right: 248,
            bottom: 80,
        };
        let g_r = compute_spacing_guides(a, b_right, 3.0);
        assert_eq!(g_r.len(), 1);
        assert_eq!(g_r[0].x1, 100.0);
        assert_eq!(g_r[0].x2, 148.0);
        assert_eq!(g_r[0].label, "16dp");

        // Symmetric reversed order (b left of a)
        let g_l = compute_spacing_guides(b_right, a, 3.0);
        assert_eq!(g_l.len(), 1);
        assert_eq!(g_l[0].x1, 100.0);
        assert_eq!(g_l[0].x2, 148.0);
        assert_eq!(g_l[0].label, "16dp");

        // Diagonal separation emits BOTH horizontal and vertical guides
        let b_diag = Rect {
            left: 130,
            top: 160,
            right: 230,
            bottom: 260,
        };
        let g_diag = compute_spacing_guides(a, b_diag, 3.0);
        assert_eq!(g_diag.len(), 2);
        assert_eq!(g_diag[0].label, "10dp");
        assert_eq!(g_diag[1].label, "20dp");

        // Overlapping rects produce 0 guides; non-positive density falls back to 3.0
        let overlap = Rect {
            left: 50,
            top: 50,
            right: 150,
            bottom: 150,
        };
        assert!(compute_spacing_guides(a, overlap, 3.0).is_empty());
        assert_eq!(compute_spacing_guides(a, b_right, 0.0)[0].label, "16dp");
    }

    #[test]
    fn sample_bgra_pixel_converts_bgra_clamps_bounds_and_rejects_short_buffers() {
        // 2x2 BGRA image: (0,0)=Red #FF0000, (1,0)=Green #00FF00, (0,1)=Blue #0000FF, (1,1)=#123456
        let buf: Vec<u8> = vec![
            0x00, 0x00, 0xFF, 0xFF, // (0,0) B=00 G=00 R=FF
            0x00, 0xFF, 0x00, 0xFF, // (1,0) B=00 G=FF R=00
            0xFF, 0x00, 0x00, 0xFF, // (0,1) B=FF G=00 R=00
            0x56, 0x34, 0x12, 0xFF, // (1,1) B=56 G=34 R=12
        ];
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.0, 0.0).as_deref(),
            Some("#FF0000")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.9, 0.1).as_deref(),
            Some("#00FF00")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 0.1, 0.9).as_deref(),
            Some("#0000FF")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, 1.5, 1.5).as_deref(),
            Some("#123456")
        );
        assert_eq!(
            sample_bgra_pixel(&buf, 2, 2, -0.5, -0.5).as_deref(),
            Some("#FF0000")
        );
        assert_eq!(sample_bgra_pixel(&buf, 0, 2, 0.5, 0.5), None);
        assert_eq!(sample_bgra_pixel(&buf[..4], 2, 2, 0.9, 0.9), None);
    }
}
