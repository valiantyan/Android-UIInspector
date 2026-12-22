use crate::state::InspectorApp;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use inspector_adb::LogLevel;

pub fn render_drawer(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let rows: Vec<_> = app
        .adb_logs
        .iter()
        .rev()
        .take(120)
        .enumerate()
        .map(|(i, entry)| {
            let (tag, color) = match entry.level {
                LogLevel::Error => ("ERR", rgb(0xf87171)),
                LogLevel::Warn => ("WRN", rgb(0xfbbf24)),
                LogLevel::Info => ("INF", rgb(0x94a3b8)),
            };
            div()
                .id(SharedString::from(format!("log-row-{i}")))
                .flex()
                .items_start()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color)
                        .child(format!("[{tag}][{}]", entry.source)),
                )
                .child(
                    div()
                        .text_color(if entry.level == LogLevel::Error {
                            rgb(0xfecaca)
                        } else {
                            rgb(0xcbd5e1)
                        })
                        .child(entry.message.clone()),
                )
        })
        .collect();

    div()
        .h(px(176.0))
        .bg(rgb(0x020617))
        .border_t_1()
        .border_color(rgb(0x334155))
        .flex()
        .flex_col()
        .child(
            div()
                .px_3()
                .py_1()
                .bg(rgb(0x0f172a))
                .border_b_1()
                .border_color(rgb(0x1e293b))
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xe2e8f0))
                        .child(format!(
                            "ADB & 手机崩溃实时日志（最近 {} 条 · 自动监听 AndroidRuntime/SIGSEGV/AuiAgent）",
                            app.adb_logs.len()
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("btn-clear-logs")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.adb_logs.clear();
                                    this.unread_error_count = 0;
                                    cx.notify();
                                }))
                                .child("清空"),
                        )
                        .child(
                            div()
                                .id("btn-close-logs")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_log_panel = false;
                                    cx.notify();
                                }))
                                .child("收起 ▾"),
                        ),
                ),
        )
        .child(
            div()
                .id("adb-log-scroll")
                .flex_1()
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .children(rows),
        )
}
