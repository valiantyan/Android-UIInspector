use crate::state::InspectorApp;
use gpui::{
    Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ObjectFit,
    ParentElement, StatefulInteractiveElement, Styled, StyledImage, canvas, div, img, px, rgb, rgba,
};
use inspector_protocol::{Rect, UiNode};

const MAX_PREVIEW_W: f32 = 340.0;
const MAX_PREVIEW_H: f32 = 660.0;

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let (screen_w, screen_h) = app
        .snapshot
        .as_ref()
        .map(|s| (s.screen_width.max(1) as f32, s.screen_height.max(1) as f32))
        .unwrap_or((1080.0, 2400.0));

    let scale = (MAX_PREVIEW_W / screen_w).min(MAX_PREVIEW_H / screen_h);
    let disp_w = (screen_w * scale).round();
    let disp_h = (screen_h * scale).round();

    let selected_bounds = app.selected_node().map(|n| (n.bounds, n.simple_name.clone()));
    let mut overlay_rects: Vec<(Rect, bool)> = Vec::new();
    if app.show_all_bounds {
        if let Some(snap) = &app.snapshot {
            for w in &snap.windows {
                collect_visible_rects(&w.root, &mut overlay_rects, 0);
            }
        }
    }

    let bounds_store = app.screen_render_bounds.clone();
    let bounds_tracker = canvas(
        move |bounds, _window, _cx| {
            if let Ok(mut guard) = bounds_store.lock() {
                *guard = Some(bounds);
            }
        },
        |_bounds, _, _window, _cx| {},
    )
    .size_full()
    .absolute()
    .top_0()
    .left_0();

    let stage = div()
        .id("phone-screen-stage")
        .relative()
        .w(px(disp_w))
        .h(px(disp_h))
        .rounded_xl()
        .overflow_hidden()
        .bg(rgb(0x020617))
        .border_2()
        .border_color(rgb(0x334155))
        .cursor_crosshair()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                let origin = this
                    .screen_render_bounds
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .map(|b| b.origin);
                let Some(origin) = origin else { return };
                let local_x: f32 = (ev.position.x - origin.x).into();
                let local_y: f32 = (ev.position.y - origin.y).into();
                let dev_x = (local_x / scale).round() as i32;
                let dev_y = (local_y / scale).round() as i32;
                if let Some(hit_id) = this.snapshot.as_ref().and_then(|s| s.hit_test(dev_x, dev_y)) {
                    this.select_node(hit_id, window, cx);
                    this.status_text = format!("画面拾取坐标 ({dev_x}, {dev_y}) → 节点 #{hit_id}");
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
        .children(overlay_rects.into_iter().take(180).map(|(r, _)| {
            div()
                .absolute()
                .left(px(r.left as f32 * scale))
                .top(px(r.top as f32 * scale))
                .w(px((r.width() as f32 * scale).max(1.0)))
                .h(px((r.height() as f32 * scale).max(1.0)))
                .border_1()
                .border_color(rgba(0x38bdf855))
        }))
        .children(selected_bounds.map(|(r, name)| {
            let x = (r.left as f32 * scale).max(0.0);
            let y = (r.top as f32 * scale).max(0.0);
            let w = (r.width() as f32 * scale).max(2.0);
            let h = (r.height() as f32 * scale).max(2.0);
            let align_right = x > disp_w * 0.52;
            let place_below = y < 24.0;
            let mut label_el = div()
                .absolute()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(rgb(0x16a34a))
                .text_color(rgb(0xffffff))
                .text_xs()
                .whitespace_nowrap();
            label_el = if place_below {
                label_el.top(px(h + 2.0))
            } else {
                label_el.top(px(-20.0))
            };
            label_el = if align_right {
                label_el.right_0()
            } else {
                label_el.left_0()
            };

            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .border_2()
                .border_color(rgb(0x22c55e))
                .bg(rgba(0x22c55e28))
                .child(label_el.child(format!("{name} {}×{}", r.width(), r.height())))
        }));

    div()
        .w(px(380.0))
        .h_full()
        .bg(rgb(0x111827))
        .border_1()
        .border_color(rgb(0x1e293b))
        .rounded_lg()
        .p_2()
        .flex()
        .flex_col()
        .gap_2()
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
                        .child("实时同步画面（点击拾取）"),
                )
                .child(
                    div()
                        .id("toggle-all-bounds")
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
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .child(if app.snapshot.is_some() {
                    stage.into_any_element()
                } else {
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(rgb(0x64748b))
                        .child("请在顶部选择设备与目标 App，画面与控件树将自动同步。")
                        .into_any_element()
                }),
        )
}

fn collect_visible_rects(node: &UiNode, out: &mut Vec<(Rect, bool)>, depth: usize) {
    if !node.visible || depth > 24 || out.len() >= 180 {
        return;
    }
    if node.bounds.width() > 0 && node.bounds.height() > 0 {
        out.push((node.bounds, false));
    }
    for c in &node.children {
        collect_visible_rects(c, out, depth + 1);
    }
}
