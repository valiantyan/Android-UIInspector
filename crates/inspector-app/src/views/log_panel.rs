use crate::state::{InspectorApp, LogFilter};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use inspector_adb::LogLevel;

pub fn render_drawer(app: &mut InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let filtered: Vec<_> = app
        .adb_logs
        .iter()
        .filter(|e| match app.log_filter {
            LogFilter::All => true,
            LogFilter::Error => e.level == LogLevel::Error,
            LogFilter::Agent => e.source != "logcat" || e.message.contains("AuiAgent"),
        })
        .collect();
    let total = filtered.len();
    let skip = total.saturating_sub(150);

    let rows: Vec<_> = filtered
        .into_iter()
        .skip(skip)
        .enumerate()
        .map(|(i, entry)| {
            let (tag, color) = match entry.level {
                LogLevel::Error => ("ERR", rgb(0xf87171)),
                LogLevel::Warn => ("WRN", rgb(0xfbbf24)),
                LogLevel::Info => ("INF", rgb(0x94a3b8)),
            };
            let line_copy = format!("[{tag}][{}] {}", entry.source, entry.message);
            let jump_hint = extract_stack_fqcn(&entry.message);
            let mut row = div()
                .id(SharedString::from(format!("log-row-{i}")))
                .px_1()
                .rounded_sm()
                .hover(|s| s.bg(rgb(0x0f172a)))
                .cursor_pointer()
                .flex()
                .items_start()
                .gap_2()
                .text_xs()
                .font_family("Menlo")
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(fqcn) = &jump_hint
                        && this.has_valid_source_root()
                    {
                        this.jump_to_fqcn(fqcn, "Stack", window, cx);
                    } else {
                        this.copy_to_clipboard(&line_copy, "日志行", cx);
                    }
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
                );
            if extract_stack_fqcn(&entry.message).is_some() {
                row = row.child(div().flex_shrink_0().text_color(rgb(0x38bdf8)).child("↗"));
            }
            row
        })
        .collect();

    let visible_count = rows.len();
    if app.pending_log_scroll_bottom {
        app.pending_log_scroll_bottom = false;
        if visible_count > 0 {
            app.log_scroll_handle.scroll_to_item(visible_count - 1);
        }
    }

    let filter_chip = |id: &'static str, label: &'static str, active: bool, target: LogFilter| {
        div()
            .id(id)
            .px_1p5()
            .py_0p5()
            .rounded_sm()
            .bg(if active { rgb(0x0369a1) } else { rgb(0x1e293b) })
            .text_color(if active { rgb(0xffffff) } else { rgb(0x94a3b8) })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.log_filter = target;
                this.pending_log_scroll_bottom = true;
                cx.notify();
            }))
            .child(label)
    };

    let has_logs = !app.adb_logs.is_empty();

    div()
        .h(px(184.0))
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
                        .flex()
                        .items_center()
                        .gap_2()
                        .child({
                            let header_text = if total > visible_count {
                                format!("ADB / 崩溃日志 (显示末 {visible_count}/{total} 条)")
                            } else {
                                format!("ADB / 崩溃日志 ({total})")
                            };
                            div()
                                .id("adb-log-drawer-header")
                                .role(Role::Heading)
                                .accessibility_id("adb-log-drawer-header")
                                .aria_label(header_text.clone())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(0xe2e8f0))
                                .child(header_text)
                        })
                        .child(filter_chip(
                            "log-filter-all",
                            "全部",
                            app.log_filter == LogFilter::All,
                            LogFilter::All,
                        ))
                        .child(filter_chip(
                            "log-filter-error",
                            "仅错误",
                            app.log_filter == LogFilter::Error,
                            LogFilter::Error,
                        ))
                        .child(filter_chip(
                            "log-filter-agent",
                            "探针/ADB",
                            app.log_filter == LogFilter::Agent,
                            LogFilter::Agent,
                        )),
                )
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
                                .text_color(if has_logs {
                                    rgb(0xf8fafc)
                                } else {
                                    rgb(0x64748b)
                                })
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.adb_logs.is_empty() {
                                        return;
                                    }
                                    let all = this
                                        .adb_logs
                                        .iter()
                                        .map(|e| {
                                            let tag = match e.level {
                                                LogLevel::Error => "ERR",
                                                LogLevel::Warn => "WRN",
                                                LogLevel::Info => "INF",
                                            };
                                            format!("[{tag}][{}] {}", e.source, e.message)
                                        })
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
                .track_scroll(&app.log_scroll_handle)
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

fn extract_stack_fqcn(line: &str) -> Option<String> {
    let after_at = line.split("at ").nth(1)?;
    let call = after_at.split('(').next()?.trim();
    let (cls, _method) = call.rsplit_once('.')?;
    if cls.contains('.') && !cls.starts_with("android.") && !cls.starts_with("java.") {
        Some(cls.to_string())
    } else {
        None
    }
}
