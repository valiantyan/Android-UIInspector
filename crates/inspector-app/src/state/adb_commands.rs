use super::{InspectorApp, StatusLevel};
use crate::views::adb_window::AdbWindowView;
use gpui::{
    AppContext as _, Bounds, Context, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_component::Root;
use inspector_adb::{AdbCommandHandle, OutputLine};
use inspector_source::AdbFavoriteCommand;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub const MAX_ADB_HISTORY: usize = 50;
pub const MAX_HISTORY_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_CATALOG_FAVORITES: usize = 66;
pub const MAX_OUTPUT_LINES: usize = 5_000;
pub const MAX_OUTPUT_BYTES: usize = 512 * 1024;

/// Pure bounded ring buffer for streaming ADB console output (line count + UTF-8 byte budget)
/// with lazy cached snapshot rows for `uniform_list`.
pub struct AdbOutputBuffer {
    lines: VecDeque<OutputLine>,
    bytes: usize,
    truncated: bool,
    rows_cache: Arc<Vec<OutputLine>>,
    widest_idx: Option<usize>,
    cache_dirty: bool,
}

impl Default for AdbOutputBuffer {
    fn default() -> Self {
        Self {
            lines: VecDeque::new(),
            bytes: 0,
            truncated: false,
            rows_cache: Arc::new(Vec::new()),
            widest_idx: None,
            cache_dirty: false,
        }
    }
}

impl AdbOutputBuffer {
    pub fn with_initial(line: OutputLine) -> Self {
        let mut buf = Self::default();
        buf.push_line(line);
        buf
    }

    pub fn push_line(&mut self, line: OutputLine) {
        self.bytes = self.bytes.saturating_add(line.text.len());
        self.lines.push_back(line);
        while self.lines.len() > MAX_OUTPUT_LINES
            || (self.lines.len() > 1 && self.bytes > MAX_OUTPUT_BYTES)
        {
            if let Some(evicted) = self.lines.pop_front() {
                self.bytes = self.bytes.saturating_sub(evicted.text.len());
                self.truncated = true;
            }
        }
        self.cache_dirty = true;
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.bytes = 0;
        self.truncated = false;
        self.rows_cache = Arc::new(Vec::new());
        self.widest_idx = None;
        self.cache_dirty = false;
    }

    pub fn ensure_cache(&mut self) -> (Arc<Vec<OutputLine>>, Option<usize>) {
        if self.cache_dirty {
            let rows: Vec<OutputLine> = self.lines.iter().cloned().collect();
            self.widest_idx = widest_output_line_index(&rows);
            self.rows_cache = Arc::new(rows);
            self.cache_dirty = false;
        }
        (self.rows_cache.clone(), self.widest_idx)
    }

    /// Returns cached full rows when `query` is blank, or case-insensitive multi-word AND filtered rows.
    pub fn filtered_rows(&mut self, query: &str) -> (Arc<Vec<OutputLine>>, Option<usize>) {
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return self.ensure_cache();
        }
        let filtered: Vec<OutputLine> = self
            .lines
            .iter()
            .filter(|line| {
                let low = line.text.to_ascii_lowercase();
                tokens.iter().all(|tok| low.contains(tok))
            })
            .cloned()
            .collect();
        let widest = widest_output_line_index(&filtered);
        (Arc::new(filtered), widest)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    #[cfg(test)]
    pub fn total_bytes(&self) -> usize {
        self.bytes
    }

    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub fn join_text(&self) -> String {
        self.lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

const ADB_WINDOW_WIDTH: f32 = 1060.0;
const ADB_WINDOW_HEIGHT: f32 = 720.0;
const ADB_WINDOW_MIN_WIDTH: f32 = 720.0;
const ADB_WINDOW_MIN_HEIGHT: f32 = 480.0;

pub(crate) trait CancelableRun {
    fn cancel_run(&self);
}

impl CancelableRun for AdbCommandHandle {
    fn cancel_run(&self) {
        self.cancel();
    }
}

/// Generation-guarded active command lifecycle for `AdbWindowView`.
/// Prevents stale cancel/finish callbacks from a superseded run from clearing or dropping the
/// newer command's handle.
pub struct AdbRunState<H: CancelableRun = AdbCommandHandle> {
    run_gen: u64,
    running_handle: Option<H>,
    running_title: Option<String>,
    running_started: Option<Instant>,
}

impl<H: CancelableRun> Default for AdbRunState<H> {
    fn default() -> Self {
        Self {
            run_gen: 0,
            running_handle: None,
            running_title: None,
            running_started: None,
        }
    }
}

impl<H: CancelableRun> AdbRunState<H> {
    pub fn is_running(&self) -> bool {
        self.running_handle.is_some()
    }

    pub fn is_current(&self, gen_id: u64) -> bool {
        self.run_gen == gen_id
    }

    /// Cancels any previous command, clears running metadata, and advances `run_gen` BEFORE
    /// spawning the replacement process so stale callbacks from the cancelled run are rejected
    /// even if spawning the replacement fails.
    pub fn prepare_new_run(&mut self) -> u64 {
        if let Some(prev) = self.running_handle.take() {
            prev.cancel_run();
        }
        self.running_title = None;
        self.running_started = None;
        self.run_gen = self.run_gen.wrapping_add(1);
        self.run_gen
    }

    pub fn activate(&mut self, gen_id: u64, title: String, handle: H) {
        if self.run_gen != gen_id {
            handle.cancel_run();
            return;
        }
        self.running_handle = Some(handle);
        self.running_title = Some(title);
        self.running_started = Some(Instant::now());
    }

    pub fn cancel_active(&self) -> bool {
        if let Some(handle) = self.running_handle.as_ref() {
            handle.cancel_run();
            true
        } else {
            false
        }
    }

    /// Clears running state ONLY when `gen_id` matches the active generation.
    /// Returns `false` if this callback belongs to a superseded run (caller must ignore it).
    pub fn finish_if_current(&mut self, gen_id: u64) -> bool {
        if self.run_gen != gen_id {
            return false;
        }
        self.running_handle = None;
        self.running_title = None;
        self.running_started = None;
        true
    }

    pub fn cancel_on_drop(&mut self) {
        if let Some(handle) = self.running_handle.take() {
            handle.cancel_run();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbHistoryEntry {
    pub id: u64,
    pub title: String,
    pub display_cmd: String,
    pub raw_args: String,
    pub target_serial: Option<String>,
    pub binary_save_dir: Option<PathBuf>,
    pub exit_code: Option<i32>,
    pub cancelled: bool,
    pub duration_ms: u64,
    pub output_preview: String,
    pub truncated: bool,
}

pub(crate) fn push_history_bounded(
    queue: &mut VecDeque<Arc<AdbHistoryEntry>>,
    mut entry: AdbHistoryEntry,
) {
    if entry.output_preview.len() > MAX_HISTORY_OUTPUT_BYTES {
        let mut end = MAX_HISTORY_OUTPUT_BYTES;
        while end > 0 && !entry.output_preview.is_char_boundary(end) {
            end -= 1;
        }
        entry.output_preview.truncate(end);
        entry.truncated = true;
    }
    queue.push_front(Arc::new(entry));
    while queue.len() > MAX_ADB_HISTORY {
        queue.pop_back();
    }
}

pub(crate) fn toggle_catalog_favorite_ids(list: &mut Vec<String>, cmd_id: &str) -> bool {
    if let Some(pos) = list.iter().position(|id| id == cmd_id) {
        list.remove(pos);
        false
    } else {
        list.insert(0, cmd_id.to_string());
        list.truncate(MAX_CATALOG_FAVORITES);
        true
    }
}

impl InspectorApp {
    pub fn active_device_serial(&self) -> Option<String> {
        self.selected_device_idx
            .and_then(|idx| self.devices.get(idx))
            .filter(|d| d.is_online())
            .map(|d| d.serial.clone())
    }

    pub fn active_package_name(&self) -> Option<String> {
        self.selected_process_idx
            .and_then(|idx| self.processes.get(idx))
            .map(|p| p.package_name.clone())
            .or_else(|| self.snapshot.as_ref().map(|s| s.package_name.clone()))
            .or_else(|| self.last_connected_pkg.clone())
    }

    pub fn record_adb_history(&mut self, entry: AdbHistoryEntry, cx: &mut Context<Self>) {
        push_history_bounded(&mut self.adb_history, entry);
        self.adb_history_version = self.adb_history_version.wrapping_add(1);
        cx.notify();
    }

    pub fn clear_adb_history(&mut self, cx: &mut Context<Self>) {
        self.adb_history.clear();
        self.adb_history_version = self.adb_history_version.wrapping_add(1);
        cx.notify();
    }

    pub fn add_adb_favorite(&mut self, fav: AdbFavoriteCommand, cx: &mut Context<Self>) {
        self.source_config
            .adb_favorites
            .retain(|existing| existing.raw_args != fav.raw_args);
        self.source_config.adb_favorites.insert(0, fav);
        self.source_config.adb_favorites.truncate(60);
        self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
        self.save_source_config(cx);
        self.set_status(StatusLevel::Success, "已收藏 ADB 快捷命令");
        cx.notify();
    }

    pub fn remove_adb_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.source_config.adb_favorites.len();
        self.source_config.adb_favorites.retain(|f| f.id != id);
        if self.source_config.adb_favorites.len() != before {
            self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
            self.save_source_config(cx);
            cx.notify();
        }
    }

    pub fn toggle_adb_catalog_favorite(&mut self, cmd_id: &str, cx: &mut Context<Self>) -> bool {
        let added =
            toggle_catalog_favorite_ids(&mut self.source_config.adb_favorite_cmd_ids, cmd_id);
        self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
        self.save_source_config(cx);
        cx.notify();
        added
    }

    pub fn open_or_focus_adb_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.adb_window {
            let ok = handle.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            });
            if ok.is_ok() {
                return;
            }
            self.adb_window = None;
        }

        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(ADB_WINDOW_WIDTH), px(ADB_WINDOW_HEIGHT)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(ADB_WINDOW_MIN_WIDTH), px(ADB_WINDOW_MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some("ADB 命令中心 · Android UI Inspector".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: cfg!(target_os = "macos")
                    .then(|| point(px(14.0), px(15.0))),
            }),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            },
            focus: true,
            show: true,
            ..Default::default()
        };

        let app_for_close = app_entity.clone();
        let opening = cx.open_window(options, move |window, cx| {
            let close_target = app_for_close.clone();
            window.on_window_should_close(cx, move |_, cx| {
                close_target.update(cx, |this, cx| {
                    this.adb_window = None;
                    cx.notify();
                });
                true
            });
            window.activate_window();
            let view = cx.new(|cx| AdbWindowView::new(app_entity.clone(), window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });

        let app_for_store = cx.entity();
        cx.spawn(async move |_, cx| {
            if let Ok(handle) = opening.await {
                app_for_store.update(cx, |this, cx| {
                    this.adb_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

pub fn default_downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(h) = home {
        let dl = h.join("Downloads");
        if dl.is_dir() {
            return dl;
        }
        return h;
    }
    std::env::temp_dir()
}

pub fn widest_output_line_index(lines: &[OutputLine]) -> Option<usize> {
    lines
        .iter()
        .enumerate()
        .max_by_key(|(_, line)| {
            line.text
                .chars()
                .map(|c| if c.is_ascii() { 1usize } else { 2usize })
                .sum::<usize>()
        })
        .map(|(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_adb::OutputStreamKind;

    #[test]
    fn widest_output_line_index_accounts_for_long_urls_and_cjk_width() {
        assert_eq!(widest_output_line_index(&[]), None);

        let lines = vec![
            OutputLine {
                stream: OutputStreamKind::Stdout,
                text: "short".into(),
            },
            OutputLine {
                stream: OutputStreamKind::Stdout,
                text: "Online documentation: https://android.googlesource.com/platform/packages/modules/adb/+/refs/heads/main/docs/user/adb.1.md".into(),
            },
            OutputLine {
                stream: OutputStreamKind::System,
                text: "[system] 执行完成 · exit 0 · 23 ms".into(),
            },
        ];
        assert_eq!(widest_output_line_index(&lines), Some(1));

        let cjk_lines = vec![
            OutputLine {
                stream: OutputStreamKind::Stdout,
                text: "1234567890".into(),
            },
            OutputLine {
                stream: OutputStreamKind::Stdout,
                text: "一二三四五六".into(),
            },
        ];
        assert_eq!(widest_output_line_index(&cjk_lines), Some(1));
    }

    fn sample_entry(id: u64, output_len: usize) -> AdbHistoryEntry {
        AdbHistoryEntry {
            id,
            title: format!("cmd-{id}"),
            display_cmd: format!("adb shell echo {id}"),
            raw_args: format!("shell echo {id}"),
            target_serial: Some("SER1".into()),
            binary_save_dir: None,
            exit_code: Some(0),
            cancelled: false,
            duration_ms: 15,
            output_preview: "a".repeat(output_len),
            truncated: false,
        }
    }

    #[test]
    fn bounds_history_count_and_truncates_oversized_output_utf8_safely() {
        let mut q = VecDeque::new();
        for i in 1..=65 {
            push_history_bounded(&mut q, sample_entry(i, 16));
        }
        assert_eq!(q.len(), MAX_ADB_HISTORY);
        assert_eq!(q.front().unwrap().id, 65);
        assert_eq!(q.back().unwrap().id, 16);

        let mut big = sample_entry(99, 0);
        big.output_preview = "汉".repeat(MAX_HISTORY_OUTPUT_BYTES / 2);
        big.binary_save_dir = Some(PathBuf::from("/tmp/shots"));
        push_history_bounded(&mut q, big);
        let head = q.front().unwrap();
        assert!(head.truncated);
        assert!(head.output_preview.len() <= MAX_HISTORY_OUTPUT_BYTES);
        assert_eq!(
            head.binary_save_dir.as_deref(),
            Some(std::path::Path::new("/tmp/shots"))
        );
    }

    #[test]
    fn adb_run_state_run_gen_rejects_stale_cancel_callbacks_without_killing_new_run() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct FakeHandle(Arc<AtomicBool>);
        impl CancelableRun for FakeHandle {
            fn cancel_run(&self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        impl Drop for FakeHandle {
            fn drop(&mut self) {
                self.cancel_run();
            }
        }

        let mut state: AdbRunState<FakeHandle> = AdbRunState::default();
        let h1_flag = Arc::new(AtomicBool::new(false));
        let gen1 = state.prepare_new_run();
        state.activate(gen1, "run-1".into(), FakeHandle(h1_flag.clone()));
        assert!(state.is_running());
        assert!(state.is_current(gen1));

        // User reruns while run-1 is active: run-1 is cancelled, run-2 takes over at gen2
        let h2_flag = Arc::new(AtomicBool::new(false));
        let gen2 = state.prepare_new_run();
        assert_ne!(gen1, gen2);
        assert!(h1_flag.load(Ordering::SeqCst));
        state.activate(gen2, "run-2".into(), FakeHandle(h2_flag.clone()));
        assert!(!h2_flag.load(Ordering::SeqCst));

        // Late Lines / Finished callback from cancelled gen1 MUST be ignored (run-2 stays alive!)
        assert!(!state.is_current(gen1));
        assert!(!state.finish_if_current(gen1));
        assert!(state.is_running());
        assert!(
            !h2_flag.load(Ordering::SeqCst),
            "stale gen1 callback must NOT drop/cancel gen2 handle"
        );

        // Current gen2 finish clears state cleanly
        assert!(state.finish_if_current(gen2));
        assert!(!state.is_running());
    }

    #[test]
    fn toggle_catalog_favorite_ids_adds_removes_and_bounds() {
        let mut favs = Vec::new();
        assert!(toggle_catalog_favorite_ids(&mut favs, "dumpsys"));
        assert!(toggle_catalog_favorite_ids(&mut favs, "pm_clear"));
        assert_eq!(favs, vec!["pm_clear", "dumpsys"]);

        assert!(!toggle_catalog_favorite_ids(&mut favs, "dumpsys"));
        assert_eq!(favs, vec!["pm_clear"]);

        for i in 0..80 {
            toggle_catalog_favorite_ids(&mut favs, &format!("cmd_{i}"));
        }
        assert_eq!(favs.len(), MAX_CATALOG_FAVORITES);
    }

    #[test]
    fn adb_output_buffer_evicts_by_line_cap_and_byte_budget_and_keeps_single_oversized_line() {
        // 1. Line count eviction (> MAX_OUTPUT_LINES = 5,000)
        let mut buf = AdbOutputBuffer::default();
        for i in 0..(MAX_OUTPUT_LINES + 50) {
            buf.push_line(OutputLine {
                stream: OutputStreamKind::Stdout,
                text: format!("line-{i}"),
            });
        }
        assert_eq!(buf.len(), MAX_OUTPUT_LINES);
        assert!(buf.is_truncated());
        let (rows, widest) = buf.ensure_cache();
        assert_eq!(rows.len(), MAX_OUTPUT_LINES);
        assert_eq!(rows.first().unwrap().text, "line-50");
        assert_eq!(
            rows.last().unwrap().text,
            format!("line-{}", MAX_OUTPUT_LINES + 49)
        );
        assert!(widest.is_some());

        // 2. Byte budget eviction (> MAX_OUTPUT_BYTES = 512 KiB)
        buf.clear();
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_bytes(), 0);
        assert!(!buf.is_truncated());

        let chunk = "x".repeat(16 * 1024);
        for i in 0..48 {
            buf.push_line(OutputLine {
                stream: OutputStreamKind::Stdout,
                text: format!("{i:02}:{chunk}"),
            });
        }
        assert!(buf.is_truncated());
        assert!(buf.total_bytes() <= MAX_OUTPUT_BYTES);
        assert!(buf.len() >= 30 && buf.len() < 48);
        let (byte_rows, _) = buf.ensure_cache();
        assert!(byte_rows.last().unwrap().text.starts_with("47:"));

        // 3. Single line exceeding MAX_OUTPUT_BYTES is retained as the sole entry (len > 1 guard)
        buf.clear();
        let huge = "H".repeat(MAX_OUTPUT_BYTES + 1024);
        buf.push_line(OutputLine {
            stream: OutputStreamKind::Stdout,
            text: huge.clone(),
        });
        assert_eq!(buf.len(), 1);
        assert!(!buf.is_truncated());
        assert_eq!(buf.join_text().len(), huge.len());
    }

    #[test]
    fn adb_output_buffer_filtered_rows_supports_case_insensitive_multi_token_and_filter() {
        let mut buf = AdbOutputBuffer::default();
        buf.push_line(OutputLine {
            stream: OutputStreamKind::Stdout,
            text: "package:com.example.inspectordemo".into(),
        });
        buf.push_line(OutputLine {
            stream: OutputStreamKind::Stdout,
            text: "package:com.android.settings".into(),
        });
        buf.push_line(OutputLine {
            stream: OutputStreamKind::Stderr,
            text: "Error: Permission denied for INSPECTORDEMO".into(),
        });

        let (all, _) = buf.filtered_rows("   ");
        assert_eq!(all.len(), 3);

        let (matched, widest) = buf.filtered_rows("inspector error");
        assert_eq!(matched.len(), 1);
        assert!(matched[0].text.contains("Permission denied"));
        assert_eq!(widest, Some(0));

        let (none, widest_none) = buf.filtered_rows("nonexistent_token");
        assert!(none.is_empty());
        assert_eq!(widest_none, None);
    }
}
