use super::{InspectorApp, PanelMask, StatusLevel};
use crate::platform;
use crate::views::adb_window::AdbWindowView;
use gpui::{AppContext as _, Context};
use inspector_adb::{
    AdbCommandHandle, AdbCommandSpec, AdbRunEvent, CommandOutputMode, DangerLevel, DeviceInfo,
    LogLevel, OutputLine, TargetScope, build_command_args, format_command_preview,
    is_raw_command_destructive, open_interactive_shell_in_terminal, parse_raw_adb_input,
    raw_command_refreshes_devices, spawn_adb_binary_capture, spawn_adb_command,
    strip_leading_serial,
};
use inspector_source::AdbFavoriteCommand;
use std::collections::{HashMap, VecDeque};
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

pub trait CancelableRun {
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

/// Prepared ADB command execution plan owned by the `state` layer (keeps `views/adb_window` free
/// of direct `inspector_adb` subprocess orchestration).
#[derive(Debug, Clone)]
pub struct PendingAdbExecution {
    pub title: String,
    pub args: Vec<String>,
    pub raw_args: String,
    pub display_cmd: String,
    pub target_serial: Option<String>,
    pub binary_save_dir: Option<PathBuf>,
    pub refreshes_devices: bool,
    pub danger_reason: Option<String>,
}

pub fn adb_form_params_max_height(viewport_height_px: f32) -> f32 {
    if !viewport_height_px.is_finite() || viewport_height_px <= 0.0 {
        return 240.0;
    }
    (viewport_height_px - 370.0).clamp(116.0, 280.0)
}

/// Returns an informational console hint printed right after spawning commands that may pause
/// silently awaiting an on-device confirmation prompt (such as OEM USB install interceptors).
pub fn pre_run_hint(args: &[String]) -> Option<&'static str> {
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        if matches!(tok, "-s" | "-t" | "-H" | "-P" | "-L" | "--one-device") {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return match tok {
            "install" | "install-multiple" | "install-multi-package" => Some(
                "[system] 正在推送并安装 APK，如设备弹出 USB 安装或授权确认框，请在手机端确认…",
            ),
            _ => None,
        };
    }
    None
}

pub fn extract_saved_binary_path(line: &str) -> Option<PathBuf> {
    if line.starts_with("✓ 已保存二进制输出") {
        let (_, path_part) = line.rsplit_once("）：")?;
        let trimmed = path_part.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    None
}

pub fn check_device_target_online(
    scope: TargetScope,
    devices: &[DeviceInfo],
    serial: Option<&str>,
) -> Result<(), String> {
    if scope != TargetScope::Device {
        return Ok(());
    }
    if let Some(target) = serial.filter(|s| !s.trim().is_empty()) {
        if devices.iter().any(|d| d.serial == target && d.is_online()) {
            Ok(())
        } else {
            Err(format!(
                "目标设备 {target} 当前不在线或未授权，无法执行设备级命令"
            ))
        }
    } else if devices.iter().any(DeviceInfo::is_online) {
        Ok(())
    } else {
        Err("未检测到在线 ADB 设备，无法执行设备级命令，请先连接并授权设备".to_string())
    }
}

pub fn build_form_execution(
    spec: &'static AdbCommandSpec,
    param_values: &HashMap<String, String>,
    devices: &[DeviceInfo],
    serial: Option<String>,
) -> Result<PendingAdbExecution, String> {
    check_device_target_online(spec.scope, devices, serial.as_deref())?;
    let args = build_command_args(spec, param_values, serial.as_deref())?;
    let binary_save_dir = match spec.output_mode {
        CommandOutputMode::BinaryToFileParam { param_key } => param_values
            .get(param_key)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        CommandOutputMode::TextStream => None,
    };
    let display_cmd = format_command_preview(&args);
    let raw_args = strip_leading_serial(&args);
    let target_serial = if args.first().is_some_and(|a| a == "-s") {
        serial
    } else {
        None
    };
    Ok(PendingAdbExecution {
        title: spec.title.to_string(),
        args,
        raw_args,
        display_cmd,
        target_serial,
        binary_save_dir,
        refreshes_devices: spec.refreshes_devices,
        danger_reason: (spec.danger == DangerLevel::Destructive).then(|| spec.summary.to_string()),
    })
}

pub fn build_raw_execution(
    raw: &str,
    serial: Option<String>,
    title_override: Option<String>,
    binary_save_dir: Option<PathBuf>,
) -> Result<PendingAdbExecution, String> {
    let args = parse_raw_adb_input(raw, serial.as_deref())?;
    let display_cmd = format_command_preview(&args);
    let raw_args = strip_leading_serial(&args);
    let destructive = is_raw_command_destructive(&args);
    let refreshes_devices = raw_command_refreshes_devices(&args);
    Ok(PendingAdbExecution {
        title: title_override.unwrap_or_else(|| "原始 ADB 命令".to_string()),
        args,
        raw_args,
        display_cmd,
        target_serial: serial,
        binary_save_dir,
        refreshes_devices,
        danger_reason: destructive.then(|| {
            "检测到破坏性/中断连接命令（如 reboot、uninstall、pm clear、kill-server、remount、rm -rf 等），请确认后执行。"
                .to_string()
        }),
    })
}

pub fn spawn_adb_execution(
    exec: &PendingAdbExecution,
) -> std::io::Result<(AdbCommandHandle, async_channel::Receiver<AdbRunEvent>)> {
    let (tx, rx) = async_channel::bounded::<AdbRunEvent>(128);
    let on_event = move |ev: AdbRunEvent| {
        let _ = tx.send_blocking(ev);
    };
    let handle = if let Some(save_dir) = exec.binary_save_dir.clone() {
        spawn_adb_binary_capture(exec.args.clone(), save_dir, "adb_screen", "png", on_event)?
    } else {
        spawn_adb_command(exec.args.clone(), on_event)?
    };
    Ok((handle, rx))
}

pub fn launch_interactive_adb_terminal(serial: Option<&str>) -> std::io::Result<()> {
    open_interactive_shell_in_terminal(serial)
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
        self.session
            .selected_device_idx
            .and_then(|idx| self.session.devices.get(idx))
            .filter(|d| d.is_online())
            .map(|d| d.serial.clone())
    }

    pub fn active_package_name(&self) -> Option<String> {
        self.session
            .selected_process_idx
            .and_then(|idx| self.session.processes.get(idx))
            .map(|p| p.package_name.clone())
            .or_else(|| {
                self.snapshot
                    .snapshot
                    .as_ref()
                    .map(|s| s.package_name().to_string())
            })
            .or_else(|| self.session.last_connected_pkg.clone())
    }

    pub fn record_adb_history(&mut self, entry: AdbHistoryEntry, cx: &mut Context<Self>) {
        push_history_bounded(&mut self.adb_history, entry);
        self.adb_history_version = self.adb_history_version.wrapping_add(1);
        self.notify_adb_signal(cx);
    }

    pub fn clear_adb_history(&mut self, cx: &mut Context<Self>) {
        self.adb_history.clear();
        self.adb_history_version = self.adb_history_version.wrapping_add(1);
        self.notify_adb_signal(cx);
    }

    pub fn add_adb_favorite(&mut self, fav: AdbFavoriteCommand, cx: &mut Context<Self>) {
        self.config
            .source_config
            .adb_favorites
            .retain(|existing| existing.raw_args != fav.raw_args);
        self.config.source_config.adb_favorites.insert(0, fav);
        self.config.source_config.adb_favorites.truncate(60);
        self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
        self.save_source_config(cx);
        self.set_status(StatusLevel::Success, "已收藏 ADB 快捷命令");
        self.notify_adb_signal(cx);
        self.notify_panels(PanelMask::STATUS, cx);
    }

    pub fn remove_adb_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.config.source_config.adb_favorites.len();
        self.config
            .source_config
            .adb_favorites
            .retain(|f| f.id != id);
        if self.config.source_config.adb_favorites.len() != before {
            self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
            self.save_source_config(cx);
            self.notify_adb_signal(cx);
        }
    }

    pub fn toggle_adb_catalog_favorite(&mut self, cmd_id: &str, cx: &mut Context<Self>) -> bool {
        let added = toggle_catalog_favorite_ids(
            &mut self.config.source_config.adb_favorite_cmd_ids,
            cmd_id,
        );
        self.adb_favorites_version = self.adb_favorites_version.wrapping_add(1);
        self.save_source_config(cx);
        self.notify_adb_signal(cx);
        added
    }

    pub fn mark_adb_window_hidden(&mut self, cx: &mut Context<Self>) {
        self.adb_window_visible = false;
        self.notify_panels(PanelMask::TOOLBAR | PanelMask::SHELL, cx);
    }

    pub fn open_or_focus_adb_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.adb_window {
            let was_visible = self.adb_window_visible;
            let t0 = Instant::now();
            let ok = handle.update(cx, |_, window, cx| {
                platform::show_and_focus_window(window);
                cx.activate(true);
            });
            if ok.is_ok() {
                self.adb_window_visible = true;
                if !was_visible {
                    let elapsed_us = t0.elapsed().as_micros() as u64;
                    self.last_adb_reopen_us = Some(elapsed_us);
                    let elapsed_ms = elapsed_us as f64 / 1000.0;
                    self.push_adb_log(
                        LogLevel::Info,
                        "Window",
                        format!(
                            "复用独立 ADB 窗口完成（耗时 {elapsed_ms:.2} ms / {elapsed_us} µs）"
                        ),
                    );
                    self.set_status(
                        StatusLevel::Success,
                        format!("已复用 ADB 命令中心窗口（{elapsed_ms:.2} ms）"),
                    );
                    self.notify_panels(
                        PanelMask::TOOLBAR | PanelMask::SHELL | PanelMask::STATUS,
                        cx,
                    );
                }
                return;
            }
            self.adb_window = None;
            self.adb_window_visible = false;
        }

        let app_entity = cx.entity();
        let options = platform::adb_window_options(cx);

        let app_for_close = app_entity.clone();
        let opening = cx.open_window(options, move |window, cx| {
            platform::install_accessibility_hit_test_forwarder(window);
            let close_target = app_for_close.clone();
            window.on_window_should_close(cx, move |window, cx| {
                if platform::hide_window(window) {
                    close_target.update(cx, |this, cx| {
                        this.mark_adb_window_hidden(cx);
                    });
                    false
                } else {
                    close_target.update(cx, |this, cx| {
                        this.adb_window = None;
                        this.adb_window_visible = false;
                        this.notify_panels(PanelMask::TOOLBAR | PanelMask::SHELL, cx);
                    });
                    true
                }
            });
            window.activate_window();
            cx.new(|cx| AdbWindowView::new(app_entity.clone(), window, cx))
        });

        let app_for_store = cx.entity();
        cx.spawn(async move |_, cx| {
            if let Ok(handle) = opening.await {
                app_for_store.update(cx, |this, cx| {
                    this.adb_window = Some(handle);
                    this.adb_window_visible = true;
                    this.notify_panels(PanelMask::TOOLBAR | PanelMask::SHELL, cx);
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
    fn check_device_target_online_blocks_device_scope_when_offline_or_empty() {
        let offline = DeviceInfo {
            serial: "dev-1".into(),
            state: "offline".into(),
            model: "Pixel".into(),
            abi: "arm64-v8a".into(),
            sdk_int: 34,
        };
        let online = DeviceInfo {
            serial: "dev-2".into(),
            state: "device".into(),
            ..offline.clone()
        };
        assert!(check_device_target_online(TargetScope::Host, &[], None).is_ok());
        assert!(check_device_target_online(TargetScope::Device, &[], None).is_err());
        assert!(
            check_device_target_online(TargetScope::Device, std::slice::from_ref(&offline), None)
                .is_err()
        );
        assert!(
            check_device_target_online(
                TargetScope::Device,
                &[offline.clone(), online.clone()],
                Some("dev-1")
            )
            .is_err()
        );
        assert!(
            check_device_target_online(TargetScope::Device, &[offline, online], Some("dev-2"))
                .is_ok()
        );
    }

    #[test]
    fn extract_saved_binary_path_parses_runner_confirmation_line() {
        assert_eq!(
            extract_saved_binary_path(
                "✓ 已保存二进制输出（12345 字节）：/Users/test/Downloads/adb_screen.png"
            ),
            Some(PathBuf::from("/Users/test/Downloads/adb_screen.png"))
        );
        assert_eq!(extract_saved_binary_path("plain stdout line"), None);
    }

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

        let h2_flag = Arc::new(AtomicBool::new(false));
        let gen2 = state.prepare_new_run();
        assert_ne!(gen1, gen2);
        assert!(h1_flag.load(Ordering::SeqCst));
        state.activate(gen2, "run-2".into(), FakeHandle(h2_flag.clone()));
        assert!(!h2_flag.load(Ordering::SeqCst));

        assert!(!state.is_current(gen1));
        assert!(!state.finish_if_current(gen1));
        assert!(state.is_running());
        assert!(!h2_flag.load(Ordering::SeqCst));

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
        assert_eq!(widest, Some(0));
        let (none, widest_none) = buf.filtered_rows("nonexistent_token");
        assert!(none.is_empty());
        assert_eq!(widest_none, None);
    }

    #[test]
    fn adb_form_params_max_height_adapts_across_min_default_and_large_viewports() {
        // Default 720px window must leave enough room for multi-row forms (push/install/am_start)
        assert_eq!(adb_form_params_max_height(720.0), 280.0);
        // Min 480px window must stay >= 116px (push/install unclipped) while preserving console
        assert_eq!(adb_form_params_max_height(480.0), 116.0);
        // Mid 600px window scales linearly between bounds
        assert_eq!(adb_form_params_max_height(600.0), 230.0);
        // Large/invalid viewports clamp safely
        assert_eq!(adb_form_params_max_height(1200.0), 280.0);
        assert_eq!(adb_form_params_max_height(0.0), 240.0);
        assert_eq!(adb_form_params_max_height(f32::NAN), 240.0);
    }

    #[test]
    fn pre_run_hint_emits_device_confirm_guidance_for_install_commands_only() {
        for cmd in ["install", "install-multiple", "install-multi-package"] {
            let args = vec!["-s".into(), "DEV1".into(), cmd.into(), "/tmp/a.apk".into()];
            let hint = pre_run_hint(&args).expect("expected install hint");
            assert!(hint.contains("手机端确认"));
        }
        assert!(pre_run_hint(&["-s".into(), "DEV1".into(), "push".into()]).is_none());
        assert!(pre_run_hint(&["devices".into(), "-l".into()]).is_none());
    }

    #[test]
    fn build_form_execution_clears_target_serial_for_reconnect_offline() {
        let reconnect = inspector_adb::find_command("reconnect").unwrap();
        let mut vals = inspector_adb::default_params_for(reconnect, None);
        vals.insert("mode".into(), "offline".into());
        let exec = build_form_execution(reconnect, &vals, &[], Some("DEV1".into())).unwrap();
        assert_eq!(exec.args, vec!["reconnect", "offline"]);
        assert_eq!(exec.target_serial, None);
        assert_eq!(exec.display_cmd, "adb reconnect offline");
    }
}
