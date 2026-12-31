use crate::platform::primary_shortcut_prefix;
use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::state::{AppScreen, InspectorApp, PanelMask, status_color_for};
use crate::views::glass_chrome::window_status_bar;
use gpui::{
    Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, div,
};

pub const STATUS_BAR_HEIGHT_PX: f32 = 32.0;

/// Isolated definite-size `.cached()` bottom status bar panel.
/// High-frequency status updates and logcat unread error badges notify ONLY this panel, keeping
/// Toolbar, Canvas, HierarchyTree, and Property panels at `0.00 ms`.
pub struct StatusBarPanel {
    app: Entity<InspectorApp>,
}

impl StatusBarPanel {
    pub fn new(app: Entity<InspectorApp>) -> Self {
        Self { app }
    }
}

impl Render for StatusBarPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::StatusBar);

        let app = self.app.read(cx);
        let p = app.palette();
        let unread_errors = app.status_log.unread_error_count;
        let show_log_panel = app.status_log.show_log_panel;
        let status_text = app.status_text().to_string();
        let status_color = status_color_for(app.status_level(), p);
        let dirty_edits = app.edits.dirty_edits;
        let screen = app.session.screen;

        let (log_btn_bg, log_btn_border, log_btn_fg) = if unread_errors > 0 {
            (p.red_soft_bg, p.red_soft_border, p.red_text)
        } else if show_log_panel {
            (p.accent_soft_bg, p.accent_soft_border, p.accent_text)
        } else {
            (p.subcard_bg, p.border_hairline, p.text_secondary)
        };
        let log_btn_text = if unread_errors > 0 {
            format!("● 日志 ({unread_errors} 错误)")
        } else {
            "日志".to_string()
        };

        let prefix = primary_shortcut_prefix();
        let hint_text = if dirty_edits {
            "● 存在内存热修改".to_string()
        } else if screen == AppScreen::SetupGuide {
            format!("{prefix}R 重新检测 ADB 环境")
        } else if screen == AppScreen::Launcher {
            format!("{prefix}R 重新扫描 · ↑↓ 选择应用 · Enter 开始调试")
        } else {
            format!("{prefix}R 刷新 · {prefix}F 搜索 · ↑↓ 遍历")
        };

        let app_for_log = self.app.clone();
        let bar = window_status_bar(
            p,
            div()
                .id("status-bar-text")
                .role(Role::Status)
                .accessibility_id("status-bar-text")
                .aria_label(status_text.clone())
                .min_w_0()
                .truncate()
                .text_color(status_color)
                .child(status_text),
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .id("status-dirty-indicator")
                        .role(Role::Status)
                        .accessibility_id("status-dirty-indicator")
                        .aria_label(hint_text.clone())
                        .text_color(if dirty_edits {
                            p.amber_text
                        } else {
                            p.text_tertiary
                        })
                        .child(hint_text),
                )
                .child(
                    div()
                        .id("btn-toggle-adb-logs")
                        .role(Role::Button)
                        .accessibility_id("btn-toggle-adb-logs")
                        .aria_label(log_btn_text.clone())
                        .aria_expanded(show_log_panel)
                        .px_2p5()
                        .py_0p5()
                        .rounded_full()
                        .bg(log_btn_bg)
                        .border_1()
                        .border_color(log_btn_border)
                        .hover(move |s| s.border_color(p.border_strong))
                        .active(|s| s.opacity(0.84))
                        .text_color(log_btn_fg)
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            app_for_log.update(cx, |this, cx| {
                                this.status_log.show_log_panel = !this.status_log.show_log_panel;
                                if this.status_log.show_log_panel {
                                    this.status_log.unread_error_count = 0;
                                    this.status_log.pending_log_scroll_bottom = true;
                                }
                                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
                            });
                        })
                        .child(log_btn_text),
                ),
        );

        RenderPhaseProbe::wrap(PanelId::StatusBar, bar)
    }
}
