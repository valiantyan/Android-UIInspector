use crate::PropertyItem;
use crate::snapshot::{
    NO_IDX, NODE_FLAG_TRANSPARENT_BG, NODE_FLAG_VISIBLE, NodeKind, NodeRef, Rect, Snapshot,
    UiNodeFlat, WindowKind, WindowMeta,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;

/// Ergonomic preorder builder constructing a flat Arena [`Snapshot`] directly (used by
/// `fallback.rs`, Wire v1 JSON conversion, unit tests, and Fuzz generators).
pub struct SnapshotBuilder {
    package_name_str: u32,
    pid: u32,
    screen_width: i32,
    screen_height: i32,
    density: f32,
    read_only_mode: bool,
    truncated: bool,
    snapshot_gen: u64,
    dirty_node_ids: Vec<u64>,
    windows: Vec<WindowMeta>,
    nodes: Vec<UiNodeFlat>,
    string_slab: Vec<u8>,
    string_offsets: Vec<u32>,
    intern_map: HashMap<String, u32>,
    id_to_idx: HashMap<u64, u32>,
    node_properties: HashMap<u64, Vec<PropertyItem>>,
}

#[derive(Debug, Clone)]
pub struct NodeBuildInput<'a> {
    pub node_id: u64,
    pub kind: NodeKind,
    pub class_name: &'a str,
    pub simple_name: &'a str,
    pub res_id_name: Option<&'a str>,
    pub source_layout_res: Option<&'a str>,
    pub fragment_name: Option<&'a str>,
    pub compose_source: Option<&'a str>,
    pub text_preview: Option<&'a str>,
    pub content_desc: Option<&'a str>,
    pub transparent_bg: bool,
    pub bounds: Rect,
    pub visible: bool,
}

impl SnapshotBuilder {
    pub fn new(
        package_name: &str,
        pid: u32,
        screen_width: i32,
        screen_height: i32,
        density: f32,
    ) -> Self {
        let mut b = Self {
            package_name_str: crate::snapshot::NO_STR,
            pid,
            screen_width,
            screen_height,
            density,
            read_only_mode: false,
            truncated: false,
            snapshot_gen: 0,
            dirty_node_ids: Vec::new(),
            windows: Vec::new(),
            nodes: Vec::new(),
            string_slab: Vec::new(),
            string_offsets: vec![0],
            intern_map: HashMap::new(),
            id_to_idx: HashMap::new(),
            node_properties: HashMap::new(),
        };
        b.package_name_str = b.intern(package_name);
        b
    }

    pub fn read_only_mode(mut self, read_only: bool) -> Self {
        self.read_only_mode = read_only;
        self
    }

    pub fn truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    pub fn snapshot_gen(mut self, gen_id: u64) -> Self {
        self.snapshot_gen = gen_id;
        self
    }

    pub fn dirty_node_ids(mut self, dirty: Vec<u64>) -> Self {
        self.dirty_node_ids = dirty;
        self
    }

    pub fn intern(&mut self, s: &str) -> u32 {
        if let Some(&id) = self.intern_map.get(s) {
            return id;
        }
        let id = (self.string_offsets.len() - 1) as u32;
        self.string_slab.extend_from_slice(s.as_bytes());
        self.string_offsets.push(self.string_slab.len() as u32);
        self.intern_map.insert(s.to_string(), id);
        id
    }

    pub fn intern_opt(&mut self, opt: Option<&str>) -> u32 {
        match opt {
            Some(s) => self.intern(s),
            None => crate::snapshot::NO_STR,
        }
    }

    pub fn begin_window(
        &mut self,
        window_id: u64,
        kind: WindowKind,
        title: &str,
        bounds: Rect,
    ) -> usize {
        let title_id = self.intern(title);
        let root_idx = self.nodes.len() as u32;
        let w_idx = self.windows.len();
        self.windows.push(WindowMeta {
            window_id,
            kind,
            title: title_id,
            bounds,
            root_idx,
            node_count: 0,
            android_content_idx: NO_IDX,
        });
        w_idx
    }

    pub fn end_window(&mut self, window_idx: usize) {
        if let Some(win) = self.windows.get_mut(window_idx) {
            win.node_count = (self.nodes.len() as u32).saturating_sub(win.root_idx);
        }
    }

    /// Pushes a node in preorder under `parent_idx` (`NO_IDX` for window root).
    /// Caller MUST call `finish_node(idx)` after pushing all descendants of this node.
    pub fn push_node(
        &mut self,
        window_idx: usize,
        parent_idx: u32,
        depth: u16,
        input: NodeBuildInput<'_>,
        properties: Vec<PropertyItem>,
    ) -> u32 {
        let idx = self.nodes.len() as u32;
        let class_name = self.intern(input.class_name);
        let simple_name = self.intern(input.simple_name);
        let res_id_name = self.intern_opt(input.res_id_name);
        let source_layout_res = self.intern_opt(input.source_layout_res);
        let fragment_name = self.intern_opt(input.fragment_name);
        let compose_source = self.intern_opt(input.compose_source);
        let text_preview = self.intern_opt(input.text_preview);
        let content_desc = self.intern_opt(input.content_desc);

        if input.res_id_name == Some("android:content")
            && let Some(win) = self.windows.get_mut(window_idx)
            && win.android_content_idx == NO_IDX
        {
            win.android_content_idx = idx;
        }

        let mut flags = 0u8;
        if input.visible {
            flags |= NODE_FLAG_VISIBLE;
        }
        if input.transparent_bg {
            flags |= NODE_FLAG_TRANSPARENT_BG;
        }

        if parent_idx != NO_IDX
            && let Some(parent) = self.nodes.get_mut(parent_idx as usize)
        {
            parent.child_count = parent.child_count.saturating_add(1);
        }

        self.nodes.push(UiNodeFlat {
            node_id: input.node_id,
            bounds: input.bounds,
            parent_idx,
            subtree_end: idx + 1,
            class_name,
            simple_name,
            res_id_name,
            source_layout_res,
            fragment_name,
            compose_source,
            text_preview,
            content_desc,
            window_idx: window_idx as u16,
            depth,
            kind: input.kind,
            flags,
            child_count: 0,
        });
        self.id_to_idx.insert(input.node_id, idx);
        if !properties.is_empty() {
            self.node_properties.insert(input.node_id, properties);
        }
        idx
    }

    pub fn finish_node(&mut self, idx: u32) {
        let end = self.nodes.len() as u32;
        if let Some(node) = self.nodes.get_mut(idx as usize) {
            node.subtree_end = end;
        }
    }

    pub fn build(self) -> Snapshot {
        Snapshot {
            package_name_str: self.package_name_str,
            pid: self.pid,
            screen_width: self.screen_width,
            screen_height: self.screen_height,
            density: self.density,
            read_only_mode: self.read_only_mode,
            truncated: self.truncated,
            snapshot_gen: self.snapshot_gen,
            dirty_node_ids: self.dirty_node_ids,
            windows: self.windows,
            nodes: self.nodes,
            string_slab: self.string_slab,
            string_offsets: self.string_offsets,
            id_to_idx: self.id_to_idx,
            node_properties: self.node_properties,
        }
    }
}

// ============================================================================
// Wire v1 JSON backward-compatible serde DTOs (used ONLY for legacy v1 JSON)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LegacyUiNode {
    pub node_id: u64,
    pub kind: NodeKind,
    pub class_name: String,
    pub simple_name: String,
    #[serde(default)]
    pub res_id_name: Option<String>,
    #[serde(default)]
    pub source_layout_res: Option<String>,
    #[serde(default)]
    pub fragment_name: Option<String>,
    #[serde(default)]
    pub compose_source: Option<String>,
    #[serde(default)]
    pub text_preview: Option<String>,
    #[serde(default)]
    pub content_desc: Option<String>,
    #[serde(default)]
    pub transparent_bg: bool,
    pub bounds: Rect,
    pub visible: bool,
    #[serde(default)]
    pub properties: Vec<PropertyItem>,
    #[serde(default)]
    pub children: Vec<LegacyUiNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LegacyWindowNode {
    window_id: u64,
    kind: WindowKind,
    title: String,
    bounds: Rect,
    root: LegacyUiNode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct LegacySnapshot {
    package_name: String,
    pid: u32,
    screen_width: i32,
    screen_height: i32,
    density: f32,
    #[serde(default)]
    read_only_mode: bool,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    dirty_node_ids: Vec<u64>,
    windows: Vec<LegacyWindowNode>,
}

fn push_legacy_subtree(
    builder: &mut SnapshotBuilder,
    win_idx: usize,
    parent_idx: u32,
    depth: u16,
    node: LegacyUiNode,
) {
    let idx = builder.push_node(
        win_idx,
        parent_idx,
        depth,
        NodeBuildInput {
            node_id: node.node_id,
            kind: node.kind,
            class_name: &node.class_name,
            simple_name: &node.simple_name,
            res_id_name: node.res_id_name.as_deref(),
            source_layout_res: node.source_layout_res.as_deref(),
            fragment_name: node.fragment_name.as_deref(),
            compose_source: node.compose_source.as_deref(),
            text_preview: node.text_preview.as_deref(),
            content_desc: node.content_desc.as_deref(),
            transparent_bg: node.transparent_bg,
            bounds: node.bounds,
            visible: node.visible,
        },
        node.properties,
    );
    for child in node.children {
        push_legacy_subtree(builder, win_idx, idx, depth.saturating_add(1), child);
    }
    builder.finish_node(idx);
}

fn export_legacy_subtree(node: NodeRef<'_>) -> LegacyUiNode {
    LegacyUiNode {
        node_id: node.node_id(),
        kind: node.kind(),
        class_name: node.class_name().to_string(),
        simple_name: node.simple_name().to_string(),
        res_id_name: node.res_id_name().map(str::to_string),
        source_layout_res: node.source_layout_res().map(str::to_string),
        fragment_name: node.fragment_name().map(str::to_string),
        compose_source: node.compose_source().map(str::to_string),
        text_preview: node.text_preview().map(str::to_string),
        content_desc: node.content_desc().map(str::to_string),
        transparent_bg: node.transparent_bg(),
        bounds: node.bounds(),
        visible: node.visible(),
        properties: node.properties().to_vec(),
        children: node.children().map(export_legacy_subtree).collect(),
    }
}

impl Serialize for Snapshot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let windows = self
            .windows
            .iter()
            .filter_map(|w| {
                let root = self.window_root(w)?;
                Some(LegacyWindowNode {
                    window_id: w.window_id,
                    kind: w.kind,
                    title: self.window_title(w).to_string(),
                    bounds: w.bounds,
                    root: export_legacy_subtree(root),
                })
            })
            .collect();
        let dto = LegacySnapshot {
            package_name: self.package_name().to_string(),
            pid: self.pid,
            screen_width: self.screen_width,
            screen_height: self.screen_height,
            density: self.density,
            read_only_mode: self.read_only_mode,
            truncated: self.truncated,
            dirty_node_ids: self.dirty_node_ids.clone(),
            windows,
        };
        dto.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Snapshot {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let dto = LegacySnapshot::deserialize(deserializer)?;
        let mut builder = SnapshotBuilder::new(
            &dto.package_name,
            dto.pid,
            dto.screen_width,
            dto.screen_height,
            dto.density,
        )
        .read_only_mode(dto.read_only_mode)
        .truncated(dto.truncated)
        .dirty_node_ids(dto.dirty_node_ids);

        for win in dto.windows {
            let win_idx = builder.begin_window(win.window_id, win.kind, &win.title, win.bounds);
            push_legacy_subtree(&mut builder, win_idx, NO_IDX, 0, win.root);
            builder.end_window(win_idx);
        }
        Ok(builder.build())
    }
}
