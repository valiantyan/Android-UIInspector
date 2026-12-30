use crate::views::theme::{
    GlassBtnKind, GlassPalette, GlassRadius, GlassType, macos_traffic_light_gutter,
};
use gpui::{
    App, Background, ClickEvent, Div, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement,
    Styled, Window, WindowControlArea, div, px, rgba,
};
use std::time::Duration;

/// Default auto-dismiss duration for transient status-bar toasts across standalone windows.
pub const TOAST_AUTO_DISMISS: Duration = Duration::from_secs(3);

/// Visual semantic tone for transient status-bar toasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToastTone {
    #[default]
    Info,
    Success,
    Warn,
    Error,
}

impl ToastTone {
    pub fn text_color(self, p: GlassPalette) -> Rgba {
        match self {
            Self::Info => p.text_secondary,
            Self::Success => p.green_text,
            Self::Warn => p.amber_text,
            Self::Error => p.red_text,
        }
    }
}

/// Pure-Rust generation-guarded toast state machine so delayed 3-second auto-dismiss timers
/// never clobber a newer toast shown after the timer started.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ToastState {
    text: Option<String>,
    tone: ToastTone,
    generation: u64,
}

impl ToastState {
    pub fn show(&mut self, msg: impl Into<String>, tone: ToastTone) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.text = Some(msg.into());
        self.tone = tone;
        self.generation
    }

    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.text = None;
        self.tone = ToastTone::Info;
    }

    /// Dismisses the active toast only if `gen_id` still matches the latest `show()` call.
    pub fn dismiss_if_current(&mut self, gen_id: u64) -> bool {
        if self.generation == gen_id && self.text.is_some() {
            self.text = None;
            self.tone = ToastTone::Info;
            true
        } else {
            false
        }
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn tone(&self) -> ToastTone {
        self.tone
    }
}

/// Unified single-row 44px transparent draggable window titlebar frame with single macOS traffic
/// light gutter (zero double-indent, zero `flex_wrap`).
pub fn window_titlebar_frame(p: GlassPalette) -> Div {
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
        .gap_2()
        .window_control_area(WindowControlArea::Drag)
}

/// Unified 32px bottom status bar shared by Main, Network, and ADB windows.
pub fn window_status_bar(
    p: GlassPalette,
    left_slot: impl IntoElement,
    right_slot: impl IntoElement,
) -> Div {
    div()
        .flex_shrink_0()
        .w_full()
        .h(px(32.0))
        .px_3p5()
        .bg(p.status_bar_bg)
        .border_t_1()
        .border_color(p.divider)
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(px(GlassType::CAPTION))
        .text_color(p.text_secondary)
        .child(left_slot)
        .child(right_slot)
}

/// Unified centered empty-state placeholder shared across workspace panels, drawers, and windows.
pub fn glass_empty_state(
    p: GlassPalette,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> Div {
    let subtitle = subtitle.into();
    let has_subtitle = !subtitle.is_empty();
    div()
        .flex_1()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1p5()
        .p_6()
        .text_center()
        .child(
            div()
                .text_size(px(GlassType::TITLE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child(title.into()),
        )
        .children(has_subtitle.then(|| {
            div()
                .max_w(px(460.0))
                .text_size(px(GlassType::BODY))
                .text_color(p.text_secondary)
                .child(subtitle)
        }))
}

/// Shared dropdown trigger pill toggled on mouse-down (matching GPUI's capture-phase
/// `on_mouse_down_out` lifecycle so clicking an open trigger closes it instead of reopening)
/// while still supporting keyboard/a11y activation, semantic hover borders, and `.active()` press.
#[allow(clippy::too_many_arguments)]
pub fn glass_dropdown_btn(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    kind: GlassBtnKind,
    enabled: bool,
    on_mouse_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    on_keyboard_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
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

    let base = div()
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
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_col);

    if enabled {
        base.shadow(p.pill_shadows())
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(|s| s.opacity(0.84))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, on_mouse_down)
            .on_click(move |ev, window, cx| {
                if !matches!(ev, ClickEvent::Mouse(_)) {
                    on_keyboard_click(ev, window, cx);
                }
            })
            .child(label)
    } else {
        base.child(label)
    }
}

/// Shared segmented control option item for `glass_segment_track`.
pub fn glass_segment_item(
    p: GlassPalette,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let id = id.into();
    let label = label.into();
    let aria_label = aria_label.into();
    div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(aria_label)
        .aria_selected(active)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(if active {
            p.segment_active_bg
        } else {
            rgba(0x00000000)
        })
        .text_size(px(GlassType::BODY))
        .text_color(if active {
            p.text_primary
        } else {
            p.text_secondary
        })
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(p.row_hover_bg).text_color(p.text_primary)
            }
        })
        .active(|s| s.opacity(0.84))
        .cursor_pointer()
        .child(label)
}

/// Compact square/pill icon stepper button (`-`, `+`, `↵`, `×`, `↑`, `↓`) with press feedback.
pub fn glass_icon_btn(
    p: GlassPalette,
    id: impl Into<SharedString>,
    glyph: impl Into<SharedString>,
    aria_label: impl Into<SharedString>,
    kind: GlassBtnKind,
    enabled: bool,
) -> Stateful<Div> {
    let id = id.into();
    let glyph = glyph.into();
    let aria_label = aria_label.into();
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

    let base = div()
        .id(id.clone())
        .role(Role::Button)
        .accessibility_id(id)
        .aria_label(aria_label)
        .flex_shrink_0()
        .min_w(px(22.0))
        .h(px(22.0))
        .px_1()
        .rounded(px(GlassRadius::SM))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(GlassType::BODY))
        .text_color(text_col);

    if enabled {
        base.hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(|s| s.opacity(0.82))
            .cursor_pointer()
            .child(glyph)
    } else {
        base.child(glyph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_state_auto_dismiss_only_clears_matching_generation() {
        let mut toast = ToastState::default();
        assert_eq!(toast.text(), None);

        let g1 = toast.show("已复制 cURL", ToastTone::Success);
        assert_eq!(toast.text(), Some("已复制 cURL"));
        assert_eq!(toast.tone(), ToastTone::Success);

        // Superseded by a newer toast before timer 1 fires
        let g2 = toast.show("导出失败", ToastTone::Error);
        assert_ne!(g1, g2);
        assert_eq!(toast.text(), Some("导出失败"));
        assert_eq!(toast.tone(), ToastTone::Error);

        // Stale timer for g1 must NOT dismiss g2
        assert!(!toast.dismiss_if_current(g1));
        assert_eq!(toast.text(), Some("导出失败"));
        assert_eq!(toast.tone(), ToastTone::Error);

        // Matching timer g2 clears cleanly
        assert!(toast.dismiss_if_current(g2));
        assert_eq!(toast.text(), None);
        assert_eq!(toast.tone(), ToastTone::Info);

        // Repeating dismiss on already-cleared toast is a safe no-op
        assert!(!toast.dismiss_if_current(g2));
    }

    #[test]
    fn toast_state_clear_invalidates_pending_timer_generation() {
        let mut toast = ToastState::default();
        let g1 = toast.show("已取消固定", ToastTone::Info);
        toast.clear();
        assert_eq!(toast.text(), None);
        assert!(!toast.dismiss_if_current(g1));

        let g2 = toast.show("新提示", ToastTone::Warn);
        assert_ne!(g1, g2);
        assert!(!toast.dismiss_if_current(g1));
        assert_eq!(toast.text(), Some("新提示"));
        assert!(toast.dismiss_if_current(g2));
        assert_eq!(toast.text(), None);
    }
}
