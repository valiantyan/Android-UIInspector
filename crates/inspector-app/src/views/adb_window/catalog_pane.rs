use super::{AdbWindowView, AppContextSnapshot, CatalogTab};
use crate::views::glass_chrome::glass_empty_state;
use crate::views::panel_frame;
use crate::views::theme::{GlassPalette, GlassType, MONO_FONT};
use crate::views::ui::{Input, ScrollableElement as _};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba, Role,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use inspector_adb::{
    AdbCategory, AdbCommandSpec, DangerLevel, all_commands, featured_commands, find_command,
};
use inspector_source::AdbFavoriteCommand;
use std::collections::HashSet;

fn category_accent(p: GlassPalette, cat: AdbCategory) -> Rgba {
    match cat {
        AdbCategory::GeneralServer => p.accent,
        AdbCategory::Networking => p.teal_text,
        AdbCategory::PortForwarding => p.purple_text,
        AdbCategory::AppPackage => p.green,
        AdbCategory::FileTransfer => p.amber,
        AdbCategory::Diagnostics => p.accent_text,
        AdbCategory::DisplayInput => p.teal_text,
        AdbCategory::DeviceControl => p.red,
    }
}

pub(super) fn spec_matches_query(spec: &AdbCommandSpec, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    let id_l = spec.id.to_ascii_lowercase();
    let title_l = spec.title.to_ascii_lowercase();
    let summary_l = spec.summary.to_ascii_lowercase();
    tokens.iter().all(|tok| {
        id_l.contains(tok)
            || title_l.contains(tok)
            || summary_l.contains(tok)
            || spec
                .base_args
                .iter()
                .any(|a| a.to_ascii_lowercase().contains(tok))
    })
}

fn custom_favorite_matches_query(fav: &AdbFavoriteCommand, query: &str) -> bool {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() {
        return true;
    }
    let title_l = fav.title.to_ascii_lowercase();
    let raw_l = fav.raw_args.to_ascii_lowercase();
    tokens
        .iter()
        .all(|tok| title_l.contains(tok) || raw_l.contains(tok))
}

impl AdbWindowView {
    pub(super) fn render_catalog_pane(
        &self,
        snap: &AppContextSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let query = self.search_text.trim().to_ascii_lowercase();
        let active_pkg = snap.active_package.clone();
        let starred_ids: HashSet<&str> = snap.favorite_cmd_ids.iter().map(String::as_str).collect();
        let builtin_favs: Vec<&'static AdbCommandSpec> = snap
            .favorite_cmd_ids
            .iter()
            .filter_map(|id| find_command(id))
            .collect();
        let total_favorites = builtin_favs.len() + snap.favorites.len();

        let fav_tab_label: SharedString = if total_favorites > 0 {
            format!("收藏 {total_favorites}").into()
        } else {
            "收藏".into()
        };

        let bookmark_rail = div()
            .w(px(70.0))
            .flex_shrink_0()
            .h_full()
            .bg(p.subcard_bg)
            .border_r_1()
            .border_color(p.divider)
            .py_2()
            .pl_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(self.bookmark_tab(
                p,
                "adb-cat-featured",
                "常用".into(),
                "高频常用命令",
                p.accent,
                false,
                query.is_empty() && self.catalog_tab == CatalogTab::Featured,
                CatalogTab::Featured,
                cx,
            ))
            .child(self.bookmark_tab(
                p,
                "adb-cat-fav",
                fav_tab_label,
                "我的收藏",
                p.amber,
                true,
                query.is_empty() && self.catalog_tab == CatalogTab::Favorites,
                CatalogTab::Favorites,
                cx,
            ))
            .child(div().my_1p5().mx_2().h(px(1.0)).bg(p.divider))
            .children(AdbCategory::ALL.iter().enumerate().map(|(idx, &cat)| {
                self.bookmark_tab(
                    p,
                    SharedString::from(format!("adb-cat-{idx}")),
                    cat.short_label().into(),
                    cat.label(),
                    category_accent(p, cat),
                    false,
                    query.is_empty() && self.catalog_tab == CatalogTab::Category(cat),
                    CatalogTab::Category(cat),
                    cx,
                )
            }))
            .overflow_y_scrollbar()
            .id("adb-cat-strip");

        let (page_dot, page_title, page_count_text, list_content) = if !query.is_empty() {
            let (count, content) = self.render_search_results(
                p,
                &query,
                &starred_ids,
                &snap.favorites,
                &active_pkg,
                cx,
            );
            (p.accent, "跨章节搜索结果", format!("{count} 条"), content)
        } else {
            match self.catalog_tab {
                CatalogTab::Featured => {
                    let items = featured_commands();
                    let count = items.len();
                    let content = self.render_command_list(p, items, &starred_ids, &active_pkg, cx);
                    (p.accent, "高频常用", format!("{count} 条"), content)
                }
                CatalogTab::Favorites => {
                    let content = self.render_favorites_page(
                        p,
                        &builtin_favs,
                        &starred_ids,
                        &snap.favorites,
                        &active_pkg,
                        cx,
                    );
                    (
                        p.amber,
                        "我的收藏",
                        format!("{total_favorites} 条"),
                        content,
                    )
                }
                CatalogTab::Category(cat) => {
                    let items: Vec<&'static AdbCommandSpec> = all_commands()
                        .iter()
                        .filter(|c| c.category == cat)
                        .collect();
                    let count = items.len();
                    let content = self.render_command_list(p, items, &starred_ids, &active_pkg, cx);
                    (
                        category_accent(p, cat),
                        cat.label(),
                        format!("{count} 条"),
                        content,
                    )
                }
            }
        };

        let page_header_aria = format!("{page_title} · {page_count_text}");
        let chapter_page = div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("adb-catalog-page-header")
                    .role(Role::Heading)
                    .accessibility_id("adb-catalog-page-header")
                    .aria_label(page_header_aria)
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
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
                                    .bg(page_dot)
                                    .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(page_title),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(p.text_tertiary)
                            .child(page_count_text),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_2()
                    .pr_3()
                    .child(list_content)
                    .overflow_y_scrollbar()
                    .id("adb-catalog-scroll"),
            );

        panel_frame(p)
            .size_full()
            .p_0()
            .gap_0()
            .overflow_hidden()
            .child(
                div()
                    .id("adb-catalog-search-wrap")
                    .p_2p5()
                    .border_b_1()
                    .border_color(p.divider)
                    .child(Input::new(&self.search_input).small().cleanable(true)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .child(bookmark_rail)
                    .child(chapter_page),
            )
            .child(
                div()
                    .px_3()
                    .py_2()
                    .bg(p.subcard_bg)
                    .border_t_1()
                    .border_color(p.divider)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!(
                        "内置 {} 条 · {} 章节",
                        all_commands().len(),
                        AdbCategory::ALL.len()
                    ))
                    .child(format!("收藏 {total_favorites}")),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn bookmark_tab(
        &self,
        p: GlassPalette,
        id: impl Into<SharedString>,
        label: SharedString,
        aria: &'static str,
        accent: Rgba,
        star_icon: bool,
        active: bool,
        tab: CatalogTab,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = id.into();
        let active_bg = if p.is_dark {
            p.segment_active_bg
        } else {
            p.pill_top
        };
        let marker: AnyElement = if star_icon {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(accent)
                .child("★")
                .into_any_element()
        } else {
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(accent)
                .flex_shrink_0()
                .into_any_element()
        };
        div()
            .id(id.clone())
            .role(Role::Button)
            .accessibility_id(id)
            .aria_label(aria)
            .aria_selected(active)
            .relative()
            .w_full()
            .pl_2p5()
            .pr_2()
            .py_1p5()
            .rounded_l(px(8.0))
            .bg(if active {
                active_bg
            } else {
                gpui::rgba(0x00000000)
            })
            .hover(move |s| {
                if active {
                    s
                } else {
                    s.bg(p.row_hover_bg).text_color(p.text_primary)
                }
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_1p5()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.switch_catalog_tab(tab, window, cx);
            }))
            .children(active.then(|| {
                div()
                    .absolute()
                    .left(px(1.0))
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(3.0))
                    .rounded_full()
                    .bg(accent)
            }))
            .child(marker)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        p.text_primary
                    } else {
                        p.text_secondary
                    })
                    .child(label),
            )
            .into_any_element()
    }

    fn render_command_list(
        &self,
        p: GlassPalette,
        items: Vec<&'static AdbCommandSpec>,
        starred_ids: &HashSet<&str>,
        active_pkg: &Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .children(items.into_iter().map(|spec| {
                self.render_command_card(p, spec, starred_ids.contains(spec.id), active_pkg, cx)
            }))
            .into_any_element()
    }

    fn render_command_card(
        &self,
        p: GlassPalette,
        spec: &'static AdbCommandSpec,
        starred: bool,
        active_pkg: &Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let active = spec.id == self.selected_cmd_id;
        let cmd_id = spec.id;
        let pkg_for_click = active_pkg.clone();
        let (cmd_tok, zh_label) = spec.split_title();

        let risk_badge: Option<AnyElement> = match spec.danger {
            DangerLevel::Destructive => Some(
                div()
                    .flex_shrink_0()
                    .px_1()
                    .rounded(px(4.0))
                    .bg(p.red_soft_bg)
                    .border_1()
                    .border_color(p.red_soft_border)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.red_text)
                    .child("高危")
                    .into_any_element(),
            ),
            DangerLevel::Caution => Some(
                div()
                    .flex_shrink_0()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(p.amber)
                    .into_any_element(),
            ),
            DangerLevel::Safe => None,
        };

        let star_id = SharedString::from(format!("adb-cmd-star-{}", spec.id));
        let star_aria = if starred {
            format!("取消收藏 {}", spec.title)
        } else {
            format!("收藏 {}", spec.title)
        };
        let star_btn = div()
            .id(star_id.clone())
            .role(Role::Button)
            .accessibility_id(star_id)
            .aria_label(star_aria)
            .flex_shrink_0()
            .px_1()
            .rounded(px(6.0))
            .text_xs()
            .text_color(if starred { p.amber } else { p.text_tertiary })
            .hover(move |s| s.bg(p.row_hover_bg).text_color(p.amber))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_catalog_favorite(cmd_id, cx);
            }))
            .child(if starred { "★" } else { "☆" });

        div()
            .id(SharedString::from(format!("adb-cmd-{}", spec.id)))
            .role(Role::Button)
            .accessibility_id(SharedString::from(format!("adb-cmd-{}", spec.id)))
            .aria_label(spec.title)
            .px_2p5()
            .py_1p5()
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
            .hover(move |s| if active { s } else { s.bg(p.row_hover_bg) })
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap_0p5()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_command(cmd_id, pkg_for_click.as_deref(), window, cx);
            }))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(GlassType::BODY))
                                    .font_family(MONO_FONT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(cmd_tok),
                            )
                            .children((!zh_label.is_empty()).then(|| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.text_secondary)
                                    .child(zh_label)
                            }))
                            .children(risk_badge),
                    )
                    .child(star_btn),
            )
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(spec.summary),
            )
            .into_any_element()
    }

    fn render_favorites_page(
        &self,
        p: GlassPalette,
        builtin_favs: &[&'static AdbCommandSpec],
        starred_ids: &HashSet<&str>,
        custom_favs: &[AdbFavoriteCommand],
        active_pkg: &Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if builtin_favs.is_empty() && custom_favs.is_empty() {
            return glass_empty_state(
                p,
                "暂无收藏",
                "点击任意内置命令右侧「☆」，或在右侧原始命令栏点击「★ 收藏」持久化保存。",
            )
            .into_any_element();
        }

        let mut container = div().flex().flex_col().gap_2();

        if !builtin_favs.is_empty() {
            container = container
                .child(self.section_heading(p, p.amber, "内置目录收藏", builtin_favs.len()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .children(builtin_favs.iter().map(|spec| {
                            self.render_command_card(
                                p,
                                spec,
                                starred_ids.contains(spec.id),
                                active_pkg,
                                cx,
                            )
                        })),
                );
        }

        if !custom_favs.is_empty() {
            container = container
                .child(self.section_heading(p, p.accent, "自定义原始命令", custom_favs.len()))
                .child(
                    div().flex().flex_col().gap_1p5().children(
                        custom_favs
                            .iter()
                            .enumerate()
                            .map(|(idx, fav)| self.render_custom_favorite_card(p, idx, fav, cx)),
                    ),
                );
        }

        container.into_any_element()
    }

    fn render_search_results(
        &self,
        p: GlassPalette,
        query: &str,
        starred_ids: &HashSet<&str>,
        custom_favs: &[AdbFavoriteCommand],
        active_pkg: &Option<String>,
        cx: &mut Context<Self>,
    ) -> (usize, AnyElement) {
        let mut total = 0usize;
        let mut sections: Vec<AnyElement> = Vec::new();

        for &cat in AdbCategory::ALL {
            let group: Vec<&'static AdbCommandSpec> = all_commands()
                .iter()
                .filter(|c| c.category == cat && spec_matches_query(c, query))
                .collect();
            if group.is_empty() {
                continue;
            }
            total += group.len();
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(self.section_heading(
                        p,
                        category_accent(p, cat),
                        cat.label(),
                        group.len(),
                    ))
                    .children(group.into_iter().map(|spec| {
                        self.render_command_card(
                            p,
                            spec,
                            starred_ids.contains(spec.id),
                            active_pkg,
                            cx,
                        )
                    }))
                    .into_any_element(),
            );
        }

        let matched_custom: Vec<&AdbFavoriteCommand> = custom_favs
            .iter()
            .filter(|f| custom_favorite_matches_query(f, query))
            .collect();
        if !matched_custom.is_empty() {
            total += matched_custom.len();
            sections.push(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(self.section_heading(p, p.amber, "★ 自定义收藏", matched_custom.len()))
                    .children(
                        matched_custom
                            .into_iter()
                            .enumerate()
                            .map(|(idx, fav)| self.render_custom_favorite_card(p, idx, fav, cx)),
                    )
                    .into_any_element(),
            );
        }

        if total == 0 {
            let empty = glass_empty_state(
                p,
                "未找到匹配的目录命令",
                "可直接在右侧「原始 ADB 命令栏」输入并执行任意 adb 命令。",
            )
            .into_any_element();
            return (0, empty);
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_2p5()
            .children(sections)
            .into_any_element();
        (total, body)
    }

    fn section_heading(
        &self,
        p: GlassPalette,
        dot: Rgba,
        label: &'static str,
        count: usize,
    ) -> AnyElement {
        div()
            .px_1()
            .pt_0p5()
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(dot)
                            .flex_shrink_0(),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text_secondary)
                            .child(label),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(p.text_tertiary)
                    .child(format!("{count}")),
            )
            .into_any_element()
    }

    fn render_custom_favorite_card(
        &self,
        p: GlassPalette,
        idx: usize,
        fav: &AdbFavoriteCommand,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
                    .text_size(px(GlassType::BODY))
                    .font_family(MONO_FONT)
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
                            .hover(move |s| s.bg(p.pill_hover_bg()).border_color(p.border_strong))
                            .active(|s| s.opacity(0.84))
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
                            .hover(move |s| {
                                s.bg(p.accent_hover_bg).border_color(p.accent_hover_border)
                            })
                            .active(|s| s.opacity(0.84))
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
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_matches_query_supports_multi_word_and_search_across_fields() {
        let pm_clear = find_command("pm_clear").expect("pm_clear spec");
        assert!(spec_matches_query(pm_clear, "pm clear"));
        assert!(spec_matches_query(pm_clear, "SHELL pm"));
        assert!(spec_matches_query(pm_clear, "clear 缓存"));
        assert!(!spec_matches_query(pm_clear, "pm nonexistent_word"));

        let screencap = find_command("screencap").expect("screencap spec");
        assert!(spec_matches_query(screencap, "exec-out png"));
        assert!(!spec_matches_query(screencap, "exec-out mp4"));
    }
}
