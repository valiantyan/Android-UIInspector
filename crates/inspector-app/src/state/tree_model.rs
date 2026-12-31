use super::TreeQuickFilter;
use inspector_protocol::{NodeKind, NodeRef, Snapshot};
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
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SearchDebounceState {
    pending: Option<String>,
    generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebounceDecision {
    CommitNow(String),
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

    pub fn fire_if_current(&mut self, gen_id: u64) -> Option<String> {
        if self.generation == gen_id {
            self.pending.take()
        } else {
            None
        }
    }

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
    pub row_node_ids: Arc<Vec<u64>>,
    pub window_root_ids: Arc<Vec<u64>>,
    pub match_count: usize,
    pub widest_idx: Option<usize>,
    pub node_id_to_row_idx: HashMap<u64, usize>,
}

/// Read-only projection of tree inputs decoupled from any GPUI view type.
pub struct TreeBuildParams<'a> {
    pub snapshot: Option<&'a Snapshot>,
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
    node: NodeRef<'a>,
    depth: usize,
    has_children: bool,
    collapsed: bool,
    is_direct_match: bool,
}

pub fn compute_selected_wrapper_id(
    snapshot: Option<&Snapshot>,
    compact_system: bool,
    selected_node_id: Option<u64>,
) -> Option<u64> {
    if !compact_system {
        return None;
    }
    let sel = selected_node_id?;
    let snap = snapshot?;
    let win_idx = snap.window_idx(sel)?;
    let content_id = snap.android_content_id(win_idx)?;
    if !snap.is_descendant_of(content_id, sel) {
        return Some(sel);
    }
    None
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
            let Some(win_root) = snap.window_root(win) else {
                window_root_ids.push(0);
                continue;
            };
            let root = effective_window_root(
                snap,
                w_idx,
                win_root,
                params.compact_system_tree,
                params.selected_node_id,
            );
            window_root_ids.push(root.node_id());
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
                    + r.node.simple_name().len()
                    + r.node.res_id_name().map_or(0, |s| s.len() + 6)
                    + r.node.fragment_name().map_or(0, |s| s.len() + 12)
                    + r.node.text_preview().map_or(0, |s| s.len() + 4)
                    + 12;
                if score > widest_score {
                    widest_score = score;
                    widest_idx = Some(row_ix);
                }
                let dense_idx = row_node_ids.len() as u32;
                let nid = r.node.node_id();
                row_node_ids.push(nid);
                node_id_to_row_idx.insert(nid, row_ix);
                items.push(TreeRowItem::node(
                    dense_idx,
                    r.depth.min(u16::MAX as usize) as u16,
                    r.node.visible(),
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
    for (w_idx, win) in snap.windows.iter().enumerate() {
        let Some(win_root) = snap.window_root(win) else {
            continue;
        };
        let root = effective_window_root(
            snap,
            w_idx,
            win_root,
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
                .map(|r| r.node.node_id()),
        );
    }
    ids
}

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
    for (w_idx, win) in snap.windows.iter().enumerate() {
        let Some(win_root) = snap.window_root(win) else {
            continue;
        };
        let root = effective_window_root(
            snap,
            w_idx,
            win_root,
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
        ids.extend(rows.into_iter().map(|r| r.node.node_id()));
    }
    ids
}

pub fn has_visible_children(node: NodeRef<'_>, hide_invisible: bool) -> bool {
    node.children().any(|c| !hide_invisible || c.visible())
}

pub fn first_visible_child_id(node: NodeRef<'_>, hide_invisible: bool) -> Option<u64> {
    node.children()
        .find(|c| !hide_invisible || c.visible())
        .map(NodeRef::node_id)
}

pub fn visible_parent_id(
    snapshot: Option<&Snapshot>,
    compact_system: bool,
    selected_node_id: Option<u64>,
    node_id: u64,
) -> Option<u64> {
    let snap = snapshot?;
    let pid = snap.parent_id(node_id)?;
    let win_idx = snap.window_idx(node_id)?;
    let win = snap.windows.get(win_idx)?;
    let win_root = snap.window_root(win)?;
    let eff_root = effective_window_root(snap, win_idx, win_root, compact_system, selected_node_id);
    if eff_root.node_id() == node_id {
        return None;
    }
    Some(pid)
}

pub fn effective_window_root<'a>(
    snap: &'a Snapshot,
    window_idx: usize,
    root: NodeRef<'a>,
    compact_system: bool,
    selected_id: Option<u64>,
) -> NodeRef<'a> {
    if !compact_system {
        return root;
    }
    if let Some(content) = snap.android_content_node(window_idx) {
        if let Some(sel) = selected_id
            && !snap.is_descendant_of(content.node_id(), sel)
            && snap.is_descendant_of(root.node_id(), sel)
        {
            return root;
        }
        return content;
    }
    root
}

fn collect_window_rows_filtered<'a>(
    root: NodeRef<'a>,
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
    node: NodeRef<'a>,
    depth: usize,
    collapsed: &HashSet<u64>,
    hide_invisible: bool,
    out: &mut Vec<FlatRow<'a>>,
) {
    if hide_invisible && !node.visible() && depth > 0 {
        return;
    }
    let has_vis_children = if hide_invisible {
        node.children().any(|c| c.visible())
    } else {
        node.has_children()
    };
    let nid = node.node_id();
    let is_collapsed = collapsed.contains(&nid);
    out.push(FlatRow {
        node,
        depth,
        has_children: has_vis_children,
        collapsed: is_collapsed,
        is_direct_match: true,
    });
    if !is_collapsed {
        for c in node.children() {
            flatten_normal(c, depth + 1, collapsed, hide_invisible, out);
        }
    }
}

fn mark_search_subtree(
    node: NodeRef<'_>,
    query: &str,
    hide_invisible: bool,
    quick_filter: TreeQuickFilter,
    direct_matches: &mut HashSet<u64>,
    include_ids: &mut HashSet<u64>,
) -> bool {
    if hide_invisible && !node.visible() {
        return false;
    }
    let kind_match = match quick_filter {
        TreeQuickFilter::All => true,
        TreeQuickFilter::Custom => node.kind() == NodeKind::CustomView,
        TreeQuickFilter::Compose => node.kind() == NodeKind::ComposeNode,
        TreeQuickFilter::ZeroSize => {
            let b = node.bounds();
            b.width() == 0 || b.height() == 0
        }
    };
    let text_match = query.is_empty() || node_matches(node, query);
    let self_match = kind_match && text_match;
    let nid = node.node_id();
    if self_match {
        direct_matches.insert(nid);
    }
    let mut child_match = false;
    for c in node.children() {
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
        include_ids.insert(nid);
        true
    } else {
        false
    }
}

fn flatten_search<'a>(
    node: NodeRef<'a>,
    depth: usize,
    direct_matches: &HashSet<u64>,
    include_ids: &HashSet<u64>,
    out: &mut Vec<FlatRow<'a>>,
) {
    let nid = node.node_id();
    if !include_ids.contains(&nid) {
        return;
    }
    let has_matching_children = node.children().any(|c| include_ids.contains(&c.node_id()));
    out.push(FlatRow {
        node,
        depth,
        has_children: has_matching_children,
        collapsed: false,
        is_direct_match: direct_matches.contains(&nid),
    });
    for c in node.children() {
        flatten_search(c, depth + 1, direct_matches, include_ids, out);
    }
}

fn node_matches(node: NodeRef<'_>, q: &str) -> bool {
    q.split_whitespace()
        .all(|tok| node_matches_token(node, tok))
}

fn node_matches_token(node: NodeRef<'_>, q: &str) -> bool {
    use inspector_protocol::contains_ignore_ascii_case as ci;
    ci(node.simple_name(), q)
        || ci(node.class_name(), q)
        || node.res_id_name().is_some_and(|s| ci(s, q))
        || node.source_layout_res().is_some_and(|s| ci(s, q))
        || node.fragment_name().is_some_and(|s| ci(s, q))
        || node.text_preview().is_some_and(|s| ci(s, q))
        || node.content_desc().is_some_and(|s| ci(s, q))
        || node.compose_source().is_some_and(|s| ci(s, q))
        || node
            .properties()
            .iter()
            .any(|p| p.key == "content_desc" && ci(&p.value.display_text(), q))
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NO_IDX, NodeBuildInput, Rect, SnapshotBuilder, WindowKind};

    fn mk_input<'a>(
        id: u64,
        class_name: &'a str,
        simple: &'a str,
        res_id: Option<&'a str>,
    ) -> NodeBuildInput<'a> {
        NodeBuildInput {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name,
            simple_name: simple,
            res_id_name: res_id,
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect::default(),
            visible: true,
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
        let mut b = SnapshotBuilder::new("com.demo", 100, 1080, 2400, 3.0);
        let w = b.begin_window(
            1,
            WindowKind::Activity,
            "com.demo.MainActivity",
            Rect::default(),
        );
        let decor = b.push_node(
            w,
            NO_IDX,
            0,
            mk_input(1, "android.widget.DecorView", "DecorView", None),
            Vec::new(),
        );
        let content = b.push_node(
            w,
            decor,
            1,
            mk_input(
                2,
                "android.widget.ContentFrameLayout",
                "ContentFrameLayout",
                Some("android:content"),
            ),
            Vec::new(),
        );
        let card = b.push_node(
            w,
            content,
            2,
            mk_input(
                3,
                "android.widget.LinearLayout",
                "LinearLayout",
                Some("card"),
            ),
            Vec::new(),
        );
        let target = b.push_node(
            w,
            card,
            3,
            mk_input(4, "android.widget.TextView", "TextView", Some("tv_price")),
            Vec::new(),
        );
        b.finish_node(target);
        let unrelated = b.push_node(
            w,
            card,
            3,
            mk_input(5, "android.widget.ImageView", "ImageView", Some("iv_bg")),
            Vec::new(),
        );
        b.finish_node(unrelated);
        b.finish_node(card);
        b.finish_node(content);
        b.finish_node(decor);
        b.end_window(w);
        let snap = b.build();

        let collapsed = HashSet::new();
        let mut cache = CachedTreeModel::default();

        let params = TreeBuildParams {
            snapshot: Some(&snap),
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
        assert_eq!(db.fire_if_current(g1), None);
        assert_eq!(db.fire_if_current(g2), None);
        assert_eq!(db.fire_if_current(g3).as_deref(), Some("tv_price"));
        assert!(!db.has_pending());
        assert_eq!(db.fire_if_current(g3), None);

        let g4 = match db.on_input_change("btn_buy".into()) {
            DebounceDecision::Schedule(g) => g,
            other => panic!("expected Schedule, got {other:?}"),
        };
        assert_eq!(db.flush().as_deref(), Some("btn_buy"));
        assert_eq!(db.fire_if_current(g4), None);

        assert_eq!(
            db.on_input_change("   ".into()),
            DebounceDecision::CommitNow(String::new())
        );
        assert!(!db.has_pending());
    }

    #[test]
    fn quick_filters_collapse_and_hide_invisible_nodes_accurately() {
        let mut b = SnapshotBuilder::new("com.demo", 1, 1080, 2400, 3.0);
        let w = b.begin_window(1, WindowKind::Activity, "Main", Rect::default());
        let mut r_in = mk_input(1, "android.widget.FrameLayout", "FrameLayout", None);
        r_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        let root_i = b.push_node(w, NO_IDX, 0, r_in, Vec::new());

        let mut g_in = mk_input(
            2,
            "android.widget.LinearLayout",
            "LinearLayout",
            Some("container"),
        );
        g_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 1080,
            bottom: 2400,
        };
        let group_i = b.push_node(w, root_i, 1, g_in, Vec::new());

        let mut custom_in = mk_input(
            10,
            "com.demo.PriceBadgeView",
            "PriceBadgeView",
            Some("badge"),
        );
        custom_in.kind = NodeKind::CustomView;
        custom_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 80,
            bottom: 40,
        };
        let c1 = b.push_node(w, group_i, 2, custom_in, Vec::new());
        b.finish_node(c1);

        let mut compose_in = mk_input(
            11,
            "androidx.compose.LayoutNode",
            "BuyButton",
            Some("cta_buy"),
        );
        compose_in.kind = NodeKind::ComposeNode;
        compose_in.bounds = Rect {
            left: 0,
            top: 50,
            right: 200,
            bottom: 110,
        };
        let c2 = b.push_node(w, group_i, 2, compose_in, Vec::new());
        b.finish_node(c2);

        let mut zero_in = mk_input(12, "android.view.View", "Divider", Some("line"));
        zero_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 20,
        };
        let c3 = b.push_node(w, group_i, 2, zero_in, Vec::new());
        b.finish_node(c3);

        let mut hidden_in = mk_input(13, "com.demo.HiddenCustom", "HiddenCustom", Some("secret"));
        hidden_in.kind = NodeKind::CustomView;
        hidden_in.visible = false;
        hidden_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 50,
            bottom: 50,
        };
        let c4 = b.push_node(w, group_i, 2, hidden_in, Vec::new());
        b.finish_node(c4);

        let mut icon_in = mk_input(9, "android.widget.ImageView", "ImageView", None);
        icon_in.content_desc = Some("Back Button");
        icon_in.bounds = Rect {
            left: 0,
            top: 0,
            right: 48,
            bottom: 48,
        };
        let c5 = b.push_node(w, group_i, 2, icon_in, Vec::new());
        b.finish_node(c5);

        b.finish_node(group_i);
        b.finish_node(root_i);
        b.end_window(w);
        let snap = b.build();
        let root = snap.window_root(&snap.windows[0]).unwrap();

        let mut rows = Vec::new();
        collect_window_rows_filtered(
            root,
            &HashSet::new(),
            "",
            true,
            TreeQuickFilter::Custom,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id(), r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (10, true)]
        );

        rows.clear();
        collect_window_rows_filtered(
            root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::Compose,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id(), r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (11, true)]
        );

        rows.clear();
        collect_window_rows_filtered(
            root,
            &HashSet::new(),
            "",
            false,
            TreeQuickFilter::ZeroSize,
            &mut rows,
        );
        assert_eq!(
            rows.iter()
                .map(|r| (r.node.node_id(), r.is_direct_match))
                .collect::<Vec<_>>(),
            vec![(1, false), (2, false), (12, true)]
        );

        rows.clear();
        let collapsed = HashSet::from([2u64]);
        collect_window_rows_filtered(root, &collapsed, "", true, TreeQuickFilter::All, &mut rows);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].collapsed && rows[1].has_children);

        let icon = snap.get_node(9).unwrap();
        assert!(node_matches(icon, "back button"));
    }
}
