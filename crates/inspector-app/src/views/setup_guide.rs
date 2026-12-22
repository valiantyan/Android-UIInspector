use crate::state::InspectorApp;
use crate::views::action_btn;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Window, div, px, rgb,
};
use inspector_adb::AdbHealthReport;

const PLATFORM_TOOLS_URL: &str = "https://developer.android.com/tools/releases/platform-tools";
const BREW_INSTALL_CMD: &str = "brew install android-platform-tools";

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let report = app.adb_health.as_ref();
    let is_checking = app.adb_health_checking;
    let is_ready = !is_checking && report.is_some_and(AdbHealthReport::is_ready);
    let can_return = !app.adb_gate_blocked && is_ready;

    let (badge_text, badge_bg, badge_fg) = if is_checking {
        ("● 检测中...", rgb(0x1e293b), rgb(0x94a3b8))
    } else if is_ready {
        ("● ADB 正常", rgb(0x14532d), rgb(0x86efac))
    } else {
        ("● 未就绪", rgb(0x450a0a), rgb(0xfca5a5))
    };

    let bin_ok = !is_checking && report.is_some_and(|r| r.binary_ok);
    let server_ok = !is_checking && report.is_some_and(|r| r.server_ok);

    let bin_detail = if is_checking {
        "正在探测 PATH、ANDROID_HOME 与默认 SDK 目录...".to_string()
    } else if let Some(r) = report {
        if r.binary_ok {
            let path = r
                .binary_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "adb".to_string());
            let ver = r.version_text.as_deref().unwrap_or("版本未知");
            format!("{path} · {ver}")
        } else {
            let searched: Vec<String> = r
                .searched_paths
                .iter()
                .take(4)
                .map(|p| p.display().to_string())
                .collect();
            let err = r.error.as_deref().unwrap_or("未找到可执行的 adb");
            if searched.is_empty() {
                err.to_string()
            } else {
                format!("{err}\n已探测：{}", searched.join(" · "))
            }
        }
    } else {
        "尚未执行检测".to_string()
    };

    let server_detail = if is_checking {
        "正在验证 adb devices 响应...".to_string()
    } else if let Some(r) = report {
        if !r.binary_ok {
            "请先配置可用的 adb 可执行文件".to_string()
        } else if r.server_ok {
            "adb daemon 正常响应，可开始扫描与连接设备".to_string()
        } else {
            r.error
                .clone()
                .unwrap_or_else(|| "adb server 未响应，可尝试 adb kill-server 后重试".to_string())
        }
    } else {
        "尚未执行检测".to_string()
    };

    let custom_adb_display = app
        .source_config
        .custom_adb_path
        .as_ref()
        .map(|p| p.display().to_string());

    div()
        .id("setup-guide-scroll")
        .flex_1()
        .min_h(px(0.0))
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .p_6()
        .child(
            div()
                .my_auto()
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
                        .items_start()
                        .justify_between()
                        .gap_3()
                        .pb_3()
                        .border_b_1()
                        .border_color(rgb(0x1e293b))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xl()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(0x38bdf8))
                                                .child("ADB 环境检查与配置说明"),
                                        )
                                        .child(
                                            div()
                                                .id("setup-health-badge")
                                                .role(Role::Status)
                                                .accessibility_id("setup-health-badge")
                                                .px_2()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(badge_bg)
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(badge_fg)
                                                .child(badge_text),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(0x94a3b8))
                                        .child("端侧探针已内置，运行期仅依赖本机 adb 可用；检测通过后即可进入启动页。"),
                                ),
                        )
                        .children(can_return.then(|| {
                            action_btn(
                                "setup-back-launcher",
                                "← 返回启动页",
                                rgb(0x1e293b),
                                true,
                                cx.listener(|this, _, window, cx| {
                                    this.close_setup_guide(window, cx);
                                }),
                            )
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(check_row(
                            "1. ADB 可执行文件与版本",
                            is_checking,
                            bin_ok,
                            bin_detail,
                        ))
                        .child(check_row(
                            "2. ADB 服务响应 (adb devices)",
                            is_checking,
                            server_ok,
                            server_detail,
                        )),
                )
                .child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(rgb(0x0f172a))
                        .border_1()
                        .border_color(rgb(0x1e293b))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xcbd5e1))
                                .child("配置方式（任选其一）"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0xe2e8f0))
                                                .child("方式一：macOS 使用 Homebrew 安装"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x38bdf8))
                                                .child(BREW_INSTALL_CMD),
                                        ),
                                )
                                .child(action_btn(
                                    "setup-copy-brew",
                                    "复制命令",
                                    rgb(0x1e293b),
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.copy_to_clipboard(
                                            BREW_INSTALL_CMD,
                                            " Homebrew 安装命令",
                                            cx,
                                        );
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .pt_2()
                                .border_t_1()
                                .border_color(rgb(0x1e293b))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0xe2e8f0))
                                                .child("方式二：安装 Android Studio 或独立 Platform-Tools"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0x64748b))
                                                .child("macOS 默认路径：~/Library/Android/sdk/platform-tools/adb"),
                                        ),
                                )
                                .child(action_btn(
                                    "setup-open-download",
                                    "打开官方下载页",
                                    rgb(0x1e293b),
                                    true,
                                    cx.listener(|this, _, _, cx| {
                                        this.open_external_url(PLATFORM_TOOLS_URL, cx);
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .pt_2()
                                .border_t_1()
                                .border_color(rgb(0x1e293b))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(0xe2e8f0))
                                                .child("方式三：手动指定已有 adb 可执行文件"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .truncate()
                                                .text_color(rgb(0x64748b))
                                                .child(
                                                    custom_adb_display
                                                        .clone()
                                                        .unwrap_or_else(|| "当前使用自动探测路径".to_string()),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(action_btn(
                                            "setup-pick-adb",
                                            "选择 adb 路径…",
                                            rgb(0x1e293b),
                                            true,
                                            cx.listener(|this, _, window, cx| {
                                                this.pick_adb_binary(window, cx);
                                            }),
                                        ))
                                        .children(custom_adb_display.map(|_| {
                                            action_btn(
                                                "setup-clear-adb",
                                                "清除自定义路径",
                                                rgb(0x1e293b),
                                                true,
                                                cx.listener(|this, _, window, cx| {
                                                    this.clear_custom_adb_path(window, cx);
                                                }),
                                            )
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x64748b))
                        .child("提示：连机调试前请在手机「开发者选项」中开启「USB 调试」，首次连接点击「允许 USB 调试」授权。"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div().flex_1().child(
                                action_btn(
                                    "setup-recheck-btn",
                                    if is_checking {
                                        "正在检测..."
                                    } else {
                                        "重新检测"
                                    },
                                    if is_ready {
                                        rgb(0x1e293b)
                                    } else {
                                        rgb(0x2563eb)
                                    },
                                    !is_checking,
                                    cx.listener(|this, _, window, cx| {
                                        this.run_adb_health_check(
                                            window,
                                            cx,
                                            this.adb_gate_blocked,
                                        );
                                    }),
                                ),
                            ),
                        )
                        .children(is_ready.then(|| {
                            action_btn(
                                "setup-enter-launcher",
                                "进入启动页 ↗",
                                rgb(0x2563eb),
                                true,
                                cx.listener(|this, _, window, cx| {
                                    this.close_setup_guide(window, cx);
                                }),
                            )
                        })),
                ),
        )
}

fn check_row(title: &str, checking: bool, ok: bool, detail: String) -> impl IntoElement {
    let (dot, color) = if checking {
        ("◌", rgb(0x94a3b8))
    } else if ok {
        ("●", rgb(0x22c55e))
    } else {
        ("●", rgb(0xef4444))
    };
    let border = if checking {
        rgb(0x1e293b)
    } else if ok {
        rgb(0x14532d)
    } else {
        rgb(0x7f1d1d)
    };
    div()
        .p_3()
        .rounded_md()
        .bg(rgb(0x0f172a))
        .border_1()
        .border_color(border)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_xs().text_color(color).child(dot))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xe2e8f0))
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(if ok || checking {
                    rgb(0x94a3b8)
                } else {
                    rgb(0xfca5a5)
                })
                .child(detail),
        )
}
