use crate::state::InspectorApp;
use crate::views::panel_frame;
use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    ObjectFit, ParentElement, Role, StatefulInteractiveElement, Styled, StyledImage, canvas, div,
    img, px, rgb, rgba,
};
use inspector_protocol::{Rect, UiNode};

const FALLBACK_PREVIEW_W: f32 = 340.0;
const FALLBACK_PREVIEW_H: f32 = 620.0;

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let (screen_w, screen_h) = app
        .snapshot
        .as_ref()
        .map(|s| (s.screen_width.max(1) as f32, s.screen_height.max(1) as f32))
        .unwrap_or((1080.0, 2400.0));

    // Dynamically fit available preview container so opening log drawer or landscape never overflows
    let (avail_w, avail_h) = app
        .canvas_container_bounds
        .get()
        .map(|b| {
            let w: f32 = b.size.width.into();
            let h: f32 = b.size.height.into();
            ((w - 12.0).max(160.0), (h - 12.0).max(180.0))
        })
        .unwrap_or((FALLBACK_PREVIEW_W, FALLBACK_PREVIEW_H));

    let scale = (avail_w / screen_w).min(avail_h / screen_h);
    let disp_w = (screen_w * scale).round().max(1.0);
    let disp_h = (screen_h * scale).round().max(1.0);

    let selected_bounds = app
        .selected_node()
        .map(|n| (n.bounds, n.simple_name.clone()));
    let hover_bounds = app
        .hover_node_id
        .filter(|&hid| Some(hid) != app.selected_node_id)
        .and_then(|hid| app.snapshot.as_ref()?.find_node(hid))
        .map(|n| (n.bounds, n.simple_name.clone()));

    let mut overlay_rects: Vec<Rect> = Vec::new();
    if app.show_all_bounds
        && let Some(snap) = &app.snapshot
    {
        // Collect top-most windows first so Dialogs/Popups aren't starved by background Activity
        for w in snap.windows.iter().rev() {
            collect_visible_rects(&w.root, &mut overlay_rects, 0);
        }
    }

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

    let stage = div()
        .id("phone-screen-stage")
        .role(Role::Image)
        .accessibility_id("phone-screen-stage")
        .aria_label(format!("手机画面 {}x{}", screen_w as i32, screen_h as i32))
        .relative()
        .w(px(disp_w))
        .h(px(disp_h))
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(0x020617))
        .cursor_crosshair()
        .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
            if !*hovered && this.hover_node_id.is_some() {
                this.hover_node_id = None;
                cx.notify();
            }
        }))
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _window, cx| {
            let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                return;
            };
            let local_x: f32 = (ev.position.x - origin.x).into();
            let local_y: f32 = (ev.position.y - origin.y).into();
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
            if this.hover_node_id != next_hover {
                this.hover_node_id = next_hover;
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                let Some(origin) = this.screen_render_bounds.get().map(|b| b.origin) else {
                    return;
                };
                let local_x: f32 = (ev.position.x - origin.x).into();
                let local_y: f32 = (ev.position.y - origin.y).into();
                let dev_x = (local_x / scale).round() as i32;
                let dev_y = (local_y / scale).round() as i32;
                if let Some(hit_id) = this
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.hit_test(dev_x, dev_y))
                {
                    this.select_node_from_canvas(hit_id, window, cx);
                    this.status_text = format!("画面拾取 ({dev_x}, {dev_y}) → 节点 #{hit_id}");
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
        .children(overlay_rects.into_iter().take(240).filter_map(|r| {
            let (x, y, w, h) = clip_rect_to_stage(r, screen_w, screen_h, scale)?;
            Some(
                div()
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w.max(1.0)))
                    .h(px(h.max(1.0)))
                    .border_1()
                    .border_color(rgba(0x38bdf855)),
            )
        }))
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
        .children(selected_bounds.and_then(|(r, name)| {
            let (x, y, w, h) = clip_rect_to_stage(r, screen_w, screen_h, scale)?;
            let coverage = (w * h) / (disp_w * disp_h).max(1.0);
            let align_right = x > disp_w * 0.52;
            let label_top = if y >= 22.0 {
                -20.0
            } else if y + h + 22.0 <= disp_h {
                h + 2.0
            } else {
                // Full-height / top-pinned container: embed badge inside top-left so it never clips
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

            // Outline-only when selection covers >80% of screen so full-screen roots don't tint the preview green
            let box_el = if coverage > 0.8 {
                box_el
            } else {
                box_el.bg(rgba(0x22c55e24))
            };

            Some(box_el.child(label_el.child(format!("{name} {}×{}", r.width(), r.height()))))
        }));

    // Place the 2px frame border outside `stage` so stage's inner content area equals disp_w × disp_h
    let framed_stage = div()
        .rounded_xl()
        .border_2()
        .border_color(rgb(0x334155))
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

    panel_frame()
        .size_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb_1()
                .border_b_1()
                .border_color(rgb(0x1e293b))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("实时画面（悬停预览 / 点击拾取）"),
                )
                .child(
                    div()
                        .id("toggle-all-bounds")
                        .role(Role::Button)
                        .accessibility_id("toggle-all-bounds")
                        .aria_label(if app.show_all_bounds {
                            "全部边框: 开"
                        } else {
                            "全部边框: 关"
                        })
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(if app.show_all_bounds {
                            rgb(0x0369a1)
                        } else {
                            rgb(0x1e293b)
                        })
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all_bounds = !this.show_all_bounds;
                            cx.notify();
                        }))
                        .child("全部边框"),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .overflow_hidden()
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
                        .text_color(rgb(0x64748b))
                        .child("等待连接设备并同步手机画面...")
                        .into_any_element()
                }),
        )
}

/// Clips device-coordinate `Rect` against `[0..screen_w, 0..screen_h]` before scaling so partially
/// off-screen RecyclerView/ViewPager items keep accurate positions and widths.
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

fn collect_visible_rects(node: &UiNode, out: &mut Vec<Rect>, depth: usize) {
    if !node.visible || depth > 24 || out.len() >= 240 {
        return;
    }
    if node.bounds.width() > 0 && node.bounds.height() > 0 {
        out.push(node.bounds);
    }
    for c in &node.children {
        collect_visible_rects(c, out, depth + 1);
    }
}
