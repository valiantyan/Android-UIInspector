use crate::state::{BusyOp, InspectorApp};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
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
                        .child("1. 选择已连接设备"),
                )
                .child(
                    div()
                        .id("launcher-rescan")
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(0x1e293b))
                        .border_1()
                        .border_color(rgb(0x334155))
                        .hover(|s| s.border_color(rgb(0x38bdf8)))
                        .cursor_pointer()
                        .text_xs()
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.is_busy() {
                                this.refresh_devices(window, cx);
                            }
                        }))
                        .child(
                            if matches!(
                                app.busy_op,
                                BusyOp::ScanningDevices | BusyOp::ScanningProcesses
                            ) {
                                "扫描中..."
                            } else {
                                "重新扫描设备与 App"
                            },
                        ),
                ),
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
                    div()
                        .id(SharedString::from(format!("launcher-dev-{idx}")))
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(if active { rgb(0x1d4ed8) } else { rgb(0x0f172a) })
                        .border_1()
                        .border_color(if active { rgb(0x60a5fa) } else { rgb(0x334155) })
                        .hover(|s| s.border_color(rgb(0x38bdf8)))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_device(idx, window, cx);
                        }))
                        .child(dev.display_label())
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
                        .child("2. 选择运行中的 Debug 包 App（已自动隐藏 Release 与系统应用）"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x64748b))
                        .child(format!("共 {} 个可调试应用", app.processes.len())),
                ),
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
                .child("当前设备上没有正在运行的 Debug 包 App。请先在手机上启动你的调试版应用，然后点击右上角「重新扫描」。")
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
                    div()
                        .id(SharedString::from(format!("launcher-proc-{idx}")))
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_launch_process(idx, window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if active { rgb(0x22c55e) } else { rgb(0x475569) })
                                        .child(if active { "●" } else { "○" }),
                                )
                                .child(
                                    div()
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
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(rgb(0x94a3b8))
                                        .child(format!("PID {}", p.pid)),
                                )
                                .child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(rgb(0x065f46))
                                        .text_color(rgb(0x86efac))
                                        .child("Debug"),
                                ),
                        )
                }))
                .into_any_element()
        });

    let current_root = app.current_project_root();
    let root_text = current_root
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "未选择源码文件夹（点击右侧按钮选择）".to_string());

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
        .unwrap_or_else(|| "未选择 IDE 应用（点击右侧按钮从本机应用选择）".to_string());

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
                        .child("3. 本地 Android 源码文件夹（可选，用于点击页面/控件直跳代码行）"),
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
                        .child(
                            div()
                                .id("launcher-pick-dir")
                                .flex_shrink_0()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0x1e293b))
                                .border_1()
                                .border_color(rgb(0x334155))
                                .hover(|s| s.border_color(rgb(0x38bdf8)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(0xf8fafc))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_project_root(window, cx);
                                }))
                                .child("选择文件夹…"),
                        )
                        .children(current_root.map(|_| {
                            div()
                                .id("launcher-clear-dir")
                                .flex_shrink_0()
                                .px_2p5()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0x1e293b))
                                .border_1()
                                .border_color(rgb(0x334155))
                                .hover(|s| s.border_color(rgb(0xf87171)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(0x94a3b8))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_project_root(cx);
                                }))
                                .child("清除")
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
                        .child("4. 跳转 IDE 应用（支持本机任意 IDE，如 Android Studio / IDEA / Cursor / VS Code / Zed）"),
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
                        .child(
                            div()
                                .id("launcher-pick-ide")
                                .flex_shrink_0()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(rgb(0x1e293b))
                                .border_1()
                                .border_color(rgb(0x334155))
                                .hover(|s| s.border_color(rgb(0x38bdf8)))
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(0xf8fafc))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick_ide_app(window, cx);
                                }))
                                .child("选择 IDE…"),
                        ),
                ),
        );

    let start_btn = div()
        .id("launcher-start-btn")
        .w_full()
        .py_2p5()
        .rounded_lg()
        .bg(if can_start {
            rgb(0x2563eb)
        } else {
            rgb(0x1e293b)
        })
        .hover(|s| if can_start { s.bg(rgb(0x3b82f6)) } else { s })
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .font_weight(FontWeight::BOLD)
        .text_color(if can_start {
            rgb(0xffffff)
        } else {
            rgb(0x64748b)
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            if can_start {
                this.start_debugging(window, cx);
            }
        }))
        .child(match app.busy_op {
            BusyOp::Connecting => "正在自动挂载探针并拉取首屏...",
            BusyOp::ScanningDevices | BusyOp::ScanningProcesses => "正在扫描设备与进程...",
            _ => "开始调试 ↗",
        });

    div()
        .flex_1()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            div()
                .w(px(680.0))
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
                                .child("选择手机上的 Debug 包应用并配置本地源码目录，一键进入页面层级调试与内存热重载"),
                        ),
                )
                .child(device_section)
                .child(app_section)
                .child(source_section)
                .child(start_btn),
        )
}
