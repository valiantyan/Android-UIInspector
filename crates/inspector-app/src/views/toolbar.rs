use crate::state::{BusyOp, InspectorApp};
use crate::views::theme::{
    GlassBtnKind, GlassPalette, macos_traffic_light_gutter, theme_toggle_pill,
};
use crate::views::{action_btn, popover_surface};
use gpui::{
    Anchor, App, Background, ClickEvent, Context, Div, FontWeight, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Role, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, div, point, px,
};
use inspector_adb::ConnectionMode;

/// Dropdown trigger pill toggled on mouse-down (matching GPUI's capture-phase
/// `on_mouse_down_out` lifecycle so clicking an open trigger closes it instead
/// of reopening on mouse-up) while still advertising `Action::Click` for
/// accessibility and keyboard activation.
fn dropdown_btn(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: GlassBtnKind,
    on_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_keyboard_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let (bg, hover_bg, border, text_col) = match kind {
        GlassBtnKind::TintAmber => (
            Background::from(p.amber_soft_bg),
            Background::from(p.amber_soft_border),
            p.amber_soft_border,
            p.amber_text,
        ),
        GlassBtnKind::TintDanger => (
            Background::from(p.red_soft_bg),
            Background::from(p.red_soft_border),
            p.red_soft_border,
            p.red_text,
        ),
        GlassBtnKind::TintBlue => (
            Background::from(p.accent_soft_bg),
            Background::from(p.accent_soft_border),
            p.accent_soft_border,
            p.accent_text,
        ),
        _ => (
            p.pill_bg(),
            p.pill_hover_bg(),
            p.border_hairline,
            p.text_primary,
        ),
    };
    div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .px_3()
        .py_1()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(p.pill_shadows())
        .hover(move |s| s.bg(hover_bg).border_color(p.border_accent))
        .cursor_pointer()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_col)
        .on_mouse_down(MouseButton::Left, on_mouse_down)
        .on_click(move |ev, window, cx| {
            if !matches!(ev, ClickEvent::Mouse(_)) {
                on_keyboard_click(ev, window, cx);
            }
        })
        .child(label)
}

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let p = app.palette();
    let mode_badge = match app.connection_mode() {
        Some(ConnectionMode::AgentAttached) if app.probe_mismatch_warning().is_some() => (
            "⚠ 探针版本不匹配",
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        Some(ConnectionMode::AgentAttached) => (
            "● 探针已挂载",
            p.green_soft_bg,
            p.green_soft_border,
            p.green_text,
        ),
        Some(ConnectionMode::ReadOnlyFallback { .. }) => (
            "● 只读降级模式",
            p.amber_soft_bg,
            p.amber_soft_border,
            p.amber_text,
        ),
        None => ("○ 连接已断开", p.red_soft_bg, p.red_soft_border, p.red_text),
    };

    let target_label = app
        .selected_process_idx
        .and_then(|i| app.processes.get(i))
        .map(|proc_info| format!("{} (PID {})", proc_info.package_name, proc_info.pid))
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
    let is_read_only = matches!(
        app.connection_mode(),
        Some(ConnectionMode::ReadOnlyFallback { .. })
    );
    let is_refreshing = app.busy_op == BusyOp::RefreshingSnapshot;
    let can_reset_all =
        is_connected && !is_read_only && (app.dirty_edits || !app.edit_diffs.is_empty());
    let reset_all_label = if !app.dirty_nodes.is_empty() {
        format!("还原全部热改 ({})", app.dirty_nodes.len())
    } else {
        "还原全部热改".to_string()
    };
    let network_count = app.network_record_count();
    let network_btn_label = if network_count > 0 {
        format!("网络请求 ({network_count})")
    } else {
        "网络请求".to_string()
    };
    let network_btn_kind = if app.network_window.is_some() || network_count > 0 {
        GlassBtnKind::TintBlue
    } else {
        GlassBtnKind::Secondary
    };

    let left_bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(action_btn(
            p,
            "btn-back-launcher",
            "← 切换 App",
            GlassBtnKind::Secondary,
            true,
            cx.listener(|this, _, window, cx| this.back_to_launcher(window, cx)),
        ))
        .child({
            let full_target = format!("{device_label} · {target_label}");
            let was_open = app.show_process_switcher;
            div()
                .relative()
                .child(
                    div()
                        .id("workspace-target-label")
                        .role(Role::Label)
                        .accessibility_id("workspace-target-label")
                        .aria_label(full_target.clone())
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(p.accent_soft_bg)
                        .border_1()
                        .border_color(p.accent_soft_border)
                        .shadow(p.pill_shadows())
                        .hover(move |s| s.border_color(p.border_accent))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.accent_text)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if this.show_process_switcher == was_open {
                                    let next = !was_open;
                                    this.close_popovers();
                                    this.show_process_switcher = next;
                                    cx.notify();
                                }
                            }),
                        )
                        .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                            if !matches!(ev, ClickEvent::Mouse(_)) {
                                let next = !this.show_process_switcher;
                                this.close_popovers();
                                this.show_process_switcher = next;
                                cx.notify();
                            }
                        }))
                        .child(format!("{full_target} ▾")),
                )
                .children(app.show_process_switcher.then(|| {
                    let menu = div()
                        .id("popover-process-switcher")
                        .role(Role::Dialog)
                        .accessibility_id("popover-process-switcher")
                        .w(px(290.0))
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .p_1p5()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .text_xs()
                        .children(app.processes.iter().enumerate().map(|(idx, proc_info)| {
                            let active = app.selected_process_idx == Some(idx);
                            let label = proc_info.display_label();
                            let item_id = SharedString::from(format!("quick-proc-{idx}"));
                            div()
                                .id(item_id.clone())
                                .role(Role::Button)
                                .accessibility_id(item_id)
                                .aria_label(label.clone())
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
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
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.show_process_switcher = false;
                                    if !active {
                                        this.connect_process(idx, window, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(label)
                        }));
                    div().absolute().left_0().top_full().child(popover_surface(
                        p,
                        Anchor::TopLeft,
                        point(px(0.0), px(6.0)),
                        menu,
                        cx.listener(|this, _, _, cx| {
                            this.show_process_switcher = false;
                            cx.notify();
                        }),
                    ))
                }))
        })
        .child(
            div()
                .id("workspace-mode-badge")
                .role(Role::Status)
                .accessibility_id("workspace-mode-badge")
                .aria_label(mode_badge.0)
                .px_2p5()
                .py_1()
                .rounded_full()
                .bg(mode_badge.1)
                .border_1()
                .border_color(mode_badge.2)
                .text_color(mode_badge.3)
                .font_weight(FontWeight::MEDIUM)
                .text_xs()
                .child(mode_badge.0),
        )
        .children(
            (!is_connected && app.last_connected_pkg.is_some()).then(|| {
                action_btn(
                    p,
                    "btn-reconnect-app",
                    if app.is_busy() {
                        "重连中..."
                    } else {
                        "重新附着 ↻"
                    },
                    GlassBtnKind::Primary,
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
            p,
            "btn-open-adb-window",
            "ADB 命令",
            if app.adb_window.is_some() {
                GlassBtnKind::TintBlue
            } else {
                GlassBtnKind::Secondary
            },
            true,
            cx.listener(|this, _, _, cx| this.open_or_focus_adb_window(cx)),
        ))
        .child(action_btn(
            p,
            "btn-open-network-window",
            network_btn_label,
            network_btn_kind,
            true,
            cx.listener(|this, _, _, cx| this.open_or_focus_network_window(cx)),
        ))
        .child(action_btn(
            p,
            "btn-refresh-snap",
            if is_refreshing {
                "刷新中…"
            } else if cfg!(target_os = "macos") {
                "刷新 (⌘R)"
            } else {
                "刷新 (Ctrl+R)"
            },
            GlassBtnKind::Secondary,
            is_connected && !is_refreshing,
            cx.listener(|this, _, window, cx| this.refresh_snapshot(None, window, cx)),
        ))
        .child(action_btn(
            p,
            "btn-auto-sync",
            if app.auto_refresh && !is_read_only {
                "自动同步: 开"
            } else {
                "自动同步: 关"
            },
            if app.auto_refresh && !is_read_only {
                GlassBtnKind::TintGreen
            } else {
                GlassBtnKind::Secondary
            },
            !is_read_only,
            cx.listener(|this, _, _, cx| {
                this.auto_refresh = !this.auto_refresh;
                this.source_config.auto_refresh = this.auto_refresh;
                this.save_source_config(cx);
                this.sync_auto_refresh_to_session(cx);
                cx.notify();
            }),
        ))
        .child(action_btn(
            p,
            "btn-reset-all",
            reset_all_label,
            if can_reset_all {
                GlassBtnKind::TintAmber
            } else {
                GlassBtnKind::Secondary
            },
            can_reset_all,
            cx.listener(|this, _, window, cx| this.reset_all_edits(window, cx)),
        ))
        .child({
            let was_open = app.show_ide_menu;
            div()
                .relative()
                .child(dropdown_btn(
                    p,
                    "btn-ide",
                    format!("IDE: {} ▾", app.source_config.ide_display_name()),
                    GlassBtnKind::Secondary,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.show_ide_menu == was_open {
                            let next = !was_open;
                            this.close_popovers();
                            this.show_ide_menu = next;
                            cx.notify();
                        }
                    }),
                    cx.listener(|this, _, _, cx| {
                        let next = !this.show_ide_menu;
                        this.close_popovers();
                        this.show_ide_menu = next;
                        cx.notify();
                    }),
                ))
                .children(app.show_ide_menu.then(|| {
                    let menu = div()
                        .id("popover-ide-menu")
                        .role(Role::Dialog)
                        .accessibility_id("popover-ide-menu")
                        .w(px(230.0))
                        .max_h(px(320.0))
                        .overflow_y_scroll()
                        .p_1p5()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(app.installed_ides.iter().enumerate().map(|(idx, path)| {
                            let label = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            let path_owned = path.clone();
                            let item_id = SharedString::from(format!("ide-opt-{idx}"));
                            div()
                                .id(item_id.clone())
                                .role(Role::Button)
                                .accessibility_id(item_id)
                                .aria_label(label.clone())
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
                                .text_color(p.text_primary)
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_ide_menu = false;
                                    this.source_config.ide_path = Some(path_owned.clone());
                                    this.save_source_config(cx);
                                    let ide_name = this.source_config.ide_display_name();
                                    this.set_status(
                                        crate::state::StatusLevel::Success,
                                        format!("代码跳转 IDE 已设为 {ide_name}"),
                                    );
                                    cx.notify();
                                }))
                                .child(label)
                        }))
                        .child(
                            div()
                                .id("ide-opt-browse")
                                .role(Role::Button)
                                .accessibility_id("ide-opt-browse")
                                .aria_label("选择其他 IDE…")
                                .mt_0p5()
                                .pt_1p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
                                .border_t_1()
                                .border_color(p.divider)
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .cursor_pointer()
                                .text_color(p.accent_text)
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_ide_menu = false;
                                    this.pick_ide_app(window, cx);
                                }))
                                .child("选择其他 IDE…"),
                        );
                    div().absolute().right_0().top_full().child(popover_surface(
                        p,
                        Anchor::TopRight,
                        point(px(0.0), px(6.0)),
                        menu,
                        cx.listener(|this, _, _, cx| {
                            this.show_ide_menu = false;
                            cx.notify();
                        }),
                    ))
                }))
        })
        .child(theme_toggle_pill(
            app.glass_theme,
            cx.listener(|this, _, _, cx| this.toggle_theme(cx)),
        ));

    let current_root = app.current_project_root();
    let has_source = app.has_valid_source_root();
    let root_missing = app.is_source_root_missing();
    let root_btn_label = current_root
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|n| {
            if root_missing {
                format!("⚠ 源码失效: {} ▾", n.to_string_lossy())
            } else {
                format!("源码: {} ▾", n.to_string_lossy())
            }
        })
        .unwrap_or_else(|| "关联源码目录…".to_string());
    let root_btn_kind = if root_missing {
        GlassBtnKind::TintDanger
    } else if current_root.is_some() {
        GlassBtnKind::Secondary
    } else {
        GlassBtnKind::TintAmber
    };

    let page_strip = div()
        .px_3p5()
        .py_1()
        .border_t_1()
        .border_color(p.divider)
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
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("当前页面"),
                )
                .children(
                    (!is_read_only)
                        .then_some(app.cached_page_badges.as_slice())
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(idx, badge)| {
                            let (tag_bg, tag_border, tag_fg) = match badge.kind {
                                "Activity" => {
                                    (p.accent_soft_bg, p.accent_soft_border, p.accent_text)
                                }
                                "Fragment" => (p.teal_soft_bg, p.teal_soft_border, p.teal_text),
                                "Dialog" => (p.amber_soft_bg, p.amber_soft_border, p.amber_text),
                                "PopupWindow" => {
                                    (p.purple_soft_bg, p.purple_soft_border, p.purple_text)
                                }
                                _ => (p.subcard_bg, p.border_hairline, p.text_secondary),
                            };
                            let fqcn = badge.fqcn.clone();
                            let kind = badge.kind;
                            let badge_id = SharedString::from(format!("page-badge-{idx}"));
                            let badge_aria = format!("{} {}", badge.kind, badge.short_name);
                            let base = div()
                                .id(badge_id.clone())
                                .role(Role::Button)
                                .accessibility_id(badge_id)
                                .aria_label(badge_aria)
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.subcard_bg)
                                .border_1()
                                .border_color(if has_source {
                                    tag_border
                                } else {
                                    p.border_hairline
                                })
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .child(
                                    div()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(tag_bg)
                                        .text_color(tag_fg)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(badge.kind),
                                )
                                .child(
                                    div()
                                        .text_color(if has_source {
                                            p.accent_text
                                        } else {
                                            p.text_secondary
                                        })
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if has_source {
                                            format!("{} ↗", badge.short_name)
                                        } else {
                                            badge.short_name.clone()
                                        }),
                                );
                            if has_source {
                                base.hover(move |s| s.border_color(p.border_accent))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.jump_to_fqcn(&fqcn, kind, window, cx);
                                    }))
                            } else {
                                base
                            }
                        }),
                ),
        )
        .child({
            let was_open = app.show_source_menu;
            div()
                .relative()
                .child(dropdown_btn(
                    p,
                    "btn-workspace-source-root",
                    root_btn_label,
                    root_btn_kind,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.show_source_menu == was_open {
                            let next = !was_open;
                            this.close_popovers();
                            this.show_source_menu = next;
                            if next {
                                this.refresh_source_root_validity(true, cx);
                            }
                            cx.notify();
                        }
                    }),
                    cx.listener(|this, _, _, cx| {
                        let next = !this.show_source_menu;
                        this.close_popovers();
                        this.show_source_menu = next;
                        if next {
                            this.refresh_source_root_validity(true, cx);
                        }
                        cx.notify();
                    }),
                ))
                .children(app.show_source_menu.then(|| {
                    let menu = div()
                        .id("popover-source-menu")
                        .role(Role::Dialog)
                        .accessibility_id("popover-source-menu")
                        .w(px(290.0))
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .p_1p5()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(current_root.as_ref().map(|path| {
                            div()
                                .px_2p5()
                                .py_1()
                                .text_color(if root_missing {
                                    p.red_text
                                } else {
                                    p.text_tertiary
                                })
                                .truncate()
                                .child(path.display().to_string())
                        }))
                        .children(
                            app.source_config
                                .recent_roots
                                .iter()
                                .enumerate()
                                .take(5)
                                .map(|(idx, r)| {
                                    let path_owned = r.clone();
                                    let label = r
                                        .file_name()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_else(|| r.display().to_string());
                                    let item_id = SharedString::from(format!("src-recent-{idx}"));
                                    let text = format!("切换: {label}");
                                    div()
                                        .id(item_id.clone())
                                        .role(Role::Button)
                                        .accessibility_id(item_id)
                                        .aria_label(text.clone())
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(9.0))
                                        .text_color(p.text_primary)
                                        .hover(move |s| s.bg(p.row_hover_bg))
                                        .cursor_pointer()
                                        .child(text)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.show_source_menu = false;
                                            this.set_project_root_dir(path_owned.clone(), cx);
                                        }))
                                }),
                        )
                        .child(
                            div()
                                .id("src-menu-pick")
                                .role(Role::Button)
                                .accessibility_id("src-menu-pick")
                                .aria_label("更换源码目录…")
                                .mt_0p5()
                                .pt_1p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
                                .border_t_1()
                                .border_color(p.divider)
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .cursor_pointer()
                                .text_color(p.accent_text)
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_source_menu = false;
                                    this.pick_project_root(window, cx);
                                }))
                                .child("更换源码目录…"),
                        )
                        .children(current_root.as_ref().map(|_| {
                            div()
                                .id("src-menu-reindex")
                                .role(Role::Button)
                                .accessibility_id("src-menu-reindex")
                                .aria_label("重建源码索引")
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
                                .text_color(p.text_primary)
                                .hover(move |s| s.bg(p.row_hover_bg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_source_menu = false;
                                    this.rebuild_source_index(cx);
                                }))
                                .child("重建源码索引")
                        }))
                        .children(current_root.as_ref().map(|_| {
                            div()
                                .id("src-menu-clear")
                                .role(Role::Button)
                                .accessibility_id("src-menu-clear")
                                .aria_label("清除关联")
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(9.0))
                                .hover(move |s| s.bg(p.red_soft_bg))
                                .cursor_pointer()
                                .text_color(p.red_text)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_source_menu = false;
                                    this.clear_project_root(cx);
                                }))
                                .child("清除关联")
                        }));
                    div().absolute().right_0().top_full().child(popover_surface(
                        p,
                        Anchor::TopRight,
                        point(px(0.0), px(6.0)),
                        menu,
                        cx.listener(|this, _, _, cx| {
                            this.show_source_menu = false;
                            cx.notify();
                        }),
                    ))
                }))
        });

    div()
        .w_full()
        .bg(p.chrome_bar_bg)
        .border_b_1()
        .border_color(p.divider)
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .min_h(px(42.0))
                .pl(px(macos_traffic_light_gutter()))
                .pr_3p5()
                .py_1p5()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .window_control_area(WindowControlArea::Drag)
                .child(left_bar)
                .child(controls_bar),
        )
        .child(page_strip)
}
