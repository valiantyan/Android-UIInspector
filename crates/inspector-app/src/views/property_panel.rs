use crate::state::InspectorApp;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::input::Input;
use inspector_protocol::{PropertyGroup, PropertyItem, PropertyValue};

pub fn render(app: &InspectorApp, cx: &mut Context<InspectorApp>) -> impl IntoElement {
    let Some(node) = app.selected_node() else {
        return div()
            .w(px(444.0))
            .h_full()
            .bg(rgb(0x111827))
            .border_1()
            .border_color(rgb(0x1e293b))
            .rounded_lg()
            .p_3()
            .text_xs()
            .text_color(rgb(0x64748b))
            .child("请选择一个控件以查看或热修改其属性。");
    };

    let id_display = node
        .res_id_name
        .as_deref()
        .map(|s| format!("@+id/{s} (只读)"))
        .unwrap_or_else(|| "无资源 ID".into());

    let source_hint = node
        .compose_source
        .clone()
        .or_else(|| {
            node.source_layout_res
                .as_ref()
                .map(|l| format!("res/layout/{l}.xml"))
        })
        .or_else(|| node.fragment_name.clone())
        .unwrap_or_else(|| node.class_name.clone());

    let owner_page = app.selected_owner_page();

    let identity_card = div()
        .p_2p5()
        .rounded_md()
        .bg(rgb(0x0f172a))
        .border_1()
        .border_color(rgb(0x1e293b))
        .flex()
        .flex_col()
        .gap_1p5()
        .text_xs()
        .children(owner_page.map(|(page_kind, page_fqcn)| {
            let short_page = page_fqcn
                .rsplit('.')
                .next()
                .unwrap_or(&page_fqcn)
                .to_string();
            let jump_fqcn = page_fqcn.clone();
            let jump_kind = page_kind.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_color(rgb(0x94a3b8))
                        .child(format!("所属 {page_kind}")),
                )
                .child(
                    div()
                        .id("btn-jump-owner-page")
                        .truncate()
                        .cursor_pointer()
                        .text_color(rgb(0x38bdf8))
                        .hover(|s| s.text_color(rgb(0x7dd3fc)))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.jump_to_fqcn(&jump_fqcn, &jump_kind, cx);
                        }))
                        .child(format!("{short_page} ↗")),
                )
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_color(rgb(0x94a3b8)).child("控件 ID"))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(id_display),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_color(rgb(0x94a3b8)).child("坐标 / 尺寸"))
                .child(div().child(format!(
                    "[{}, {}] · {} × {} px",
                    node.bounds.left,
                    node.bounds.top,
                    node.bounds.width(),
                    node.bounds.height()
                ))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .pt_1()
                .border_t_1()
                .border_color(rgb(0x1e293b))
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(0x38bdf8))
                        .child(source_hint),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .id("btn-jump-code")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(0x2563eb))
                                .hover(|s| s.bg(rgb(0x3b82f6)))
                                .cursor_pointer()
                                .text_color(rgb(0xffffff))
                                .on_click(cx.listener(|this, _, _, cx| this.jump_to_code(cx)))
                                .child("跳转源码 ↗"),
                        )
                        .child(
                            div()
                                .id("btn-jump-class")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(0x4338ca))
                                .hover(|s| s.bg(rgb(0x4f46e5)))
                                .cursor_pointer()
                                .text_color(rgb(0xffffff))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.jump_to_class_definition(cx)),
                                )
                                .child("跳转类 ↗"),
                        )
                        .child(
                            div()
                                .id("btn-reset-node")
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(rgb(0x334155))
                                .hover(|s| s.bg(rgb(0x475569)))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_selected_node(window, cx)
                                }))
                                .child("还原节点"),
                        ),
                ),
        );

    let groups = [
        (PropertyGroup::Layout, "布局尺寸 (Layout)"),
        (PropertyGroup::Spacing, "间距 (Padding / Margin)"),
        (PropertyGroup::Appearance, "外观与颜色 (Appearance)"),
        (PropertyGroup::Typography, "文字与字号 (Typography)"),
        (PropertyGroup::Transform, "缩放与旋转 (Transform)"),
        (PropertyGroup::Custom, "自定义控件反射属性 (CustomView)"),
        (PropertyGroup::Compose, "Compose 节点属性"),
    ];

    let mut group_blocks = Vec::new();
    for (grp, title) in groups {
        let items: Vec<&PropertyItem> = node.properties.iter().filter(|p| p.group == grp).collect();
        if items.is_empty() {
            continue;
        }
        let mut rows = Vec::with_capacity(items.len());
        for item in items {
            rows.push(render_property_row(app, item, cx));
        }
        group_blocks.push(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .p_2()
                .rounded_md()
                .bg(rgb(0x0f172a))
                .border_1()
                .border_color(rgb(0x1e293b))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(0x94a3b8))
                        .child(title),
                )
                .children(rows),
        );
    }

    div()
        .w(px(444.0))
        .h_full()
        .bg(rgb(0x111827))
        .border_1()
        .border_color(rgb(0x1e293b))
        .rounded_lg()
        .p_2()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .pb_1()
                .border_b_1()
                .border_color(rgb(0x1e293b))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("属性检查器 & 实时热重载（回车或点击应用立即生效）"),
        )
        .child(identity_card)
        .child(
            div()
                .id("props-scroll")
                .flex_1()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .children(group_blocks),
        )
}

fn render_property_row(
    app: &InspectorApp,
    item: &PropertyItem,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let color_preview = if let PropertyValue::Color(hex) = &item.value {
        parse_rgba_u32(hex).map(|c| {
            div()
                .w(px(18.0))
                .h(px(18.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(0x64748b))
                .bg(gpui::rgba(c))
        })
    } else {
        None
    };

    if !item.editable {
        return div()
            .flex()
            .flex_col()
            .gap_0p5()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_color(rgb(0x94a3b8)).child(item.label.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(color_preview)
                            .child(
                                div()
                                    .text_color(rgb(0x64748b))
                                    .child(item.value.display_text()),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .rounded_sm()
                                    .bg(rgb(0x334155))
                                    .text_color(rgb(0xfbbf24))
                                    .child("只读"),
                            ),
                    ),
            )
            .children(
                item.readonly_reason
                    .clone()
                    .map(|reason| div().text_color(rgb(0x64748b)).child(reason)),
            );
    }

    let key = item.key.clone();
    let is_numeric = matches!(item.value, PropertyValue::Int(_) | PropertyValue::Float(_));
    let step = match item.key.as_str() {
        "alpha" | "scale_x" | "scale_y" => 0.1,
        "rotation" | "rotation_x" | "rotation_y" => 5.0,
        "text_size_sp" => 1.0,
        _ => 4.0,
    };

    let item_dec = item.clone();
    let item_inc = item.clone();
    let key_apply = key.clone();

    let editor_widget = app
        .prop_editors
        .get(&item.key)
        .map(|entry| div().w(px(114.0)).child(Input::new(&entry.input)));

    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .child(div().text_color(rgb(0xcbd5e1)).child(item.label.clone()))
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(color_preview)
                .children(if is_numeric {
                    Some(
                        div()
                            .id(SharedString::from(format!("dec-{key}")))
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(0x1e293b))
                            .hover(|s| s.bg(rgb(0x334155)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.nudge_numeric_property(&item_dec, -step, window, cx);
                            }))
                            .child("-"),
                    )
                } else {
                    None
                })
                .children(editor_widget)
                .children(if is_numeric {
                    Some(
                        div()
                            .id(SharedString::from(format!("inc-{key}")))
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(0x1e293b))
                            .hover(|s| s.bg(rgb(0x334155)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.nudge_numeric_property(&item_inc, step, window, cx);
                            }))
                            .child("+"),
                    )
                } else {
                    None
                })
                .child(
                    div()
                        .id(SharedString::from(format!("apply-{key}")))
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(rgb(0x0f766e))
                        .hover(|s| s.bg(rgb(0x0d9488)))
                        .cursor_pointer()
                        .text_color(rgb(0xffffff))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.commit_property_editor(&key_apply, window, cx);
                        }))
                        .child("应用"),
                ),
        )
}

fn parse_rgba_u32(hex: &str) -> Option<u32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 8 {
        // Android #AARRGGBB -> GPUI 0xRRGGBBAA
        let a = u32::from_str_radix(&s[0..2], 16).ok()?;
        let rgb = u32::from_str_radix(&s[2..8], 16).ok()?;
        Some((rgb << 8) | a)
    } else if s.len() == 6 {
        let rgb = u32::from_str_radix(s, 16).ok()?;
        Some((rgb << 8) | 0xFF)
    } else {
        None
    }
}
