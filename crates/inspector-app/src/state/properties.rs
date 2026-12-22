use super::session::decode_screenshot_image;
use super::{InspectorApp, PropertyEditorEntry};
use gpui::{AppContext as _, Context, Window};
use gpui_component::input::{InputEvent, InputState};
use inspector_protocol::{PropertyItem, PropertyValue};
use std::time::Duration;

impl InspectorApp {
    pub(super) fn rebuild_property_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prop_editors.clear();
        self.prop_editor_node_id = self.selected_node_id;

        let Some(node) = self.selected_node().cloned() else {
            return;
        };

        for prop in &node.properties {
            if !prop.editable {
                continue;
            }
            let key = prop.key.clone();
            let val_text = prop.value.display_text();
            let template = prop.value.clone();
            let input = cx.new(|cx| {
                let mut st = InputState::new(window, cx);
                st.set_value(val_text, window, cx);
                st
            });
            let key_for_cb = key.clone();
            let sub = cx.subscribe_in(&input, window, move |this, _state, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.commit_property_editor(&key_for_cb, window, cx);
                }
            });
            self.prop_editors.insert(
                key,
                PropertyEditorEntry {
                    value_template: template,
                    input,
                    _sub: sub,
                },
            );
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
            Ok(v) => v,
            Err(msg) => {
                self.status_text = format!("属性 {key} 格式无效: {msg}");
                cx.notify();
                return;
            }
        };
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
        let next_val = match &prop.value {
            PropertyValue::Int(v) => PropertyValue::Int(*v + delta.round() as i64),
            PropertyValue::Float(v) => PropertyValue::Float(((*v + delta) * 100.0).round() / 100.0),
            _ => return,
        };
        if let Some(entry) = self.prop_editors.get(&prop.key) {
            let txt = next_val.display_text();
            entry
                .input
                .update(cx, |inp, cx| inp.set_value(txt, window, cx));
        }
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
        let key_display = key.clone();
        let val_display = value.display_text();
        self.status_text = format!("正在热重载 {key_display} = {val_display} ...");
        cx.notify();

        let svg_renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            let _ = session.set_property(node_id, &key, value)?;
            // Wait briefly for Android layout/draw pass before grabbing fresh synchronized frame
            std::thread::sleep(Duration::from_millis(60));
            let (snap, png) = session.fetch_snapshot()?;
            let decoded = decode_screenshot_image(png, svg_renderer);
            Ok::<_, std::io::Error>((snap, decoded))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((snap, decoded)) => {
                        this.dirty_nodes.insert(node_id);
                        this.dirty_edits = !this.dirty_nodes.is_empty();
                        this.apply_snapshot(snap, decoded, window, cx);
                        this.status_text =
                            format!("热重载已生效（仅内存）: {key_display} = {val_display}");
                    }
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
        self.run_reset_task(Some(node_id), window, cx);
    }

    pub fn reset_all_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run_reset_task(None, window, cx);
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
            .map(PropertyValue::Float)
            .map_err(|_| "需要数字".to_string()),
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
    fn parses_color_and_numeric_edits() {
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
            parse_value_like(&PropertyValue::Float(1.0), "14.5").unwrap(),
            PropertyValue::Float(14.5)
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Int(0), "24").unwrap(),
            PropertyValue::Int(24)
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Bool(false), "TRUE").unwrap(),
            PropertyValue::Bool(true)
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Bool(true), "0").unwrap(),
            PropertyValue::Bool(false)
        );
        assert!(parse_value_like(&PropertyValue::Bool(true), "yes").is_err());
    }
}
