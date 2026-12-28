mod catalog_pane;
mod runner_pane;

use crate::state::{AdbHistoryEntry, InspectorApp};
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassThemeMode, macos_traffic_light_gutter};
use crate::views::{action_btn, popover_surface};
use gpui::{
    Anchor, AnyElement, AppContext as _, ClipboardItem, Context, Entity, FontWeight,
    InteractiveElement, IntoElement, MouseButton, ParentElement, PathPromptOptions, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    Window, WindowControlArea, div, point, px,
};
use gpui_component::input::{InputEvent, InputState};
use inspector_adb::{
    AdbCategory, AdbCommandHandle, AdbCommandSpec, AdbRunEvent, CommandOutputMode, DangerLevel,
    DeviceInfo, OutputLine, OutputStreamKind, ParamKind, TargetScope, build_command_args,
    default_params_for, find_command, format_command_preview, is_raw_command_destructive,
    open_interactive_shell_in_terminal, parse_raw_adb_input, raw_command_refreshes_devices,
    spawn_adb_binary_capture, spawn_adb_command, strip_leading_serial,
};
use inspector_source::AdbFavoriteCommand;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub(super) const MAX_OUTPUT_LINES: usize = 5_000;
pub(super) const MAX_OUTPUT_BYTES: usize = 512 * 1024;
static NEXT_HISTORY_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TargetOverride {
    FollowMain,
    Global,
    Explicit(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BottomTab {
    Output,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CatalogTab {
    Featured,
    Favorites,
    Category(AdbCategory),
}

#[derive(Debug, Clone)]
pub(super) struct PendingExecution {
    pub title: String,
    pub args: Vec<String>,
    pub raw_args: String,
    pub display_cmd: String,
    pub target_serial: Option<String>,
    pub binary_save_dir: Option<PathBuf>,
    pub refreshes_devices: bool,
    pub danger_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ObservedAppState {
    devices_sig: Vec<(String, String)>,
    selected_device_idx: Option<usize>,
    active_package: Option<String>,
    glass_theme: GlassThemeMode,
    adb_favorites_version: u64,
    adb_history_version: u64,
}

impl ObservedAppState {
    fn from_app(app: &InspectorApp) -> Self {
        Self {
            devices_sig: app
                .devices
                .iter()
                .map(|d| (d.serial.clone(), d.state.clone()))
                .collect(),
            selected_device_idx: app.selected_device_idx,
            active_package: app.active_package_name(),
            glass_theme: app.glass_theme,
            adb_favorites_version: app.adb_favorites_version,
            adb_history_version: app.adb_history_version,
        }
    }
}

pub(super) struct AppContextSnapshot {
    pub p: GlassPalette,
    pub devices: Vec<DeviceInfo>,
    pub main_serial: Option<String>,
    pub active_package: Option<String>,
    pub favorites: Vec<AdbFavoriteCommand>,
    pub favorite_cmd_ids: Vec<String>,
    pub history: Vec<AdbHistoryEntry>,
}

pub struct AdbWindowView {
    pub(super) app: Entity<InspectorApp>,
    _app_obs: Subscription,
    observed_app: ObservedAppState,

    pub(super) target_override: TargetOverride,
    pub(super) show_device_menu: bool,

    pub(super) catalog_tab: CatalogTab,
    pub(super) search_input: Entity<InputState>,
    _search_sub: Subscription,
    pub(super) search_text: String,

    pub(super) raw_input: Entity<InputState>,
    _raw_sub: Subscription,
    pub(super) raw_text: String,

    pub(super) selected_cmd_id: &'static str,
    pub(super) param_values: HashMap<String, String>,
    pub(super) param_inputs: HashMap<String, (Entity<InputState>, Subscription)>,

    pub(super) pending_danger: Option<PendingExecution>,
    pub(super) running_handle: Option<AdbCommandHandle>,
    pub(super) running_title: Option<String>,
    pub(super) running_started: Option<Instant>,

    pub(super) output_lines: VecDeque<OutputLine>,
    pub(super) output_bytes: usize,
    pub(super) output_truncated: bool,
    pub(super) output_rows_cache: Arc<Vec<OutputLine>>,
    pub(super) output_widest_idx: Option<usize>,
    pub(super) output_cache_dirty: bool,
    pub(super) output_scroll: UniformListScrollHandle,
    pub(super) pending_scroll_bottom: bool,

    pub(super) bottom_tab: BottomTab,
    pub(super) last_status_badge: String,
    pub(super) toast_text: Option<String>,
}

impl AdbWindowView {
    pub fn new(app: Entity<InspectorApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_observed = ObservedAppState::from_app(app.read(cx));
        let active_pkg = initial_observed.active_package.clone();

        let app_obs = cx.observe(&app, |this, app, cx| {
            let next = ObservedAppState::from_app(app.read(cx));
            if next != this.observed_app {
                this.observed_app = next;
                cx.notify();
            }
        });

        let search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder("搜索全部 66 条命令（跨章检索）..."));
        let search_sub = cx.subscribe(&search_input, |this, inp, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_text = inp.read(cx).value().to_string();
                cx.notify();
            }
        });

        let raw_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("直接输入任意 adb 子命令与参数（如 shell dumpsys activity top）...")
        });
        let raw_sub = cx.subscribe_in(
            &raw_input,
            window,
            |this, inp, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.raw_text = inp.read(cx).value().to_string();
                    this.pending_danger = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.raw_text = inp.read(cx).value().to_string();
                    if !this.raw_text.trim().is_empty() {
                        this.request_run_raw(None, true, None, window, cx);
                    }
                }
                _ => {}
            },
        );

        let initial_cmd_id = "devices";
        let mut view = Self {
            app,
            _app_obs: app_obs,
            observed_app: initial_observed,
            target_override: TargetOverride::FollowMain,
            show_device_menu: false,
            catalog_tab: CatalogTab::Featured,
            search_input,
            _search_sub: search_sub,
            search_text: String::new(),
            raw_input,
            _raw_sub: raw_sub,
            raw_text: String::new(),
            selected_cmd_id: initial_cmd_id,
            param_values: HashMap::new(),
            param_inputs: HashMap::new(),
            pending_danger: None,
            running_handle: None,
            running_title: None,
            running_started: None,
            output_lines: VecDeque::from([OutputLine {
                stream: OutputStreamKind::System,
                text: "ADB 命令中心已就绪：支持官方全量 adb 子命令、高频 shell 调试命令与任意原始命令行。"
                    .to_string(),
            }]),
            output_bytes: 0,
            output_truncated: false,
            output_rows_cache: Arc::new(Vec::new()),
            output_widest_idx: None,
            output_cache_dirty: true,
            output_scroll: UniformListScrollHandle::new(),
            pending_scroll_bottom: false,
            bottom_tab: BottomTab::Output,
            last_status_badge: "就绪".to_string(),
            toast_text: None,
        };
        view.select_command(initial_cmd_id, active_pkg.as_deref(), window, cx);
        view
    }

    pub(super) fn app_snapshot(&self, cx: &Context<Self>) -> AppContextSnapshot {
        let app_ref = self.app.read(cx);
        AppContextSnapshot {
            p: app_ref.palette(),
            devices: app_ref.devices.clone(),
            main_serial: app_ref.active_device_serial(),
            active_package: app_ref.active_package_name(),
            favorites: app_ref.source_config.adb_favorites.clone(),
            favorite_cmd_ids: app_ref.source_config.adb_favorite_cmd_ids.clone(),
            history: app_ref.adb_history.iter().cloned().collect(),
        }
    }

    pub(super) fn effective_serial(&self, snap: &AppContextSnapshot) -> Option<String> {
        match &self.target_override {
            TargetOverride::FollowMain => snap.main_serial.clone(),
            TargetOverride::Global => None,
            TargetOverride::Explicit(s) => Some(s.clone()),
        }
    }

    pub(super) fn current_spec(&self) -> &'static AdbCommandSpec {
        find_command(self.selected_cmd_id).unwrap_or_else(|| &inspector_adb::all_commands()[0])
    }

    pub(super) fn select_command(
        &mut self,
        cmd_id: &'static str,
        active_package: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_cmd_id = cmd_id;
        self.pending_danger = None;
        self.toast_text = None;
        let spec = self.current_spec();
        self.param_values = default_params_for(spec, active_package);
        self.param_inputs.clear();

        for p in spec.params {
            if matches!(p.kind, ParamKind::Flag { .. } | ParamKind::Choice { .. }) {
                continue;
            }
            let init_val = self.param_values.get(p.key).cloned().unwrap_or_default();
            let placeholder = p.placeholder.to_string();
            let input = cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(placeholder);
                if !init_val.is_empty() {
                    state.set_value(init_val, window, cx);
                }
                state
            });
            let key = p.key.to_string();
            let sub = cx.subscribe(&input, move |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.param_values
                        .insert(key.clone(), inp.read(cx).value().to_string());
                    this.pending_danger = None;
                    cx.notify();
                }
            });
            self.param_inputs.insert(p.key.to_string(), (input, sub));
        }
        cx.notify();
    }

    pub(super) fn set_param_value(
        &mut self,
        key: &str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.param_values.insert(key.to_string(), value.clone());
        if let Some((input, _)) = self.param_inputs.get(key) {
            input.update(cx, |inp, cx| inp.set_value(value, window, cx));
        }
        self.pending_danger = None;
        cx.notify();
    }

    pub(super) fn pick_path_for_param(
        &mut self,
        key: String,
        directories: bool,
        multiple: bool,
        prompt: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && !paths.is_empty()
            {
                let formatted = if multiple {
                    paths
                        .iter()
                        .map(|p| {
                            let s = p.display().to_string();
                            if s.contains(' ') { format!("'{s}'") } else { s }
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    paths[0].display().to_string()
                };
                let _ = this.update_in(cx, |this, window, cx| {
                    this.set_param_value(&key, formatted, window, cx);
                });
            }
        })
        .detach();
    }

    pub(super) fn switch_catalog_tab(
        &mut self,
        tab: CatalogTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.catalog_tab = tab;
        if !self.search_text.is_empty() {
            self.search_text.clear();
            self.search_input
                .update(cx, |inp, cx| inp.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    pub(super) fn toggle_catalog_favorite(&mut self, cmd_id: &'static str, cx: &mut Context<Self>) {
        let added = self
            .app
            .update(cx, |app, cx| app.toggle_adb_catalog_favorite(cmd_id, cx));
        self.toast_text = Some(if added {
            "★ 已收藏到 config.json".to_string()
        } else {
            "☆ 已取消收藏".to_string()
        });
        cx.notify();
    }

    pub(super) fn fill_raw_input(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.raw_text = text.clone();
        self.raw_input
            .update(cx, |inp, cx| inp.set_value(text, window, cx));
        self.pending_danger = None;
        cx.notify();
    }

    pub(super) fn request_run_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snap = self.app_snapshot(cx);
        let serial = self.effective_serial(&snap);
        let spec = self.current_spec();

        let args = match build_command_args(spec, &self.param_values, serial.as_deref()) {
            Ok(a) => a,
            Err(msg) => {
                self.toast_text = Some(format!("⚠ {msg}"));
                cx.notify();
                return;
            }
        };

        let binary_save_dir = match spec.output_mode {
            CommandOutputMode::BinaryToFileParam { param_key } => self
                .param_values
                .get(param_key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            CommandOutputMode::TextStream => None,
        };

        let display_cmd = format_command_preview(&args);
        let raw_args = strip_leading_serial(&args);
        let exec = PendingExecution {
            title: spec.title.to_string(),
            args,
            raw_args,
            display_cmd,
            target_serial: if spec.scope == TargetScope::Host {
                None
            } else {
                serial
            },
            binary_save_dir,
            refreshes_devices: spec.refreshes_devices,
            danger_reason: (spec.danger == DangerLevel::Destructive)
                .then(|| spec.summary.to_string()),
        };

        if exec.danger_reason.is_some() {
            self.pending_danger = Some(exec);
            cx.notify();
        } else {
            self.execute_now(exec, window, cx);
        }
    }

    pub(super) fn request_run_raw(
        &mut self,
        raw_override: Option<String>,
        device_scoped: bool,
        title_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snap = self.app_snapshot(cx);
        let serial = if device_scoped {
            self.effective_serial(&snap)
        } else {
            None
        };
        let raw = raw_override.unwrap_or_else(|| self.raw_text.clone());
        let args = match parse_raw_adb_input(&raw, serial.as_deref()) {
            Ok(a) => a,
            Err(msg) => {
                self.toast_text = Some(format!("⚠ {msg}"));
                cx.notify();
                return;
            }
        };

        let display_cmd = format_command_preview(&args);
        let raw_args = strip_leading_serial(&args);
        let destructive = is_raw_command_destructive(&args);
        let refreshes_devices = raw_command_refreshes_devices(&args);

        let exec = PendingExecution {
            title: title_override.unwrap_or_else(|| "原始 ADB 命令".to_string()),
            args,
            raw_args,
            display_cmd,
            target_serial: serial,
            binary_save_dir: None,
            refreshes_devices,
            danger_reason: destructive.then(|| {
                "检测到破坏性/中断连接命令（如 reboot、uninstall、pm clear、kill-server、remount、rm -rf 等），请确认后执行。"
                    .to_string()
            }),
        };

        if exec.danger_reason.is_some() {
            self.pending_danger = Some(exec);
            cx.notify();
        } else {
            self.execute_now(exec, window, cx);
        }
    }

    pub(super) fn confirm_pending_danger(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(exec) = self.pending_danger.take() {
            self.execute_now(exec, window, cx);
        }
    }

    pub(super) fn stop_running(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.running_handle.as_ref() {
            handle.cancel();
            self.last_status_badge = "正在中止…".to_string();
            cx.notify();
        }
    }

    pub(super) fn execute_now(
        &mut self,
        exec: PendingExecution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(prev) = self.running_handle.take() {
            prev.cancel();
        }
        self.pending_danger = None;
        self.toast_text = None;
        self.bottom_tab = BottomTab::Output;
        self.clear_output();
        self.append_output_line(OutputLine {
            stream: OutputStreamKind::System,
            text: format!("$ {}", exec.display_cmd),
        });

        let (tx, rx) = async_channel::bounded::<AdbRunEvent>(128);
        let on_event = move |ev: AdbRunEvent| {
            let _ = tx.send_blocking(ev);
        };

        let spawn_res = if let Some(save_dir) = exec.binary_save_dir.clone() {
            spawn_adb_binary_capture(exec.args.clone(), save_dir, "adb_screen", "png", on_event)
        } else {
            spawn_adb_command(exec.args.clone(), on_event)
        };

        let handle = match spawn_res {
            Ok(h) => h,
            Err(e) => {
                self.append_output_line(OutputLine {
                    stream: OutputStreamKind::Stderr,
                    text: format!("启动失败：{e}"),
                });
                self.last_status_badge = "启动失败".to_string();
                cx.notify();
                return;
            }
        };

        self.running_handle = Some(handle);
        self.running_title = Some(exec.title.clone());
        self.running_started = Some(Instant::now());
        self.last_status_badge = "运行中…".to_string();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let is_done = matches!(ev, AdbRunEvent::Finished { .. });
                let updated = this.update_in(cx, |this, window, cx| match ev {
                    AdbRunEvent::Lines(batch) => {
                        for line in batch {
                            this.append_output_line(line);
                        }
                        this.pending_scroll_bottom = true;
                        cx.notify();
                    }
                    AdbRunEvent::Finished {
                        exit_code,
                        cancelled,
                        duration_ms,
                        error,
                    } => {
                        this.running_handle = None;
                        this.running_title = None;
                        this.running_started = None;

                        if let Some(err) = error {
                            this.append_output_line(OutputLine {
                                stream: OutputStreamKind::Stderr,
                                text: format!("[error] {err}"),
                            });
                        }
                        if cancelled {
                            this.append_output_line(OutputLine {
                                stream: OutputStreamKind::System,
                                text: format!("[system] 已手动中止（耗时 {duration_ms} ms）"),
                            });
                            this.last_status_badge = format!("已中止 · {duration_ms} ms");
                        } else {
                            let code = exit_code.unwrap_or(-1);
                            this.append_output_line(OutputLine {
                                stream: OutputStreamKind::System,
                                text: format!("[system] 执行完成 · exit {code} · {duration_ms} ms"),
                            });
                            this.last_status_badge = format!("exit {code} · {duration_ms} ms");
                        }
                        this.pending_scroll_bottom = true;

                        let output_preview = this
                            .output_lines
                            .iter()
                            .map(|l| l.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        let entry = AdbHistoryEntry {
                            id: NEXT_HISTORY_ID.fetch_add(1, Ordering::Relaxed),
                            title: exec.title.clone(),
                            display_cmd: exec.display_cmd.clone(),
                            raw_args: exec.raw_args.clone(),
                            target_serial: exec.target_serial.clone(),
                            exit_code,
                            cancelled,
                            duration_ms,
                            output_preview,
                            truncated: this.output_truncated,
                        };
                        let refreshes = exec.refreshes_devices && !cancelled;
                        this.app.update(cx, |app, cx| {
                            app.record_adb_history(entry, cx);
                            if refreshes && !app.is_busy() {
                                app.refresh_devices(window, cx);
                            }
                        });
                        cx.notify();
                    }
                });
                if is_done || updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn clear_output(&mut self) {
        self.output_lines.clear();
        self.output_bytes = 0;
        self.output_truncated = false;
        self.output_rows_cache = Arc::new(Vec::new());
        self.output_widest_idx = None;
        self.output_cache_dirty = false;
        self.output_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.0), px(0.0)));
    }

    pub(super) fn ensure_output_cache(&mut self) {
        if !self.output_cache_dirty {
            return;
        }
        let rows: Vec<OutputLine> = self.output_lines.iter().cloned().collect();
        self.output_widest_idx = widest_output_line_index(&rows);
        self.output_rows_cache = Arc::new(rows);
        self.output_cache_dirty = false;
    }

    pub(super) fn append_output_line(&mut self, line: OutputLine) {
        self.output_bytes = self.output_bytes.saturating_add(line.text.len());
        self.output_lines.push_back(line);
        while self.output_lines.len() > MAX_OUTPUT_LINES
            || (self.output_lines.len() > 1 && self.output_bytes > MAX_OUTPUT_BYTES)
        {
            if let Some(evicted) = self.output_lines.pop_front() {
                self.output_bytes = self.output_bytes.saturating_sub(evicted.text.len());
                self.output_truncated = true;
            }
        }
        self.output_cache_dirty = true;
    }

    pub(super) fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast_text = Some(format!("✓ 已复制{label}到剪贴板"));
        cx.notify();
    }

    pub(super) fn save_raw_as_favorite(&mut self, cx: &mut Context<Self>) {
        let raw = self.raw_text.trim().to_string();
        if raw.is_empty() {
            self.toast_text = Some("⚠ 请先在原始命令栏输入要收藏的命令".to_string());
            cx.notify();
            return;
        }
        let cleaned = raw.strip_prefix("adb ").unwrap_or(&raw).trim().to_string();
        if cleaned.is_empty() {
            return;
        }
        let title: String = cleaned.chars().take(32).collect();
        let id = format!(
            "fav-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        let device_scoped = !matches!(self.target_override, TargetOverride::Global);
        let fav = AdbFavoriteCommand {
            id,
            title,
            raw_args: cleaned,
            device_scoped,
        };
        self.app.update(cx, |app, cx| {
            app.add_adb_favorite(fav, cx);
        });
        self.toast_text = Some("★ 已收藏到 config.json".to_string());
        cx.notify();
    }

    pub(super) fn launch_interactive_terminal(&mut self, cx: &mut Context<Self>) {
        let snap = self.app_snapshot(cx);
        let serial = self.effective_serial(&snap);
        match open_interactive_shell_in_terminal(serial.as_deref()) {
            Ok(()) => {
                self.toast_text = Some("✓ 已在系统终端打开交互式 adb shell".to_string());
            }
            Err(e) => {
                self.toast_text = Some(format!("⚠ 打开系统终端失败：{e}"));
            }
        }
        cx.notify();
    }

    fn render_header_bar(&self, snap: &AppContextSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let p = snap.p;
        let current_serial = self.effective_serial(snap);
        let device_btn_label = match &self.target_override {
            TargetOverride::FollowMain => match &current_serial {
                Some(s) => format!("跟随设备 · {s} ▾"),
                None => "跟随设备 · 无在线设备 ▾".to_string(),
            },
            TargetOverride::Global => "全局（不加 -s） ▾".to_string(),
            TargetOverride::Explicit(s) => format!("指定 · {s} ▾"),
        };
        let was_open = self.show_device_menu;
        let devices_for_menu = snap.devices.clone();

        let device_switcher = div()
            .relative()
            .child(
                div()
                    .id("adb-win-device-picker")
                    .role(Role::Button)
                    .accessibility_id("adb-win-device-picker")
                    .aria_label(device_btn_label.clone())
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(p.accent_soft_bg)
                    .border_1()
                    .border_color(p.accent_soft_border)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.accent_text)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if this.show_device_menu == was_open {
                                this.show_device_menu = !was_open;
                                cx.notify();
                            }
                        }),
                    )
                    .child(device_btn_label),
            )
            .children(self.show_device_menu.then(|| {
                let menu = div()
                    .id("popover-adb-device-picker")
                    .role(Role::Dialog)
                    .w(px(280.0))
                    .max_h(px(300.0))
                    .overflow_y_scroll()
                    .p_1p5()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(self.device_menu_item(
                        p,
                        "adb-dev-follow",
                        "跟随主窗口当前设备".into(),
                        self.target_override == TargetOverride::FollowMain,
                        TargetOverride::FollowMain,
                        cx,
                    ))
                    .child(self.device_menu_item(
                        p,
                        "adb-dev-global",
                        "全局 / 不注入 -s".into(),
                        self.target_override == TargetOverride::Global,
                        TargetOverride::Global,
                        cx,
                    ))
                    .children(devices_for_menu.into_iter().enumerate().map(|(i, dev)| {
                        let serial = dev.serial.clone();
                        let active = matches!(&self.target_override, TargetOverride::Explicit(s) if s == &serial);
                        self.device_menu_item(
                            p,
                            SharedString::from(format!("adb-dev-item-{i}")),
                            dev.display_label(),
                            active,
                            TargetOverride::Explicit(serial),
                            cx,
                        )
                    }));
                div().absolute().left_0().top_full().child(popover_surface(
                    p,
                    Anchor::TopLeft,
                    point(px(0.0), px(6.0)),
                    menu,
                    cx.listener(|this, _, _, cx| {
                        this.show_device_menu = false;
                        cx.notify();
                    }),
                ))
            }));

        div()
            .w_full()
            .px_4()
            .py_2p5()
            .bg(p.chrome_bar_bg)
            .border_b_1()
            .border_color(p.border_hairline)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(macos_traffic_light_gutter()))
                    .child(
                        div()
                            .id("adb-window-title")
                            .role(Role::Heading)
                            .accessibility_id("adb-window-title")
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text_primary)
                            .child("ADB 命令中心"),
                    )
                    .child(device_switcher)
                    .children(snap.active_package.as_ref().map(|pkg| {
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(p.subcard_bg)
                            .border_1()
                            .border_color(p.border_hairline)
                            .text_xs()
                            .font_family("Menlo")
                            .text_color(p.text_secondary)
                            .child(format!("pkg: {pkg}"))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(action_btn(
                        p,
                        "btn-adb-open-terminal",
                        "⌘ 交互式终端",
                        GlassBtnKind::Secondary,
                        true,
                        cx.listener(|this, _, _, cx| this.launch_interactive_terminal(cx)),
                    ))
                    .child(action_btn(
                        p,
                        "btn-adb-rescan-devices",
                        "刷新设备",
                        GlassBtnKind::Secondary,
                        true,
                        cx.listener(|this, _, window, cx| {
                            this.app.update(cx, |app, cx| {
                                if !app.is_busy() {
                                    app.refresh_devices(window, cx);
                                }
                            });
                        }),
                    )),
            )
            .into_any_element()
    }

    fn device_menu_item(
        &self,
        p: GlassPalette,
        id: impl Into<SharedString>,
        label: String,
        active: bool,
        target: TargetOverride,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id.into())
            .px_2p5()
            .py_1p5()
            .rounded(px(8.0))
            .bg(if active {
                p.accent_soft_bg
            } else {
                gpui::rgba(0x00000000)
            })
            .text_color(if active {
                p.accent_text
            } else {
                p.text_primary
            })
            .hover(move |s| s.bg(p.row_hover_bg))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.target_override = target.clone();
                this.show_device_menu = false;
                this.pending_danger = None;
                cx.notify();
            }))
            .child(label)
            .into_any_element()
    }
}

impl Drop for AdbWindowView {
    fn drop(&mut self) {
        if let Some(handle) = self.running_handle.take() {
            handle.cancel();
        }
    }
}

impl Render for AdbWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.app_snapshot(cx);
        let p = snap.p;

        div()
            .size_full()
            .bg(p.window_backdrop())
            .text_color(p.text_primary)
            .flex()
            .flex_col()
            .child(self.render_header_bar(&snap, cx))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_3()
                    .flex()
                    .gap_3()
                    .child(self.render_catalog_pane(&snap, cx))
                    .child(self.render_runner_pane(&snap, cx)),
            )
    }
}

pub(super) fn widest_output_line_index(lines: &[OutputLine]) -> Option<usize> {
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
}
