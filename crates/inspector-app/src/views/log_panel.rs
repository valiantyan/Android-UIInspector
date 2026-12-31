use crate::state::{InspectorApp, LogFilter, PanelMask};
use crate::views::action_btn;
use crate::views::glass_chrome::glass_segment_item;
use crate::views::theme::{GlassBtnKind, GlassRadius, GlassType, MONO_FONT, glass_segment_track};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, div, px, uniform_list,
};
use gpui_component::scroll::ScrollableElement as _;
use inspector_adb::{AdbLogEntry, LogLevel};
use std::collections::VecDeque;
use std::sync::Arc;

const LOG_ROW_HEIGHT: f32 = 20.0;

fn matches_log_filter(entry: &AdbLogEntry, filter: LogFilter) -> bool {
    match filter {
        LogFilter::All => true,
        LogFilter::Error => entry.level == LogLevel::Error,
        LogFilter::Agent => entry.source != "logcat" || entry.message.contains("AuiAgent"),
    }
}

pub(crate) fn format_filtered_logs(logs: &VecDeque<Arc<AdbLogEntry>>, filter: LogFilter) -> String {
    logs.iter()
        .filter(|e| matches_log_filter(e, filter))
        .map(|e| {
            let tag = match e.level {
                LogLevel::Error => "ERR",
                LogLevel::Warn => "WRN",
                LogLevel::Info => "INF",
            };
            format!("[{tag}][{}] {}", e.source, e.message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn render_drawer(app: &mut InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let filtered: Vec<Arc<AdbLogEntry>> = app
        .status_log
        .adb_logs
        .iter()
        .filter(|e| matches_log_filter(e, app.status_log.log_filter))
        .cloned()
        .collect();
    let total = filtered.len();
    let skip = total.saturating_sub(250);
    let visible_entries: Arc<Vec<Arc<AdbLogEntry>>> =
        Arc::new(filtered.into_iter().skip(skip).collect());
    let visible_count = visible_entries.len();

    if app.status_log.pending_log_scroll_bottom {
        app.status_log.pending_log_scroll_bottom = false;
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
                            .rounded(px(GlassRadius::SM))
                            .hover(move |s| s.bg(p.row_hover_bg))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(GlassType::BODY))
                            .font_family(MONO_FONT)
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
        .size_full()
        .pr_3();

    let filter_chip = |id: &'static str, label: &'static str, active: bool, target: LogFilter| {
        glass_segment_item(p, id, label, label, active).on_click(cx.listener(
            move |this, _, _, cx| {
                this.status_log.log_filter = target;
                this.status_log.pending_log_scroll_bottom = true;
                this.notify_panels(PanelMask::SHELL, cx);
            },
        ))
    };

    let has_logs = !app.status_log.adb_logs.is_empty();
    let has_filtered_logs = total > 0;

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
                .text_size(px(GlassType::BODY))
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
                                .text_size(px(GlassType::TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(header_text)
                        })
                        .child(
                            glass_segment_track(p)
                                .child(filter_chip(
                                    "log-filter-all",
                                    "全部",
                                    app.status_log.log_filter == LogFilter::All,
                                    LogFilter::All,
                                ))
                                .child(filter_chip(
                                    "log-filter-error",
                                    "仅错误",
                                    app.status_log.log_filter == LogFilter::Error,
                                    LogFilter::Error,
                                ))
                                .child(filter_chip(
                                    "log-filter-agent",
                                    "探针/ADB",
                                    app.status_log.log_filter == LogFilter::Agent,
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
                            has_filtered_logs,
                            cx.listener(move |this, _, _, cx| {
                                let all = format_filtered_logs(
                                    &this.status_log.adb_logs,
                                    this.status_log.log_filter,
                                );
                                if all.is_empty() {
                                    return;
                                }
                                let label = match this.status_log.log_filter {
                                    LogFilter::All => "全部日志",
                                    LogFilter::Error => "错误日志",
                                    LogFilter::Agent => "探针/ADB 日志",
                                };
                                this.copy_to_clipboard(&all, label, cx);
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-clear-logs",
                            "清空",
                            GlassBtnKind::Secondary,
                            has_logs,
                            cx.listener(|this, _, _, cx| {
                                this.status_log.adb_logs.clear();
                                this.status_log.unread_error_count = 0;
                                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-close-logs",
                            "收起 ▾",
                            GlassBtnKind::Secondary,
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.status_log.show_log_panel = false;
                                this.notify_panels(PanelMask::SHELL | PanelMask::STATUS, cx);
                            }),
                        )),
                ),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_hidden()
                .p_1p5()
                .child(log_list)
                .vertical_scrollbar(&app.log_uniform_scroll),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_log(level: LogLevel, source: &str, msg: &str) -> Arc<AdbLogEntry> {
        Arc::new(AdbLogEntry {
            level,
            source: source.into(),
            pid: Some(100),
            message: msg.into(),
            stack_fqcn: None,
        })
    }

    #[test]
    fn copy_all_logs_respects_active_log_filter() {
        let mut logs = VecDeque::new();
        logs.push_back(mk_log(LogLevel::Info, "logcat", "regular info line"));
        logs.push_back(mk_log(LogLevel::Error, "logcat", "FATAL crash line"));
        logs.push_back(mk_log(LogLevel::Info, "logcat", "AuiAgent attached"));
        logs.push_back(mk_log(LogLevel::Warn, "ADB", "adb reconnect hint"));

        let all = format_filtered_logs(&logs, LogFilter::All);
        assert_eq!(all.lines().count(), 4);

        let err_only = format_filtered_logs(&logs, LogFilter::Error);
        assert_eq!(err_only, "[ERR][logcat] FATAL crash line");

        let agent_only = format_filtered_logs(&logs, LogFilter::Agent);
        assert_eq!(
            agent_only,
            "[INF][logcat] AuiAgent attached\n[WRN][ADB] adb reconnect hint"
        );
    }
}
