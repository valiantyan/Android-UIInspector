use super::{AdbWindowView, AppContextSnapshot, TargetOverride};
use crate::views::glass_chrome::{glass_dropdown_btn, window_titlebar_frame};
use crate::views::theme::{
    GlassBtnKind, GlassPalette, GlassRadius, GlassType, MONO_FONT, theme_toggle_pill,
};
use crate::views::{action_btn, popover_surface};
use gpui::{
    Anchor, AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement, Styled, div, point, px,
};

impl AdbWindowView {
    pub(super) fn render_header_bar(
        &self,
        snap: &AppContextSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = snap.p;
        let current_serial = self.effective_serial(snap);
        let device_btn_label = match &self.target_override {
            TargetOverride::FollowMain => match &current_serial {
                Some(s) => format!("跟随设备 · {s} ▾"),
                None => "跟随设备 · 无在线设备 ▾".to_string(),
            },
            TargetOverride::Global => "全局（不加 -s） ▾".to_string(),
            TargetOverride::Explicit(s) => format!("指定 · {s} ▾"),
        };
        let was_open = self.show_device_menu;
        let devices_for_menu = snap.devices.clone();

        let device_switcher = div()
            .relative()
            .min_w_0()
            .max_w(px(220.0))
            .child(
                glass_dropdown_btn(
                    p,
                    "adb-win-device-picker",
                    device_btn_label,
                    GlassBtnKind::TintBlue,
                    true,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if this.show_device_menu == was_open {
                            this.show_device_menu = !was_open;
                            cx.notify();
                        }
                    }),
                    cx.listener(|this, _, _, cx| {
                        this.show_device_menu = !this.show_device_menu;
                        cx.notify();
                    }),
                )
                .max_w_full()
                .overflow_hidden(),
            )
            .children(self.show_device_menu.then(|| {
                let menu = div()
                    .id("popover-adb-device-picker")
                    .role(Role::Dialog)
                    .w(px(330.0))
                    .max_h(px(300.0))
                    .overflow_y_scroll()
                    .p_1p5()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_size(px(GlassType::BODY))
                    .child(self.device_menu_item(
                        p,
                        "adb-dev-follow",
                        "跟随主窗口当前设备".into(),
                        self.target_override == TargetOverride::FollowMain,
                        TargetOverride::FollowMain,
                        cx,
                    ))
                    .child(self.device_menu_item(
                        p,
                        "adb-dev-global",
                        "全局 / 不注入 -s".into(),
                        self.target_override == TargetOverride::Global,
                        TargetOverride::Global,
                        cx,
                    ))
                    .children(devices_for_menu.into_iter().enumerate().map(|(i, dev)| {
                        let serial = dev.serial.clone();
                        let active = matches!(&self.target_override, TargetOverride::Explicit(s) if s == &serial);
                        self.device_menu_item(
                            p,
                            SharedString::from(format!("adb-dev-item-{i}")),
                            dev.display_label(),
                            active,
                            TargetOverride::Explicit(serial),
                            cx,
                        )
                    }));
                div().absolute().left_0().top_full().child(popover_surface(
                    p,
                    Anchor::TopLeft,
                    point(px(0.0), px(6.0)),
                    menu,
                    cx.listener(|this, _, _, cx| {
                        this.show_device_menu = false;
                        cx.notify();
                    }),
                ))
            }));

        let app_for_theme = self.app.clone();
        window_titlebar_frame(p)
            .id("adb-window-titlebar")
            .accessibility_id("adb-window-titlebar")
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .id("adb-window-title")
                            .role(Role::Heading)
                            .accessibility_id("adb-window-title")
                            .flex_shrink_0()
                            .text_size(px(GlassType::TITLE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(p.text_primary)
                            .child("ADB 命令中心"),
                    )
                    .child(device_switcher)
                    .children(snap.active_package.as_ref().map(|pkg| {
                        div()
                            .min_w_0()
                            .max_w(px(160.0))
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(p.subcard_bg)
                            .border_1()
                            .border_color(p.border_hairline)
                            .text_size(px(GlassType::CAPTION))
                            .font_family(MONO_FONT)
                            .text_color(p.text_secondary)
                            .truncate()
                            .child(format!("pkg: {pkg}"))
                    })),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(action_btn(
                        p,
                        "btn-adb-open-terminal",
                        "交互式终端",
                        GlassBtnKind::Secondary,
                        true,
                        cx.listener(|this, _, _, cx| this.launch_interactive_terminal(cx)),
                    ))
                    .child(action_btn(
                        p,
                        "btn-adb-rescan-devices",
                        "刷新设备",
                        GlassBtnKind::Secondary,
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.app.update(cx, |app, cx| {
                                if !app.is_busy() {
                                    app.refresh_devices(cx);
                                }
                            });
                        }),
                    ))
                    .child(theme_toggle_pill(snap.glass_theme, move |_, _, cx| {
                        app_for_theme.update(cx, |app, cx| app.toggle_theme(cx));
                    })),
            )
            .into_any_element()
    }

    fn device_menu_item(
        &self,
        p: GlassPalette,
        id: impl Into<SharedString>,
        label: String,
        active: bool,
        target: TargetOverride,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id.into())
            .aria_selected(active)
            .px_2p5()
            .py_1p5()
            .rounded(px(GlassRadius::MD))
            .bg(if active {
                p.accent_soft_bg
            } else {
                gpui::rgba(0x00000000)
            })
            .text_color(if active {
                p.accent_text
            } else {
                p.text_primary
            })
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .hover(move |s| s.bg(p.row_hover_bg))
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.target_override = target.clone();
                this.show_device_menu = false;
                this.pending_danger = None;
                cx.notify();
            }))
            .child(div().min_w_0().child(label))
            .children(active.then(|| div().flex_shrink_0().child("✓")))
            .into_any_element()
    }
}
