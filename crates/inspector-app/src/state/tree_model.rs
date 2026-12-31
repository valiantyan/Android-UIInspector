use super::TreeQuickFilter;
use inspector_protocol::{NodeKind, Snapshot, SnapshotIndex, UiNode};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// Debounce window for incremental hierarchy-tree search keystrokes.
pub const TREE_SEARCH_DEBOUNCE: Duration = Duration::from_millis(50);

pub const ROW_FLAG_WINDOW_HEADER: u8 = 1 << 0;
pub const ROW_FLAG_HAS_CHILDREN: u8 = 1 << 1;
pub const ROW_FLAG_COLLAPSED: u8 = 1 << 2;
pub const ROW_FLAG_DIRECT_MATCH: u8 = 1 << 3;
pub const ROW_FLAG_VISIBLE: u8 = 1 << 4;

/// Compact 8-byte `Copy` tree row descriptor (zero `String` clones per row).
/// - When [`ROW_FLAG_WINDOW_HEADER`] is set, `node_idx` is the `window_idx` into `Snapshot::windows`.
/// - Otherwise, `node_idx` indexes `CachedTreeModel::row_node_ids` for O(1) node ID lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRowItem {
    pub node_idx: u32,
    pub depth: u16,
    pub flags: u8,
}

impl TreeRowItem {
    pub const fn window_header(window_idx: u32) -> Self {
        Self {
            node_idx: window_idx,
            depth: 0,
            flags: ROW_FLAG_WINDOW_HEADER,
        }
    }

    pub const fn node(
        node_idx: u32,
        depth: u16,
        visible: bool,
        has_children: bool,
        collapsed: bool,
        is_direct_match: bool,
    ) -> Self {
        let mut flags = 0u8;
        if visible {
            flags |= ROW_FLAG_VISIBLE;
        }
        if has_children {
            flags |= ROW_FLAG_HAS_CHILDREN;
        }
        if collapsed {
            flags |= ROW_FLAG_COLLAPSED;
        }
        if is_direct_match {
            flags |= ROW_FLAG_DIRECT_MATCH;
        }
        Self {
            node_idx,
            depth,
            flags,
        }
    }

    pub const fn is_window_header(self) -> bool {
        self.flags & ROW_FLAG_WINDOW_HEADER != 0
    }

    pub const fn has_children(self) -> bool {
        self.flags & ROW_FLAG_HAS_CHILDREN != 0
    }

    pub const fn is_collapsed(self) -> bool {
        self.flags & ROW_FLAG_COLLAPSED != 0
    }

    pub const fn is_direct_match(self) -> bool {
        self.flags & ROW_FLAG_DIRECT_MATCH != 0
    }

    pub const fn is_visible(self) -> bool {
        self.flags & ROW_FLAG_VISIBLE != 0
    }
}

/// Pure-Rust generation-guarded 50ms search debounce state machine.
/// - Empty queries commit immediately (`0 ms`) so clearing filters feels instantaneous.
/// - Non-empty keystrokes coalesce behind `generation` until 50ms elapses or `flush()` is invoked
///   (e.g., on `Enter` / `Cmd+G`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchDebounceState {
    pending: Option<String>,
    generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebounceDecision {
    /// Commit immediately (e.g., empty/cleared query).
    CommitNow(String),
    /// Schedule a `TREE_SEARCH_DEBOUNCE` timer carrying this generation token.
    Schedule(u64),
}

impl SearchDebounceState {
    pub fn on_input_change(&mut self, next: String) -> DebounceDecision {
        self.generation = self.generation.wrapping_add(1);
        if next.trim().is_empty() {
            self.pending = None;
            DebounceDecision::CommitNow(String::new())
        } else {
            self.pending = Some(next);
            DebounceDecision::Schedule(self.generation)
        }
    }

    /// Commits the pending query only when `gen_id` still matches the latest keystroke.
    pub fn fire_if_current(&mut self, gen_id: u64) -> Option<String> {
        if self.generation == gen_id {
            self.pending.take()
        } else {
            None
        }
    }

    /// Synchronously flushes any un-fired debounced query (used by `Enter` / `Cmd+G`).
    pub fn flush(&mut self) -> Option<String> {
        self.generation = self.generation.wrapping_add(1);
        self.pending.take()
    }

    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.pending = None;
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeCacheKey {
    pub snapshot_gen: u64,
    pub collapsed_gen: u64,
    pub query: String,
    pub compact_system: bool,
    pub hide_invisible: bool,
    pub quick_filter: TreeQuickFilter,
    pub selected_wrapper_id: Option<u64>,
}

#[derive(Default)]
pub struct CachedTreeModel {
    pub key: Option<TreeCacheKey>,
    pub rows: Arc<Vec<TreeRowItem>>,
    /// Dense node ID table indexed by `TreeRowItem::node_idx` for non-header rows.
    pub row_node_ids: Arc<Vec<u64>>,
    /// Effective root node ID per window (indexed by `window_idx`).
    pub window_root_ids: Arc<Vec<u64>>,
    pub match_count: usize,
    pub widest_idx: Option<usize>,
    pub node_id_to_row_idx: HashMap<u64, usize>,
}

/// Read-only projection of tree inputs decoupled from any GPUI view type.
pub struct TreeBuildParams<'a> {
    pub snapshot: Option<&'a Snapshot>,
    pub snapshot_index: Option<&'a SnapshotIndex>,
    pub snapshot_gen: u64,
    pub collapsed_gen: u64,
    pub collapsed_nodes: &'a HashSet<u64>,
    pub selected_node_id: Option<u64>,
    pub filter_text: &'a str,
    pub compact_system_tree: bool,
    pub hide_invisible_nodes: bool,
    pub quick_filter: TreeQuickFilter,
}

struct FlatRow<'a> {
    node: &'a UiNode,
    depth: usize,
    has_children: bool,
    collapsed: bool,
    is_direct_match: bool,
}

pub fn compute_selected_wrapper_id(
    snapshot: Option<&Snapshot>,
    snapshot_index: Option<&SnapshotIndex>,
    compact_system: bool,
    selected_node_id: Option<u64>,
) -> Option<u64> {
    if !compact_system {
        return None;
    }
    let sel = selected_node_id?;
    let snap = snapshot?;
    if let Some(idx) = snapshot_index {
        let win_idx = idx.window_idx(sel)?;
        let content_id = idx.android_content_id(win_idx)?;
        if !idx.is_descendant_of(content_id, sel) {
            return Some(sel);
        }
        return None;
    }
    snap.windows
        .iter()
        .any(|win| {
            find_android_content(&win.root).is_some_and(|content| {
                content.find_node(sel).is_none() && win.root.find_node(sel).is_some()
            })
        })
        .then_some(sel)
}

pub fn build_tree_cache_key(params: &TreeBuildParams<'_>, query: String) -> TreeCacheKey {
    TreeCacheKey {
        snapshot_gen: params.snapshot_gen,
        collapsed_gen: params.collapsed_gen,
        query,
        compact_system: params.compact_system_tree,
        hide_invisible: params.hide_invisible_nodes,
        quick_filter: params.quick_filter,
        selected_wrapper_id: compute_selected_wrapper_id(
            params.snapshot,
            params.snapshot_index,
            params.compact_system_tree,
            params.selected_node_id,
        ),
    }
}

pub struct TreeModelSnapshot {
    pub rows: Arc<Vec<TreeRowItem>>,
    pub row_node_ids: Arc<Vec<u64>>,
    pub window_root_ids: Arc<Vec<u64>>,
    pub match_count: usize,
}

pub fn ensure_tree_model(
    cache: &mut CachedTreeModel,
    params: &TreeBuildParams<'_>,
) -> TreeModelSnapshot {
    let query = params.filter_text.trim().to_ascii_lowercase();
    let next_key = build_tree_cache_key(params, query.clone());

    if cache.key.as_ref() == Some(&next_key) {
        return TreeModelSnapshot {
            rows: cache.rows.clone(),
            row_node_ids: cache.row_node_ids.clone(),
            window_root_ids: cache.window_root_ids.clone(),
            match_count: cache.match_count,
        };
    }

    let mut items: Vec<TreeRowItem> = Vec::new();
    let mut row_node_ids: Vec<u64> = Vec::new();
    let mut window_root_ids: Vec<u64> = Vec::new();
    let mut node_id_to_row_idx = HashMap::new();
    let mut match_count = 0usize;
    let mut widest_idx = None;
    let mut widest_score = 0usize;
    let filtering = !query.is_empty() || params.quick_filter != TreeQuickFilter::All;

    if let Some(snap) = params.snapshot {
        window_root_ids.reserve(snap.windows.len());
        for (w_idx, win) in snap.windows.iter().enumerate() {
            let root = effective_window_root(
                &win.root,
                params.compact_system_tree,
                params.selected_node_id,
            );
            window_root_ids.push(root.node_id);
            let mut rows = Vec::new();
            collect_window_rows_filtered(
                root,
                params.collapsed_nodes,
                &query,
                params.hide_invisible_nodes,
                params.quick_filter,
                &mut rows,
            );
            if filtering && rows.is_empty() {
                continue;
            }
            if filtering {
                match_count += rows.iter().filter(|r| r.is_direct_match).count();
            }
            items.push(TreeRowItem::window_header(w_idx as u32));
            for r in rows {
                let row_ix = items.len();
                let score = r.depth * 2
                    + r.node.simple_name.len()
                    + r.node.res_id_name.as_deref().map_or(0, |s| s.len() + 6)
                    + r.node.fragment_name.as_deref().map_or(0, |s| s.len() + 12)
                    + r.node.text_preview.as_deref().map_or(0, |s| s.len() + 4)
                    + 12;
                if score > widest_score {
                    widest_score = score;
                    widest_idx = Some(row_ix);
                }
                let dense_idx = row_node_ids.len() as u32;
                row_node_ids.push(r.node.node_id);
                node_id_to_row_idx.insert(r.node.node_id, row_ix);
                items.push(TreeRowItem::node(
                    dense_idx,
                    r.depth.min(u16::MAX as usize) as u16,
                    r.node.visible,
                    r.has_children,
                    r.collapsed,
                    r.is_direct_match,
                ));
            }
        }
    }

    let arc_items = Arc::new(items);
    let arc_ids = Arc::new(row_node_ids);
    let arc_roots = Arc::new(window_root_ids);
    *cache = CachedTreeModel {
        key: Some(next_key),
        rows: arc_items.clone(),
        row_node_ids: arc_ids.clone(),
        window_root_ids: arc_roots.clone(),
        match_count,
        widest_idx,
        node_id_to_row_idx,
    };
    TreeModelSnapshot {
        rows: arc_items,
        row_node_ids: arc_ids,
        window_root_ids: arc_roots,
        match_count,
    }
}

/// Returns direct search hit node IDs in display order (used by `Cmd+G` / `Shift+Cmd+G` cycling).
pub fn matching_node_ids(cache: &CachedTreeModel, params: &TreeBuildParams<'_>) -> Vec<u64> {
    let query = params.filter_text.trim().to_ascii_lowercase();
    if query.is_empty() && params.quick_filter == TreeQuickFilter::All {
        return Vec::new();
    }
    let key = build_tree_cache_key(params, query.clone());
    if cache.key.as_ref() == Some(&key) {
        return cache
            .rows
            .iter()
            .filter(|row| !row.is_window_header() && row.is_direct_match())
            .filter_map(|row| cache.row_node_ids.get(row.node_idx as usize).copied())
            .collect();
    }
    let mut ids = Vec::new();
    let Some(snap) = params.snapshot else {
        return ids;
    };
    for win in &snap.windows {
        let root = effective_window_root(
            &win.root,
            params.compact_system_tree,
            params.selected_node_id,
        );
        let mut rows = Vec::new();
        collect_window_rows_filtered(
            root,
            params.collapsed_nodes,
            &query,
            params.hide_invisible_nodes,
            params.quick_filter,
            &mut rows,
        );
        ids.extend(
            rows.into_iter()
                .filter(|r| r.is_direct_match)
                .map(|r| r.node.node_id),
        );
    }
    ids
}

/// Returns all currently visible tree node IDs in display order (keyboard navigation & canvas sync).
pub fn visible_node_ids(cache: &CachedTreeModel, params: &TreeBuildParams<'_>) -> Vec<u64> {
    let query = params.filter_text.trim().to_ascii_lowercase();
    let key = build_tree_cache_key(params, query.clone());
    if cache.key.as_ref() == Some(&key) {
        return cache
            .rows
            .iter()
            .filter(|row| !row.is_window_header())
            .filter_map(|row| cache.row_node_ids.get(row.node_idx as usize).copied())
            .collect();
    }
    let mut ids = Vec::new();
    let Some(snap) = params.snapshot else {
        return ids;
    };
    for win in &snap.windows {
        let root = effective_window_root(
            &win.root,
            params.compact_system_tree,
            params.selected_node_id,
        );
        let mut rows = Vec::new();
        collect_window_rows_filtered(
            root,
            params.collapsed_nodes,
            &query,
            params.hide_invisible_nodes,
            params.quick_filter,
            &mut rows,
        );
        ids.extend(rows.into_iter().map(|r| r.node.node_id));
    }
    ids
}

pub fn has_visible_children(node: &UiNode, hide_invisible: bool) -> bool {
    node.children.iter().any(|c| !hide_invisible || c.visible)
}

pub fn first_visible_child_id(node: &UiNode, hide_invisible: bool) -> Option<u64> {
    node.children
        .iter()
        .find(|c| !hide_invisible || c.visible)
        .map(|c| c.node_id)
}

pub fn visible_parent_id(
    snapshot: Option<&Snapshot>,
    snapshot_index: Option<&SnapshotIndex>,
    compact_system: bool,
    selected_node_id: Option<u64>,
    node_id: u64,
) -> Option<u64> {
    let snap = snapshot?;
    if let Some(idx) = snapshot_index {
        let pid = idx.parent_id(node_id)?;
        let win_idx = idx.window_idx(node_id)?;
        let win = snap.windows.get(win_idx)?;
        let eff_root = effective_window_root(&win.root, compact_system, selected_node_id);
        if eff_root.node_id == node_id {
            return None;
        }
        return Some(pid);
    }
    for win in &snap.windows {
        let eff_root = effective_window_root(&win.root, compact_system, selected_node_id);
        let mut chain = Vec::new();
        if eff_root.collect_ancestors(node_id, &mut chain) {
            return chain.first().copied();
        }
    }
    None
}

pub fn effective_window_root(
    root: &UiNode,
    compact_system: bool,
    selected_id: Option<u64>,
) -> &UiNode {
    if !compact_system {
        return root;
    }
    if let Some(content) = find_android_content(root) {
        if let Some(sel) = selected_id
            && content.find_node(sel).is_none()
            && root.find_node(sel).is_some()
        {
            return root;
        }
        return content;
    }
    root
}

pub fn find_android_content(node: &UiNode) -> Option<&UiNode> {
    if node.res_id_name.as_deref() == Some("android:content") {
        return Some(node);
    }
    for c in &node.children {
        if let Some(found) = find_android_content(c) {
            return Some(found);
        }
    }
    None
}

fn collect_window_rows_filtered<'a>(
    root: &'a UiNode,
    collapsed: &HashSet<u64>,
    query: &str,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    out: &mut Vec<FlatRow<'a>>,
) {
    if query.is_empty() && quick_filter == TreeQuickFilter::All {
        flatten_normal(root, 0, collapsed, hide_invisible, out);
    } else {
        let mut direct_matches = HashSet::new();
        let mut include_ids = HashSet::new();
        mark_search_subtree(
            root,
            query,
            hide_invisible,
            quick_filter,
            &mut direct_matches,
            &mut include_ids,
        );
        flatten_search(root, 0, &direct_matches, &include_ids, out);
    }
}

fn flatten_normal<'a>(
    node: &'a UiNode,
    depth: usize,
    collapsed: &HashSet<u64>,
    hide_invisible: bool,
    out: &mut Vec<FlatRow<'a>>,
) {
    if hide_invisible && !node.visible && depth > 0 {
        return;
    }
    let has_visible_children = if hide_invisible {
        node.children.iter().any(|c| c.visible)
    } else {
        !node.children.is_empty()
    };
    let is_collapsed = collapsed.contains(&node.node_id);
    out.push(FlatRow {
        node,
        depth,
        has_children: has_visible_children,
        collapsed: is_collapsed,
        is_direct_match: true,
    });
    if !is_collapsed {
        for c in &node.children {
            flatten_normal(c, depth + 1, collapsed, hide_invisible, out);
        }
    }
}

fn mark_search_subtree(
    node: &UiNode,
    query: &str,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    direct_matches: &mut HashSet<u64>,
    include_ids: &mut HashSet<u64>,
) -> bool {
    if hide_invisible && !node.visible {
        return false;
    }
    let kind_match = match quick_filter {
        TreeQuickFilter::All => true,
        TreeQuickFilter::Custom => node.kind == NodeKind::CustomView,
        TreeQuickFilter::Compose => node.kind == NodeKind::ComposeNode,
        TreeQuickFilter::ZeroSize => node.bounds.width() == 0 || node.bounds.height() == 0,
    };
    let text_match = query.is_empty() || node_matches(node, query);
    let self_match = kind_match && text_match;
    if self_match {
        direct_matches.insert(node.node_id);
    }
    let mut child_match = false;
    for c in &node.children {
        if mark_search_subtree(
            c,
            query,
            hide_invisible,
            quick_filter,
            direct_matches,
            include_ids,
        ) {
            child_match = true;
        }
    }
    if self_match || child_match {
        include_ids.insert(node.node_id);
        true
    } else {
        false
    }
}

fn flatten_search<'a>(
    node: &'a UiNode,
    depth: usize,
    direct_matches: &HashSet<u64>,
    include_ids: &HashSet<u64>,
    out: &mut Vec<FlatRow<'a>>,
) {
    if !include_ids.contains(&node.node_id) {
        return;
    }
    let has_matching_children = node
        .children
        .iter()
        .any(|c| include_ids.contains(&c.node_id));
    out.push(FlatRow {
        node,
        depth,
        has_children: has_matching_children,
        collapsed: false,
        is_direct_match: direct_matches.contains(&node.node_id),
    });
    for c in &node.children {
        flatten_search(c, depth + 1, direct_matches, include_ids, out);
    }
}

fn node_matches(node: &UiNode, q: &str) -> bool {
    q.split_whitespace()
        .all(|tok| node_matches_token(node, tok))
}

fn node_matches_token(node: &UiNode, q: &str) -> bool {
    use inspector_protocol::contains_ignore_ascii_case as ci;
    ci(&node.simple_name, q)
        || ci(&node.class_name, q)
        || node.res_id_name.as_deref().is_some_and(|s| ci(s, q))
        || node.source_layout_res.as_deref().is_some_and(|s| ci(s, q))
        || node.fragment_name.as_deref().is_some_and(|s| ci(s, q))
        || node.text_preview.as_deref().is_some_and(|s| ci(s, q))
        || node.content_desc.as_deref().is_some_and(|s| ci(s, q))
        || node.compose_source.as_deref().is_some_and(|s| ci(s, q))
        || node
            .properties
            .iter()
            .any(|p| p.key == "content_desc" && ci(&p.value.display_text(), q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{Rect, WindowKind, WindowNode};

    fn mk(id: u64, simple: &str, res_id: Option<&str>, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: format!("android.widget.{simple}"),
            simple_name: simple.into(),
            res_id_name: res_id.map(str::to_string),
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect::default(),
            visible: true,
            properties: Vec::new(),
            children,
        }
    }

    #[test]
    fn tree_row_item_is_compact_8_bytes_with_zero_string_clones() {
        assert_eq!(std::mem::size_of::<TreeRowItem>(), 8);
        let hdr = TreeRowItem::window_header(2);
        assert!(hdr.is_window_header());
        assert_eq!(hdr.node_idx, 2);

        let row = TreeRowItem::node(42, 7, true, true, false, true);
        assert!(!row.is_window_header());
        assert_eq!(row.node_idx, 42);
        assert_eq!(row.depth, 7);
        assert!(row.is_visible());
        assert!(row.has_children());
        assert!(!row.is_collapsed());
        assert!(row.is_direct_match());
    }

    #[test]
    fn ensure_tree_model_indexes_rows_accurately_across_filters_and_compact_mode() {
        let target = mk(4, "TextView", Some("tv_price"), vec![]);
        let unrelated = mk(5, "ImageView", Some("iv_bg"), vec![]);
        let card = mk(3, "LinearLayout", Some("card"), vec![target, unrelated]);
        let content = mk(2, "ContentFrameLayout", Some("android:content"), vec![card]);
        let decor = mk(1, "DecorView", None, vec![content]);

        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 100,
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
                bounds: Rect::default(),
                root: decor,
            }],
        };
        let idx = SnapshotIndex::build(&snap);
        let collapsed = HashSet::new();
        let mut cache = CachedTreeModel::default();

        let params = TreeBuildParams {
            snapshot: Some(&snap),
            snapshot_index: Some(&idx),
            snapshot_gen: 1,
            collapsed_gen: 0,
            collapsed_nodes: &collapsed,
            selected_node_id: Some(4),
            filter_text: "tv_price",
            compact_system_tree: true,
            hide_invisible_nodes: false,
            quick_filter: TreeQuickFilter::All,
        };
        let model = ensure_tree_model(&mut cache, &params);
        let (rows, row_ids, win_roots, match_count) = (
            model.rows,
            model.row_node_ids,
            model.window_root_ids,
            model.match_count,
        );
        assert_eq!(match_count, 1);
        assert_eq!(win_roots.as_ref(), &[2]);
        // Window header + [2 (ancestor), 3 (ancestor), 4 (direct match)]
        assert_eq!(rows.len(), 4);
        assert!(rows[0].is_window_header());
        assert_eq!(rows[0].node_idx, 0);

        let resolved: Vec<(u64, u16, bool)> = rows[1..]
            .iter()
            .map(|r| (row_ids[r.node_idx as usize], r.depth, r.is_direct_match()))
            .collect();
        assert_eq!(resolved, vec![(2, 0, false), (3, 1, false), (4, 2, true)]);
        assert_eq!(matching_node_ids(&cache, &params), vec![4]);
        assert_eq!(visible_node_ids(&cache, &params), vec![2, 3, 4]);
    }

    #[test]
    fn search_debounce_coalesces_rapid_keystrokes_commits_empty_immediately_and_flushes() {
        let mut db = SearchDebounceState::default();

        // Typing "t", "tv", "tv_price" within 50ms coalesces to latest generation only
        let g1 = match db.on_input_change("t".into()) {
            DebounceDecision::Schedule(g) => g,
            other => panic!("expected Schedule, got {other:?}"),
        };
        let g2 = match db.on_input_change("tv".into()) {
            DebounceDecision::Schedule(g) => g,
            other => panic!("expected Schedule, got {other:?}"),
        };
        let g3 = match db.on_input_change("tv_price".into()) {
            DebounceDecision::Schedule(g) => g,
            other => panic!("expected Schedule, got {other:?}"),
        };
        assert!(db.has_pending());
        // Stale timers g1 and g2 MUST NOT fire
        assert_eq!(db.fire_if_current(g1), None);
        assert_eq!(db.fire_if_current(g2), None);
        // Latest timer g3 fires exact query
        assert_eq!(db.fire_if_current(g3).as_deref(), Some("tv_price"));
        assert!(!db.has_pending());
        // Firing again is a no-op
        assert_eq!(db.fire_if_current(g3), None);

        // Synchronous flush (e.g. Enter / Cmd+G before 50ms) commits immediately & invalidates timer
        let g4 = match db.on_input_change("btn_buy".into()) {
            DebounceDecision::Schedule(g) => g,
            other => panic!("expected Schedule, got {other:?}"),
        };
        assert_eq!(db.flush().as_deref(), Some("btn_buy"));
        assert_eq!(db.fire_if_current(g4), None);

        // Empty/whitespace query commits immediately without waiting 50ms
        assert_eq!(
            db.on_input_change("   ".into()),
            DebounceDecision::CommitNow(String::new())
        );
        assert!(!db.has_pending());
    }

    #[test]
    fn quick_filters_collapse_and_hide_invisible_nodes_accurately() {
        let mut custom = mk(10, "PriceBadgeView", Some("badge"), vec![]);
        custom.kind = NodeKind::CustomView;
        custom.bounds = Rect {
            left: 0,
            top: 0,
            right: 80,
            bottom: 40,
        };

        let mut compose = mk(11, "BuyButton", Some("cta_buy"), vec![]);
        compose.kind = NodeKind::ComposeNode;
        compose.bounds = Rect {
            left: 0,
            top: 50,
            right: 200,
            bottom: 110,
        };

        let mut zero_w = mk(12, "Divider", Some("line"), vec![]);
        zero_w.bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 20,
        };

        let mut hidden_custom = mk(13, "HiddenCustom", Some("secret"), vec![]);
        hidden_custom.kind = NodeKind::CustomView;
        hidden_custom.visible = false;
        hidden_custom.bounds = Rect {
            left: 0,
            top: 0,
            right: 50,
            bottom: 50,
        };

        let mut group = mk(
            2,
            "LinearLayout",
            Some("container"),
            vec![custom, compose, zero_w, hidden_custom],
        );
        group.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        let mut root = mk(1, "FrameLayout", None, vec![group]);
        root.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };

        let mut rows = Vec::new();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            true,
            TreeQuickFilter::Custom,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id, r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (10, true)]
        );

        rows.clear();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::Compose,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id, r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (11, true)]
        );

        rows.clear();
        collect_window_rows_filtered(
            &root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::ZeroSize,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id, r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (12, true)]
        );

        rows.clear();
        let collapsed = HashSet::from([2u64]);
        collect_window_rows_filtered(&root, &collapsed, "", true, TreeQuickFilter::All, &mut rows);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].collapsed && rows[1].has_children);

        let mut icon = mk(9, "ImageView", None, vec![]);
        icon.content_desc = Some("Back Button".into());
        assert!(node_matches(&icon, "back button"));
    }
}
