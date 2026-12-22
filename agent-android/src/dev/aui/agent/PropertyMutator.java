package dev.aui.agent;

import android.content.res.ColorStateList;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;

import org.json.JSONObject;

import java.lang.reflect.Method;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * Applies live in-memory property mutations on the main thread and records original values
 * so every edit can be cleanly undone without touching source code.
 */
public final class PropertyMutator {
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
    private static void purgeDeadBaselines() {
        Iterator<Map.Entry<String, SavedProp>> it = ORIGINALS.entrySet().iterator();
        while (it.hasNext()) {
            if (NodeRegistry.get(it.next().getValue().nodeId) == null) {
                it.remove();
            }
        }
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
                    v.setBackground((Drawable) saved.originalValue);
                    v.invalidate();
                    return true;
                }
                if ("text".equals(saved.key) && v instanceof TextView) {
                    ((TextView) v).setText((CharSequence) saved.originalValue);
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
                    invokeCustomSetter(v, saved.key.substring("custom:".length()), saved.originalValue);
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

    private static void saveOnce(long nodeId, String key, Object currentVal) {
        String mapKey = nodeId + "|" + key;
        if (!ORIGINALS.containsKey(mapKey)) {
            ORIGINALS.put(mapKey, new SavedProp(nodeId, key, currentVal));
        }
    }

    private static void applyToView(long nodeId, View view, String key, JSONObject valueObj, boolean recordUndo) throws Exception {
        Object raw = valueObj.get("val");
        switch (key) {
            case "width": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                if (recordUndo) saveOnce(nodeId, key, lp.width);
                lp.width = ((Number) raw).intValue();
                view.setLayoutParams(lp);
                break;
            }
            case "height": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                if (recordUndo) saveOnce(nodeId, key, lp.height);
                lp.height = ((Number) raw).intValue();
                view.setLayoutParams(lp);
                break;
            }
            case "visibility": {
                if (recordUndo) saveOnce(nodeId, key, ViewInspector.visibilityName(view.getVisibility()));
                view.setVisibility(ViewInspector.parseVisibility(String.valueOf(raw)));
                break;
            }
            case "padding_left":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingLeft());
                view.setPadding(((Number) raw).intValue(), view.getPaddingTop(), view.getPaddingRight(), view.getPaddingBottom());
                break;
            case "padding_top":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingTop());
                view.setPadding(view.getPaddingLeft(), ((Number) raw).intValue(), view.getPaddingRight(), view.getPaddingBottom());
                break;
            case "padding_right":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingRight());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), ((Number) raw).intValue(), view.getPaddingBottom());
                break;
            case "padding_bottom":
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingBottom());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), view.getPaddingRight(), ((Number) raw).intValue());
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
                int v = ((Number) raw).intValue();
                if ("margin_left".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, mlp.leftMargin);
                    mlp.leftMargin = v;
                } else if ("margin_top".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, mlp.topMargin);
                    mlp.topMargin = v;
                } else if ("margin_right".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, mlp.rightMargin);
                    mlp.rightMargin = v;
                } else {
                    if (recordUndo) saveOnce(nodeId, key, mlp.bottomMargin);
                    mlp.bottomMargin = v;
                }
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
                view.setAlpha(Math.max(0f, Math.min(1f, ((Number) raw).floatValue())));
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
                tv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, Math.max(1f, ((Number) raw).floatValue()));
                break;
            }
            case "scale_x":
                if (recordUndo) saveOnce(nodeId, key, view.getScaleX());
                view.setScaleX(((Number) raw).floatValue());
                break;
            case "scale_y":
                if (recordUndo) saveOnce(nodeId, key, view.getScaleY());
                view.setScaleY(((Number) raw).floatValue());
                break;
            case "rotation":
                if (recordUndo) saveOnce(nodeId, key, view.getRotation());
                view.setRotation(((Number) raw).floatValue());
                break;
            case "rotation_x":
                if (recordUndo) saveOnce(nodeId, key, view.getRotationX());
                view.setRotationX(((Number) raw).floatValue());
                break;
            case "rotation_y":
                if (recordUndo) saveOnce(nodeId, key, view.getRotationY());
                view.setRotationY(((Number) raw).floatValue());
                break;
            case "translation_x":
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationX());
                view.setTranslationX(((Number) raw).floatValue());
                break;
            case "translation_y":
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationY());
                view.setTranslationY(((Number) raw).floatValue());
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
        Object raw = valueObj.get("val");
        if (recordUndo) {
            Object cur = ComposeInspector.invokeZeroArg(view, "get" + propName);
            if (cur == null) cur = ComposeInspector.invokeZeroArg(view, "is" + propName);
            if (cur != null) saveOnce(nodeId, "custom:" + propName, cur);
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
        float v = ((Number) valueObj.get("val")).floatValue();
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
        ComposeInspector.invokeZeroArg(layoutNode, "invalidateLayer$ui_release");
        Object owner = ComposeInspector.invokeZeroArg(layoutNode, "getOwner$ui_release");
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
