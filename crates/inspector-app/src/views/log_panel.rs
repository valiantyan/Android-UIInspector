use crate::state::InspectorApp;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use inspector_adb::LogLevel;

pub fn render_drawer(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let total = app.adb_logs.len();
    let skip = total.saturating_sub(120);

    // Chronological order so multi-line Java/Native crash stacktraces read top-to-bottom naturally
    let rows: Vec<_> = app
        .adb_logs
        .iter()
        .skip(skip)
        .enumerate()
        .map(|(i, entry)| {
            let (tag, color) = match entry.level {
                LogLevel::Error => ("ERR", rgb(0xf87171)),
                LogLevel::Warn => ("WRN", rgb(0xfbbf24)),
                LogLevel::Info => ("INF", rgb(0x94a3b8)),
            };
            let line_copy = format!("[{tag}][{}] {}", entry.source, entry.message);
            div()
                .id(SharedString::from(format!("log-row-{i}")))
                .px_1()
                .rounded_sm()
                .hover(|s| s.bg(rgb(0x0f172a)))
                .cursor_pointer()
                .flex()
                .items_start()
                .gap_2()
                .text_xs()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.copy_to_clipboard(&line_copy, "日志行", cx);
                }))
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
                .child({
                    let header_text = format!("ADB / 崩溃日志 ({total}) · 点击单行可复制");
                    div()
                        .id("adb-log-drawer-header")
                        .role(Role::Heading)
                        .accessibility_id("adb-log-drawer-header")
                        .aria_label(header_text.clone())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xe2e8f0))
                        .child(header_text)
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("btn-copy-all-logs")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let all = this
                                        .adb_logs
                                        .iter()
                                        .map(|e| format!("[{}] {}", e.source, e.message))
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    this.copy_to_clipboard(&all, "全部日志", cx);
                                }))
                                .child("复制全部"),
                        )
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
                .min_h(px(0.0))
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .children(rows),
        )
}
