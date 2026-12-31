mod catalog_pane;
mod header_bar;
mod runner_pane;

use crate::state::{
    AdbHistoryEntry, AdbOutputBuffer, AdbRunState, InspectorApp, default_downloads_dir,
};
use crate::views::action_btn;
use crate::views::glass_chrome::{TOAST_AUTO_DISMISS, ToastState, ToastTone, window_status_bar};
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassThemeMode};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, PathPromptOptions, Render, Role,
    StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle, Window, div, point,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::resizable::{h_resizable, resizable_panel};
use inspector_adb::{
    AdbCategory, AdbCommandSpec, AdbRunEvent, CommandOutputMode, DangerLevel, DeviceInfo,
    OutputLine, OutputStreamKind, ParamKind, TargetScope, build_command_args, default_params_for,
    find_command, format_command_preview, is_raw_command_destructive,
    open_interactive_shell_in_terminal, parse_raw_adb_input, raw_command_refreshes_devices,
    spawn_adb_binary_capture, spawn_adb_command, strip_leading_serial,
};
use inspector_source::AdbFavoriteCommand;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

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
    pub glass_theme: GlassThemeMode,
    pub devices: Vec<DeviceInfo>,
    pub main_serial: Option<String>,
    pub active_package: Option<String>,
    pub favorites: Vec<AdbFavoriteCommand>,
    pub favorite_cmd_ids: Vec<String>,
    pub history: Vec<Arc<AdbHistoryEntry>>,
}

fn extract_saved_binary_path(line: &str) -> Option<PathBuf> {
    if line.starts_with("✓ 已保存二进制输出") {
        let (_, path_part) = line.rsplit_once("）：")?;
        let trimmed = path_part.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    None
}

fn check_device_target_online(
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

pub struct AdbWindowView {
    pub(super) app: Entity<InspectorApp>,
    _app_obs: Subscription,
    observed_app: ObservedAppState,
    focus_handle: FocusHandle,

    pub(super) target_override: TargetOverride,
    pub(super) show_device_menu: bool,

    pub(super) catalog_tab: CatalogTab,
    pub(super) search_input: Entity<InputState>,
    _search_sub: Subscription,
    pub(super) search_text: String,

    pub(super) raw_input: Entity<InputState>,
    _raw_sub: Subscription,
    pub(super) raw_text: String,

    pub(super) console_filter_input: Entity<InputState>,
    _console_filter_sub: Subscription,
    pub(super) console_filter_text: String,

    pub(super) selected_cmd_id: &'static str,
    pub(super) param_values: HashMap<String, String>,
    pub(super) param_inputs: HashMap<String, (Entity<InputState>, Subscription)>,

    pub(super) pending_danger: Option<PendingExecution>,
    pub(super) run_state: AdbRunState,
    pub(super) last_saved_file: Option<PathBuf>,

    pub(super) output: AdbOutputBuffer,
    pub(super) output_scroll: UniformListScrollHandle,
    pub(super) pending_scroll_bottom: bool,

    pub(super) bottom_tab: BottomTab,
    pub(super) last_status_badge: String,
    pub(super) toast: ToastState,
}

impl Focusable for AdbWindowView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AdbWindowView {
    pub fn new(app: Entity<InspectorApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_observed = ObservedAppState::from_app(app.read(cx));
        let active_pkg = initial_observed.active_package.clone();
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let app_obs = cx.observe(&app, |this, app, cx| {
            let next = ObservedAppState::from_app(app.read(cx));
            if next != this.observed_app {
                this.observed_app = next;
                cx.notify();
            }
        });

        let search_placeholder = format!(
            "搜索全部 {} 条命令（跨章检索）...",
            inspector_adb::all_commands().len()
        );
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_placeholder));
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

        let console_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("过滤输出关键词..."));
        let console_filter_sub =
            cx.subscribe(&console_filter_input, |this, inp, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.console_filter_text = inp.read(cx).value().to_string();
                    cx.notify();
                }
            });

        let initial_cmd_id = "devices";
        let mut view = Self {
            app,
            _app_obs: app_obs,
            observed_app: initial_observed,
            focus_handle,
            target_override: TargetOverride::FollowMain,
            show_device_menu: false,
            catalog_tab: CatalogTab::Featured,
            search_input,
            _search_sub: search_sub,
            search_text: String::new(),
            raw_input,
            _raw_sub: raw_sub,
            raw_text: String::new(),
            console_filter_input,
            _console_filter_sub: console_filter_sub,
            console_filter_text: String::new(),
            selected_cmd_id: initial_cmd_id,
            param_values: HashMap::new(),
            param_inputs: HashMap::new(),
            pending_danger: None,
            run_state: AdbRunState::default(),
            last_saved_file: None,
            output: AdbOutputBuffer::with_initial(OutputLine {
                stream: OutputStreamKind::System,
                text: "ADB 命令中心已就绪：支持官方全量 adb 子命令、高频 shell 调试命令与任意原始命令行。"
                    .to_string(),
            }),
            output_scroll: UniformListScrollHandle::new(),
            pending_scroll_bottom: false,
            bottom_tab: BottomTab::Output,
            last_status_badge: "就绪".to_string(),
            toast: ToastState::default(),
        };
        view.select_command(initial_cmd_id, active_pkg.as_deref(), window, cx);
        view
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let primary = ev.keystroke.modifiers.platform || ev.keystroke.modifiers.control;
        if primary && key.eq_ignore_ascii_case("f") {
            self.search_input
                .update(cx, |inp, cx| inp.focus(window, cx));
            cx.stop_propagation();
            return;
        }
        if primary && key.eq_ignore_ascii_case("w") {
            self.app.update(cx, |app, cx| {
                app.adb_window = None;
                cx.notify();
            });
            window.remove_window();
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.show_device_menu {
                self.show_device_menu = false;
                cx.notify();
            } else if self.pending_danger.is_some() {
                self.pending_danger = None;
                cx.notify();
            } else if !self.console_filter_text.is_empty() {
                self.console_filter_text.clear();
                self.console_filter_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                window.focus(&self.focus_handle, cx);
                cx.notify();
            } else if !self.search_text.is_empty() {
                self.search_text.clear();
                self.search_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                window.focus(&self.focus_handle, cx);
                cx.notify();
            } else {
                window.focus(&self.focus_handle, cx);
            }
            cx.stop_propagation();
        }
    }

    pub(super) fn show_toast(
        &mut self,
        msg: impl Into<String>,
        tone: ToastTone,
        cx: &mut Context<Self>,
    ) {
        let gen_id = self.toast.show(msg, tone);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_AUTO_DISMISS).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast.dismiss_if_current(gen_id) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn app_snapshot(&self, cx: &Context<Self>) -> AppContextSnapshot {
        let app_ref = self.app.read(cx);
        AppContextSnapshot {
            p: app_ref.palette(),
            glass_theme: app_ref.glass_theme,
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
        self.toast.clear();
        let spec = self.current_spec();
        self.param_values = default_params_for(spec, active_package);
        if let CommandOutputMode::BinaryToFileParam { param_key } = spec.output_mode
            && self
                .param_values
                .get(param_key)
                .is_none_or(|v| v.trim().is_empty())
        {
            self.param_values.insert(
                param_key.to_string(),
                default_downloads_dir().display().to_string(),
            );
        }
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
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, inp, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        this.param_values
                            .insert(key.clone(), inp.read(cx).value().to_string());
                        this.pending_danger = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.param_values
                            .insert(key.clone(), inp.read(cx).value().to_string());
                        this.request_run_form(window, cx);
                    }
                    _ => {}
                },
            );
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
        self.show_toast(
            if added {
                "已收藏到 config.json"
            } else {
                "已取消收藏"
            },
            ToastTone::Success,
            cx,
        );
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
        if let Err(msg) = check_device_target_online(spec.scope, &snap.devices, serial.as_deref()) {
            self.show_toast(msg, ToastTone::Warn, cx);
            return;
        }

        let args = match build_command_args(spec, &self.param_values, serial.as_deref()) {
            Ok(a) => a,
            Err(msg) => {
                self.show_toast(msg, ToastTone::Warn, cx);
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
        self.request_run_raw_with_binary(
            raw_override,
            device_scoped,
            title_override,
            None,
            window,
            cx,
        );
    }

    pub(super) fn rerun_history_entry(
        &mut self,
        entry: &AdbHistoryEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request_run_raw_with_binary(
            Some(entry.raw_args.clone()),
            entry.target_serial.is_some(),
            Some(entry.title.clone()),
            entry.binary_save_dir.clone(),
            window,
            cx,
        );
    }

    fn request_run_raw_with_binary(
        &mut self,
        raw_override: Option<String>,
        device_scoped: bool,
        title_override: Option<String>,
        binary_save_dir: Option<PathBuf>,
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
                self.show_toast(msg, ToastTone::Warn, cx);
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
            binary_save_dir,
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
        if self.run_state.cancel_active() {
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
        let run_gen = self.run_state.prepare_new_run();
        self.pending_danger = None;
        self.last_saved_file = None;
        self.toast.clear();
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

        self.run_state.activate(run_gen, exec.title.clone(), handle);
        self.last_status_badge = "运行中…".to_string();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let is_done = matches!(ev, AdbRunEvent::Finished { .. });
                let updated = this.update_in(cx, |this, _window, cx| match ev {
                    AdbRunEvent::Lines(batch) => {
                        if !this.run_state.is_current(run_gen) {
                            return;
                        }
                        for line in batch {
                            if let Some(saved) = extract_saved_binary_path(&line.text) {
                                this.last_saved_file = Some(saved);
                            }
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
                        if !this.run_state.finish_if_current(run_gen) {
                            return;
                        }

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

                        let output_preview = this.output.join_text();
                        let entry = AdbHistoryEntry {
                            id: NEXT_HISTORY_ID.fetch_add(1, Ordering::Relaxed),
                            title: exec.title.clone(),
                            display_cmd: exec.display_cmd.clone(),
                            raw_args: exec.raw_args.clone(),
                            target_serial: exec.target_serial.clone(),
                            binary_save_dir: exec.binary_save_dir.clone(),
                            exit_code,
                            cancelled,
                            duration_ms,
                            output_preview,
                            truncated: this.output.is_truncated(),
                        };
                        let refreshes = exec.refreshes_devices && !cancelled;
                        this.app.update(cx, |app, cx| {
                            app.record_adb_history(entry, cx);
                            if refreshes && !app.is_busy() {
                                app.refresh_devices(cx);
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
        self.output.clear();
        self.output_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.0), px(0.0)));
    }

    pub(super) fn append_output_line(&mut self, line: OutputLine) {
        self.output.push_line(line);
    }

    pub(super) fn copy_text(&mut self, text: String, label: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(format!("已复制{label}到剪贴板"), ToastTone::Success, cx);
    }

    pub(super) fn save_raw_as_favorite(&mut self, cx: &mut Context<Self>) {
        let raw = self.raw_text.trim().to_string();
        if raw.is_empty() {
            self.show_toast("请先在原始命令栏输入要收藏的命令", ToastTone::Warn, cx);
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
        self.show_toast("已收藏到 config.json", ToastTone::Success, cx);
    }

    pub(super) fn launch_interactive_terminal(&mut self, cx: &mut Context<Self>) {
        let snap = self.app_snapshot(cx);
        let serial = self.effective_serial(&snap);
        self.show_toast("正在打开系统终端…", ToastTone::Info, cx);
        let task = cx
            .background_executor()
            .spawn(async move { open_interactive_shell_in_terminal(serial.as_deref()) });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(()) => {
                    this.show_toast("已在系统终端打开交互式 adb shell", ToastTone::Success, cx)
                }
                Err(e) => this.show_toast(format!("打开系统终端失败：{e}"), ToastTone::Error, cx),
            });
        })
        .detach();
    }
}

impl Drop for AdbWindowView {
    fn drop(&mut self) {
        self.run_state.cancel_on_drop();
    }
}

impl Render for AdbWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = self.app_snapshot(cx);
        let p = snap.p;
        let toast_label = self
            .toast
            .text()
            .unwrap_or("选择目录命令配置参数执行，或直接在原始命令栏输入任意 adb 命令")
            .to_string();
        let toast_color = if self.toast.text().is_some() {
            self.toast.tone().text_color(p)
        } else {
            p.text_secondary
        };
        let status_summary = format!(
            "{} · 历史 {} 条",
            self.last_status_badge,
            snap.history.len()
        );

        let reveal_btn = self.last_saved_file.clone().map(|saved_path| {
            action_btn(
                p,
                "btn-adb-reveal-file",
                "在 Finder 中显示",
                GlassBtnKind::TintBlue,
                true,
                cx.listener(move |_, _, _, cx| {
                    cx.reveal_path(&saved_path);
                }),
            )
        });

        div()
            .id("adb-window-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .bg(p.window_backdrop())
            .text_color(p.text_primary)
            .flex()
            .flex_col()
            .child(self.render_header_bar(&snap, cx))
            .child(
                div().flex_1().min_h(px(0.0)).min_w(px(0.0)).p_2().child(
                    h_resizable("adb-window-split")
                        .child(
                            resizable_panel()
                                .size(px(280.0))
                                .size_range(px(210.0)..px(460.0))
                                .child(
                                    div()
                                        .size_full()
                                        .pr_1p5()
                                        .child(self.render_catalog_pane(&snap, cx)),
                                ),
                        )
                        .child(
                            resizable_panel().size_range(px(360.0)..px(1400.0)).child(
                                div()
                                    .size_full()
                                    .pl_1p5()
                                    .child(self.render_runner_pane(&snap, cx)),
                            ),
                        ),
                ),
            )
            .child(window_status_bar(
                p,
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .id("adb-status-toast")
                            .role(Role::Status)
                            .accessibility_id("adb-status-toast")
                            .aria_label(toast_label.clone())
                            .min_w_0()
                            .truncate()
                            .text_color(toast_color)
                            .child(toast_label),
                    )
                    .children(reveal_btn),
                div()
                    .id("adb-status-summary")
                    .role(Role::Status)
                    .accessibility_id("adb-status-summary")
                    .aria_label(status_summary.clone())
                    .flex_shrink_0()
                    .text_color(p.text_tertiary)
                    .child(status_summary),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
