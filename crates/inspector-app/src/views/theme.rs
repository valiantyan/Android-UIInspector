use gpui::{
    App, Background, BoxShadow, ClickEvent, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    WindowAppearance, WindowControlArea, div, linear_color_stop, linear_gradient, point, px, rgba,
};
use gpui_component::{Theme, ThemeMode};

/// Apple Liquid Glass appearance mode for the desktop UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassThemeMode {
    Dark,
    Light,
}

impl GlassThemeMode {
    pub fn from_config_or_window(stored: Option<&str>, appearance: WindowAppearance) -> Self {
        match stored.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("light") => Self::Light,
            Some(s) if s.eq_ignore_ascii_case("dark") => Self::Dark,
            _ => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
                WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            },
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn toggle_label(self) -> &'static str {
        match self {
            Self::Dark => "☀ 浅色",
            Self::Light => "☾ 深色",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    pub fn palette(self) -> GlassPalette {
        match self {
            Self::Dark => GlassPalette::dark(),
            Self::Light => GlassPalette::light(),
        }
    }
}

/// Visual tone for Liquid Glass pill buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassBtnKind {
    Primary,
    Secondary,
    TintBlue,
    TintGreen,
    TintAmber,
    TintDanger,
}

/// Complete semantic color and material palette for Apple Liquid Glass.
#[derive(Debug, Clone, Copy)]
pub struct GlassPalette {
    pub is_dark: bool,

    // Window & ambient canvas
    pub window_tint_top: Rgba,
    pub window_tint_bottom: Rgba,
    pub chrome_bar_bg: Rgba,
    pub status_bar_bg: Rgba,

    // Glass surfaces (panels, cards, drawers, popovers)
    pub surface_top: Rgba,
    pub surface_bottom: Rgba,
    pub subcard_bg: Rgba,
    pub subcard_hover: Rgba,
    pub popover_top: Rgba,
    pub popover_bottom: Rgba,
    pub drawer_bg: Rgba,
    pub drawer_header_bg: Rgba,

    // Specular highlights, borders & shadows
    pub border_hairline: Rgba,
    pub border_strong: Rgba,
    pub border_accent: Rgba,
    pub specular_inset: Rgba,
    pub shadow_panel: Rgba,
    pub shadow_popover: Rgba,
    pub divider: Rgba,

    // Typography hierarchy (Apple HIG vibrancy levels)
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_on_accent: Rgba,

    // Apple System Semantic Tints
    pub accent: Rgba,
    pub accent_top: Rgba,
    pub accent_bottom: Rgba,
    pub accent_hover_top: Rgba,
    pub accent_soft_bg: Rgba,
    pub accent_soft_border: Rgba,
    pub accent_text: Rgba,

    pub green: Rgba,
    pub green_soft_bg: Rgba,
    pub green_soft_border: Rgba,
    pub green_text: Rgba,

    pub amber: Rgba,
    pub amber_soft_bg: Rgba,
    pub amber_soft_border: Rgba,
    pub amber_text: Rgba,

    pub red: Rgba,
    pub red_soft_bg: Rgba,
    pub red_soft_border: Rgba,
    pub red_text: Rgba,

    pub purple_soft_bg: Rgba,
    pub purple_soft_border: Rgba,
    pub purple_text: Rgba,

    pub teal_soft_bg: Rgba,
    pub teal_soft_border: Rgba,
    pub teal_text: Rgba,

    // Interactive controls (pills, segmented controls, rows)
    pub pill_top: Rgba,
    pub pill_bottom: Rgba,
    pub pill_hover_top: Rgba,
    pub pill_hover_bottom: Rgba,
    pub pill_disabled_bg: Rgba,
    pub segment_track_bg: Rgba,
    pub segment_active_bg: Rgba,
    pub row_hover_bg: Rgba,
    pub row_selected_bg: Rgba,
    pub row_selected_border: Rgba,
    pub input_bg: Rgba,
    pub phone_bezel_border: Rgba,
    pub phone_stage_bg: Rgba,
}

impl GlassPalette {
    pub fn dark() -> Self {
        Self {
            is_dark: true,

            // Translucent deep graphite so macOS NSVisualEffectView wallpaper vibrancy shines through.
            // On non-macOS (opaque window), GPUI blends over dark window surface gracefully.
            window_tint_top: if cfg!(target_os = "macos") {
                rgba(0x141a28b8)
            } else {
                rgba(0x0d121eff)
            },
            window_tint_bottom: if cfg!(target_os = "macos") {
                rgba(0x0b0f18c8)
            } else {
                rgba(0x080c14ff)
            },
            chrome_bar_bg: rgba(0x1419257a),
            status_bar_bg: rgba(0x0b0f188c),

            surface_top: rgba(0xffffff16),
            surface_bottom: rgba(0xffffff09),
            subcard_bg: rgba(0x0b0f1a68),
            subcard_hover: rgba(0xffffff14),
            popover_top: rgba(0x1c2333f0),
            popover_bottom: rgba(0x131824f5),
            drawer_bg: rgba(0x0e131ee6),
            drawer_header_bg: rgba(0xffffff0e),

            border_hairline: rgba(0xffffff22),
            border_strong: rgba(0xffffff38),
            border_accent: rgba(0x5ac8fa99),
            specular_inset: rgba(0xffffff2e),
            shadow_panel: rgba(0x00000048),
            shadow_popover: rgba(0x00000080),
            divider: rgba(0xffffff18),

            text_primary: rgba(0xf5f5f7ff),
            text_secondary: rgba(0xebebf5a8),
            text_tertiary: rgba(0xebebf566),
            text_on_accent: rgba(0xffffffff),

            // Apple macOS Dark System Colors
            accent: rgba(0x0a84ffff),
            accent_top: rgba(0x2896fff0),
            accent_bottom: rgba(0x0071e3ec),
            accent_hover_top: rgba(0x40a4ffff),
            accent_soft_bg: rgba(0x0a84ff33),
            accent_soft_border: rgba(0x64d2ff66),
            accent_text: rgba(0x70d7ffff),

            green: rgba(0x30d158ff),
            green_soft_bg: rgba(0x30d1582b),
            green_soft_border: rgba(0x30d15866),
            green_text: rgba(0x6ee7b7ff),

            amber: rgba(0xff9f0aff),
            amber_soft_bg: rgba(0xff9f0a2b),
            amber_soft_border: rgba(0xffb34066),
            amber_text: rgba(0xffd666ff),

            red: rgba(0xff453aff),
            red_soft_bg: rgba(0xff453a2e),
            red_soft_border: rgba(0xff696170),
            red_text: rgba(0xff9a94ff),

            purple_soft_bg: rgba(0xbf5af22e),
            purple_soft_border: rgba(0xda8fff66),
            purple_text: rgba(0xe5b3ffff),

            teal_soft_bg: rgba(0x40c8e02b),
            teal_soft_border: rgba(0x64d2ff5c),
            teal_text: rgba(0x76e5f5ff),

            pill_top: rgba(0xffffff20),
            pill_bottom: rgba(0xffffff0f),
            pill_hover_top: rgba(0xffffff2e),
            pill_hover_bottom: rgba(0xffffff18),
            pill_disabled_bg: rgba(0xffffff09),
            segment_track_bg: rgba(0x00000040),
            segment_active_bg: rgba(0xffffff26),
            row_hover_bg: rgba(0xffffff12),
            row_selected_bg: rgba(0x0a84ff42),
            row_selected_border: rgba(0x5ac8fa99),
            input_bg: rgba(0x070a1275),
            phone_bezel_border: rgba(0xffffff38),
            phone_stage_bg: rgba(0x05070eff),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,

            window_tint_top: if cfg!(target_os = "macos") {
                rgba(0xf4f7fcc4)
            } else {
                rgba(0xeef3faff)
            },
            window_tint_bottom: if cfg!(target_os = "macos") {
                rgba(0xe8eef8cc)
            } else {
                rgba(0xe3eaf5ff)
            },
            chrome_bar_bg: rgba(0xffffff80),
            status_bar_bg: rgba(0xffffff8c),

            surface_top: rgba(0xffffffc4),
            surface_bottom: rgba(0xffffff8c),
            subcard_bg: rgba(0xffffff9e),
            subcard_hover: rgba(0xffffffd9),
            popover_top: rgba(0xfffffffa),
            popover_bottom: rgba(0xf5f8fdf8),
            drawer_bg: rgba(0xf7f9fdeb),
            drawer_header_bg: rgba(0xffffffba),

            border_hairline: rgba(0x0f172a1c),
            border_strong: rgba(0x0f172a2e),
            border_accent: rgba(0x007aff88),
            specular_inset: rgba(0xffffffff),
            shadow_panel: rgba(0x0f172a14),
            shadow_popover: rgba(0x0f172a2e),
            divider: rgba(0x0f172a14),

            text_primary: rgba(0x1d1d1fff),
            text_secondary: rgba(0x1d1d1fa8),
            text_tertiary: rgba(0x1d1d1f6e),
            text_on_accent: rgba(0xffffffff),

            // Apple macOS Light System Colors
            accent: rgba(0x007affff),
            accent_top: rgba(0x1a88fff2),
            accent_bottom: rgba(0x0066e6f0),
            accent_hover_top: rgba(0x3396ffff),
            accent_soft_bg: rgba(0x007aff1f),
            accent_soft_border: rgba(0x007aff52),
            accent_text: rgba(0x0066ccff),

            green: rgba(0x28cd41ff),
            green_soft_bg: rgba(0x28cd4122),
            green_soft_border: rgba(0x28cd4159),
            green_text: rgba(0x15803dff),

            amber: rgba(0xff9500ff),
            amber_soft_bg: rgba(0xff950024),
            amber_soft_border: rgba(0xd9770659),
            amber_text: rgba(0xb45309ff),

            red: rgba(0xff3b30ff),
            red_soft_bg: rgba(0xff3b301f),
            red_soft_border: rgba(0xff3b3052),
            red_text: rgba(0xc81e1eff),

            purple_soft_bg: rgba(0xaf52de22),
            purple_soft_border: rgba(0xaf52de52),
            purple_text: rgba(0x7e22ceff),

            teal_soft_bg: rgba(0x00a0b020),
            teal_soft_border: rgba(0x00a0b04f),
            teal_text: rgba(0x0f766eff),

            pill_top: rgba(0xffffffdc),
            pill_bottom: rgba(0xffffffa6),
            pill_hover_top: rgba(0xffffffff),
            pill_hover_bottom: rgba(0xffffffcc),
            pill_disabled_bg: rgba(0x0f172a0b),
            segment_track_bg: rgba(0x0f172a10),
            segment_active_bg: rgba(0xffffffeb),
            row_hover_bg: rgba(0x0f172a0d),
            row_selected_bg: rgba(0x007aff24),
            row_selected_border: rgba(0x007aff66),
            input_bg: rgba(0xffffffcc),
            phone_bezel_border: rgba(0x0f172a30),
            phone_stage_bg: rgba(0x0b0f18ff),
        }
    }

    pub fn window_backdrop(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.window_tint_top, 0.0),
            linear_color_stop(self.window_tint_bottom, 1.0),
        )
    }

    pub fn surface_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.surface_top, 0.0),
            linear_color_stop(self.surface_bottom, 1.0),
        )
    }

    pub fn popover_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.popover_top, 0.0),
            linear_color_stop(self.popover_bottom, 1.0),
        )
    }

    pub fn pill_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.pill_top, 0.0),
            linear_color_stop(self.pill_bottom, 1.0),
        )
    }

    pub fn pill_hover_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.pill_hover_top, 0.0),
            linear_color_stop(self.pill_hover_bottom, 1.0),
        )
    }

    pub fn accent_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.accent_top, 0.0),
            linear_color_stop(self.accent_bottom, 1.0),
        )
    }

    pub fn accent_hover_bg(&self) -> Background {
        linear_gradient(
            180.0,
            linear_color_stop(self.accent_hover_top, 0.0),
            linear_color_stop(self.accent_top, 1.0),
        )
    }

    pub fn panel_shadows(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow {
                color: self.specular_inset.into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.5),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: self.shadow_panel.into(),
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(22.0),
                spread_radius: px(-6.0),
                inset: false,
            },
        ]
    }

    pub fn pill_shadows(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow {
                color: self.specular_inset.into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.5),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: self.shadow_panel.into(),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(-2.0),
                inset: false,
            },
        ]
    }

    pub fn popover_shadows(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow {
                color: self.specular_inset.into(),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.5),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: self.shadow_popover.into(),
                offset: point(px(0.0), px(14.0)),
                blur_radius: px(32.0),
                spread_radius: px(-6.0),
                inset: false,
            },
        ]
    }
}

/// Synchronizes `gpui-component` global theme tokens (inputs, scrollbars, resize handles,
/// transparent `Root` backdrop) with our Apple Liquid Glass palette.
pub fn apply_gpui_theme(mode: GlassThemeMode, cx: &mut App) {
    let gpui_mode = if mode.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(gpui_mode, None, cx);

    let p = mode.palette();
    Theme::update(cx, |theme| {
        // Keep Root transparent so macOS NSVisualEffectView behind-window blur stays visible.
        theme.colors.background = Hsla::from(rgba(0x00000000));
        theme.colors.foreground = p.text_primary.into();
        theme.colors.muted_foreground = p.text_secondary.into();
        theme.colors.border = p.border_hairline.into();
        theme.colors.input = p.border_strong.into();
        theme.colors.ring = p.accent.into();
        theme.colors.primary = p.accent.into();
        theme.colors.primary_foreground = p.text_on_accent.into();
        theme.colors.caret = p.accent.into();
        theme.colors.selection = p.accent_soft_bg.into();
        theme.colors.drag_border = p.accent.into();
        theme.colors.scrollbar = Hsla::from(rgba(0x00000000));
        theme.colors.scrollbar_thumb = if p.is_dark {
            rgba(0xffffff38).into()
        } else {
            rgba(0x0f172a2c).into()
        };
        theme.colors.scrollbar_thumb_hover = if p.is_dark {
            rgba(0xffffff5c).into()
        } else {
            rgba(0x0f172a4a).into()
        };
        theme.radius = px(9.0);
        theme.radius_lg = px(14.0);
    });
}

/// Left padding required on macOS when `appears_transparent: true` to clear native traffic lights.
pub const fn macos_traffic_light_gutter() -> f32 {
    if cfg!(target_os = "macos") {
        80.0
    } else {
        14.0
    }
}

/// Renders a native macOS-style transparent draggable unified titlebar strip for non-workspace screens.
pub fn unified_titlebar(
    p: GlassPalette,
    title: impl Into<SharedString>,
    right_slot: impl IntoElement,
) -> Div {
    div()
        .w_full()
        .h(px(44.0))
        .pl(px(macos_traffic_light_gutter()))
        .pr_4()
        .bg(p.chrome_bar_bg)
        .border_b_1()
        .border_color(p.divider)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .window_control_area(WindowControlArea::Drag)
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_secondary)
                .child(title.into()),
        )
        .child(right_slot)
}

/// Elevated Liquid Glass container used for main workspace columns and hero cards.
pub fn glass_panel(p: GlassPalette) -> Div {
    div()
        .h_full()
        .min_h(px(0.0))
        .bg(p.surface_bg())
        .border_1()
        .border_color(p.border_hairline)
        .rounded(px(16.0))
        .shadow(p.panel_shadows())
        .p_2p5()
        .flex()
        .flex_col()
        .gap_2()
}

/// Elevated Liquid Glass hero card (used by Launcher and Setup Guide).
pub fn glass_hero_card(p: GlassPalette) -> Div {
    div()
        .my_auto()
        .w(px(700.0))
        .max_w_full()
        .p_6()
        .rounded(px(22.0))
        .bg(p.surface_bg())
        .border_1()
        .border_color(p.border_hairline)
        .shadow(p.panel_shadows())
        .flex()
        .flex_col()
        .gap_5()
}

/// Nested translucent glass sub-card inside a panel (property groups, identity card, check rows).
pub fn glass_subcard(p: GlassPalette) -> Div {
    div()
        .p_2p5()
        .rounded(px(12.0))
        .bg(p.subcard_bg)
        .border_1()
        .border_color(p.border_hairline)
        .flex()
        .flex_col()
        .gap_1p5()
}

/// Floating Liquid Glass pill button with specular rim highlight and adaptive semantic tone.
pub fn glass_pill_btn(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: GlassBtnKind,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();

    let (bg, hover_bg, border, text_col) = if !enabled {
        (
            Background::from(p.pill_disabled_bg),
            Background::from(p.pill_disabled_bg),
            p.divider,
            p.text_tertiary,
        )
    } else {
        match kind {
            GlassBtnKind::Primary => (
                p.accent_bg(),
                p.accent_hover_bg(),
                p.accent_soft_border,
                p.text_on_accent,
            ),
            GlassBtnKind::Secondary => (
                p.pill_bg(),
                p.pill_hover_bg(),
                p.border_hairline,
                p.text_primary,
            ),
            GlassBtnKind::TintBlue => (
                Background::from(p.accent_soft_bg),
                Background::from(p.accent_soft_border),
                p.accent_soft_border,
                p.accent_text,
            ),
            GlassBtnKind::TintGreen => (
                Background::from(p.green_soft_bg),
                Background::from(p.green_soft_border),
                p.green_soft_border,
                p.green_text,
            ),
            GlassBtnKind::TintAmber => (
                Background::from(p.amber_soft_bg),
                Background::from(p.amber_soft_border),
                p.amber_soft_border,
                p.amber_text,
            ),
            GlassBtnKind::TintDanger => (
                Background::from(p.red_soft_bg),
                Background::from(p.red_soft_border),
                p.red_soft_border,
                p.red_text,
            ),
        }
    };

    let mut base = div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .px_3()
        .py_1()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(if matches!(kind, GlassBtnKind::Primary) {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(text_col);

    if enabled {
        base = base.shadow(p.pill_shadows());
    }

    if enabled {
        let hover_border = p.border_accent;
        base.hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .cursor_pointer()
            .on_click(on_click)
            .child(label)
    } else {
        base.child(label)
    }
}

/// Compact pill chip / filter tag used in tree filters, canvas controls, and log filters.
pub fn glass_chip(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let mut chip = div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .aria_selected(active)
        .px_2p5()
        .py_0p5()
        .rounded_full()
        .border_1()
        .text_xs()
        .cursor_pointer();

    chip = if active {
        chip.bg(p.accent_soft_bg)
            .border_color(p.accent_soft_border)
            .text_color(p.accent_text)
            .font_weight(FontWeight::SEMIBOLD)
    } else {
        chip.bg(p.pill_bg())
            .border_color(p.border_hairline)
            .text_color(p.text_secondary)
            .hover(move |s| {
                s.bg(p.pill_hover_bg())
                    .text_color(p.text_primary)
                    .border_color(p.border_strong)
            })
    };
    chip.child(label)
}

/// Segmented control outer capsule track (Apple HIG pill track).
pub fn glass_segment_track(p: GlassPalette) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_0p5()
        .p_0p5()
        .rounded_full()
        .bg(p.segment_track_bg)
        .border_1()
        .border_color(p.border_hairline)
}

/// Theme switcher pill button rendered in titlebars and workspace toolbar.
pub fn theme_toggle_pill(
    mode: GlassThemeMode,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = mode.palette();
    glass_pill_btn(
        p,
        "btn-toggle-theme",
        mode.toggle_label(),
        GlassBtnKind::Secondary,
        true,
        on_click,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_mode_resolves_explicit_override_and_os_fallback() {
        assert_eq!(
            GlassThemeMode::from_config_or_window(Some("light"), WindowAppearance::Dark),
            GlassThemeMode::Light
        );
        assert_eq!(
            GlassThemeMode::from_config_or_window(Some("DARK"), WindowAppearance::Light),
            GlassThemeMode::Dark
        );
        assert_eq!(
            GlassThemeMode::from_config_or_window(None, WindowAppearance::VibrantLight),
            GlassThemeMode::Light
        );
        assert_eq!(
            GlassThemeMode::from_config_or_window(None, WindowAppearance::Dark),
            GlassThemeMode::Dark
        );
        assert_eq!(GlassThemeMode::Dark.toggled(), GlassThemeMode::Light);
        assert_eq!(GlassThemeMode::Light.toggled(), GlassThemeMode::Dark);
    }

    #[test]
    fn palettes_preserve_distinct_luminance_polarity() {
        let dark = GlassPalette::dark();
        let light = GlassPalette::light();
        assert!(dark.is_dark);
        assert!(!light.is_dark);
        // Dark text_primary is bright; light text_primary is dark.
        assert!(dark.text_primary.r > 0.9);
        assert!(light.text_primary.r < 0.2);
    }
}
