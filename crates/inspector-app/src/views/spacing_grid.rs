use crate::state::InspectorApp;
use crate::views::glass_chrome::glass_icon_btn;
use crate::views::theme::{GlassBtnKind, GlassRadius, GlassType};
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use gpui_component::Sizable as _;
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
            let (is_uncommitted, val_input) = match app.prop_editors.get(&key) {
                Some(entry) => {
                    let cur_text = entry.input.read(cx).value().trim().to_string();
                    let uncommitted = cur_text != entry.snapshot_text.trim();
                    (
                        uncommitted,
                        Some(gpui_component::input::Input::new(&entry.input).small()),
                    )
                }
                None => (false, None),
            };

            let row_border = if is_invalid {
                p.red
            } else if is_uncommitted {
                p.amber_soft_border
            } else {
                rgba(0x00000000)
            };

            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .text_size(px(GlassType::CAPTION))
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .children((is_dirty_node || is_uncommitted).then(|| {
                                    div()
                                        .flex_shrink_0()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(p.amber)
                                }))
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(if is_uncommitted {
                                            p.amber_text
                                        } else {
                                            p.text_secondary
                                        })
                                        .child(format!("{short_label} ({unit_suffix})")),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(p.text_tertiary)
                                .child(alt_hint),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .rounded(px(GlassRadius::MD))
                        .border_1()
                        .border_color(row_border)
                        .child(
                            glass_icon_btn(
                                p,
                                SharedString::from(format!("dec-{key}")),
                                "−",
                                format!("减少 {key}"),
                                GlassBtnKind::Secondary,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_dec, -step, window, cx);
                                },
                            )),
                        )
                        .children(val_input.map(|inp| div().flex_1().min_w(px(28.0)).child(inp)))
                        .child(
                            glass_icon_btn(
                                p,
                                SharedString::from(format!("inc-{key}")),
                                "+",
                                format!("增加 {key}"),
                                GlassBtnKind::Secondary,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_inc, step, window, cx);
                                },
                            )),
                        )
                        .child(
                            glass_icon_btn(
                                p,
                                SharedString::from(format!("apply-{key}")),
                                "↵",
                                format!("应用 {key}"),
                                if is_uncommitted {
                                    GlassBtnKind::TintGreen
                                } else {
                                    GlassBtnKind::Secondary
                                },
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.commit_property_editor(&key_apply, window, cx);
                                },
                            )),
                        ),
                )
                .children(is_invalid.then(|| {
                    div()
                        .text_size(px(GlassType::CAPTION))
                        .text_color(p.red_text)
                        .child("格式无效，请输入有效数字")
                }))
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
        .id(SharedString::from(format!(
            "spacing-grid-{}",
            title.to_ascii_lowercase()
        )))
        .accessibility_id(SharedString::from(format!(
            "spacing-grid-{}",
            title.to_ascii_lowercase()
        )))
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap_1p5()
        .child(
            div()
                .text_size(px(GlassType::CAPTION))
                .text_color(p.text_tertiary)
                .child(title.to_string()),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .gap_1p5()
                .children(top_row),
        )
        .children((!bot_row.is_empty()).then(|| {
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .gap_1p5()
                .children(bot_row)
        }))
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
                .active(|s| s.opacity(0.8))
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
