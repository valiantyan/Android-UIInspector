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
}
