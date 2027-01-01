use super::screenshot::{ScreenshotApplyResult, ScreenshotSurface, apply_screenshot_update};
use super::source::collect_page_badges;
use super::tree_model::{TreeBuildParams, visible_node_ids};
use super::{AppScreen, InspectorApp, PanelMask};
use gpui::{Context, Window};
use inspector_adb::{ConnectionMode, InspectorSession, ProgressiveSnapshot, ScreenshotUpdate};
use inspector_protocol::{NodeRef, PropertyValue, Rect, Snapshot, WindowKind};
use std::io;
use std::sync::{Arc, mpsc};
use std::time::Duration;

pub(crate) struct PreparedSnapshot {
    pub(crate) snapshot: Snapshot,
    pub(crate) visible_rects: Arc<Vec<Rect>>,
    pub(crate) surface: Option<Arc<ScreenshotSurface>>,
    pub(crate) immediate_update: Option<ScreenshotUpdate>,
    pub(crate) screenshot_rx: Option<mpsc::Receiver<io::Result<ScreenshotUpdate>>>,
}

const MAX_OVERLAY_BOUNDS_RECTS: usize = 240;

fn collect_visible_rects_bounded(node: NodeRef<'_>, out: &mut Vec<Rect>, depth: usize) {
    if !node.visible() || depth > 24 || out.len() >= MAX_OVERLAY_BOUNDS_RECTS {
        return;
    }
    let b = node.bounds();
    if b.width() > 0 && b.height() > 0 {
        out.push(b);
    }
    for c in node.children() {
        collect_visible_rects_bounded(c, out, depth + 1);
    }
}

fn prepare_from_progressive(
    session: &InspectorSession,
    prog: ProgressiveSnapshot,
    preferred_node_id: Option<u64>,
) -> PreparedSnapshot {
    let ProgressiveSnapshot {
        mut snapshot,
        screenshot_rx,
        ..
    } = prog;

    if !snapshot.read_only_mode {
        let top_win = snapshot
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .and_then(|w| snapshot.window_root_id(w));
        let target_id = preferred_node_id
            .filter(|&id| snapshot.get_node(id).is_some())
            .or_else(|| pick_default_selected_node(&snapshot, top_win));
        if let Some(tid) = target_id
            && snapshot.node_properties(tid).is_empty()
            && let Ok(props) = session.fetch_node_properties(tid)
            && !props.is_empty()
        {
            snapshot.merge_node_properties(tid, props);
        }
    }

    let mut visible_rects = Vec::with_capacity(MAX_OVERLAY_BOUNDS_RECTS);
    for w in snapshot.windows.iter().rev() {
        if let Some(root) = snapshot.window_root(w) {
            collect_visible_rects_bounded(root, &mut visible_rects, 0);
        }
    }

    // If screenshot update is already ready, decode full frames now or retain DirtyRect/Unchanged
    // for compositing against the active surface; otherwise keep `screenshot_rx` for async update.
    let mut surface = None;
    let mut immediate_update = None;
    let mut pending_rx = None;
    if let Some(rx) = screenshot_rx {
        match rx.try_recv() {
            Ok(Ok(ScreenshotUpdate::Full(bytes))) => {
                surface = super::screenshot::decode_screenshot_surface(bytes);
            }
            Ok(Ok(other)) => {
                immediate_update = Some(other);
            }
            Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected) => {}
            Err(mpsc::TryRecvError::Empty) => {
                pending_rx = Some(rx);
            }
        }
    }

    PreparedSnapshot {
        snapshot,
        visible_rects: Arc::new(visible_rects),
        surface,
        immediate_update,
        screenshot_rx: pending_rx,
    }
}

/// Fetches a flat Arena snapshot progressively (Wire v2 tree arrives immediately in ~4-6ms while
/// screenshot streams asynchronously), guaranteeing selected node properties are populated.
pub(crate) fn fetch_snapshot_with_selected_props(
    session: &InspectorSession,
    preferred_node_id: Option<u64>,
) -> io::Result<PreparedSnapshot> {
    let prog = session.fetch_snapshot_progressive(preferred_node_id, true)?;
    Ok(prepare_from_progressive(session, prog, preferred_node_id))
}

/// Fetches a tree-only flat Arena snapshot (used during debounced dirty-rect calibration).
pub(crate) fn fetch_snapshot_tree_only(
    session: &InspectorSession,
    preferred_node_id: Option<u64>,
) -> io::Result<PreparedSnapshot> {
    let prog = session.fetch_snapshot_progressive(preferred_node_id, false)?;
    Ok(prepare_from_progressive(session, prog, preferred_node_id))
}

/// Executes compound `SetPropertyAndSync` in a single Wire v2 round-trip (tree + selected props
/// immediately, screenshot or lossless dirty rect progressively).
pub(crate) fn set_property_and_sync_prepared(
    session: &InspectorSession,
    node_id: u64,
    key: &str,
    value: PropertyValue,
    include_screenshot: bool,
    prefer_dirty_rect: bool,
) -> io::Result<PreparedSnapshot> {
    let prog = session.set_property_and_sync_progressive_opts(
        node_id,
        key,
        value,
        include_screenshot,
        prefer_dirty_rect,
    )?;
    Ok(prepare_from_progressive(session, prog, Some(node_id)))
}

/// Picks a meaningful initial node instead of DecorView (preferring active Fragment root, then
/// first child under `@id/android:content`, falling back to the window root).
pub(crate) fn pick_default_selected_node(
    snap: &Snapshot,
    top_win_root_id: Option<u64>,
) -> Option<u64> {
    let win = top_win_root_id
        .and_then(|id| {
            snap.windows
                .iter()
                .find(|w| snap.window_root_id(w) == Some(id))
        })
        .or_else(|| snap.windows.last())?;
    let root = snap.window_root(win)?;

    if let Some(frag_id) = find_first_concrete_fragment_node(root) {
        return Some(frag_id);
    }
    if let Some(content) = find_android_content_node(root) {
        if let Some(first_vis) = content.children().find(|c| c.visible()) {
            return Some(first_vis.node_id());
        }
        return Some(content.node_id());
    }
    Some(root.node_id())
}

fn find_first_concrete_fragment_node(node: NodeRef<'_>) -> Option<u64> {
    if !node.visible() {
        return None;
    }
    for c in node.children() {
        if let Some(found) = find_first_concrete_fragment_node(c) {
            return Some(found);
        }
    }
    if let Some(frag) = node.fragment_name() {
        let short = frag.rsplit('.').next().unwrap_or(frag);
        if !short.contains("NavHostFragment")
            && !short.contains("SupportRequestManagerFragment")
            && !short.contains("ReportFragment")
        {
            return Some(node.node_id());
        }
    }
    None
}

pub fn find_android_content_node(node: NodeRef<'_>) -> Option<NodeRef<'_>> {
    if node.res_id_name() == Some("android:content") {
        return Some(node);
    }
    for c in node.children() {
        if let Some(found) = find_android_content_node(c) {
            return Some(found);
        }
    }
    None
}

impl InspectorApp {
    pub(super) fn replace_screenshot_surface(
        &mut self,
        next: Option<Arc<ScreenshotSurface>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.snapshot.screenshot.take() {
            old.drop_from_window(window, cx);
        }
        self.snapshot.screenshot = next;
    }

    pub(crate) fn apply_prepared_snapshot(
        &mut self,
        prepared: PreparedSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let PreparedSnapshot {
            snapshot: snap,
            visible_rects,
            surface: decoded_surface,
            immediate_update,
            screenshot_rx,
        } = prepared;
        let prev_top_win = self.snapshot.snapshot.as_ref().and_then(|s| {
            s.windows
                .iter()
                .rev()
                .find(|w| w.kind != WindowKind::Toast)
                .and_then(|w| s.window_root_id(w))
        });
        let next_top_win = snap
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .and_then(|w| snap.window_root_id(w));

        if let Some(surf) = decoded_surface {
            self.replace_screenshot_surface(Some(surf), window, cx);
        } else if let Some(update) = immediate_update {
            if let ScreenshotApplyResult::Replace(next_surf) =
                apply_screenshot_update(self.snapshot.screenshot.as_deref(), update)
                && let Some(surf) = next_surf
            {
                self.replace_screenshot_surface(Some(surf), window, cx);
            }
        } else if screenshot_rx.is_none() && prev_top_win != next_top_win {
            self.replace_screenshot_surface(None, window, cx);
        }

        let top_window_changed = prev_top_win.is_some() && next_top_win != prev_top_win;
        let still_exists = self
            .selection
            .selected_node_id
            .is_some_and(|id| snap.get_node(id).is_some());
        if top_window_changed || !still_exists {
            self.selection.selected_node_id = pick_default_selected_node(&snap, next_top_win);
            self.selection
                .click_to_edit_slot
                .on_node_selected(self.selection.selected_node_id);
            self.selection.pending_scroll_to_selected = true;
        }
        let hover_stale = self
            .canvas_hover
            .read(cx)
            .hover_node_id
            .is_some_and(|hid| snap.get_node(hid).is_none());
        if hover_stale {
            self.canvas_hover.update(cx, |s, cx| {
                s.hover_node_id = None;
                cx.notify();
            });
        }
        self.snapshot.cached_page_badges = collect_page_badges(&snap);
        if !snap.read_only_mode {
            // Device-side PropertyMutator.ORIGINALS is the single source of truth for live dirty state
            self.sync_dirty_from_snapshot(&snap);
        }
        self.edits.pending_prop_values.clear();
        self.snapshot.prop_cache.clear();
        if let Some(sel) = self.selection.selected_node_id {
            let props = snap.node_properties(sel);
            if !props.is_empty() {
                self.snapshot.prop_cache.insert(sel, props.to_vec());
            }
        }
        self.snapshot.snapshot = Some(Arc::new(snap));
        self.session.active_package_version = self.session.active_package_version.wrapping_add(1);
        self.notify_adb_signal(cx);
        self.notify_network_signal(cx);
        self.refresh_source_root_validity(false, cx);
        self.snapshot.cached_visible_rects = visible_rects;
        self.snapshot.snapshot_gen = self.snapshot.snapshot_gen.wrapping_add(1);
        let expected_snap_gen = self.snapshot.snapshot_gen;
        let epoch = self.session.session_gen;

        if let Some(rx) = screenshot_rx {
            let existing_surface = self.snapshot.screenshot.clone();
            let shot_task = cx.background_executor().spawn(async move {
                match rx.recv_timeout(Duration::from_secs(8)) {
                    Ok(Ok(update)) => {
                        Some(apply_screenshot_update(existing_surface.as_deref(), update))
                    }
                    _ => None,
                }
            });
            cx.spawn_in(window, async move |this, cx| {
                let maybe_res = shot_task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.session.session_gen != epoch
                        || this.snapshot.snapshot_gen != expected_snap_gen
                    {
                        return;
                    }
                    match maybe_res {
                        Some(ScreenshotApplyResult::KeepExisting) => {
                            // 0B FrameUnchanged: zero decode, zero texture upload, zero canvas redraw!
                        }
                        Some(ScreenshotApplyResult::Replace(Some(surf))) => {
                            this.replace_screenshot_surface(Some(surf), window, cx);
                            this.notify_panels(PanelMask::CANVAS, cx);
                        }
                        _ if top_window_changed => {
                            this.replace_screenshot_surface(None, window, cx);
                            this.notify_panels(PanelMask::CANVAS, cx);
                        }
                        _ => {}
                    }
                });
            })
            .detach();
        }

        self.sync_active_property_editor_after_snapshot(window, cx);
        if let Some(sel) = self.selection.selected_node_id {
            self.ensure_selected_node_properties(sel, window, cx);
        }
    }

    pub(crate) fn sync_dirty_from_snapshot(&mut self, snap: &Snapshot) {
        self.edits.dirty_nodes = Arc::new(snap.dirty_node_ids.iter().copied().collect());
        self.edits
            .edit_diffs
            .retain(|(nid, _), _| self.edits.dirty_nodes.contains(nid));
        self.edits
            .edit_diff_seqs
            .retain(|(nid, _), _| self.edits.dirty_nodes.contains(nid));
        self.edits.dirty_edits = !self.edits.dirty_nodes.is_empty();
    }

    pub fn select_node(&mut self, node_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let mut expanded_any = false;
        if let Some(snap) = &self.snapshot.snapshot {
            for ancestor_id in snap.ancestor_ids(node_id) {
                if self.selection.collapsed_nodes.remove(&ancestor_id) {
                    expanded_any = true;
                }
            }
        }
        if expanded_any {
            self.selection.collapsed_gen = self.selection.collapsed_gen.wrapping_add(1);
        }
        self.selection.pending_scroll_to_selected = true;
        self.root_focus_handle.focus(window, cx);
        if self.selection.selected_node_id == Some(node_id) {
            self.notify_panels(
                PanelMask::CANVAS | PanelMask::TREE | PanelMask::PROPERTY,
                cx,
            );
            return;
        }
        self.selection.selected_node_id = Some(node_id);
        self.selection.canvas_hit_menu = None;
        self.edits.invalid_prop_keys.clear();
        // Click-to-Edit: switching nodes destroys any active editor and allocates 0 InputState entities.
        self.selection.active_prop_editor = None;
        self.selection
            .click_to_edit_slot
            .on_node_selected(Some(node_id));
        self.ensure_selected_node_properties(node_id, window, cx);
        self.notify_panels(
            PanelMask::CANVAS | PanelMask::TREE | PanelMask::PROPERTY,
            cx,
        );
    }

    /// Lazily loads properties for a single selected node using single-slot Latest-Wins + 12B
    /// `CancelReq` on Wire v2 so rapid keyboard navigation cancels superseded RPCs immediately.
    pub(crate) fn ensure_selected_node_properties(
        &mut self,
        node_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_loaded = self
            .selected_node()
            .is_some_and(|n| n.node_id() == node_id && !n.properties().is_empty());
        if already_loaded {
            if let (Some(session), Some(prev_req_id)) = (
                self.session.session.as_ref(),
                self.snapshot.in_flight_prop_req_id.take(),
            ) {
                session.cancel_request(prev_req_id);
            }
            return;
        }
        if let Some(cached) = self.snapshot.prop_cache.get(&node_id).cloned()
            && let Some(snap_arc) = self.snapshot.snapshot.as_mut()
        {
            if let (Some(session), Some(prev_req_id)) = (
                self.session.session.as_ref(),
                self.snapshot.in_flight_prop_req_id.take(),
            ) {
                session.cancel_request(prev_req_id);
            }
            Arc::make_mut(snap_arc).merge_node_properties(node_id, cached);
            self.sync_active_property_editor_after_snapshot(window, cx);
            return;
        }
        if self
            .snapshot
            .snapshot
            .as_ref()
            .is_some_and(|s| s.read_only_mode)
        {
            return;
        }
        let Some(session) = self.session.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }

        // Single-slot Latest-Wins: immediately cancel any superseded in-flight property RPC
        if let Some(prev_req_id) = self.snapshot.in_flight_prop_req_id.take() {
            session.cancel_request(prev_req_id);
        }

        self.snapshot.prop_fetch_gen = self.snapshot.prop_fetch_gen.wrapping_add(1);
        let req_gen = self.snapshot.prop_fetch_gen;
        let epoch = self.session.session_gen;

        let handle = match session.start_node_properties_request(node_id) {
            Ok(h) => h,
            Err(_) => return,
        };
        let req_id = handle.req_id;
        if req_id != 0 {
            self.snapshot.in_flight_prop_req_id = Some(req_id);
        }

        let task = cx
            .background_executor()
            .spawn(async move { handle.recv_timeout(Duration::from_secs(5)) });
        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                if this.snapshot.in_flight_prop_req_id == Some(req_id) {
                    this.snapshot.in_flight_prop_req_id = None;
                }
                if let Ok(props) = res
                    && !props.is_empty()
                {
                    this.snapshot.prop_cache.insert(node_id, props.clone());
                    if let Some(snap_arc) = this.snapshot.snapshot.as_mut() {
                        Arc::make_mut(snap_arc).merge_node_properties(node_id, props);
                    }
                    if this.snapshot.prop_fetch_gen == req_gen
                        && this.selection.selected_node_id == Some(node_id)
                    {
                        this.sync_active_property_editor_after_snapshot(window, cx);
                        this.notify_panels(PanelMask::PROPERTY, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub fn select_node_from_canvas(
        &mut self,
        node_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_tree_filtering() {
            let visible = visible_node_ids(&self.selection.cached_tree, &self.tree_build_params());
            if !visible.contains(&node_id) {
                self.clear_tree_filter(window, cx);
            }
        }
        self.select_node(node_id, window, cx);
    }

    pub fn toggle_collapse(&mut self, node_id: u64, cx: &mut Context<Self>) {
        if !self.selection.collapsed_nodes.remove(&node_id) {
            self.selection.collapsed_nodes.insert(node_id);
        }
        self.selection.collapsed_gen = self.selection.collapsed_gen.wrapping_add(1);
        self.notify_panels(PanelMask::TREE, cx);
    }

    pub fn selected_node(&self) -> Option<NodeRef<'_>> {
        let id = self.selection.selected_node_id?;
        let snap = self.snapshot.snapshot.as_ref()?;
        snap.get_node(id)
    }

    pub fn tree_build_params(&self) -> TreeBuildParams<'_> {
        TreeBuildParams {
            snapshot: self.snapshot.snapshot.as_deref(),
            snapshot_gen: self.snapshot.snapshot_gen,
            collapsed_gen: self.selection.collapsed_gen,
            collapsed_nodes: &self.selection.collapsed_nodes,
            selected_node_id: self.selection.selected_node_id,
            filter_text: &self.selection.tree_filter_text,
            compact_system_tree: self.selection.compact_system_tree,
            hide_invisible_nodes: self.selection.hide_invisible_nodes,
            quick_filter: self.selection.tree_quick_filter,
        }
    }

    pub(super) fn commit_tree_filter_text(&mut self, next: String, cx: &mut Context<Self>) {
        if self.selection.tree_filter_text != next {
            self.selection.tree_filter_text = next;
            self.notify_panels(PanelMask::TREE, cx);
        }
    }

    pub(super) fn flush_tree_search_debounce(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.selection.tree_search_debounce.flush() {
            self.commit_tree_filter_text(pending, cx);
        }
    }

    /// Installs a synthetic workspace snapshot + screenshot surface for offline GPUI Metal
    /// render-isolation verification (`examples/verify_render_isolation.rs`).
    pub fn install_synthetic_workspace(
        &mut self,
        snap: Snapshot,
        surface: Option<Arc<ScreenshotSurface>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut visible_rects = Vec::with_capacity(MAX_OVERLAY_BOUNDS_RECTS);
        for w in snap.windows.iter().rev() {
            if let Some(root) = snap.window_root(w) {
                collect_visible_rects_bounded(root, &mut visible_rects, 0);
            }
        }
        let prepared = PreparedSnapshot {
            snapshot: snap,
            visible_rects: Arc::new(visible_rects),
            surface,
            immediate_update: None,
            screenshot_rx: None,
        };
        self.session.screen = AppScreen::Workspace;
        self.session.adb_health_checking = false;
        self.session.adb_gate_blocked = false;
        self.apply_prepared_snapshot(prepared, window, cx);
        self.notify_panels(PanelMask::ALL, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NO_IDX, NodeBuildInput, NodeKind, SnapshotBuilder};

    fn make_input<'a>(
        id: u64,
        res_id: Option<&'a str>,
        frag: Option<&'a str>,
    ) -> NodeBuildInput<'a> {
        NodeBuildInput {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout",
            simple_name: "FrameLayout",
            res_id_name: res_id,
            source_layout_res: None,
            fragment_name: frag,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
            visible: true,
        }
    }

    #[test]
    fn default_selection_skips_decor_view_and_prefers_concrete_fragment() {
        let mut b = SnapshotBuilder::new("com.demo", 1, 1080, 2400, 3.0);
        let w = b.begin_window(
            1,
            WindowKind::Activity,
            "com.demo.MainActivity",
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
        );
        let decor = b.push_node(w, NO_IDX, 0, make_input(1, None, None), Vec::new());
        let content = b.push_node(
            w,
            decor,
            1,
            make_input(2, Some("android:content"), None),
            Vec::new(),
        );
        let nav = b.push_node(
            w,
            content,
            2,
            make_input(
                3,
                Some("nav_host"),
                Some("androidx.navigation.fragment.NavHostFragment"),
            ),
            Vec::new(),
        );
        let frag = b.push_node(
            w,
            nav,
            3,
            make_input(4, Some("frag_root"), Some("com.demo.HomeFragment")),
            Vec::new(),
        );
        b.finish_node(frag);
        b.finish_node(nav);
        b.finish_node(content);
        b.finish_node(decor);
        b.end_window(w);
        let snap = b.build();

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(4));
    }

    #[test]
    fn default_selection_falls_back_to_android_content_child_when_no_fragment() {
        let mut b = SnapshotBuilder::new("com.demo", 1, 1080, 2400, 3.0);
        let w = b.begin_window(
            1,
            WindowKind::Activity,
            "com.demo.MainActivity",
            Rect {
                left: 0,
                top: 0,
                right: 1080,
                bottom: 2400,
            },
        );
        let decor = b.push_node(w, NO_IDX, 0, make_input(1, None, None), Vec::new());
        let content = b.push_node(
            w,
            decor,
            1,
            make_input(2, Some("android:content"), None),
            Vec::new(),
        );
        let biz = b.push_node(
            w,
            content,
            2,
            make_input(3, Some("main_container"), None),
            Vec::new(),
        );
        b.finish_node(biz);
        b.finish_node(content);
        b.finish_node(decor);
        b.end_window(w);
        let snap = b.build();

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(3));
    }
}
