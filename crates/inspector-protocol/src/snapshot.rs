use crate::{PropertyItem, PropertyValue};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const NO_IDX: u32 = u32::MAX;
pub const NO_STR: u32 = u32::MAX;

pub const NODE_FLAG_VISIBLE: u8 = 1 << 0;
pub const NODE_FLAG_TRANSPARENT_BG: u8 = 1 << 1;

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn width(&self) -> i32 {
        let d = self.right - self.left;
        if d > 0 { d } else { 0 }
    }

    pub const fn height(&self) -> i32 {
        let d = self.bottom - self.top;
        if d > 0 { d } else { 0 }
    }

    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowKind {
    Activity = 0,
    Dialog = 1,
    PopupWindow = 2,
    Toast = 3,
    Other = 4,
}

impl WindowKind {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Activity),
            1 => Some(Self::Dialog),
            2 => Some(Self::PopupWindow),
            3 => Some(Self::Toast),
            4 => Some(Self::Other),
            _ => None,
        }
    }
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    XmlView = 0,
    CustomView = 1,
    ComposeNode = 2,
}

impl NodeKind {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::XmlView),
            1 => Some(Self::CustomView),
            2 => Some(Self::ComposeNode),
            _ => None,
        }
    }
}

/// Compact 72-byte `Copy` preorder Arena node (zero heap pointers, zero recursive `Drop`).
///
/// Preorder invariant:
/// - Node `i`'s entire subtree occupies contiguous indices `i..nodes[i].subtree_end`.
/// - `is_descendant_of(anc_idx, node_idx)` is O(1): `node_idx >= anc_idx && node_idx < nodes[anc_idx].subtree_end`.
/// - Direct children start at `i + 1` and advance via `child = nodes[child].subtree_end`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiNodeFlat {
    pub node_id: u64,
    pub bounds: Rect,
    pub parent_idx: u32,
    pub subtree_end: u32,
    pub class_name: u32,
    pub simple_name: u32,
    pub res_id_name: u32,
    pub source_layout_res: u32,
    pub fragment_name: u32,
    pub compose_source: u32,
    pub text_preview: u32,
    pub content_desc: u32,
    pub window_idx: u16,
    pub depth: u16,
    pub kind: NodeKind,
    pub flags: u8,
    pub child_count: u16,
}

const _: () = assert!(std::mem::size_of::<UiNodeFlat>() == 72);

impl UiNodeFlat {
    pub const fn is_visible(&self) -> bool {
        (self.flags & NODE_FLAG_VISIBLE) != 0
    }

    pub const fn is_transparent_bg(&self) -> bool {
        (self.flags & NODE_FLAG_TRANSPARENT_BG) != 0
    }

    pub const fn has_children(&self) -> bool {
        self.child_count > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowMeta {
    pub window_id: u64,
    pub kind: WindowKind,
    pub title: u32,
    pub bounds: Rect,
    pub root_idx: u32,
    pub node_count: u32,
    pub android_content_idx: u32,
}

/// Owned lightweight node metadata for cross-thread source resolution without cloning subtrees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSourceInfo {
    pub node_id: u64,
    pub kind: NodeKind,
    pub class_name: String,
    pub simple_name: String,
    pub res_id_name: Option<String>,
    pub source_layout_res: Option<String>,
    pub fragment_name: Option<String>,
    pub compose_source: Option<String>,
}

/// Zero-copy borrowed projection used by `inspector-source` (constructible from `NodeRef` or `&NodeSourceInfo`).
#[derive(Debug, Clone, Copy)]
pub struct NodeSourceRef<'a> {
    pub node_id: u64,
    pub kind: NodeKind,
    pub class_name: &'a str,
    pub simple_name: &'a str,
    pub res_id_name: Option<&'a str>,
    pub source_layout_res: Option<&'a str>,
    pub fragment_name: Option<&'a str>,
    pub compose_source: Option<&'a str>,
}

impl<'a> From<&'a NodeSourceInfo> for NodeSourceRef<'a> {
    fn from(info: &'a NodeSourceInfo) -> Self {
        Self {
            node_id: info.node_id,
            kind: info.kind,
            class_name: &info.class_name,
            simple_name: &info.simple_name,
            res_id_name: info.res_id_name.as_deref(),
            source_layout_res: info.source_layout_res.as_deref(),
            fragment_name: info.fragment_name.as_deref(),
            compose_source: info.compose_source.as_deref(),
        }
    }
}

/// Alias highlighting the contiguous flat Arena representation of `Snapshot`.
pub type FlatSnapshot = Snapshot;

/// Flat contiguous UI hierarchy Arena backed by `Vec<UiNodeFlat>`, a single UTF-8 String Slab,
/// and a decode-populated `id_to_idx` lookup map (eliminating `SnapshotIndex::build` and
/// recursive per-node heap allocations / drops).
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub package_name_str: u32,
    pub pid: u32,
    pub screen_width: i32,
    pub screen_height: i32,
    pub density: f32,
    pub read_only_mode: bool,
    pub truncated: bool,
    pub snapshot_gen: u64,
    pub dirty_node_ids: Vec<u64>,
    pub windows: Vec<WindowMeta>,
    pub nodes: Vec<UiNodeFlat>,
    pub string_slab: Vec<u8>,
    pub string_offsets: Vec<u32>,
    pub id_to_idx: HashMap<u64, u32>,
    pub node_properties: HashMap<u64, Vec<PropertyItem>>,
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        if self.package_name() != other.package_name()
            || self.pid != other.pid
            || self.screen_width != other.screen_width
            || self.screen_height != other.screen_height
            || self.density.to_bits() != other.density.to_bits()
            || self.read_only_mode != other.read_only_mode
            || self.truncated != other.truncated
            || self.dirty_node_ids != other.dirty_node_ids
            || self.windows.len() != other.windows.len()
            || self.nodes.len() != other.nodes.len()
            || self.node_properties != other.node_properties
        {
            return false;
        }
        for (wa, wb) in self.windows.iter().zip(other.windows.iter()) {
            if wa.window_id != wb.window_id
                || wa.kind != wb.kind
                || self.str_at(wa.title) != other.str_at(wb.title)
                || wa.bounds != wb.bounds
                || wa.root_idx != wb.root_idx
                || wa.node_count != wb.node_count
                || wa.android_content_idx != wb.android_content_idx
            {
                return false;
            }
        }
        for (na, nb) in self.nodes.iter().zip(other.nodes.iter()) {
            if na.node_id != nb.node_id
                || na.bounds != nb.bounds
                || na.parent_idx != nb.parent_idx
                || na.subtree_end != nb.subtree_end
                || na.window_idx != nb.window_idx
                || na.depth != nb.depth
                || na.kind != nb.kind
                || na.flags != nb.flags
                || na.child_count != nb.child_count
                || self.str_at(na.class_name) != other.str_at(nb.class_name)
                || self.str_at(na.simple_name) != other.str_at(nb.simple_name)
                || self.opt_str_at(na.res_id_name) != other.opt_str_at(nb.res_id_name)
                || self.opt_str_at(na.source_layout_res) != other.opt_str_at(nb.source_layout_res)
                || self.opt_str_at(na.fragment_name) != other.opt_str_at(nb.fragment_name)
                || self.opt_str_at(na.compose_source) != other.opt_str_at(nb.compose_source)
                || self.opt_str_at(na.text_preview) != other.opt_str_at(nb.text_preview)
                || self.opt_str_at(na.content_desc) != other.opt_str_at(nb.content_desc)
            {
                return false;
            }
        }
        true
    }
}

/// Zero-copy borrowed handle to a node inside a [`Snapshot`] Arena.
#[derive(Debug, Clone, Copy)]
pub struct NodeRef<'a> {
    pub snap: &'a Snapshot,
    pub idx: u32,
}

impl<'a> NodeRef<'a> {
    #[inline]
    pub fn flat(self) -> &'a UiNodeFlat {
        &self.snap.nodes[self.idx as usize]
    }

    #[inline]
    pub fn idx(self) -> u32 {
        self.idx
    }

    #[inline]
    pub fn node_id(self) -> u64 {
        self.flat().node_id
    }

    #[inline]
    pub fn kind(self) -> NodeKind {
        self.flat().kind
    }

    #[inline]
    pub fn bounds(self) -> Rect {
        self.flat().bounds
    }

    #[inline]
    pub fn visible(self) -> bool {
        self.flat().is_visible()
    }

    #[inline]
    pub fn transparent_bg(self) -> bool {
        self.flat().is_transparent_bg()
    }

    #[inline]
    pub fn parent_idx(self) -> u32 {
        self.flat().parent_idx
    }

    #[inline]
    pub fn subtree_end(self) -> u32 {
        self.flat().subtree_end
    }

    #[inline]
    pub fn window_idx(self) -> usize {
        self.flat().window_idx as usize
    }

    #[inline]
    pub fn depth(self) -> usize {
        self.flat().depth as usize
    }

    #[inline]
    pub fn child_count(self) -> usize {
        self.flat().child_count as usize
    }

    #[inline]
    pub fn has_children(self) -> bool {
        self.flat().has_children()
    }

    #[inline]
    pub fn class_name(self) -> &'a str {
        self.snap.str_at(self.flat().class_name)
    }

    #[inline]
    pub fn simple_name(self) -> &'a str {
        self.snap.str_at(self.flat().simple_name)
    }

    #[inline]
    pub fn res_id_name(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().res_id_name)
    }

    #[inline]
    pub fn source_layout_res(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().source_layout_res)
    }

    #[inline]
    pub fn fragment_name(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().fragment_name)
    }

    #[inline]
    pub fn compose_source(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().compose_source)
    }

    #[inline]
    pub fn text_preview(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().text_preview)
    }

    #[inline]
    pub fn content_desc(self) -> Option<&'a str> {
        self.snap.opt_str_at(self.flat().content_desc)
    }

    #[inline]
    pub fn properties(self) -> &'a [PropertyItem] {
        self.snap.node_properties(self.node_id())
    }

    #[inline]
    pub fn parent(self) -> Option<NodeRef<'a>> {
        let p = self.flat().parent_idx;
        if p == NO_IDX {
            None
        } else {
            Some(self.snap.node_at(p))
        }
    }

    #[inline]
    pub fn children(self) -> ChildIter<'a> {
        let end = self.flat().subtree_end;
        let cur = if self.idx + 1 < end {
            self.idx + 1
        } else {
            end
        };
        ChildIter {
            snap: self.snap,
            cur,
            end,
        }
    }

    /// O(1) subtree containment test using preorder `subtree_end`.
    #[inline]
    pub fn contains_idx(self, descendant_idx: u32) -> bool {
        descendant_idx >= self.idx && descendant_idx < self.flat().subtree_end
    }

    pub fn to_source_info(self) -> NodeSourceInfo {
        NodeSourceInfo {
            node_id: self.node_id(),
            kind: self.kind(),
            class_name: self.class_name().to_string(),
            simple_name: self.simple_name().to_string(),
            res_id_name: self.res_id_name().map(str::to_string),
            source_layout_res: self.source_layout_res().map(str::to_string),
            fragment_name: self.fragment_name().map(str::to_string),
            compose_source: self.compose_source().map(str::to_string),
        }
    }
}

impl<'a> From<NodeRef<'a>> for NodeSourceRef<'a> {
    fn from(n: NodeRef<'a>) -> Self {
        Self {
            node_id: n.node_id(),
            kind: n.kind(),
            class_name: n.class_name(),
            simple_name: n.simple_name(),
            res_id_name: n.res_id_name(),
            source_layout_res: n.source_layout_res(),
            fragment_name: n.fragment_name(),
            compose_source: n.compose_source(),
        }
    }
}

pub struct ChildIter<'a> {
    snap: &'a Snapshot,
    cur: u32,
    end: u32,
}

impl<'a> Iterator for ChildIter<'a> {
    type Item = NodeRef<'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.cur >= self.end {
            return None;
        }
        let idx = self.cur;
        self.cur = self.snap.nodes[idx as usize].subtree_end;
        Some(NodeRef {
            snap: self.snap,
            idx,
        })
    }
}

impl Snapshot {
    #[inline]
    pub fn string_count(&self) -> usize {
        self.string_offsets.len().saturating_sub(1)
    }

    #[inline]
    pub fn str_at(&self, id: u32) -> &str {
        if id == NO_STR {
            return "";
        }
        let idx = id as usize;
        if idx + 1 >= self.string_offsets.len() {
            return "";
        }
        let start = self.string_offsets[idx] as usize;
        let end = self.string_offsets[idx + 1] as usize;
        if end > self.string_slab.len() || start > end {
            return "";
        }
        // Invariant: `string_slab` is validated UTF-8 at decode/build time and offsets lie on char boundaries.
        std::str::from_utf8(&self.string_slab[start..end]).unwrap_or("")
    }

    #[inline]
    pub fn opt_str_at(&self, id: u32) -> Option<&str> {
        if id == NO_STR {
            None
        } else {
            Some(self.str_at(id))
        }
    }

    #[inline]
    pub fn package_name(&self) -> &str {
        self.str_at(self.package_name_str)
    }

    #[inline]
    pub fn window_title(&self, win: &WindowMeta) -> &str {
        self.str_at(win.title)
    }

    #[inline]
    pub fn node_at(&self, idx: u32) -> NodeRef<'_> {
        NodeRef { snap: self, idx }
    }

    #[inline]
    pub fn window_root(&self, win: &WindowMeta) -> Option<NodeRef<'_>> {
        if (win.root_idx as usize) < self.nodes.len() {
            Some(self.node_at(win.root_idx))
        } else {
            None
        }
    }

    #[inline]
    pub fn window_root_id(&self, win: &WindowMeta) -> Option<u64> {
        self.window_root(win).map(NodeRef::node_id)
    }

    #[inline]
    pub fn node_idx(&self, id: u64) -> Option<u32> {
        self.id_to_idx.get(&id).copied()
    }

    #[inline]
    pub fn get_node(&self, id: u64) -> Option<NodeRef<'_>> {
        let idx = self.node_idx(id)?;
        Some(self.node_at(idx))
    }

    #[inline]
    pub fn find_node(&self, id: u64) -> Option<NodeRef<'_>> {
        self.get_node(id)
    }

    #[inline]
    pub fn parent_id(&self, id: u64) -> Option<u64> {
        let idx = self.node_idx(id)?;
        let parent_idx = self.nodes[idx as usize].parent_idx;
        if parent_idx == NO_IDX {
            None
        } else {
            Some(self.nodes[parent_idx as usize].node_id)
        }
    }

    #[inline]
    pub fn bounds(&self, id: u64) -> Option<Rect> {
        let idx = self.node_idx(id)?;
        Some(self.nodes[idx as usize].bounds)
    }

    #[inline]
    pub fn window_idx(&self, id: u64) -> Option<usize> {
        let idx = self.node_idx(id)?;
        Some(self.nodes[idx as usize].window_idx as usize)
    }

    #[inline]
    pub fn android_content_node(&self, window_idx: usize) -> Option<NodeRef<'_>> {
        let idx = self.windows.get(window_idx)?.android_content_idx;
        if idx == NO_IDX {
            None
        } else {
            Some(self.node_at(idx))
        }
    }

    #[inline]
    pub fn android_content_id(&self, window_idx: usize) -> Option<u64> {
        self.android_content_node(window_idx).map(NodeRef::node_id)
    }

    /// True O(1) subtree membership test via preorder `subtree_end` bounds!
    #[inline]
    pub fn is_descendant_of(&self, ancestor_id: u64, node_id: u64) -> bool {
        let (Some(&anc_idx), Some(&n_idx)) = (
            self.id_to_idx.get(&ancestor_id),
            self.id_to_idx.get(&node_id),
        ) else {
            return false;
        };
        n_idx >= anc_idx && n_idx < self.nodes[anc_idx as usize].subtree_end
    }

    pub fn ancestor_ids(&self, id: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let Some(mut cur_idx) = self.node_idx(id) else {
            return out;
        };
        while let Some(p_idx) = {
            let p = self.nodes[cur_idx as usize].parent_idx;
            (p != NO_IDX).then_some(p)
        } {
            out.push(self.nodes[p_idx as usize].node_id);
            cur_idx = p_idx;
        }
        out
    }

    /// Returns `(enclosing_window, [target, parent, ..., root])` in O(depth) with zero HashMap walks.
    pub fn node_path_with_window(&self, id: u64) -> Option<(&WindowMeta, Vec<NodeRef<'_>>)> {
        let mut cur_idx = self.node_idx(id)?;
        let win_idx = self.nodes[cur_idx as usize].window_idx as usize;
        let win = self.windows.get(win_idx)?;
        let mut chain = Vec::with_capacity(self.nodes[cur_idx as usize].depth as usize + 1);
        loop {
            chain.push(self.node_at(cur_idx));
            let p = self.nodes[cur_idx as usize].parent_idx;
            if p == NO_IDX {
                break;
            }
            cur_idx = p;
        }
        Some((win, chain))
    }

    pub fn node_properties(&self, node_id: u64) -> &[PropertyItem] {
        self.node_properties
            .get(&node_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn merge_node_properties(&mut self, node_id: u64, properties: Vec<PropertyItem>) -> bool {
        if self.id_to_idx.contains_key(&node_id) {
            self.node_properties.insert(node_id, properties);
            true
        } else {
            false
        }
    }

    pub fn iter_nodes(&self) -> impl Iterator<Item = NodeRef<'_>> {
        (0..self.nodes.len() as u32).map(move |idx| NodeRef { snap: self, idx })
    }

    /// Hit-tests windows from top-most (last) to bottom-most (first) using O(1) `subtree_end` pruning.
    pub fn hit_test(&self, x: i32, y: i32) -> Option<u64> {
        for win in self.windows.iter().rev() {
            if (win.root_idx as usize) >= self.nodes.len() {
                continue;
            }
            let root = &self.nodes[win.root_idx as usize];
            let root_area = root.bounds.width() as i64 * root.bounds.height() as i64;
            if let Some((id, _)) = self.hit_test_ranked(win.root_idx, x, y, 0, root_area) {
                return Some(id);
            }
        }
        None
    }

    /// Collects all visible nodes overlapping `(x, y)` in top-to-bottom drawing order with O(1) `subtree_end` pruning.
    pub fn hit_test_stack(&self, x: i32, y: i32) -> Vec<u64> {
        let mut out = Vec::new();
        for win in self.windows.iter().rev() {
            if (win.root_idx as usize) < self.nodes.len() {
                self.collect_hit_stack(win.root_idx, x, y, &mut out);
            }
        }
        out
    }

    fn hit_test_ranked(
        &self,
        idx: u32,
        x: i32,
        y: i32,
        depth: usize,
        root_area: i64,
    ) -> Option<(u64, usize)> {
        let node = &self.nodes[idx as usize];
        if !node.is_visible() {
            return None;
        }
        let has_bounds = node.bounds.width() > 0 && node.bounds.height() > 0;
        if has_bounds && !node.bounds.contains(x, y) {
            return None;
        }

        // Collect only candidate direct children that pass visibility + bounds check, pruning
        // every non-matching child's entire subtree in O(1) via `subtree_end`.
        let mut candidates = [0u32; 16];
        let mut cand_len = 0usize;
        let mut overflow: Option<Vec<u32>> = None;

        let end = node.subtree_end;
        let mut c = idx + 1;
        while c < end {
            let child = &self.nodes[c as usize];
            let c_has_bounds = child.bounds.width() > 0 && child.bounds.height() > 0;
            if child.is_visible() && (!c_has_bounds || child.bounds.contains(x, y)) {
                if let Some(vec) = overflow.as_mut() {
                    vec.push(c);
                } else if cand_len < candidates.len() {
                    candidates[cand_len] = c;
                    cand_len += 1;
                } else {
                    let mut v = Vec::with_capacity(32);
                    v.extend_from_slice(&candidates);
                    v.push(c);
                    overflow = Some(v);
                }
            }
            c = child.subtree_end;
        }

        let slice: &[u32] = match overflow.as_deref() {
            Some(v) => v,
            None => &candidates[..cand_len],
        };

        let mut fallback_container: Option<(u64, usize)> = None;
        for &child_idx in slice.iter().rev() {
            if let Some(hit @ (hit_id, hit_depth)) =
                self.hit_test_ranked(child_idx, x, y, depth + 1, root_area)
            {
                let child = &self.nodes[child_idx as usize];
                let child_area = child.bounds.width() as i64 * child.bounds.height() as i64;
                let is_transparent_full_leaf = !child.has_children()
                    && root_area > 0
                    && child_area * 10 >= root_area * 9
                    && child.text_preview == NO_STR
                    && (child.is_transparent_bg()
                        || self.node_properties(child.node_id).iter().any(|p| {
                            p.key == "bg_color"
                                && matches!(&p.value, PropertyValue::Color(col) if col.eq_ignore_ascii_case("#00000000") || col.starts_with("#00"))
                        }));
                let is_empty_overlay_container =
                    hit_id == child.node_id && (child.has_children() || is_transparent_full_leaf);
                if !is_empty_overlay_container {
                    return Some(hit);
                }
                if fallback_container.is_none_or(|(_, d)| hit_depth > d) {
                    fallback_container = Some(hit);
                }
            }
        }
        if let Some(hit) = fallback_container {
            return Some(hit);
        }
        if has_bounds {
            Some((node.node_id, depth))
        } else {
            None
        }
    }

    fn collect_hit_stack(&self, idx: u32, x: i32, y: i32, out: &mut Vec<u64>) {
        let node = &self.nodes[idx as usize];
        if !node.is_visible() {
            return;
        }
        let has_bounds = node.bounds.width() > 0 && node.bounds.height() > 0;
        if has_bounds && !node.bounds.contains(x, y) {
            return;
        }

        let mut candidates = [0u32; 16];
        let mut cand_len = 0usize;
        let mut overflow: Option<Vec<u32>> = None;

        let end = node.subtree_end;
        let mut c = idx + 1;
        while c < end {
            let child = &self.nodes[c as usize];
            let c_has_bounds = child.bounds.width() > 0 && child.bounds.height() > 0;
            if child.is_visible() && (!c_has_bounds || child.bounds.contains(x, y)) {
                if let Some(vec) = overflow.as_mut() {
                    vec.push(c);
                } else if cand_len < candidates.len() {
                    candidates[cand_len] = c;
                    cand_len += 1;
                } else {
                    let mut v = Vec::with_capacity(32);
                    v.extend_from_slice(&candidates);
                    v.push(c);
                    overflow = Some(v);
                }
            }
            c = child.subtree_end;
        }

        let slice: &[u32] = match overflow.as_deref() {
            Some(v) => v,
            None => &candidates[..cand_len],
        };
        for &child_idx in slice.iter().rev() {
            self.collect_hit_stack(child_idx, x, y, out);
        }
        if has_bounds {
            out.push(node.node_id);
        }
    }
}
