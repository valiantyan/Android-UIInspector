package dev.aui.agent;

import android.content.res.ColorStateList;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.lang.reflect.Method;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.Map;
import java.util.Set;

/**
 * Applies live in-memory property mutations on the main thread and records original values
 * so every edit can be cleanly undone without touching source code.
 */
public final class PropertyMutator {
    private static final Object NULL_SENTINEL = new Object();
    private static final Map<String, SavedProp> ORIGINALS = new LinkedHashMap<>();

    private static final class SavedProp {
        final long nodeId;
        final String key;
        final Object originalValue;

        SavedProp(long nodeId, String key, Object originalValue) {
            this.nodeId = nodeId;
            this.key = key;
            this.originalValue = originalValue;
        }
    }

    private PropertyMutator() {}

    /** Removes baseline entries whose target View/ComposeNode was already GC'd to avoid retaining Drawables/Activities. */
    public static void purgeDeadBaselines() {
        Iterator<Map.Entry<String, SavedProp>> it = ORIGINALS.entrySet().iterator();
        while (it.hasNext()) {
            if (NodeRegistry.get(it.next().getValue().nodeId) == null) {
                it.remove();
            }
        }
    }

    /** Returns live node IDs that currently hold in-memory mutations (single source of truth for desktop UI). */
    public static JSONArray getAliveDirtyNodeIds() {
        purgeDeadBaselines();
        Set<Long> ids = new LinkedHashSet<>();
        for (SavedProp saved : ORIGINALS.values()) {
            ids.add(saved.nodeId);
        }
        JSONArray arr = new JSONArray();
        for (Long id : ids) {
            arr.put(id.longValue());
        }
        return arr;
    }

    public static void applyProperty(long nodeId, String key, JSONObject valueObj) throws Exception {
        if ("res_id".equals(key) || "class_name".equals(key)) {
            throw new IllegalArgumentException("Property '" + key + "' is read-only");
        }
        purgeDeadBaselines();
        Object target = NodeRegistry.get(nodeId);
        if (target == null) {
            throw new IllegalStateException("Node " + nodeId + " is no longer attached (refresh snapshot)");
        }
        if (target instanceof View) {
            applyToView(nodeId, (View) target, key, valueObj, true);
        } else {
            applyToComposeNode(nodeId, target, key, valueObj, true);
        }
    }

    public static int resetNode(long nodeId) {
        purgeDeadBaselines();
        int restored = 0;
        Iterator<Map.Entry<String, SavedProp>> it = ORIGINALS.entrySet().iterator();
        while (it.hasNext()) {
            SavedProp saved = it.next().getValue();
            if (saved.nodeId == nodeId) {
                if (restoreSaved(saved)) restored++;
                it.remove();
            }
        }
        return restored;
    }

    public static int resetAll() {
        purgeDeadBaselines();
        int restored = 0;
        for (SavedProp saved : ORIGINALS.values()) {
            if (restoreSaved(saved)) restored++;
        }
        ORIGINALS.clear();
        return restored;
    }

    private static boolean restoreSaved(SavedProp saved) {
        Object target = NodeRegistry.get(saved.nodeId);
        if (target == null) return false;
        try {
            if (target instanceof View) {
                View v = (View) target;
                if ("bg_color".equals(saved.key)) {
                    v.setBackground(saved.originalValue == NULL_SENTINEL ? null : (Drawable) saved.originalValue);
                    v.requestLayout();
                    v.invalidate();
                    return true;
                }
                if ("text".equals(saved.key) && v instanceof TextView) {
                    ((TextView) v).setText(saved.originalValue == NULL_SENTINEL ? "" : (CharSequence) saved.originalValue);
                    v.requestLayout();
                    v.invalidate();
                    return true;
                }
                if ("text_color".equals(saved.key) && v instanceof TextView && saved.originalValue instanceof ColorStateList) {
                    ((TextView) v).setTextColor((ColorStateList) saved.originalValue);
                    v.invalidate();
                    return true;
                }
                if (saved.key.startsWith("custom:")) {
                    Object restored = saved.originalValue == NULL_SENTINEL ? null : saved.originalValue;
                    invokeCustomSetter(v, saved.key.substring("custom:".length()), restored);
                    v.requestLayout();
                    v.invalidate();
                    return true;
                }
                JSONObject wrapped = wrapPrimitive(saved.originalValue);
                if (wrapped != null) {
                    applyToView(saved.nodeId, v, saved.key, wrapped, false);
                    return true;
                }
            } else {
                JSONObject wrapped = wrapPrimitive(saved.originalValue);
                if (wrapped != null) {
                    applyToComposeNode(saved.nodeId, target, saved.key, wrapped, false);
                    return true;
                }
            }
        } catch (Throwable ignored) {}
        return false;
    }

    private static int requireInt(Object raw) {
        if (!(raw instanceof Number)) {
            throw new IllegalArgumentException("Expected integer value, got: " + raw);
        }
        double d = ((Number) raw).doubleValue();
        if (!Double.isFinite(d)) {
            throw new IllegalArgumentException("Value must be finite: " + raw);
        }
        return (int) Math.round(d);
    }

    private static float requireFiniteFloat(Object raw) {
        if (!(raw instanceof Number)) {
            throw new IllegalArgumentException("Expected numeric value, got: " + raw);
        }
        float f = ((Number) raw).floatValue();
        if (!Float.isFinite(f)) {
            throw new IllegalArgumentException("Value must be finite: " + raw);
        }
        return f;
    }

    private static void saveOnce(long nodeId, String key, Object currentVal) {
        String mapKey = nodeId + "|" + key;
        if (!ORIGINALS.containsKey(mapKey)) {
            ORIGINALS.put(mapKey, new SavedProp(nodeId, key, currentVal != null ? currentVal : NULL_SENTINEL));
        }
    }

    private static void applyToView(long nodeId, View view, String key, JSONObject valueObj, boolean recordUndo) throws Exception {
        Object raw = valueObj.opt("val");
        switch (key) {
            case "width": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                if (recordUndo) saveOnce(nodeId, key, lp.width);
                lp.width = requireInt(raw);
                view.setLayoutParams(lp);
                break;
            }
            case "height": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                if (recordUndo) saveOnce(nodeId, key, lp.height);
                lp.height = requireInt(raw);
                view.setLayoutParams(lp);
                break;
            }
            case "width_mode":
            case "height_mode": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                boolean isW = "width_mode".equals(key);
                if (recordUndo) saveOnce(nodeId, isW ? "width" : "height", isW ? lp.width : lp.height);
                String mode = String.valueOf(raw);
                int nextDim;
                if ("MATCH_PARENT".equalsIgnoreCase(mode)) {
                    nextDim = ViewGroup.LayoutParams.MATCH_PARENT;
                } else if ("WRAP_CONTENT".equalsIgnoreCase(mode)) {
                    nextDim = ViewGroup.LayoutParams.WRAP_CONTENT;
                } else {
                    nextDim = Math.max(0, isW ? view.getWidth() : view.getHeight());
                }
                if (isW) lp.width = nextDim;
                else lp.height = nextDim;
                view.setLayoutParams(lp);
                break;
            }
            case "clip_children": {
                if (!(view instanceof ViewGroup)) throw new IllegalArgumentException("Not a ViewGroup");
                ViewGroup vg = (ViewGroup) view;
                if (recordUndo) saveOnce(nodeId, key, vg.getClipChildren());
                vg.setClipChildren(Boolean.TRUE.equals(raw));
                break;
            }
            case "clip_to_padding": {
                if (!(view instanceof ViewGroup)) throw new IllegalArgumentException("Not a ViewGroup");
                ViewGroup vg = (ViewGroup) view;
                if (recordUndo) saveOnce(nodeId, key, vg.getClipToPadding());
                vg.setClipToPadding(Boolean.TRUE.equals(raw));
                break;
            }
            case "elevation":
                if (recordUndo) saveOnce(nodeId, key, view.getElevation());
                view.setElevation(Math.max(0f, requireFiniteFloat(raw)));
                break;
            case "scale_type": {
                if (!(view instanceof ImageView)) throw new IllegalArgumentException("Not an ImageView");
                ImageView iv = (ImageView) view;
                if (recordUndo) saveOnce(nodeId, key, iv.getScaleType().name());
                iv.setScaleType(ImageView.ScaleType.valueOf(String.valueOf(raw)));
                break;
            }
            case "max_lines": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                if (recordUndo) saveOnce(nodeId, key, tv.getMaxLines());
                tv.setMaxLines(Math.max(1, requireInt(raw)));
                break;
            }
            case "include_font_padding": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                if (recordUndo) saveOnce(nodeId, key, tv.getIncludeFontPadding());
                tv.setIncludeFontPadding(Boolean.TRUE.equals(raw));
                break;
            }
            case "visibility": {
                if (recordUndo) saveOnce(nodeId, key, ViewInspector.visibilityName(view.getVisibility()));
                view.setVisibility(ViewInspector.parseVisibility(String.valueOf(raw)));
                break;
            }
            case "padding_left":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingLeft());
                view.setPadding(requireInt(raw), view.getPaddingTop(), view.getPaddingRight(), view.getPaddingBottom());
                break;
            case "padding_top":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingTop());
                view.setPadding(view.getPaddingLeft(), requireInt(raw), view.getPaddingRight(), view.getPaddingBottom());
                break;
            case "padding_right":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingRight());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), requireInt(raw), view.getPaddingBottom());
                break;
            case "padding_bottom":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingBottom());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), view.getPaddingRight(), requireInt(raw));
                break;
            case "margin_left":
            case "margin_top":
            case "margin_right":
            case "margin_bottom": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (!(lp instanceof ViewGroup.MarginLayoutParams)) {
                    throw new IllegalStateException("LayoutParams does not support margins");
                }
                ViewGroup.MarginLayoutParams mlp = (ViewGroup.MarginLayoutParams) lp;
                int v = requireInt(raw);
                int l = mlp.leftMargin;
                int t = mlp.topMargin;
                int r = mlp.rightMargin;
                int b = mlp.bottomMargin;
                if ("margin_left".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, l);
                    l = v;
                } else if ("margin_top".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, t);
                    t = v;
                } else if ("margin_right".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, r);
                    r = v;
                } else {
                    if (recordUndo) saveOnce(nodeId, key, b);
                    b = v;
                }
                // setMargins() clears relative start/end margin override flags so RTL layouts respect the live edit
                mlp.setMargins(l, t, r, b);
                view.setLayoutParams(mlp);
                break;
            }
            case "bg_color": {
                Integer color = ViewInspector.parseColor(String.valueOf(raw));
                if (color == null) throw new IllegalArgumentException("Invalid color: " + raw);
                if (recordUndo) saveOnce(nodeId, key, view.getBackground());
                view.setBackground(new ColorDrawable(color));
                break;
            }
            case "alpha":
                if (recordUndo) saveOnce(nodeId, key, view.getAlpha());
                view.setAlpha(Math.max(0f, Math.min(1f, requireFiniteFloat(raw))));
                break;
            case "text": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                if (recordUndo) saveOnce(nodeId, key, tv.getText());
                tv.setText(String.valueOf(raw));
                break;
            }
            case "text_color": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                Integer color = ViewInspector.parseColor(String.valueOf(raw));
                if (color == null) throw new IllegalArgumentException("Invalid color: " + raw);
                if (recordUndo) {
                    ColorStateList csl = tv.getTextColors();
                    saveOnce(nodeId, key, csl != null ? csl : ViewInspector.formatColor(tv.getCurrentTextColor()));
                }
                tv.setTextColor(color);
                break;
            }
            case "text_size_sp": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                if (recordUndo) saveOnce(nodeId, key, ViewInspector.pxToSp(view, tv.getTextSize()));
                tv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, Math.max(1f, requireFiniteFloat(raw)));
                break;
            }
            case "scale_x":
                if (recordUndo) saveOnce(nodeId, key, view.getScaleX());
                view.setScaleX(requireFiniteFloat(raw));
                break;
            case "scale_y":
                if (recordUndo) saveOnce(nodeId, key, view.getScaleY());
                view.setScaleY(requireFiniteFloat(raw));
                break;
            case "rotation":
                if (recordUndo) saveOnce(nodeId, key, view.getRotation());
                view.setRotation(requireFiniteFloat(raw));
                break;
            case "rotation_x":
                if (recordUndo) saveOnce(nodeId, key, view.getRotationX());
                view.setRotationX(requireFiniteFloat(raw));
                break;
            case "rotation_y":
                if (recordUndo) saveOnce(nodeId, key, view.getRotationY());
                view.setRotationY(requireFiniteFloat(raw));
                break;
            case "translation_x":
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationX());
                view.setTranslationX(requireFiniteFloat(raw));
                break;
            case "translation_y":
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationY());
                view.setTranslationY(requireFiniteFloat(raw));
                break;
            default:
                if (key.startsWith("custom:")) {
                    applyCustomProperty(nodeId, view, key.substring("custom:".length()), valueObj, recordUndo);
                } else {
                    throw new IllegalArgumentException("Unsupported property: " + key);
                }
        }
        view.requestLayout();
        view.invalidate();
    }

    private static void applyCustomProperty(long nodeId, View view, String propName, JSONObject valueObj, boolean recordUndo) throws Exception {
        String valType = valueObj.optString("type");
        Object raw = valueObj.opt("val");
        if (recordUndo) {
            Object cur = ComposeInspector.invokeZeroArg(view, "get" + propName);
            if (cur == null) cur = ComposeInspector.invokeZeroArg(view, "is" + propName);
            saveOnce(nodeId, "custom:" + propName, cur);
        }
        Object converted = raw;
        if ("Color".equals(valType)) {
            Integer c = ViewInspector.parseColor(String.valueOf(raw));
            if (c == null) throw new IllegalArgumentException("Invalid custom color: " + raw);
            converted = c;
        }
        invokeCustomSetter(view, propName, converted);
    }

    private static void invokeCustomSetter(View view, String propName, Object val) throws Exception {
        String setterName = "set" + propName;
        Class<?> cls = view.getClass();
        while (cls != null && !ViewInspector.isFrameworkClass(cls)) {
            for (Method m : cls.getDeclaredMethods()) {
                if (!setterName.equals(m.getName()) || m.getParameterTypes().length != 1) continue;
                Class<?> p = m.getParameterTypes()[0];
                m.setAccessible(true);
                if ((p == int.class || p == Integer.class) && val instanceof Number) {
                    m.invoke(view, ((Number) val).intValue());
                    return;
                } else if ((p == float.class || p == Float.class) && val instanceof Number) {
                    m.invoke(view, ((Number) val).floatValue());
                    return;
                } else if ((p == boolean.class || p == Boolean.class) && val instanceof Boolean) {
                    m.invoke(view, val);
                    return;
                } else if (p == String.class) {
                    m.invoke(view, String.valueOf(val));
                    return;
                }
            }
            cls = cls.getSuperclass();
        }
        throw new NoSuchMethodException("Setter not found: " + setterName);
    }

    private static Method findFloatSetter(Class<?> cls, String name) {
        Class<?> c = cls;
        while (c != null) {
            try {
                Method m = c.getDeclaredMethod(name, float.class);
                m.setAccessible(true);
                return m;
            } catch (NoSuchMethodException ignored) {
                c = c.getSuperclass();
            }
        }
        return null;
    }

    private static void applyToComposeNode(long nodeId, Object layoutNode, String key, JSONObject valueObj, boolean recordUndo) throws Exception {
        Object ownedLayer = ComposeInspector.findOwnedLayer(layoutNode);
        Object layerTarget = ComposeInspector.unwrapLayerTarget(ownedLayer);
        if (layerTarget == null) {
            throw new IllegalStateException("该 Compose 节点没有可热改的 GraphicsLayer");
        }
        float v = requireFiniteFloat(valueObj.opt("val"));
        String getter;
        String setter;
        switch (key) {
            case "alpha":
                getter = "getAlpha";
                setter = "setAlpha";
                v = Math.max(0f, Math.min(1f, v));
                break;
            case "scale_x": getter = "getScaleX"; setter = "setScaleX"; break;
            case "scale_y": getter = "getScaleY"; setter = "setScaleY"; break;
            case "rotation": getter = "getRotationZ"; setter = "setRotationZ"; break;
            case "translation_x": getter = "getTranslationX"; setter = "setTranslationX"; break;
            case "translation_y": getter = "getTranslationY"; setter = "setTranslationY"; break;
            default:
                throw new IllegalArgumentException("Compose property '" + key + "' is read-only in zero-intrusion mode");
        }
        if (recordUndo) {
            Object cur = ComposeInspector.invokeZeroArg(layerTarget, getter);
            if (cur instanceof Number) saveOnce(nodeId, key, ((Number) cur).floatValue());
        }
        Method m = findFloatSetter(layerTarget.getClass(), setter);
        if (m == null) {
            throw new NoSuchMethodException("Compose layer setter not found: " + setter);
        }
        m.invoke(layerTarget, v);
        ComposeInspector.invokeZeroArg(ownedLayer, "invalidate");
        ComposeInspector.invokeFirstZeroArg(layoutNode, "invalidateLayer$ui", "invalidateLayer$ui_release");
        Object owner = ComposeInspector.invokeFirstZeroArg(layoutNode, "getOwner$ui", "getOwner$ui_release");
        if (owner == null) {
            owner = ComposeInspector.readField(layoutNode, "owner");
        }
        if (owner instanceof View) {
            ((View) owner).invalidate();
        }
    }

    private static JSONObject wrapPrimitive(Object v) {
        try {
            JSONObject obj = new JSONObject();
            if (v instanceof Integer || v instanceof Long) {
                obj.put("type", "Int");
                obj.put("val", v);
            } else if (v instanceof Float || v instanceof Double) {
                obj.put("type", "Float");
                obj.put("val", v);
            } else if (v instanceof Boolean) {
                obj.put("type", "Bool");
                obj.put("val", v);
            } else if (v instanceof String) {
                obj.put("type", ((String) v).startsWith("#") ? "Color" : "String");
                obj.put("val", v);
            } else {
                return null;
            }
            return obj;
        } catch (Throwable ignored) {
            return null;
        }
    }
}
