use crate::state::InspectorApp;
use crate::state::properties::{format_editor_value, is_pixel_dimension_key};
use crate::views::glass_chrome::{glass_icon_btn, glass_segment_item};
use crate::views::spacing_grid;
use crate::views::theme::{GlassBtnKind, GlassRadius, GlassType, glass_segment_track};
use crate::views::ui::Input;
use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba,
};
use inspector_protocol::{PropertyItem, PropertyValue};

/// Renders a single property row using Click-to-Edit:
/// - Idle editable properties render a lightweight static value pill (`prop-val-{key}`) with
///   **0 `InputState` entities allocated**.
/// - Clicking `prop-val-{key}` (or `apply-{key}`) activates the single `ActivePropertyEditor`
///   slot and focuses an `Input` inline; `Enter` / `Blur` / `Esc` returns cleanly to 0 editors.
/// - Steppers (`dec-{key}` / `inc-{key}`) operate directly without allocating an `InputState`.
pub fn render_property_row(
    app_entity: Entity<InspectorApp>,
    app: &InspectorApp,
    node_id: u64,
    item: &PropertyItem,
    density: f32,
    cx: &App,
) -> AnyElement {
    let p = app.palette();
    let use_dp = app.selection.use_dp_unit;
    let effective_val = app
        .edits
        .pending_prop_values
        .get(&(node_id, item.key.clone()))
        .unwrap_or(&item.value);

    let is_transparent_color = matches!(effective_val, PropertyValue::Color(hex) if parse_rgba_u32(hex).is_some_and(|c| c & 0xFF == 0));
    let color_preview = if let PropertyValue::Color(hex) = effective_val {
        parse_rgba_u32(hex).map(|c| {
            div()
                .w(px(18.0))
                .h(px(18.0))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(if is_transparent_color {
                    p.red_soft_border
                } else {
                    p.border_strong
                })
                .bg(rgba(c))
                .flex()
                .items_center()
                .justify_center()
                .children(
                    is_transparent_color.then(|| div().text_xs().text_color(p.red_text).child("∅")),
                )
        })
    } else {
        None
    };

    let is_prop_dirty = app
        .edits
        .edit_diffs
        .contains_key(&(node_id, item.key.clone()));

    let dp_hint = if is_pixel_dimension_key(&item.key) {
        if let PropertyValue::Int(px_val) = *effective_val {
            if use_dp {
                Some(format!("{px_val}px"))
            } else {
                let dp = (px_val as f32 / density).round() as i64;
                Some(format!("{dp}dp"))
            }
        } else {
            None
        }
    } else {
        None
    };

    let label_base = if item.editable {
        div().flex_1().min_w_0()
    } else {
        div().flex_shrink_0().max_w(px(124.0))
    };
    let label_el = label_base
        .flex()
        .items_center()
        .gap_1()
        .children(is_prop_dirty.then(|| {
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(p.amber)
        }))
        .child(
            div()
                .truncate()
                .text_color(if item.editable {
                    p.text_primary
                } else {
                    p.text_secondary
                })
                .child(if use_dp && is_pixel_dimension_key(&item.key) {
                    format!("{} (dp)", item.label.trim_end_matches(" (px)"))
                } else {
                    item.label.clone()
                }),
        )
        .children(dp_hint.map(|dp| div().flex_shrink_0().text_color(p.text_tertiary).child(dp)));

    if !item.editable {
        let display_val = format_readonly_property_value(&item.key, effective_val, density, use_dp);
        let copy_val = display_val.clone();
        let copy_label = item.label.clone();
        let ro_id = SharedString::from(format!("copy-ro-prop-{}", item.key));
        let app_copy = app_entity;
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
                    .child(label_el)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_1p5()
                            .children(color_preview)
                            .child(
                                div()
                                    .id(ro_id.clone())
                                    .role(Role::Button)
                                    .accessibility_id(ro_id)
                                    .aria_label(format!("复制 {}: {}", item.label, display_val))
                                    .min_w_0()
                                    .truncate()
                                    .cursor_pointer()
                                    .text_color(p.text_secondary)
                                    .hover(move |s| s.text_color(p.accent_text))
                                    .on_click(move |_, _, cx| {
                                        let v = copy_val.clone();
                                        let lbl = copy_label.clone();
                                        app_copy.update(cx, |this, cx| {
                                            this.copy_to_clipboard(&v, &lbl, cx);
                                        });
                                    })
                                    .child(display_val),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(p.segment_track_bg)
                                    .text_color(p.text_tertiary)
                                    .child("只读"),
                            ),
                    ),
            )
            .children(
                item.readonly_reason
                    .clone()
                    .map(|reason| div().text_color(p.text_tertiary).child(reason)),
            )
            .into_any_element();
    }

    // Segmented control for LayoutParams mode (MATCH_PARENT | WRAP_CONTENT | FIXED)
    if matches!(item.key.as_str(), "width_mode" | "height_mode") {
        let cur = effective_val.display_text();
        let key_owned = item.key.clone();
        let options = [
            ("MATCH_PARENT", "MATCH"),
            ("WRAP_CONTENT", "WRAP"),
            ("FIXED", "FIXED"),
        ];
        return div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(label_el)
            .child(
                glass_segment_track(p).children(options.into_iter().map(|(val, text)| {
                    let active = cur.eq_ignore_ascii_case(val);
                    let val_owned = val.to_string();
                    let k = key_owned.clone();
                    let app_edit = app_entity.clone();
                    glass_segment_item(
                        p,
                        SharedString::from(format!("lp-opt-{key_owned}-{val}")),
                        text,
                        val,
                        active,
                    )
                    .on_click(move |_, window, cx| {
                        let k_c = k.clone();
                        let v_c = val_owned.clone();
                        app_edit.update(cx, |this, cx| {
                            this.apply_property_edit(
                                node_id,
                                k_c,
                                PropertyValue::String(v_c),
                                window,
                                cx,
                            );
                        });
                    })
                })),
            )
            .into_any_element();
    }

    // Ergonomic segmented control for View visibility
    if item.key == "visibility" {
        let cur = effective_val.display_text();
        let options = [
            ("VISIBLE", "VISIBLE"),
            ("INVISIBLE", "INVISIBLE"),
            ("GONE", "GONE"),
        ];
        return div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(label_el)
            .child(
                glass_segment_track(p).children(options.into_iter().map(|(val, text)| {
                    let active = cur.eq_ignore_ascii_case(val);
                    let val_owned = val.to_string();
                    let app_edit = app_entity.clone();
                    glass_segment_item(
                        p,
                        SharedString::from(format!("vis-opt-{val}")),
                        text,
                        val,
                        active,
                    )
                    .on_click(move |_, window, cx| {
                        let v_c = val_owned.clone();
                        app_edit.update(cx, |this, cx| {
                            this.apply_property_edit(
                                node_id,
                                "visibility".into(),
                                PropertyValue::String(v_c),
                                window,
                                cx,
                            );
                        });
                    })
                })),
            )
            .into_any_element();
    }

    // One-click pill toggle for Bool properties
    if let PropertyValue::Bool(cur_bool) = *effective_val {
        let key_owned = item.key.clone();
        let toggle_id = SharedString::from(format!("bool-toggle-{}", item.key));
        let app_bool = app_entity;
        return div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(label_el)
            .child(
                div()
                    .id(toggle_id.clone())
                    .role(Role::Button)
                    .accessibility_id(toggle_id)
                    .aria_label(format!(
                        "{}: {}",
                        item.key,
                        if cur_bool { "true" } else { "false" }
                    ))
                    .px_3()
                    .py_0p5()
                    .rounded_full()
                    .bg(if cur_bool {
                        p.green_soft_bg
                    } else {
                        p.segment_track_bg
                    })
                    .border_1()
                    .border_color(if cur_bool {
                        p.green_soft_border
                    } else {
                        p.border_hairline
                    })
                    .hover(move |s| s.border_color(p.border_accent))
                    .cursor_pointer()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if cur_bool {
                        p.green_text
                    } else {
                        p.text_secondary
                    })
                    .on_click(move |_, window, cx| {
                        let k_c = key_owned.clone();
                        app_bool.update(cx, |this, cx| {
                            this.apply_property_edit(
                                node_id,
                                k_c,
                                PropertyValue::Bool(!cur_bool),
                                window,
                                cx,
                            );
                        });
                    })
                    .child(if cur_bool { "true" } else { "false" }),
            )
            .into_any_element();
    }

    let key = item.key.clone();
    let is_numeric = matches!(item.value, PropertyValue::Int(_) | PropertyValue::Float(_));
    let step = match item.key.as_str() {
        "alpha" | "scale_x" | "scale_y" => 0.1,
        "rotation" | "rotation_x" | "rotation_y" => 5.0,
        "text_size_sp" => 1.0,
        k if is_pixel_dimension_key(k) && use_dp => 1.0,
        _ => 4.0,
    };

    let item_dec = item.clone();
    let item_inc = item.clone();
    let item_edit = item.clone();
    let key_apply = key.clone();
    let is_invalid = app.edits.invalid_prop_keys.contains(&key);
    let input_w = if is_numeric { px(56.0) } else { px(112.0) };

    let active_editor = app
        .selection
        .active_prop_editor
        .as_ref()
        .filter(|e| e.node_id == node_id && e.key == item.key);

    let (is_dirty, editor_widget) = match active_editor {
        Some(entry) => {
            let cur_text = entry.input.read(cx).value().trim().to_string();
            let dirty = cur_text != entry.snapshot_text.trim();
            let mut wrap = div().w(input_w).rounded(px(GlassRadius::MD));
            if is_invalid {
                wrap = wrap.border_1().border_color(p.red);
            }
            (
                dirty,
                wrap.child(Input::new(&entry.input).small())
                    .into_any_element(),
            )
        }
        None => {
            let display_text = format_editor_value(&item.key, effective_val, density, use_dp);
            let pill_id = SharedString::from(format!("prop-val-{key}"));
            let app_act = app_entity.clone();
            let mut pill = div()
                .id(pill_id.clone())
                .role(Role::Button)
                .accessibility_id(pill_id)
                .aria_label(format!("编辑 {}: {}", item.label, display_text))
                .w(input_w)
                .h(px(24.0))
                .px_1p5()
                .rounded(px(GlassRadius::SM))
                .bg(p.input_bg)
                .border_1()
                .border_color(if is_invalid { p.red } else { p.border_hairline })
                .hover(move |s| s.border_color(p.border_accent))
                .cursor_text()
                .flex()
                .items_center()
                .overflow_hidden()
                .text_size(px(GlassType::BODY))
                .text_color(p.text_primary)
                .on_click(move |_, window, cx| {
                    let p_item = item_edit.clone();
                    app_act.update(cx, |this, cx| {
                        this.activate_property_editor(node_id, &p_item, window, cx);
                    });
                });
            if is_numeric {
                pill = pill.justify_center();
            }
            let pill = pill
                .child(div().min_w_0().truncate().child(display_text))
                .into_any_element();
            (false, pill)
        }
    };

    let is_color_prop = matches!(item.value, PropertyValue::Color(_));
    let app_dec = app_entity.clone();
    let app_inc = app_entity.clone();
    let app_apply = app_entity.clone();

    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_1()
                .text_xs()
                .child(label_el)
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .children(color_preview)
                        .children(is_numeric.then(|| {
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
                            })
                        }))
                        .child(editor_widget)
                        .children(is_numeric.then(|| {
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
                            })
                        }))
                        .child(
                            glass_icon_btn(
                                p,
                                SharedString::from(format!("apply-{key}")),
                                if is_dirty { "应用" } else { "↵" },
                                format!("应用 {key}"),
                                if is_dirty {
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
                ),
        )
        .children(is_color_prop.then(|| {
            div()
                .flex()
                .justify_end()
                .child(spacing_grid::render_color_presets(
                    app_entity,
                    p,
                    node_id,
                    key.clone(),
                ))
        }))
        .children(is_invalid.then(|| {
            div()
                .text_xs()
                .text_color(p.red_text)
                .child("格式无效，请检查后按回车提交")
        }))
        .into_any_element()
}

pub(crate) fn format_readonly_property_value(
    key: &str,
    value: &PropertyValue,
    density: f32,
    use_dp_unit: bool,
) -> String {
    if is_pixel_dimension_key(key) {
        return format_editor_value(key, value, density, use_dp_unit);
    }
    let raw = value.display_text();
    if key == "layout_gravity" && (raw.eq_ignore_ascii_case("0xffffffff") || raw.trim() == "-1") {
        return "NONE (-1)".to_string();
    }
    raw
}

pub(crate) fn parse_rgba_u32(hex: &str) -> Option<u32> {
    let s = hex.trim().trim_start_matches('#');
    let ok = s.is_ascii() && s.bytes().all(|b| b.is_ascii_hexdigit());
    match (ok, s.len()) {
        (true, 8) => Some(u32::from_str_radix(s, 16).ok()?.rotate_left(8)),
        (true, 6) => Some((u32::from_str_radix(s, 16).ok()? << 8) | 0xFF),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_gravity_unspecified_maps_to_none_minus_one() {
        assert_eq!(
            format_readonly_property_value(
                "layout_gravity",
                &PropertyValue::String("0xffffffff".into()),
                3.0,
                true,
            ),
            "NONE (-1)"
        );
        assert_eq!(
            format_readonly_property_value(
                "layout_gravity",
                &PropertyValue::String("0xFFFFFFFF".into()),
                3.0,
                true,
            ),
            "NONE (-1)"
        );
        assert_eq!(
            format_readonly_property_value(
                "layout_gravity",
                &PropertyValue::String("-1".into()),
                3.0,
                true,
            ),
            "NONE (-1)"
        );
        assert_eq!(
            format_readonly_property_value(
                "layout_gravity",
                &PropertyValue::String("start|top".into()),
                3.0,
                true,
            ),
            "start|top"
        );
    }

    #[test]
    fn parse_rgba_u32_handles_valid_hex_and_rejects_non_ascii_without_panic() {
        assert_eq!(parse_rgba_u32("#80112233"), Some(0x11223380));
        assert_eq!(parse_rgba_u32("112233"), Some(0x112233FF));
        assert_eq!(parse_rgba_u32("颜色ab"), None);
        assert_eq!(parse_rgba_u32("#颜色ab"), None);
        assert_eq!(parse_rgba_u32("色彩"), None);
        assert_eq!(parse_rgba_u32("#12345"), None);
        assert_eq!(parse_rgba_u32("#GGGGGG"), None);
    }
}
