use crate::state::render_profiler::{PanelId, RenderPhaseProbe, record_panel_render};
use crate::state::{InspectorApp, PanelMask};
use crate::views::glass_chrome::glass_empty_state;
use crate::views::property_row::render_property_row;
use crate::views::theme::{GlassBtnKind, GlassType, glass_subcard};
use crate::views::{action_btn, panel_frame, spacing_grid};
use gpui::{
    Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, Role,
    StatefulInteractiveElement, Styled, Window, div, px, rgba,
};
use gpui_component::scroll::ScrollableElement as _;
use inspector_protocol::{PropertyGroup, PropertyItem};
use inspector_source::is_framework_class;

/// Isolated definite-size `.cached()` property inspector panel using Click-to-Edit (0 idle
/// `InputState` entities on node switch, activating at most 1 editor on click).
pub struct PropertyPanel {
    app: Entity<InspectorApp>,
}

impl PropertyPanel {
    pub fn new(app: Entity<InspectorApp>) -> Self {
        Self { app }
    }
}

impl Render for PropertyPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        record_panel_render(PanelId::Property);

        let app_entity = self.app.clone();
        let app = self.app.read(cx);
        let p = app.palette();
        let Some(node) = app.selected_node() else {
            let empty = panel_frame(p).size_full().child(glass_empty_state(
                p,
                "未选择控件",
                "在左侧手机画面或控件树中选择任意控件，查看并热改其属性。",
            ));
            return RenderPhaseProbe::wrap(PanelId::Property, empty);
        };

        let density = app
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);

        let id_raw = node.res_id_name().map(str::to_string);
        let id_display = id_raw
            .as_deref()
            .map(|id| format!("@id/{id}"))
            .unwrap_or_else(|| "无资源 ID".into());

        let node_bounds = node.bounds();
        let w_px = node_bounds.width();
        let h_px = node_bounds.height();
        let w_dp = (w_px as f32 / density).round() as i32;
        let h_dp = (h_px as f32 / density).round() as i32;
        let bounds_display = format!(
            "{w_dp}×{h_dp} dp ({w_px}×{h_px} px @{density:.1}x · [{}, {}])",
            node_bounds.left, node_bounds.top
        );
        let bounds_copy = bounds_display.clone();

        let source_hint = if let Some(cs) = node.compose_source() {
            Some(format!("Compose: {cs}"))
        } else if let Some(layout) = node.source_layout_res() {
            Some(format!("Layout: {layout}.xml"))
        } else {
            node.fragment_name().map(|frag| format!("Fragment: {frag}"))
        };

        let node_id = node.node_id();
        let class_name_full = node.class_name().to_string();
        let class_name_copy = class_name_full.clone();
        let is_node_dirty =
            app.edits.dirty_nodes.contains(&node_id) && app.session.session.is_some();
        let owner_page = app.selected_owner_page();

        let id_value_el = if let Some(raw_id) = id_raw {
            let copy_id = format!("@id/{raw_id}");
            let app_copy = app_entity.clone();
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
                .on_click(move |_, _, cx| {
                    let v = copy_id.clone();
                    app_copy.update(cx, |this, cx| this.copy_to_clipboard(&v, "控件 ID", cx));
                })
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

        let read_only_snap = app
            .snapshot
            .snapshot
            .as_ref()
            .is_some_and(|s| s.read_only_mode);
        let has_source = app.has_valid_source_root();
        let is_framework_node = is_framework_class(node.class_name());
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
        let node_props = node.properties();
        let on_click_listener_cls = node_props
            .iter()
            .find(|prop| prop.key == "on_click_listener")
            .map(|prop| prop.value.display_text());

        let app_reset = app_entity.clone();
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
            move |_, window, cx| {
                app_reset.update(cx, |this, cx| this.reset_selected_node(window, cx));
            },
        );

        let app_bounds_copy = app_entity.clone();
        let app_cls_copy = app_entity.clone();
        let app_jump_code = app_entity.clone();
        let app_jump_cls = app_entity.clone();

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
                let app_owner = app_entity.clone();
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
                            .on_click(move |_, window, cx| {
                                let fq = jump_fqcn.clone();
                                let k = jump_kind.clone();
                                app_owner.update(cx, |this, cx| {
                                    this.jump_to_fqcn(&fq, &k, window, cx);
                                });
                            })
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
                            .on_click(move |_, _, cx| {
                                let b = bounds_copy.clone();
                                app_bounds_copy
                                    .update(cx, |this, cx| this.copy_to_clipboard(&b, "尺寸坐标", cx));
                            })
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
                            .on_click(move |_, _, cx| {
                                let c = class_name_copy.clone();
                                app_cls_copy
                                    .update(cx, |this, cx| this.copy_to_clipboard(&c, "类名", cx));
                            })
                            .child(class_name_full),
                    )
                    .children(source_hint.map(|hint| {
                        let hint_copy = hint.clone();
                        let app_hint = app_entity.clone();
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
                            .on_click(move |_, _, cx| {
                                let h = hint_copy.clone();
                                app_hint
                                    .update(cx, |this, cx| this.copy_to_clipboard(&h, "源码线索", cx));
                            })
                            .child(hint)
                    }))
                    .children(on_click_listener_cls.map(|cls| {
                        let short_cls = cls.rsplit('.').next().unwrap_or(&cls).to_string();
                        let cls_jump = cls.clone();
                        let app_oc = app_entity.clone();
                        if has_source {
                            div()
                                .id("btn-jump-onclick")
                                .min_w_0()
                                .truncate()
                                .cursor_pointer()
                                .text_color(p.green_text)
                                .hover(move |s| s.text_color(p.text_primary))
                                .on_click(move |_, window, cx| {
                                    let c = cls_jump.clone();
                                    app_oc.update(cx, |this, cx| {
                                        this.jump_to_fqcn(&c, "OnClick", window, cx);
                                    });
                                })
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
                                    move |_, window, cx| {
                                        app_jump_code
                                            .update(cx, |this, cx| this.jump_to_code(window, cx));
                                    },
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
                                    move |_, window, cx| {
                                        app_jump_cls.update(cx, |this, cx| {
                                            this.jump_to_class_definition(window, cx);
                                        });
                                    },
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
                            .child("未关联源码，无法跳转代码（可在顶部页面条右侧「关联源码目录…」中按需关联）")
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
            let items: Vec<&PropertyItem> = node_props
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
                        app_entity.clone(),
                        app,
                        node_id,
                        "Padding",
                        &paddings,
                        density,
                        cx,
                    ));
                }
                if !margins.is_empty() {
                    block = block.child(spacing_grid::render_compact_spacing_grid(
                        app_entity.clone(),
                        app,
                        node_id,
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
                rows.push(render_property_row(
                    app_entity.clone(),
                    app,
                    node_id,
                    item,
                    density,
                    cx,
                ));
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

        let diff_count = app.edits.edit_diffs.len();
        let use_dp_unit = app.selection.use_dp_unit;
        let app_diff = app_entity.clone();
        let app_unit = app_entity;

        let panel = panel_frame(p)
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
                            .text_size(px(GlassType::TITLE))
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
                                action_btn(
                                    p,
                                    "btn-toggle-diff",
                                    format!("Diff ({diff_count})"),
                                    GlassBtnKind::TintAmber,
                                    true,
                                    move |_, _, cx| {
                                        app_diff.update(cx, |this, cx| {
                                            this.edits.show_diff_drawer =
                                                !this.edits.show_diff_drawer;
                                            this.notify_panels(
                                                PanelMask::SHELL | PanelMask::PROPERTY,
                                                cx,
                                            );
                                        });
                                    },
                                )
                            }))
                            .child(
                                div()
                                    .id("btn-toggle-unit")
                                    .role(Role::Button)
                                    .accessibility_id("btn-toggle-unit")
                                    .aria_label(if use_dp_unit {
                                        "当前单位 dp"
                                    } else {
                                        "当前单位 px"
                                    })
                                    .flex()
                                    .items_center()
                                    .gap_0p5()
                                    .p_0p5()
                                    .rounded_full()
                                    .bg(p.segment_track_bg)
                                    .border_1()
                                    .border_color(p.border_hairline)
                                    .hover(move |s| s.border_color(p.border_strong))
                                    .active(|s| s.opacity(0.84))
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| {
                                        app_unit.update(cx, |this, cx| {
                                            this.toggle_dp_unit(window, cx);
                                        });
                                    })
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(if use_dp_unit {
                                                p.segment_active_bg
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_size(px(GlassType::CAPTION))
                                            .font_weight(if use_dp_unit {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if use_dp_unit {
                                                p.text_primary
                                            } else {
                                                p.text_secondary
                                            })
                                            .child("dp"),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(if !use_dp_unit {
                                                p.segment_active_bg
                                            } else {
                                                rgba(0x00000000)
                                            })
                                            .text_size(px(GlassType::CAPTION))
                                            .font_weight(if !use_dp_unit {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if !use_dp_unit {
                                                p.text_primary
                                            } else {
                                                p.text_secondary
                                            })
                                            .child("px"),
                                    ),
                            ),
                    ),
            )
            .child(identity_card)
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .pr_2p5()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(group_blocks)
                    .overflow_y_scrollbar()
                    .id("props-scroll"),
            );

        RenderPhaseProbe::wrap(PanelId::Property, panel)
    }
}
