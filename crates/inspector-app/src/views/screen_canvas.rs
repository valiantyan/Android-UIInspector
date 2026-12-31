use crate::state::render_profiler::{
    PanelId, RenderPhaseProbe, embed_cached_fixed, record_panel_render,
};
use crate::state::screenshot::ScreenshotSurface;
use crate::state::{InspectorApp, PanelMask, StatusLevel};
use crate::views::canvas_overlay::{
    COLOR_READOUT_HEIGHT_PX, COLOR_READOUT_WIDTH_PX, CanvasOverlayGeometry, clip_rect_to_stage,
};
use crate::views::glass_chrome::{glass_empty_state, glass_segment_item};
use crate::views::theme::{GlassRadius, GlassType, MONO_FONT, glass_chip, glass_segment_track};
use crate::views::{panel_frame, popover_surface};
use gpui::{
    Anchor, AnyElement, BorderStyle, Bounds, BoxShadow, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit,
    ParentElement, Render, Role, StatefulInteractiveElement, Styled, StyledImage, Window, canvas,
    div, img, outline, point, px, size,
};
use std::sync::Arc;

const FALLBACK_PREVIEW_W: f32 = 340.0;
const FALLBACK_PREVIEW_H: f32 = 620.0;

/// Isolated definite-size `.cached()` phone screen canvas panel with zero-copy NV12/BGRA
/// screenshot rendering and isolated `CanvasHoverOverlay` / `ColorReadoutBadge`.
pub struct ScreenCanvasPanel {
    app: Entity<InspectorApp>,
}

impl ScreenCanvasPanel {
    pub fn new(app: Entity<InspectorApp>) -> Self {
        Self { app }
    }
}

fn render_screenshot_surface(
    surface: Arc<ScreenshotSurface>,
    disp_w: f32,
    disp_h: f32,
) -> AnyElement {
    match surface.as_ref() {
        #[cfg(target_os = "macos")]
        ScreenshotSurface::Nv12 { buffer, .. } => {
            let buf = buffer.clone();
            canvas(
                |_bounds, _window, _cx| {},
                move |bounds, _, window, _cx| {
                    window.paint_surface(bounds, buf.clone());
                },
            )
            .w(px(disp_w))
            .h(px(disp_h))
            .into_any_element()
        }
        ScreenshotSurface::RenderImage(image) => img(image.clone())
            .w(px(disp_w))
            .h(px(disp_h))
            .object_fit(ObjectFit::Fill)
            .into_any_element(),
    }
}

impl Render for ScreenCanvasPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::ScreenCanvas);

        let app_entity = self.app.clone();
        let app = self.app.read(cx);
        let p = app.palette();
        let (screen_w, screen_h) = app
            .snapshot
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
        let scale = app
            .selection
            .canvas_zoom
            .unwrap_or(fit_scale)
            .clamp(0.15, 3.0);
        let disp_w = (screen_w * scale).round().max(1.0);
        let disp_h = (screen_h * scale).round().max(1.0);

        let density = app
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);

        let selected_bounds = app
            .selected_node()
            .map(|n| (n.bounds(), n.simple_name().to_string()));

        let co = p.canvas_overlay;
        let bounds_overlay = app.selection.show_all_bounds.then(|| {
            let rects = app.snapshot.cached_visible_rects.clone();
            let border = co.all_bounds_stroke;
            canvas(
                |_bounds, _window, _cx| {},
                move |stage_bounds, _, window, _cx| {
                    for &r in rects.iter() {
                        if let Some((x, y, w, h)) = clip_rect_to_stage(r, screen_w, screen_h, scale)
                        {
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
            use_dp_unit: app.selection.use_dp_unit,
            selected_bounds: selected_bounds.as_ref().map(|(r, _)| *r),
        });
        let hover_overlay = app.canvas_hover_overlay.clone();
        let optimistic_overlay = app.optimistic_canvas_overlay.clone();
        let color_badge = app.color_readout_badge.clone();
        let color_picker_active = app.selection.color_picker_active;
        let show_all_bounds = app.selection.show_all_bounds;
        let optimistic_rendering = app.edits.optimistic_rendering;
        let has_snapshot = app.snapshot.snapshot.is_some();
        let canvas_zoom_is_none = app.selection.canvas_zoom.is_none();
        let use_dp_unit = app.selection.use_dp_unit;
        let screenshot_surface = app.snapshot.screenshot.clone();

        let hover_for_leave = app.canvas_hover.clone();
        let hover_for_move = app.canvas_hover.clone();
        let app_for_move = app_entity.clone();
        let app_for_rclick = app_entity.clone();
        let app_for_lclick = app_entity.clone();

        let hit_menu_el = app
            .selection
            .canvas_hit_menu
            .as_ref()
            .and_then(|(mx, my, ids)| {
                let snap = app.snapshot.snapshot.as_ref()?;
                let can_hide_views = !snap.read_only_mode
                    && app.session.session.is_some()
                    && !matches!(
                        app.connection_mode(),
                        Some(inspector_adb::ConnectionMode::ReadOnlyFallback { .. })
                    );
                let hover_for_stack = app.canvas_hover.clone();
                let items: Vec<_> = ids
                    .iter()
                    .filter_map(|&nid| {
                        let n = snap.get_node(nid)?;
                        let can_hide_node =
                            can_hide_views && n.kind() != inspector_protocol::NodeKind::ComposeNode;
                        let label = n
                            .res_id_name()
                            .map(|id| format!("{} @id/{id}", n.simple_name()))
                            .unwrap_or_else(|| n.simple_name().to_string());
                        let hover_item = hover_for_stack.clone();
                        let app_select = app_entity.clone();
                        let app_hide = app_entity.clone();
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
                                .on_hover(move |hovered: &bool, _window, cx| {
                                    hover_item.update(cx, |s, cx| {
                                        if *hovered {
                                            if s.hover_node_id != Some(nid) {
                                                s.hover_node_id = Some(nid);
                                                cx.notify();
                                            }
                                        } else if s.hover_node_id == Some(nid) {
                                            s.hover_node_id = None;
                                            cx.notify();
                                        }
                                    });
                                })
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    app_select.update(cx, |this, cx| {
                                        this.select_node_from_canvas(nid, window, cx);
                                    });
                                })
                                .child(div().min_w_0().truncate().child(label))
                                .children(can_hide_node.then(|| {
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "hit-stack-hide-{nid}"
                                        )))
                                        .flex_shrink_0()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(p.amber_soft_bg)
                                        .border_1()
                                        .border_color(p.amber_soft_border)
                                        .hover(move |s| s.bg(p.red_soft_bg))
                                        .text_color(p.amber_text)
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            app_hide.update(cx, |this, cx| {
                                                this.selection.canvas_hit_menu = None;
                                                this.apply_property_edit(
                                                    nid,
                                                    "visibility".into(),
                                                    inspector_protocol::PropertyValue::String(
                                                        "GONE".into(),
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            });
                                        })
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
                let app_dismiss = app_entity.clone();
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
                            move |_, _, cx| {
                                app_dismiss.update(cx, |this, cx| {
                                    this.selection.canvas_hit_menu = None;
                                    this.notify_panels(PanelMask::CANVAS, cx);
                                });
                            },
                        )),
                )
            });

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
            .on_mouse_move(move |ev: &MouseMoveEvent, _window, cx| {
                let (origin, picker_on, shot, snap) = {
                    let this = app_for_move.read(cx);
                    let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                        return;
                    };
                    (
                        origin,
                        this.selection.color_picker_active,
                        this.snapshot.screenshot.clone(),
                        this.snapshot.snapshot.clone(),
                    )
                };
                let local_x: f32 = (ev.position.x - origin.x).into();
                let local_y: f32 = (ev.position.y - origin.y).into();
                if picker_on {
                    let next_hex = if local_x >= 0.0
                        && local_y >= 0.0
                        && local_x <= disp_w
                        && local_y <= disp_h
                    {
                        shot.as_ref()
                            .and_then(|s| s.sample_pixel_hex(local_x / disp_w, local_y / disp_h))
                    } else {
                        None
                    };
                    // Update ONLY the isolated hover/readout entity — zero sibling panel re-renders!
                    hover_for_move.update(cx, |s, cx| {
                        if s.picked_color_hex != next_hex {
                            s.picked_color_hex = next_hex;
                            cx.notify();
                        }
                    });
                    return;
                }
                let next_hover =
                    if local_x >= 0.0 && local_y >= 0.0 && local_x <= disp_w && local_y <= disp_h {
                        let dev_x = (local_x / scale).round() as i32;
                        let dev_y = (local_y / scale).round() as i32;
                        snap.as_ref().and_then(|s| s.hit_test(dev_x, dev_y))
                    } else {
                        None
                    };
                hover_for_move.update(cx, |s, cx| {
                    if s.hover_node_id != next_hover {
                        s.hover_node_id = next_hover;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(
                MouseButton::Right,
                move |ev: &MouseDownEvent, _window, cx| {
                    app_for_rclick.update(cx, |this, cx| {
                        let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                            return;
                        };
                        let local_x: f32 = (ev.position.x - origin.x).into();
                        let local_y: f32 = (ev.position.y - origin.y).into();
                        if this.selection.color_picker_active {
                            if let Some(hex) = this.snapshot.screenshot.as_ref().and_then(|s| {
                                s.sample_pixel_hex(local_x / disp_w, local_y / disp_h)
                            }) {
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
                            .snapshot
                            .as_ref()
                            .map(|s| s.hit_test_stack(dev_x, dev_y))
                            .filter(|st| !st.is_empty())
                        {
                            let menu_x = local_x.clamp(0.0, disp_w);
                            let menu_y = local_y.clamp(0.0, disp_h);
                            this.close_popovers();
                            this.selection.canvas_hit_menu = Some((menu_x, menu_y, stack));
                            this.notify_panels(PanelMask::CANVAS | PanelMask::TOOLBAR, cx);
                        }
                    });
                },
            )
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
                app_for_lclick.update(cx, |this, cx| {
                    if this.selection.canvas_hit_menu.is_some() {
                        this.selection.canvas_hit_menu = None;
                    }
                    let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                        return;
                    };
                    let local_x: f32 = (ev.position.x - origin.x).into();
                    let local_y: f32 = (ev.position.y - origin.y).into();
                    if this.selection.color_picker_active {
                        if let Some(hex) =
                            this.snapshot.screenshot.as_ref().and_then(|s| {
                                s.sample_pixel_hex(local_x / disp_w, local_y / disp_h)
                            })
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
                        .snapshot
                        .as_ref()
                        .and_then(|s| s.hit_test(dev_x, dev_y))
                    {
                        this.select_node_from_canvas(hit_id, window, cx);
                        this.set_status(
                            StatusLevel::Info,
                            format!("画面拾取 ({dev_x}, {dev_y}) → 节点 #{hit_id}"),
                        );
                        this.notify_panels(PanelMask::STATUS, cx);
                    }
                });
            })
            .children(
                screenshot_surface.map(|surf| render_screenshot_surface(surf, disp_w, disp_h)),
            )
            .child(bounds_tracker)
            .children(bounds_overlay)
            .child(optimistic_overlay)
            .child(hover_overlay)
            .children(hit_menu_el)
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
                    .rounded(px(GlassRadius::SM))
                    .bg(co.selected_badge_bg)
                    .border_1()
                    .border_color(co.selected_halo)
                    .text_color(co.selected_badge_fg)
                    .text_size(px(GlassType::CAPTION))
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
                    .border_color(co.selected_stroke)
                    .shadow(vec![BoxShadow {
                        color: co.selected_halo.into(),
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(1.0),
                        inset: false,
                    }]);

                let box_el = if coverage > 0.8 {
                    box_el
                } else {
                    box_el.bg(co.selected_fill)
                };

                let badge_size_text = if use_dp_unit {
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

        let zoom_pct = ((scale / fit_scale.max(0.01)) * 100.0).round() as i32;
        let zoom_pct_text = format!("{zoom_pct}%");
        let is_overflowing = disp_w > avail_w || disp_h > avail_h;

        let app_picker = app_entity.clone();
        let app_zout = app_entity.clone();
        let app_zfit = app_entity.clone();
        let app_zin = app_entity.clone();
        let app_opt = app_entity.clone();
        let app_bounds = app_entity;

        let panel = panel_frame(p)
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
                            .text_size(px(GlassType::TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child("实时画面"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .children(color_picker_active.then(|| {
                                embed_cached_fixed(
                                    color_badge,
                                    COLOR_READOUT_WIDTH_PX,
                                    COLOR_READOUT_HEIGHT_PX,
                                    window,
                                )
                            }))
                            .child(
                                glass_chip(
                                    p,
                                    "btn-color-picker",
                                    if color_picker_active {
                                        "取色中"
                                    } else {
                                        "取色"
                                    },
                                    color_picker_active,
                                )
                                .on_click(move |_, _, cx| {
                                    app_picker.update(cx, |this, cx| {
                                        this.selection.color_picker_active =
                                            !this.selection.color_picker_active;
                                        let active = this.selection.color_picker_active;
                                        this.canvas_hover.update(cx, |s, cx| {
                                            s.color_picker_active = active;
                                            if !active {
                                                s.picked_color_hex = None;
                                            }
                                            cx.notify();
                                        });
                                        this.notify_panels(PanelMask::CANVAS, cx);
                                    });
                                }),
                            )
                            .child(
                                glass_segment_track(p)
                                    .child(
                                        glass_segment_item(p, "btn-zoom-out", "−", "缩小", false)
                                            .on_click(move |_, _, cx| {
                                                app_zout.update(cx, |this, cx| {
                                                    let cur = this
                                                        .selection
                                                        .canvas_zoom
                                                        .unwrap_or(fit_scale);
                                                    this.selection.canvas_zoom =
                                                        Some((cur * 0.8).max(0.2));
                                                    this.notify_panels(PanelMask::CANVAS, cx);
                                                });
                                            }),
                                    )
                                    .child(
                                        glass_segment_item(
                                            p,
                                            "btn-zoom-fit",
                                            "适应",
                                            "适应窗口",
                                            canvas_zoom_is_none,
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                app_zfit.update(cx, |this, cx| {
                                                    this.selection.canvas_zoom = None;
                                                    this.notify_panels(PanelMask::CANVAS, cx);
                                                });
                                            },
                                        ),
                                    )
                                    .child(
                                        glass_segment_item(p, "btn-zoom-in", "+", "放大", false)
                                            .on_click(move |_, _, cx| {
                                                app_zin.update(cx, |this, cx| {
                                                    let cur = this
                                                        .selection
                                                        .canvas_zoom
                                                        .unwrap_or(fit_scale);
                                                    this.selection.canvas_zoom =
                                                        Some((cur * 1.25).min(2.5));
                                                    this.notify_panels(PanelMask::CANVAS, cx);
                                                });
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("canvas-zoom-pct")
                                            .role(Role::Status)
                                            .accessibility_id("canvas-zoom-pct")
                                            .aria_label(zoom_pct_text.clone())
                                            .px_1p5()
                                            .font_family(MONO_FONT)
                                            .text_size(px(GlassType::CAPTION))
                                            .text_color(p.text_secondary)
                                            .child(zoom_pct_text),
                                    ),
                            )
                            .child(
                                glass_chip(
                                    p,
                                    "toggle-optimistic-render",
                                    "乐观预览",
                                    optimistic_rendering,
                                )
                                .aria_label(if optimistic_rendering {
                                    "乐观预览: 开"
                                } else {
                                    "乐观预览: 关"
                                })
                                .on_click(move |_, _, cx| {
                                    app_opt.update(cx, |this, cx| {
                                        this.toggle_optimistic_rendering(cx);
                                    });
                                }),
                            )
                            .child(
                                glass_chip(p, "toggle-all-bounds", "全部边框", show_all_bounds)
                                    .aria_label(if show_all_bounds {
                                        "全部边框: 开"
                                    } else {
                                        "全部边框: 关"
                                    })
                                    .on_click(move |_, _, cx| {
                                        app_bounds.update(cx, |this, cx| {
                                            this.selection.show_all_bounds =
                                                !this.selection.show_all_bounds;
                                            this.config.source_config.show_all_bounds =
                                                this.selection.show_all_bounds;
                                            this.save_source_config(cx);
                                            this.notify_panels(PanelMask::CANVAS, cx);
                                        });
                                    }),
                            ),
                    ),
            )
            .child({
                let scroll = div()
                    .id("canvas-scroll")
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_scroll()
                    .flex();
                let scroll = if is_overflowing {
                    scroll.items_start().justify_start().p_1p5()
                } else {
                    scroll.items_center().justify_center()
                };
                scroll.child(container_tracker).child(if has_snapshot {
                    framed_stage.into_any_element()
                } else {
                    glass_empty_state(
                        p,
                        "等待手机画面",
                        "连接设备并同步后将显示实时截屏与控件框。",
                    )
                    .into_any_element()
                })
            });

        RenderPhaseProbe::wrap(PanelId::ScreenCanvas, panel)
    }
}
