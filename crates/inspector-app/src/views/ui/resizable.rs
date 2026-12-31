use crate::views::theme::current_theme_mode;
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, ElementId, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    RenderOnce, Styled, Window, canvas, div, px,
};
use std::ops::Range;

const HANDLE_HIT_WIDTH_PX: f32 = 4.0;
const DEFAULT_MIN_PX: f32 = 80.0;
const DEFAULT_MAX_PX: f32 = 10_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelSizeSpec {
    pub initial: Option<f32>,
    pub min: f32,
    pub max: f32,
}

impl PanelSizeSpec {
    pub fn clamped_bounds(self) -> (f32, f32) {
        let min = self.min.max(0.0);
        let max = self.max.max(min);
        (min, max)
    }
}

/// Computes non-overlapping horizontal panel widths clamped to each panel's `[min, max]` range
/// while safely handling zero-width and ultra-narrow containers.
pub fn compute_panel_widths(
    specs: &[PanelSizeSpec],
    existing: &[f32],
    total_width: f32,
) -> Vec<f32> {
    let n = specs.len();
    if n == 0 {
        return Vec::new();
    }
    let handle_total = (n.saturating_sub(1) as f32) * HANDLE_HIT_WIDTH_PX;
    let avail = (total_width - handle_total).max(0.0);
    if avail <= 0.0 {
        return vec![0.0; n];
    }

    let bounds: Vec<(f32, f32)> = specs.iter().map(|s| s.clamped_bounds()).collect();
    let min_sum: f32 = bounds.iter().map(|(mn, _)| *mn).sum();
    if min_sum >= avail {
        if min_sum <= 0.0 {
            return vec![avail / (n as f32); n];
        }
        let scale = avail / min_sum;
        return bounds.iter().map(|(mn, _)| mn * scale).collect();
    }

    let mut widths = if existing.len() == n && existing.iter().all(|w| *w > 0.0) {
        existing
            .iter()
            .enumerate()
            .map(|(i, &w)| w.clamp(bounds[i].0, bounds[i].1))
            .collect::<Vec<_>>()
    } else {
        let mut w = vec![0.0; n];
        let mut fixed_sum = 0.0f32;
        let mut flex_indices = Vec::new();
        for (i, spec) in specs.iter().enumerate() {
            let (mn, mx) = bounds[i];
            if let Some(init) = spec.initial {
                let v = init.clamp(mn, mx);
                w[i] = v;
                fixed_sum += v;
            } else {
                flex_indices.push(i);
            }
        }
        if !flex_indices.is_empty() {
            let rem = (avail - fixed_sum).max(0.0);
            let share = rem / (flex_indices.len() as f32);
            for idx in flex_indices {
                w[idx] = share.clamp(bounds[idx].0, bounds[idx].1);
            }
        }
        w
    };

    // Reconcile any surplus or deficit across panels within their [min, max] slack so sum == avail.
    for _ in 0..4 {
        let sum: f32 = widths.iter().sum();
        let diff = avail - sum;
        if diff.abs() < 0.5 {
            break;
        }
        if diff > 0.0 {
            let growable: Vec<usize> = (0..n).filter(|&i| bounds[i].1 - widths[i] > 0.25).collect();
            if growable.is_empty() {
                break;
            }
            let total_slack: f32 = growable.iter().map(|&i| bounds[i].1 - widths[i]).sum();
            for i in growable {
                let slack = bounds[i].1 - widths[i];
                let add = if total_slack > 0.0 {
                    (diff * (slack / total_slack)).min(slack)
                } else {
                    0.0
                };
                widths[i] += add;
            }
        } else {
            let need_cut = -diff;
            let shrinkable: Vec<usize> =
                (0..n).filter(|&i| widths[i] - bounds[i].0 > 0.25).collect();
            if shrinkable.is_empty() {
                break;
            }
            let total_slack: f32 = shrinkable.iter().map(|&i| widths[i] - bounds[i].0).sum();
            for i in shrinkable {
                let slack = widths[i] - bounds[i].0;
                let cut = if total_slack > 0.0 {
                    (need_cut * (slack / total_slack)).min(slack)
                } else {
                    0.0
                };
                widths[i] -= cut;
            }
        }
    }

    widths
}

/// Applies a horizontal drag delta to the divider between `handle_idx` and `handle_idx + 1`,
/// preserving their combined width and clamping both panes to their `[min, max]` ranges.
pub fn apply_handle_drag(
    specs: &[PanelSizeSpec],
    start_sizes: &[f32],
    handle_idx: usize,
    delta_x: f32,
) -> Vec<f32> {
    let mut out = start_sizes.to_vec();
    if handle_idx + 1 >= specs.len() || handle_idx + 1 >= out.len() {
        return out;
    }
    let left_start = start_sizes[handle_idx];
    let right_start = start_sizes[handle_idx + 1];
    let (min_l, max_l) = specs[handle_idx].clamped_bounds();
    let (min_r, max_r) = specs[handle_idx + 1].clamped_bounds();

    // Respect current widths if container is narrower than nominal mins.
    let eff_min_l = min_l.min(left_start);
    let eff_min_r = min_r.min(right_start);
    let min_delta = (eff_min_l - left_start).max(right_start - max_r);
    let max_delta = (max_l - left_start).min(right_start - eff_min_r);
    let clamped = if min_delta <= max_delta {
        delta_x.clamp(min_delta, max_delta)
    } else {
        0.0
    };

    out[handle_idx] = (left_start + clamped).max(0.0);
    out[handle_idx + 1] = (right_start - clamped).max(0.0);
    out
}

#[derive(Debug, Clone)]
struct ActiveDrag {
    handle_idx: usize,
    start_x: f32,
    start_sizes: Vec<f32>,
}

#[derive(Default)]
struct ResizableGroupState {
    sizes: Vec<f32>,
    last_container_width: f32,
    specs: Vec<PanelSizeSpec>,
    drag: Option<ActiveDrag>,
}

impl ResizableGroupState {
    fn sync_layout(
        &mut self,
        specs: &[PanelSizeSpec],
        container_width: f32,
        cx: &mut Context<Self>,
    ) {
        let specs_changed = self.specs != specs;
        let width_changed = (self.last_container_width - container_width).abs() > 0.5;
        if !specs_changed && !width_changed && self.sizes.len() == specs.len() {
            return;
        }
        let next = compute_panel_widths(specs, &self.sizes, container_width);
        let changed = self.sizes.len() != next.len()
            || self
                .sizes
                .iter()
                .zip(next.iter())
                .any(|(a, b)| (a - b).abs() > 0.5);
        self.specs = specs.to_vec();
        self.last_container_width = container_width;
        self.sizes = next;
        if changed {
            cx.notify();
        }
    }

    fn begin_drag(&mut self, handle_idx: usize, start_x: f32, cx: &mut Context<Self>) {
        if handle_idx + 1 >= self.sizes.len() {
            return;
        }
        self.drag = Some(ActiveDrag {
            handle_idx,
            start_x,
            start_sizes: self.sizes.clone(),
        });
        cx.notify();
    }

    fn update_drag(&mut self, current_x: f32, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.as_ref() else {
            return;
        };
        let next = apply_handle_drag(
            &self.specs,
            &drag.start_sizes,
            drag.handle_idx,
            current_x - drag.start_x,
        );
        let changed = next
            .iter()
            .zip(self.sizes.iter())
            .any(|(a, b)| (a - b).abs() > 0.25);
        if changed {
            self.sizes = next;
            cx.notify();
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }
}

pub struct ResizablePanel {
    spec: PanelSizeSpec,
    child: Option<AnyElement>,
}

impl ResizablePanel {
    pub fn size(mut self, width: Pixels) -> Self {
        self.spec.initial = Some(f32::from(width));
        self
    }

    pub fn size_range(mut self, range: Range<Pixels>) -> Self {
        self.spec.min = f32::from(range.start);
        self.spec.max = f32::from(range.end);
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }
}

pub fn resizable_panel() -> ResizablePanel {
    ResizablePanel {
        spec: PanelSizeSpec {
            initial: None,
            min: DEFAULT_MIN_PX,
            max: DEFAULT_MAX_PX,
        },
        child: None,
    }
}

#[derive(IntoElement)]
pub struct ResizableGroup {
    id: ElementId,
    panels: Vec<ResizablePanel>,
}

pub fn h_resizable(id: impl Into<ElementId>) -> ResizableGroup {
    ResizableGroup {
        id: id.into(),
        panels: Vec::new(),
    }
}

impl ResizableGroup {
    pub fn child(mut self, panel: ResizablePanel) -> Self {
        self.panels.push(panel);
        self
    }
}

impl RenderOnce for ResizableGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = current_theme_mode(cx).palette();
        let state = window.use_keyed_state((self.id.clone(), "aui-h-resizable"), cx, |_, _| {
            ResizableGroupState::default()
        });

        let specs: Vec<PanelSizeSpec> = self.panels.iter().map(|panel| panel.spec).collect();
        let (stored_sizes, active_handle) = {
            let st = state.read(cx);
            (st.sizes.clone(), st.drag.as_ref().map(|d| d.handle_idx))
        };
        let has_measured_sizes =
            stored_sizes.len() == specs.len() && stored_sizes.iter().all(|w| *w > 0.5);

        // Invisible background probe canvas: measures container width once per resize and
        // listens for window-wide mouse move/up during active divider drags. Placed first so it
        // stays behind all interactive panes.
        let state_probe = state.clone();
        let state_drag_events = state.clone();
        let probe = canvas(
            move |bounds: Bounds<Pixels>, _window, cx| {
                let width = f32::from(bounds.size.width);
                if width > 1.0 {
                    state_probe.update(cx, |st, cx| {
                        st.sync_layout(&specs, width, cx);
                    });
                }
            },
            move |_bounds, (), window, _cx| {
                let state_move = state_drag_events.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && state_move.read(cx).drag.is_some() {
                        state_move.update(cx, |st, cx| {
                            st.update_drag(f32::from(ev.position.x), cx);
                        });
                    }
                });
                let state_up = state_drag_events.clone();
                window.on_mouse_event(move |_ev: &MouseUpEvent, phase, _window, cx| {
                    if phase == DispatchPhase::Bubble && state_up.read(cx).drag.is_some() {
                        state_up.update(cx, |st, cx| st.end_drag(cx));
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let mut row = div()
            .id(self.id.clone())
            .relative()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_row()
            .overflow_hidden()
            .child(probe);

        let panel_count = self.panels.len();
        for (idx, panel) in self.panels.into_iter().enumerate() {
            let mut pane_div = div()
                .h_full()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_hidden();

            if has_measured_sizes {
                let w = stored_sizes[idx];
                pane_div = pane_div.w(px(w)).flex_shrink_0();
            } else if let Some(init) = panel.spec.initial {
                pane_div = pane_div
                    .w(px(init.clamp(panel.spec.min, panel.spec.max)))
                    .flex_shrink_0();
            } else {
                pane_div = pane_div.flex_1().min_w(px(panel.spec.min));
            }

            if let Some(child) = panel.child {
                pane_div = pane_div.child(child);
            }
            row = row.child(pane_div);

            if idx + 1 < panel_count {
                let is_dragging = active_handle == Some(idx);
                let state_down = state.clone();
                let handle = div()
                    .id((self.id.clone(), format!("handle-{idx}")))
                    .flex_shrink_0()
                    .w(px(HANDLE_HIT_WIDTH_PX))
                    .h_full()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        state_down.update(cx, |st, cx| {
                            st.begin_drag(idx, f32::from(ev.position.x), cx);
                        });
                    })
                    .child(
                        div()
                            .w(if is_dragging { px(3.0) } else { px(1.0) })
                            .h(if is_dragging { px(44.0) } else { px(28.0) })
                            .rounded_full()
                            .bg(if is_dragging { p.accent } else { p.divider })
                            .hover(move |s| s.w(px(3.0)).h(px(36.0)).bg(p.accent)),
                    );
                row = row.child(handle);
            }
        }

        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_specs() -> Vec<PanelSizeSpec> {
        vec![
            PanelSizeSpec {
                initial: Some(340.0),
                min: 220.0,
                max: 680.0,
            },
            PanelSizeSpec {
                initial: None,
                min: 220.0,
                max: 960.0,
            },
            PanelSizeSpec {
                initial: Some(400.0),
                min: 280.0,
                max: 760.0,
            },
        ]
    }

    #[test]
    fn workspace_split_distributes_widths_at_default_narrow_and_zero_containers() {
        let specs = workspace_specs();

        // Standard 1360px workspace
        let w_std = compute_panel_widths(&specs, &[], 1360.0);
        assert_eq!(w_std.len(), 3);
        assert!((w_std[0] - 340.0).abs() < 1.0);
        assert!((w_std[2] - 400.0).abs() < 1.0);
        assert!((w_std.iter().sum::<f32>() - (1360.0 - 8.0)).abs() < 1.0);

        // Minimum 960px window -> left/right shrink gracefully so center honors min 220px
        let w_min = compute_panel_widths(&specs, &[], 940.0);
        assert!(w_min[0] >= 220.0 - 0.5);
        assert!(w_min[1] >= 220.0 - 0.5);
        assert!(w_min[2] >= 280.0 - 0.5);
        assert!((w_min.iter().sum::<f32>() - (940.0 - 8.0)).abs() < 1.0);

        // Ultra-narrow container (< sum of mins) scales proportionally without negative widths
        let w_tiny = compute_panel_widths(&specs, &[], 300.0);
        assert!(w_tiny.iter().all(|&w| w > 0.0));
        assert!((w_tiny.iter().sum::<f32>() - (300.0 - 8.0)).abs() < 1.0);

        // Zero / negative container width never panics or yields NaN
        assert_eq!(compute_panel_widths(&specs, &[], 0.0), vec![0.0, 0.0, 0.0]);
        assert_eq!(
            compute_panel_widths(&specs, &[], -50.0),
            vec![0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn handle_drag_clamps_both_panes_to_min_max_and_preserves_total_width() {
        let specs = workspace_specs();
        let initial = compute_panel_widths(&specs, &[], 1360.0);
        let pair_sum = initial[0] + initial[1];

        // Extreme left drag must clamp pane 0 at min=220.0
        let dragged_left = apply_handle_drag(&specs, &initial, 0, -500.0);
        assert!((dragged_left[0] - 220.0).abs() < 0.01);
        assert!((dragged_left[0] + dragged_left[1] - pair_sum).abs() < 0.01);
        assert_eq!(dragged_left[2], initial[2]);

        // Extreme right drag must clamp pane 0 at max=680.0 while keeping pane 1 >= 220.0
        let dragged_right = apply_handle_drag(&specs, &initial, 0, 900.0);
        assert!(dragged_right[0] <= 680.0 + 0.01);
        assert!(dragged_right[1] >= 220.0 - 0.01);
        assert!((dragged_right[0] + dragged_right[1] - pair_sum).abs() < 0.01);
    }
}
