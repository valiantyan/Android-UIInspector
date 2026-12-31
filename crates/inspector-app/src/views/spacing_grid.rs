use crate::state::InspectorApp;
use crate::state::properties::format_editor_value;
use crate::views::glass_chrome::glass_icon_btn;
use crate::views::theme::{GlassBtnKind, GlassPalette, GlassRadius, GlassType};
use gpui::{
    App, Entity, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgba,
};
use gpui_component::Sizable as _;
use inspector_protocol::{PropertyItem, PropertyValue};

pub fn render_compact_spacing_grid(
    app_entity: Entity<InspectorApp>,
    app: &InspectorApp,
    node_id: u64,
    title: &str,
    items: &[&PropertyItem],
    density: f32,
    cx: &App,
) -> impl IntoElement + use<> {
    let p = app.palette();
    let use_dp = app.selection.use_dp_unit;
    let cells: Vec<_> = items
        .iter()
        .map(|item| {
            let key = item.key.clone();
            let short_label = item.label.replace("Padding ", "").replace("Margin ", "");
            let item_dec = (*item).clone();
            let item_inc = (*item).clone();
            let item_edit = (*item).clone();
            let key_apply = key.clone();
            let is_dirty_node = app.edits.edit_diffs.contains_key(&(node_id, key.clone()));
            let is_invalid = app.edits.invalid_prop_keys.contains(&key);
            let unit_suffix = if use_dp { "dp" } else { "px" };
            let effective_val = app
                .edits
                .pending_prop_values
                .get(&(node_id, key.clone()))
                .unwrap_or(&item.value);
            let alt_hint = match *effective_val {
                PropertyValue::Int(px_val) if use_dp => format!("{px_val}px"),
                PropertyValue::Int(px_val) => {
                    format!("{}dp", (px_val as f32 / density).round() as i64)
                }
                _ => String::new(),
            };
            let step = if use_dp { 1.0 } else { 4.0 };
            let active_editor = app
                .selection
                .active_prop_editor
                .as_ref()
                .filter(|e| e.node_id == node_id && e.key == key);

            let (is_uncommitted, val_widget) = match active_editor {
                Some(entry) => {
                    let cur_text = entry.input.read(cx).value().trim().to_string();
                    let uncommitted = cur_text != entry.snapshot_text.trim();
                    (
                        uncommitted,
                        div()
                            .flex_1()
                            .min_w(px(28.0))
                            .child(gpui_component::input::Input::new(&entry.input).small())
                            .into_any_element(),
                    )
                }
                None => {
                    let display_val = format_editor_value(&key, effective_val, density, use_dp);
                    let pill_id = SharedString::from(format!("prop-val-{key}"));
                    let app_act = app_entity.clone();
                    let pill = div()
                        .id(pill_id.clone())
                        .role(Role::Button)
                        .accessibility_id(pill_id)
                        .aria_label(format!("编辑 {}: {}", item.label, display_val))
                        .flex_1()
                        .min_w(px(28.0))
                        .h(px(24.0))
                        .px_1p5()
                        .rounded(px(GlassRadius::MD))
                        .bg(p.input_bg)
                        .border_1()
                        .border_color(if is_invalid { p.red } else { p.border_hairline })
                        .hover(move |s| s.border_color(p.border_accent))
                        .cursor_text()
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .text_size(px(GlassType::BODY))
                        .text_color(p.text_primary)
                        .on_click(move |_, window, cx| {
                            let prop = item_edit.clone();
                            app_act.update(cx, |this, cx| {
                                this.activate_property_editor(node_id, &prop, window, cx);
                            });
                        })
                        .child(div().min_w_0().truncate().child(display_val))
                        .into_any_element();
                    (false, pill)
                }
            };

            let row_border = if is_invalid {
                p.red
            } else if is_uncommitted {
                p.amber_soft_border
            } else {
                rgba(0x00000000)
            };

            let app_dec = app_entity.clone();
            let app_inc = app_entity.clone();
            let app_apply = app_entity.clone();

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
                            .on_click(move |_, window, cx| {
                                let prop = item_dec.clone();
                                app_dec.update(cx, |this, cx| {
                                    this.nudge_numeric_property(&prop, -step, window, cx);
                                });
                            }),
                        )
                        .child(val_widget)
                        .child(
                            glass_icon_btn(
                                p,
                                SharedString::from(format!("inc-{key}")),
                                "+",
                                format!("增加 {key}"),
                                GlassBtnKind::Secondary,
                                true,
                            )
                            .on_click(move |_, window, cx| {
                                let prop = item_inc.clone();
                                app_inc.update(cx, |this, cx| {
                                    this.nudge_numeric_property(&prop, step, window, cx);
                                });
                            }),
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
                            .on_click(move |_, window, cx| {
                                let k = key_apply.clone();
                                app_apply.update(cx, |this, cx| {
                                    this.commit_property_editor(&k, window, cx);
                                });
                            }),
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
    app_entity: Entity<InspectorApp>,
    p: GlassPalette,
    node_id: u64,
    key: String,
) -> impl IntoElement + use<> {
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
            let app_click = app_entity.clone();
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
                .on_click(move |_, window, cx| {
                    let k_c = k.clone();
                    let h_c = h.clone();
                    app_click.update(cx, |this, cx| {
                        this.apply_property_edit(
                            node_id,
                            k_c,
                            PropertyValue::Color(h_c),
                            window,
                            cx,
                        );
                    });
                })
        }))
}
