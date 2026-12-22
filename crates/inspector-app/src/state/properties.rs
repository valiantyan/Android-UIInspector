use super::session::decode_screenshot_image;
use super::{InspectorApp, PropertyEditorEntry};
use gpui::{AppContext as _, Context, Focusable, Window};
use gpui_component::input::{InputEvent, InputState};
use inspector_protocol::{PropertyItem, PropertyValue};
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl InspectorApp {
    /// Updates property editors in-place when staying on the same node so auto-refresh or
    /// property commit never destroys focused inputs or discards in-progress user typing.
    pub(super) fn rebuild_property_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let same_node = self.prop_editor_node_id == self.selected_node_id;
        if !same_node {
            self.prop_editors.clear();
            self.invalid_prop_keys.clear();
            self.prop_editor_node_id = self.selected_node_id;
        }

        let Some(node) = self.selected_node().cloned() else {
            self.prop_editors.clear();
            self.prop_editor_node_id = None;
            return;
        };

        let mut active_keys = HashSet::new();
        for prop in &node.properties {
            if !prop.editable {
                continue;
            }
            let key = prop.key.clone();
            active_keys.insert(key.clone());
            let val_text = prop.value.display_text();
            let template = prop.value.clone();

            if same_node && let Some(existing) = self.prop_editors.get_mut(&key) {
                existing.value_template = template;
                let prev_snapshot = existing.snapshot_text.clone();
                existing.snapshot_text = val_text.clone();
                let is_focused = existing.input.read(cx).focus_handle(cx).is_focused(window);
                if !is_focused {
                    let cur = existing.input.read(cx).value().to_string();
                    // Preserve uncommitted user typing across background auto-refreshes
                    let user_dirty = cur != prev_snapshot;
                    if !user_dirty && cur != val_text {
                        existing
                            .input
                            .update(cx, |inp, cx| inp.set_value(val_text, window, cx));
                    }
                }
                continue;
            }

            let input = cx.new(|cx| {
                let mut st = InputState::new(window, cx);
                st.set_value(val_text.clone(), window, cx);
                st
            });
            let key_for_cb = key.clone();
            let sub = cx.subscribe_in(
                &input,
                window,
                move |this, _state, ev, window, cx| match ev {
                    InputEvent::PressEnter { .. } => {
                        this.commit_property_editor(&key_for_cb, window, cx);
                    }
                    InputEvent::Change => {
                        this.invalid_prop_keys.remove(&key_for_cb);
                        cx.notify();
                    }
                    _ => {}
                },
            );
            self.prop_editors.insert(
                key,
                PropertyEditorEntry {
                    value_template: template,
                    snapshot_text: val_text,
                    input,
                    _sub: sub,
                },
            );
        }

        if same_node {
            self.prop_editors.retain(|k, _| active_keys.contains(k));
            self.invalid_prop_keys.retain(|k| active_keys.contains(k));
        }
    }

    pub fn revert_focused_property_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut target_key: Option<(String, String)> = None;
        for (k, entry) in &self.prop_editors {
            if entry.input.read(cx).focus_handle(cx).is_focused(window) {
                target_key = Some((k.clone(), entry.snapshot_text.clone()));
                break;
            }
        }
        if let Some((key, snapshot_text)) = target_key {
            if let Some(entry) = self.prop_editors.get(&key) {
                entry
                    .input
                    .update(cx, |inp, cx| inp.set_value(snapshot_text, window, cx));
            }
            self.invalid_prop_keys.remove(&key);
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn commit_property_editor(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        let Some(entry) = self.prop_editors.get(key) else {
            return;
        };
        let raw_text = entry.input.read(cx).value().trim().to_string();
        let parsed = match parse_value_like(&entry.value_template, &raw_text) {
            Ok(v) => clamp_property_value(key, v),
            Err(msg) => {
                self.invalid_prop_keys.insert(key.to_string());
                self.status_text = format!("属性 {key} 格式无效: {msg}");
                cx.notify();
                return;
            }
        };
        self.invalid_prop_keys.remove(key);
        self.apply_property_edit(node_id, key.to_string(), parsed, window, cx);
    }

    pub fn nudge_numeric_property(
        &mut self,
        prop: &PropertyItem,
        delta: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        // Read live editor text first so rapid consecutive clicks accumulate properly
        let base_val = self
            .prop_editors
            .get(&prop.key)
            .and_then(|e| {
                let raw = e.input.read(cx).value().trim().to_string();
                parse_value_like(&e.value_template, &raw).ok()
            })
            .unwrap_or_else(|| prop.value.clone());

        let raw_next = match base_val {
            PropertyValue::Int(v) => PropertyValue::Int(v + delta.round() as i64),
            PropertyValue::Float(v) => PropertyValue::Float(((v + delta) * 100.0).round() / 100.0),
            _ => return,
        };
        let next_val = clamp_property_value(&prop.key, raw_next);
        if let Some(entry) = self.prop_editors.get(&prop.key) {
            let txt = next_val.display_text();
            entry
                .input
                .update(cx, |inp, cx| inp.set_value(txt, window, cx));
        }
        self.invalid_prop_keys.remove(&prop.key);
        self.apply_property_edit(node_id, prop.key.clone(), next_val, window, cx);
    }

    pub fn apply_property_edit(
        &mut self,
        node_id: u64,
        key: String,
        value: PropertyValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            self.status_text = "目标进程已断开，无法热改属性".into();
            cx.notify();
            return;
        };
        let epoch = self.session_gen;
        let seq = self.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let seq_counter = self.edit_seq.clone();
        let key_display = key.clone();
        let val_display = value.display_text();
        self.status_text = format!("正在热重载 {key_display} = {val_display} ...");
        cx.notify();

        let svg_renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            // Skip stale edits superseded by newer rapid clicks before touching the RPC mutex
            let _ = session.set_property(node_id, &key, value)?;
            if seq_counter.load(Ordering::Acquire) != seq {
                return Ok::<_, std::io::Error>(None);
            }
            // Wait briefly for Android layout/draw pass before grabbing fresh synchronized frame
            std::thread::sleep(Duration::from_millis(60));
            if seq_counter.load(Ordering::Acquire) != seq {
                return Ok(None);
            }
            let (snap, png) = session.fetch_snapshot()?;
            let decoded = decode_screenshot_image(png, svg_renderer);
            Ok(Some((snap, decoded)))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok(Some((snap, decoded))) => {
                        if this.edit_seq.load(Ordering::Acquire) != seq {
                            return;
                        }
                        this.dirty_nodes.insert(node_id);
                        this.dirty_edits = !this.dirty_nodes.is_empty();
                        this.apply_snapshot(snap, decoded, window, cx);
                        this.status_text =
                            format!("热重载已生效（仅内存）: {key_display} = {val_display}");
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status_text = format!("热改失败 ({key_display}): {e}");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_reset_task(
        &mut self,
        target_node: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let epoch = self.session_gen;
        let svg_renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            let n = match target_node {
                Some(node_id) => session.reset_node(node_id)?,
                None => session.reset_all()?,
            };
            std::thread::sleep(Duration::from_millis(60));
            let (snap, png) = session.fetch_snapshot()?;
            let decoded = decode_screenshot_image(png, svg_renderer);
            Ok::<_, std::io::Error>((n, snap, decoded))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((n, snap, decoded)) => {
                        match target_node {
                            Some(node_id) => {
                                this.dirty_nodes.remove(&node_id);
                                this.dirty_edits = !this.dirty_nodes.is_empty();
                                this.status_text = format!("已还原当前节点 {n} 项热修改属性");
                            }
                            None => {
                                this.dirty_nodes.clear();
                                this.dirty_edits = false;
                                this.status_text = format!("已还原全部 {n} 项热修改属性");
                            }
                        }
                        this.apply_snapshot(snap, decoded, window, cx);
                    }
                    Err(e) => {
                        this.status_text = if target_node.is_some() {
                            format!("还原失败: {e}")
                        } else {
                            format!("还原全部失败: {e}")
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reset_selected_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node_id) = self.selected_node_id else {
            return;
        };
        if !self.dirty_nodes.contains(&node_id) {
            return;
        }
        self.run_reset_task(Some(node_id), window, cx);
    }

    pub fn reset_all_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty_edits {
            return;
        }
        self.run_reset_task(None, window, cx);
    }
}

fn clamp_property_value(key: &str, val: PropertyValue) -> PropertyValue {
    match (key, val) {
        ("alpha", PropertyValue::Float(v)) => PropertyValue::Float(v.clamp(0.0, 1.0)),
        ("text_size_sp", PropertyValue::Float(v)) => PropertyValue::Float(v.max(1.0)),
        ("scale_x" | "scale_y", PropertyValue::Float(v)) => PropertyValue::Float(v.max(0.0)),
        (
            "width" | "height" | "padding_left" | "padding_top" | "padding_right"
            | "padding_bottom",
            PropertyValue::Int(v),
        ) => PropertyValue::Int(v.max(0)),
        (_, other) => other,
    }
}

fn parse_value_like(template: &PropertyValue, raw: &str) -> Result<PropertyValue, String> {
    match template {
        PropertyValue::Int(_) => raw
            .parse::<i64>()
            .map(PropertyValue::Int)
            .map_err(|_| "需要整数".to_string()),
        PropertyValue::Float(_) => raw
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(PropertyValue::Float)
            .ok_or_else(|| "需要有限数字".to_string()),
        PropertyValue::Bool(_) => match raw.to_ascii_lowercase().as_str() {
            "true" | "1" => Ok(PropertyValue::Bool(true)),
            "false" | "0" => Ok(PropertyValue::Bool(false)),
            _ => Err("需要 true / false".to_string()),
        },
        PropertyValue::Color(_) => {
            let hex = raw.trim().trim_start_matches('#');
            if (hex.len() == 6 || hex.len() == 8) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                Ok(PropertyValue::Color(format!(
                    "#{}",
                    hex.to_ascii_uppercase()
                )))
            } else {
                Err("需要 #RRGGBB 或 #AARRGGBB".to_string())
            }
        }
        PropertyValue::String(_) => Ok(PropertyValue::String(raw.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_clamps_property_edits() {
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#FFFFFFFF".into()), "#1a2b3c").unwrap(),
            PropertyValue::Color("#1A2B3C".into())
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#FFFFFFFF".into()), "ff00aa11").unwrap(),
            PropertyValue::Color("#FF00AA11".into())
        );
        assert!(
            parse_value_like(&PropertyValue::Color("#FFFFFFFF".into()), "not-a-color").is_err()
        );
        assert_eq!(
            clamp_property_value("alpha", PropertyValue::Float(1.5)),
            PropertyValue::Float(1.0)
        );
        assert_eq!(
            clamp_property_value("alpha", PropertyValue::Float(-0.2)),
            PropertyValue::Float(0.0)
        );
        assert_eq!(
            clamp_property_value("width", PropertyValue::Int(-2)),
            PropertyValue::Int(0)
        );
        assert_eq!(
            clamp_property_value("text_size_sp", PropertyValue::Float(0.0)),
            PropertyValue::Float(1.0)
        );
    }
}
