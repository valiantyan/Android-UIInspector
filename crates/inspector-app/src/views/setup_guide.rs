use crate::state::InspectorApp;
use crate::views::action_btn;
use crate::views::theme::{
    GlassBtnKind, GlassPalette, GlassType, MONO_FONT, glass_hero_card, glass_subcard,
    theme_toggle_pill, unified_titlebar,
};
use crate::views::ui::ScrollableElement as _;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use inspector_adb::AdbHealthReport;

const PLATFORM_TOOLS_URL: &str = "https://developer.android.com/tools/releases/platform-tools";
const BREW_INSTALL_CMD: &str = "brew install android-platform-tools";

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let p = app.palette();
    let report = app.session.adb_health.as_ref();
    let is_checking = app.session.adb_health_checking;
    let is_ready = !is_checking && report.is_some_and(AdbHealthReport::is_ready);
    let can_return = !app.session.adb_gate_blocked && is_ready;

    let (badge_text, badge_bg, badge_border, badge_fg) = if is_checking {
        (
            "● 检测中...",
            p.subcard_bg,
            p.border_hairline,
            p.text_secondary,
        )
    } else if is_ready {
        (
            "● ADB 正常",
            p.green_soft_bg,
            p.green_soft_border,
            p.green_text,
        )
    } else {
        ("● 未就绪", p.red_soft_bg, p.red_soft_border, p.red_text)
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
        .config
        .source_config
        .custom_adb_path
        .as_ref()
        .map(|p| p.display().to_string());

    let titlebar_right = div()
        .flex()
        .items_center()
        .gap_2()
        .child(theme_toggle_pill(
            app.config.glass_theme,
            cx.listener(|this, _, _, cx| this.toggle_theme(cx)),
        ))
        .children(can_return.then(|| {
            action_btn(
                p,
                "setup-back-launcher",
                "← 返回启动页",
                GlassBtnKind::Secondary,
                true,
                cx.listener(|this, _, window, cx| {
                    this.close_setup_guide(window, cx);
                }),
            )
        }));

    div()
        .flex_1()
        .min_h(px(0.0))
        .size_full()
        .flex()
        .flex_col()
        .child(unified_titlebar(p, "Android UI Inspector · 环境体检", titlebar_right))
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
                                .items_start()
                                .justify_between()
                                .gap_3()
                                .pb_3()
                                .border_b_1()
                                .border_color(p.divider)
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
                                                        .text_size(px(GlassType::HERO))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(p.text_primary)
                                                        .child("ADB 环境检查与配置说明"),
                                                )
                                                .child(
                                                    div()
                                                        .id("setup-health-badge")
                                                        .role(Role::Status)
                                                        .accessibility_id("setup-health-badge")
                                                        .aria_label(badge_text)
                                                        .px_2p5()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(badge_bg)
                                                        .border_1()
                                                        .border_color(badge_border)
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(badge_fg)
                                                        .child(badge_text),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_secondary)
                                                .child("端侧探针已内置，运行期仅依赖本机 adb 可用；检测通过后即可进入启动页。"),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(check_row(
                                    p,
                                    "1. ADB 可执行文件与版本",
                                    is_checking,
                                    bin_ok,
                                    bin_detail,
                                ))
                                .child(check_row(
                                    p,
                                    "2. ADB 服务响应 (adb devices)",
                                    is_checking,
                                    server_ok,
                                    server_detail,
                                )),
                        )
                        .child(
                            glass_subcard(p)
                                .p_4()
                                .gap_3()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_secondary)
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
                                                        .text_color(p.text_primary)
                                                        .child("方式一：macOS 使用 Homebrew 安装"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(GlassType::BODY))
                                                        .font_family(MONO_FONT)
                                                        .text_color(p.accent_text)
                                                        .child(BREW_INSTALL_CMD),
                                                ),
                                        )
                                        .child(action_btn(
                                            p,
                                            "setup-copy-brew",
                                            "复制命令",
                                            GlassBtnKind::Secondary,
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
                                        .pt_2p5()
                                        .border_t_1()
                                        .border_color(p.divider)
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
                                                        .text_color(p.text_primary)
                                                        .child("方式二：安装 Android Studio 或独立 Platform-Tools"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(p.text_tertiary)
                                                        .child("macOS 默认路径：~/Library/Android/sdk/platform-tools/adb"),
                                                ),
                                        )
                                        .child(action_btn(
                                            p,
                                            "setup-open-download",
                                            "打开官方下载页",
                                            GlassBtnKind::Secondary,
                                            true,
                                            cx.listener(|this, _, _, cx| {
                                                this.open_external_url(PLATFORM_TOOLS_URL, cx);
                                            }),
                                        )),
                                )
                                .child(
                                    div()
                                        .pt_2p5()
                                        .border_t_1()
                                        .border_color(p.divider)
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
                                                        .text_color(p.text_primary)
                                                        .child("方式三：手动指定已有 adb 可执行文件"),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .truncate()
                                                        .text_color(p.text_tertiary)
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
                                                    p,
                                                    "setup-pick-adb",
                                                    "选择 adb 路径…",
                                                    GlassBtnKind::Secondary,
                                                    true,
                                                    cx.listener(|this, _, window, cx| {
                                                        this.pick_adb_binary(window, cx);
                                                    }),
                                                ))
                                                .children(custom_adb_display.map(|_| {
                                                    action_btn(
                                                        p,
                                                        "setup-clear-adb",
                                                        "清除自定义路径",
                                                        GlassBtnKind::Secondary,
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
                                .text_color(p.text_tertiary)
                                .child("提示：连机调试前请在手机「开发者选项」中开启「USB 调试」，首次连接点击「允许 USB 调试」授权。"),
                        )
                        .child({
                            let recheck_btn = action_btn(
                                p,
                                "setup-recheck-btn",
                                if is_checking {
                                    "正在检测..."
                                } else {
                                    "重新检测"
                                },
                                if is_ready {
                                    GlassBtnKind::Secondary
                                } else {
                                    GlassBtnKind::Primary
                                },
                                !is_checking,
                                cx.listener(|this, _, window, cx| {
                                    this.run_adb_health_check(
                                        window,
                                        cx,
                                        this.session.adb_gate_blocked,
                                    );
                                }),
                            );
                            let recheck_slot = if is_ready {
                                div().flex_shrink_0().child(recheck_btn)
                            } else {
                                div().flex_1().child(recheck_btn.w_full())
                            };
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(recheck_slot)
                                .child(action_btn(
                                    p,
                                    "setup-restart-adb",
                                    if app.session.adb_restarting {
                                        "正在重启 ADB..."
                                    } else {
                                        "重启 ADB 服务"
                                    },
                                    GlassBtnKind::Secondary,
                                    !app.session.adb_restarting && !is_checking,
                                    cx.listener(|this, _, window, cx| {
                                        this.restart_adb_service(window, cx);
                                    }),
                                ))
                                .children(is_ready.then(|| {
                                    div().flex_1().child(
                                        action_btn(
                                            p,
                                            "setup-enter-launcher",
                                            "进入启动页 ↗",
                                            GlassBtnKind::Primary,
                                            true,
                                            cx.listener(|this, _, window, cx| {
                                                this.close_setup_guide(window, cx);
                                            }),
                                        )
                                        .w_full(),
                                    )
                                }))
                        }),
                )
                .overflow_y_scrollbar()
                .id("setup-guide-scroll"),
        )
}

fn check_row(
    p: GlassPalette,
    title: &str,
    checking: bool,
    ok: bool,
    detail: String,
) -> impl IntoElement {
    let (dot, dot_color, border) = if checking {
        ("◌", p.text_secondary, p.border_hairline)
    } else if ok {
        ("●", p.green, p.green_soft_border)
    } else {
        ("●", p.red, p.red_soft_border)
    };
    glass_subcard(p)
        .p_3()
        .border_color(border)
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_xs().text_color(dot_color).child(dot))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(title.to_string()),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(if ok || checking {
                    p.text_secondary
                } else {
                    p.red_text
                })
                .child(detail),
        )
}
