use super::network_export_stream::NetworkExportFormat;
use super::optimistic::OptimisticEditTracker;
use super::screenshot::ScreenshotSurface;
use super::source::SourceRootValidityCache;
use super::supervisor::SessionSupervisor;
use super::tree_model::{CachedTreeModel, SearchDebounceState};
use crate::views::theme::GlassThemeMode;
use gpui::{Entity, Subscription};
use gpui_component::input::InputState;
use inspector_adb::{AdbHealthReport, AdbLogEntry, DeviceInfo, InspectorSession, ProcessInfo};
use inspector_protocol::{PropertyItem, PropertyValue, Rect, Snapshot};
use inspector_source::{SourceConfig, SourceIndex};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// Isolated high-frequency hover/color-picker state observed only by `CanvasHoverOverlay` and
/// `ColorReadoutBadge` so moving the mouse over the phone stage or tree never triggers a
/// full-window re-render.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CanvasHoverState {
    pub hover_node_id: Option<u64>,
    pub picked_color_hex: Option<String>,
    pub color_picker_active: bool,
}

/// Lightweight signal entity observed by `NetworkWindowView` so unrelated main-window updates
/// never wake the standalone network window.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NetworkSignal {
    pub version: u64,
    pub capturing: bool,
    pub total_count: usize,
    pub hooked_okhttp_count: u32,
    pub is_connected: bool,
    pub is_read_only: bool,
    pub session_epoch: u64,
    pub theme_version: u64,
    pub target_version: u64,
}

/// Lightweight signal entity observed by `AdbWindowView` so unrelated tree/canvas/property
/// updates on the main window never wake the standalone ADB window.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AdbSignal {
    pub devices_version: u64,
    pub history_version: u64,
    pub favorites_version: u64,
    pub theme_version: u64,
    pub active_package_version: u64,
}

/// Bitmask targeting only the exact `.cached()` panels affected by a state mutation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PanelMask(u8);

impl PanelMask {
    pub const NONE: Self = Self(0);
    pub const TOOLBAR: Self = Self(1 << 0);
    pub const CANVAS: Self = Self(1 << 1);
    pub const TREE: Self = Self(1 << 2);
    pub const PROPERTY: Self = Self(1 << 3);
    pub const STATUS: Self = Self(1 << 4);
    pub const SHELL: Self = Self(1 << 5);
    pub const ALL: Self = Self(0x3F);

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

impl std::ops::BitOr for PanelMask {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct WakeSignal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeQuickFilter {
    All,
    Custom,
    Compose,
    ZeroSize,
}

/// Unified tree-filter predicate coordinating search empty state, `Esc` reset, and `←`/`→` collapse guards.
pub fn is_tree_filtering_state(query: &str, quick_filter: TreeQuickFilter) -> bool {
    !query.trim().is_empty() || quick_filter != TreeQuickFilter::All
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFilter {
    All,
    Error,
    Agent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditDiffRecord {
    pub node_id: u64,
    pub node_label: String,
    pub key: String,
    pub original_raw: PropertyValue,
    pub current_raw: PropertyValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppScreen {
    SetupGuide,
    Launcher,
    Workspace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyOp {
    Idle,
    ScanningDevices,
    ScanningProcesses,
    Connecting,
    RefreshingSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingRefresh {
    Manual,
    Auto(String),
}

impl PendingRefresh {
    /// Merges an incoming refresh request into any pending slot:
    /// `Manual` (`reason == None`) always upgrades and is never downgraded by subsequent `Auto` triggers;
    /// newer `Auto` reasons replace older `Auto` reasons.
    pub fn merge(current: Option<Self>, reason: Option<String>) -> Self {
        match reason {
            None => Self::Manual,
            Some(r) => match current {
                Some(Self::Manual) => Self::Manual,
                _ => Self::Auto(r),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageBadge {
    pub kind: &'static str,
    pub fqcn: String,
    pub short_name: String,
}

/// Click-to-Edit single active property input slot (zero idle `InputState` churn on node switch).
pub struct ActivePropertyEditor {
    pub node_id: u64,
    pub key: String,
    pub value_template: PropertyValue,
    pub snapshot_text: String,
    pub input: Entity<InputState>,
    pub _sub: Subscription,
}

/// Pure-Rust state tracker backing Click-to-Edit unit tests without requiring a GPUI window.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClickToEditSlotState {
    active: Option<(u64, String)>,
}

impl ClickToEditSlotState {
    pub fn active_count(&self) -> usize {
        usize::from(self.active.is_some())
    }

    pub fn active_key_for(&self, node_id: u64) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|(nid, _)| *nid == node_id)
            .map(|(_, k)| k.as_str())
    }

    pub fn on_node_selected(&mut self, next_node_id: Option<u64>) {
        if self.active.as_ref().map(|(nid, _)| *nid) != next_node_id {
            self.active = None;
        }
    }

    pub fn activate(&mut self, node_id: u64, key: impl Into<String>) {
        self.active = Some((node_id, key.into()));
    }

    pub fn deactivate(&mut self) {
        self.active = None;
    }
}

/// Domain Store 1: ADB device/process discovery, active probe session, and screen lifecycle.
pub struct SessionStore {
    pub screen: AppScreen,
    pub devices: Vec<DeviceInfo>,
    pub selected_device_idx: Option<usize>,
    pub all_processes: Vec<ProcessInfo>,
    pub processes: Vec<ProcessInfo>,
    pub show_release_apps: bool,
    pub selected_process_idx: Option<usize>,
    pub last_connected_pkg: Option<String>,
    pub last_scan_error: Option<String>,
    pub adb_health: Option<AdbHealthReport>,
    pub adb_health_checking: bool,
    pub adb_gate_blocked: bool,
    pub session: Option<Arc<InspectorSession>>,
    pub auto_refresh: bool,
    pub busy_op: BusyOp,
    pub pending_refresh: Option<PendingRefresh>,
    pub scan_gen: u64,
    pub session_gen: u64,
    pub wireless_connecting: bool,
    pub adb_restarting: bool,
    pub devices_version: u64,
    pub active_package_version: u64,
    pub supervisor: SessionSupervisor,
}

/// Domain Store 2: Immutable flat Arena `Arc<Snapshot>` (built-in `id_to_idx` & `subtree_end`),
/// property cache, single-slot Latest-Wins `in_flight_prop_req_id`, and zero-copy screenshot surface.
#[derive(Default)]
pub struct SnapshotStore {
    pub snapshot: Option<Arc<Snapshot>>,
    pub cached_visible_rects: Arc<Vec<Rect>>,
    pub snapshot_gen: u64,
    pub prop_cache: HashMap<u64, Vec<PropertyItem>>,
    pub prop_fetch_gen: u64,
    pub in_flight_prop_req_id: Option<u32>,
    pub cached_page_badges: Vec<PageBadge>,
    pub screenshot: Option<Arc<ScreenshotSurface>>,
}

/// Domain Store 3: Selection, tree filter/collapse/debounce state, canvas zoom/bounds/picker,
/// and Click-to-Edit slot.
pub struct SelectionStore {
    pub selected_node_id: Option<u64>,
    pub collapsed_nodes: HashSet<u64>,
    pub collapsed_gen: u64,
    pub compact_system_tree: bool,
    pub hide_invisible_nodes: bool,
    pub tree_quick_filter: TreeQuickFilter,
    pub tree_filter_text: String,
    pub tree_search_debounce: SearchDebounceState,
    pub cached_tree: CachedTreeModel,
    pub pending_scroll_to_selected: bool,
    pub show_all_bounds: bool,
    pub canvas_zoom: Option<f32>,
    pub color_picker_active: bool,
    pub use_dp_unit: bool,
    pub canvas_hit_menu: Option<(f32, f32, Vec<u64>)>,
    pub active_prop_editor: Option<ActivePropertyEditor>,
    pub click_to_edit_slot: ClickToEditSlotState,
}

/// Domain Store 4: Live hot-edit dirty flags, diff records, optimistic overlay state, sequence
/// counter, and validation errors.
pub struct OptimisticEditStore {
    pub optimistic_rendering: bool,
    pub dirty_edits: bool,
    pub dirty_nodes: Arc<HashSet<u64>>,
    pub edit_diffs: HashMap<(u64, String), EditDiffRecord>,
    pub edit_diff_seqs: HashMap<(u64, String), u64>,
    pub pending_prop_values: HashMap<(u64, String), PropertyValue>,
    pub optimistic_tracker: OptimisticEditTracker,
    pub tail_sync_gen: u64,
    pub edit_seq: Arc<AtomicU64>,
    pub show_diff_drawer: bool,
    pub invalid_prop_keys: HashSet<String>,
}

impl Default for OptimisticEditStore {
    fn default() -> Self {
        Self {
            optimistic_rendering: true,
            dirty_edits: false,
            dirty_nodes: Arc::new(HashSet::new()),
            edit_diffs: HashMap::new(),
            edit_diff_seqs: HashMap::new(),
            pending_prop_values: HashMap::new(),
            optimistic_tracker: OptimisticEditTracker::default(),
            tail_sync_gen: 0,
            edit_seq: Arc::new(AtomicU64::new(0)),
            show_diff_drawer: false,
            invalid_prop_keys: HashSet::new(),
        }
    }
}

/// Domain Store 5: Status bar message, severity level, and bounded ADB/logcat drawer buffer.
pub struct StatusLogStore {
    pub adb_logs: VecDeque<Arc<AdbLogEntry>>,
    pub unread_error_count: usize,
    pub show_log_panel: bool,
    pub log_filter: LogFilter,
    pub pending_log_scroll_bottom: bool,
    pub status_text: String,
    pub status_level: StatusLevel,
}

/// Domain Store 6: Persistent `config.json`, source root validity cache, source index, IDE list,
/// and global Liquid Glass theme mode.
pub struct SourceConfigStore {
    pub source_config: SourceConfig,
    pub source_root_cache: SourceRootValidityCache,
    pub source_root_validate_gen: u64,
    pub source_index: Option<Arc<SourceIndex>>,
    pub source_index_building_root: Option<PathBuf>,
    pub config_path: Option<PathBuf>,
    pub installed_ides: Vec<PathBuf>,
    pub glass_theme: GlassThemeMode,
    pub theme_version: u64,
}

impl NetworkExportFormat {
    pub const ALL: [Self; 3] = [Self::Json, Self::Txt, Self::Excel];

    pub fn label(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Txt => "TXT",
            Self::Excel => "Excel",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Txt => "txt",
            Self::Excel => "xlsx",
        }
    }

    pub fn button_id(self) -> &'static str {
        match self {
            Self::Json => "btn-net-export-fmt-json",
            Self::Txt => "btn-net-export-fmt-txt",
            Self::Excel => "btn-net-export-fmt-xlsx",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_to_edit_slot_keeps_zero_idle_editors_on_node_switch_and_at_most_one_when_active() {
        let mut slot = ClickToEditSlotState::default();
        assert_eq!(slot.active_count(), 0);

        // Switching across nodes without clicking creates 0 editors
        for nid in [10, 20, 30, 40] {
            slot.on_node_selected(Some(nid));
            assert_eq!(slot.active_count(), 0);
            assert_eq!(slot.active_key_for(nid), None);
        }

        // Clicking a property activates exactly 1 editor
        slot.activate(40, "width");
        assert_eq!(slot.active_count(), 1);
        assert_eq!(slot.active_key_for(40), Some("width"));

        // Clicking another property replaces it (never > 1 concurrent InputState)
        slot.activate(40, "padding_left");
        assert_eq!(slot.active_count(), 1);
        assert_eq!(slot.active_key_for(40), Some("padding_left"));

        // Switching to a different node drops the active slot back to 0
        slot.on_node_selected(Some(50));
        assert_eq!(slot.active_count(), 0);
        assert_eq!(slot.active_key_for(40), None);
        assert_eq!(slot.active_key_for(50), None);

        // Deactivate after Enter/Blur/Esc also returns to 0
        slot.activate(50, "alpha");
        assert_eq!(slot.active_count(), 1);
        slot.deactivate();
        assert_eq!(slot.active_count(), 0);
    }
}
