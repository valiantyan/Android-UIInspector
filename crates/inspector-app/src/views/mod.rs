pub mod adb_window;
pub mod diff_drawer;
pub mod glass_chrome;
pub mod hierarchy_tree;
pub mod launcher;
pub mod log_panel;
pub mod network_window;
pub mod property_panel;
pub mod screen_canvas;
pub mod setup_guide;
pub mod spacing_grid;
pub mod theme;
pub mod toolbar;

use gpui::{
    Anchor, App, ClickEvent, Div, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, Point, Rgba, SharedString, Stateful, Styled, Window, anchored, deferred,
    px,
};
use inspector_protocol::WindowKind;
use theme::{GlassBtnKind, GlassPalette};

pub fn window_kind_label(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::Activity => "Activity",
        WindowKind::Dialog => "Dialog",
        WindowKind::PopupWindow => "PopupWindow",
        WindowKind::Toast => "Toast",
        WindowKind::Other => "Window",
    }
}

pub fn window_kind_style(p: GlassPalette, kind: WindowKind) -> (&'static str, Rgba, Rgba, Rgba) {
    let label = window_kind_label(kind);
    match kind {
        WindowKind::Activity => (label, p.accent_soft_bg, p.accent_soft_border, p.accent_text),
        WindowKind::Dialog => (label, p.amber_soft_bg, p.amber_soft_border, p.amber_text),
        WindowKind::PopupWindow => (label, p.purple_soft_bg, p.purple_soft_border, p.purple_text),
        WindowKind::Toast => (label, p.teal_soft_bg, p.teal_soft_border, p.teal_text),
        WindowKind::Other => (label, p.subcard_bg, p.border_hairline, p.text_secondary),
    }
}

pub fn panel_frame(p: GlassPalette) -> Div {
    theme::glass_panel(p)
}

pub fn action_btn(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: GlassBtnKind,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    theme::glass_pill_btn(p, id, label, kind, enabled, on_click)
}

/// Renders a floating Liquid Glass popover panel in GPUI's deferred overlay pass so sibling
/// rows and lower workspace panes can never paint over it, while clamping to
/// the window viewport and closing on outside mouse-down.
pub fn popover_surface(
    p: GlassPalette,
    anchor: Anchor,
    offset: Point<Pixels>,
    panel: Stateful<Div>,
    on_dismiss: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    deferred(
        anchored()
            .anchor(anchor)
            .offset(offset)
            .snap_to_window_with_margin(px(10.0))
            .child(
                panel
                    .occlude()
                    .rounded(px(14.0))
                    .bg(p.popover_bg())
                    .border_1()
                    .border_color(p.border_strong)
                    .shadow(p.popover_shadows())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down_out(on_dismiss),
            ),
    )
    .with_priority(100)
}
