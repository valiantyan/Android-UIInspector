use super::{AdbWindowView, AppContextSnapshot};
use crate::views::panel_frame;
use crate::views::theme::GlassPalette;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::Input;
use inspector_adb::{AdbCategory, DangerLevel, all_commands};

impl AdbWindowView {
    pub(super) fn render_catalog_pane(
        &self,
        snap: &AppContextSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let query = self.search_text.trim().to_ascii_lowercase();
        let active_pkg = snap.active_package.clone();

        let category_bar = div()
            .id("adb-cat-strip")
            .flex()
            .flex_wrap()
            .gap_1()
            .child(self.category_pill(
                p,
                "adb-cat-all",
                "全部",
                !self.show_favorites_only && self.selected_category.is_none(),
                None,
                false,
                cx,
            ))
            .child(self.category_pill(
                p,
                "adb-cat-fav",
                if snap.favorites.is_empty() {
                    "★ 收藏"
                } else {
                    "★ 收藏*"
                },
                self.show_favorites_only,
                None,
                true,
                cx,
            ))
            .children(AdbCategory::ALL.iter().enumerate().map(|(idx, &cat)| {
                self.category_pill(
                    p,
                    SharedString::from(format!("adb-cat-{idx}")),
                    cat.label(),
                    !self.show_favorites_only && self.selected_category == Some(cat),
                    Some(cat),
                    false,
                    cx,
                )
            }));

        let list_content: AnyElement = if self.show_favorites_only {
            let favs: Vec<_> = snap
                .favorites
                .iter()
                .filter(|f| {
                    query.is_empty()
                        || f.title.to_ascii_lowercase().contains(&query)
                        || f.raw_args.to_ascii_lowercase().contains(&query)
                })
                .cloned()
                .collect();

            if favs.is_empty() {
                div()
                    .p_4()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("暂无收藏命令。在右侧原始命令栏输入后点击「★ 收藏」即可持久化保存。")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .children(favs.into_iter().enumerate().map(|(idx, fav)| {
                        let raw_fill = fav.raw_args.clone();
                        let raw_run = fav.raw_args.clone();
                        let title_run = fav.title.clone();
                        let scoped = fav.device_scoped;
                        let remove_id = fav.id.clone();
                        div()
                            .id(SharedString::from(format!("adb-fav-row-{idx}")))
                            .p_2()
                            .rounded(px(10.0))
                            .bg(p.subcard_bg)
                            .border_1()
                            .border_color(p.border_hairline)
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(format!("★ {}", fav.title)),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("adb-fav-del-{idx}")))
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(6.0))
                                            .text_xs()
                                            .text_color(p.red_text)
                                            .hover(move |s| s.bg(p.red_soft_bg))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let id = remove_id.clone();
                                                this.app.update(cx, |app, cx| {
                                                    app.remove_adb_favorite(&id, cx);
                                                });
                                            }))
                                            .child("删除"),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .font_family("Menlo")
                                    .text_color(p.text_secondary)
                                    .child(fav.raw_args.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("adb-fav-fill-{idx}")))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.pill_bg())
                                            .border_1()
                                            .border_color(p.border_hairline)
                                            .text_xs()
                                            .text_color(p.text_primary)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.fill_raw_input(raw_fill.clone(), window, cx);
                                            }))
                                            .child("回填"),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("adb-fav-run-{idx}")))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(p.accent_soft_bg)
                                            .border_1()
                                            .border_color(p.accent_soft_border)
                                            .text_xs()
                                            .text_color(p.accent_text)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.request_run_raw(
                                                    Some(raw_run.clone()),
                                                    scoped,
                                                    Some(title_run.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child("▶ 执行"),
                                    ),
                            )
                    }))
                    .into_any_element()
            }
        } else {
            let items: Vec<_> = all_commands()
                .iter()
                .filter(|c| {
                    let cat_ok = self.selected_category.is_none_or(|cat| c.category == cat);
                    if !cat_ok {
                        return false;
                    }
                    if query.is_empty() {
                        return true;
                    }
                    c.id.to_ascii_lowercase().contains(&query)
                        || c.title.to_ascii_lowercase().contains(&query)
                        || c.summary.to_ascii_lowercase().contains(&query)
                        || c.base_args
                            .iter()
                            .any(|a| a.to_ascii_lowercase().contains(&query))
                })
                .collect();

            if items.is_empty() {
                div()
                    .p_4()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child("未找到匹配的目录命令，可直接在右侧「原始 ADB 命令栏」输入执行。")
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(items.into_iter().map(|spec| {
                        let active = spec.id == self.selected_cmd_id;
                        let dot_color = match spec.danger {
                            DangerLevel::Destructive => p.red,
                            DangerLevel::Caution => p.amber,
                            DangerLevel::Safe => p.green,
                        };
                        let cmd_id = spec.id;
                        let pkg_for_click = active_pkg.clone();
                        div()
                            .id(SharedString::from(format!("adb-cmd-{}", spec.id)))
                            .role(Role::Button)
                            .accessibility_id(SharedString::from(format!("adb-cmd-{}", spec.id)))
                            .aria_label(spec.title)
                            .px_2p5()
                            .py_2()
                            .rounded(px(10.0))
                            .bg(if active {
                                p.row_selected_bg
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .border_1()
                            .border_color(if active {
                                p.row_selected_border
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .hover(move |s| s.bg(p.row_hover_bg))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_command(cmd_id, pkg_for_click.as_deref(), window, cx);
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .w(px(7.0))
                                                    .h(px(7.0))
                                                    .rounded_full()
                                                    .bg(dot_color)
                                                    .flex_shrink_0(),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(p.text_primary)
                                                    .child(spec.title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_xs()
                                            .text_color(p.text_tertiary)
                                            .child(spec.scope.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(spec.summary),
                            )
                    }))
                    .into_any_element()
            }
        };

        panel_frame(p)
            .w(px(300.0))
            .flex_shrink_0()
            .h_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2p5()
            .child(Input::new(&self.search_input).small().cleanable(true))
            .child(category_bar)
            .child(
                div()
                    .id("adb-catalog-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(list_content),
            )
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("内置 {} 条官方+Shell 命令", all_commands().len()))
                    .child(format!("收藏 {}", snap.favorites.len())),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn category_pill(
        &self,
        p: GlassPalette,
        id: impl Into<SharedString>,
        label: &'static str,
        active: bool,
        cat: Option<AdbCategory>,
        favorites_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = id.into();
        div()
            .id(id.clone())
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(label)
            .px_2()
            .py_0p5()
            .rounded_full()
            .bg(if active {
                p.accent_soft_bg
            } else {
                p.subcard_bg
            })
            .border_1()
            .border_color(if active {
                p.accent_soft_border
            } else {
                p.border_hairline
            })
            .text_xs()
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if active {
                p.accent_text
            } else {
                p.text_secondary
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.show_favorites_only = favorites_only;
                this.selected_category = cat;
                cx.notify();
            }))
            .child(label)
            .into_any_element()
    }
}
