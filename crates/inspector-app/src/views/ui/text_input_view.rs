use super::text_input::{TextBuffer, clamp_char_boundary};
use crate::views::theme::{GlassRadius, GlassType, current_theme_mode};
use gpui::{
    AccessibleAction, App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, GlobalElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, Pixels,
    Point, RenderOnce, Role, ShapedLine, SharedString, StatefulInteractiveElement, Style, Styled,
    Subscription, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, div, fill, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use std::ops::Range;

/// Events emitted by [`InputState`], matching the interaction contract across Launcher,
/// Workspace, Network, and ADB Command Center inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    Change,
    PressEnter { secondary: bool, shift: bool },
    Focus,
    Blur,
}

/// Native GPUI 0.3 single-line text input entity backed by [`EntityInputHandler`] for full
/// macOS Chinese Pinyin IME composition, UTF-8 safe selection, clipboard, and bounded undo/redo.
pub struct InputState {
    focus_handle: FocusHandle,
    _focus_sub: Subscription,
    _blur_sub: Subscription,
    buffer: TextBuffer,
    placeholder: SharedString,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_offset_x: Pixels,
    is_selecting: bool,
}

impl EventEmitter<InputEvent> for InputState {}

impl Focusable for InputState {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl InputState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let focus_sub = cx.on_focus(&focus_handle, window, |_this, _window, cx| {
            cx.emit(InputEvent::Focus);
            cx.notify();
        });
        let blur_sub = cx.on_blur(&focus_handle, window, |this, window, cx| {
            if this.buffer.on_blur() {
                window.notify_text_input_changed(&this.focus_handle);
            }
            this.is_selecting = false;
            cx.emit(InputEvent::Blur);
            cx.notify();
        });
        Self {
            focus_handle,
            _focus_sub: focus_sub,
            _blur_sub: blur_sub,
            buffer: TextBuffer::new(),
            placeholder: SharedString::default(),
            last_layout: None,
            last_bounds: None,
            scroll_offset_x: px(0.0),
            is_selecting: false,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn value(&self) -> &str {
        self.buffer.text()
    }

    pub fn placeholder_text(&self) -> &SharedString {
        &self.placeholder
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn set_value(
        &mut self,
        value: impl AsRef<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.set_text_programmatic(value.as_ref());
        self.scroll_offset_x = px(0.0);
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    pub fn clear_user(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.replace_all_user("") {
            self.scroll_offset_x = px(0.0);
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(InputEvent::Change);
            cx.notify();
        }
    }

    fn set_value_from_a11y(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.replace_all_user(value) {
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(InputEvent::Change);
            cx.notify();
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.buffer.text().is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return self.buffer.text().len();
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.buffer.text().len();
        }
        let local_x = position.x - bounds.left() + self.scroll_offset_x;
        let idx = line.closest_index_for_x(local_x.max(px(0.0)));
        clamp_char_boundary(self.buffer.text(), idx)
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        window.request_virtual_keyboard();
        self.is_selecting = true;
        let idx = self.index_for_mouse_position(ev.position);
        if ev.click_count >= 3 {
            self.buffer.select_all();
        } else if ev.click_count == 2 {
            let word = self.buffer.word_range_at(idx);
            self.buffer.move_to(word.start);
            self.buffer.select_to(word.end);
        } else if ev.modifiers.shift {
            self.buffer.select_to(idx);
        } else {
            self.buffer.move_to(idx);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            let idx = self.index_for_mouse_position(ev.position);
            self.buffer.select_to(idx);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let mut to_clipboard: Option<String> = None;
        let out = self.buffer.handle_key_command(
            key,
            mods.shift,
            mods.alt,
            mods.control,
            mods.platform,
            cfg!(target_os = "macos"),
            || cx.read_from_clipboard().and_then(|item| item.text()),
            |text| to_clipboard = Some(text),
        );
        if let Some(text) = to_clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if let Some((secondary, shift)) = out.press_enter {
            cx.emit(InputEvent::PressEnter { secondary, shift });
        }
        if out.changed {
            window.notify_text_input_changed(&self.focus_handle);
            cx.emit(InputEvent::Change);
            cx.notify();
        } else if out.selection_changed {
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        }
        if out.consumed {
            cx.stop_propagation();
        }
    }

    fn sync_scroll_offset(&mut self, cursor_x: Pixels, viewport_w: Pixels) {
        if viewport_w <= px(0.0) {
            return;
        }
        let pad = px(2.0);
        if cursor_x < self.scroll_offset_x {
            self.scroll_offset_x = cursor_x.max(px(0.0));
        } else if cursor_x + pad > self.scroll_offset_x + viewport_w {
            self.scroll_offset_x = (cursor_x + pad - viewport_w).max(px(0.0));
        }
        let text_w = self
            .last_layout
            .as_ref()
            .map(|l| l.width)
            .unwrap_or(px(0.0));
        let max_scroll = (text_w + pad - viewport_w).max(px(0.0));
        if self.scroll_offset_x > max_scroll {
            self.scroll_offset_x = max_scroll;
        }
    }
}

impl EntityInputHandler for InputState {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (adj, text) = self.buffer.text_for_range_utf16(range_utf16);
        adjusted_range.replace(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (range, reversed) = self.buffer.selected_range_utf16();
        Some(UTF16Selection { range, reversed })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.buffer.set_selected_range_utf16(range_utf16);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.buffer.text_length_utf16())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.buffer.marked_range_utf16()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.unmark_text() {
            window.notify_text_input_changed(&self.focus_handle);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Ignore raw newline commits in single-line inputs when triggered as stray control text.
        if text == "\n" || text == "\r" || text == "\r\n" {
            return;
        }
        let changed = self.buffer.replace_text_utf16(range_utf16, text);
        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(InputEvent::Change);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let changed =
            self.buffer
                .replace_and_mark_utf16(range_utf16, new_text, new_selected_range_utf16);
        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(InputEvent::Change);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        let range = self.buffer.range_from_utf16(&range_utf16);
        let x0 = if self.buffer.text().is_empty() {
            px(0.0)
        } else {
            last_layout.x_for_index(range.start) - self.scroll_offset_x
        };
        let x1 = if self.buffer.text().is_empty() {
            px(0.0)
        } else {
            last_layout.x_for_index(range.end) - self.scroll_offset_x
        };
        Some(Bounds::from_corners(
            point(bounds.left() + x0, bounds.top()),
            point(bounds.left() + x1, bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&point)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text.as_ref() != self.buffer.text() {
            return None;
        }
        let utf8_idx = clamp_char_boundary(
            self.buffer.text(),
            last_layout.closest_index_for_x((line_point.x + self.scroll_offset_x).max(px(0.0))),
        );
        Some(self.buffer.offset_to_utf16(utf8_idx))
    }
}

struct TextInputElement {
    state: Entity<InputState>,
}

struct TextInputPrepaint {
    line: ShapedLine,
    scroll_x: Pixels,
    cursor_quad: Option<PaintQuad>,
    selection_quad: Option<PaintQuad>,
}

impl Element for TextInputElement {
    type RequestLayoutState = ();
    type PrepaintState = TextInputPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let p = current_theme_mode(cx).palette();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());

        let (content_str, placeholder, selected_range, cursor, marked_range) = {
            let st = self.state.read(cx);
            (
                SharedString::from(st.buffer.text().to_string()),
                st.placeholder.clone(),
                st.buffer.selected_range(),
                st.buffer.cursor_offset(),
                st.buffer.marked_range(),
            )
        };

        let is_empty = content_str.is_empty();
        let (display_text, text_color) = if is_empty {
            (placeholder, p.text_tertiary.into())
        } else {
            (content_str, style.color)
        };

        let base_run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let runs: Vec<TextRun> = if !is_empty
            && let Some(marked) = marked_range
            && marked.end <= display_text.len()
        {
            [
                TextRun {
                    len: marked.start,
                    ..base_run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(p.accent.into()),
                        thickness: px(1.5),
                        wavy: false,
                    }),
                    ..base_run.clone()
                },
                TextRun {
                    len: display_text.len() - marked.end,
                    ..base_run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        } else if display_text.is_empty() {
            Vec::new()
        } else {
            vec![base_run]
        };

        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let cursor_x = if is_empty {
            px(0.0)
        } else {
            line.x_for_index(cursor)
        };

        let scroll_x = self.state.update(cx, |st, _| {
            st.sync_scroll_offset(cursor_x, bounds.size.width);
            st.scroll_offset_x
        });

        let (selection_quad, cursor_quad) = if is_empty || selected_range.is_empty() {
            let cx_pos = bounds.left() + cursor_x - scroll_x;
            let caret = fill(
                Bounds::new(
                    point(cx_pos, bounds.top() + px(1.0)),
                    size(px(1.5), (bounds.size.height - px(2.0)).max(px(10.0))),
                ),
                p.accent,
            );
            (None, Some(caret))
        } else {
            let x0 = bounds.left() + line.x_for_index(selected_range.start) - scroll_x;
            let x1 = bounds.left() + line.x_for_index(selected_range.end) - scroll_x;
            let sel = fill(
                Bounds::from_corners(
                    point(x0.max(bounds.left()), bounds.top()),
                    point(x1.min(bounds.right()), bounds.bottom()),
                ),
                p.accent_soft_bg,
            );
            (Some(sel), None)
        };

        TextInputPrepaint {
            line,
            scroll_x,
            cursor_quad,
            selection_quad,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.state.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.state.clone()),
            cx,
        );

        let line = std::mem::take(&mut prepaint.line);
        let scroll_x = prepaint.scroll_x;
        let selection_quad = prepaint.selection_quad.take();
        let cursor_quad = prepaint.cursor_quad.take();

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(sel) = selection_quad {
                window.paint_quad(sel);
            }
            let origin = point(bounds.left() - scroll_x, bounds.top());
            let _ = line.paint(
                origin,
                window.line_height(),
                TextAlign::Left,
                None,
                window,
                cx,
            );
            if focus_handle.is_focused(window)
                && let Some(caret) = cursor_quad
            {
                window.paint_quad(caret);
            }
        });

        self.state.update(cx, |st, _| {
            st.last_layout = Some(line);
            st.last_bounds = Some(bounds);
        });
    }
}

/// Native single-line input element wrapping [`Entity<InputState>`] with Liquid Glass styling,
/// `.small()` density, optional `.cleanable(true)` clear trigger, and AccessKit `Role::TextInput`.
#[derive(IntoElement)]
pub struct Input {
    state: Entity<InputState>,
    small: bool,
    cleanable: bool,
}

impl Input {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            small: false,
            cleanable: false,
        }
    }

    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn cleanable(mut self, cleanable: bool) -> Self {
        self.cleanable = cleanable;
        self
    }
}

impl RenderOnce for Input {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = current_theme_mode(cx).palette();
        let (focus_handle, value, placeholder) = {
            let st = self.state.read(cx);
            (
                st.focus_handle.clone(),
                SharedString::from(st.buffer.text().to_string()),
                st.placeholder.clone(),
            )
        };
        let focused = focus_handle.is_focused(window);
        let has_value = !value.is_empty();
        let height = if self.small { px(24.0) } else { px(30.0) };
        let line_h = if self.small { px(18.0) } else { px(20.0) };

        let state_down = self.state.clone();
        let state_up = self.state.clone();
        let state_up_out = self.state.clone();
        let state_move = self.state.clone();
        let state_key = self.state.clone();
        let state_a11y_focus = self.state.clone();
        let state_a11y_set = self.state.clone();
        let state_clear = self.state.clone();
        let entity_id = self.state.entity_id();

        let clear_btn = (self.cleanable && has_value).then(|| {
            div()
                .id(("aui-input-clear", entity_id))
                .role(Role::Button)
                .aria_label("清除输入")
                .flex_shrink_0()
                .w(px(16.0))
                .h(px(16.0))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(GlassType::CAPTION))
                .text_color(p.text_tertiary)
                .hover(move |s| s.bg(p.row_hover_bg).text_color(p.text_primary))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    state_clear.update(cx, |st, cx| {
                        st.clear_user(window, cx);
                        st.focus(window, cx);
                    });
                })
                .child("×")
        });

        div()
            .id(("aui-text-input", entity_id))
            .role(Role::TextInput)
            .aria_value(value)
            .when(!placeholder.is_empty(), |el| {
                el.aria_placeholder(placeholder.clone())
                    .aria_label(placeholder)
            })
            .on_a11y_action(AccessibleAction::Focus, move |_, window, cx| {
                state_a11y_focus.update(cx, |st, cx| st.focus(window, cx));
            })
            .on_a11y_action(AccessibleAction::SetValue, move |data, window, cx| {
                if let Some(gpui::accesskit::ActionData::Value(val)) = data {
                    state_a11y_set.update(cx, |st, cx| st.set_value_from_a11y(val, window, cx));
                }
            })
            .track_focus(&focus_handle)
            .key_context("AuiTextInput")
            .w_full()
            .h(height)
            .px_2()
            .rounded(px(GlassRadius::MD))
            .bg(p.input_bg)
            .border_1()
            .border_color(if focused { p.accent } else { p.border_hairline })
            .hover(move |s| {
                if focused {
                    s
                } else {
                    s.border_color(p.border_strong)
                }
            })
            .flex()
            .items_center()
            .gap_1()
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .text_size(px(GlassType::BODY))
            .line_height(line_h)
            .text_color(p.text_primary)
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                state_down.update(cx, |st, cx| st.on_mouse_down(ev, window, cx));
            })
            .on_mouse_up(MouseButton::Left, move |ev, window, cx| {
                state_up.update(cx, |st, cx| st.on_mouse_up(ev, window, cx));
            })
            .on_mouse_up_out(MouseButton::Left, move |ev, window, cx| {
                state_up_out.update(cx, |st, cx| st.on_mouse_up(ev, window, cx));
            })
            .on_mouse_move(move |ev, window, cx| {
                state_move.update(cx, |st, cx| st.on_mouse_move(ev, window, cx));
            })
            .on_key_down(move |ev, window, cx| {
                state_key.update(cx, |st, cx| st.handle_key_down(ev, window, cx));
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .child(TextInputElement { state: self.state }),
            )
            .children(clear_btn)
    }
}
