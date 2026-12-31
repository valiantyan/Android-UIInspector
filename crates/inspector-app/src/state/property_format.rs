use super::EditDiffRecord;
use inspector_protocol::PropertyValue;
use std::collections::HashMap;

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

pub(crate) fn xml_attr_for(key: &str, val: &PropertyValue, density: f32) -> Option<String> {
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

pub(crate) fn parse_editor_value(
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

pub(crate) fn clamp_property_value(key: &str, val: PropertyValue) -> PropertyValue {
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

pub(crate) fn parse_value_like(
    template: &PropertyValue,
    raw: &str,
) -> Result<PropertyValue, String> {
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
