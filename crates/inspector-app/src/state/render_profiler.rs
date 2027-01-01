use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Render, StyleRefinement, Styled, Window, div, px,
};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

/// Identifies each isolated UI panel/overlay measured by [`RenderPhaseProbe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum PanelId {
    Toolbar = 0,
    ScreenCanvas = 1,
    HierarchyTree = 2,
    Property = 3,
    StatusBar = 4,
    CanvasHoverOverlay = 5,
    ColorReadoutBadge = 6,
    OptimisticCanvasOverlay = 7,
}

impl PanelId {
    pub const COUNT: usize = 8;

    pub const ALL: [Self; Self::COUNT] = [
        Self::Toolbar,
        Self::ScreenCanvas,
        Self::HierarchyTree,
        Self::Property,
        Self::StatusBar,
        Self::CanvasHoverOverlay,
        Self::ColorReadoutBadge,
        Self::OptimisticCanvasOverlay,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Toolbar => "ToolbarPanel",
            Self::ScreenCanvas => "ScreenCanvasPanel",
            Self::HierarchyTree => "HierarchyTreePanel",
            Self::Property => "PropertyPanel",
            Self::StatusBar => "StatusBarPanel",
            Self::CanvasHoverOverlay => "CanvasHoverOverlay",
            Self::ColorReadoutBadge => "ColorReadoutBadge",
            Self::OptimisticCanvasOverlay => "OptimisticCanvasOverlay",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PanelRenderStats {
    pub renders: u64,
    pub prepaint_calls: u64,
    pub paint_calls: u64,
    pub prepaint_ns: u64,
    pub paint_ns: u64,
}

impl PanelRenderStats {
    pub fn delta_since(self, before: Self) -> Self {
        Self {
            renders: self.renders.saturating_sub(before.renders),
            prepaint_calls: self.prepaint_calls.saturating_sub(before.prepaint_calls),
            paint_calls: self.paint_calls.saturating_sub(before.paint_calls),
            prepaint_ns: self.prepaint_ns.saturating_sub(before.prepaint_ns),
            paint_ns: self.paint_ns.saturating_sub(before.paint_ns),
        }
    }

    pub fn prepaint_ms(self) -> f64 {
        self.prepaint_ns as f64 / 1_000_000.0
    }

    pub fn paint_ms(self) -> f64 {
        self.paint_ns as f64 / 1_000_000.0
    }
}

struct AtomicPanelCounters {
    renders: AtomicU64,
    prepaint_calls: AtomicU64,
    paint_calls: AtomicU64,
    prepaint_ns: AtomicU64,
    paint_ns: AtomicU64,
}

impl AtomicPanelCounters {
    const fn new() -> Self {
        Self {
            renders: AtomicU64::new(0),
            prepaint_calls: AtomicU64::new(0),
            paint_calls: AtomicU64::new(0),
            prepaint_ns: AtomicU64::new(0),
            paint_ns: AtomicU64::new(0),
        }
    }

    fn snapshot(&self) -> PanelRenderStats {
        PanelRenderStats {
            renders: self.renders.load(Ordering::Acquire),
            prepaint_calls: self.prepaint_calls.load(Ordering::Acquire),
            paint_calls: self.paint_calls.load(Ordering::Acquire),
            prepaint_ns: self.prepaint_ns.load(Ordering::Acquire),
            paint_ns: self.paint_ns.load(Ordering::Acquire),
        }
    }

    fn reset(&self) {
        self.renders.store(0, Ordering::Release);
        self.prepaint_calls.store(0, Ordering::Release);
        self.paint_calls.store(0, Ordering::Release);
        self.prepaint_ns.store(0, Ordering::Release);
        self.paint_ns.store(0, Ordering::Release);
    }
}

static PROFILING_ENABLED: AtomicBool = AtomicBool::new(false);
static PANEL_COUNTERS: [AtomicPanelCounters; PanelId::COUNT] = [
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
    AtomicPanelCounters::new(),
];

/// Enables or disables nanosecond `Prepaint`/`Paint` timing instrumentation.
/// Zero-overhead (~1 relaxed atomic check) when disabled in standard desktop runs.
pub fn set_profiling_enabled(enabled: bool) {
    PROFILING_ENABLED.store(enabled, Ordering::Release);
}

pub fn is_profiling_enabled() -> bool {
    PROFILING_ENABLED.load(Ordering::Relaxed)
}

pub fn reset_all_panel_stats() {
    for c in &PANEL_COUNTERS {
        c.reset();
    }
}

pub fn record_panel_render(panel: PanelId) {
    if is_profiling_enabled() {
        PANEL_COUNTERS[panel as usize]
            .renders
            .fetch_add(1, Ordering::Relaxed);
    }
}

pub fn panel_stats(panel: PanelId) -> PanelRenderStats {
    PANEL_COUNTERS[panel as usize].snapshot()
}

pub fn snapshot_all_panel_stats() -> [PanelRenderStats; PanelId::COUNT] {
    std::array::from_fn(|i| PANEL_COUNTERS[i].snapshot())
}

/// Transparent GPUI element wrapping a panel's root child to record exact `Prepaint` and `Paint`
/// execution counts and nanosecond durations. When GPUI's `Entity::cached(StyleRefinement)` hits
/// `reuse_prepaint` / `reuse_paint`, neither `prepaint` nor `paint` runs (exact `0` / `0.00 ms`).
pub struct RenderPhaseProbe {
    panel: PanelId,
    child: AnyElement,
}

impl RenderPhaseProbe {
    pub fn wrap(panel: PanelId, child: impl IntoElement) -> AnyElement {
        if !is_profiling_enabled() {
            return child.into_any_element();
        }
        Self {
            panel,
            child: child.into_any_element(),
        }
        .into_any_element()
    }
}

impl Element for RenderPhaseProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let t0 = Instant::now();
        self.child.prepaint(window, cx);
        let ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        let counters = &PANEL_COUNTERS[self.panel as usize];
        counters.prepaint_calls.fetch_add(1, Ordering::Relaxed);
        counters.prepaint_ns.fetch_add(ns, Ordering::Relaxed);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let t0 = Instant::now();
        self.child.paint(window, cx);
        let ns = t0.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        let counters = &PANEL_COUNTERS[self.panel as usize];
        counters.paint_calls.fetch_add(1, Ordering::Relaxed);
        counters.paint_ns.fetch_add(ns, Ordering::Relaxed);
    }
}

/// Embeds a fill-sized panel (`size_full()`) through GPUI's `.cached(StyleRefinement)` render
/// firewall whenever Accessibility is inactive (standard desktop use & real Metal profiler runs).
///
/// shortcut: gpui 0.3.0 `Window::reuse_prepaint` does not replay `accesskit::Node` entries into
/// `window.a11y.nodes`, so while an assistive technology (`window.is_a11y_active()`) is attached
/// we fall back to uncached `Entity` rendering to prevent cached siblings from disappearing from
/// macOS Accessibility; remove once upstream GPUI replays a11y nodes during `reuse_prepaint`.
pub fn embed_cached_fill<T: Render>(entity: Entity<T>, window: &Window) -> AnyElement {
    if !window.is_a11y_active() {
        entity
            .cached(StyleRefinement::default().size_full())
            .into_any_element()
    } else {
        entity.into_any_element()
    }
}

/// Embeds a full-width fixed-height bar (`ToolbarPanel`, `StatusBarPanel`) through `.cached()`.
pub fn embed_cached_bar<T: Render>(
    entity: Entity<T>,
    height_px: f32,
    window: &Window,
) -> AnyElement {
    if !window.is_a11y_active() {
        entity
            .cached(
                StyleRefinement::default()
                    .w_full()
                    .h(px(height_px))
                    .flex_shrink_0(),
            )
            .into_any_element()
    } else {
        div()
            .w_full()
            .h(px(height_px))
            .flex_shrink_0()
            .child(entity)
            .into_any_element()
    }
}

/// Embeds a fixed-size inline widget (such as `ColorReadoutBadge`) through `.cached()`.
pub fn embed_cached_fixed<T: Render>(
    entity: Entity<T>,
    width_px: f32,
    height_px: f32,
    window: &Window,
) -> AnyElement {
    if !window.is_a11y_active() {
        entity
            .cached(
                StyleRefinement::default()
                    .w(px(width_px))
                    .h(px(height_px))
                    .flex_shrink_0(),
            )
            .into_any_element()
    } else {
        div()
            .w(px(width_px))
            .h(px(height_px))
            .flex_shrink_0()
            .child(entity)
            .into_any_element()
    }
}
