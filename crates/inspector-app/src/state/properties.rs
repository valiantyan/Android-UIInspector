use super::optimistic::OPTIMISTIC_TAIL_SYNC_DEBOUNCE;
use super::screenshot::{ScreenshotApplyResult, apply_screenshot_update};
use super::snapshot::{
    fetch_snapshot_tree_only, fetch_snapshot_with_selected_props, set_property_and_sync_prepared,
};
use super::{ActivePropertyEditor, EditDiffRecord, InspectorApp, PanelMask, StatusLevel};
use gpui::{AppContext as _, Context, Focusable, Window};
use gpui_component::input::{InputEvent, InputState};
use inspector_protocol::{PropertyItem, PropertyValue, Snapshot};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub(crate) fn resolve_property_edit_origin(
    snap: Option<&Snapshot>,
    prop_cache: &HashMap<u64, Vec<PropertyItem>>,
    node_id: u64,
    key: &str,
) -> Option<(String, PropertyValue)> {
    let node = snap?.get_node(node_id)?;
    let label = node
        .res_id_name()
        .map(|id| format!("{} @id/{id}", node.simple_name()))
        .unwrap_or_else(|| node.simple_name().to_string());
    if let Some(prop) = node.properties().iter().find(|p| p.key == key) {
        return Some((label, prop.value.clone()));
    }
    if let Some(cached) = prop_cache.get(&node_id)
        && let Some(prop) = cached.iter().find(|p| p.key == key)
    {
        return Some((label, prop.value.clone()));
    }
    // Unselected skeleton nodes omit `properties`; synthesize visibility baseline from `node.visible()`
    // so Hit Stack quick-hide always lands in the Diff Drawer and supports single-property restore.
    if key == "visibility" {
        let orig = if node.visible() {
            "VISIBLE"
        } else {
            "INVISIBLE"
        };
        return Some((label, PropertyValue::String(orig.to_string())));
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn record_successful_property_edit(
    edit_diffs: &mut HashMap<(u64, String), EditDiffRecord>,
    edit_diff_seqs: &mut HashMap<(u64, String), u64>,
    dirty_nodes: &mut Arc<HashSet<u64>>,
    node_id: u64,
    key: String,
    orig_val: Option<(String, PropertyValue)>,
    new_val: PropertyValue,
    seq: u64,
) {
    Arc::make_mut(dirty_nodes).insert(node_id);
    if let Some((node_label, orig)) = orig_val {
        let map_key = (node_id, key.clone());
        let prev_seq = edit_diff_seqs.get(&map_key).copied().unwrap_or(0);
        let entry = edit_diffs.entry(map_key.clone()).or_insert(EditDiffRecord {
            node_id,
            node_label,
            key,
            original_raw: orig,
            current_raw: new_val.clone(),
        });
        if seq >= prev_seq {
            entry.current_raw = new_val;
            edit_diff_seqs.insert(map_key, seq);
        }
    }
}

pub(crate) fn remove_reset_property_diff(
    edit_diffs: &mut HashMap<(u64, String), EditDiffRecord>,
    edit_diff_seqs: &mut HashMap<(u64, String), u64>,
    node_id: u64,
    key: &str,
) {
    edit_diffs.remove(&(node_id, key.to_string()));
    edit_diff_seqs.remove(&(node_id, key.to_string()));
    // Mirror PropertyMutator.canonicalKey: width/width_mode and height/height_mode share one baseline.
    let paired = match key {
        "width" => Some("width_mode"),
        "width_mode" => Some("width"),
        "height" => Some("height_mode"),
        "height_mode" => Some("height"),
        _ => None,
    };
    if let Some(other) = paired {
        edit_diffs.remove(&(node_id, other.to_string()));
        edit_diff_seqs.remove(&(node_id, other.to_string()));
    }
}

use super::property_format::{clamp_property_value, parse_editor_value};
pub use super::property_format::{
    format_diff_as_compose, format_diff_as_xml, format_editor_value, is_pixel_dimension_key,
};
#[cfg(test)]
use super::property_format::{parse_value_like, xml_attr_for};

impl InspectorApp {
    /// Click-to-Edit: lazily allocates AT MOST ONE `InputState` entity only when the user clicks
    /// an editable property's value pill. Switching nodes keeps 0 `InputState` entities allocated.
    pub fn activate_property_editor(
        &mut self,
        node_id: u64,
        prop: &PropertyItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !prop.editable {
            return;
        }
        if let Some(existing) = &self.selection.active_prop_editor
            && existing.node_id == node_id
            && existing.key == prop.key
        {
            existing.input.update(cx, |inp, cx| inp.focus(window, cx));
            return;
        }

        let density = self
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let effective_val = self
            .edits
            .pending_prop_values
            .get(&(node_id, prop.key.clone()))
            .unwrap_or(&prop.value);
        let val_text = format_editor_value(
            &prop.key,
            effective_val,
            density,
            self.selection.use_dp_unit,
        );
        let key = prop.key.clone();
        let template = prop.value.clone();

        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx);
            st.set_value(val_text.clone(), window, cx);
            st
        });
        input.update(cx, |inp, cx| inp.focus(window, cx));

        let key_for_cb = key.clone();
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, state, ev, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    this.commit_property_editor(&key_for_cb, window, cx);
                }
                InputEvent::Blur => {
                    let is_same = this
                        .selection
                        .active_prop_editor
                        .as_ref()
                        .is_some_and(|e| e.node_id == node_id && e.key == key_for_cb);
                    if !is_same {
                        return;
                    }
                    let cur = state.read(cx).value().trim().to_string();
                    let snap_val = this
                        .selection
                        .active_prop_editor
                        .as_ref()
                        .map(|e| e.snapshot_text.trim().to_string());
                    if snap_val.as_deref() != Some(cur.as_str()) {
                        this.commit_property_editor(&key_for_cb, window, cx);
                    } else {
                        this.deactivate_property_editor(cx);
                    }
                }
                InputEvent::Change => {
                    this.edits.invalid_prop_keys.remove(&key_for_cb);
                    this.notify_panels(PanelMask::PROPERTY, cx);
                }
                _ => {}
            },
        );

        self.edits.invalid_prop_keys.remove(&key);
        self.selection.active_prop_editor = Some(ActivePropertyEditor {
            node_id,
            key: key.clone(),
            value_template: template,
            snapshot_text: val_text,
            input,
            _sub: sub,
        });
        self.selection.click_to_edit_slot.activate(node_id, key);
        self.notify_panels(PanelMask::PROPERTY, cx);
    }

    pub fn deactivate_property_editor(&mut self, cx: &mut Context<Self>) {
        if self.selection.active_prop_editor.is_some() {
            self.selection.active_prop_editor = None;
            self.selection.click_to_edit_slot.deactivate();
            self.notify_panels(PanelMask::PROPERTY, cx);
        }
    }

    /// Synchronizes the single active Click-to-Edit slot (if any) after a snapshot refresh or
    /// dp/px unit toggle without allocating new `InputState` entities for idle properties.
    pub(crate) fn sync_active_property_editor_after_snapshot(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selected_id) = self.selection.selected_node_id else {
            self.selection.active_prop_editor = None;
            self.selection.click_to_edit_slot.deactivate();
            self.edits.invalid_prop_keys.clear();
            return;
        };
        let should_drop = self
            .selection
            .active_prop_editor
            .as_ref()
            .is_some_and(|e| e.node_id != selected_id);
        if should_drop {
            self.selection.active_prop_editor = None;
            self.selection
                .click_to_edit_slot
                .on_node_selected(Some(selected_id));
            self.edits.invalid_prop_keys.clear();
            return;
        }
        let Some(active_key) = self
            .selection
            .active_prop_editor
            .as_ref()
            .map(|e| e.key.clone())
        else {
            return;
        };
        let Some(prop) = self
            .selected_node()
            .and_then(|n| {
                n.properties()
                    .iter()
                    .find(|p| p.key == active_key && p.editable)
            })
            .cloned()
        else {
            self.selection.active_prop_editor = None;
            self.selection.click_to_edit_slot.deactivate();
            return;
        };

        let density = self
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let val_text =
            format_editor_value(&prop.key, &prop.value, density, self.selection.use_dp_unit);
        if let Some(existing) = self.selection.active_prop_editor.as_mut() {
            existing.value_template = prop.value;
            let prev_snapshot = existing.snapshot_text.clone();
            existing.snapshot_text = val_text.clone();
            let is_focused = existing.input.read(cx).focus_handle(cx).is_focused(window);
            if !is_focused {
                let cur = existing.input.read(cx).value().to_string();
                let user_dirty = cur != prev_snapshot;
                if !user_dirty && cur != val_text {
                    existing
                        .input
                        .update(cx, |inp, cx| inp.set_value(val_text, window, cx));
                }
            }
        }
    }

    pub fn revert_focused_property_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(active) = self.selection.active_prop_editor.take() else {
            return false;
        };
        self.selection.click_to_edit_slot.deactivate();
        self.edits.invalid_prop_keys.remove(&active.key);
        self.root_focus_handle.focus(window, cx);
        self.notify_panels(PanelMask::PROPERTY, cx);
        true
    }

    pub fn commit_property_editor(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selection.selected_node_id else {
            return;
        };
        let is_active_key = self
            .selection
            .active_prop_editor
            .as_ref()
            .is_some_and(|e| e.node_id == node_id && e.key == key);
        if !is_active_key {
            if let Some(prop) = self
                .selected_node()
                .and_then(|n| n.properties().iter().find(|p| p.key == key && p.editable))
                .cloned()
            {
                self.activate_property_editor(node_id, &prop, window, cx);
            }
            return;
        }
        let Some(entry) = self.selection.active_prop_editor.as_ref() else {
            return;
        };
        let density = self
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let raw_text = entry.input.read(cx).value().trim().to_string();
        let parsed = match parse_editor_value(
            key,
            &entry.value_template,
            &raw_text,
            density,
            self.selection.use_dp_unit,
        ) {
            Ok(v) => clamp_property_value(key, v),
            Err(msg) => {
                self.edits.invalid_prop_keys.insert(key.to_string());
                self.set_status(StatusLevel::Error, format!("属性 {key} 格式无效: {msg}"));
                self.notify_panels(PanelMask::PROPERTY | PanelMask::STATUS, cx);
                return;
            }
        };
        self.edits.invalid_prop_keys.remove(key);
        self.selection.active_prop_editor = None;
        self.selection.click_to_edit_slot.deactivate();
        self.root_focus_handle.focus(window, cx);
        self.edits
            .pending_prop_values
            .insert((node_id, key.to_string()), parsed.clone());
        self.apply_property_edit(node_id, key.to_string(), parsed, window, cx);
    }

    pub fn nudge_numeric_property(
        &mut self,
        prop: &PropertyItem,
        delta: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node_id) = self.selection.selected_node_id else {
            return;
        };
        let density = self
            .snapshot
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let scale_px = if self.selection.use_dp_unit && is_pixel_dimension_key(&prop.key) {
            density as f64
        } else {
            1.0
        };
        // Read active editor first, then optimistic pending nudge value, else snapshot baseline
        let base_val = self
            .selection
            .active_prop_editor
            .as_ref()
            .filter(|e| e.node_id == node_id && e.key == prop.key)
            .and_then(|e| {
                let raw = e.input.read(cx).value().trim().to_string();
                parse_editor_value(
                    &prop.key,
                    &e.value_template,
                    &raw,
                    density,
                    self.selection.use_dp_unit,
                )
                .ok()
            })
            .or_else(|| {
                self.edits
                    .pending_prop_values
                    .get(&(node_id, prop.key.clone()))
                    .cloned()
            })
            .unwrap_or_else(|| prop.value.clone());

        let px_delta = delta * scale_px;
        let raw_next = match base_val {
            PropertyValue::Int(v) => PropertyValue::Int(v + px_delta.round() as i64),
            PropertyValue::Float(v) => {
                PropertyValue::Float(((v + px_delta) * 100.0).round() / 100.0)
            }
            _ => return,
        };
        let next_val = clamp_property_value(&prop.key, raw_next);
        self.edits
            .pending_prop_values
            .insert((node_id, prop.key.clone()), next_val.clone());
        if let Some(entry) = self
            .selection
            .active_prop_editor
            .as_mut()
            .filter(|e| e.node_id == node_id && e.key == prop.key)
        {
            let txt =
                format_editor_value(&prop.key, &next_val, density, self.selection.use_dp_unit);
            entry.snapshot_text = txt.clone();
            entry
                .input
                .update(cx, |inp, cx| inp.set_value(txt, window, cx));
        }
        self.edits.invalid_prop_keys.remove(&prop.key);
        self.apply_property_edit(node_id, prop.key.clone(), next_val, window, cx);
    }

    pub(crate) fn sync_optimistic_overlay_entity(&self, cx: &mut Context<Self>) {
        let predictions = self.edits.optimistic_tracker.build_predictions();
        self.optimistic_overlay_state.update(cx, |st, cx| {
            if st.predictions != predictions {
                st.predictions = predictions;
                st.version = st.version.wrapping_add(1);
                cx.notify();
            }
        });
    }

    pub(crate) fn clear_all_optimistic_overlays(&mut self, cx: &mut Context<Self>) {
        self.edits.tail_sync_gen = self.edits.tail_sync_gen.wrapping_add(1);
        self.edits.optimistic_tracker.clear_all();
        self.sync_optimistic_overlay_entity(cx);
    }

    pub fn toggle_optimistic_rendering(&mut self, cx: &mut Context<Self>) {
        self.edits.optimistic_rendering = !self.edits.optimistic_rendering;
        self.config.source_config.optimistic_rendering = self.edits.optimistic_rendering;
        if !self.edits.optimistic_rendering {
            self.clear_all_optimistic_overlays(cx);
        }
        self.save_source_config(cx);
        self.set_status(
            StatusLevel::Info,
            if self.edits.optimistic_rendering {
                "已开启 <1ms 乐观预览叠加层（停手 100ms 脏矩形校准）"
            } else {
                "已切换为同步校准模式（每次热改直接等待端侧同步）"
            },
        );
        self.notify_panels(PanelMask::CANVAS | PanelMask::STATUS, cx);
    }

    fn schedule_optimistic_tail_sync(
        &mut self,
        node_id: u64,
        calibrated_seq: u64,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edits.tail_sync_gen = self.edits.tail_sync_gen.wrapping_add(1);
        let my_gen = self.edits.tail_sync_gen;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(OPTIMISTIC_TAIL_SYNC_DEBOUNCE)
                .await;
            let req_ctx = this
                .update(cx, |this, _| {
                    if this.session.session_gen != epoch || this.edits.tail_sync_gen != my_gen {
                        return None;
                    }
                    let session = this.session.session.clone()?;
                    let dirty_rect = this
                        .edits
                        .optimistic_tracker
                        .dirty_union_rect(node_id, this.snapshot.snapshot.as_deref());
                    let existing_surface = this.snapshot.screenshot.clone();
                    Some((session, dirty_rect, existing_surface))
                })
                .ok()
                .flatten();
            let Some((session, dirty_rect, existing_surface)) = req_ctx else {
                return;
            };

            let calib_task = cx.background_executor().spawn(async move {
                let prepared = fetch_snapshot_tree_only(&session, Some(node_id))?;
                let shot_res = session
                    .fetch_dirty_screenshot(node_id, dirty_rect, true)
                    .ok()
                    .map(|u| apply_screenshot_update(existing_surface.as_deref(), u));
                Ok::<_, std::io::Error>((prepared, shot_res))
            });

            let res = calib_task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch || this.edits.tail_sync_gen != my_gen {
                    return;
                }
                if let Ok((prepared, shot_res)) = res {
                    let keep_newer_pending =
                        this.edits.edit_seq.load(Ordering::Acquire) > calibrated_seq;
                    let saved_pending = if keep_newer_pending {
                        this.edits.pending_prop_values.clone()
                    } else {
                        HashMap::new()
                    };
                    this.apply_prepared_snapshot(prepared, window, cx);
                    if keep_newer_pending {
                        this.edits.pending_prop_values = saved_pending;
                    }
                    if let Some(ScreenshotApplyResult::Replace(Some(surf))) = shot_res {
                        this.replace_screenshot_surface(Some(surf), window, cx);
                    }
                    if this
                        .edits
                        .optimistic_tracker
                        .clear_calibrated_up_to(calibrated_seq)
                    {
                        this.sync_optimistic_overlay_entity(cx);
                    }
                    this.notify_panels(
                        PanelMask::CANVAS | PanelMask::PROPERTY | PanelMask::TREE,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn apply_property_edit(
        &mut self,
        node_id: u64,
        key: String,
        value: PropertyValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.session.clone() else {
            self.set_status(StatusLevel::Error, "目标进程已断开，无法热改属性");
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        let orig_val = resolve_property_edit_origin(
            self.snapshot.snapshot.as_deref(),
            &self.snapshot.prop_cache,
            node_id,
            &key,
        );
        let prev_pending_val = self
            .edits
            .pending_prop_values
            .get(&(node_id, key.clone()))
            .cloned();
        let value_for_diff = value.clone();
        let key_for_diff = key.clone();
        let epoch = self.session.session_gen;
        let seq = self.edits.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let seq_counter = self.edits.edit_seq.clone();
        let key_display = key.clone();
        let val_display = value.display_text();

        // Fast `< 1 ms` optimistic rendering path on Wire v2 (1-click fallback to sync calibration)
        let use_optimistic = self.edits.optimistic_rendering && session.is_wire_v2();
        if use_optimistic {
            if let Some(node) = self
                .snapshot
                .snapshot
                .as_ref()
                .and_then(|s| s.get_node(node_id))
            {
                let base_bounds = node.bounds();
                let props = node.properties();
                self.edits.optimistic_tracker.record_edit(
                    node_id,
                    base_bounds,
                    props,
                    key.clone(),
                    value.clone(),
                    prev_pending_val,
                    seq,
                );
                self.sync_optimistic_overlay_entity(cx);
            }
            self.edits
                .pending_prop_values
                .insert((node_id, key.clone()), value.clone());
            self.set_status(
                StatusLevel::Info,
                format!("⚡ 乐观预览 {key_display} = {val_display} ..."),
            );
            self.notify_panels(PanelMask::PROPERTY | PanelMask::STATUS, cx);

            let task = cx.background_executor().spawn(async move {
                session.set_property_with_frame_wait(node_id, &key, value, false)
            });

            cx.spawn_in(window, async move |this, cx| {
                let res = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.session.session_gen != epoch {
                        return;
                    }
                    match res {
                        Ok(_maybe_node) => {
                            record_successful_property_edit(
                                &mut this.edits.edit_diffs,
                                &mut this.edits.edit_diff_seqs,
                                &mut this.edits.dirty_nodes,
                                node_id,
                                key_for_diff,
                                orig_val,
                                value_for_diff,
                                seq,
                            );
                            this.edits.dirty_edits = !this.edits.dirty_nodes.is_empty();
                            this.set_status(
                                StatusLevel::Success,
                                format!("热重载已生效（仅内存）: {key_display} = {val_display}"),
                            );
                            this.schedule_optimistic_tail_sync(node_id, seq, epoch, window, cx);
                            this.notify_panels(
                                PanelMask::TOOLBAR | PanelMask::PROPERTY | PanelMask::STATUS,
                                cx,
                            );
                        }
                        Err(e) => {
                            // Precise rollback by `edit_seq`: never clobbers a newer rapid click!
                            if let Some(prev_val) = this
                                .edits
                                .optimistic_tracker
                                .rollback_failed_edit(node_id, &key_display, seq)
                            {
                                match prev_val {
                                    Some(pv) => {
                                        this.edits
                                            .pending_prop_values
                                            .insert((node_id, key_display.clone()), pv);
                                    }
                                    None => {
                                        this.edits
                                            .pending_prop_values
                                            .remove(&(node_id, key_display.clone()));
                                    }
                                }
                                this.sync_optimistic_overlay_entity(cx);
                            }
                            this.set_status(
                                StatusLevel::Error,
                                format!("热改失败 ({key_display}): {e}"),
                            );
                            this.notify_panels(
                                PanelMask::CANVAS | PanelMask::PROPERTY | PanelMask::STATUS,
                                cx,
                            );
                        }
                    }
                });
            })
            .detach();
            return;
        }

        self.set_status(
            StatusLevel::Info,
            format!("正在热重载 {key_display} = {val_display} ..."),
        );
        self.notify_panels(PanelMask::PROPERTY | PanelMask::STATUS, cx);

        let task = cx.background_executor().spawn(async move {
            if session.is_wire_v2() {
                if seq_counter.load(Ordering::Acquire) != seq {
                    let _ = session.set_property_with_frame_wait(node_id, &key, value, false)?;
                    return Ok::<_, std::io::Error>(None);
                }
                let prepared =
                    set_property_and_sync_prepared(&session, node_id, &key, value, true, true)?;
                return Ok(Some(prepared));
            }
            let _ = session.set_property(node_id, &key, value)?;
            if seq_counter.load(Ordering::Acquire) != seq {
                return Ok::<_, std::io::Error>(None);
            }
            let prepared = fetch_snapshot_with_selected_props(&session, Some(node_id))?;
            Ok(Some(prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                match res {
                    Ok(maybe_prepared) => {
                        record_successful_property_edit(
                            &mut this.edits.edit_diffs,
                            &mut this.edits.edit_diff_seqs,
                            &mut this.edits.dirty_nodes,
                            node_id,
                            key_for_diff,
                            orig_val,
                            value_for_diff,
                            seq,
                        );
                        this.edits.dirty_edits = !this.edits.dirty_nodes.is_empty();
                        if let Some(prepared) = maybe_prepared
                            && this.edits.edit_seq.load(Ordering::Acquire) == seq
                        {
                            this.apply_prepared_snapshot(prepared, window, cx);
                            this.set_status(
                                StatusLevel::Success,
                                format!("热重载已生效（仅内存）: {key_display} = {val_display}"),
                            );
                        }
                    }
                    Err(e) => {
                        this.edits
                            .pending_prop_values
                            .remove(&(node_id, key_display.clone()));
                        this.set_status(
                            StatusLevel::Error,
                            format!("热改失败 ({key_display}): {e}"),
                        );
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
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
        let Some(session) = self.session.session.clone() else {
            return;
        };
        let epoch = self.session.session_gen;
        let seq = self.edits.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        match target_node {
            Some(nid) => {
                self.edits.tail_sync_gen = self.edits.tail_sync_gen.wrapping_add(1);
                self.edits.optimistic_tracker.clear_node(nid);
                self.sync_optimistic_overlay_entity(cx);
            }
            None => {
                self.clear_all_optimistic_overlays(cx);
            }
        }
        let preferred_node = target_node.or(self.selection.selected_node_id);
        let task = cx.background_executor().spawn(async move {
            let n = match target_node {
                Some(node_id) => session.reset_node(node_id)?,
                None => session.reset_all()?,
            };
            let prepared = fetch_snapshot_with_selected_props(&session, preferred_node)?;
            Ok::<_, std::io::Error>((n, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((n, prepared)) => {
                        match target_node {
                            Some(node_id) => {
                                Arc::make_mut(&mut this.edits.dirty_nodes).remove(&node_id);
                                this.edits.edit_diffs.retain(|(nid, _), _| *nid != node_id);
                                this.edits
                                    .edit_diff_seqs
                                    .retain(|(nid, _), _| *nid != node_id);
                                this.edits
                                    .pending_prop_values
                                    .retain(|(nid, _), _| *nid != node_id);
                                this.edits.dirty_edits = !this.edits.dirty_nodes.is_empty();
                                this.set_status(
                                    StatusLevel::Success,
                                    format!("已还原当前节点 {n} 项热修改属性"),
                                );
                            }
                            None => {
                                Arc::make_mut(&mut this.edits.dirty_nodes).clear();
                                this.edits.edit_diffs.clear();
                                this.edits.edit_diff_seqs.clear();
                                this.edits.pending_prop_values.clear();
                                this.edits.show_diff_drawer = false;
                                this.edits.dirty_edits = false;
                                this.set_status(
                                    StatusLevel::Success,
                                    format!("已还原全部 {n} 项热修改属性"),
                                );
                            }
                        }
                        if this.edits.edit_seq.load(Ordering::Acquire) == seq {
                            this.apply_prepared_snapshot(prepared, window, cx);
                        }
                    }
                    Err(e) => {
                        let msg = if target_node.is_some() {
                            format!("还原失败: {e}")
                        } else {
                            format!("还原全部失败: {e}")
                        };
                        this.set_status(StatusLevel::Error, msg);
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }

    pub fn reset_selected_node(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node_id) = self.selection.selected_node_id else {
            return;
        };
        if !self.edits.dirty_nodes.contains(&node_id) {
            return;
        }
        self.run_reset_task(Some(node_id), window, cx);
    }

    pub fn reset_single_property(
        &mut self,
        node_id: u64,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.session.clone() else {
            self.set_status(StatusLevel::Error, "目标进程已断开，无法还原属性");
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        if !self.edits.edit_diffs.contains_key(&(node_id, key.clone())) {
            return;
        }
        let epoch = self.session.session_gen;
        let seq = self.edits.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        // Cancel any in-flight optimistic tail-sync for this node so a stale pre-reset
        // snapshot cannot overwrite the freshly restored dirty state.
        self.edits.tail_sync_gen = self.edits.tail_sync_gen.wrapping_add(1);
        self.edits.optimistic_tracker.clear_node(node_id);
        self.sync_optimistic_overlay_entity(cx);
        let preferred_node = self.selection.selected_node_id.or(Some(node_id));
        let key_for_rpc = key.clone();
        let key_for_status = key.clone();
        self.set_status(StatusLevel::Info, format!("正在还原 {key_for_status} ..."));
        self.notify_panels(PanelMask::STATUS, cx);

        let task = cx.background_executor().spawn(async move {
            let n = session.reset_property(node_id, &key_for_rpc)?;
            let prepared = fetch_snapshot_with_selected_props(&session, preferred_node)?;
            Ok::<_, std::io::Error>((n, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((_, prepared)) => {
                        remove_reset_property_diff(
                            &mut this.edits.edit_diffs,
                            &mut this.edits.edit_diff_seqs,
                            node_id,
                            &key,
                        );
                        this.edits.pending_prop_values.remove(&(node_id, key));
                        if this.edits.edit_seq.load(Ordering::Acquire) == seq {
                            this.apply_prepared_snapshot(prepared, window, cx);
                        } else {
                            this.sync_dirty_from_snapshot(&prepared.snapshot);
                        }
                        this.set_status(
                            StatusLevel::Success,
                            format!("已还原 {key_for_status} 热修改属性"),
                        );
                    }
                    Err(e) => {
                        this.set_status(
                            StatusLevel::Error,
                            format!("还原 {key_for_status} 失败: {e}"),
                        );
                    }
                }
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }

    pub fn reset_all_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edits.dirty_edits && self.edits.edit_diffs.is_empty() {
            return;
        }
        self.run_reset_task(None, window, cx);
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
        assert!(parse_value_like(&PropertyValue::Float(1.0), "NaN").is_err());
        assert!(parse_value_like(&PropertyValue::Float(1.0), "inf").is_err());
        assert_eq!(
            parse_editor_value("padding_left", &PropertyValue::Int(0), "16", 3.0, true).unwrap(),
            PropertyValue::Int(48)
        );
        assert_eq!(
            format_editor_value("padding_left", &PropertyValue::Int(48), 3.0, true),
            "16"
        );
        assert_eq!(
            format_editor_value("width", &PropertyValue::Int(1080), 3.0, true),
            "360"
        );
        assert_eq!(
            format_editor_value("width", &PropertyValue::Int(1080), 3.0, false),
            "1080"
        );
        let mut diffs = HashMap::new();
        diffs.insert(
            (1, "margin_top".into()),
            EditDiffRecord {
                node_id: 1,
                node_label: "TextView @id/title".into(),
                key: "margin_top".into(),
                original_raw: PropertyValue::Int(12),
                current_raw: PropertyValue::Int(48),
            },
        );
        assert!(format_diff_as_xml(&diffs, 3.0).contains("android:layout_marginTop=\"16dp\""));
        assert!(format_diff_as_compose(&diffs, 3.0).is_empty());
    }

    #[test]
    fn format_diff_as_compose_covers_all_modifiers_sorting_and_density_fallback() {
        let mut diffs = HashMap::new();
        let insert = |m: &mut HashMap<(u64, String), EditDiffRecord>,
                      id: u64,
                      label: &str,
                      key: &str,
                      val: PropertyValue| {
            m.insert(
                (id, key.into()),
                EditDiffRecord {
                    node_id: id,
                    node_label: label.into(),
                    key: key.into(),
                    original_raw: PropertyValue::Int(0),
                    current_raw: val,
                },
            );
        };
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "width",
            PropertyValue::Int(300),
        );
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "height",
            PropertyValue::Int(150),
        );
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "padding_left",
            PropertyValue::Int(24),
        );
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "padding_top",
            PropertyValue::Int(12),
        );
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "padding_right",
            PropertyValue::Int(36),
        );
        insert(
            &mut diffs,
            2,
            "Box @id/card",
            "padding_bottom",
            PropertyValue::Int(48),
        );
        insert(
            &mut diffs,
            1,
            "Text @id/title",
            "alpha",
            PropertyValue::Float(0.65),
        );
        insert(
            &mut diffs,
            1,
            "Text @id/title",
            "bg_color",
            PropertyValue::Color("#FF112233".into()),
        );
        insert(
            &mut diffs,
            1,
            "Text @id/title",
            "text_size_sp",
            PropertyValue::Float(18.0),
        );
        insert(
            &mut diffs,
            1,
            "Text @id/title",
            "visibility",
            PropertyValue::String("GONE".into()),
        );

        let out = format_diff_as_compose(&diffs, 3.0);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines,
            vec![
                ".alpha(0.65f)",
                ".background(Color(0xFF112233))",
                "fontSize = 18.sp",
                ".height(50.dp) // Box @id/card",
                ".padding(bottom = 16.dp)",
                ".padding(start = 8.dp)",
                ".padding(end = 12.dp)",
                ".padding(top = 4.dp)",
                ".width(100.dp) // Box @id/card",
            ]
        );
        assert_eq!(format_diff_as_compose(&diffs, 0.0), out);
    }

    #[test]
    fn records_rapid_multi_property_diffs_unselected_hide_fallback_and_paired_reset_cleanup() {
        use inspector_protocol::{
            NO_IDX, NodeBuildInput, NodeKind, Rect, SnapshotBuilder, WindowKind,
        };

        let bounds = Rect {
            left: 0,
            top: 0,
            right: 100,
            bottom: 100,
        };
        let mut builder = SnapshotBuilder::new("com.demo", 1, 1080, 2400, 3.0);
        let win_idx = builder.begin_window(1, WindowKind::Activity, "Main", bounds);
        let idx = builder.push_node(
            win_idx,
            NO_IDX,
            0,
            NodeBuildInput {
                node_id: 9,
                kind: NodeKind::XmlView,
                class_name: "android.widget.ImageView",
                simple_name: "ImageView",
                res_id_name: Some("banner"),
                source_layout_res: None,
                fragment_name: None,
                compose_source: None,
                text_preview: None,
                content_desc: None,
                transparent_bg: false,
                bounds,
                visible: true,
            },
            Vec::new(),
        );
        builder.finish_node(idx);
        builder.end_window(win_idx);
        let snap = builder.build();

        let prop_cache = HashMap::new();
        let origin = resolve_property_edit_origin(Some(&snap), &prop_cache, 9, "visibility");
        assert_eq!(
            origin,
            Some((
                "ImageView @id/banner".into(),
                PropertyValue::String("VISIBLE".into())
            ))
        );

        let mut diffs = HashMap::new();
        let mut seqs = HashMap::new();
        let mut dirty = Arc::new(HashSet::new());
        record_successful_property_edit(
            &mut diffs,
            &mut seqs,
            &mut dirty,
            9,
            "width".into(),
            Some(("ImageView @id/banner".into(), PropertyValue::Int(100))),
            PropertyValue::Int(120),
            1,
        );
        record_successful_property_edit(
            &mut diffs,
            &mut seqs,
            &mut dirty,
            9,
            "visibility".into(),
            origin,
            PropertyValue::String("GONE".into()),
            2,
        );
        record_successful_property_edit(
            &mut diffs,
            &mut seqs,
            &mut dirty,
            9,
            "width".into(),
            Some(("ImageView @id/banner".into(), PropertyValue::Int(100))),
            PropertyValue::Int(150),
            3,
        );
        record_successful_property_edit(
            &mut diffs,
            &mut seqs,
            &mut dirty,
            9,
            "width".into(),
            Some(("ImageView @id/banner".into(), PropertyValue::Int(100))),
            PropertyValue::Int(110),
            1,
        );
        assert!(dirty.contains(&9));
        assert_eq!(diffs.len(), 2);
        assert_eq!(
            diffs.get(&(9, "width".into())).unwrap().current_raw,
            PropertyValue::Int(150)
        );
        assert_eq!(
            diffs.get(&(9, "visibility".into())).unwrap().original_raw,
            PropertyValue::String("VISIBLE".into())
        );

        diffs.insert(
            (9, "width_mode".into()),
            EditDiffRecord {
                node_id: 9,
                node_label: "ImageView @id/banner".into(),
                key: "width_mode".into(),
                original_raw: PropertyValue::String("WRAP_CONTENT".into()),
                current_raw: PropertyValue::String("EXACT".into()),
            },
        );
        remove_reset_property_diff(&mut diffs, &mut seqs, 9, "width");
        assert!(!diffs.contains_key(&(9, "width".into())));
        assert!(!diffs.contains_key(&(9, "width_mode".into())));
        assert!(diffs.contains_key(&(9, "visibility".into())));
    }

    #[test]
    fn parses_natural_units_short_hex_and_exports_graphics_layer_and_xml_transforms_with_escaping()
    {
        assert_eq!(
            parse_editor_value("width", &PropertyValue::Int(0), "16dp", 3.0, false).unwrap(),
            PropertyValue::Int(48)
        );
        assert_eq!(
            parse_editor_value("width", &PropertyValue::Int(0), "48px", 3.0, true).unwrap(),
            PropertyValue::Int(48)
        );
        assert_eq!(
            parse_editor_value("elevation", &PropertyValue::Float(0.0), "8 dip", 3.0, false)
                .unwrap(),
            PropertyValue::Float(24.0)
        );
        assert_eq!(
            parse_editor_value(
                "text_size_sp",
                &PropertyValue::Float(14.0),
                "14sp",
                3.0,
                true
            )
            .unwrap(),
            PropertyValue::Float(14.0)
        );
        assert_eq!(
            parse_editor_value(
                "text_size_sp",
                &PropertyValue::Float(14.0),
                "42px",
                3.0,
                true
            )
            .unwrap(),
            PropertyValue::Float(14.0)
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#00000000".into()), "#FFF").unwrap(),
            PropertyValue::Color("#FFFFFFFF".into())
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#00000000".into()), "#0f8").unwrap(),
            PropertyValue::Color("#FF00FF88".into())
        );
        assert_eq!(
            parse_value_like(&PropertyValue::Color("#00000000".into()), "#80F0").unwrap(),
            PropertyValue::Color("#8800FF00".into())
        );
        assert!(parse_value_like(&PropertyValue::Color("#00000000".into()), "#12").is_err());

        let mut diffs = HashMap::new();
        let mut add = |key: &str, val: PropertyValue| {
            diffs.insert(
                (5, key.into()),
                EditDiffRecord {
                    node_id: 5,
                    node_label: "ComposeCard @id/hero".into(),
                    key: key.into(),
                    original_raw: PropertyValue::Float(0.0),
                    current_raw: val,
                },
            );
        };
        add("alpha", PropertyValue::Float(0.8));
        add("scale_x", PropertyValue::Float(1.25));
        add("scale_y", PropertyValue::Float(0.95));
        add("rotation", PropertyValue::Float(15.0));
        add("translation_x", PropertyValue::Float(12.0));
        add("translation_y", PropertyValue::Float(-6.0));
        let compose = format_diff_as_compose(&diffs, 3.0);
        assert!(compose.contains("Modifier.graphicsLayer {"), "{compose}");
        assert!(compose.contains("alpha = 0.80f"), "{compose}");
        assert!(compose.contains("scaleX = 1.25f"), "{compose}");
        assert!(compose.contains("scaleY = 0.95f"), "{compose}");
        assert!(compose.contains("rotationZ = 15.00f"), "{compose}");
        assert!(compose.contains("translationX = 12.00f"), "{compose}");
        assert!(compose.contains("translationY = -6.00f"), "{compose}");

        assert_eq!(
            xml_attr_for(
                "scale_type",
                &PropertyValue::String("CENTER_CROP".into()),
                3.0
            )
            .as_deref(),
            Some("android:scaleType=\"centerCrop\"")
        );
        assert_eq!(
            xml_attr_for("scale_type", &PropertyValue::String("FIT_XY".into()), 3.0).as_deref(),
            Some("android:scaleType=\"fitXY\"")
        );
        assert_eq!(
            xml_attr_for(
                "width_mode",
                &PropertyValue::String("MATCH_PARENT".into()),
                3.0
            )
            .as_deref(),
            Some("android:layout_width=\"match_parent\"")
        );
        assert_eq!(
            xml_attr_for(
                "height_mode",
                &PropertyValue::String("WRAP_CONTENT".into()),
                3.0
            )
            .as_deref(),
            Some("android:layout_height=\"wrap_content\"")
        );
        assert_eq!(
            xml_attr_for("scale_x", &PropertyValue::Float(1.25), 3.0).as_deref(),
            Some("android:scaleX=\"1.25\"")
        );
        assert_eq!(
            xml_attr_for("rotation", &PropertyValue::Float(15.0), 3.0).as_deref(),
            Some("android:rotation=\"15.00\"")
        );
        assert_eq!(
            xml_attr_for("translation_x", &PropertyValue::Float(48.0), 3.0).as_deref(),
            Some("android:translationX=\"16dp\"")
        );
        assert_eq!(
            xml_attr_for(
                "text",
                &PropertyValue::String("A & B <tag> \"hi\"".into()),
                3.0
            )
            .as_deref(),
            Some("android:text=\"A &amp; B &lt;tag&gt; &quot;hi&quot;\"")
        );
    }
}
