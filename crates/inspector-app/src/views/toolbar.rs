use crate::platform::primary_shortcut_prefix;
use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::state::{BusyOp, InspectorApp, PanelMask};
use crate::views::action_btn;
use crate::views::glass_chrome::{glass_dropdown_btn, window_titlebar_frame};
use crate::views::theme::{GlassBtnKind, GlassType, theme_toggle_pill};
use crate::views::toolbar_popovers::{
    render_ide_menu_popover, render_process_switcher_popover, render_readonly_reason_popover,
    render_source_menu_popover,
};
use gpui::{
    ClickEvent, Context, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use inspector_adb::ConnectionMode;

pub const TOOLBAR_HEIGHT_PX: f32 = 80.0;

/// Isolated definite-size `.cached()` top workspace toolbar panel (44px primary titlebar + 36px
/// page/source strip). Deferred popovers remain unclipped above lower workspace panes.
pub struct ToolbarPanel {
    app: Entity<InspectorApp>,
}

impl ToolbarPanel {
    pub fn new(app: Entity<InspectorApp>) -> Self {
        Self { app }
    }
}

impl Render for ToolbarPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::Toolbar);

        let app_entity = self.app.clone();
        let app = self.app.read(cx);
        let p = app.palette();
        let (mode_text, mode_dot, mode_bg, mode_border, mode_fg) = match app.connection_mode() {
            Some(ConnectionMode::AgentAttached) if app.probe_mismatch_warning().is_some() => (
                "探针版本不匹配",
                p.amber,
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            ),
            Some(ConnectionMode::AgentAttached) => (
                "探针已挂载",
                p.green,
                p.green_soft_bg,
                p.green_soft_border,
                p.green_text,
            ),
            Some(ConnectionMode::ReadOnlyFallback { .. }) => (
                "只读降级模式",
                p.amber,
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            ),
            None if app.session.supervisor.is_healing() => (
                "自动重连中...",
                p.amber,
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            ),
            None => (
                "连接已断开",
                p.red,
                p.red_soft_bg,
                p.red_soft_border,
                p.red_text,
            ),
        };

        let target_label = app
            .session
            .selected_process_idx
            .and_then(|i| app.session.processes.get(i))
            .map(|proc_info| format!("{} (PID {})", proc_info.package_name, proc_info.pid))
            .or_else(|| {
                app.snapshot
                    .snapshot
                    .as_ref()
                    .map(|s| format!("{} (PID {})", s.package_name(), s.pid))
            })
            .unwrap_or_else(|| "未选择应用".into());

        let device_label = app
            .session
            .selected_device_idx
            .and_then(|i| app.session.devices.get(i))
            .map(|d| d.model.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "Android".into());

        let is_connected = app.session.session.is_some();
        let is_read_only = matches!(
            app.connection_mode(),
            Some(ConnectionMode::ReadOnlyFallback { .. })
        );
        let supports_auto_sync = app
            .session
            .session
            .as_ref()
            .is_some_and(|s| s.supports_auto_sync());
        let is_refreshing = app.session.busy_op == BusyOp::RefreshingSnapshot;
        let is_busy = app.is_busy();
        let can_reset_all = is_connected
            && !is_read_only
            && (app.edits.dirty_edits || !app.edits.edit_diffs.is_empty());
        let reset_all_label = if !app.edits.dirty_nodes.is_empty() {
            format!("还原热改 ({})", app.edits.dirty_nodes.len())
        } else {
            "还原全部热改".to_string()
        };
        let network_count = app.network_record_count();
        let network_btn_label = if network_count > 0 {
            format!("网络请求 ({network_count})")
        } else {
            "网络请求".to_string()
        };
        let network_btn_kind = if app.network_window_visible || network_count > 0 {
            GlassBtnKind::TintBlue
        } else {
            GlassBtnKind::Secondary
        };
        let adb_btn_kind = if app.adb_window_visible {
            GlassBtnKind::TintBlue
        } else {
            GlassBtnKind::Secondary
        };

        let app_back = app_entity.clone();
        let app_reconn = app_entity.clone();
        let left_bar = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1p5()
            .child(action_btn(
                p,
                "btn-back-launcher",
                "← 切换 App",
                GlassBtnKind::Secondary,
                true,
                move |_, window, cx| {
                    app_back.update(cx, |this, cx| this.back_to_launcher(window, cx));
                },
            ))
            .child({
                let full_target = format!("{device_label} · {target_label}");
                let was_open = app.show_process_switcher;
                let app_md = app_entity.clone();
                let app_ck = app_entity.clone();
                div()
                    .relative()
                    .min_w(px(110.0))
                    .max_w(px(340.0))
                    .flex_shrink(1.0)
                    .child(
                        div()
                            .id("workspace-target-label")
                            .role(Role::Button)
                            .accessibility_id("workspace-target-label")
                            .aria_label(full_target.clone())
                            .w_full()
                            .min_w_0()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(p.accent_soft_bg)
                            .border_1()
                            .border_color(p.accent_soft_border)
                            .shadow(p.pill_shadows())
                            .hover(move |s| {
                                s.bg(p.accent_hover_bg).border_color(p.accent_hover_border)
                            })
                            .active(|s| s.opacity(0.84))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(GlassType::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.accent_text)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                app_md.update(cx, |this, cx| {
                                    if this.show_process_switcher == was_open {
                                        let next = !was_open;
                                        this.close_popovers();
                                        this.show_process_switcher = next;
                                        if next {
                                            this.refresh_workspace_processes(cx);
                                        }
                                        this.notify_panels(
                                            PanelMask::TOOLBAR | PanelMask::CANVAS,
                                            cx,
                                        );
                                    }
                                });
                            })
                            .on_click(move |ev: &ClickEvent, _, cx| {
                                if !matches!(ev, ClickEvent::Mouse(_)) {
                                    app_ck.update(cx, |this, cx| {
                                        let next = !this.show_process_switcher;
                                        this.close_popovers();
                                        this.show_process_switcher = next;
                                        if next {
                                            this.refresh_workspace_processes(cx);
                                        }
                                        this.notify_panels(
                                            PanelMask::TOOLBAR | PanelMask::CANVAS,
                                            cx,
                                        );
                                    });
                                }
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(mode_dot),
                            )
                            .child(div().min_w_0().flex_1().truncate().child(full_target))
                            .child(div().flex_shrink_0().child("▾")),
                    )
                    .children(
                        app.show_process_switcher
                            .then(|| render_process_switcher_popover(app_entity.clone(), app, p)),
                    )
            })
            .children(
                (!is_connected && app.session.last_connected_pkg.is_some()).then(|| {
                    action_btn(
                        p,
                        "btn-reconnect-app",
                        if is_busy {
                            "重连中..."
                        } else {
                            "重新附着 ↻"
                        },
                        GlassBtnKind::Primary,
                        !is_busy,
                        move |_, window, cx| {
                            app_reconn.update(cx, |this, cx| this.reconnect_last_app(window, cx));
                        },
                    )
                }),
            );

        let app_adb = app_entity.clone();
        let app_net = app_entity.clone();
        let app_ref = app_entity.clone();
        let app_sync = app_entity.clone();
        let app_reset = app_entity.clone();
        let app_theme = app_entity.clone();
        let prefix = primary_shortcut_prefix();
        let controls_bar = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1p5()
            .child(action_btn(
                p,
                "btn-open-adb-window",
                "ADB 命令",
                adb_btn_kind,
                true,
                move |_, _, cx| {
                    app_adb.update(cx, |this, cx| this.open_or_focus_adb_window(cx));
                },
            ))
            .child(action_btn(
                p,
                "btn-open-network-window",
                network_btn_label,
                network_btn_kind,
                true,
                move |_, _, cx| {
                    app_net.update(cx, |this, cx| this.open_or_focus_network_window(cx));
                },
            ))
            .child(action_btn(
                p,
                "btn-refresh-snap",
                if is_refreshing {
                    "刷新中…".to_string()
                } else {
                    format!("刷新 ({prefix}R)")
                },
                GlassBtnKind::Secondary,
                is_connected && !is_refreshing,
                move |_, window, cx| {
                    app_ref.update(cx, |this, cx| this.refresh_snapshot(None, window, cx));
                },
            ))
            .child(action_btn(
                p,
                "btn-auto-sync",
                if app.session.auto_refresh && supports_auto_sync {
                    "自动同步: 开"
                } else {
                    "自动同步: 关"
                },
                if app.session.auto_refresh && supports_auto_sync {
                    GlassBtnKind::TintGreen
                } else {
                    GlassBtnKind::Secondary
                },
                supports_auto_sync,
                move |_, _, cx| {
                    app_sync.update(cx, |this, cx| {
                        this.session.auto_refresh = !this.session.auto_refresh;
                        this.config.source_config.auto_refresh = this.session.auto_refresh;
                        this.save_source_config(cx);
                        this.sync_auto_refresh_to_session(cx);
                        this.notify_panels(PanelMask::TOOLBAR, cx);
                    });
                },
            ))
            .children(can_reset_all.then(|| {
                action_btn(
                    p,
                    "btn-reset-all",
                    reset_all_label,
                    GlassBtnKind::TintAmber,
                    true,
                    move |_, window, cx| {
                        app_reset.update(cx, |this, cx| this.reset_all_edits(window, cx));
                    },
                )
            }))
            .child(theme_toggle_pill(
                app.config.glass_theme,
                move |_, _, cx| {
                    app_theme.update(cx, |this, cx| this.toggle_theme(cx));
                },
            ));

        let current_root = app.current_project_root();
        let has_source = app.has_valid_source_root();
        let root_missing = app.is_source_root_missing();
        let root_btn_label = current_root
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|n| {
                if root_missing {
                    format!("源码失效: {} ▾", n.to_string_lossy())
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

        let ide_control = {
            let was_open = app.show_ide_menu;
            let app_md = app_entity.clone();
            let app_ck = app_entity.clone();
            div()
                .relative()
                .child(glass_dropdown_btn(
                    p,
                    "btn-ide",
                    format!("IDE: {} ▾", app.config.source_config.ide_display_name()),
                    GlassBtnKind::Secondary,
                    true,
                    move |_, _, cx| {
                        cx.stop_propagation();
                        app_md.update(cx, |this, cx| {
                            if this.show_ide_menu == was_open {
                                let next = !was_open;
                                this.close_popovers();
                                this.show_ide_menu = next;
                                this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                            }
                        });
                    },
                    move |_, _, cx| {
                        app_ck.update(cx, |this, cx| {
                            let next = !this.show_ide_menu;
                            this.close_popovers();
                            this.show_ide_menu = next;
                            this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                        });
                    },
                ))
                .children(
                    app.show_ide_menu
                        .then(|| render_ide_menu_popover(app_entity.clone(), app, p)),
                )
        };

        let source_control = {
            let was_open = app.show_source_menu;
            let app_md = app_entity.clone();
            let app_ck = app_entity.clone();
            div()
                .relative()
                .child(glass_dropdown_btn(
                    p,
                    "btn-workspace-source-root",
                    root_btn_label,
                    root_btn_kind,
                    true,
                    move |_, _, cx| {
                        cx.stop_propagation();
                        app_md.update(cx, |this, cx| {
                            if this.show_source_menu == was_open {
                                let next = !was_open;
                                this.close_popovers();
                                this.show_source_menu = next;
                                if next {
                                    this.refresh_source_root_validity(true, cx);
                                }
                                this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                            }
                        });
                    },
                    move |_, _, cx| {
                        app_ck.update(cx, |this, cx| {
                            let next = !this.show_source_menu;
                            this.close_popovers();
                            this.show_source_menu = next;
                            if next {
                                this.refresh_source_root_validity(true, cx);
                            }
                            this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                        });
                    },
                ))
                .children(app.show_source_menu.then(|| {
                    render_source_menu_popover(
                        app_entity.clone(),
                        app,
                        p,
                        current_root.clone(),
                        root_missing,
                    )
                }))
        };

        let mode_badge_el = if let Some(ConnectionMode::ReadOnlyFallback { reason }) =
            app.connection_mode()
        {
            let was_open = app.show_readonly_reason_popover;
            let reason_owned = reason.clone();
            let app_md = app_entity.clone();
            let app_ck = app_entity.clone();
            div()
                .relative()
                .flex_shrink_0()
                .child(
                    div()
                        .id("workspace-mode-badge")
                        .role(Role::Button)
                        .accessibility_id("workspace-mode-badge")
                        .aria_label("只读降级模式 · 原因")
                        .aria_expanded(was_open)
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(mode_bg)
                        .border_1()
                        .border_color(mode_border)
                        .hover(move |s| s.border_color(p.amber_hover_border))
                        .cursor_pointer()
                        .text_color(mode_fg)
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px(GlassType::CAPTION))
                        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            app_md.update(cx, |this, cx| {
                                if this.show_readonly_reason_popover == was_open {
                                    let next = !was_open;
                                    this.close_popovers();
                                    this.show_readonly_reason_popover = next;
                                    this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                                }
                            });
                        })
                        .on_click(move |ev: &ClickEvent, _, cx| {
                            if !matches!(ev, ClickEvent::Mouse(_)) {
                                app_ck.update(cx, |this, cx| {
                                    let next = !this.show_readonly_reason_popover;
                                    this.close_popovers();
                                    this.show_readonly_reason_popover = next;
                                    this.notify_panels(PanelMask::TOOLBAR | PanelMask::CANVAS, cx);
                                });
                            }
                        })
                        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(mode_dot))
                        .child("只读降级模式 · 原因 ▾"),
                )
                .children(
                    app.show_readonly_reason_popover.then(|| {
                        render_readonly_reason_popover(app_entity.clone(), p, reason_owned)
                    }),
                )
                .into_any_element()
        } else {
            div()
                .id("workspace-mode-badge")
                .role(Role::Status)
                .accessibility_id("workspace-mode-badge")
                .aria_label(mode_text)
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_0p5()
                .rounded_full()
                .bg(mode_bg)
                .border_1()
                .border_color(mode_border)
                .text_color(mode_fg)
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(GlassType::CAPTION))
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(mode_dot))
                .child(mode_text)
                .into_any_element()
        };

        let page_badges_row = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(GlassType::CAPTION))
                    .text_color(p.text_tertiary)
                    .child("当前页面"),
            )
            .children(
                (!is_read_only)
                    .then_some(app.snapshot.cached_page_badges.as_slice())
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .map(|(idx, badge)| {
                        let (tag_bg, tag_border, tag_fg) = match badge.kind {
                            "Activity" => (p.accent_soft_bg, p.accent_soft_border, p.accent_text),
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
                        let app_jump = app_entity.clone();
                        let base = div()
                            .id(badge_id.clone())
                            .role(Role::Button)
                            .accessibility_id(badge_id)
                            .aria_label(badge_aria)
                            .flex_shrink_0()
                            .px_2()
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
                            .gap_1()
                            .text_size(px(GlassType::BODY))
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(tag_bg)
                                    .text_color(tag_fg)
                                    .text_size(px(GlassType::CAPTION))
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
                                .active(|s| s.opacity(0.84))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| {
                                    let fq = fqcn.clone();
                                    app_jump.update(cx, |this, cx| {
                                        this.jump_to_fqcn(&fq, kind, window, cx);
                                    });
                                })
                        } else {
                            base
                        }
                    }),
            );

        let page_strip = div()
            .id("workspace-page-strip")
            .h(px(36.0))
            .w_full()
            .px_3p5()
            .border_t_1()
            .border_color(p.divider)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(mode_badge_el)
                    .child(page_badges_row),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(source_control)
                    .child(ide_control),
            );

        let toolbar = div()
            .w_full()
            .h(px(TOOLBAR_HEIGHT_PX))
            .bg(p.chrome_bar_bg)
            .border_b_1()
            .border_color(p.divider)
            .flex()
            .flex_col()
            .child(
                window_titlebar_frame(p)
                    .id("workspace-primary-toolbar")
                    .accessibility_id("workspace-primary-toolbar")
                    .border_b_0()
                    .bg(gpui::rgba(0x00000000))
                    .child(left_bar)
                    .child(controls_bar),
            )
            .child(page_strip);

        RenderPhaseProbe::wrap(PanelId::Toolbar, toolbar)
    }
}
