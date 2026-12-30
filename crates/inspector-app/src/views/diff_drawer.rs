use crate::state::InspectorApp;
use crate::state::properties::{format_diff_as_compose, format_diff_as_xml};
use crate::views::action_btn;
use crate::views::theme::GlassBtnKind;
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let p = app.palette();
    let density = app
        .snapshot
        .as_ref()
        .map(|s| s.density)
        .filter(|&d| d > 0.0)
        .unwrap_or(3.0);

    let mut recs: Vec<_> = app.edit_diffs.values().collect();
    recs.sort_by(|a, b| a.node_id.cmp(&b.node_id).then(a.key.cmp(&b.key)));
    let total = recs.len();

    let rows: Vec<_> = recs
        .into_iter()
        .enumerate()
        .map(|(i, rec)| {
            let nid = rec.node_id;
            let key_owned = rec.key.clone();
            let orig_s = rec.original_raw.display_text();
            let cur_s = rec.current_raw.display_text();
            div()
                .id(SharedString::from(format!("diff-row-{i}")))
                .px_2p5()
                .py_1()
                .rounded(px(8.0))
                .hover(move |s| s.bg(p.row_hover_bg))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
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
                    div()
                        .id(SharedString::from(format!("diff-reset-{i}")))
                        .role(Role::Button)
                        .accessibility_id(SharedString::from(format!("diff-reset-{i}")))
                        .aria_label(format!("还原 {}", rec.key))
                        .flex_shrink_0()
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(p.amber_soft_bg)
                        .border_1()
                        .border_color(p.amber_soft_border)
                        .hover(move |s| s.bg(p.amber_soft_border))
                        .cursor_pointer()
                        .text_color(p.amber_text)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reset_single_property(nid, key_owned.clone(), window, cx);
                        }))
                        .child("还原"),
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
                .text_xs()
                .child(
                    div()
                        .id("diff-drawer-header")
                        .role(Role::Heading)
                        .accessibility_id("diff-drawer-header")
                        .aria_label(format!("热改 Diff 清单 ({total})"))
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
                                let xml = format_diff_as_xml(&this.edit_diffs, density);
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
                                let kt = format_diff_as_compose(&this.edit_diffs, density);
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
                                this.show_diff_drawer = false;
                                cx.notify();
                            }),
                        )),
                ),
        )
        .child(
            div()
                .id("diff-drawer-scroll")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .children(if rows.is_empty() {
                    vec![
                        div()
                            .id("diff-empty")
                            .role(Role::Status)
                            .accessibility_id("diff-empty")
                            .aria_label("暂无热改记录")
                            .px_2p5()
                            .py_1()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child("暂无热改记录（修改任意属性后将在此汇总）"),
                    ]
                } else {
                    rows
                }),
        )
}
