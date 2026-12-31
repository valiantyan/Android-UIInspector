//! Pure-Rust `< 1 ms` optimistic property-edit prediction state machine.
//!
//! Tracks in-flight property edits with monotonically increasing `edit_seq` identifiers:
//! - Updates local predicted geometry / padding / margin / color / alpha / visibility / transform
//!   in `< 0.05 ms` (zero I/O, zero GPUI dependency).
//! - Rolls back ONLY the exact failed `(node_id, key, failed_seq)` without clobbering newer edits.
//! - Clears predictions up to `calibrated_seq` seamlessly once the 80–120 ms debounced dirty-rect
//!   calibration lands.

use inspector_protocol::{PropertyItem, PropertyValue, Rect, Snapshot};
use std::collections::HashMap;
use std::time::Duration;

/// Debounce window (80–120 ms spec) after rapid clicks stop before firing single dirty-rect calibration.
pub const OPTIMISTIC_TAIL_SYNC_DEBOUNCE: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq)]
pub struct OptimisticFieldEdit {
    pub seq: u64,
    pub key: String,
    pub value: PropertyValue,
    pub previous_value: Option<PropertyValue>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptimisticNodePatch {
    pub node_id: u64,
    pub base_bounds: Rect,
    pub base_padding: [i32; 4],
    pub base_margin: [i32; 4],
    pub fields: HashMap<String, OptimisticFieldEdit>,
}

/// Visual prediction rendered by `OptimisticCanvasOverlay` in `< 1 ms`.
#[derive(Debug, Clone, PartialEq)]
pub struct OptimisticVisualPrediction {
    pub node_id: u64,
    pub base_bounds: Rect,
    pub predicted_bounds: Rect,
    pub padding: [i32; 4],
    pub has_padding_edit: bool,
    pub margin: [i32; 4],
    pub has_margin_edit: bool,
    pub bg_color_rgba: Option<u32>,
    pub alpha: Option<f32>,
    pub hidden_state: Option<String>,
    pub transform_summary: Option<String>,
    pub max_seq: u64,
}

/// Isolated GPUI Entity state observed ONLY by `OptimisticCanvasOverlay` so rapid `+1dp` nudges
/// update the dashed preview overlay in `< 1 ms` without re-rendering sibling panels.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct OptimisticOverlayState {
    pub predictions: Vec<OptimisticVisualPrediction>,
    pub version: u64,
}

/// Pure-Rust tracker owned by `OptimisticEditStore`.
#[derive(Debug, Default, Clone)]
pub struct OptimisticEditTracker {
    patches: HashMap<u64, OptimisticNodePatch>,
}

impl OptimisticEditTracker {
    pub fn is_empty(&self) -> bool {
        self.patches.is_empty()
    }

    pub fn active_node_count(&self) -> usize {
        self.patches.len()
    }

    pub fn active_field_count(&self) -> usize {
        self.patches.values().map(|p| p.fields.len()).sum()
    }

    /// Records an optimistic local property edit in O(1) (`< 0.05 ms`).
    #[allow(clippy::too_many_arguments)]
    pub fn record_edit(
        &mut self,
        node_id: u64,
        base_bounds: Rect,
        node_props: &[PropertyItem],
        key: String,
        value: PropertyValue,
        previous_value: Option<PropertyValue>,
        seq: u64,
    ) {
        let patch = self.patches.entry(node_id).or_insert_with(|| {
            let read_i32 = |k: &str| {
                node_props
                    .iter()
                    .find(|p| p.key == k)
                    .and_then(|p| match p.value {
                        PropertyValue::Int(v) => Some(v as i32),
                        _ => None,
                    })
                    .unwrap_or(0)
            };
            OptimisticNodePatch {
                node_id,
                base_bounds,
                base_padding: [
                    read_i32("padding_left"),
                    read_i32("padding_top"),
                    read_i32("padding_right"),
                    read_i32("padding_bottom"),
                ],
                base_margin: [
                    read_i32("margin_left"),
                    read_i32("margin_top"),
                    read_i32("margin_right"),
                    read_i32("margin_bottom"),
                ],
                fields: HashMap::new(),
            }
        });
        if let Some(existing) = patch.fields.get(&key)
            && seq < existing.seq
        {
            return;
        }
        patch.fields.insert(
            key.clone(),
            OptimisticFieldEdit {
                seq,
                key,
                value,
                previous_value,
            },
        );
    }

    /// Precisely rolls back ONLY if `failed_seq` still owns `(node_id, key)`.
    /// Returns `Some(previous_value)` when rolled back, or `None` if superseded by a newer `seq`.
    pub fn rollback_failed_edit(
        &mut self,
        node_id: u64,
        key: &str,
        failed_seq: u64,
    ) -> Option<Option<PropertyValue>> {
        let patch = self.patches.get_mut(&node_id)?;
        let current = patch.fields.get(key)?;
        if current.seq != failed_seq {
            return None;
        }
        let removed = patch.fields.remove(key)?;
        if patch.fields.is_empty() {
            self.patches.remove(&node_id);
        }
        Some(removed.previous_value)
    }

    /// Clears every optimistic field whose `seq <= calibrated_seq`, keeping any newer clicks intact.
    pub fn clear_calibrated_up_to(&mut self, calibrated_seq: u64) -> bool {
        let before = self.active_field_count();
        self.patches.retain(|_, patch| {
            patch.fields.retain(|_, edit| edit.seq > calibrated_seq);
            !patch.fields.is_empty()
        });
        self.active_field_count() != before
    }

    pub fn clear_node(&mut self, node_id: u64) {
        self.patches.remove(&node_id);
    }

    pub fn clear_all(&mut self) {
        self.patches.clear();
    }

    /// Computes predicted visual overlays for all uncalibrated optimistic patches.
    pub fn build_predictions(&self) -> Vec<OptimisticVisualPrediction> {
        let mut out: Vec<OptimisticVisualPrediction> =
            self.patches.values().map(compute_prediction).collect();
        out.sort_by_key(|p| p.node_id);
        out
    }

    /// Computes a screen-space dirty union rect covering base + predicted bounds for tail-sync.
    pub fn dirty_union_rect(&self, target_node_id: u64, snap: Option<&Snapshot>) -> Option<Rect> {
        let mut union: Option<Rect> = snap
            .and_then(|s| s.get_node(target_node_id))
            .map(|n| n.bounds());
        if let Some(patch) = self.patches.get(&target_node_id) {
            let pred = compute_prediction(patch);
            union = Some(merge_rect(union, patch.base_bounds));
            union = Some(merge_rect(union, pred.predicted_bounds));
            if pred.has_margin_edit {
                let expanded = Rect {
                    left: pred.predicted_bounds.left - pred.margin[0].max(0),
                    top: pred.predicted_bounds.top - pred.margin[1].max(0),
                    right: pred.predicted_bounds.right + pred.margin[2].max(0),
                    bottom: pred.predicted_bounds.bottom + pred.margin[3].max(0),
                };
                union = Some(merge_rect(union, expanded));
            }
        }
        union
    }
}

fn merge_rect(acc: Option<Rect>, r: Rect) -> Rect {
    match acc {
        None => r,
        Some(a) => Rect {
            left: a.left.min(r.left),
            top: a.top.min(r.top),
            right: a.right.max(r.right),
            bottom: a.bottom.max(r.bottom),
        },
    }
}

/// Parses `#RRGGBB` or `#AARRGGBB` into GPUI's `0xRRGGBBAA` u32 packed format.
pub fn parse_hex_color_to_gpui_rgba(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        6 => {
            let rgb = u32::from_str_radix(hex, 16).ok()?;
            Some((rgb << 8) | 0xFF)
        }
        8 => {
            let argb = u32::from_str_radix(hex, 16).ok()?;
            let a = (argb >> 24) & 0xFF;
            let rgb = argb & 0x00FF_FFFF;
            Some((rgb << 8) | a)
        }
        _ => None,
    }
}

fn compute_prediction(patch: &OptimisticNodePatch) -> OptimisticVisualPrediction {
    let mut left = patch.base_bounds.left;
    let mut top = patch.base_bounds.top;
    let mut width = patch.base_bounds.width();
    let mut height = patch.base_bounds.height();

    let mut padding = patch.base_padding;
    let mut margin = patch.base_margin;
    let mut has_padding_edit = false;
    let mut has_margin_edit = false;
    let mut bg_color_rgba = None;
    let mut alpha = None;
    let mut hidden_state = None;
    let mut transform_parts: Vec<String> = Vec::new();
    let mut scale_x = 1.0f32;
    let mut scale_y = 1.0f32;
    let mut tx = 0.0f32;
    let mut ty = 0.0f32;
    let mut max_seq = 0u64;

    for edit in patch.fields.values() {
        max_seq = max_seq.max(edit.seq);
        match (edit.key.as_str(), &edit.value) {
            ("width", PropertyValue::Int(w)) if *w >= 0 => {
                width = *w as i32;
            }
            ("height", PropertyValue::Int(h)) if *h >= 0 => {
                height = *h as i32;
            }
            ("padding_left", PropertyValue::Int(v)) => {
                padding[0] = (*v as i32).max(0);
                has_padding_edit = true;
            }
            ("padding_top", PropertyValue::Int(v)) => {
                padding[1] = (*v as i32).max(0);
                has_padding_edit = true;
            }
            ("padding_right", PropertyValue::Int(v)) => {
                padding[2] = (*v as i32).max(0);
                has_padding_edit = true;
            }
            ("padding_bottom", PropertyValue::Int(v)) => {
                padding[3] = (*v as i32).max(0);
                has_padding_edit = true;
            }
            ("margin_left", PropertyValue::Int(v)) => {
                let nv = *v as i32;
                left += nv - patch.base_margin[0];
                margin[0] = nv;
                has_margin_edit = true;
            }
            ("margin_top", PropertyValue::Int(v)) => {
                let nv = *v as i32;
                top += nv - patch.base_margin[1];
                margin[1] = nv;
                has_margin_edit = true;
            }
            ("margin_right", PropertyValue::Int(v)) => {
                margin[2] = *v as i32;
                has_margin_edit = true;
            }
            ("margin_bottom", PropertyValue::Int(v)) => {
                margin[3] = *v as i32;
                has_margin_edit = true;
            }
            ("bg_color", PropertyValue::Color(hex)) | ("bg_color", PropertyValue::String(hex)) => {
                bg_color_rgba = parse_hex_color_to_gpui_rgba(hex);
            }
            ("alpha", PropertyValue::Float(a)) => {
                alpha = Some((*a as f32).clamp(0.0, 1.0));
            }
            ("visibility", PropertyValue::String(vis)) => {
                if vis.eq_ignore_ascii_case("INVISIBLE") || vis.eq_ignore_ascii_case("GONE") {
                    hidden_state = Some(vis.to_ascii_uppercase());
                }
            }
            ("translation_x", PropertyValue::Float(v)) => {
                tx = *v as f32;
                transform_parts.push(format!("tx {:.0}", tx));
            }
            ("translation_y", PropertyValue::Float(v)) => {
                ty = *v as f32;
                transform_parts.push(format!("ty {:.0}", ty));
            }
            ("scale_x", PropertyValue::Float(v)) => {
                scale_x = (*v as f32).abs().clamp(0.05, 4.0);
                transform_parts.push(format!("sx {:.2}", *v));
            }
            ("scale_y", PropertyValue::Float(v)) => {
                scale_y = (*v as f32).abs().clamp(0.05, 4.0);
                transform_parts.push(format!("sy {:.2}", *v));
            }
            ("rotation", PropertyValue::Float(v)) => {
                transform_parts.push(format!("rot {:.0}°", *v));
            }
            ("rotation_x", PropertyValue::Float(v)) => {
                transform_parts.push(format!("rotX {:.0}°", *v));
            }
            ("rotation_y", PropertyValue::Float(v)) => {
                transform_parts.push(format!("rotY {:.0}°", *v));
            }
            _ => {}
        }
    }

    transform_parts.sort();
    let cx = left as f32 + width as f32 * 0.5 + tx;
    let cy = top as f32 + height as f32 * 0.5 + ty;
    let sw = (width as f32 * scale_x).round().max(2.0) as i32;
    let sh = (height as f32 * scale_y).round().max(2.0) as i32;
    let predicted_bounds = Rect {
        left: (cx - sw as f32 * 0.5).round() as i32,
        top: (cy - sh as f32 * 0.5).round() as i32,
        right: (cx + sw as f32 * 0.5).round() as i32,
        bottom: (cy + sh as f32 * 0.5).round() as i32,
    };

    OptimisticVisualPrediction {
        node_id: patch.node_id,
        base_bounds: patch.base_bounds,
        predicted_bounds,
        padding,
        has_padding_edit,
        margin,
        has_margin_edit,
        bg_color_rgba,
        alpha,
        hidden_state,
        transform_summary: (!transform_parts.is_empty()).then(|| transform_parts.join(" · ")),
        max_seq,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn rapid_1dp_nudges_update_optimistic_predictions_under_1ms() {
        let mut tracker = OptimisticEditTracker::default();
        let base = Rect {
            left: 60,
            top: 200,
            right: 540,
            bottom: 320,
        };
        let t0 = Instant::now();
        for i in 1..=50u64 {
            let next_w = 480 + (i as i64) * 3; // +1dp @3x
            tracker.record_edit(
                10,
                base,
                &[],
                "width".into(),
                PropertyValue::Int(next_w),
                Some(PropertyValue::Int(next_w - 3)),
                i,
            );
            let preds = tracker.build_predictions();
            assert_eq!(preds.len(), 1);
            assert_eq!(preds[0].predicted_bounds.width(), next_w as i32);
        }
        let elapsed_us = t0.elapsed().as_micros();
        let per_click_us = elapsed_us as f64 / 50.0;
        eprintln!(
            "[WP-13 Optimistic Bench] 50x rapid +1dp nudges + prediction builds: total={}us ({:.2}us/click)",
            elapsed_us, per_click_us
        );
        assert!(
            per_click_us < 1000.0,
            "Optimistic +1dp prediction exceeded 1 ms budget: {per_click_us:.2}us/click"
        );
    }

    #[test]
    fn rollback_respects_edit_seq_and_calibration_clears_only_calibrated_edits() {
        let mut tracker = OptimisticEditTracker::default();
        let base = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 100,
        };

        // Seq 1: bg_color -> #00FF00, Seq 2: bg_color -> #FF0000
        tracker.record_edit(
            42,
            base,
            &[],
            "bg_color".into(),
            PropertyValue::Color("#00FF00".into()),
            None,
            1,
        );
        tracker.record_edit(
            42,
            base,
            &[],
            "bg_color".into(),
            PropertyValue::Color("#FF0000".into()),
            Some(PropertyValue::Color("#00FF00".into())),
            2,
        );

        // Stale failure for seq 1 MUST NOT clobber newer seq 2!
        assert_eq!(tracker.rollback_failed_edit(42, "bg_color", 1), None);
        let preds = tracker.build_predictions();
        assert_eq!(preds.len(), 1);
        assert_eq!(preds[0].bg_color_rgba, Some(0xFF00_00FF));

        // Exact failure for seq 2 MUST roll back and return previous value!
        assert_eq!(
            tracker.rollback_failed_edit(42, "bg_color", 2),
            Some(Some(PropertyValue::Color("#00FF00".into())))
        );
        assert!(tracker.is_empty());

        // Calibration clears seq <= 5 while keeping newer seq 6 alive
        tracker.record_edit(
            42,
            base,
            &[],
            "padding_left".into(),
            PropertyValue::Int(48),
            None,
            5,
        );
        tracker.record_edit(
            42,
            base,
            &[],
            "margin_top".into(),
            PropertyValue::Int(24),
            None,
            6,
        );
        assert!(tracker.clear_calibrated_up_to(5));
        let preds_after = tracker.build_predictions();
        assert_eq!(preds_after.len(), 1);
        assert!(!preds_after[0].has_padding_edit);
        assert!(preds_after[0].has_margin_edit);
        assert_eq!(preds_after[0].predicted_bounds.top, 24);

        assert!(tracker.clear_calibrated_up_to(6));
        assert!(tracker.is_empty());
    }

    #[test]
    fn prediction_covers_padding_margin_bg_alpha_hidden_and_transforms() {
        let mut tracker = OptimisticEditTracker::default();
        let base = Rect {
            left: 100,
            top: 200,
            right: 300,
            bottom: 300,
        };
        tracker.record_edit(
            7,
            base,
            &[],
            "padding_left".into(),
            PropertyValue::Int(24),
            None,
            1,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "margin_top".into(),
            PropertyValue::Int(16),
            None,
            2,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "bg_color".into(),
            PropertyValue::Color("#8000FF00".into()),
            None,
            3,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "alpha".into(),
            PropertyValue::Float(0.45),
            None,
            4,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "visibility".into(),
            PropertyValue::String("GONE".into()),
            None,
            5,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "rotation".into(),
            PropertyValue::Float(15.0),
            None,
            6,
        );
        tracker.record_edit(
            7,
            base,
            &[],
            "translation_x".into(),
            PropertyValue::Float(20.0),
            None,
            7,
        );

        let preds = tracker.build_predictions();
        assert_eq!(preds.len(), 1);
        let p = &preds[0];
        assert!(p.has_padding_edit);
        assert_eq!(p.padding[0], 24);
        assert!(p.has_margin_edit);
        assert_eq!(p.margin[1], 16);
        assert_eq!(p.bg_color_rgba, Some(0x00FF_0080));
        assert_eq!(p.alpha, Some(0.45));
        assert_eq!(p.hidden_state.as_deref(), Some("GONE"));
        assert!(p.transform_summary.as_deref().unwrap().contains("rot 15°"));
        assert_eq!(p.predicted_bounds.left, 120);
        assert_eq!(p.predicted_bounds.top, 216);
    }
}
