use crate::state::InspectorApp;
use crate::state::properties::is_pixel_dimension_key;
use crate::views::theme::{GlassBtnKind, glass_segment_track, glass_subcard};
use crate::views::{action_btn, panel_frame, spacing_grid};
use gpui::{
    Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, rgba,
};
use gpui_component::input::Input;
use inspector_protocol::{PropertyGroup, PropertyItem, PropertyValue};
use inspector_source::is_framework_class;

pub fn render(
    app: &InspectorApp,
    _window: &mut Window,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement {
    let p = app.palette();
    let Some(node) = app.selected_node() else {
        return panel_frame(p).size_full().child(
            div()
                .p_3()
                .text_xs()
                .text_color(p.text_tertiary)
                .child("在左侧手机画面或控件树中选择任意控件，查看并热改其属性。"),
        );
    };

    let density = app
        .snapshot
        .as_ref()
        .map(|s| s.density)
        .filter(|&d| d > 0.0)
        .unwrap_or(3.0);

    let id_raw = node.res_id_name.clone();
    let id_display = id_raw
        .as_deref()
        .map(|id| format!("@id/{id}"))
        .unwrap_or_else(|| "无资源 ID".into());

    let w_px = node.bounds.width();
    let h_px = node.bounds.height();
    let w_dp = (w_px as f32 / density).round() as i32;
    let h_dp = (h_px as f32 / density).round() as i32;
    let bounds_display = format!(
        "{w_dp}×{h_dp} dp ({w_px}×{h_px} px @{density:.1}x · [{}, {}])",
        node.bounds.left, node.bounds.top
    );
    let bounds_copy = bounds_display.clone();

    let source_hint = if let Some(cs) = &node.compose_source {
        Some(format!("Compose: {cs}"))
    } else if let Some(layout) = &node.source_layout_res {
        Some(format!("Layout: {layout}.xml"))
    } else {
        node.fragment_name
            .as_ref()
            .map(|frag| format!("Fragment: {frag}"))
    };

    let class_name_full = node.class_name.clone();
    let class_name_copy = class_name_full.clone();
    let is_node_dirty = app.dirty_nodes.contains(&node.node_id) && app.session.is_some();
    let owner_page = app.selected_owner_page();

    let id_value_el = if let Some(raw_id) = id_raw {
        let copy_id = format!("@id/{raw_id}");
        div()
            .id("copy-node-id")
            .role(Role::Button)
            .accessibility_id("copy-node-id")
            .aria_label(id_display.clone())
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(p.text_primary)
            .hover(move |s| s.text_color(p.accent_text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_to_clipboard(&copy_id, "控件 ID", cx);
            }))
            .child(id_display)
            .into_any_element()
    } else {
        div()
            .min_w_0()
            .truncate()
            .text_color(p.text_tertiary)
            .child(id_display)
            .into_any_element()
    };

    let read_only_snap = app.snapshot.as_ref().is_some_and(|s| s.read_only_mode);
    let has_source = app.has_valid_source_root();
    let is_framework_node = is_framework_class(&node.class_name);
    let jump_class_label = if is_framework_node {
        if has_source {
            "跳转所属页 ↗"
        } else {
            "跳转所属页"
        }
    } else if has_source {
        "跳转类 ↗"
    } else {
        "跳转类"
    };
    let on_click_listener_cls = node
        .properties
        .iter()
        .find(|prop| prop.key == "on_click_listener")
        .map(|prop| prop.value.display_text());

    let reset_node_btn = action_btn(
        p,
        "btn-reset-node",
        "还原节点",
        if is_node_dirty {
            GlassBtnKind::TintAmber
        } else {
            GlassBtnKind::Secondary
        },
        is_node_dirty,
        cx.listener(|this, _, window, cx| {
            this.reset_selected_node(window, cx);
        }),
    );

    let identity_card = glass_subcard(p)
        .p_2p5()
        .gap_1()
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
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child(format!("所属 {page_kind}")),
                )
                .child(if has_source {
                    div()
                        .id("btn-jump-owner-page")
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(p.accent_text)
                        .hover(move |s| s.text_color(p.text_primary))
                        .font_weight(FontWeight::SEMIBOLD)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.jump_to_fqcn(&jump_fqcn, &jump_kind, window, cx);
                        }))
                        .child(format!("{short_page} ↗"))
                } else {
                    div()
                        .id("btn-jump-owner-page")
                        .min_w_0()
                        .truncate()
                        .text_color(p.text_tertiary)
                        .child(short_page)
                })
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child("控件 ID"),
                )
                .child(id_value_el),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(p.text_secondary)
                        .child("尺寸 / 坐标"),
                )
                .child(
                    div()
                        .id("copy-node-bounds")
                        .role(Role::Button)
                        .accessibility_id("copy-node-bounds")
                        .aria_label(bounds_display.clone())
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(p.text_primary)
                        .hover(move |s| s.text_color(p.accent_text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_clipboard(&bounds_copy, "尺寸坐标", cx);
                        }))
                        .child(bounds_display),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pt_1p5()
                .border_t_1()
                .border_color(p.divider)
                .child(
                    div()
                        .id("copy-node-class")
                        .role(Role::Button)
                        .accessibility_id("copy-node-class")
                        .aria_label(class_name_full.clone())
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(p.accent_text)
                        .hover(move |s| s.text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_clipboard(&class_name_copy, "类名", cx);
                        }))
                        .child(class_name_full),
                )
                .children(source_hint.map(|hint| {
                    let hint_copy = hint.clone();
                    div()
                        .id("copy-source-hint")
                        .role(Role::Button)
                        .accessibility_id("copy-source-hint")
                        .aria_label(hint.clone())
                        .min_w_0()
                        .truncate()
                        .cursor_pointer()
                        .text_color(p.text_secondary)
                        .hover(move |s| s.text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_clipboard(&hint_copy, "源码线索", cx);
                        }))
                        .child(hint)
                }))
                .children(on_click_listener_cls.map(|cls| {
                    let short_cls = cls.rsplit('.').next().unwrap_or(&cls).to_string();
                    let cls_jump = cls.clone();
                    if has_source {
                        div()
                            .id("btn-jump-onclick")
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .text_color(p.green_text)
                            .hover(move |s| s.text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.jump_to_fqcn(&cls_jump, "OnClick", window, cx);
                            }))
                            .child(format!("OnClick: {short_cls} ↗"))
                    } else {
                        div()
                            .id("btn-jump-onclick")
                            .min_w_0()
                            .truncate()
                            .text_color(p.text_tertiary)
                            .child(format!("OnClick: {short_cls}"))
                    }
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .pt_1()
                        .child(
                            action_btn(
                                p,
                                "btn-jump-code",
                                if has_source {
                                    "跳转源码 ↗"
                                } else {
                                    "跳转源码"
                                },
                                GlassBtnKind::Primary,
                                has_source,
                                cx.listener(|this, _, window, cx| {
                                    this.jump_to_code(window, cx);
                                }),
                            )
                            .aria_label(if has_source {
                                "跳转源码"
                            } else {
                                "未关联源码，无法跳转"
                            }),
                        )
                        .child(
                            action_btn(
                                p,
                                "btn-jump-class",
                                jump_class_label,
                                GlassBtnKind::TintBlue,
                                has_source,
                                cx.listener(|this, _, window, cx| {
                                    this.jump_to_class_definition(window, cx);
                                }),
                            )
                            .aria_label(if has_source {
                                jump_class_label
                            } else {
                                "未关联源码，无法跳转"
                            }),
                        )
                        .child(reset_node_btn),
                )
                .children((!has_source).then(|| {
                    div()
                        .id("hint-no-source-jump")
                        .text_xs()
                        .text_color(p.text_tertiary)
                        .child("未关联源码，无法跳转代码（可在顶栏「源码 ▾」中按需关联）")
                })),
        );

    let groups = [
        (PropertyGroup::Identity, "说明 / 标识"),
        (PropertyGroup::Layout, "布局尺寸 (Layout)"),
        (PropertyGroup::Spacing, "间距 (Padding / Margin)"),
        (PropertyGroup::Appearance, "外观与颜色 (Appearance)"),
        (PropertyGroup::Typography, "文字与字号 (Typography)"),
        (PropertyGroup::Transform, "缩放与旋转 (Transform)"),
        (PropertyGroup::Custom, "自定义控件属性 (CustomView)"),
        (PropertyGroup::Compose, "Compose 属性"),
    ];

    let mut group_blocks = Vec::new();
    for (grp, title) in groups {
        let items: Vec<&PropertyItem> = node
            .properties
            .iter()
            .filter(|prop| {
                prop.group == grp
                    && !(grp == PropertyGroup::Identity
                        && matches!(
                            prop.key.as_str(),
                            "res_id" | "class_name" | "on_click_listener"
                        ))
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        if grp == PropertyGroup::Spacing {
            let paddings: Vec<&PropertyItem> = items
                .iter()
                .copied()
                .filter(|prop| prop.key.starts_with("padding_") && prop.editable)
                .collect();
            let margins: Vec<&PropertyItem> = items
                .iter()
                .copied()
                .filter(|prop| prop.key.starts_with("margin_") && prop.editable)
                .collect();
            let mut block = glass_subcard(p).gap_2().child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_secondary)
                    .child(title),
            );
            if !paddings.is_empty() {
                block = block.child(spacing_grid::render_compact_spacing_grid(
                    app,
                    node.node_id,
                    "Padding",
                    &paddings,
                    density,
                    cx,
                ));
            }
            if !margins.is_empty() {
                block = block.child(spacing_grid::render_compact_spacing_grid(
                    app,
                    node.node_id,
                    "Margin",
                    &margins,
                    density,
                    cx,
                ));
            }
            group_blocks.push(block);
            continue;
        }
        let mut rows = Vec::with_capacity(items.len());
        for item in items {
            rows.push(render_property_row(app, node.node_id, item, density, cx));
        }
        group_blocks.push(
            glass_subcard(p)
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child(title),
                )
                .children(rows),
        );
    }

    let diff_count = app.edit_diffs.len();
    panel_frame(p)
        .size_full()
        .child(
            div()
                .pb_1p5()
                .border_b_1()
                .border_color(p.divider)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(if read_only_snap {
                            "属性检视（只读模式）"
                        } else {
                            "属性与热重载"
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .children((diff_count > 0).then(|| {
                            div()
                                .id("btn-toggle-diff")
                                .role(Role::Button)
                                .accessibility_id("btn-toggle-diff")
                                .aria_label(format!("Diff ({diff_count})"))
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.amber_soft_bg)
                                .border_1()
                                .border_color(p.amber_soft_border)
                                .text_color(p.amber_text)
                                .font_weight(FontWeight::SEMIBOLD)
                                .hover(move |s| s.bg(p.amber_soft_border))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_diff_drawer = !this.show_diff_drawer;
                                    cx.notify();
                                }))
                                .child(format!("Diff ({diff_count})"))
                        }))
                        .child(
                            div()
                                .id("btn-toggle-unit")
                                .role(Role::Button)
                                .accessibility_id("btn-toggle-unit")
                                .aria_label(if app.use_dp_unit {
                                    "当前单位 dp"
                                } else {
                                    "当前单位 px"
                                })
                                .px_2p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(p.segment_track_bg)
                                .border_1()
                                .border_color(p.border_hairline)
                                .hover(move |s| s.border_color(p.border_accent))
                                .cursor_pointer()
                                .text_color(p.accent_text)
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_dp_unit(window, cx);
                                }))
                                .child(if app.use_dp_unit {
                                    "dp | px"
                                } else {
                                    "px | dp"
                                }),
                        ),
                ),
        )
        .child(identity_card)
        .child(
            div()
                .id("props-scroll")
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1p5()
                .children(group_blocks),
        )
}

fn render_property_row(
    app: &InspectorApp,
    node_id: u64,
    item: &PropertyItem,
    density: f32,
    cx: &mut Context<InspectorApp>,
) -> impl IntoElement + use<> {
    let p = app.palette();
    let is_transparent_color = matches!(&item.value, PropertyValue::Color(hex) if parse_rgba_u32(hex).is_some_and(|c| c & 0xFF == 0));
    let color_preview = if let PropertyValue::Color(hex) = &item.value {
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

    let is_prop_dirty = app.edit_diffs.contains_key(&(node_id, item.key.clone()));

    let dp_hint = if is_pixel_dimension_key(&item.key) {
        if let PropertyValue::Int(px_val) = item.value {
            if app.use_dp_unit {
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

    let label_el = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap_1p5()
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
                .child(if app.use_dp_unit && is_pixel_dimension_key(&item.key) {
                    format!("{} (dp)", item.label.trim_end_matches(" (px)"))
                } else {
                    item.label.clone()
                }),
        )
        .children(dp_hint.map(|dp| div().flex_shrink_0().text_color(p.text_tertiary).child(dp)));

    if !item.editable {
        let display_val = if is_pixel_dimension_key(&item.key) {
            crate::state::properties::format_editor_value(
                &item.key,
                &item.value,
                density,
                app.use_dp_unit,
            )
        } else {
            item.value.display_text()
        };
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
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .children(color_preview)
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(p.text_secondary)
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
            );
    }

    // Segmented control for LayoutParams mode (MATCH_PARENT | WRAP_CONTENT | FIXED)
    if matches!(item.key.as_str(), "width_mode" | "height_mode") {
        let cur = item.value.display_text();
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
                    div()
                        .id(SharedString::from(format!("lp-opt-{key_owned}-{val}")))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(if active {
                            p.accent_soft_bg
                        } else {
                            rgba(0x00000000)
                        })
                        .border_1()
                        .border_color(if active {
                            p.accent_soft_border
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(move |s| s.text_color(p.text_primary))
                        .cursor_pointer()
                        .text_color(if active {
                            p.accent_text
                        } else {
                            p.text_secondary
                        })
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_property_edit(
                                node_id,
                                k.clone(),
                                PropertyValue::String(val_owned.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child(text)
                })),
            );
    }

    // Ergonomic segmented control for View visibility
    if item.key == "visibility" {
        let cur = item.value.display_text();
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
                    div()
                        .id(SharedString::from(format!("vis-opt-{val}")))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .bg(if active {
                            p.green_soft_bg
                        } else {
                            rgba(0x00000000)
                        })
                        .border_1()
                        .border_color(if active {
                            p.green_soft_border
                        } else {
                            rgba(0x00000000)
                        })
                        .hover(move |s| s.text_color(p.text_primary))
                        .cursor_pointer()
                        .text_color(if active {
                            p.green_text
                        } else {
                            p.text_secondary
                        })
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_property_edit(
                                node_id,
                                "visibility".into(),
                                PropertyValue::String(val_owned.clone()),
                                window,
                                cx,
                            );
                        }))
                        .child(text)
                })),
            );
    }

    // One-click pill toggle for Bool properties
    if let PropertyValue::Bool(cur_bool) = item.value {
        let key_owned = item.key.clone();
        let toggle_id = SharedString::from(format!("bool-toggle-{}", item.key));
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_property_edit(
                            node_id,
                            key_owned.clone(),
                            PropertyValue::Bool(!cur_bool),
                            window,
                            cx,
                        );
                    }))
                    .child(if cur_bool { "true" } else { "false" }),
            );
    }

    let key = item.key.clone();
    let is_numeric = matches!(item.value, PropertyValue::Int(_) | PropertyValue::Float(_));
    let step = match item.key.as_str() {
        "alpha" | "scale_x" | "scale_y" => 0.1,
        "rotation" | "rotation_x" | "rotation_y" => 5.0,
        "text_size_sp" => 1.0,
        k if is_pixel_dimension_key(k) && app.use_dp_unit => 1.0,
        _ => 4.0,
    };

    let item_dec = item.clone();
    let item_inc = item.clone();
    let key_apply = key.clone();
    let is_invalid = app.invalid_prop_keys.contains(&key);

    let (is_dirty, editor_widget) = match app.prop_editors.get(&item.key) {
        Some(entry) => {
            let cur_text = entry.input.read(cx).value().trim().to_string();
            let dirty = cur_text != entry.snapshot_text.trim();
            let input_w = if is_numeric { px(110.0) } else { px(142.0) };
            let mut wrap = div().w(input_w).rounded(px(9.0));
            if is_invalid {
                wrap = wrap.border_1().border_color(p.red);
            }
            (dirty, Some(wrap.child(Input::new(&entry.input))))
        }
        None => (false, None),
    };

    let is_color_prop = matches!(item.value, PropertyValue::Color(_));
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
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
                            let dec_id = SharedString::from(format!("dec-{key}"));
                            div()
                                .id(dec_id.clone())
                                .role(Role::Button)
                                .accessibility_id(dec_id)
                                .aria_label(format!("减少 {key}"))
                                .w(px(22.0))
                                .py_0p5()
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
                                .text_color(p.text_primary)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_dec, -step, window, cx);
                                }))
                                .child("−")
                        }))
                        .children(editor_widget)
                        .children(is_numeric.then(|| {
                            let inc_id = SharedString::from(format!("inc-{key}"));
                            div()
                                .id(inc_id.clone())
                                .role(Role::Button)
                                .accessibility_id(inc_id)
                                .aria_label(format!("增加 {key}"))
                                .w(px(22.0))
                                .py_0p5()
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
                                .text_color(p.text_primary)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.nudge_numeric_property(&item_inc, step, window, cx);
                                }))
                                .child("+")
                        }))
                        .child({
                            let apply_id = SharedString::from(format!("apply-{key}"));
                            div()
                                .id(apply_id.clone())
                                .role(Role::Button)
                                .accessibility_id(apply_id)
                                .aria_label(format!("应用 {key}"))
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(if is_dirty {
                                    gpui::Background::from(p.green_soft_bg)
                                } else {
                                    p.pill_bg()
                                })
                                .border_1()
                                .border_color(if is_dirty {
                                    p.green_soft_border
                                } else {
                                    p.border_hairline
                                })
                                .hover(move |s| {
                                    s.bg(if is_dirty {
                                        gpui::Background::from(p.green_soft_border)
                                    } else {
                                        p.pill_hover_bg()
                                    })
                                    .border_color(p.border_accent)
                                })
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(if is_dirty {
                                    p.green_text
                                } else {
                                    p.text_tertiary
                                })
                                .font_weight(if is_dirty {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::NORMAL
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.commit_property_editor(&key_apply, window, cx);
                                }))
                                .child(if is_dirty { "应用" } else { "↵" })
                        }),
                ),
        )
        .children(is_color_prop.then(|| {
            div()
                .flex()
                .justify_end()
                .child(spacing_grid::render_color_presets(
                    app,
                    node_id,
                    key.clone(),
                    cx,
                ))
        }))
        .children(is_invalid.then(|| {
            div()
                .text_xs()
                .text_color(p.red_text)
                .child("格式无效，请检查后按回车提交")
        }))
}

fn parse_rgba_u32(hex: &str) -> Option<u32> {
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
    fn parse_rgba_u32_handles_valid_hex_and_rejects_non_ascii_without_panic() {
        assert_eq!(parse_rgba_u32("#80112233"), Some(0x11223380));
        assert_eq!(parse_rgba_u32("112233"), Some(0x112233FF));
        // 8-byte UTF-8 non-ASCII string previously panicked when slicing `&s[0..2]`
        assert_eq!(parse_rgba_u32("颜色ab"), None);
        assert_eq!(parse_rgba_u32("#颜色ab"), None);
        assert_eq!(parse_rgba_u32("色彩"), None);
        assert_eq!(parse_rgba_u32("#12345"), None);
        assert_eq!(parse_rgba_u32("#GGGGGG"), None);
    }
}
