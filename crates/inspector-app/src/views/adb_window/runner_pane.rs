use super::{AdbWindowView, AppContextSnapshot, BottomTab};
use crate::views::theme::{GlassBtnKind, GlassPalette};
use crate::views::{action_btn, panel_frame};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, Role, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, div, px,
    uniform_list,
};
use gpui_component::Sizable as _;
use gpui_component::input::Input;
use gpui_component::scroll::{ScrollableElement as _, ScrollbarAxis};
use inspector_adb::{
    DangerLevel, OutputLine, OutputStreamKind, ParamKind, TargetScope, build_command_args,
    format_command_preview, strip_leading_serial,
};

const CONSOLE_ROW_HEIGHT: f32 = 19.0;

impl AdbWindowView {
    pub(super) fn render_runner_pane(
        &mut self,
        snap: &AppContextSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.render_raw_cli_card(snap, cx))
            .child(self.render_form_card(snap, cx))
            .child(self.render_console_card(snap, cx))
            .into_any_element()
    }

    fn render_raw_cli_card(&self, snap: &AppContextSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let p = snap.p;
        let serial = self.effective_serial(snap);
        let prefix = match serial {
            Some(s) => format!("adb -s {s}"),
            None => "adb".to_string(),
        };
        let has_raw = !self.raw_text.trim().is_empty();

        panel_frame(p)
            .h_auto()
            .flex_shrink_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child("原始 ADB 命令栏（支持任意 adb 子命令、参数与引号）"),
                    )
                    .child(action_btn(
                        p,
                        "btn-adb-fav-raw",
                        "★ 收藏",
                        GlassBtnKind::Secondary,
                        has_raw,
                        cx.listener(|this, _, _, cx| this.save_raw_as_favorite(cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded(px(8.0))
                            .bg(p.subcard_bg)
                            .border_1()
                            .border_color(p.border_hairline)
                            .text_xs()
                            .font_family("Menlo")
                            .text_color(p.text_secondary)
                            .flex_shrink_0()
                            .child(prefix),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(Input::new(&self.raw_input).small().cleanable(true)),
                    )
                    .child(action_btn(
                        p,
                        "btn-adb-run-raw",
                        "执行原始命令",
                        GlassBtnKind::Primary,
                        has_raw,
                        cx.listener(|this, _, window, cx| {
                            this.request_run_raw(None, true, None, window, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_form_card(&self, snap: &AppContextSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let p = snap.p;
        let spec = self.current_spec();
        let serial = self.effective_serial(snap);
        let built = build_command_args(spec, &self.param_values, serial.as_deref());
        let preview_text = match &built {
            Ok(args) => format_command_preview(args),
            Err(missing) => format!("（{missing}）"),
        };
        let preview_for_copy = built.as_ref().ok().map(|a| format_command_preview(a));
        let raw_for_sync = built.as_ref().ok().map(|a| strip_leading_serial(a));
        let is_running = self.running_handle.is_some();

        let scope_badge = match spec.scope {
            TargetScope::Host => "Host 级（不注入 -s）",
            TargetScope::Device => "设备级（自动注入 -s）",
            TargetScope::OptionalDevice => "全局 / 设备级",
        };
        let danger_pill = match spec.danger {
            DangerLevel::Destructive => Some((
                "高危 · 需二次确认",
                p.red_soft_bg,
                p.red_soft_border,
                p.red_text,
            )),
            DangerLevel::Caution => Some((
                "谨慎操作",
                p.amber_soft_bg,
                p.amber_soft_border,
                p.amber_text,
            )),
            DangerLevel::Safe => None,
        };

        let mut flags_row = Vec::new();
        let mut field_rows = Vec::new();

        for param in spec.params {
            match param.kind {
                ParamKind::Flag { .. } => {
                    let on = self
                        .param_values
                        .get(param.key)
                        .is_some_and(|v| v == "true" || v == "1");
                    let key = param.key.to_string();
                    flags_row.push(
                        div()
                            .id(SharedString::from(format!(
                                "adb-flag-{}-{}",
                                spec.id, param.key
                            )))
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(if on { p.accent_soft_bg } else { p.subcard_bg })
                            .border_1()
                            .border_color(if on {
                                p.accent_soft_border
                            } else {
                                p.border_hairline
                            })
                            .text_xs()
                            .text_color(if on { p.accent_text } else { p.text_secondary })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = if on { "" } else { "true" };
                                this.param_values.insert(key.clone(), next.to_string());
                                this.pending_danger = None;
                                cx.notify();
                            }))
                            .child(format!("{} {}", if on { "☑" } else { "☐" }, param.label)),
                    );
                }
                ParamKind::Choice { options, .. } => {
                    let current = self
                        .param_values
                        .get(param.key)
                        .map(String::as_str)
                        .unwrap_or(param.default_value);
                    let key_base = param.key.to_string();
                    field_rows.push(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(format!("{}：", param.label)),
                            )
                            .children(options.iter().enumerate().map(|(i, &opt)| {
                                let active = current == opt;
                                let key = key_base.clone();
                                div()
                                    .id(SharedString::from(format!(
                                        "adb-choice-{}-{}-{i}",
                                        spec.id, param.key
                                    )))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(if active {
                                        p.accent_soft_bg
                                    } else {
                                        p.subcard_bg
                                    })
                                    .border_1()
                                    .border_color(if active {
                                        p.accent_soft_border
                                    } else {
                                        p.border_hairline
                                    })
                                    .text_xs()
                                    .text_color(if active {
                                        p.accent_text
                                    } else {
                                        p.text_primary
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.param_values.insert(key.clone(), opt.to_string());
                                        this.pending_danger = None;
                                        cx.notify();
                                    }))
                                    .child(opt)
                            }))
                            .into_any_element(),
                    );
                }
                ParamKind::LocalFile { multi } => {
                    field_rows.push(self.render_text_param_row(
                        p,
                        spec.id,
                        param.key,
                        param.label,
                        param.required,
                        Some((
                            false,
                            multi,
                            if multi {
                                "选择多个文件…"
                            } else {
                                "选择文件…"
                            },
                        )),
                        None,
                        cx,
                    ));
                }
                ParamKind::LocalDir => {
                    field_rows.push(self.render_text_param_row(
                        p,
                        spec.id,
                        param.key,
                        param.label,
                        param.required,
                        Some((true, false, "选择目录…")),
                        None,
                        cx,
                    ));
                }
                ParamKind::Package => {
                    field_rows.push(self.render_text_param_row(
                        p,
                        spec.id,
                        param.key,
                        param.label,
                        param.required,
                        None,
                        snap.active_package.clone(),
                        cx,
                    ));
                }
                ParamKind::Text | ParamKind::RemotePath => {
                    field_rows.push(self.render_text_param_row(
                        p,
                        spec.id,
                        param.key,
                        param.label,
                        param.required,
                        None,
                        None,
                        cx,
                    ));
                }
            }
        }

        panel_frame(p)
            .h_auto()
            .flex_shrink_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(spec.title),
                                    )
                                    .child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.subcard_bg)
                                            .border_1()
                                            .border_color(p.border_hairline)
                                            .text_xs()
                                            .text_color(p.text_secondary)
                                            .child(scope_badge),
                                    )
                                    .children(danger_pill.map(|(txt, bg, bd, fg)| {
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(bg)
                                            .border_1()
                                            .border_color(bd)
                                            .text_xs()
                                            .text_color(fg)
                                            .child(txt)
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(spec.summary),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(action_btn(
                                p,
                                "btn-adb-sync-raw",
                                "转入原始栏",
                                GlassBtnKind::Secondary,
                                raw_for_sync.is_some(),
                                cx.listener(move |this, _, window, cx| {
                                    if let Some(raw) = raw_for_sync.clone() {
                                        this.fill_raw_input(raw, window, cx);
                                    }
                                }),
                            ))
                            .child(action_btn(
                                p,
                                "btn-adb-copy-preview",
                                "复制命令",
                                GlassBtnKind::Secondary,
                                preview_for_copy.is_some(),
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(txt) = preview_for_copy.clone() {
                                        this.copy_text(txt, "命令", cx);
                                    }
                                }),
                            )),
                    ),
            )
            .children(
                (!flags_row.is_empty())
                    .then(|| div().flex().flex_wrap().gap_1p5().children(flags_row)),
            )
            .children(
                (!field_rows.is_empty())
                    .then(|| div().flex().flex_col().gap_2().children(field_rows)),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(p.subcard_bg)
                    .border_1()
                    .border_color(p.border_hairline)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .id("adb-cmd-preview")
                            .role(Role::Label)
                            .accessibility_id("adb-cmd-preview")
                            .aria_label(preview_text.clone())
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .font_family("Menlo")
                            .text_color(if built.is_ok() {
                                p.text_primary
                            } else {
                                p.amber_text
                            })
                            .child(preview_text),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(is_running.then(|| {
                                action_btn(
                                    p,
                                    "btn-adb-stop",
                                    "■ 停止运行",
                                    GlassBtnKind::TintDanger,
                                    true,
                                    cx.listener(|this, _, _, cx| this.stop_running(cx)),
                                )
                            }))
                            .child(action_btn(
                                p,
                                "btn-adb-run-form",
                                if is_running {
                                    "重跑命令"
                                } else {
                                    "▶ 执行命令"
                                },
                                if spec.danger == DangerLevel::Destructive {
                                    GlassBtnKind::TintDanger
                                } else {
                                    GlassBtnKind::Primary
                                },
                                built.is_ok(),
                                cx.listener(|this, _, window, cx| {
                                    this.request_run_form(window, cx)
                                }),
                            )),
                    ),
            )
            .children(self.pending_danger.as_ref().map(|pending| {
                let reason = pending
                    .danger_reason
                    .clone()
                    .unwrap_or_else(|| "高危命令可能清除数据或中断连接".to_string());
                let confirm_heading = format!("⚠ 高危命令二次确认：{}", pending.display_cmd);
                div()
                    .id("adb-danger-confirm-banner")
                    .role(Role::Alert)
                    .accessibility_id("adb-danger-confirm-banner")
                    .aria_label(confirm_heading.clone())
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(p.red_soft_bg)
                    .border_1()
                    .border_color(p.red_soft_border)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.red_text)
                                    .child(confirm_heading),
                            )
                            .child(div().text_xs().text_color(p.text_secondary).child(reason)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(action_btn(
                                p,
                                "btn-adb-danger-cancel",
                                "取消",
                                GlassBtnKind::Secondary,
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.pending_danger = None;
                                    cx.notify();
                                }),
                            ))
                            .child(action_btn(
                                p,
                                "btn-adb-danger-confirm",
                                "确认执行",
                                GlassBtnKind::TintDanger,
                                true,
                                cx.listener(|this, _, window, cx| {
                                    this.confirm_pending_danger(window, cx);
                                }),
                            )),
                    )
            }))
            .children(self.toast_text.as_ref().map(|msg| {
                div()
                    .text_xs()
                    .text_color(if msg.starts_with('⚠') {
                        p.amber_text
                    } else {
                        p.green_text
                    })
                    .child(msg.clone())
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text_param_row(
        &self,
        p: GlassPalette,
        cmd_id: &'static str,
        key: &'static str,
        label: &'static str,
        required: bool,
        file_picker: Option<(bool, bool, &'static str)>,
        pkg_shortcut: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((input_entity, _)) = self.param_inputs.get(key) else {
            return div().into_any_element();
        };
        let label_text = if required {
            format!("{label} *")
        } else {
            label.to_string()
        };

        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(160.0))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(p.text_secondary)
                    .child(label_text),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Input::new(input_entity).small().cleanable(true)),
            )
            .children(file_picker.map(|(dirs, multi, btn_label)| {
                let k = key.to_string();
                action_btn(
                    p,
                    SharedString::from(format!("adb-pick-{cmd_id}-{key}")),
                    btn_label,
                    GlassBtnKind::Secondary,
                    true,
                    cx.listener(move |this, _, window, cx| {
                        this.pick_path_for_param(k.clone(), dirs, multi, btn_label, window, cx);
                    }),
                )
            }))
            .children(pkg_shortcut.map(|pkg| {
                let k = key.to_string();
                action_btn(
                    p,
                    SharedString::from(format!("adb-pkg-{cmd_id}-{key}")),
                    "填当前包名",
                    GlassBtnKind::Secondary,
                    true,
                    cx.listener(move |this, _, window, cx| {
                        this.set_param_value(&k, pkg.clone(), window, cx);
                    }),
                )
            }))
            .into_any_element()
    }

    fn render_console_card(
        &mut self,
        snap: &AppContextSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let line_count = self.output_lines.len();
        if self.pending_scroll_bottom && self.bottom_tab == BottomTab::Output {
            self.pending_scroll_bottom = false;
            if line_count > 0 {
                self.output_scroll
                    .scroll_to_item(line_count - 1, ScrollStrategy::Bottom);
            }
        }

        let body: AnyElement = match self.bottom_tab {
            BottomTab::Output => {
                self.ensure_output_cache();
                let rows = self.output_rows_cache.clone();
                let widest_idx = self.output_widest_idx;
                div()
                    .id("adb-console-output-wrap")
                    .role(Role::Region)
                    .accessibility_id("adb-console-output-wrap")
                    .aria_label("实时输出滚动区")
                    .relative()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .w_full()
                    .rounded(px(8.0))
                    .bg(p.input_bg)
                    .border_1()
                    .border_color(p.border_hairline)
                    .overflow_hidden()
                    .child(
                        uniform_list("adb-console-output", line_count, move |range, _, _| {
                            range
                                .map(|i| {
                                    let Some(line) = rows.get(i) else {
                                        return div().h(px(CONSOLE_ROW_HEIGHT)).into_any_element();
                                    };
                                    let color = match line.stream {
                                        OutputStreamKind::Stdout => p.text_primary,
                                        OutputStreamKind::Stderr => p.red_text,
                                        OutputStreamKind::System => p.text_tertiary,
                                    };
                                    div()
                                        .id(SharedString::from(format!("adb-out-row-{i}")))
                                        .h(px(CONSOLE_ROW_HEIGHT))
                                        .min_w_full()
                                        .flex()
                                        .items_center()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_family("Menlo")
                                        .text_color(color)
                                        .child(line.text.clone())
                                        .into_any_element()
                                })
                                .collect::<Vec<_>>()
                        })
                        .size_full()
                        .py_2()
                        .pl_2p5()
                        .pr_4()
                        .pb_4()
                        .with_horizontal_sizing_behavior(
                            ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .with_width_from_item(widest_idx)
                        .track_scroll(&self.output_scroll),
                    )
                    .scrollbar(&self.output_scroll, ScrollbarAxis::Both)
                    .into_any_element()
            }
            BottomTab::History => {
                if snap.history.is_empty() {
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("本次会话暂无命令执行记录。")
                        .into_any_element()
                } else {
                    div()
                        .id("adb-history-scroll")
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .children(snap.history.iter().enumerate().map(|(i, h)| {
                            let status_txt = if h.cancelled {
                                "已中止".to_string()
                            } else {
                                format!("exit {}", h.exit_code.unwrap_or(-1))
                            };
                            let ok = !h.cancelled && h.exit_code == Some(0);
                            let fill_args = h.raw_args.clone();
                            let rerun_args = h.raw_args.clone();
                            let rerun_title = h.title.clone();
                            let rerun_scoped = h.target_serial.is_some();
                            let copy_cmd = h.display_cmd.clone();
                            let view_out = h.output_preview.clone();
                            div()
                                .id(SharedString::from(format!("adb-hist-{i}")))
                                .p_2()
                                .rounded(px(9.0))
                                .bg(p.subcard_bg)
                                .border_1()
                                .border_color(p.border_hairline)
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .text_xs()
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(p.text_primary)
                                                        .child(h.title.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(if ok {
                                                            p.green_text
                                                        } else {
                                                            p.amber_text
                                                        })
                                                        .child(status_txt),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(p.text_tertiary)
                                                        .child(format!("{} ms", h.duration_ms)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .font_family("Menlo")
                                                .text_color(p.text_secondary)
                                                .child(h.display_cmd.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(action_btn(
                                            p,
                                            SharedString::from(format!("adb-hist-view-{i}")),
                                            "查看输出",
                                            GlassBtnKind::Secondary,
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                this.clear_output();
                                                for l in view_out.lines() {
                                                    this.append_output_line(OutputLine {
                                                        stream: OutputStreamKind::Stdout,
                                                        text: l.to_string(),
                                                    });
                                                }
                                                this.bottom_tab = BottomTab::Output;
                                                cx.notify();
                                            }),
                                        ))
                                        .child(action_btn(
                                            p,
                                            SharedString::from(format!("adb-hist-fill-{i}")),
                                            "回填",
                                            GlassBtnKind::Secondary,
                                            true,
                                            cx.listener(move |this, _, window, cx| {
                                                this.fill_raw_input(fill_args.clone(), window, cx);
                                            }),
                                        ))
                                        .child(action_btn(
                                            p,
                                            SharedString::from(format!("adb-hist-copy-{i}")),
                                            "复制",
                                            GlassBtnKind::Secondary,
                                            true,
                                            cx.listener(move |this, _, _, cx| {
                                                this.copy_text(copy_cmd.clone(), "命令", cx);
                                            }),
                                        ))
                                        .child(action_btn(
                                            p,
                                            SharedString::from(format!("adb-hist-run-{i}")),
                                            "重跑",
                                            GlassBtnKind::TintBlue,
                                            true,
                                            cx.listener(move |this, _, window, cx| {
                                                this.request_run_raw(
                                                    Some(rerun_args.clone()),
                                                    rerun_scoped,
                                                    Some(rerun_title.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )),
                                )
                        }))
                        .into_any_element()
                }
            }
        };

        let hist_label = format!("执行历史 ({})", snap.history.len());
        let trunc_badge = self.output_truncated.then_some("已截断旧行");

        panel_frame(p)
            .flex_1()
            .min_h(px(180.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .p_3()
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
                    .pb_2()
                    .border_b_1()
                    .border_color(p.divider)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(action_btn(
                                p,
                                "adb-tab-output",
                                "实时输出",
                                if self.bottom_tab == BottomTab::Output {
                                    GlassBtnKind::TintBlue
                                } else {
                                    GlassBtnKind::Secondary
                                },
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.bottom_tab = BottomTab::Output;
                                    cx.notify();
                                }),
                            ))
                            .child(action_btn(
                                p,
                                "adb-tab-history",
                                hist_label,
                                if self.bottom_tab == BottomTab::History {
                                    GlassBtnKind::TintBlue
                                } else {
                                    GlassBtnKind::Secondary
                                },
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.bottom_tab = BottomTab::History;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .id("adb-console-status")
                                    .role(Role::Status)
                                    .accessibility_id("adb-console-status")
                                    .aria_label(self.last_status_badge.clone())
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(self.last_status_badge.clone()),
                            )
                            .children(
                                trunc_badge
                                    .map(|t| div().text_xs().text_color(p.amber_text).child(t)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(action_btn(
                                p,
                                "btn-adb-copy-output",
                                "复制输出",
                                GlassBtnKind::Secondary,
                                !self.output_lines.is_empty(),
                                cx.listener(|this, _, _, cx| {
                                    let txt = this
                                        .output_lines
                                        .iter()
                                        .map(|l| l.text.as_str())
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    this.copy_text(txt, "控制台输出", cx);
                                }),
                            ))
                            .child(action_btn(
                                p,
                                "btn-adb-clear-console",
                                if self.bottom_tab == BottomTab::History {
                                    "清空历史"
                                } else {
                                    "清空输出"
                                },
                                GlassBtnKind::Secondary,
                                true,
                                cx.listener(|this, _, _, cx| {
                                    if this.bottom_tab == BottomTab::History {
                                        this.app.update(cx, |app, cx| app.clear_adb_history(cx));
                                    } else {
                                        this.clear_output();
                                        cx.notify();
                                    }
                                }),
                            )),
                    ),
            )
            .child(body)
            .into_any_element()
    }
}
