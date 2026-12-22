use crate::state::InspectorApp;
use crate::state::properties::{format_diff_as_compose, format_diff_as_xml};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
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
                .px_2()
                .py_1()
                .rounded_sm()
                .hover(|s| s.bg(rgb(0x0f172a)))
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
                                .text_color(rgb(0x94a3b8))
                                .truncate()
                                .child(rec.node_label.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(0x38bdf8))
                                .child(rec.key.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(0xfca5a5))
                                .child(orig_s),
                        )
                        .child(div().flex_shrink_0().text_color(rgb(0x64748b)).child("→"))
                        .child(div().flex_shrink_0().text_color(rgb(0x86efac)).child(cur_s)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("diff-reset-{i}")))
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x1e293b))
                        .hover(|s| s.bg(rgb(0x9a3412)))
                        .cursor_pointer()
                        .text_color(rgb(0xfde68a))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reset_single_property(nid, key_owned.clone(), window, cx);
                        }))
                        .child("还原"),
                )
        })
        .collect();

    div()
        .h(px(176.0))
        .bg(rgb(0x020617))
        .border_t_1()
        .border_color(rgb(0x9a3412))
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
                        .id("diff-drawer-header")
                        .role(Role::Heading)
                        .accessibility_id("diff-drawer-header")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(0xfdba74))
                        .child(format!("热改 Diff 清单 ({total})")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("btn-copy-diff-xml")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let xml = format_diff_as_xml(&this.edit_diffs, density);
                                    if !xml.is_empty() {
                                        this.copy_to_clipboard(&xml, "XML 改动片段", cx);
                                    }
                                }))
                                .child("复制 XML"),
                        )
                        .child(
                            div()
                                .id("btn-copy-diff-compose")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let kt = format_diff_as_compose(&this.edit_diffs, density);
                                    if !kt.is_empty() {
                                        this.copy_to_clipboard(&kt, "Compose Modifier", cx);
                                    }
                                }))
                                .child("复制 Compose"),
                        )
                        .child(
                            div()
                                .id("btn-close-diff")
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(rgb(0x1e293b))
                                .hover(|s| s.bg(rgb(0x334155)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_diff_drawer = false;
                                    cx.notify();
                                }))
                                .child("收起 ▾"),
                        ),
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
                            .px_2()
                            .py_1()
                            .text_xs()
                            .text_color(rgb(0x64748b))
                            .child("暂无热改记录（修改任意属性后将在此汇总）"),
                    ]
                } else {
                    rows
                }),
        )
}
