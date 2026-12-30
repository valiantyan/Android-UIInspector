use gpui::{
    App, Background, BoxShadow, ClickEvent, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    WindowAppearance, WindowControlArea, div, linear_color_stop, linear_gradient, point, px, rgba,
};
use gpui_component::{Theme, ThemeMode};

/// Unified monospace font family token across all code, log, URL, and CLI surfaces.
#[cfg(target_os = "macos")]
pub const MONO_FONT: &str = "Menlo";
#[cfg(not(target_os = "macos"))]
pub const MONO_FONT: &str = "monospace";

/// 4-step Liquid Glass corner radius ladder.
pub struct GlassRadius;

impl GlassRadius {
    /// Micro tags, badges, code lines.
    pub const SM: f32 = 6.0;
    /// Inputs, list rows, popovers items, inset code blocks.
    pub const MD: f32 = 10.0;
    /// Panels, sub-cards, popovers, request cards.
    pub const LG: f32 = 14.0;
    /// Hero cards and phone screen bezel.
    pub const XL: f32 = 20.0;
}

/// 4-step typography scale (11 / 12 / 13 / 18 px).
pub struct GlassType;

impl GlassType {
    /// Metadata chips, timestamps, alt-unit hints, micro badges.
    pub const CAPTION: f32 = 11.0;
    /// Primary body text, controls, tree rows, code, logs.
    pub const BODY: f32 = 12.0;
    /// Window titles, panel headings, card titles.
    pub const TITLE: f32 = 13.0;
    /// Hero headings (Launcher & Setup Guide).
    pub const HERO: f32 = 18.0;
}

/// Semantic colors for screen canvas inspection overlays with 1px dark anti-blend halo strokes.
#[derive(Debug, Clone, Copy)]
pub struct CanvasOverlayPalette {
    pub all_bounds_stroke: Rgba,
    pub hover_stroke: Rgba,
    pub hover_halo: Rgba,
    pub hover_badge_bg: Rgba,
    pub hover_badge_fg: Rgba,
    pub selected_stroke: Rgba,
    pub selected_halo: Rgba,
    pub selected_fill: Rgba,
    pub selected_badge_bg: Rgba,
    pub selected_badge_fg: Rgba,
    pub ruler_line: Rgba,
    pub ruler_halo: Rgba,
    pub ruler_badge_bg: Rgba,
    pub ruler_badge_fg: Rgba,
}

impl CanvasOverlayPalette {
    pub fn standard() -> Self {
        Self {
            all_bounds_stroke: rgba(0x38bdf866),
            hover_stroke: rgba(0x38bdf8ff),
            hover_halo: rgba(0x090d16cc),
            hover_badge_bg: rgba(0x0369a1f2),
            hover_badge_fg: rgba(0xffffffff),
            selected_stroke: rgba(0x22c55eff),
            selected_halo: rgba(0x090d16d8),
            selected_fill: rgba(0x22c55e24),
            selected_badge_bg: rgba(0x15803df2),
            selected_badge_fg: rgba(0xffffffff),
            ruler_line: rgba(0xf43f5eff),
            ruler_halo: rgba(0x090d16cc),
            ruler_badge_bg: rgba(0xbe123cf2),
            ruler_badge_fg: rgba(0xffffffff),
        }
    }
}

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

    // Typography hierarchy (WCAG 2.1 AA >= 4.5:1 for primary/secondary/tertiary)
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_disabled: Rgba,
    pub text_on_accent: Rgba,

    // Apple System Semantic Tints (with matched hover backgrounds and hover borders)
    pub accent: Rgba,
    pub accent_top: Rgba,
    pub accent_bottom: Rgba,
    pub accent_hover_top: Rgba,
    pub accent_hover_bottom: Rgba,
    pub accent_soft_bg: Rgba,
    pub accent_hover_bg: Rgba,
    pub accent_soft_border: Rgba,
    pub accent_hover_border: Rgba,
    pub accent_text: Rgba,

    pub green: Rgba,
    pub green_soft_bg: Rgba,
    pub green_hover_bg: Rgba,
    pub green_soft_border: Rgba,
    pub green_hover_border: Rgba,
    pub green_text: Rgba,

    pub amber: Rgba,
    pub amber_soft_bg: Rgba,
    pub amber_hover_bg: Rgba,
    pub amber_soft_border: Rgba,
    pub amber_hover_border: Rgba,
    pub amber_text: Rgba,

    pub red: Rgba,
    pub red_soft_bg: Rgba,
    pub red_hover_bg: Rgba,
    pub red_soft_border: Rgba,
    pub red_hover_border: Rgba,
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

    pub canvas_overlay: CanvasOverlayPalette,
}

impl GlassPalette {
    pub fn dark() -> Self {
        Self {
            is_dark: true,

            // High-opacity deep graphite retains macOS wallpaper vibrancy while defending >= 4.5:1
            // contrast even over bright white wallpapers.
            window_tint_top: if cfg!(target_os = "macos") {
                rgba(0x111724e4)
            } else {
                rgba(0x0d121eff)
            },
            window_tint_bottom: if cfg!(target_os = "macos") {
                rgba(0x0a0e17ec)
            } else {
                rgba(0x080c14ff)
            },
            chrome_bar_bg: rgba(0x101622a8),
            status_bar_bg: rgba(0x0b0f18b8),

            surface_top: rgba(0xffffff16),
            surface_bottom: rgba(0xffffff0a),
            subcard_bg: rgba(0x0b0f1a80),
            subcard_hover: rgba(0xffffff14),
            popover_top: rgba(0x181f2ef5),
            popover_bottom: rgba(0x121723fa),
            drawer_bg: rgba(0x0d121df0),
            drawer_header_bg: rgba(0xffffff0e),

            border_hairline: rgba(0xffffff24),
            border_strong: rgba(0xffffff40),
            border_accent: rgba(0x5ac8faa8),
            specular_inset: rgba(0xffffff2e),
            shadow_panel: rgba(0x00000048),
            shadow_popover: rgba(0x00000080),
            divider: rgba(0xffffff1a),

            text_primary: rgba(0xf5f5f7ff),
            text_secondary: rgba(0xe5e7f0d6),
            text_tertiary: rgba(0xcbd5e1cc),
            text_disabled: rgba(0x94a3b87a),
            text_on_accent: rgba(0xffffffff),

            // Apple macOS Dark System Colors tuned for WCAG AA (>= 4.5:1)
            accent: rgba(0x0a84ffff),
            accent_top: rgba(0x0066d6f5),
            accent_bottom: rgba(0x0052b8f5),
            accent_hover_top: rgba(0x0071e3ff),
            accent_hover_bottom: rgba(0x005cc4ff),
            accent_soft_bg: rgba(0x0a84ff2e),
            accent_hover_bg: rgba(0x0a84ff42),
            accent_soft_border: rgba(0x64d2ff66),
            accent_hover_border: rgba(0x7cdbffb3),
            accent_text: rgba(0x7cdbffff),

            green: rgba(0x30d158ff),
            green_soft_bg: rgba(0x30d15828),
            green_hover_bg: rgba(0x30d1583d),
            green_soft_border: rgba(0x30d15866),
            green_hover_border: rgba(0x72f0a8a8),
            green_text: rgba(0x72f0a8ff),

            amber: rgba(0xff9f0aff),
            amber_soft_bg: rgba(0xff9f0a28),
            amber_hover_bg: rgba(0xff9f0a3d),
            amber_soft_border: rgba(0xffb34066),
            amber_hover_border: rgba(0xffdc73b3),
            amber_text: rgba(0xffdc73ff),

            red: rgba(0xff453aff),
            red_soft_bg: rgba(0xff453a2c),
            red_hover_bg: rgba(0xff453a3d),
            red_soft_border: rgba(0xff696170),
            red_hover_border: rgba(0xff9a94b8),
            red_text: rgba(0xffb4afff),

            purple_soft_bg: rgba(0xbf5af22c),
            purple_soft_border: rgba(0xda8fff66),
            purple_text: rgba(0xe8bdffff),

            teal_soft_bg: rgba(0x40c8e028),
            teal_soft_border: rgba(0x64d2ff5c),
            teal_text: rgba(0x82ecfaff),

            pill_top: rgba(0xffffff20),
            pill_bottom: rgba(0xffffff12),
            pill_hover_top: rgba(0xffffff2e),
            pill_hover_bottom: rgba(0xffffff1c),
            pill_disabled_bg: rgba(0xffffff0a),
            segment_track_bg: rgba(0x00000048),
            segment_active_bg: rgba(0xffffff26),
            row_hover_bg: rgba(0xffffff14),
            row_selected_bg: rgba(0x0a84ff38),
            row_selected_border: rgba(0x5ac8fa99),
            input_bg: rgba(0x070a1294),
            phone_bezel_border: rgba(0xffffff38),
            phone_stage_bg: rgba(0x05070eff),

            canvas_overlay: CanvasOverlayPalette::standard(),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,

            // Raised opacity (0xe6-0xee) prevents dark wallpapers from bleeding through and
            // collapsing semantic contrast below WCAG AA.
            window_tint_top: if cfg!(target_os = "macos") {
                rgba(0xf4f7fce6)
            } else {
                rgba(0xeef3faff)
            },
            window_tint_bottom: if cfg!(target_os = "macos") {
                rgba(0xe8eef8ee)
            } else {
                rgba(0xe3eaf5ff)
            },
            chrome_bar_bg: rgba(0xffffffb8),
            status_bar_bg: rgba(0xffffffc4),

            surface_top: rgba(0xffffffdc),
            surface_bottom: rgba(0xffffffb8),
            subcard_bg: rgba(0xffffffbd),
            subcard_hover: rgba(0xffffffe8),
            popover_top: rgba(0xfffffffa),
            popover_bottom: rgba(0xf5f8fdf8),
            drawer_bg: rgba(0xf7f9fdf2),
            drawer_header_bg: rgba(0xffffffd6),

            border_hairline: rgba(0x0f172a20),
            border_strong: rgba(0x0f172a38),
            border_accent: rgba(0x0062cc99),
            specular_inset: rgba(0xffffffff),
            shadow_panel: rgba(0x0f172a16),
            shadow_popover: rgba(0x0f172a30),
            divider: rgba(0x0f172a18),

            text_primary: rgba(0x111827ff),
            text_secondary: rgba(0x1e293bd9),
            text_tertiary: rgba(0x334155e6),
            text_disabled: rgba(0x4755697a),
            text_on_accent: rgba(0xffffffff),

            // Apple macOS Light System Colors tuned for WCAG AA (>= 4.5:1)
            accent: rgba(0x0062ccff),
            accent_top: rgba(0x0062ccf8),
            accent_bottom: rgba(0x004ea8f8),
            accent_hover_top: rgba(0x0055b8ff),
            accent_hover_bottom: rgba(0x004496ff),
            accent_soft_bg: rgba(0x007aff1a),
            accent_hover_bg: rgba(0x007aff29),
            accent_soft_border: rgba(0x0062cc52),
            accent_hover_border: rgba(0x0050a899),
            accent_text: rgba(0x0050a8ff),

            green: rgba(0x16a34aff),
            green_soft_bg: rgba(0x16a34a1c),
            green_hover_bg: rgba(0x16a34a2b),
            green_soft_border: rgba(0x16a34a59),
            green_hover_border: rgba(0x11663299),
            green_text: rgba(0x116632ff),

            amber: rgba(0xd97706ff),
            amber_soft_bg: rgba(0xd977061c),
            amber_hover_bg: rgba(0xd977062c),
            amber_soft_border: rgba(0xd9770659),
            amber_hover_border: rgba(0x8a3d0699),
            amber_text: rgba(0x8a3d06ff),

            red: rgba(0xdc2626ff),
            red_soft_bg: rgba(0xdc26261a),
            red_hover_bg: rgba(0xdc262629),
            red_soft_border: rgba(0xdc262652),
            red_hover_border: rgba(0xa8161699),
            red_text: rgba(0xa81616ff),

            purple_soft_bg: rgba(0x9333ea1a),
            purple_soft_border: rgba(0x9333ea52),
            purple_text: rgba(0x6b1ab8ff),

            teal_soft_bg: rgba(0x0d94881a),
            teal_soft_border: rgba(0x0d948852),
            teal_text: rgba(0x0b5e57ff),

            pill_top: rgba(0xffffffe8),
            pill_bottom: rgba(0xffffffc8),
            pill_hover_top: rgba(0xffffffff),
            pill_hover_bottom: rgba(0xffffffe0),
            pill_disabled_bg: rgba(0x0f172a0d),
            segment_track_bg: rgba(0x0f172a12),
            segment_active_bg: rgba(0xffffffeb),
            row_hover_bg: rgba(0x0f172a0e),
            row_selected_bg: rgba(0x007aff1f),
            row_selected_border: rgba(0x0062cc66),
            input_bg: rgba(0xffffffdc),
            phone_bezel_border: rgba(0x0f172a30),
            phone_stage_bg: rgba(0x0b0f18ff),

            canvas_overlay: CanvasOverlayPalette::standard(),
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
            linear_color_stop(self.accent_hover_bottom, 1.0),
        )
    }

    /// Resolves `(bg, hover_bg, border, hover_border, text_color)` matching button semantics so
    /// high-risk red buttons keep red hover borders instead of turning blue.
    pub fn button_colors(&self, kind: GlassBtnKind) -> (Background, Background, Rgba, Rgba, Rgba) {
        match kind {
            GlassBtnKind::Primary => (
                self.accent_bg(),
                self.accent_hover_bg(),
                self.accent_soft_border,
                self.accent_hover_border,
                self.text_on_accent,
            ),
            GlassBtnKind::Secondary => (
                self.pill_bg(),
                self.pill_hover_bg(),
                self.border_hairline,
                self.border_strong,
                self.text_primary,
            ),
            GlassBtnKind::TintBlue => (
                Background::from(self.accent_soft_bg),
                Background::from(self.accent_hover_bg),
                self.accent_soft_border,
                self.accent_hover_border,
                self.accent_text,
            ),
            GlassBtnKind::TintGreen => (
                Background::from(self.green_soft_bg),
                Background::from(self.green_hover_bg),
                self.green_soft_border,
                self.green_hover_border,
                self.green_text,
            ),
            GlassBtnKind::TintAmber => (
                Background::from(self.amber_soft_bg),
                Background::from(self.amber_hover_bg),
                self.amber_soft_border,
                self.amber_hover_border,
                self.amber_text,
            ),
            GlassBtnKind::TintDanger => (
                Background::from(self.red_soft_bg),
                Background::from(self.red_hover_bg),
                self.red_soft_border,
                self.red_hover_border,
                self.red_text,
            ),
        }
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
            rgba(0xffffff3d).into()
        } else {
            rgba(0x0f172a33).into()
        };
        theme.colors.scrollbar_thumb_hover = if p.is_dark {
            rgba(0xffffff66).into()
        } else {
            rgba(0x0f172a54).into()
        };
        theme.radius = px(GlassRadius::MD);
        theme.radius_lg = px(GlassRadius::LG);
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
        .flex_shrink_0()
        .w_full()
        .h(px(44.0))
        .pl(px(macos_traffic_light_gutter()))
        .pr_3p5()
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
                .min_w_0()
                .truncate()
                .text_size(px(GlassType::TITLE))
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
        .rounded(px(GlassRadius::LG))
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
        .rounded(px(GlassRadius::XL))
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
        .rounded(px(GlassRadius::LG))
        .bg(p.subcard_bg)
        .border_1()
        .border_color(p.border_hairline)
        .flex()
        .flex_col()
        .gap_1p5()
}

/// Floating Liquid Glass pill button with specular rim highlight, centered content,
/// semantic hover border, and `.active()` press feedback.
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

    let (bg, hover_bg, border, hover_border, text_col) = if !enabled {
        (
            Background::from(p.pill_disabled_bg),
            Background::from(p.pill_disabled_bg),
            p.divider,
            p.divider,
            p.text_disabled,
        )
    } else {
        p.button_colors(kind)
    };

    let mut base = div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(label.clone())
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .px_2p5()
        .py_1()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(GlassType::BODY))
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
        base.hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(|s| s.opacity(0.84))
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
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .px_2p5()
        .py_0p5()
        .rounded_full()
        .border_1()
        .text_size(px(GlassType::BODY))
        .cursor_pointer()
        .active(|s| s.opacity(0.84));

    chip = if active {
        chip.bg(p.accent_soft_bg)
            .border_color(p.accent_soft_border)
            .text_color(p.accent_text)
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.bg(p.accent_hover_bg).border_color(p.accent_hover_border))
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

/// Theme switcher pill button rendered in all three window titlebars.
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

    const WCAG_AA_NORMAL_TEXT: f64 = 4.5;

    fn composite_over(fg: Rgba, bg: Rgba) -> Rgba {
        let fa = fg.a as f64;
        let ba = bg.a as f64;
        let out_a = fa + ba * (1.0 - fa);
        if out_a <= 0.0 {
            return Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
        }
        Rgba {
            r: ((fg.r as f64 * fa + bg.r as f64 * ba * (1.0 - fa)) / out_a) as f32,
            g: ((fg.g as f64 * fa + bg.g as f64 * ba * (1.0 - fa)) / out_a) as f32,
            b: ((fg.b as f64 * fa + bg.b as f64 * ba * (1.0 - fa)) / out_a) as f32,
            a: out_a as f32,
        }
    }

    fn composite_stack(layers: &[Rgba]) -> Rgba {
        let mut iter = layers.iter().copied();
        let mut cur = iter.next().expect("layer stack must not be empty");
        for layer in iter {
            cur = composite_over(layer, cur);
        }
        cur
    }

    fn srgb_channel_to_linear(c: f64) -> f64 {
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn relative_luminance(c: Rgba) -> f64 {
        0.2126 * srgb_channel_to_linear(c.r as f64)
            + 0.7152 * srgb_channel_to_linear(c.g as f64)
            + 0.0722 * srgb_channel_to_linear(c.b as f64)
    }

    fn contrast_ratio(fg: Rgba, bg_layers: &[Rgba]) -> f64 {
        let bg = composite_stack(bg_layers);
        let blended_fg = composite_over(fg, bg);
        let l1 = relative_luminance(blended_fg);
        let l2 = relative_luminance(bg);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    fn assert_wcag_aa(theme_name: &str, wp_name: &str, pair_name: &str, fg: Rgba, bg: &[Rgba]) {
        let cr = contrast_ratio(fg, bg);
        assert!(
            cr >= WCAG_AA_NORMAL_TEXT,
            "[{theme_name} / {wp_name}] {pair_name} failed WCAG AA: {cr:.2}:1 < {WCAG_AA_NORMAL_TEXT:.1}:1"
        );
    }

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
    fn palettes_preserve_distinct_luminance_polarity_and_semantic_hover_borders() {
        let dark = GlassPalette::dark();
        let light = GlassPalette::light();
        assert!(dark.is_dark);
        assert!(!light.is_dark);
        assert!(dark.text_primary.r > 0.9);
        assert!(light.text_primary.r < 0.2);

        // Danger button hover borders must remain red-family (never blue accent).
        for p in [dark, light] {
            let (_, _, _, danger_hover_border, _) = p.button_colors(GlassBtnKind::TintDanger);
            assert_ne!(danger_hover_border, p.border_accent);
            assert_eq!(danger_hover_border, p.red_hover_border);
            assert!(
                danger_hover_border.r > danger_hover_border.b,
                "danger hover border must stay red-tinted"
            );

            let (_, _, _, amber_hover_border, _) = p.button_colors(GlassBtnKind::TintAmber);
            assert_eq!(amber_hover_border, p.amber_hover_border);

            let (_, _, _, green_hover_border, _) = p.button_colors(GlassBtnKind::TintGreen);
            assert_eq!(green_hover_border, p.green_hover_border);
        }

        // Light theme backdrop opacity must stay within [0xe4, 0xee] on macOS to prevent dark
        // wallpaper bleed-through.
        if cfg!(target_os = "macos") {
            let top_a = (light.window_tint_top.a * 255.0).round() as u8;
            let bot_a = (light.window_tint_bottom.a * 255.0).round() as u8;
            assert!((0xe4..=0xee).contains(&top_a), "light top alpha={top_a:#x}");
            assert!((0xe4..=0xee).contains(&bot_a), "light bot alpha={bot_a:#x}");
        }
    }

    #[test]
    fn dark_and_light_palettes_pass_wcag_aa_under_worst_case_wallpapers() {
        let wallpapers = [
            ("black_wallpaper", rgba(0x000000ff)),
            ("mid_wallpaper", rgba(0x808080ff)),
            ("white_wallpaper", rgba(0xffffffff)),
        ];

        for (name, p) in [
            ("Dark", GlassPalette::dark()),
            ("Light", GlassPalette::light()),
        ] {
            for (wp_name, wp) in wallpapers {
                let win_top = [wp, p.window_tint_top];
                let win_bot = [wp, p.window_tint_bottom];
                let chrome = [wp, p.window_tint_top, p.chrome_bar_bg];
                let status = [wp, p.window_tint_top, p.status_bar_bg];
                let surf_top = [wp, p.window_tint_top, p.surface_top];
                let surf_bot = [wp, p.window_tint_top, p.surface_bottom];
                let subcard = [wp, p.window_tint_top, p.surface_top, p.subcard_bg];
                let drawer = [wp, p.window_tint_top, p.drawer_bg];
                let input = [wp, p.window_tint_top, p.surface_top, p.input_bg];
                let popover = [wp, p.window_tint_top, p.popover_top];

                let surfaces: [(&str, &[Rgba]); 10] = [
                    ("window_top", &win_top),
                    ("window_bot", &win_bot),
                    ("chrome_bar", &chrome),
                    ("status_bar", &status),
                    ("surface_top", &surf_top),
                    ("surface_bot", &surf_bot),
                    ("subcard", &subcard),
                    ("drawer", &drawer),
                    ("input", &input),
                    ("popover", &popover),
                ];

                for (sname, stack) in surfaces {
                    assert_wcag_aa(
                        name,
                        wp_name,
                        &format!("text_primary on {sname}"),
                        p.text_primary,
                        stack,
                    );
                    assert_wcag_aa(
                        name,
                        wp_name,
                        &format!("text_secondary on {sname}"),
                        p.text_secondary,
                        stack,
                    );
                    assert_wcag_aa(
                        name,
                        wp_name,
                        &format!("text_tertiary on {sname}"),
                        p.text_tertiary,
                        stack,
                    );
                }

                // Primary buttons (normal + hover, both gradient stops)
                assert_wcag_aa(
                    name,
                    wp_name,
                    "primary_top",
                    p.text_on_accent,
                    &[wp, p.window_tint_top, p.accent_top],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "primary_bottom",
                    p.text_on_accent,
                    &[wp, p.window_tint_top, p.accent_bottom],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "primary_hover_top",
                    p.text_on_accent,
                    &[wp, p.window_tint_top, p.accent_hover_top],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "primary_hover_bottom",
                    p.text_on_accent,
                    &[wp, p.window_tint_top, p.accent_hover_bottom],
                );

                // Secondary & tinted buttons (normal + hover)
                assert_wcag_aa(
                    name,
                    wp_name,
                    "secondary_pill",
                    p.text_primary,
                    &[wp, p.window_tint_top, p.surface_top, p.pill_top],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "secondary_pill_hover",
                    p.text_primary,
                    &[wp, p.window_tint_top, p.surface_top, p.pill_hover_top],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_blue",
                    p.accent_text,
                    &[wp, p.window_tint_top, p.surface_top, p.accent_soft_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_blue_hover",
                    p.accent_text,
                    &[wp, p.window_tint_top, p.surface_top, p.accent_hover_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_green",
                    p.green_text,
                    &[wp, p.window_tint_top, p.surface_top, p.green_soft_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_green_hover",
                    p.green_text,
                    &[wp, p.window_tint_top, p.surface_top, p.green_hover_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_amber",
                    p.amber_text,
                    &[wp, p.window_tint_top, p.surface_top, p.amber_soft_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_amber_hover",
                    p.amber_text,
                    &[wp, p.window_tint_top, p.surface_top, p.amber_hover_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_danger",
                    p.red_text,
                    &[wp, p.window_tint_top, p.surface_top, p.red_soft_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "tint_danger_hover",
                    p.red_text,
                    &[wp, p.window_tint_top, p.surface_top, p.red_hover_bg],
                );

                // Semantic badges & code syntax on input surfaces (incl. local amber URL highlight)
                assert_wcag_aa(
                    name,
                    wp_name,
                    "purple_badge",
                    p.purple_text,
                    &[wp, p.window_tint_top, p.surface_top, p.purple_soft_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "teal_badge",
                    p.teal_text,
                    &[wp, p.window_tint_top, p.surface_top, p.teal_soft_bg],
                );
                assert_wcag_aa(name, wp_name, "syntax_green_on_input", p.green_text, &input);
                assert_wcag_aa(
                    name,
                    wp_name,
                    "syntax_purple_on_input",
                    p.purple_text,
                    &input,
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "url_local_match_highlight",
                    p.amber_text,
                    &[
                        wp,
                        p.window_tint_top,
                        p.surface_top,
                        p.input_bg,
                        p.amber_soft_bg,
                    ],
                );

                // Segmented controls & selected rows
                assert_wcag_aa(
                    name,
                    wp_name,
                    "segment_inactive",
                    p.text_secondary,
                    &[wp, p.window_tint_top, p.surface_top, p.segment_track_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "segment_active",
                    p.text_primary,
                    &[
                        wp,
                        p.window_tint_top,
                        p.surface_top,
                        p.segment_track_bg,
                        p.segment_active_bg,
                    ],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "row_selected",
                    p.accent_text,
                    &[wp, p.window_tint_top, p.surface_top, p.row_selected_bg],
                );

                // Canvas overlay badges over any screenshot brightness
                let co = p.canvas_overlay;
                assert_wcag_aa(
                    name,
                    wp_name,
                    "canvas_hover_badge",
                    co.hover_badge_fg,
                    &[wp, co.hover_badge_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "canvas_selected_badge",
                    co.selected_badge_fg,
                    &[wp, co.selected_badge_bg],
                );
                assert_wcag_aa(
                    name,
                    wp_name,
                    "canvas_ruler_badge",
                    co.ruler_badge_fg,
                    &[wp, co.ruler_badge_bg],
                );
            }
        }
    }
}
