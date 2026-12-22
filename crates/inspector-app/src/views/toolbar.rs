use crate::state::InspectorApp;
use crate::views::action_btn;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, rgb,
};
use inspector_adb::ConnectionMode;

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let mode_badge = match app.connection_mode() {
        Some(ConnectionMode::AgentAttached) => ("● 探针已挂载", rgb(0x14532d), rgb(0x86efac)),
        Some(ConnectionMode::ReadOnlyFallback { .. }) => {
            ("● 只读降级模式", rgb(0x78350f), rgb(0xfde68a))
        }
        None => ("○ 连接已断开", rgb(0x7f1d1d), rgb(0xfecaca)),
    };

    let target_label = app
        .selected_process_idx
        .and_then(|i| app.processes.get(i))
        .map(|p| format!("{} (PID {})", p.package_name, p.pid))
        .or_else(|| {
            app.snapshot
                .as_ref()
                .map(|s| format!("{} (PID {})", s.package_name, s.pid))
        })
        .unwrap_or_else(|| "未选择应用".into());

    let device_label = app
        .selected_device_idx
        .and_then(|i| app.devices.get(i))
        .map(|d| d.model.clone())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| "Android".into());

    let is_connected = app.session.is_some();
    let can_reset_all = is_connected && app.dirty_edits;

    let left_bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(action_btn(
            "btn-back-launcher",
            "← 切换 App",
            rgb(0x1e293b),
            true,
            cx.listener(|this, _, window, cx| this.back_to_launcher(window, cx)),
        ))
        .child({
            let full_target = format!("{device_label} · {target_label}");
            div()
                .id("workspace-target-label")
                .role(Role::Label)
                .accessibility_id("workspace-target-label")
                .aria_label(full_target.clone())
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(rgb(0x172554))
                .border_1()
                .border_color(rgb(0x1d4ed8))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(0x93c5fd))
                .child(full_target)
        })
        .child(
            div()
                .id("workspace-mode-badge")
                .role(Role::Status)
                .accessibility_id("workspace-mode-badge")
                .aria_label(mode_badge.0)
                .px_2()
                .py_1()
                .rounded_md()
                .bg(mode_badge.1)
                .text_color(mode_badge.2)
                .text_xs()
                .child(mode_badge.0),
        )
        .children(
            (!is_connected && app.last_connected_pkg.is_some()).then(|| {
                action_btn(
                    "btn-reconnect-app",
                    if app.is_busy() {
                        "重连中..."
                    } else {
                        "重新附着 ↻"
                    },
                    rgb(0x1d4ed8),
                    !app.is_busy(),
                    cx.listener(|this, _, window, cx| this.reconnect_last_app(window, cx)),
                )
            }),
        );

    let controls_bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(action_btn(
            "btn-refresh-snap",
            "刷新 (⌘R)",
            rgb(0x1e293b),
            is_connected,
            cx.listener(|this, _, window, cx| this.refresh_snapshot(None, window, cx)),
        ))
        .child(action_btn(
            "btn-auto-sync",
            if app.auto_refresh {
                "自动同步: 开"
            } else {
                "自动同步: 关"
            },
            if app.auto_refresh {
                rgb(0x0f766e)
            } else {
                rgb(0x334155)
            },
            true,
            cx.listener(|this, _, _, cx| {
                this.auto_refresh = !this.auto_refresh;
                let enabled = this.auto_refresh;
                if let Some(session) = this.session.clone() {
                    cx.background_executor()
                        .spawn(async move {
                            let _ = session.set_auto_sync(enabled);
                        })
                        .detach();
                }
                cx.notify();
            }),
        ))
        .child(action_btn(
            "btn-reset-all",
            "还原全部热改",
            if can_reset_all {
                rgb(0x9a3412)
            } else {
                rgb(0x0f172a)
            },
            can_reset_all,
            cx.listener(|this, _, window, cx| this.reset_all_edits(window, cx)),
        ))
        .child(action_btn(
            "btn-ide",
            format!("IDE: {} ▾", app.source_config.ide_display_name()),
            rgb(0x1e293b),
            true,
            cx.listener(|this, _, window, cx| this.pick_ide_app(window, cx)),
        ));

    let current_root = app.current_project_root();
    let root_btn_label = current_root
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| format!("源码: {} ▾", n.to_string_lossy()))
        .unwrap_or_else(|| "关联源码目录…".to_string());
    let root_btn_bg = if current_root.is_some() {
        rgb(0x1e293b)
    } else {
        rgb(0x78350f)
    };

    let page_strip = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(div().text_xs().text_color(rgb(0x94a3b8)).child("当前页面:"))
                .children(
                    app.cached_page_badges
                        .iter()
                        .enumerate()
                        .map(|(idx, badge)| {
                            let tag_bg = match badge.kind {
                                "Activity" => rgb(0x1d4ed8),
                                "Fragment" => rgb(0x0f766e),
                                "Dialog" => rgb(0xb45309),
                                "PopupWindow" => rgb(0x7e22ce),
                                _ => rgb(0x334155),
                            };
                            let fqcn = badge.fqcn.clone();
                            let kind = badge.kind;
                            let badge_id = SharedString::from(format!("page-badge-{idx}"));
                            let badge_aria = format!("{} {}", badge.kind, badge.short_name);
                            div()
                                .id(badge_id.clone())
                                .role(Role::Button)
                                .accessibility_id(badge_id)
                                .aria_label(badge_aria)
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(0x1e293b))
                                .border_1()
                                .border_color(tag_bg)
                                .hover(|s| s.border_color(rgb(0x38bdf8)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.jump_to_fqcn(&fqcn, kind, window, cx);
                                }))
                                .child(
                                    div()
                                        .px_1()
                                        .rounded_sm()
                                        .bg(tag_bg)
                                        .text_color(rgb(0xffffff))
                                        .child(badge.kind),
                                )
                                .child(
                                    div()
                                        .text_color(rgb(0x7dd3fc))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(format!("{} ↗", badge.short_name)),
                                )
                        }),
                ),
        )
        .child(action_btn(
            "btn-workspace-source-root",
            root_btn_label,
            root_btn_bg,
            true,
            cx.listener(|this, _, window, cx| this.pick_project_root(window, cx)),
        ));

    div()
        .w_full()
        .px_3()
        .py_2()
        .bg(rgb(0x0b1220))
        .border_b_1()
        .border_color(rgb(0x1e293b))
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .child(left_bar)
                .child(controls_bar),
        )
        .child(page_strip)
}
