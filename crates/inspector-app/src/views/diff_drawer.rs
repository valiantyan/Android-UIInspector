use crate::state::properties::{
    format_diff_as_compose, format_diff_as_xml, format_editor_value, is_pixel_dimension_key,
};
use crate::state::{InspectorApp, PanelMask};
use crate::views::action_btn;
use crate::views::glass_chrome::glass_empty_state;
use crate::views::theme::{GlassBtnKind, GlassRadius, GlassType};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::scroll::ScrollableElement as _;

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let density = app
        .snapshot
        .snapshot
        .as_ref()
        .map(|s| s.density)
        .filter(|&d| d > 0.0)
        .unwrap_or(3.0);

    let mut recs: Vec<_> = app.edits.edit_diffs.values().collect();
    recs.sort_by(|a, b| a.node_id.cmp(&b.node_id).then(a.key.cmp(&b.key)));
    let total = recs.len();

    let rows: Vec<_> = recs
        .into_iter()
        .enumerate()
        .map(|(i, rec)| {
            let nid = rec.node_id;
            let key_owned = rec.key.clone();
            let fmt_diff_val = |v: &inspector_protocol::PropertyValue| {
                if is_pixel_dimension_key(&rec.key) {
                    let unit = if app.selection.use_dp_unit {
                        "dp"
                    } else {
                        "px"
                    };
                    format!(
                        "{}{unit}",
                        format_editor_value(&rec.key, v, density, app.selection.use_dp_unit)
                    )
                } else {
                    v.display_text()
                }
            };
            let orig_s = fmt_diff_val(&rec.original_raw);
            let cur_s = fmt_diff_val(&rec.current_raw);
            div()
                .id(SharedString::from(format!("diff-row-{i}")))
                .px_2p5()
                .py_1()
                .rounded(px(GlassRadius::MD))
                .hover(move |s| s.bg(p.row_hover_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_size(px(GlassType::BODY))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_color(p.text_secondary)
                                .truncate()
                                .child(rec.node_label.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(p.accent_text)
                                .font_weight(FontWeight::MEDIUM)
                                .child(rec.key.clone()),
                        )
                        .child(div().flex_shrink_0().text_color(p.red_text).child(orig_s))
                        .child(div().flex_shrink_0().text_color(p.text_tertiary).child("→"))
                        .child(div().flex_shrink_0().text_color(p.green_text).child(cur_s)),
                )
                .child(
                    action_btn(
                        p,
                        SharedString::from(format!("diff-reset-{i}")),
                        "还原",
                        GlassBtnKind::TintAmber,
                        true,
                        cx.listener(move |this, _, window, cx| {
                            this.reset_single_property(nid, key_owned.clone(), window, cx);
                        }),
                    )
                    .aria_label(format!("还原 {}", rec.key)),
                )
        })
        .collect();

    div()
        .h(px(182.0))
        .bg(p.drawer_bg)
        .border_t_1()
        .border_color(p.amber_soft_border)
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
                        .id("diff-drawer-header")
                        .role(Role::Heading)
                        .accessibility_id("diff-drawer-header")
                        .aria_label(format!("热改 Diff 清单 ({total})"))
                        .text_size(px(GlassType::TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.amber_text)
                        .child(format!("热改 Diff 清单 ({total})")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(action_btn(
                            p,
                            "btn-copy-diff-xml",
                            "复制 XML",
                            GlassBtnKind::Secondary,
                            total > 0,
                            cx.listener(move |this, _, _, cx| {
                                let xml = format_diff_as_xml(&this.edits.edit_diffs, density);
                                if !xml.is_empty() {
                                    this.copy_to_clipboard(&xml, "XML 改动片段", cx);
                                }
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-copy-diff-compose",
                            "复制 Compose",
                            GlassBtnKind::Secondary,
                            total > 0,
                            cx.listener(move |this, _, _, cx| {
                                let kt = format_diff_as_compose(&this.edits.edit_diffs, density);
                                if !kt.is_empty() {
                                    this.copy_to_clipboard(&kt, "Compose Modifier", cx);
                                }
                            }),
                        ))
                        .child(action_btn(
                            p,
                            "btn-close-diff",
                            "收起 ▾",
                            GlassBtnKind::Secondary,
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.edits.show_diff_drawer = false;
                                this.notify_panels(PanelMask::SHELL | PanelMask::PROPERTY, cx);
                            }),
                        )),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .p_2()
                .pr_3()
                .flex()
                .flex_col()
                .gap_1()
                .children(if rows.is_empty() {
                    vec![
                        glass_empty_state(
                            p,
                            "暂无热改记录",
                            "修改任意属性后将在此汇总，支持单项还原与 XML / Compose 片段导出。",
                        )
                        .id("diff-empty")
                        .role(Role::Status)
                        .accessibility_id("diff-empty")
                        .aria_label("暂无热改记录")
                        .p_3()
                        .into_any_element(),
                    ]
                } else {
                    rows.into_iter()
                        .map(IntoElement::into_any_element)
                        .collect()
                })
                .overflow_y_scrollbar()
                .id("diff-drawer-scroll"),
        )
}
