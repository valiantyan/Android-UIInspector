use crate::state::{BusyOp, InspectorApp};
use crate::views::action_btn;
use gpui::{
    ClickEvent, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px, rgb,
};

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let can_start = !app.is_busy()
        && app
            .selected_device_idx
            .and_then(|i| app.devices.get(i))
            .is_some_and(|d| d.is_online())
        && app.selected_process_idx.is_some();

    let is_scanning = matches!(
        app.busy_op,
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
                        .text_color(rgb(0x94a3b8))
                        .child("1. 选择设备"),
                )
                .child(action_btn(
                    "launcher-rescan",
                    if is_scanning {
                        "扫描中..."
                    } else {
                        "重新扫描"
                    },
                    rgb(0x1e293b),
                    !app.is_busy(),
                    cx.listener(|this, _, window, cx| this.refresh_devices(window, cx)),
                )),
        )
        .child(if app.devices.is_empty() {
            div()
                .p_3()
                .rounded_md()
                .bg(rgb(0x0f172a))
                .border_1()
                .border_color(rgb(0x1e293b))
                .text_xs()
                .text_color(rgb(0x64748b))
                .child("未检测到在线 Android 设备，请开启 USB 调试并连接手机后点击「重新扫描」。")
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(app.devices.iter().enumerate().map(|(idx, dev)| {
                    let active = app.selected_device_idx == Some(idx);
                    let online = dev.is_online();
                    let bg = if !online {
                        rgb(0x451a03)
                    } else if active {
                        rgb(0x1d4ed8)
                    } else {
                        rgb(0x0f172a)
                    };
                    let border = if !online {
                        rgb(0xb45309)
                    } else if active {
                        rgb(0x60a5fa)
                    } else {
                        rgb(0x334155)
                    };
                    let dev_label = dev.display_label();
                    let dev_id = SharedString::from(format!("launcher-dev-{idx}"));
                    div()
                        .id(dev_id.clone())
                        .role(Role::Button)
                        .accessibility_id(dev_id)
                        .aria_label(dev_label.clone())
                        .aria_selected(active)
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .hover(|s| s.border_color(rgb(0x38bdf8)))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(if online { rgb(0xf8fafc) } else { rgb(0xfde68a) })
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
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
                        .text_color(rgb(0x94a3b8))
                        .child("2. 选择运行中的 Debug 应用（双击直连）"),
                )
                .child({
                    let proc_count_text = format!("{} 个可调试应用", app.processes.len());
                    div()
                        .id("launcher-proc-count")
                        .role(Role::Label)
                        .accessibility_id("launcher-proc-count")
                        .aria_label(proc_count_text.clone())
                        .text_xs()
                        .text_color(rgb(0x64748b))
                        .child(proc_count_text)
                }),
        )
        .child(if app.processes.is_empty() {
            div()
                .p_4()
                .rounded_md()
                .bg(rgb(0x0f172a))
                .border_1()
                .border_color(rgb(0x1e293b))
                .text_xs()
                .text_color(rgb(0x94a3b8))
                .child("当前设备没有运行中的 Debug 应用，请先在手机端启动调试版 App 后点击「重新扫描」。")
                .into_any_element()
        } else {
            div()
                .max_h(px(210.0))
                .id("launcher-app-list")
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1p5()
                .children(app.processes.iter().enumerate().map(|(idx, p)| {
                    let active = app.selected_process_idx == Some(idx);
                    let pid_text = if p.user_id > 0 {
                        format!("PID {} · u{}", p.pid, p.user_id)
                    } else {
                        format!("PID {}", p.pid)
                    };
                    let proc_id = SharedString::from(format!("launcher-proc-{idx}"));
                    let proc_aria = format!("{} ({pid_text})", p.package_name);
                    div()
                        .id(proc_id.clone())
                        .role(Role::Button)
                        .accessibility_id(proc_id)
                        .aria_label(proc_aria)
                        .aria_selected(active)
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(if active { rgb(0x172554) } else { rgb(0x0f172a) })
                        .border_1()
                        .border_color(if active { rgb(0x38bdf8) } else { rgb(0x1e293b) })
                        .hover(|s| s.border_color(rgb(0x38bdf8)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            this.select_launch_process(idx, window, cx);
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
                                            rgb(0x22c55e)
                                        } else {
                                            rgb(0x475569)
                                        })
                                        .child(if active { "●" } else { "○" }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(0xf8fafc))
                                        .child(p.package_name.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(rgb(0x94a3b8))
                                .child(pid_text),
                        )
                }))
                .into_any_element()
        });

    let current_root = app.current_project_root();
    let root_text = current_root
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "未关联源码文件夹（可选，用于点击直跳代码行）".to_string());

    let ide_path_text = app
        .source_config
        .ide_path
        .as_ref()
        .map(|p| {
            format!(
                "{}  ({})",
                app.source_config.ide_display_name(),
                p.display()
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
                        .text_color(rgb(0x94a3b8))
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
                                .rounded_md()
                                .bg(rgb(0x0f172a))
                                .border_1()
                                .border_color(rgb(0x1e293b))
                                .text_xs()
                                .truncate()
                                .text_color(if current_root.is_some() {
                                    rgb(0xf8fafc)
                                } else {
                                    rgb(0x64748b)
                                })
                                .child(root_text),
                        )
                        .child(action_btn(
                            "launcher-pick-dir",
                            "选择文件夹…",
                            rgb(0x1e293b),
                            true,
                            cx.listener(|this, _, window, cx| this.pick_project_root(window, cx)),
                        ))
                        .children(current_root.map(|_| {
                            action_btn(
                                "launcher-clear-dir",
                                "清除",
                                rgb(0x1e293b),
                                true,
                                cx.listener(|this, _, _, cx| this.clear_project_root(cx)),
                            )
                        })),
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
                        .text_color(rgb(0x94a3b8))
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
                                .rounded_md()
                                .bg(rgb(0x0f172a))
                                .border_1()
                                .border_color(rgb(0x1e293b))
                                .text_xs()
                                .truncate()
                                .text_color(if app.source_config.ide_path.is_some() {
                                    rgb(0xf8fafc)
                                } else {
                                    rgb(0x64748b)
                                })
                                .child(ide_path_text),
                        )
                        .child(action_btn(
                            "launcher-pick-ide",
                            "选择 IDE…",
                            rgb(0x1e293b),
                            true,
                            cx.listener(|this, _, window, cx| this.pick_ide_app(window, cx)),
                        )),
                ),
        );

    let start_label = match app.busy_op {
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
        .rounded_lg()
        .bg(if can_start {
            rgb(0x2563eb)
        } else {
            rgb(0x1e293b)
        })
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::BOLD)
        .text_color(if can_start {
            rgb(0xffffff)
        } else {
            rgb(0x64748b)
        });

    let start_btn = if can_start {
        start_btn_base
            .hover(|s| s.bg(rgb(0x3b82f6)))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.start_debugging(window, cx);
            }))
            .child(start_label)
    } else {
        start_btn_base.child(start_label)
    };

    div()
        .id("launcher-scroll")
        .flex_1()
        .min_h(px(0.0))
        .size_full()
        .overflow_y_scroll()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w(px(680.0))
                .max_w_full()
                .p_6()
                .rounded_xl()
                .bg(rgb(0x111827))
                .border_1()
                .border_color(rgb(0x1e293b))
                .flex()
                .flex_col()
                .gap_5()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pb_3()
                        .border_b_1()
                        .border_color(rgb(0x1e293b))
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(0x38bdf8))
                                .child("Android UI Inspector"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x94a3b8))
                                .child("零配置 Android 8+ 页面层级检查、内存属性热重载与源码直跳"),
                        ),
                )
                .child(device_section)
                .child(app_section)
                .child(source_section)
                .child(start_btn),
        )
}
