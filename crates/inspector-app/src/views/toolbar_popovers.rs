use crate::state::{InspectorApp, PanelMask, StatusLevel};
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassRadius, GlassType};
use crate::views::{action_btn, popover_surface};
use gpui::{
    Anchor, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, point, px,
};
use std::path::{Path, PathBuf};

pub(crate) fn is_selected_ide(candidate: &Path, configured: Option<&Path>) -> bool {
    let Some(cur) = configured else {
        return false;
    };
    if candidate == cur {
        return true;
    }
    match (candidate.file_stem(), cur.file_stem()) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

pub fn render_process_switcher_popover(
    app_entity: Entity<InspectorApp>,
    app: &InspectorApp,
    p: GlassPalette,
) -> impl IntoElement + use<> {
    let app_dismiss = app_entity.clone();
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
        .text_size(px(GlassType::BODY))
        .children(
            app.session
                .processes
                .iter()
                .enumerate()
                .map(|(idx, proc_info)| {
                    let active = app.session.selected_process_idx == Some(idx);
                    let label = proc_info.display_label();
                    let item_id = SharedString::from(format!("quick-proc-{idx}"));
                    let app_pick = app_entity.clone();
                    div()
                        .id(item_id.clone())
                        .role(Role::Button)
                        .accessibility_id(item_id)
                        .aria_label(label.clone())
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(GlassRadius::MD))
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
                        .on_click(move |_, window, cx| {
                            app_pick.update(cx, |this, cx| {
                                this.show_process_switcher = false;
                                if !active {
                                    this.connect_process(idx, window, cx);
                                } else {
                                    this.notify_panels(PanelMask::TOOLBAR, cx);
                                }
                            });
                        })
                        .child(label)
                }),
        );
    div().absolute().left_0().top_full().child(popover_surface(
        p,
        Anchor::TopLeft,
        point(px(0.0), px(6.0)),
        menu,
        move |_, _, cx| {
            app_dismiss.update(cx, |this, cx| {
                this.show_process_switcher = false;
                this.notify_panels(PanelMask::TOOLBAR, cx);
            });
        },
    ))
}

pub fn render_ide_menu_popover(
    app_entity: Entity<InspectorApp>,
    app: &InspectorApp,
    p: GlassPalette,
) -> impl IntoElement + use<> {
    let app_browse = app_entity.clone();
    let app_dismiss = app_entity.clone();
    let configured_ide = app.config.source_config.ide_path.as_deref();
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
        .text_size(px(GlassType::BODY))
        .children(
            app.config
                .installed_ides
                .iter()
                .enumerate()
                .map(|(idx, path)| {
                    let label = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.display().to_string());
                    let active = is_selected_ide(path, configured_ide);
                    let path_owned = path.clone();
                    let item_id = SharedString::from(format!("ide-opt-{idx}"));
                    let app_sel = app_entity.clone();
                    div()
                        .id(item_id.clone())
                        .role(Role::Button)
                        .accessibility_id(item_id)
                        .aria_label(label.clone())
                        .aria_selected(active)
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(GlassRadius::MD))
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
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .on_click(move |_, _, cx| {
                            let p_clone = path_owned.clone();
                            app_sel.update(cx, |this, cx| {
                                this.show_ide_menu = false;
                                this.config.source_config.ide_path = Some(p_clone);
                                this.save_source_config(cx);
                                let ide_name = this.config.source_config.ide_display_name();
                                this.set_status(
                                    StatusLevel::Success,
                                    format!("代码跳转 IDE 已设为 {ide_name}"),
                                );
                                this.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
                            });
                        })
                        .child(div().min_w_0().truncate().child(label))
                        .children(active.then(|| div().flex_shrink_0().child("✓")))
                }),
        )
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
                .rounded(px(GlassRadius::MD))
                .border_t_1()
                .border_color(p.divider)
                .hover(move |s| s.bg(p.row_hover_bg))
                .cursor_pointer()
                .text_color(p.accent_text)
                .font_weight(FontWeight::MEDIUM)
                .on_click(move |_, window, cx| {
                    app_browse.update(cx, |this, cx| {
                        this.show_ide_menu = false;
                        this.notify_panels(PanelMask::TOOLBAR, cx);
                        this.pick_ide_app(window, cx);
                    });
                })
                .child("选择其他 IDE…"),
        );
    div().absolute().right_0().top_full().child(popover_surface(
        p,
        Anchor::TopRight,
        point(px(0.0), px(6.0)),
        menu,
        move |_, _, cx| {
            app_dismiss.update(cx, |this, cx| {
                this.show_ide_menu = false;
                this.notify_panels(PanelMask::TOOLBAR, cx);
            });
        },
    ))
}

pub fn render_source_menu_popover(
    app_entity: Entity<InspectorApp>,
    app: &InspectorApp,
    p: GlassPalette,
    current_root: Option<PathBuf>,
    root_missing: bool,
) -> impl IntoElement + use<> {
    let app_pick = app_entity.clone();
    let app_reindex = app_entity.clone();
    let app_clear = app_entity.clone();
    let app_dismiss = app_entity.clone();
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
        .text_size(px(GlassType::BODY))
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
            app.config
                .source_config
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
                    let app_rec = app_entity.clone();
                    div()
                        .id(item_id.clone())
                        .role(Role::Button)
                        .accessibility_id(item_id)
                        .aria_label(text.clone())
                        .px_2p5()
                        .py_1p5()
                        .rounded(px(GlassRadius::MD))
                        .text_color(p.text_primary)
                        .hover(move |s| s.bg(p.row_hover_bg))
                        .cursor_pointer()
                        .child(text)
                        .on_click(move |_, _, cx| {
                            let p_clone = path_owned.clone();
                            app_rec.update(cx, |this, cx| {
                                this.show_source_menu = false;
                                this.notify_panels(PanelMask::TOOLBAR, cx);
                                this.set_project_root_dir(p_clone, cx);
                            });
                        })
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
                .rounded(px(GlassRadius::MD))
                .border_t_1()
                .border_color(p.divider)
                .hover(move |s| s.bg(p.row_hover_bg))
                .cursor_pointer()
                .text_color(p.accent_text)
                .font_weight(FontWeight::MEDIUM)
                .on_click(move |_, window, cx| {
                    app_pick.update(cx, |this, cx| {
                        this.show_source_menu = false;
                        this.notify_panels(PanelMask::TOOLBAR, cx);
                        this.pick_project_root(window, cx);
                    });
                })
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
                .rounded(px(GlassRadius::MD))
                .text_color(p.text_primary)
                .hover(move |s| s.bg(p.row_hover_bg))
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    app_reindex.update(cx, |this, cx| {
                        this.show_source_menu = false;
                        this.notify_panels(PanelMask::TOOLBAR, cx);
                        this.rebuild_source_index(cx);
                    });
                })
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
                .rounded(px(GlassRadius::MD))
                .hover(move |s| s.bg(p.red_soft_bg))
                .cursor_pointer()
                .text_color(p.red_text)
                .on_click(move |_, _, cx| {
                    app_clear.update(cx, |this, cx| {
                        this.show_source_menu = false;
                        this.clear_project_root(cx);
                    });
                })
                .child("清除关联")
        }));
    div().absolute().right_0().top_full().child(popover_surface(
        p,
        Anchor::TopRight,
        point(px(0.0), px(6.0)),
        menu,
        move |_, _, cx| {
            app_dismiss.update(cx, |this, cx| {
                this.show_source_menu = false;
                this.notify_panels(PanelMask::TOOLBAR, cx);
            });
        },
    ))
}

pub fn render_readonly_reason_popover(
    app_entity: Entity<InspectorApp>,
    p: GlassPalette,
    reason: String,
) -> impl IntoElement + use<> {
    let reason_for_copy = reason.clone();
    let app_copy = app_entity.clone();
    let app_close = app_entity.clone();
    let app_dismiss = app_entity;
    let body = div()
        .id("popover-readonly-reason")
        .role(Role::Dialog)
        .accessibility_id("popover-readonly-reason")
        .w(px(360.0))
        .p_3()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.amber_text)
                .child("只读降级原因"),
        )
        .child(div().text_xs().text_color(p.text_primary).child(reason))
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("提示：如需属性热修改、实时自动同步与网络抓包，请切换至 Android 8+ 可调试 Debug 版应用。"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_1p5()
                .child(action_btn(
                    p,
                    "btn-copy-readonly-reason",
                    "复制原因",
                    GlassBtnKind::Secondary,
                    true,
                    move |_, _, cx| {
                        let r = reason_for_copy.clone();
                        app_copy.update(cx, |this, cx| {
                            this.copy_to_clipboard(&r, "降级原因", cx);
                        });
                    },
                ))
                .child(action_btn(
                    p,
                    "btn-close-readonly-reason",
                    "关闭",
                    GlassBtnKind::Secondary,
                    true,
                    move |_, _, cx| {
                        app_close.update(cx, |this, cx| {
                            this.show_readonly_reason_popover = false;
                            this.notify_panels(PanelMask::TOOLBAR, cx);
                        });
                    },
                )),
        );
    div().absolute().left_0().top_full().child(popover_surface(
        p,
        Anchor::TopLeft,
        point(px(0.0), px(6.0)),
        body,
        move |_, _, cx| {
            app_dismiss.update(cx, |this, cx| {
                this.show_readonly_reason_popover = false;
                this.notify_panels(PanelMask::TOOLBAR, cx);
            });
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::is_selected_ide;
    use std::path::Path;

    #[test]
    fn is_selected_ide_matches_exact_path_or_app_stem_case_insensitively() {
        let studio = Path::new("/Applications/Android Studio.app");
        let idea = Path::new("/Applications/IntelliJ IDEA.app");
        assert!(is_selected_ide(studio, Some(studio)));
        assert!(is_selected_ide(
            studio,
            Some(Path::new("/Users/me/Applications/android studio.app"))
        ));
        assert!(!is_selected_ide(idea, Some(studio)));
        assert!(!is_selected_ide(studio, None));
    }
}
