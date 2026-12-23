pub mod diff_drawer;
pub mod hierarchy_tree;
pub mod launcher;
pub mod log_panel;
pub mod property_panel;
pub mod screen_canvas;
pub mod setup_guide;
pub mod spacing_grid;
pub mod toolbar;

use gpui::{
    Anchor, App, ClickEvent, Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, px, rgb,
};
use inspector_protocol::WindowKind;

pub fn window_kind_style(kind: WindowKind) -> (&'static str, Rgba) {
    match kind {
        WindowKind::Activity => ("Activity", rgb(0x2563eb)),
        WindowKind::Dialog => ("Dialog", rgb(0xd97706)),
        WindowKind::PopupWindow => ("PopupWindow", rgb(0x9333ea)),
        WindowKind::Toast => ("Toast", rgb(0x0d9488)),
        WindowKind::Other => ("Window", rgb(0x475569)),
    }
}

pub fn panel_frame() -> Div {
    div()
        .h_full()
        .min_h(gpui::px(0.0))
        .bg(rgb(0x111827))
        .border_1()
        .border_color(rgb(0x1e293b))
        .rounded_lg()
        .p_2()
        .flex()
        .flex_col()
        .gap_2()
}

pub fn action_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    bg_color: Rgba,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let base = div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg_color)
        .border_1()
        .border_color(if enabled {
            rgb(0x334155)
        } else {
            rgb(0x1e293b)
        })
        .text_xs()
        .text_color(if enabled {
            rgb(0xf8fafc)
        } else {
            rgb(0x64748b)
        });

    if enabled {
        base.hover(|s| s.border_color(rgb(0x38bdf8)))
            .cursor_pointer()
            .on_click(on_click)
            .child(label)
    } else {
        base.child(label)
    }
}

/// Renders a floating popover panel in GPUI's deferred overlay pass so sibling
/// rows and lower workspace panes can never paint over it, while clamping to
/// the window viewport and closing on outside mouse-down.
pub fn popover_surface(
    anchor: Anchor,
    offset: Point<Pixels>,
    panel: Stateful<Div>,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    deferred(
        anchored()
            .anchor(anchor)
            .offset(offset)
            .snap_to_window_with_margin(px(8.0))
            .child(
                panel
                    .occlude()
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(on_dismiss),
            ),
    )
    .with_priority(100)
}
