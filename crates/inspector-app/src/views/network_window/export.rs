use super::NetworkWindowView;
use super::store::NetworkWindowStore;
use crate::state::network_export::{
    ExportRequest, NetworkExportFormat, NetworkExportMode, count_outcomes, default_export_dir,
    infer_tz_offset_ms, now_epoch_ms, resolve_direct_export_dir, select_records_for_export,
    suggested_export_filename, write_export_file,
};
use crate::views::glass_chrome::{ToastTone, glass_dropdown_btn, glass_segment_item};
use crate::views::popover_surface;
use crate::views::theme::{GlassBtnKind, GlassPalette, glass_segment_track};
use gpui::{
    Anchor, AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, point, prelude::FluentBuilder as _, px,
};
use inspector_protocol::NetworkRecord;
use std::path::PathBuf;
use std::sync::Arc;

struct ExportMenuState {
    open: bool,
    enabled: bool,
    format: NetworkExportFormat,
    show_visible: bool,
    visible_desc: String,
    visible_count: usize,
    all_count: usize,
    success_count: usize,
    failed_count: usize,
}

fn render_format_selector_row(
    p: GlassPalette,
    active_format: NetworkExportFormat,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    div()
        .px_2p5()
        .py_1p5()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_secondary)
                .child("格式"),
        )
        .child(
            glass_segment_track(p).children(NetworkExportFormat::ALL.into_iter().map(|fmt| {
                let active = fmt == active_format;
                let id = fmt.button_id();
                glass_segment_item(
                    p,
                    id,
                    fmt.label(),
                    format!("导出格式 {}", fmt.label()),
                    active,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.export_format = fmt;
                    cx.notify();
                }))
            })),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn menu_option_row(
    p: GlassPalette,
    id: &'static str,
    title: &'static str,
    subtitle: String,
    count: usize,
    badge_style: (gpui::Rgba, gpui::Rgba, gpui::Rgba),
    mode: NetworkExportMode,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    let enabled = count > 0;
    let count_text = format!("{count} 条");
    let aria = format!("{title} ({count_text})");
    let (b_bg, b_border, b_fg) = badge_style;

    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(aria)
        .px_2p5()
        .py_1p5()
        .rounded(px(9.0))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(p.row_hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.start_export(mode, cx);
                }))
        })
        .when(!enabled, |d| d.opacity(0.45))
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if enabled {
                            p.text_primary
                        } else {
                            p.text_tertiary
                        })
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_full()
                .bg(b_bg)
                .border_1()
                .border_color(b_border)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(b_fg)
                .child(count_text),
        )
        .into_any_element()
}

pub(super) fn render_export_control(
    p: GlassPalette,
    store: &NetworkWindowStore,
    live_records: &[Arc<NetworkRecord>],
    enabled: bool,
    shown_count: usize,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    let (success_count, failed_count) = if store.show_export_menu {
        count_outcomes(live_records)
    } else {
        (0, 0)
    };
    let state = ExportMenuState {
        open: store.show_export_menu,
        enabled,
        format: store.export_format,
        show_visible: store.is_view_filtered_or_pinned(),
        visible_desc: store.visible_filter_summary(),
        visible_count: shown_count,
        all_count: live_records.len(),
        success_count,
        failed_count,
    };
    let enabled = state.enabled;
    let was_open = state.open;
    let trigger = glass_dropdown_btn(
        p,
        "btn-net-export",
        "导出 ▾",
        GlassBtnKind::TintBlue,
        enabled,
        cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if this.store.show_export_menu == was_open {
                this.store.show_export_menu = !was_open;
                cx.notify();
            }
        }),
        cx.listener(|this, _, _, cx| {
            this.store.show_export_menu = !this.store.show_export_menu;
            cx.notify();
        }),
    )
    .aria_label("导出网络请求");

    let popover = (enabled && state.open).then(|| {
        let mut menu = div()
            .id("net-export-menu")
            .role(Role::Group)
            .accessibility_id("net-export-menu")
            .aria_label("导出选项")
            .w(px(276.0))
            .p_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(render_format_selector_row(p, state.format, cx))
            .child(div().my_0p5().h(px(1.0)).w_full().bg(p.divider));

        if state.show_visible {
            menu = menu
                .child(menu_option_row(
                    p,
                    "btn-net-export-visible",
                    "导出当前可见",
                    state.visible_desc,
                    state.visible_count,
                    (p.accent_soft_bg, p.accent_soft_border, p.accent_text),
                    NetworkExportMode::Visible,
                    cx,
                ))
                .child(div().my_0p5().h(px(1.0)).w_full().bg(p.divider));
        }

        menu = menu
            .child(menu_option_row(
                p,
                "btn-net-export-all",
                "导出全部",
                "含成功、失败与请求中".to_string(),
                state.all_count,
                (p.subcard_bg, p.border_hairline, p.text_secondary),
                NetworkExportMode::All,
                cx,
            ))
            .child(menu_option_row(
                p,
                "btn-net-export-success",
                "导出仅成功",
                "HTTP 2xx / 3xx 且无异常".to_string(),
                state.success_count,
                (p.green_soft_bg, p.green_soft_border, p.green_text),
                NetworkExportMode::Success,
                cx,
            ))
            .child(menu_option_row(
                p,
                "btn-net-export-failed",
                "导出仅失败",
                "ERR 异常或 HTTP 4xx / 5xx".to_string(),
                state.failed_count,
                (p.red_soft_bg, p.red_soft_border, p.red_text),
                NetworkExportMode::Failed,
                cx,
            ));

        div().absolute().right_0().top_full().child(popover_surface(
            p,
            Anchor::TopRight,
            point(px(0.0), px(6.0)),
            menu,
            cx.listener(|this, _, _, cx| {
                this.store.show_export_menu = false;
                cx.notify();
            }),
        ))
    });

    div()
        .relative()
        .child(trigger)
        .children(popover)
        .into_any_element()
}

pub(super) fn render_reveal_export_btn(
    p: GlassPalette,
    export_path: PathBuf,
    cx: &mut Context<NetworkWindowView>,
) -> AnyElement {
    div()
        .id("btn-net-reveal-export")
        .role(Role::Button)
        .accessibility_id("btn-net-reveal-export")
        .aria_label("在 Finder 中显示")
        .flex_shrink_0()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(p.accent_soft_bg)
        .border_1()
        .border_color(p.accent_soft_border)
        .hover(move |s| s.border_color(p.border_accent))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.accent_text)
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.reveal_path(&export_path);
        }))
        .child("在 Finder 中显示")
        .into_any_element()
}

impl NetworkWindowView {
    pub(super) fn start_export(&mut self, mode: NetworkExportMode, cx: &mut Context<Self>) {
        self.store.show_export_menu = false;
        let format = self.store.export_format;
        let (live_records, package_name) = {
            let app_ref = self.app.read(cx);
            let pkg = app_ref
                .session
                .selected_process_idx
                .and_then(|i| app_ref.session.processes.get(i))
                .map(|p| p.package_name.clone())
                .or_else(|| {
                    app_ref
                        .snapshot
                        .snapshot
                        .as_ref()
                        .map(|s| s.package_name().to_string())
                });
            (app_ref.network_records_snapshot(), pkg)
        };

        let visible_records = if mode == NetworkExportMode::Visible {
            self.store.current_visible_records(&live_records)
        } else {
            Vec::new()
        };
        let records = select_records_for_export(mode, &live_records, &visible_records);
        if records.is_empty() {
            self.show_toast("当前无可导出的网络请求记录", ToastTone::Error, cx);
            return;
        }

        let exported_at_ms = now_epoch_ms();
        let tz_offset_ms = infer_tz_offset_ms(&records);
        let suggested = suggested_export_filename(
            package_name.as_deref(),
            mode,
            format,
            exported_at_ms,
            tz_offset_ms,
        );
        let direct_dir = resolve_direct_export_dir();
        let default_dir = default_export_dir();
        let req = ExportRequest { format, records };

        cx.notify();
        if let Some(target_dir) = direct_dir {
            cx.spawn(async move |this, cx| {
                let mut path = target_dir.join(&suggested);
                if path.extension().is_none() {
                    path.set_extension(format.extension());
                }
                let write_path = path.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(parent) = write_path.parent() {
                            std::fs::create_dir_all(parent)
                                .map_err(|e| format!("创建导出目录失败: {e}"))?;
                        }
                        write_export_file(&write_path, &req)
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    let gen_id = match result {
                        Ok(count) => {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| path.display().to_string());
                            this.store.set_export_success_toast(
                                format!("已导出 {count} 条请求至 {name}"),
                                path,
                            )
                        }
                        Err(err) => this
                            .store
                            .set_toast(format!("导出失败: {err}"), ToastTone::Error),
                    };
                    this.schedule_toast_dismiss(gen_id, cx);
                    cx.notify();
                });
            })
            .detach();
            return;
        }

        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut path))) = rx.await else {
                return;
            };
            if path.extension().is_none() {
                path.set_extension(format.extension());
            }
            let write_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { write_export_file(&write_path, &req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let gen_id = match result {
                    Ok(count) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.display().to_string());
                        this.store.set_export_success_toast(
                            format!("已导出 {count} 条请求至 {name}"),
                            path,
                        )
                    }
                    Err(err) => this
                        .store
                        .set_toast(format!("导出失败: {err}"), ToastTone::Error),
                };
                this.schedule_toast_dismiss(gen_id, cx);
                cx.notify();
            });
        })
        .detach();
    }
}
