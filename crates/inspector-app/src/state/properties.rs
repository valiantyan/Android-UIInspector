use super::session::fetch_snapshot_with_selected_props;
use super::{EditDiffRecord, InspectorApp, PropertyEditorEntry, StatusLevel};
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
    let node = snap?.find_node(node_id)?;
    let label = node
        .res_id_name
        .as_deref()
        .map(|id| format!("{} @id/{id}", node.simple_name))
        .unwrap_or_else(|| node.simple_name.clone());
    if let Some(prop) = node.properties.iter().find(|p| p.key == key) {
        return Some((label, prop.value.clone()));
    }
    if let Some(cached) = prop_cache.get(&node_id)
        && let Some(prop) = cached.iter().find(|p| p.key == key)
    {
        return Some((label, prop.value.clone()));
    }
    // Unselected skeleton nodes omit `properties`; synthesize visibility baseline from `node.visible`
    // so Hit Stack quick-hide always lands in the Diff Drawer and supports single-property restore.
    if key == "visibility" {
        let orig = if node.visible { "VISIBLE" } else { "INVISIBLE" };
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

pub fn is_pixel_dimension_key(key: &str) -> bool {
    matches!(
        key,
        "width"
            | "height"
            | "padding_left"
            | "padding_top"
            | "padding_right"
            | "padding_bottom"
            | "margin_left"
            | "margin_top"
            | "margin_right"
            | "margin_bottom"
            | "elevation"
    )
}

pub fn format_diff_as_xml(diffs: &HashMap<(u64, String), EditDiffRecord>, density: f32) -> String {
    let mut by_node: HashMap<u64, Vec<&EditDiffRecord>> = HashMap::new();
    for rec in diffs.values() {
        by_node.entry(rec.node_id).or_default().push(rec);
    }
    let d = if density > 0.0 { density } else { 3.0 };
    let mut out = String::new();
    let mut node_ids: Vec<u64> = by_node.keys().copied().collect();
    node_ids.sort();
    for nid in node_ids {
        let mut recs = by_node.remove(&nid).unwrap_or_default();
        recs.sort_by(|a, b| a.key.cmp(&b.key));
        out.push_str(&format!("<!-- {} (#{nid}) -->\n", recs[0].node_label));
        for rec in recs {
            if let Some(line) = xml_attr_for(&rec.key, &rec.current_raw, d) {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    out
}

fn escape_xml_attr(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_scale_type_value(raw: &str) -> String {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MATRIX" => "matrix".into(),
        "FIT_XY" => "fitXY".into(),
        "FIT_START" => "fitStart".into(),
        "FIT_CENTER" => "fitCenter".into(),
        "FIT_END" => "fitEnd".into(),
        "CENTER" => "center".into(),
        "CENTER_CROP" => "centerCrop".into(),
        "CENTER_INSIDE" => "centerInside".into(),
        other => other.to_ascii_lowercase(),
    }
}

fn xml_layout_mode_value(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "MATCH_PARENT" => Some("match_parent"),
        "WRAP_CONTENT" => Some("wrap_content"),
        _ => None,
    }
}

fn xml_attr_for(key: &str, val: &PropertyValue, density: f32) -> Option<String> {
    let to_dp = |px: i64| ((px as f32 / density).round() as i64).to_string() + "dp";
    Some(match (key, val) {
        ("width", PropertyValue::Int(v)) => format!("android:layout_width=\"{}\"", to_dp(*v)),
        ("height", PropertyValue::Int(v)) => format!("android:layout_height=\"{}\"", to_dp(*v)),
        ("width_mode", PropertyValue::String(s)) => {
            format!("android:layout_width=\"{}\"", xml_layout_mode_value(s)?)
        }
        ("height_mode", PropertyValue::String(s)) => {
            format!("android:layout_height=\"{}\"", xml_layout_mode_value(s)?)
        }
        ("padding_left", PropertyValue::Int(v)) => {
            format!("android:paddingLeft=\"{}\"", to_dp(*v))
        }
        ("padding_top", PropertyValue::Int(v)) => format!("android:paddingTop=\"{}\"", to_dp(*v)),
        ("padding_right", PropertyValue::Int(v)) => {
            format!("android:paddingRight=\"{}\"", to_dp(*v))
        }
        ("padding_bottom", PropertyValue::Int(v)) => {
            format!("android:paddingBottom=\"{}\"", to_dp(*v))
        }
        ("margin_left", PropertyValue::Int(v)) => {
            format!("android:layout_marginLeft=\"{}\"", to_dp(*v))
        }
        ("margin_top", PropertyValue::Int(v)) => {
            format!("android:layout_marginTop=\"{}\"", to_dp(*v))
        }
        ("margin_right", PropertyValue::Int(v)) => {
            format!("android:layout_marginRight=\"{}\"", to_dp(*v))
        }
        ("margin_bottom", PropertyValue::Int(v)) => {
            format!("android:layout_marginBottom=\"{}\"", to_dp(*v))
        }
        ("alpha", PropertyValue::Float(v)) => format!("android:alpha=\"{v:.2}\""),
        ("elevation", PropertyValue::Float(v)) => {
            format!(
                "android:elevation=\"{:.0}dp\"",
                (*v as f32 / density).round()
            )
        }
        ("scale_x", PropertyValue::Float(v)) => format!("android:scaleX=\"{v:.2}\""),
        ("scale_y", PropertyValue::Float(v)) => format!("android:scaleY=\"{v:.2}\""),
        ("rotation", PropertyValue::Float(v)) => format!("android:rotation=\"{v:.2}\""),
        ("rotation_x", PropertyValue::Float(v)) => format!("android:rotationX=\"{v:.2}\""),
        ("rotation_y", PropertyValue::Float(v)) => format!("android:rotationY=\"{v:.2}\""),
        ("translation_x", PropertyValue::Float(v)) => {
            format!(
                "android:translationX=\"{}dp\"",
                (*v as f32 / density).round() as i64
            )
        }
        ("translation_y", PropertyValue::Float(v)) => {
            format!(
                "android:translationY=\"{}dp\"",
                (*v as f32 / density).round() as i64
            )
        }
        ("bg_color", PropertyValue::Color(c)) => format!("android:background=\"{c}\""),
        ("text", PropertyValue::String(s)) => {
            format!("android:text=\"{}\"", escape_xml_attr(s))
        }
        ("text_color", PropertyValue::Color(c)) => format!("android:textColor=\"{c}\""),
        ("text_size_sp", PropertyValue::Float(v)) => format!("android:textSize=\"{v:.0}sp\""),
        ("visibility", PropertyValue::String(s)) => {
            format!("android:visibility=\"{}\"", s.to_ascii_lowercase())
        }
        ("max_lines", PropertyValue::Int(v)) => format!("android:maxLines=\"{v}\""),
        ("include_font_padding", PropertyValue::Bool(b)) => {
            format!("android:includeFontPadding=\"{b}\"")
        }
        ("scale_type", PropertyValue::String(s)) => {
            format!("android:scaleType=\"{}\"", xml_scale_type_value(s))
        }
        ("clip_children", PropertyValue::Bool(b)) => format!("android:clipChildren=\"{b}\""),
        ("clip_to_padding", PropertyValue::Bool(b)) => format!("android:clipToPadding=\"{b}\""),
        _ => return None,
    })
}

pub fn format_diff_as_compose(
    diffs: &HashMap<(u64, String), EditDiffRecord>,
    density: f32,
) -> String {
    let d = if density > 0.0 { density } else { 3.0 };
    let mut by_node: HashMap<u64, Vec<&EditDiffRecord>> = HashMap::new();
    for rec in diffs.values() {
        by_node.entry(rec.node_id).or_default().push(rec);
    }
    let mut node_ids: Vec<u64> = by_node.keys().copied().collect();
    node_ids.sort();

    let mut lines = Vec::new();
    for nid in node_ids {
        let mut recs = by_node.remove(&nid).unwrap_or_default();
        recs.sort_by(|a, b| a.key.cmp(&b.key));
        let has_transform = recs.iter().any(|r| {
            matches!(
                r.key.as_str(),
                "scale_x" | "scale_y" | "rotation" | "translation_x" | "translation_y"
            )
        });
        let mut gfx_lines = Vec::new();
        let node_label = recs.first().map(|r| r.node_label.as_str()).unwrap_or("");

        for rec in &recs {
            match (rec.key.as_str(), &rec.current_raw) {
                ("width", PropertyValue::Int(v)) => lines.push(format!(
                    ".width({}.dp) // {}",
                    (*v as f32 / d).round() as i64,
                    rec.node_label
                )),
                ("height", PropertyValue::Int(v)) => lines.push(format!(
                    ".height({}.dp) // {}",
                    (*v as f32 / d).round() as i64,
                    rec.node_label
                )),
                ("padding_left", PropertyValue::Int(v)) => lines.push(format!(
                    ".padding(start = {}.dp)",
                    (*v as f32 / d).round() as i64
                )),
                ("padding_top", PropertyValue::Int(v)) => lines.push(format!(
                    ".padding(top = {}.dp)",
                    (*v as f32 / d).round() as i64
                )),
                ("padding_right", PropertyValue::Int(v)) => lines.push(format!(
                    ".padding(end = {}.dp)",
                    (*v as f32 / d).round() as i64
                )),
                ("padding_bottom", PropertyValue::Int(v)) => lines.push(format!(
                    ".padding(bottom = {}.dp)",
                    (*v as f32 / d).round() as i64
                )),
                ("alpha", PropertyValue::Float(v)) => {
                    if has_transform {
                        gfx_lines.push(format!("    alpha = {v:.2}f"));
                    } else {
                        lines.push(format!(".alpha({v:.2}f)"));
                    }
                }
                ("scale_x", PropertyValue::Float(v)) => {
                    gfx_lines.push(format!("    scaleX = {v:.2}f"));
                }
                ("scale_y", PropertyValue::Float(v)) => {
                    gfx_lines.push(format!("    scaleY = {v:.2}f"));
                }
                ("rotation", PropertyValue::Float(v)) => {
                    gfx_lines.push(format!("    rotationZ = {v:.2}f"));
                }
                ("translation_x", PropertyValue::Float(v)) => {
                    gfx_lines.push(format!("    translationX = {v:.2}f"));
                }
                ("translation_y", PropertyValue::Float(v)) => {
                    gfx_lines.push(format!("    translationY = {v:.2}f"));
                }
                ("bg_color", PropertyValue::Color(c)) => {
                    lines.push(format!(
                        ".background(Color(0x{}))",
                        c.trim_start_matches('#')
                    ));
                }
                ("text_size_sp", PropertyValue::Float(v)) => {
                    lines.push(format!("fontSize = {v:.0}.sp"));
                }
                _ => {}
            }
        }

        if !gfx_lines.is_empty() {
            lines.push(format!("Modifier.graphicsLayer {{ // {node_label}"));
            lines.extend(gfx_lines);
            lines.push("}".to_string());
        }
    }
    lines.join("\n")
}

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

        let density = self
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let use_dp = self.use_dp_unit;

        let mut active_keys = HashSet::new();
        for prop in &node.properties {
            if !prop.editable {
                continue;
            }
            let key = prop.key.clone();
            active_keys.insert(key.clone());
            let val_text = format_editor_value(&key, &prop.value, density, use_dp);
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
                move |this, state, ev, window, cx| match ev {
                    InputEvent::PressEnter { .. } => {
                        this.commit_property_editor(&key_for_cb, window, cx);
                    }
                    InputEvent::Blur => {
                        let cur = state.read(cx).value().trim().to_string();
                        let snap_val = this
                            .prop_editors
                            .get(&key_for_cb)
                            .map(|e| e.snapshot_text.trim().to_string());
                        if snap_val.as_deref() != Some(cur.as_str()) {
                            this.commit_property_editor(&key_for_cb, window, cx);
                        }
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
        let density = self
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
            self.use_dp_unit,
        ) {
            Ok(v) => clamp_property_value(key, v),
            Err(msg) => {
                self.invalid_prop_keys.insert(key.to_string());
                self.set_status(StatusLevel::Error, format!("属性 {key} 格式无效: {msg}"));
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
        let density = self
            .snapshot
            .as_ref()
            .map(|s| s.density)
            .filter(|&d| d > 0.0)
            .unwrap_or(3.0);
        let scale_px = if self.use_dp_unit && is_pixel_dimension_key(&prop.key) {
            density as f64
        } else {
            1.0
        };
        // Read live editor text first so rapid consecutive clicks accumulate properly
        let base_val = self
            .prop_editors
            .get(&prop.key)
            .and_then(|e| {
                let raw = e.input.read(cx).value().trim().to_string();
                parse_editor_value(
                    &prop.key,
                    &e.value_template,
                    &raw,
                    density,
                    self.use_dp_unit,
                )
                .ok()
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
        if let Some(entry) = self.prop_editors.get_mut(&prop.key) {
            let txt = format_editor_value(&prop.key, &next_val, density, self.use_dp_unit);
            entry.snapshot_text = txt.clone();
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
            self.set_status(StatusLevel::Error, "目标进程已断开，无法热改属性");
            cx.notify();
            return;
        };
        // Record original value once for the live Diff Drawer / XML & Compose export
        let orig_val =
            resolve_property_edit_origin(self.snapshot.as_ref(), &self.prop_cache, node_id, &key);
        let value_for_diff = value.clone();
        let key_for_diff = key.clone();
        let epoch = self.session_gen;
        let seq = self.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let seq_counter = self.edit_seq.clone();
        let key_display = key.clone();
        let val_display = value.display_text();
        self.set_status(
            StatusLevel::Info,
            format!("正在热重载 {key_display} = {val_display} ..."),
        );
        cx.notify();

        let svg_renderer = cx.svg_renderer();
        let task = cx.background_executor().spawn(async move {
            // Execute mutation first; only skip the redundant snapshot if a newer edit superseded us.
            let _ = session.set_property(node_id, &key, value)?;
            if seq_counter.load(Ordering::Acquire) != seq {
                return Ok::<_, std::io::Error>(None);
            }
            // Agent already synchronized on the next Choreographer frame; fetch skeleton + selected node props
            let prepared =
                fetch_snapshot_with_selected_props(&session, Some(node_id), svg_renderer)?;
            Ok(Some(prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok(maybe_prepared) => {
                        // Always persist edit_diffs / dirty_nodes for every successful RPC even
                        // when a rapid follow-up edit skipped this edit's redundant snapshot.
                        record_successful_property_edit(
                            &mut this.edit_diffs,
                            &mut this.edit_diff_seqs,
                            &mut this.dirty_nodes,
                            node_id,
                            key_for_diff,
                            orig_val,
                            value_for_diff,
                            seq,
                        );
                        this.dirty_edits = !this.dirty_nodes.is_empty();
                        if let Some(prepared) = maybe_prepared
                            && this.edit_seq.load(Ordering::Acquire) == seq
                        {
                            this.apply_prepared_snapshot(prepared, window, cx);
                            this.set_status(
                                StatusLevel::Success,
                                format!("热重载已生效（仅内存）: {key_display} = {val_display}"),
                            );
                        }
                    }
                    Err(e) => {
                        this.set_status(
                            StatusLevel::Error,
                            format!("热改失败 ({key_display}): {e}"),
                        );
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
        let seq = self.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let svg_renderer = cx.svg_renderer();
        let preferred_node = target_node.or(self.selected_node_id);
        let task = cx.background_executor().spawn(async move {
            let n = match target_node {
                Some(node_id) => session.reset_node(node_id)?,
                None => session.reset_all()?,
            };
            let prepared =
                fetch_snapshot_with_selected_props(&session, preferred_node, svg_renderer)?;
            Ok::<_, std::io::Error>((n, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((n, prepared)) => {
                        match target_node {
                            Some(node_id) => {
                                Arc::make_mut(&mut this.dirty_nodes).remove(&node_id);
                                this.edit_diffs.retain(|(nid, _), _| *nid != node_id);
                                this.edit_diff_seqs.retain(|(nid, _), _| *nid != node_id);
                                this.dirty_edits = !this.dirty_nodes.is_empty();
                                this.set_status(
                                    StatusLevel::Success,
                                    format!("已还原当前节点 {n} 项热修改属性"),
                                );
                            }
                            None => {
                                Arc::make_mut(&mut this.dirty_nodes).clear();
                                this.edit_diffs.clear();
                                this.edit_diff_seqs.clear();
                                this.show_diff_drawer = false;
                                this.dirty_edits = false;
                                this.set_status(
                                    StatusLevel::Success,
                                    format!("已还原全部 {n} 项热修改属性"),
                                );
                            }
                        }
                        if this.edit_seq.load(Ordering::Acquire) == seq {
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

    pub fn reset_single_property(
        &mut self,
        node_id: u64,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session.clone() else {
            self.set_status(StatusLevel::Error, "目标进程已断开，无法还原属性");
            cx.notify();
            return;
        };
        if !self.edit_diffs.contains_key(&(node_id, key.clone())) {
            return;
        }
        let epoch = self.session_gen;
        let seq = self.edit_seq.fetch_add(1, Ordering::AcqRel) + 1;
        let svg_renderer = cx.svg_renderer();
        let preferred_node = self.selected_node_id.or(Some(node_id));
        let key_for_rpc = key.clone();
        let key_for_status = key.clone();
        self.set_status(StatusLevel::Info, format!("正在还原 {key_for_status} ..."));
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let n = session.reset_property(node_id, &key_for_rpc)?;
            let prepared =
                fetch_snapshot_with_selected_props(&session, preferred_node, svg_renderer)?;
            Ok::<_, std::io::Error>((n, prepared))
        });

        cx.spawn_in(window, async move |this, cx| {
            let res = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((_, prepared)) => {
                        remove_reset_property_diff(
                            &mut this.edit_diffs,
                            &mut this.edit_diff_seqs,
                            node_id,
                            &key,
                        );
                        if this.edit_seq.load(Ordering::Acquire) == seq {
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
                cx.notify();
            });
        })
        .detach();
    }

    pub fn reset_all_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty_edits && self.edit_diffs.is_empty() {
            return;
        }
        self.run_reset_task(None, window, cx);
    }
}

pub fn format_editor_value(key: &str, value: &PropertyValue, density: f32, use_dp: bool) -> String {
    if use_dp && is_pixel_dimension_key(key) {
        let d = if density > 0.0 { density } else { 3.0 };
        match value {
            PropertyValue::Int(v) => return format!("{}", (*v as f32 / d).round() as i64),
            PropertyValue::Float(v) => return format!("{:.1}", (*v as f32 / d)),
            _ => {}
        }
    }
    value.display_text()
}

fn strip_unit_suffix<'a>(raw: &'a str, suffix: &str) -> Option<&'a str> {
    if raw.len() > suffix.len() && raw[raw.len() - suffix.len()..].eq_ignore_ascii_case(suffix) {
        Some(raw[..raw.len() - suffix.len()].trim())
    } else {
        None
    }
}

fn parse_editor_value(
    key: &str,
    template: &PropertyValue,
    raw: &str,
    density: f32,
    use_dp: bool,
) -> Result<PropertyValue, String> {
    let trimmed = raw.trim();
    let d = if density > 0.0 { density } else { 3.0 } as f64;

    if is_pixel_dimension_key(key) {
        let (num_str, treat_as_dp) = if let Some(s) =
            strip_unit_suffix(trimmed, "dip").or_else(|| strip_unit_suffix(trimmed, "dp"))
        {
            (s, true)
        } else if let Some(s) = strip_unit_suffix(trimmed, "px") {
            (s, false)
        } else {
            (trimmed, use_dp)
        };
        let scale = if treat_as_dp { d } else { 1.0 };
        return match template {
            PropertyValue::Int(_) => num_str
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| PropertyValue::Int((v * scale).round() as i64))
                .ok_or_else(|| "需要有限数字（支持 dp / px 后缀）".to_string()),
            PropertyValue::Float(_) => num_str
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| PropertyValue::Float(((v * scale) * 100.0).round() / 100.0))
                .ok_or_else(|| "需要有限数字（支持 dp / px 后缀）".to_string()),
            _ => parse_value_like(template, trimmed),
        };
    }

    if key == "text_size_sp" && matches!(template, PropertyValue::Float(_)) {
        if let Some(s) = strip_unit_suffix(trimmed, "sp") {
            return s
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(PropertyValue::Float)
                .ok_or_else(|| "需要有限数字 (sp)".to_string());
        }
        if let Some(s) = strip_unit_suffix(trimmed, "px") {
            return s
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|px_val| PropertyValue::Float(((px_val / d) * 100.0).round() / 100.0))
                .ok_or_else(|| "需要有限数字 (px)".to_string());
        }
    }

    parse_value_like(template, trimmed)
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
            if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("需要 #RGB / #ARGB / #RRGGBB / #AARRGGBB".to_string());
            }
            match hex.len() {
                3 => {
                    let b = hex.as_bytes();
                    let expand = |c: u8| (c as char).to_ascii_uppercase();
                    Ok(PropertyValue::Color(format!(
                        "#FF{}{}{}{}{}{}",
                        expand(b[0]),
                        expand(b[0]),
                        expand(b[1]),
                        expand(b[1]),
                        expand(b[2]),
                        expand(b[2]),
                    )))
                }
                4 => {
                    let b = hex.as_bytes();
                    let expand = |c: u8| (c as char).to_ascii_uppercase();
                    Ok(PropertyValue::Color(format!(
                        "#{}{}{}{}{}{}{}{}",
                        expand(b[0]),
                        expand(b[0]),
                        expand(b[1]),
                        expand(b[1]),
                        expand(b[2]),
                        expand(b[2]),
                        expand(b[3]),
                        expand(b[3]),
                    )))
                }
                6 | 8 => Ok(PropertyValue::Color(format!(
                    "#{}",
                    hex.to_ascii_uppercase()
                ))),
                _ => Err("需要 #RGB / #ARGB / #RRGGBB / #AARRGGBB".to_string()),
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
        // Unsupported keys ignored
        insert(
            &mut diffs,
            1,
            "Text @id/title",
            "visibility",
            PropertyValue::String("GONE".into()),
        );

        let out = format_diff_as_compose(&diffs, 3.0);
        let lines: Vec<&str> = out.lines().collect();
        // Deterministic ordering: node 1 keys alphabetically, then node 2 keys alphabetically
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

        // Non-positive density falls back safely to 3.0 instead of dividing by zero
        let fallback = format_diff_as_compose(&diffs, 0.0);
        assert_eq!(fallback, out);
    }

    #[test]
    fn records_rapid_multi_property_diffs_unselected_hide_fallback_and_paired_reset_cleanup() {
        use inspector_protocol::{NodeKind, Rect, UiNode, WindowKind, WindowNode};

        let skeleton_node = UiNode {
            node_id: 9,
            kind: NodeKind::XmlView,
            class_name: "android.widget.ImageView".into(),
            simple_name: "ImageView".into(),
            res_id_name: Some("banner".into()),
            source_layout_res: None,
            fragment_name: None,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect {
                left: 0,
                top: 0,
                right: 100,
                bottom: 100,
            },
            visible: true,
            properties: Vec::new(), // unselected skeleton node has empty properties
            children: Vec::new(),
        };
        let snap = Snapshot {
            package_name: "com.demo".into(),
            pid: 1,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            truncated: false,
            dirty_node_ids: Vec::new(),
            windows: vec![WindowNode {
                window_id: 1,
                kind: WindowKind::Activity,
                title: "Main".into(),
                bounds: skeleton_node.bounds,
                root: skeleton_node,
            }],
        };

        // 1. Hit Stack quick-hide on unselected skeleton node synthesizes VISIBLE baseline
        let prop_cache = HashMap::new();
        let origin = resolve_property_edit_origin(Some(&snap), &prop_cache, 9, "visibility");
        assert_eq!(
            origin,
            Some((
                "ImageView @id/banner".into(),
                PropertyValue::String("VISIBLE".into())
            ))
        );

        // 2. Rapid edits across different properties (even when snapshot skipped) both record diffs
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
        // Out-of-order late completion for seq 1 cannot clobber newer seq 3 on same key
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

        // 3. Single-property reset removes target key and shared width/width_mode baseline pair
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
        // 1. Natural unit parsing (16dp / 48px / 14sp / 42px->sp) overrides toggle cleanly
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

        // 2. Short 3/4-digit hex color expansion (#FFF -> #FFFFFFFF, #80F0 -> #8800FF00)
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

        // 3. format_diff_as_compose emits Modifier.graphicsLayer with all 5 transforms + alpha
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

        // 4. xml_attr_for camelCase scaleType, Transform, layout mode, and XML entity escaping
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
