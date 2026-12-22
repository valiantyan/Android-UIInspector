use crate::state::InspectorApp;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, rgb,
};
use inspector_adb::ConnectionMode;

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let mode_badge = match app.connection_mode() {
        Some(ConnectionMode::AgentAttached) => {
            ("● 探针已挂载 · 实时自动同步", rgb(0x14532d), rgb(0x86efac))
        }
        Some(ConnectionMode::ReadOnlyFallback { .. }) => {
            ("● 只读降级模式", rgb(0x78350f), rgb(0xfde68a))
        }
        None => ("○ 未连接", rgb(0x1e293b), rgb(0x94a3b8)),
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

    let left_bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(action_btn(
            "btn-back-launcher",
            "← 切换 App",
            rgb(0x1e293b),
            cx.listener(|this, _, window, cx| this.back_to_launcher(window, cx)),
        ))
        .child(
            div()
                .px_2p5()
                .py_1()
                .rounded_md()
                .bg(rgb(0x172554))
                .border_1()
                .border_color(rgb(0x1d4ed8))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(0x93c5fd))
                .child(format!("{device_label} · {target_label}")),
        )
        .child(
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(mode_badge.1)
                .text_color(mode_badge.2)
                .text_xs()
                .child(mode_badge.0),
        );

    let controls_bar = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(action_btn(
            "btn-refresh-snap",
            "手动刷新",
            rgb(0x1e293b),
            cx.listener(|this, _, window, cx| this.refresh_snapshot(None, window, cx)),
        ))
        .child(action_btn(
            "btn-auto-sync",
            if app.auto_refresh {
                "实时自动同步: 开"
            } else {
                "实时自动同步: 关"
            },
            if app.auto_refresh {
                rgb(0x0f766e)
            } else {
                rgb(0x334155)
            },
            cx.listener(|this, _, _, cx| {
                this.auto_refresh = !this.auto_refresh;
                cx.notify();
            }),
        ))
        .child(action_btn(
            "btn-reset-all",
            "还原全部热改",
            if app.dirty_edits {
                rgb(0x9a3412)
            } else {
                rgb(0x1e293b)
            },
            cx.listener(|this, _, window, cx| this.reset_all_edits(window, cx)),
        ))
        .child(action_btn(
            "btn-ide",
            format!("IDE: {} …", app.source_config.ide_display_name()),
            rgb(0x1e293b),
            cx.listener(|this, _, window, cx| this.pick_ide_app(window, cx)),
        ));

    let page_badges = app.current_page_badges();
    let page_strip = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .text_color(rgb(0x94a3b8))
                .child("当前页面 (点击跳转源码):"),
        )
        .children(page_badges.into_iter().enumerate().map(|(idx, badge)| {
            let tag_bg = match badge.kind {
                "Activity" => rgb(0x1d4ed8),
                "Fragment" => rgb(0x0f766e),
                "Dialog" => rgb(0xb45309),
                "PopupWindow" => rgb(0x7e22ce),
                _ => rgb(0x334155),
            };
            let fqcn = badge.fqcn.clone();
            let kind = badge.kind;
            div()
                .id(SharedString::from(format!("page-badge-{idx}")))
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(rgb(0x0f172a))
                .border_1()
                .border_color(tag_bg)
                .hover(|s| s.bg(rgb(0x1e293b)).border_color(rgb(0x38bdf8)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.jump_to_fqcn(&fqcn, kind, cx);
                }))
                .child(
                    div()
                        .px_1()
                        .rounded_sm()
                        .bg(tag_bg)
                        .text_color(rgb(0xffffff))
                        .child(kind),
                )
                .child(
                    div()
                        .text_color(rgb(0x7dd3fc))
                        .child(format!("{} ↗", badge.short_name)),
                )
        }));

    div()
        .px_3()
        .py_2()
        .bg(rgb(0x020617))
        .border_b_1()
        .border_color(rgb(0x1e293b))
        .flex()
        .flex_col()
        .gap_2()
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
        .when(app.snapshot.is_some(), |el| el.child(page_strip))
}

fn action_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    bg_color: gpui::Rgba,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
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
        .on_click(on_click)
        .child(label.into())
}

trait WhenExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}
impl<T> WhenExt for T {}
