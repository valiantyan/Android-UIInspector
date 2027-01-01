use crate::views::theme::current_theme_mode;
use gpui::{
    App, BorderStyle, Bounds, Corners, DispatchPhase, Div, Edges, Element, ElementId,
    GlobalElementId, InteractiveElement, IntoElement, LayoutId, ListState, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Overflow, ParentElement, Pixels, Point,
    RenderOnce, ScrollHandle, Size, Stateful, StatefulInteractiveElement, Style, StyleRefinement,
    Styled, UniformListScrollHandle, Window, div, point, prelude::FluentBuilder as _, px, quad,
    relative, rgba, size,
};
use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;

const TRACK_THICKNESS_PX: f32 = 10.0;
const THUMB_THICKNESS_PX: f32 = 5.0;
const THUMB_INSET_PX: f32 = 2.0;
const MIN_THUMB_LEN_PX: f32 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollbarAxis {
    Vertical,
    Horizontal,
    Both,
}

impl ScrollbarAxis {
    pub fn has_vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }

    pub fn has_horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }
}

/// Unified adapter over GPUI's built-in `ScrollHandle`, `UniformListScrollHandle`, and `ListState`.
pub trait ScrollbarHandle: Clone + 'static {
    fn scroll_offset(&self) -> Point<Pixels>;
    fn scroll_max_offset(&self) -> Point<Pixels>;
    fn scroll_viewport_size(&self) -> Size<Pixels>;
    fn set_scroll_offset(&self, offset: Point<Pixels>);
    fn on_drag_start(&self) {}
    fn on_drag_end(&self) {}
}

impl ScrollbarHandle for ScrollHandle {
    fn scroll_offset(&self) -> Point<Pixels> {
        self.offset()
    }

    fn scroll_max_offset(&self) -> Point<Pixels> {
        self.max_offset()
    }

    fn scroll_viewport_size(&self) -> Size<Pixels> {
        self.bounds().size
    }

    fn set_scroll_offset(&self, offset: Point<Pixels>) {
        self.set_offset(offset);
    }
}

impl ScrollbarHandle for UniformListScrollHandle {
    fn scroll_offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.offset()
    }

    fn scroll_max_offset(&self) -> Point<Pixels> {
        self.0.borrow().base_handle.max_offset()
    }

    fn scroll_viewport_size(&self) -> Size<Pixels> {
        self.0.borrow().base_handle.bounds().size
    }

    fn set_scroll_offset(&self, offset: Point<Pixels>) {
        self.0.borrow().base_handle.set_offset(offset);
    }
}

impl ScrollbarHandle for ListState {
    fn scroll_offset(&self) -> Point<Pixels> {
        self.scroll_px_offset_for_scrollbar()
    }

    fn scroll_max_offset(&self) -> Point<Pixels> {
        self.max_offset_for_scrollbar()
    }

    fn scroll_viewport_size(&self) -> Size<Pixels> {
        self.viewport_bounds().size
    }

    fn set_scroll_offset(&self, offset: Point<Pixels>) {
        self.set_offset_from_scrollbar(offset);
    }

    fn on_drag_start(&self) {
        self.scrollbar_drag_started();
    }

    fn on_drag_end(&self) {
        self.scrollbar_drag_ended();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThumbGeometry {
    pub track_len: f32,
    pub thumb_start: f32,
    pub thumb_len: f32,
}

/// Computes overlay thumb position and length along one axis. Returns `None` when content does
/// not overflow (`max_scroll <= 0.5`), eliminating idle scrollbar clutter.
pub fn compute_thumb_geometry(
    viewport_len: f32,
    max_scroll: f32,
    scroll_pos_positive: f32,
    track_len: f32,
    min_thumb_len: f32,
) -> Option<ThumbGeometry> {
    if max_scroll <= 0.5 || viewport_len <= 0.0 || track_len <= 0.0 {
        return None;
    }
    let content_len = viewport_len + max_scroll;
    let clamped_min = min_thumb_len.max(0.0).min(track_len);
    let thumb_len = ((viewport_len / content_len) * track_len).clamp(clamped_min, track_len);
    let ratio = (scroll_pos_positive / max_scroll).clamp(0.0, 1.0);
    let travel = (track_len - thumb_len).max(0.0);
    Some(ThumbGeometry {
        track_len,
        thumb_start: ratio * travel,
        thumb_len,
    })
}

/// Maps a dragged or clicked thumb start coordinate back to a positive scroll position in
/// `[0.0, max_scroll]`, safely guarding zero-travel tracks.
pub fn thumb_start_to_scroll_pos(
    thumb_start: f32,
    track_len: f32,
    thumb_len: f32,
    max_scroll: f32,
) -> f32 {
    if max_scroll <= 0.0 {
        return 0.0;
    }
    let travel = track_len - thumb_len;
    if travel <= 0.5 {
        return 0.0;
    }
    let ratio = (thumb_start / travel).clamp(0.0, 1.0);
    ratio * max_scroll
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DragAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Default)]
struct ScrollbarInteractState {
    dragging: Option<(DragAxis, f32)>,
    hovered: Option<DragAxis>,
}

struct ScrollbarOverlay<H: ScrollbarHandle> {
    id: ElementId,
    handle: H,
    axis: ScrollbarAxis,
    interact: Rc<RefCell<ScrollbarInteractState>>,
}

struct OverlayPrepaint {
    v_track: Option<Bounds<Pixels>>,
    v_thumb: Option<(Bounds<Pixels>, ThumbGeometry, f32)>,
    h_track: Option<Bounds<Pixels>>,
    h_thumb: Option<(Bounds<Pixels>, ThumbGeometry, f32)>,
}

impl<H: ScrollbarHandle> Element for ScrollbarOverlay<H> {
    type RequestLayoutState = ();
    type PrepaintState = OverlayPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style {
            position: gpui::Position::Absolute,
            inset: Edges::all(px(0.0).into()),
            ..Default::default()
        };
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let offset = self.handle.scroll_offset();
        let max_off = self.handle.scroll_max_offset();
        let vp = self.handle.scroll_viewport_size();
        let vp_w = f32::from(vp.width).max(f32::from(bounds.size.width));
        let vp_h = f32::from(vp.height).max(f32::from(bounds.size.height));
        let max_x = f32::from(max_off.x);
        let max_y = f32::from(max_off.y);
        let has_v = self.axis.has_vertical() && max_y > 0.5;
        let has_h = self.axis.has_horizontal() && max_x > 0.5;
        let corner_pad = if has_v && has_h {
            TRACK_THICKNESS_PX
        } else {
            0.0
        };

        let (v_track, v_thumb) = if has_v {
            let track_len =
                (f32::from(bounds.size.height) - 2.0 * THUMB_INSET_PX - corner_pad).max(0.0);
            let pos_y = (-f32::from(offset.y)).clamp(0.0, max_y);
            if let Some(geom) =
                compute_thumb_geometry(vp_h, max_y, pos_y, track_len, MIN_THUMB_LEN_PX)
            {
                let track = Bounds::new(
                    point(
                        bounds.right() - px(TRACK_THICKNESS_PX),
                        bounds.top() + px(THUMB_INSET_PX),
                    ),
                    size(px(TRACK_THICKNESS_PX), px(track_len)),
                );
                let thumb = Bounds::new(
                    point(
                        bounds.right() - px(THUMB_THICKNESS_PX + THUMB_INSET_PX),
                        bounds.top() + px(THUMB_INSET_PX + geom.thumb_start),
                    ),
                    size(px(THUMB_THICKNESS_PX), px(geom.thumb_len)),
                );
                (Some(track), Some((thumb, geom, max_y)))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let (h_track, h_thumb) = if has_h {
            let track_len =
                (f32::from(bounds.size.width) - 2.0 * THUMB_INSET_PX - corner_pad).max(0.0);
            let pos_x = (-f32::from(offset.x)).clamp(0.0, max_x);
            if let Some(geom) =
                compute_thumb_geometry(vp_w, max_x, pos_x, track_len, MIN_THUMB_LEN_PX)
            {
                let track = Bounds::new(
                    point(
                        bounds.left() + px(THUMB_INSET_PX),
                        bounds.bottom() - px(TRACK_THICKNESS_PX),
                    ),
                    size(px(track_len), px(TRACK_THICKNESS_PX)),
                );
                let thumb = Bounds::new(
                    point(
                        bounds.left() + px(THUMB_INSET_PX + geom.thumb_start),
                        bounds.bottom() - px(THUMB_THICKNESS_PX + THUMB_INSET_PX),
                    ),
                    size(px(geom.thumb_len), px(THUMB_THICKNESS_PX)),
                );
                (Some(track), Some((thumb, geom, max_x)))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        OverlayPrepaint {
            v_track,
            v_thumb,
            h_track,
            h_thumb,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if prepaint.v_thumb.is_none() && prepaint.h_thumb.is_none() {
            return;
        }
        let is_dark = current_theme_mode(cx).is_dark();
        let (thumb_idle, thumb_hot) = if is_dark {
            (rgba(0xffffff3d), rgba(0xffffff66))
        } else {
            (rgba(0x0f172a33), rgba(0x0f172a54))
        };

        let (dragging_axis, hovered_axis) = {
            let st = self.interact.borrow();
            (st.dragging.map(|(a, _)| a), st.hovered)
        };

        if let Some((thumb_bounds, _, _)) = prepaint.v_thumb {
            let hot = dragging_axis == Some(DragAxis::Vertical)
                || hovered_axis == Some(DragAxis::Vertical);
            window.paint_quad(quad(
                thumb_bounds,
                Corners::all(px(THUMB_THICKNESS_PX / 2.0)),
                if hot { thumb_hot } else { thumb_idle },
                Edges::all(px(0.0)),
                rgba(0x00000000),
                BorderStyle::Solid,
            ));
        }

        if let Some((thumb_bounds, _, _)) = prepaint.h_thumb {
            let hot = dragging_axis == Some(DragAxis::Horizontal)
                || hovered_axis == Some(DragAxis::Horizontal);
            window.paint_quad(quad(
                thumb_bounds,
                Corners::all(px(THUMB_THICKNESS_PX / 2.0)),
                if hot { thumb_hot } else { thumb_idle },
                Edges::all(px(0.0)),
                rgba(0x00000000),
                BorderStyle::Solid,
            ));
        }

        let v_track = prepaint.v_track;
        let v_thumb = prepaint.v_thumb;
        let h_track = prepaint.h_track;
        let h_thumb = prepaint.h_thumb;

        // Mouse down on scrollbar track/thumb only (never intercepts content clicks).
        let interact_down = self.interact.clone();
        let handle_down = self.handle.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            if let (Some(track), Some((thumb, geom, max_y))) = (v_track, v_thumb)
                && track.contains(&ev.position)
            {
                let grab_offset = if thumb.contains(&ev.position) {
                    f32::from(ev.position.y - thumb.top())
                } else {
                    let target_start =
                        f32::from(ev.position.y - track.top()) - geom.thumb_len * 0.5;
                    let new_y = thumb_start_to_scroll_pos(
                        target_start,
                        geom.track_len,
                        geom.thumb_len,
                        max_y,
                    );
                    let cur = handle_down.scroll_offset();
                    handle_down.set_scroll_offset(point(cur.x, px(-new_y)));
                    geom.thumb_len * 0.5
                };
                handle_down.on_drag_start();
                interact_down.borrow_mut().dragging = Some((DragAxis::Vertical, grab_offset));
                window.refresh();
                cx.stop_propagation();
                return;
            }
            if let (Some(track), Some((thumb, geom, max_x))) = (h_track, h_thumb)
                && track.contains(&ev.position)
            {
                let grab_offset = if thumb.contains(&ev.position) {
                    f32::from(ev.position.x - thumb.left())
                } else {
                    let target_start =
                        f32::from(ev.position.x - track.left()) - geom.thumb_len * 0.5;
                    let new_x = thumb_start_to_scroll_pos(
                        target_start,
                        geom.track_len,
                        geom.thumb_len,
                        max_x,
                    );
                    let cur = handle_down.scroll_offset();
                    handle_down.set_scroll_offset(point(px(-new_x), cur.y));
                    geom.thumb_len * 0.5
                };
                handle_down.on_drag_start();
                interact_down.borrow_mut().dragging = Some((DragAxis::Horizontal, grab_offset));
                window.refresh();
                cx.stop_propagation();
            }
        });

        let interact_move = self.interact.clone();
        let handle_move = self.handle.clone();
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let drag = interact_move.borrow().dragging;
            if let Some((axis, grab_offset)) = drag {
                match axis {
                    DragAxis::Vertical => {
                        if let (Some(track), Some((_, geom, max_y))) = (v_track, v_thumb) {
                            let start = f32::from(ev.position.y - track.top()) - grab_offset;
                            let new_y = thumb_start_to_scroll_pos(
                                start,
                                geom.track_len,
                                geom.thumb_len,
                                max_y,
                            );
                            let cur = handle_move.scroll_offset();
                            handle_move.set_scroll_offset(point(cur.x, px(-new_y)));
                            window.refresh();
                        }
                    }
                    DragAxis::Horizontal => {
                        if let (Some(track), Some((_, geom, max_x))) = (h_track, h_thumb) {
                            let start = f32::from(ev.position.x - track.left()) - grab_offset;
                            let new_x = thumb_start_to_scroll_pos(
                                start,
                                geom.track_len,
                                geom.thumb_len,
                                max_x,
                            );
                            let cur = handle_move.scroll_offset();
                            handle_move.set_scroll_offset(point(px(-new_x), cur.y));
                            window.refresh();
                        }
                    }
                }
                return;
            }
            let next_hover = if v_track.is_some_and(|t| t.contains(&ev.position)) {
                Some(DragAxis::Vertical)
            } else if h_track.is_some_and(|t| t.contains(&ev.position)) {
                Some(DragAxis::Horizontal)
            } else {
                None
            };
            let mut st = interact_move.borrow_mut();
            if st.hovered != next_hover {
                st.hovered = next_hover;
                window.refresh();
            }
        });

        let interact_up = self.interact.clone();
        let handle_up = self.handle.clone();
        window.on_mouse_event(move |_ev: &MouseUpEvent, phase, window, _cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut st = interact_up.borrow_mut();
            if st.dragging.take().is_some() {
                handle_up.on_drag_end();
                window.refresh();
            }
        });
    }
}

#[derive(IntoElement)]
struct ScrollbarLayer<H: ScrollbarHandle> {
    id: ElementId,
    handle: H,
    axis: ScrollbarAxis,
}

impl<H: ScrollbarHandle> RenderOnce for ScrollbarLayer<H> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let interact = window
            .use_keyed_state((self.id.clone(), "aui-sb-interact"), cx, |_, _| {
                Rc::new(RefCell::new(ScrollbarInteractState::default()))
            })
            .read(cx)
            .clone();
        ScrollbarOverlay {
            id: self.id,
            handle: self.handle,
            axis: self.axis,
            interact,
        }
    }
}

#[track_caller]
fn caller_id() -> ElementId {
    ElementId::CodeLocation(*Location::caller())
}

/// Extension trait attaching lightweight native GPUI scrollbars to `Div` and `Stateful<Div>`.
pub trait ScrollableElement: InteractiveElement + Styled + ParentElement + Element + Sized {
    #[track_caller]
    fn scrollbar<H: ScrollbarHandle>(self, scroll_handle: &H, axis: ScrollbarAxis) -> Self {
        self.child(ScrollbarLayer {
            id: caller_id(),
            handle: scroll_handle.clone(),
            axis,
        })
    }

    #[track_caller]
    fn vertical_scrollbar<H: ScrollbarHandle>(self, scroll_handle: &H) -> Self {
        self.scrollbar(scroll_handle, ScrollbarAxis::Vertical)
    }

    #[track_caller]
    fn horizontal_scrollbar<H: ScrollbarHandle>(self, scroll_handle: &H) -> Self {
        self.scrollbar(scroll_handle, ScrollbarAxis::Horizontal)
    }

    #[track_caller]
    fn overflow_y_scrollbar(self) -> Scrollable<Self> {
        Scrollable::new(self, ScrollbarAxis::Vertical)
    }

    #[track_caller]
    fn overflow_x_scrollbar(self) -> Scrollable<Self> {
        Scrollable::new(self, ScrollbarAxis::Horizontal)
    }

    #[track_caller]
    fn overflow_scrollbar(self) -> Scrollable<Self> {
        Scrollable::new(self, ScrollbarAxis::Both)
    }
}

impl ScrollableElement for Div {}
impl<E> ScrollableElement for Stateful<E>
where
    E: ParentElement + Styled + Element,
    Self: InteractiveElement,
{
}

/// Scrollable container wrapper that preserves outer flex/size/max-size constraints on a
/// `relative()` host while overlaying a lightweight native scrollbar thumb.
#[derive(IntoElement)]
pub struct Scrollable<E: InteractiveElement + Styled + ParentElement + Element> {
    id: ElementId,
    element: E,
    axis: ScrollbarAxis,
}

impl<E: InteractiveElement + Styled + ParentElement + Element> Scrollable<E> {
    #[track_caller]
    fn new(element: E, axis: ScrollbarAxis) -> Self {
        Self {
            id: caller_id(),
            element,
            axis,
        }
    }

    pub fn id(mut self, id: impl Into<ElementId>) -> Self {
        self.id = id.into();
        self
    }
}

fn extract_outer_layout<E: Styled>(element: &mut E, axis: ScrollbarAxis) -> StyleRefinement {
    let style = element.style();
    let outer = StyleRefinement {
        size: style.size.clone(),
        min_size: style.min_size.clone(),
        max_size: style.max_size.clone(),
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        flex_basis: style.flex_basis,
        align_self: style.align_self,
        margin: style.margin.clone(),
        overflow: gpui::PointRefinement {
            x: axis.has_horizontal().then_some(Overflow::Hidden),
            y: axis.has_vertical().then_some(Overflow::Hidden),
        },
        ..Default::default()
    };

    // Clear outer-owned constraints on the inner content element so it grows naturally past the
    // viewport and actually triggers scrolling.
    style.margin = Default::default();
    style.flex_grow = None;
    style.flex_shrink = Some(0.0);
    style.flex_basis = None;
    match axis {
        ScrollbarAxis::Vertical => {
            style.max_size.height = None;
            style.size.height = None;
        }
        ScrollbarAxis::Horizontal => {
            style.max_size.width = None;
            style.size.width = None;
        }
        ScrollbarAxis::Both => {
            style.max_size = Default::default();
            style.size = Default::default();
        }
    }
    outer
}

impl<E> RenderOnce for Scrollable<E>
where
    E: InteractiveElement + Styled + ParentElement + Element + 'static,
{
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = window
            .use_keyed_state((self.id.clone(), "aui-scroll-handle"), cx, |_, _| {
                ScrollHandle::new()
            })
            .read(cx)
            .clone();

        let outer_style = extract_outer_layout(&mut self.element, self.axis);
        let fill_vertical = outer_style.size.height.is_some() || outer_style.flex_grow.is_some();
        let fill_horizontal = outer_style.size.width.is_some() || outer_style.flex_grow.is_some();
        let content = self
            .element
            .id((self.id.clone(), "content"))
            .map(|el| match self.axis {
                ScrollbarAxis::Vertical => {
                    el.w_full().h_auto().when(fill_vertical, |e| e.min_h_full())
                }
                ScrollbarAxis::Horizontal => el
                    .h_full()
                    .w_auto()
                    .when(fill_horizontal, |e| e.min_w_full()),
                ScrollbarAxis::Both => el.size_auto().min_size_full(),
            });

        let mut scroll_area = div()
            .id((self.id.clone(), "area"))
            .min_h(px(0.0))
            .min_w(px(0.0))
            .flex()
            .track_scroll(&handle)
            .map(|el| match self.axis {
                ScrollbarAxis::Vertical => el
                    .w_full()
                    .when(fill_vertical, |e| e.flex_1())
                    .flex_col()
                    .overflow_y_scroll(),
                ScrollbarAxis::Horizontal => el
                    .h_full()
                    .when(fill_horizontal, |e| e.flex_1())
                    .flex_row()
                    .overflow_x_scroll(),
                ScrollbarAxis::Both => el.size_full().flex_row().items_start().overflow_scroll(),
            })
            .child(content);
        if !fill_vertical && outer_style.max_size.height.is_some() {
            scroll_area.style().max_size.height = outer_style.max_size.height;
        }
        if !fill_horizontal && outer_style.max_size.width.is_some() {
            scroll_area.style().max_size.width = outer_style.max_size.width;
        }

        let mut wrapper = div()
            .id(self.id.clone())
            .relative()
            .when(
                self.axis == ScrollbarAxis::Vertical && outer_style.size.width.is_none(),
                |el| el.w_full(),
            )
            .flex()
            .map(|el| match self.axis {
                ScrollbarAxis::Horizontal => el.flex_row(),
                ScrollbarAxis::Vertical | ScrollbarAxis::Both => el.flex_col(),
            });
        // Copy extracted outer layout constraints onto the wrapper without pulling external crates.
        {
            let ws = wrapper.style();
            if outer_style.size.width.is_some() {
                ws.size.width = outer_style.size.width;
            }
            if outer_style.size.height.is_some() {
                ws.size.height = outer_style.size.height;
            }
            ws.min_size = outer_style.min_size;
            ws.max_size = outer_style.max_size;
            ws.flex_grow = outer_style.flex_grow;
            ws.flex_shrink = outer_style.flex_shrink;
            ws.flex_basis = outer_style.flex_basis;
            ws.align_self = outer_style.align_self;
            ws.margin = outer_style.margin;
            ws.overflow = outer_style.overflow;
        }

        wrapper.child(scroll_area).child(ScrollbarLayer {
            id: (self.id, "sb").into(),
            handle,
            axis: self.axis,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumb_geometry_hides_without_overflow_and_clamps_size_and_position() {
        // No overflow or zero dimensions -> hidden
        assert_eq!(compute_thumb_geometry(400.0, 0.0, 0.0, 396.0, 28.0), None);
        assert_eq!(compute_thumb_geometry(400.0, 0.4, 0.0, 396.0, 28.0), None);
        assert_eq!(compute_thumb_geometry(0.0, 100.0, 0.0, 396.0, 28.0), None);
        assert_eq!(compute_thumb_geometry(400.0, 100.0, 0.0, 0.0, 28.0), None);

        // 50% viewport / 50% overflow -> thumb covers half the track
        let top = compute_thumb_geometry(400.0, 400.0, 0.0, 400.0, 28.0).unwrap();
        assert!((top.thumb_len - 200.0).abs() < 0.01);
        assert!((top.thumb_start - 0.0).abs() < 0.01);

        let mid = compute_thumb_geometry(400.0, 400.0, 200.0, 400.0, 28.0).unwrap();
        assert!((mid.thumb_start - 100.0).abs() < 0.01);

        let bot = compute_thumb_geometry(400.0, 400.0, 400.0, 400.0, 28.0).unwrap();
        assert!((bot.thumb_start - 200.0).abs() < 0.01);

        // Huge content clamps thumb to MIN_THUMB_LEN_PX instead of vanishing
        let huge = compute_thumb_geometry(200.0, 100_000.0, 50_000.0, 200.0, 28.0).unwrap();
        assert!((huge.thumb_len - 28.0).abs() < 0.01);
        assert!((huge.thumb_start - 86.0).abs() < 0.01);

        // Very short track clamps min thumb to track length
        let tiny_track = compute_thumb_geometry(20.0, 100.0, 50.0, 16.0, 28.0).unwrap();
        assert!((tiny_track.thumb_len - 16.0).abs() < 0.01);
        assert_eq!(tiny_track.thumb_start, 0.0);
    }

    #[test]
    fn thumb_drag_inverse_mapping_roundtrips_and_guards_zero_travel() {
        let geom = compute_thumb_geometry(300.0, 900.0, 450.0, 300.0, 28.0).unwrap();
        let recovered =
            thumb_start_to_scroll_pos(geom.thumb_start, geom.track_len, geom.thumb_len, 900.0);
        assert!((recovered - 450.0).abs() < 0.01);

        // Out-of-bounds drag clamps to [0, max_scroll]
        assert_eq!(thumb_start_to_scroll_pos(-40.0, 300.0, 75.0, 900.0), 0.0);
        assert_eq!(thumb_start_to_scroll_pos(999.0, 300.0, 75.0, 900.0), 900.0);

        // Zero travel / zero max_scroll never divides by zero or produces NaN
        assert_eq!(thumb_start_to_scroll_pos(10.0, 28.0, 28.0, 500.0), 0.0);
        assert_eq!(thumb_start_to_scroll_pos(10.0, 200.0, 50.0, 0.0), 0.0);
    }
}
