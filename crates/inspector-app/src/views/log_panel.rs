use crate::state::{InspectorApp, LogFilter};
use crate::views::action_btn;
use crate::views::theme::{GlassBtnKind, glass_segment_track};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba, uniform_list,
};
use inspector_adb::{AdbLogEntry, LogLevel};
use std::sync::Arc;

const LOG_ROW_HEIGHT: f32 = 20.0;

pub fn render_drawer(app: &mut InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let filtered: Vec<Arc<AdbLogEntry>> = app
        .adb_logs
        .iter()
        .filter(|e| match app.log_filter {
            LogFilter::All => true,
            LogFilter::Error => e.level == LogLevel::Error,
            LogFilter::Agent => e.source != "logcat" || e.message.contains("AuiAgent"),
        })
        .cloned()
        .collect();
    let total = filtered.len();
    let skip = total.saturating_sub(250);
    let visible_entries: Arc<Vec<Arc<AdbLogEntry>>> =
        Arc::new(filtered.into_iter().skip(skip).collect());
    let visible_count = visible_entries.len();

    if app.pending_log_scroll_bottom {
        app.pending_log_scroll_bottom = false;
        if visible_count > 0 {
            app.log_uniform_scroll
                .scroll_to_item(visible_count - 1, ScrollStrategy::Bottom);
        }
    }

    let app_entity = cx.entity();
    let rows_for_list = visible_entries.clone();
    let log_list =
        uniform_list(
            "adb-log-scroll",
            visible_count,
            move |range, _window, _cx| {
                range
                    .map(|i| {
                        let Some(entry) = rows_for_list.get(i) else {
                            return div().h(px(LOG_ROW_HEIGHT)).into_any_element();
                        };
                        let (tag, color) = match entry.level {
                            LogLevel::Error => ("ERR", p.red_text),
                            LogLevel::Warn => ("WRN", p.amber_text),
                            LogLevel::Info => ("INF", p.text_tertiary),
                        };
                        let line_copy = format!("[{tag}][{}] {}", entry.source, entry.message);
                        let jump_hint = entry.stack_fqcn.clone();
                        let has_jump = jump_hint.is_some();
                        let app_click = app_entity.clone();
                        div()
                            .id(SharedString::from(format!("log-row-{i}")))
                            .h(px(LOG_ROW_HEIGHT))
                            .w_full()
                            .px_2()
                            .rounded(px(4.0))
                            .hover(move |s| s.bg(p.row_hover_bg))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_family("Menlo")
                            .on_click(move |_, window, cx| {
                                let copy = line_copy.clone();
                                let fqcn = jump_hint.clone();
                                app_click.update(cx, |this, cx| {
                                    if let Some(f) = &fqcn
                                        && this.has_valid_source_root()
                                    {
                                        this.jump_to_fqcn(f, "Stack", window, cx);
                                    } else {
                                        this.copy_to_clipboard(&copy, "日志行", cx);
                                    }
                                });
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(format!("[{tag}][{}]", entry.source)),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(if entry.level == LogLevel::Error {
                                        p.red_text
                                    } else {
                                        p.text_primary
                                    })
                                    .child(entry.message.clone()),
                            )
                            .children(has_jump.then(|| {
                                div().flex_shrink_0().text_color(p.accent_text).child("↗")
                            }))
                            .into_any_element()
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&app.log_uniform_scroll)
        .flex_1()
        .min_h(px(0.0));

    let filter_chip = |id: &'static str, label: &'static str, active: bool, target: LogFilter| {
        div()
            .id(id)
            .px_2p5()
            .py_0p5()
            .rounded_full()
            .bg(if active {
                p.segment_active_bg
            } else {
                rgba(0x00000000)
            })
            .text_color(if active {
                p.text_primary
            } else {
                p.text_secondary
            })
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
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
        .h(px(192.0))
        .bg(p.drawer_bg)
        .border_t_1()
        .border_color(p.border_hairline)
        .flex()
        .flex_col()
        .child(
            div()
                .px_3p5()
                .py_1p5()
                .bg(p.drawer_header_bg)
                .border_b_1()
                .border_color(p.divider)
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
                                .text_color(p.text_primary)
                                .child(header_text)
                        })
                        .child(
                            glass_segment_track(p)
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
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(action_btn(
                            p,
                            "btn-copy-all-logs",
                            "复制全部",
                            GlassBtnKind::Secondary,
                            has_logs,
                            cx.listener(move |this, _, _, cx| {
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
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-clear-logs",
                            "清空",
                            GlassBtnKind::Secondary,
                            has_logs,
                            cx.listener(|this, _, _, cx| {
                                this.adb_logs.clear();
                                this.unread_error_count = 0;
                                cx.notify();
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-close-logs",
                            "收起 ▾",
                            GlassBtnKind::Secondary,
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.show_log_panel = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .p_1p5()
                .flex()
                .flex_col()
                .child(log_list),
        )
}
