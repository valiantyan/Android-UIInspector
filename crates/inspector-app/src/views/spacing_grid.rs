use crate::state::InspectorApp;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use inspector_protocol::{PropertyItem, PropertyValue};

pub fn render_compact_spacing_grid(
    app: &InspectorApp,
    node_id: u64,
    title: &str,
    items: &[&PropertyItem],
    density: f32,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let p = app.palette();
    let cells: Vec<_> = items
        .iter()
        .map(|item| {
            let key = item.key.clone();
            let short_label = item.label.replace("Padding ", "").replace("Margin ", "");
            let item_dec = (*item).clone();
            let item_inc = (*item).clone();
            let key_apply = key.clone();
            let is_dirty_node = app.edit_diffs.contains_key(&(node_id, key.clone()));
            let is_invalid = app.invalid_prop_keys.contains(&key);
            let unit_suffix = if app.use_dp_unit { "dp" } else { "px" };
            let alt_hint = match item.value {
                PropertyValue::Int(px_val) if app.use_dp_unit => format!("{px_val}px"),
                PropertyValue::Int(px_val) => {
                    format!("{}dp", (px_val as f32 / density).round() as i64)
                }
                _ => String::new(),
            };
            let step = if app.use_dp_unit { 1.0 } else { 4.0 };
            let val_input = app
                .prop_editors
                .get(&key)
                .map(|entry| gpui_component::input::Input::new(&entry.input));

            div()
                .flex_1()
                .min_w(px(140.0))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children(is_dirty_node.then(|| {
                                    div().w(px(6.0)).h(px(6.0)).rounded_full().bg(p.amber)
                                }))
                                .child(
                                    div()
                                        .text_color(p.text_secondary)
                                        .child(format!("{short_label} ({unit_suffix})")),
                                ),
                        )
                        .child(div().text_color(p.text_tertiary).child(alt_hint)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded(px(9.0))
                        .border_1()
                        .border_color(if is_invalid { p.red } else { rgba(0x00000000) })
                        .child(
                            div()
                                .id(SharedString::from(format!("dec-{key}")))
                                .role(Role::Button)
                                .accessibility_id(SharedString::from(format!("dec-{key}")))
                                .aria_label(format!("减少 {key}"))
                                .w(px(22.0))
                                .h(px(24.0))
                                .rounded_full()
                                .bg(p.pill_bg())
                                .border_1()
                                .border_color(p.border_hairline)
                                .hover(move |s| {
                                    s.bg(p.pill_hover_bg()).border_color(p.border_accent)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(p.text_primary)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_dec, -step, window, cx);
                                }))
                                .child("−"),
                        )
                        .children(val_input.map(|inp| div().flex_1().min_w(px(46.0)).child(inp)))
                        .child(
                            div()
                                .id(SharedString::from(format!("inc-{key}")))
                                .role(Role::Button)
                                .accessibility_id(SharedString::from(format!("inc-{key}")))
                                .aria_label(format!("增加 {key}"))
                                .w(px(22.0))
                                .h(px(24.0))
                                .rounded_full()
                                .bg(p.pill_bg())
                                .border_1()
                                .border_color(p.border_hairline)
                                .hover(move |s| {
                                    s.bg(p.pill_hover_bg()).border_color(p.border_accent)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(p.text_primary)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_inc, step, window, cx);
                                }))
                                .child("+"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("apply-{key}")))
                                .role(Role::Button)
                                .accessibility_id(SharedString::from(format!("apply-{key}")))
                                .aria_label(format!("应用 {key}"))
                                .w(px(22.0))
                                .h(px(24.0))
                                .rounded_full()
                                .bg(p.pill_bg())
                                .border_1()
                                .border_color(p.border_hairline)
                                .hover(move |s| {
                                    s.bg(p.green_soft_bg)
                                        .border_color(p.green_soft_border)
                                        .text_color(p.green_text)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(p.text_tertiary)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.commit_property_editor(&key_apply, window, cx);
                                }))
                                .child("↵"),
                        ),
                )
        })
        .collect();

    let mut top_row = Vec::new();
    let mut bot_row = Vec::new();
    for (i, c) in cells.into_iter().enumerate() {
        if i < 2 {
            top_row.push(c);
        } else {
            bot_row.push(c);
        }
    }

    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .text_color(p.text_tertiary)
                .child(title.to_string()),
        )
        .child(div().flex().gap_2().children(top_row))
        .children((!bot_row.is_empty()).then(|| div().flex().gap_2().children(bot_row)))
}

pub fn render_color_presets(
    app: &InspectorApp,
    node_id: u64,
    key: String,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let p = app.palette();
    let presets = [
        ("#00000000", 0x00000000u32, "透明"),
        ("#44EF4444", 0xEF444466u32, "半透红"),
        ("#4422C55E", 0x22C55E66u32, "半透绿"),
        ("#FFFFFFFF", 0xFFFFFFFFu32, "白"),
        ("#FF000000", 0x000000FFu32, "黑"),
    ];
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .children(presets.into_iter().map(|(hex, rgba_col, label)| {
            let k = key.clone();
            let h = hex.to_string();
            div()
                .id(SharedString::from(format!("color-preset-{key}-{label}")))
                .w(px(16.0))
                .h(px(16.0))
                .rounded_full()
                .border_1()
                .border_color(if rgba_col & 0xFF == 0 {
                    p.red_soft_border
                } else {
                    p.border_strong
                })
                .bg(rgba(rgba_col))
                .hover(move |s| s.border_color(p.border_accent))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.apply_property_edit(
                        node_id,
                        k.clone(),
                        PropertyValue::Color(h.clone()),
                        window,
                        cx,
                    );
                }))
        }))
}
