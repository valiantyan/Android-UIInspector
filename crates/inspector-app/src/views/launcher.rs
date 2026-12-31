use crate::state::{BusyOp, InspectorApp};
use crate::views::action_btn;
use crate::views::theme::{
    GlassBtnKind, GlassRadius, GlassType, glass_hero_card, glass_subcard, theme_toggle_pill,
    unified_titlebar,
};
use crate::views::ui::{Input, ScrollableElement as _};
use gpui::{
    ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let p = app.palette();
    let can_start = !app.is_busy()
        && app
            .session
            .selected_device_idx
            .and_then(|i| app.session.devices.get(i))
            .is_some_and(|d| d.is_online())
        && app.session.selected_process_idx.is_some();

    let is_scanning = matches!(
        app.session.busy_op,
        BusyOp::ScanningDevices | BusyOp::ScanningProcesses
    );

    let device_section = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child("1. 选择设备"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(action_btn(
                            p,
                            "launcher-restart-adb",
                            if app.session.adb_restarting {
                                "重启中..."
                            } else {
                                "重启 ADB"
                            },
                            GlassBtnKind::Secondary,
                            !app.session.adb_restarting,
                            cx.listener(|this, _, window, cx| this.restart_adb_service(window, cx)),
                        ))
                        .child(action_btn(
                            p,
                            "launcher-rescan",
                            if is_scanning {
                                "扫描中..."
                            } else {
                                "重新扫描"
                            },
                            GlassBtnKind::Secondary,
                            !app.is_busy(),
                            cx.listener(|this, _, _, cx| this.refresh_devices(cx)),
                        )),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id("launcher-wireless-input-wrap")
                        .accessibility_id("launcher-wireless-input-wrap")
                        .flex_1()
                        .min_w(px(180.0))
                        .child(Input::new(&app.wireless_connect_input).small()),
                )
                .child(action_btn(
                    p,
                    "launcher-wireless-connect",
                    if app.session.wireless_connecting {
                        "连接中..."
                    } else {
                        "无线连接"
                    },
                    GlassBtnKind::Secondary,
                    !app.session.wireless_connecting,
                    cx.listener(|this, _, _, cx| this.connect_wireless_adb(cx)),
                )),
        )
        .child(if let Some(err) = &app.session.last_scan_error {
            div()
                .p_3()
                .rounded(px(12.0))
                .bg(p.red_soft_bg)
                .border_1()
                .border_color(p.red_soft_border)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .text_xs()
                        .text_color(p.red_text)
                        .child(format!("ADB 扫描失败：{err}")),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(action_btn(
                            p,
                            "launcher-open-health-err",
                            "配置指引",
                            GlassBtnKind::TintDanger,
                            true,
                            cx.listener(|this, _, window, cx| this.open_setup_guide(window, cx)),
                        ))
                        .child(action_btn(
                            p,
                            "launcher-pick-adb",
                            "选择 adb…",
                            GlassBtnKind::TintDanger,
                            true,
                            cx.listener(|this, _, window, cx| this.pick_adb_binary(window, cx)),
                        )),
                )
                .into_any_element()
        } else if app.session.devices.is_empty() {
            glass_subcard(p)
                .p_3p5()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("未检测到在线 Android 设备，请开启 USB 调试并连接手机（或先执行 adb connect），插线后将自动刷新。")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(app.session.devices.iter().enumerate().map(|(idx, dev)| {
                    let active = app.session.selected_device_idx == Some(idx);
                    let online = dev.is_online();
                    let bg = if !online {
                        p.amber_soft_bg
                    } else if active {
                        p.accent_soft_bg
                    } else {
                        p.subcard_bg
                    };
                    let border = if !online {
                        p.amber_soft_border
                    } else if active {
                        p.accent_soft_border
                    } else {
                        p.border_hairline
                    };
                    let dev_label = if online && dev.sdk_int > 0 && dev.sdk_int < 26 {
                        format!("{} · 仅只读", dev.display_label())
                    } else {
                        dev.display_label()
                    };
                    let dev_id = SharedString::from(format!("launcher-dev-{idx}"));
                    div()
                        .id(dev_id.clone())
                        .role(Role::Button)
                        .accessibility_id(dev_id)
                        .aria_label(dev_label.clone())
                        .aria_selected(active)
                        .px_3p5()
                        .py_1p5()
                        .rounded_full()
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .shadow(p.pill_shadows())
                        .hover(move |s| s.border_color(p.border_accent))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(if !online {
                            p.amber_text
                        } else if active {
                            p.accent_text
                        } else {
                            p.text_primary
                        })
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_device(idx, window, cx);
                        }))
                        .child(dev_label)
                }))
                .into_any_element()
        });

    let app_section = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child("2. 选择运行中的 Debug 应用（双击直连）"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child({
                            let release_toggle_label = if app.session.show_release_apps {
                                "已含 Release (只读)"
                            } else {
                                "显示 Release (只读)"
                            };
                            div()
                                .id("launcher-toggle-release")
                                .role(Role::Button)
                                .accessibility_id("launcher-toggle-release")
                                .aria_label(release_toggle_label)
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(if app.session.show_release_apps {
                                    p.amber_soft_bg
                                } else {
                                    p.subcard_bg
                                })
                                .border_1()
                                .border_color(if app.session.show_release_apps {
                                    p.amber_soft_border
                                } else {
                                    p.border_hairline
                                })
                                .hover(move |s| s.border_color(p.border_accent))
                                .text_xs()
                                .text_color(if app.session.show_release_apps {
                                    p.amber_text
                                } else {
                                    p.text_secondary
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_show_release_apps(cx);
                                }))
                                .child(release_toggle_label)
                        })
                        .child({
                            let debug_count = app
                                .session
                                .processes
                                .iter()
                                .filter(|proc_info| proc_info.debuggable)
                                .count();
                            let release_shown =
                                app.session.processes.len().saturating_sub(debug_count);
                            let proc_count_text = if app.session.show_release_apps && release_shown > 0
                            {
                                format!(
                                    "{} 个应用（{debug_count} 可调试 · {release_shown} 只读）",
                                    app.session.processes.len()
                                )
                            } else {
                                format!("{} 个可调试应用", app.session.processes.len())
                            };
                            div()
                                .id("launcher-proc-count")
                                .role(Role::Label)
                                .accessibility_id("launcher-proc-count")
                                .aria_label(proc_count_text.clone())
                                .text_size(px(GlassType::CAPTION))
                                .text_color(p.text_tertiary)
                                .child(proc_count_text)
                        }),
                ),
        )
        .child({
            let sel_dev_offline = app
                .session
                .selected_device_idx
                .and_then(|i| app.session.devices.get(i))
                .filter(|d| !d.is_online());
            let release_count = app
                .session
                .all_processes
                .iter()
                .filter(|p| !p.debuggable)
                .count();
            if let Some(dev) = sel_dev_offline {
                div()
                    .p_4()
                    .rounded(px(12.0))
                    .bg(p.amber_soft_bg)
                    .border_1()
                    .border_color(p.amber_soft_border)
                    .text_xs()
                    .text_color(p.amber_text)
                    .child(if dev.state == "unauthorized" {
                        "该设备尚未完成 USB 调试授权，请在手机屏幕上点击「允许 USB 调试」（授权后会自动刷新）。"
                    } else {
                        "该设备当前处于离线状态，请检查 USB 线缆连接或执行 adb reconnect。"
                    })
                    .into_any_element()
            } else if app.session.processes.is_empty() {
                glass_subcard(p)
                    .p_4()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_secondary)
                            .child("当前设备没有运行中的 Debug 应用，请先在手机端启动调试版 App。"),
                    )
                    .children((release_count > 0 && !app.session.show_release_apps).then(|| {
                        action_btn(
                            p,
                            "launcher-show-release-empty",
                            format!("查看 {release_count} 个 Release (只读)"),
                            GlassBtnKind::TintAmber,
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_show_release_apps(cx);
                            }),
                        )
                    }))
                    .into_any_element()
            } else {
                let mut list_box = div().max_h(px(220.0));
                if launcher_app_list_needs_scroll_gutter(app.session.processes.len()) {
                    list_box = list_box.pr_2p5();
                }
                list_box
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(app.session.processes.iter().enumerate().map(|(idx, proc_info)| {
                        let active = app.session.selected_process_idx == Some(idx);
                        let is_release = !proc_info.debuggable;
                        let pid_text = if proc_info.user_id > 0 {
                            format!("PID {} · u{}", proc_info.pid, proc_info.user_id)
                        } else {
                            format!("PID {}", proc_info.pid)
                        };
                        let proc_id = SharedString::from(format!("launcher-proc-{idx}"));
                        let proc_aria = if is_release {
                            format!("{} ({pid_text}) · 只读", proc_info.package_name)
                        } else {
                            format!("{} ({pid_text})", proc_info.package_name)
                        };
                        div()
                            .id(proc_id.clone())
                            .role(Role::Button)
                            .accessibility_id(proc_id)
                            .aria_label(proc_aria)
                            .aria_selected(active)
                            .px_3p5()
                            .py_2()
                            .rounded(px(GlassRadius::LG))
                            .bg(if active {
                                p.row_selected_bg
                            } else {
                                p.subcard_bg
                            })
                            .border_1()
                            .border_color(if active {
                                p.row_selected_border
                            } else {
                                p.border_hairline
                            })
                            .hover(move |s| {
                                s.bg(if active {
                                    p.row_selected_bg
                                } else {
                                    p.subcard_hover
                                })
                                .border_color(p.border_accent)
                            })
                            .active(|s| s.opacity(0.86))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                this.select_launch_process(idx, cx);
                                if ev.click_count() >= 2 && !this.is_busy() {
                                    this.connect_process(idx, window, cx);
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if active {
                                                if is_release { p.amber } else { p.green }
                                            } else {
                                                p.text_tertiary
                                            })
                                            .child(if active { "●" } else { "○" }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(GlassType::TITLE))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(p.text_primary)
                                            .child(proc_info.package_name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .children(is_release.then(|| {
                                        div()
                                            .id(SharedString::from(format!(
                                                "launcher-proc-readonly-{idx}"
                                            )))
                                            .accessibility_id(SharedString::from(format!(
                                                "launcher-proc-readonly-{idx}"
                                            )))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.amber_soft_bg)
                                            .border_1()
                                            .border_color(p.amber_soft_border)
                                            .text_size(px(GlassType::CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(p.amber_text)
                                            .child("只读")
                                    }))
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.segment_track_bg)
                                            .text_size(px(GlassType::CAPTION))
                                            .text_color(p.text_secondary)
                                            .child(pid_text),
                                    ),
                            )
                    }))
                    .overflow_y_scrollbar()
                    .id("launcher-app-list")
                    .into_any_element()
            }
        });

    let current_root = app.current_project_root();
    let root_missing = app.is_source_root_missing();
    let root_text = current_root
        .as_ref()
        .map(|path| {
            if root_missing {
                format!("目录不存在：{}", path.display())
            } else {
                path.display().to_string()
            }
        })
        .unwrap_or_else(|| "未选择源码目录（不选也可正常使用，仅详情页无法跳转代码）".to_string());

    let ide_path_text = app
        .config
        .source_config
        .ide_path
        .as_ref()
        .map(|path| {
            format!(
                "{}  ({})",
                app.config.source_config.ide_display_name(),
                path.display()
            )
        })
        .unwrap_or_else(|| "未选择 IDE 应用".to_string());

    let source_section = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child("3. 本地 Android 源码目录（可选）"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .rounded(px(10.0))
                                .bg(p.input_bg)
                                .border_1()
                                .border_color(if root_missing {
                                    p.red_soft_border
                                } else {
                                    p.border_hairline
                                })
                                .text_xs()
                                .truncate()
                                .text_color(if root_missing {
                                    p.red_text
                                } else if current_root.is_some() {
                                    p.text_primary
                                } else {
                                    p.text_tertiary
                                })
                                .child(root_text),
                        )
                        .child(action_btn(
                            p,
                            "launcher-pick-dir",
                            "选择文件夹…",
                            GlassBtnKind::Secondary,
                            true,
                            cx.listener(|this, _, window, cx| this.pick_project_root(window, cx)),
                        ))
                        .children(current_root.map(|_| {
                            action_btn(
                                p,
                                "launcher-clear-dir",
                                "清除",
                                GlassBtnKind::Secondary,
                                true,
                                cx.listener(|this, _, _, cx| this.clear_project_root(cx)),
                            )
                        })),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("仅本地只读索引用于定位文件行号，不修改源码、不上传网络；自动拦截家目录与系统目录防误扫。"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child("4. 代码跳转 IDE"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .rounded(px(10.0))
                                .bg(p.input_bg)
                                .border_1()
                                .border_color(p.border_hairline)
                                .text_xs()
                                .truncate()
                                .text_color(if app.config.source_config.ide_path.is_some() {
                                    p.text_primary
                                } else {
                                    p.text_tertiary
                                })
                                .child(ide_path_text),
                        )
                        .child(action_btn(
                            p,
                            "launcher-pick-ide",
                            "选择 IDE…",
                            GlassBtnKind::Secondary,
                            true,
                            cx.listener(|this, _, window, cx| this.pick_ide_app(window, cx)),
                        )),
                ),
        );

    let start_label = match app.session.busy_op {
        BusyOp::Connecting => "正在自动挂载探针并拉取首屏...",
        BusyOp::ScanningDevices | BusyOp::ScanningProcesses => "正在扫描设备与进程...",
        _ => "开始调试 ↗  (Enter)",
    };

    let start_btn_base = div()
        .id("launcher-start-btn")
        .role(Role::Button)
        .accessibility_id("launcher-start-btn")
        .aria_label(start_label)
        .w_full()
        .py_2p5()
        .rounded_full()
        .bg(if can_start {
            p.accent_bg()
        } else {
            gpui::Background::from(p.pill_disabled_bg)
        })
        .border_1()
        .border_color(if can_start {
            p.accent_soft_border
        } else {
            p.divider
        })
        .shadow(if can_start {
            p.pill_shadows()
        } else {
            Vec::new()
        })
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if can_start {
            p.text_on_accent
        } else {
            p.text_disabled
        });

    let start_btn = if can_start {
        start_btn_base
            .hover(move |s| {
                s.bg(p.accent_hover_bg())
                    .border_color(p.accent_hover_border)
            })
            .active(|s| s.opacity(0.84))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.start_debugging(window, cx);
            }))
            .child(start_label)
    } else {
        start_btn_base.child(start_label)
    };

    let titlebar_right = div()
        .flex()
        .items_center()
        .gap_2()
        .child(theme_toggle_pill(
            app.config.glass_theme,
            cx.listener(|this, _, _, cx| this.toggle_theme(cx)),
        ))
        .child(action_btn(
            p,
            "launcher-open-adb-window",
            "ADB 命令",
            if app.adb_window_visible {
                GlassBtnKind::TintBlue
            } else {
                GlassBtnKind::Secondary
            },
            true,
            cx.listener(|this, _, _, cx| this.open_or_focus_adb_window(cx)),
        ))
        .child(action_btn(
            p,
            "launcher-open-health",
            "环境体检",
            GlassBtnKind::Secondary,
            true,
            cx.listener(|this, _, window, cx| this.open_setup_guide(window, cx)),
        ));

    div()
        .flex_1()
        .min_h(px(0.0))
        .size_full()
        .flex()
        .flex_col()
        .child(unified_titlebar(p, "Android UI Inspector", titlebar_right))
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .p_6()
                .child(
                    glass_hero_card(p)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .pb_3()
                                .border_b_1()
                                .border_color(p.divider)
                                .child(
                                    div()
                                        .text_size(px(GlassType::HERO))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.text_primary)
                                        .child("Android UI Inspector"),
                                )
                                .child(div().text_size(px(GlassType::BODY)).text_color(p.text_secondary).child(
                                    "零配置 Android 8+ 页面层级检查、内存属性热重载与源码直跳",
                                )),
                        )
                        .child(device_section)
                        .child(app_section)
                        .child(source_section)
                        .child(start_btn),
                )
                .overflow_y_scrollbar()
                .id("launcher-scroll"),
        )
}

/// Reserves right-side scrollbar gutter only when the app list exceeds the 220px viewport cap
/// (each row ~44px including gap -> 5+ rows scroll; 1..=4 rows align flush with sibling controls).
pub(crate) fn launcher_app_list_needs_scroll_gutter(process_count: usize) -> bool {
    process_count > 4
}

#[cfg(test)]
mod tests {
    use super::launcher_app_list_needs_scroll_gutter;

    #[test]
    fn launcher_app_list_only_reserves_scroll_gutter_when_overflowing() {
        assert!(!launcher_app_list_needs_scroll_gutter(0));
        assert!(!launcher_app_list_needs_scroll_gutter(2));
        assert!(!launcher_app_list_needs_scroll_gutter(4));
        assert!(launcher_app_list_needs_scroll_gutter(5));
        assert!(launcher_app_list_needs_scroll_gutter(12));
    }
}
