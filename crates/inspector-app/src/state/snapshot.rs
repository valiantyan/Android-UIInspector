use super::screenshot::{ScreenshotSurface, decode_screenshot_surface};
use super::source::collect_page_badges;
use super::tree_model::{TreeBuildParams, visible_node_ids};
use super::{AppScreen, InspectorApp, PanelMask};
use gpui::{Context, Window};
use inspector_adb::{ConnectionMode, InspectorSession};
use inspector_protocol::{Snapshot, SnapshotIndex, UiNode, WindowKind};
use std::sync::Arc;

pub(crate) struct PreparedSnapshot {
    pub(crate) snapshot: Snapshot,
    pub(crate) index: SnapshotIndex,
    pub(crate) visible_rects: Arc<Vec<inspector_protocol::Rect>>,
    pub(crate) surface: Option<Arc<ScreenshotSurface>>,
}

const MAX_OVERLAY_BOUNDS_RECTS: usize = 240;

fn collect_visible_rects_bounded(
    node: &UiNode,
    out: &mut Vec<inspector_protocol::Rect>,
    depth: usize,
) {
    if !node.visible || depth > 24 || out.len() >= MAX_OVERLAY_BOUNDS_RECTS {
        return;
    }
    if node.bounds.width() > 0 && node.bounds.height() > 0 {
        out.push(node.bounds);
    }
    for c in &node.children {
        collect_visible_rects_bounded(c, out, depth + 1);
    }
}

/// Fetches a lightweight skeleton snapshot (+ screenshot), builds `SnapshotIndex` and bounded
/// overlay rects once on the background thread, decodes screenshot zero-copy (NV12 IOSurface on
/// macOS, single-pass `zune-jpeg BGRA` elsewhere), and guarantees properties are loaded for the
/// selected node in the same task.
pub(crate) fn fetch_snapshot_with_selected_props(
    session: &InspectorSession,
    preferred_node_id: Option<u64>,
) -> std::io::Result<PreparedSnapshot> {
    let (mut snap, shot_bytes) = session.fetch_snapshot_for(preferred_node_id)?;
    let idx = SnapshotIndex::build(&snap);
    if !snap.read_only_mode {
        let top_win = snap
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .map(|w| w.root.node_id);
        let target_id = preferred_node_id
            .filter(|&id| idx.get_node(&snap, id).is_some())
            .or_else(|| pick_default_selected_node(&snap, top_win));
        if let Some(tid) = target_id
            && idx
                .get_node(&snap, tid)
                .is_some_and(|n| n.properties.is_empty())
            && let Ok(props) = session.fetch_node_properties(tid)
            && !props.is_empty()
        {
            idx.merge_node_properties(&mut snap, tid, props);
        }
    }
    let mut visible_rects = Vec::with_capacity(MAX_OVERLAY_BOUNDS_RECTS);
    for w in snap.windows.iter().rev() {
        collect_visible_rects_bounded(&w.root, &mut visible_rects, 0);
    }
    let surface = decode_screenshot_surface(shot_bytes);
    Ok(PreparedSnapshot {
        snapshot: snap,
        index: idx,
        visible_rects: Arc::new(visible_rects),
        surface,
    })
}

/// Picks a meaningful initial node instead of DecorView (preferring active Fragment root, then
/// first child under `@id/android:content`, falling back to the window root).
pub(crate) fn pick_default_selected_node(
    snap: &Snapshot,
    top_win_root_id: Option<u64>,
) -> Option<u64> {
    let win = top_win_root_id
        .and_then(|id| snap.windows.iter().find(|w| w.root.node_id == id))
        .or_else(|| snap.windows.last())?;

    if let Some(frag_id) = find_first_concrete_fragment_node(&win.root) {
        return Some(frag_id);
    }
    if let Some(content) = find_android_content_node(&win.root) {
        if let Some(first_vis) = content.children.iter().find(|c| c.visible) {
            return Some(first_vis.node_id);
        }
        return Some(content.node_id);
    }
    Some(win.root.node_id)
}

fn find_first_concrete_fragment_node(node: &UiNode) -> Option<u64> {
    if !node.visible {
        return None;
    }
    for c in &node.children {
        if let Some(found) = find_first_concrete_fragment_node(c) {
            return Some(found);
        }
    }
    if let Some(frag) = &node.fragment_name {
        let short = frag.rsplit('.').next().unwrap_or(frag);
        if !short.contains("NavHostFragment")
            && !short.contains("SupportRequestManagerFragment")
            && !short.contains("ReportFragment")
        {
            return Some(node.node_id);
        }
    }
    None
}

pub fn find_android_content_node(node: &UiNode) -> Option<&UiNode> {
    if node.res_id_name.as_deref() == Some("android:content") {
        return Some(node);
    }
    for c in &node.children {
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
            index: idx,
            visible_rects,
            surface: decoded_surface,
        } = prepared;
        let prev_top_win = self.snapshot.snapshot.as_ref().and_then(|s| {
            s.windows
                .iter()
                .rev()
                .find(|w| w.kind != WindowKind::Toast)
                .map(|w| w.root.node_id)
        });
        let next_top_win = snap
            .windows
            .iter()
            .rev()
            .find(|w| w.kind != WindowKind::Toast)
            .map(|w| w.root.node_id);

        if let Some(surf) = decoded_surface {
            self.replace_screenshot_surface(Some(surf), window, cx);
        } else if prev_top_win != next_top_win {
            self.replace_screenshot_surface(None, window, cx);
        }

        let top_window_changed = prev_top_win.is_some() && next_top_win != prev_top_win;
        let still_exists = self
            .selection
            .selected_node_id
            .is_some_and(|id| idx.get_node(&snap, id).is_some());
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
            .is_some_and(|hid| idx.get_node(&snap, hid).is_none());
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
        if let Some(sel) = self.selection.selected_node_id
            && let Some(node) = idx.get_node(&snap, sel)
            && !node.properties.is_empty()
        {
            self.snapshot
                .prop_cache
                .insert(sel, node.properties.clone());
        }
        self.snapshot.snapshot = Some(Arc::new(snap));
        self.snapshot.snapshot_index = Some(Arc::new(idx));
        self.session.active_package_version = self.session.active_package_version.wrapping_add(1);
        self.notify_adb_signal(cx);
        self.notify_network_signal(cx);
        self.refresh_source_root_validity(false, cx);
        self.snapshot.cached_visible_rects = visible_rects;
        self.snapshot.snapshot_gen = self.snapshot.snapshot_gen.wrapping_add(1);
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
        if let Some(idx) = &self.snapshot.snapshot_index {
            for ancestor_id in idx.ancestor_ids(node_id) {
                if self.selection.collapsed_nodes.remove(&ancestor_id) {
                    expanded_any = true;
                }
            }
        } else if let Some(snap) = &self.snapshot.snapshot {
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

    /// Lazily loads properties for a single selected node from cache or over RPC (~3ms).
    pub(crate) fn ensure_selected_node_properties(
        &mut self,
        node_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_loaded = self
            .selected_node()
            .is_some_and(|n| n.node_id == node_id && !n.properties.is_empty());
        if already_loaded {
            return;
        }
        if let Some(cached) = self.snapshot.prop_cache.get(&node_id).cloned()
            && let (Some(snap_arc), Some(idx)) = (
                self.snapshot.snapshot.as_mut(),
                self.snapshot.snapshot_index.as_ref(),
            )
        {
            idx.merge_node_properties(Arc::make_mut(snap_arc), node_id, cached);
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
        self.snapshot.prop_fetch_gen = self.snapshot.prop_fetch_gen.wrapping_add(1);
        let req_gen = self.snapshot.prop_fetch_gen;
        let epoch = self.session.session_gen;
        let task = cx
            .background_executor()
            .spawn(async move { session.fetch_node_properties(node_id) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(props) = task.await
                && !props.is_empty()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.session.session_gen != epoch {
                        return;
                    }
                    this.snapshot.prop_cache.insert(node_id, props.clone());
                    if let (Some(snap_arc), Some(idx)) = (
                        this.snapshot.snapshot.as_mut(),
                        this.snapshot.snapshot_index.as_ref(),
                    ) {
                        idx.merge_node_properties(Arc::make_mut(snap_arc), node_id, props);
                    }
                    if this.snapshot.prop_fetch_gen == req_gen
                        && this.selection.selected_node_id == Some(node_id)
                    {
                        this.sync_active_property_editor_after_snapshot(window, cx);
                        this.notify_panels(PanelMask::PROPERTY, cx);
                    }
                });
            }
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

    pub fn selected_node(&self) -> Option<&UiNode> {
        let id = self.selection.selected_node_id?;
        let snap = self.snapshot.snapshot.as_ref()?;
        if let Some(idx) = &self.snapshot.snapshot_index {
            idx.get_node(snap, id)
        } else {
            snap.find_node(id)
        }
    }

    pub fn tree_build_params(&self) -> TreeBuildParams<'_> {
        TreeBuildParams {
            snapshot: self.snapshot.snapshot.as_deref(),
            snapshot_index: self.snapshot.snapshot_index.as_deref(),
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
        let idx = SnapshotIndex::build(&snap);
        let mut visible_rects = Vec::with_capacity(MAX_OVERLAY_BOUNDS_RECTS);
        for w in snap.windows.iter().rev() {
            collect_visible_rects_bounded(&w.root, &mut visible_rects, 0);
        }
        let prepared = PreparedSnapshot {
            snapshot: snap,
            index: idx,
            visible_rects: Arc::new(visible_rects),
            surface,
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
    use inspector_protocol::{NodeKind, Rect, WindowNode};

    fn node(id: u64, res_id: Option<&str>, frag: Option<&str>, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout".into(),
            simple_name: "FrameLayout".into(),
            res_id_name: res_id.map(str::to_string),
            source_layout_res: None,
            fragment_name: frag.map(str::to_string),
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
            properties: Vec::new(),
            children,
        }
    }

    #[test]
    fn default_selection_skips_decor_view_and_prefers_concrete_fragment() {
        let frag_root = node(4, Some("frag_root"), Some("com.demo.HomeFragment"), vec![]);
        let nav_host = node(
            3,
            Some("nav_host"),
            Some("androidx.navigation.fragment.NavHostFragment"),
            vec![frag_root],
        );
        let content = node(2, Some("android:content"), None, vec![nav_host]);
        let decor = node(1, None, None, vec![content]);
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "com.demo.MainActivity".into(),
                bounds: decor.bounds,
                root: decor,
            }],
        };

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(4));
    }

    #[test]
    fn default_selection_falls_back_to_android_content_child_when_no_fragment() {
        let business_root = node(3, Some("main_container"), None, vec![]);
        let content = node(2, Some("android:content"), None, vec![business_root]);
        let decor = node(1, None, None, vec![content]);
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "com.demo.MainActivity".into(),
                bounds: decor.bounds,
                root: decor,
            }],
        };

        assert_eq!(pick_default_selected_node(&snap, Some(1)), Some(3));
    }
}
