use crate::state::{BusyOp, InspectorApp};
use crate::views::{action_btn, popover_surface};
use gpui::{
    Anchor, App, ClickEvent, Context, Div, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, div, point, px, rgb,
};
use inspector_adb::ConnectionMode;

/// Dropdown trigger button toggled on mouse-down (matching GPUI's capture-phase
/// `on_mouse_down_out` lifecycle so clicking an open trigger closes it instead
/// of reopening on mouse-up) while still advertising `Action::Click` for
/// accessibility and keyboard activation.
fn dropdown_btn(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    bg_color: Rgba,
    on_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_keyboard_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(bg_color)
        .border_1()
        .border_color(rgb(0x334155))
        .hover(|s| s.border_color(rgb(0x38bdf8)))
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(0xf8fafc))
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
            let was_open = app.show_process_switcher;
            div()
                .relative()
                .child(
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
                        .hover(|s| s.border_color(rgb(0x38bdf8)))
                        .cursor_pointer()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0x93c5fd))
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
                        .w(px(280.0))
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x0f172a))
                        .border_1()
                        .border_color(rgb(0x38bdf8))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(app.processes.iter().enumerate().map(|(idx, p)| {
                            let active = app.selected_process_idx == Some(idx);
                            let label = p.display_label();
                            let item_id = SharedString::from(format!("quick-proc-{idx}"));
                            div()
                                .id(item_id.clone())
                                .role(Role::Button)
                                .accessibility_id(item_id)
                                .aria_label(label.clone())
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(if active { rgb(0x1d4ed8) } else { rgb(0x0f172a) })
                                .hover(|s| s.bg(rgb(0x1e293b)))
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
                        Anchor::TopLeft,
                        point(px(0.0), px(4.0)),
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
            if is_refreshing {
                "刷新中…"
            } else if cfg!(target_os = "macos") {
                "刷新 (⌘R)"
            } else {
                "刷新 (Ctrl+R)"
            },
            rgb(0x1e293b),
            is_connected && !is_refreshing,
            cx.listener(|this, _, window, cx| this.refresh_snapshot(None, window, cx)),
        ))
        .child(action_btn(
            "btn-auto-sync",
            if app.auto_refresh && !is_read_only {
                "自动同步: 开"
            } else {
                "自动同步: 关"
            },
            if app.auto_refresh && !is_read_only {
                rgb(0x0f766e)
            } else {
                rgb(0x334155)
            },
            !is_read_only,
            cx.listener(|this, _, _, cx| {
                this.auto_refresh = !this.auto_refresh;
                this.source_config.auto_refresh = this.auto_refresh;
                this.save_source_config(cx);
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
            reset_all_label,
            if can_reset_all {
                rgb(0x9a3412)
            } else {
                rgb(0x0f172a)
            },
            can_reset_all,
            cx.listener(|this, _, window, cx| this.reset_all_edits(window, cx)),
        ))
        .child({
            let was_open = app.show_ide_menu;
            div()
                .relative()
                .child(dropdown_btn(
                    "btn-ide",
                    format!("IDE: {} ▾", app.source_config.ide_display_name()),
                    rgb(0x1e293b),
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
                        .w(px(220.0))
                        .max_h(px(320.0))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x0f172a))
                        .border_1()
                        .border_color(rgb(0x38bdf8))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(app.installed_ides.iter().enumerate().map(|(idx, path)| {
                            let label = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            let p = path.clone();
                            let item_id = SharedString::from(format!("ide-opt-{idx}"));
                            div()
                                .id(item_id.clone())
                                .role(Role::Button)
                                .accessibility_id(item_id)
                                .aria_label(label.clone())
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(0x1e293b)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_ide_menu = false;
                                    this.source_config.ide_path = Some(p.clone());
                                    this.save_source_config(cx);
                                    this.status_text = format!(
                                        "代码跳转 IDE 已设为 {}",
                                        this.source_config.ide_display_name()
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
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .border_t_1()
                                .border_color(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x1e293b)))
                                .cursor_pointer()
                                .text_color(rgb(0x38bdf8))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.show_ide_menu = false;
                                    this.pick_ide_app(window, cx);
                                }))
                                .child("选择其他 IDE…"),
                        );
                    div().absolute().right_0().top_full().child(popover_surface(
                        Anchor::TopRight,
                        point(px(0.0), px(4.0)),
                        menu,
                        cx.listener(|this, _, _, cx| {
                            this.show_ide_menu = false;
                            cx.notify();
                        }),
                    ))
                }))
        });

    let current_root = app.current_project_root();
    let root_missing = current_root.as_ref().is_some_and(|p| !p.is_dir());
    let root_btn_label = current_root
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| {
            if root_missing {
                format!("⚠ 源码失效: {} ▾", n.to_string_lossy())
            } else {
                format!("源码: {} ▾", n.to_string_lossy())
            }
        })
        .unwrap_or_else(|| "关联源码目录…".to_string());
    let root_btn_bg = if root_missing {
        rgb(0x7f1d1d)
    } else if current_root.is_some() {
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
                    (!is_read_only)
                        .then_some(app.cached_page_badges.as_slice())
                        .into_iter()
                        .flatten()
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
                            let has_source = app.has_valid_source_root();
                            let base = div()
                                .id(badge_id.clone())
                                .role(Role::Button)
                                .accessibility_id(badge_id)
                                .aria_label(badge_aria)
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .bg(rgb(0x1e293b))
                                .border_1()
                                .border_color(if has_source { tag_bg } else { rgb(0x334155) })
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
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
                                        .text_color(if has_source {
                                            rgb(0x7dd3fc)
                                        } else {
                                            rgb(0x94a3b8)
                                        })
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(if has_source {
                                            format!("{} ↗", badge.short_name)
                                        } else {
                                            badge.short_name.clone()
                                        }),
                                );
                            if has_source {
                                base.hover(|s| s.border_color(rgb(0x38bdf8)))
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
                    "btn-workspace-source-root",
                    root_btn_label,
                    root_btn_bg,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.show_source_menu == was_open {
                            let next = !was_open;
                            this.close_popovers();
                            this.show_source_menu = next;
                            cx.notify();
                        }
                    }),
                    cx.listener(|this, _, _, cx| {
                        let next = !this.show_source_menu;
                        this.close_popovers();
                        this.show_source_menu = next;
                        cx.notify();
                    }),
                ))
                .children(app.show_source_menu.then(|| {
                    let menu = div()
                        .id("popover-source-menu")
                        .role(Role::Dialog)
                        .accessibility_id("popover-source-menu")
                        .w(px(280.0))
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .p_1()
                        .rounded_md()
                        .bg(rgb(0x0f172a))
                        .border_1()
                        .border_color(rgb(0x38bdf8))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .text_xs()
                        .children(current_root.as_ref().map(|p| {
                            div()
                                .px_2()
                                .py_1()
                                .text_color(if root_missing {
                                    rgb(0xfca5a5)
                                } else {
                                    rgb(0x94a3b8)
                                })
                                .truncate()
                                .child(p.display().to_string())
                        }))
                        .children(
                            app.source_config
                                .recent_roots
                                .iter()
                                .enumerate()
                                .take(5)
                                .map(|(idx, r)| {
                                    let p = r.clone();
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
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .hover(|s| s.bg(rgb(0x1e293b)))
                                        .cursor_pointer()
                                        .child(text)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.show_source_menu = false;
                                            this.set_project_root_dir(p.clone(), cx);
                                        }))
                                }),
                        )
                        .child(
                            div()
                                .id("src-menu-pick")
                                .role(Role::Button)
                                .accessibility_id("src-menu-pick")
                                .aria_label("更换源码目录…")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .border_t_1()
                                .border_color(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x1e293b)))
                                .cursor_pointer()
                                .text_color(rgb(0x38bdf8))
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
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(0x1e293b)))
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
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .hover(|s| s.bg(rgb(0x7f1d1d)))
                                .cursor_pointer()
                                .text_color(rgb(0xfca5a5))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_source_menu = false;
                                    this.clear_project_root(cx);
                                }))
                                .child("清除关联")
                        }));
                    div().absolute().right_0().top_full().child(popover_surface(
                        Anchor::TopRight,
                        point(px(0.0), px(4.0)),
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
