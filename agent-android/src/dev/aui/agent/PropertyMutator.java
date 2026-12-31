package dev.aui.agent;

import android.content.res.ColorStateList;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.util.TypedValue;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ImageView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Applies live in-memory property mutations on the main thread and records original values
 * so every edit can be cleanly undone (single property, single node, or all nodes) without
 * touching source code.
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

    /** Exact raw px text size baseline immune to Android 14+ non-linear sp/px scaling drift. */
    static final class SavedTextSizePx {
        final float px;

        SavedTextSizePx(float px) {
            this.px = px;
        }
    }

    /** Captures horizontal margin plus RTL relative start/end state so reset restores RTL cleanly. */
    static final class SavedHorizontalMargin {
        final int value;
        final boolean wasRelative;
        final int origStart;
        final int origEnd;

        SavedHorizontalMargin(int value, boolean wasRelative, int origStart, int origEnd) {
            this.value = value;
            this.wasRelative = wasRelative;
            this.origStart = origStart;
            this.origEnd = origEnd;
        }
    }

    /**
     * Thin adapter isolating Android View getters/setters from PropertyMutator's validation,
     * baseline-recording, and single-property restore logic so Host-JVM tests exercise the
     * exact production state machine.
     */
    interface ViewAdapter {
        Object getBackground();
        void setBackground(Object drawableOrNull);
        void setBackgroundColor(int argb);
        float getTextSizePx();
        void setTextSizeSp(float sp);
        void setTextSizePx(float px);
        CharSequence getText();
        void setText(CharSequence text);
        boolean isMarginRelative();
        int getMarginStart();
        int getMarginEnd();
        int getMarginLeft();
        int getMarginTop();
        int getMarginRight();
        int getMarginBottom();
        void setMargins(int l, int t, int r, int b);
        void setTopMargin(int t);
        void setBottomMargin(int b);
        void restoreRelativeMargins(int start, int end);
        void requestLayoutAndInvalidate();
        default void invalidateOnly() {
            requestLayoutAndInvalidate();
        }
    }

    /** Returns true for pure visual/render-only properties that need invalidate() without requestLayout(). */
    static boolean isRenderOnlyProperty(String key) {
        if (key == null) return false;
        switch (key) {
            case "alpha":
            case "bg_color":
            case "text_color":
            case "rotation":
            case "rotation_x":
            case "rotation_y":
            case "scale_x":
            case "scale_y":
            case "translation_x":
            case "translation_y":
                return true;
            default:
                return false;
        }
    }

    private PropertyMutator() {}

    /** Removes baseline entries whose target View/ComposeNode was already GC'd to avoid retaining Drawables/Activities. */
    public static void purgeDeadBaselines() {
        NodeRegistry.expungeStale();
        synchronized (ORIGINALS) {
            Iterator<Map.Entry<String, SavedProp>> it = ORIGINALS.entrySet().iterator();
            while (it.hasNext()) {
                if (NodeRegistry.get(it.next().getValue().nodeId) == null) {
                    it.remove();
                }
            }
        }
    }

    /** Returns live node IDs that currently hold in-memory mutations (single source of truth for desktop UI). */
    public static JSONArray getAliveDirtyNodeIds() {
        purgeDeadBaselines();
        Set<Long> ids = new LinkedHashSet<>();
        synchronized (ORIGINALS) {
            for (SavedProp saved : ORIGINALS.values()) {
                ids.add(saved.nodeId);
            }
        }
        JSONArray arr = new JSONArray();
        for (Long id : ids) {
            arr.put(id.longValue());
        }
        return arr;
    }

    static String canonicalKey(String key) {
        if ("width_mode".equals(key)) return "width";
        if ("height_mode".equals(key)) return "height";
        return key;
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
        } else if (target instanceof ViewAdapter) {
            applyToAdapter(nodeId, (ViewAdapter) target, key, valueObj, true);
        } else {
            applyToComposeNode(nodeId, target, key, valueObj, true);
        }
    }

    /** Restores a single mutated property on {@code nodeId} back to its original baseline object/value. */
    public static int resetProperty(long nodeId, String key) {
        purgeDeadBaselines();
        if (key == null || key.isEmpty()) return 0;
        String canon = canonicalKey(key);
        SavedProp saved;
        synchronized (ORIGINALS) {
            saved = ORIGINALS.remove(nodeId + "|" + canon);
            if (saved == null && !canon.equals(key)) {
                saved = ORIGINALS.remove(nodeId + "|" + key);
            }
        }
        if (saved == null) return 0;
        return restoreSaved(saved) ? 1 : 0;
    }

    public static int resetNode(long nodeId) {
        purgeDeadBaselines();
        List<SavedProp> toRestore = new ArrayList<>();
        synchronized (ORIGINALS) {
            Iterator<Map.Entry<String, SavedProp>> it = ORIGINALS.entrySet().iterator();
            while (it.hasNext()) {
                SavedProp saved = it.next().getValue();
                if (saved.nodeId == nodeId) {
                    toRestore.add(saved);
                    it.remove();
                }
            }
        }
        int restored = 0;
        for (SavedProp saved : toRestore) {
            if (restoreSaved(saved)) restored++;
        }
        return restored;
    }

    public static int resetAll() {
        purgeDeadBaselines();
        List<SavedProp> toRestore;
        synchronized (ORIGINALS) {
            toRestore = new ArrayList<>(ORIGINALS.values());
            ORIGINALS.clear();
        }
        int restored = 0;
        for (SavedProp saved : toRestore) {
            if (restoreSaved(saved)) restored++;
        }
        return restored;
    }

    private static SavedHorizontalMargin buildHorizontalBaseline(
            long nodeId, String key, int value, boolean wasRel, int origStart, int origEnd) {
        if (!wasRel) {
            String other = "margin_left".equals(key) ? "margin_right" : "margin_left";
            synchronized (ORIGINALS) {
                SavedProp otherProp = ORIGINALS.get(nodeId + "|" + other);
                if (otherProp != null && otherProp.originalValue instanceof SavedHorizontalMargin) {
                    SavedHorizontalMargin prev = (SavedHorizontalMargin) otherProp.originalValue;
                    if (prev.wasRelative) {
                        return new SavedHorizontalMargin(value, true, prev.origStart, prev.origEnd);
                    }
                }
            }
        }
        return new SavedHorizontalMargin(value, wasRel, origStart, origEnd);
    }

    private static boolean hasOtherDirtyHorizontalMargin(long nodeId, String restoredKey) {
        String other = "margin_left".equals(restoredKey) ? "margin_right" : "margin_left";
        synchronized (ORIGINALS) {
            return ORIGINALS.containsKey(nodeId + "|" + other);
        }
    }

    private static boolean restoreSaved(SavedProp saved) {
        Object target = NodeRegistry.get(saved.nodeId);
        if (target == null) return false;
        try {
            if (target instanceof View) {
                return restoreView(saved, (View) target);
            }
            if (target instanceof ViewAdapter) {
                return restoreAdapter(saved, (ViewAdapter) target);
            }
            JSONObject wrapped = wrapPrimitive(saved.originalValue);
            if (wrapped != null) {
                applyToComposeNode(saved.nodeId, target, saved.key, wrapped, false);
                return true;
            }
        } catch (Throwable ignored) {}
        return false;
    }

    private static boolean restoreView(SavedProp saved, View v) throws Exception {
        if ("bg_color".equals(saved.key)) {
            v.setBackground(saved.originalValue == NULL_SENTINEL ? null : (Drawable) saved.originalValue);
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
        if ("text_size_sp".equals(saved.key) && v instanceof TextView && saved.originalValue instanceof SavedTextSizePx) {
            ((TextView) v).setTextSize(TypedValue.COMPLEX_UNIT_PX, ((SavedTextSizePx) saved.originalValue).px);
            v.requestLayout();
            v.invalidate();
            return true;
        }
        if (("margin_left".equals(saved.key) || "margin_right".equals(saved.key))
                && saved.originalValue instanceof SavedHorizontalMargin) {
            ViewGroup.LayoutParams lp = v.getLayoutParams();
            if (!(lp instanceof ViewGroup.MarginLayoutParams)) return false;
            ViewGroup.MarginLayoutParams mlp = (ViewGroup.MarginLayoutParams) lp;
            SavedHorizontalMargin shm = (SavedHorizontalMargin) saved.originalValue;
            if ("margin_left".equals(saved.key)) {
                mlp.leftMargin = shm.value;
            } else {
                mlp.rightMargin = shm.value;
            }
            if (shm.wasRelative && !hasOtherDirtyHorizontalMargin(saved.nodeId, saved.key)) {
                mlp.setMarginStart(shm.origStart);
                mlp.setMarginEnd(shm.origEnd);
            }
            v.setLayoutParams(mlp);
            v.requestLayout();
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
        return false;
    }

    private static boolean restoreAdapter(SavedProp saved, ViewAdapter a) throws Exception {
        if ("bg_color".equals(saved.key)) {
            a.setBackground(saved.originalValue == NULL_SENTINEL ? null : saved.originalValue);
            a.invalidateOnly();
            return true;
        }
        if ("text".equals(saved.key)) {
            a.setText(saved.originalValue == NULL_SENTINEL ? "" : (CharSequence) saved.originalValue);
            a.requestLayoutAndInvalidate();
            return true;
        }
        if ("text_size_sp".equals(saved.key) && saved.originalValue instanceof SavedTextSizePx) {
            a.setTextSizePx(((SavedTextSizePx) saved.originalValue).px);
            a.requestLayoutAndInvalidate();
            return true;
        }
        if (("margin_left".equals(saved.key) || "margin_right".equals(saved.key))
                && saved.originalValue instanceof SavedHorizontalMargin) {
            SavedHorizontalMargin shm = (SavedHorizontalMargin) saved.originalValue;
            int l = "margin_left".equals(saved.key) ? shm.value : a.getMarginLeft();
            int r = "margin_right".equals(saved.key) ? shm.value : a.getMarginRight();
            a.setMargins(l, a.getMarginTop(), r, a.getMarginBottom());
            if (shm.wasRelative && !hasOtherDirtyHorizontalMargin(saved.nodeId, saved.key)) {
                a.restoreRelativeMargins(shm.origStart, shm.origEnd);
            }
            a.requestLayoutAndInvalidate();
            return true;
        }
        if (saved.key.startsWith("custom:")) {
            Object restored = saved.originalValue == NULL_SENTINEL ? null : saved.originalValue;
            invokeCustomSetter(a, saved.key.substring("custom:".length()), restored);
            a.requestLayoutAndInvalidate();
            return true;
        }
        JSONObject wrapped = wrapPrimitive(saved.originalValue);
        if (wrapped != null) {
            applyToAdapter(saved.nodeId, a, saved.key, wrapped, false);
            return true;
        }
        return false;
    }

    private static void applyToAdapter(long nodeId, ViewAdapter a, String key, JSONObject valueObj, boolean recordUndo) throws Exception {
        Object raw = valueObj.opt("val");
        switch (key) {
            case "bg_color": {
                Integer color = ViewInspector.parseColor(raw == null || raw == JSONObject.NULL ? null : String.valueOf(raw));
                if (color == null) throw new IllegalArgumentException("Invalid color: " + raw);
                if (recordUndo) saveOnce(nodeId, key, a.getBackground());
                a.setBackgroundColor(color);
                break;
            }
            case "text": {
                String next = (raw == null || raw == JSONObject.NULL) ? "" : String.valueOf(raw);
                if (recordUndo) saveOnce(nodeId, key, a.getText());
                a.setText(next);
                break;
            }
            case "text_size_sp": {
                float nextSp = Math.max(1f, requireFiniteFloat(raw));
                if (recordUndo) saveOnce(nodeId, key, new SavedTextSizePx(a.getTextSizePx()));
                a.setTextSizeSp(nextSp);
                break;
            }
            case "margin_left":
            case "margin_right": {
                int v = requireInt(raw);
                boolean wasRel = a.isMarginRelative();
                int origStart = wasRel ? a.getMarginStart() : 0;
                int origEnd = wasRel ? a.getMarginEnd() : 0;
                int l = a.getMarginLeft();
                int r = a.getMarginRight();
                if ("margin_left".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, buildHorizontalBaseline(nodeId, key, l, wasRel, origStart, origEnd));
                    l = v;
                } else {
                    if (recordUndo) saveOnce(nodeId, key, buildHorizontalBaseline(nodeId, key, r, wasRel, origStart, origEnd));
                    r = v;
                }
                a.setMargins(l, a.getMarginTop(), r, a.getMarginBottom());
                break;
            }
            case "margin_top": {
                int v = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, a.getMarginTop());
                a.setTopMargin(v);
                break;
            }
            case "margin_bottom": {
                int v = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, a.getMarginBottom());
                a.setBottomMargin(v);
                break;
            }
            default:
                if (key.startsWith("custom:")) {
                    applyCustomProperty(nodeId, a, key.substring("custom:".length()), valueObj, recordUndo);
                } else {
                    throw new IllegalArgumentException("Unsupported adapter property: " + key);
                }
        }
        if (isRenderOnlyProperty(key)) {
            a.invalidateOnly();
        } else {
            a.requestLayoutAndInvalidate();
        }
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

    private static int parseStrictVisibility(Object raw) {
        if (raw == null || raw == JSONObject.NULL) {
            throw new IllegalArgumentException("Expected visibility string, got null");
        }
        String s = String.valueOf(raw);
        if ("VISIBLE".equalsIgnoreCase(s)) return View.VISIBLE;
        if ("INVISIBLE".equalsIgnoreCase(s)) return View.INVISIBLE;
        if ("GONE".equalsIgnoreCase(s)) return View.GONE;
        throw new IllegalArgumentException("Invalid visibility: " + s);
    }

    private static void saveOnce(long nodeId, String key, Object currentVal) {
        String mapKey = nodeId + "|" + key;
        synchronized (ORIGINALS) {
            if (!ORIGINALS.containsKey(mapKey)) {
                ORIGINALS.put(mapKey, new SavedProp(nodeId, key, currentVal != null ? currentVal : NULL_SENTINEL));
            }
        }
    }

    private static void applyToView(long nodeId, View view, String key, JSONObject valueObj, boolean recordUndo) throws Exception {
        Object raw = valueObj.opt("val");
        switch (key) {
            case "width": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, lp.width);
                lp.width = next;
                view.setLayoutParams(lp);
                break;
            }
            case "height": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, lp.height);
                lp.height = next;
                view.setLayoutParams(lp);
                break;
            }
            case "width_mode":
            case "height_mode": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (lp == null) throw new IllegalStateException("View has no LayoutParams");
                if (raw == null || raw == JSONObject.NULL) {
                    throw new IllegalArgumentException("Expected layout mode string");
                }
                boolean isW = "width_mode".equals(key);
                String mode = String.valueOf(raw);
                int nextDim;
                if ("MATCH_PARENT".equalsIgnoreCase(mode)) {
                    nextDim = ViewGroup.LayoutParams.MATCH_PARENT;
                } else if ("WRAP_CONTENT".equalsIgnoreCase(mode)) {
                    nextDim = ViewGroup.LayoutParams.WRAP_CONTENT;
                } else if ("FIXED".equalsIgnoreCase(mode)) {
                    nextDim = Math.max(0, isW ? view.getWidth() : view.getHeight());
                } else {
                    throw new IllegalArgumentException("Invalid layout mode: " + mode);
                }
                if (recordUndo) saveOnce(nodeId, isW ? "width" : "height", isW ? lp.width : lp.height);
                if (isW) lp.width = nextDim;
                else lp.height = nextDim;
                view.setLayoutParams(lp);
                break;
            }
            case "clip_children": {
                if (!(view instanceof ViewGroup)) throw new IllegalArgumentException("Not a ViewGroup");
                ViewGroup vg = (ViewGroup) view;
                boolean next = Boolean.TRUE.equals(raw);
                if (recordUndo) saveOnce(nodeId, key, vg.getClipChildren());
                vg.setClipChildren(next);
                break;
            }
            case "clip_to_padding": {
                if (!(view instanceof ViewGroup)) throw new IllegalArgumentException("Not a ViewGroup");
                ViewGroup vg = (ViewGroup) view;
                boolean next = Boolean.TRUE.equals(raw);
                if (recordUndo) saveOnce(nodeId, key, vg.getClipToPadding());
                vg.setClipToPadding(next);
                break;
            }
            case "elevation": {
                float next = Math.max(0f, requireFiniteFloat(raw));
                if (recordUndo) saveOnce(nodeId, key, view.getElevation());
                view.setElevation(next);
                break;
            }
            case "scale_type": {
                if (!(view instanceof ImageView)) throw new IllegalArgumentException("Not an ImageView");
                ImageView iv = (ImageView) view;
                ImageView.ScaleType next = ImageView.ScaleType.valueOf(String.valueOf(raw));
                if (recordUndo) saveOnce(nodeId, key, iv.getScaleType().name());
                iv.setScaleType(next);
                break;
            }
            case "max_lines": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                int next = Math.max(1, requireInt(raw));
                if (recordUndo) saveOnce(nodeId, key, tv.getMaxLines());
                tv.setMaxLines(next);
                break;
            }
            case "include_font_padding": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                boolean next = Boolean.TRUE.equals(raw);
                if (recordUndo) saveOnce(nodeId, key, tv.getIncludeFontPadding());
                tv.setIncludeFontPadding(next);
                break;
            }
            case "visibility": {
                int next = parseStrictVisibility(raw);
                if (recordUndo) saveOnce(nodeId, key, ViewInspector.visibilityName(view.getVisibility()));
                view.setVisibility(next);
                break;
            }
            case "padding_left": {
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingLeft());
                view.setPadding(next, view.getPaddingTop(), view.getPaddingRight(), view.getPaddingBottom());
                break;
            }
            case "padding_top": {
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingTop());
                view.setPadding(view.getPaddingLeft(), next, view.getPaddingRight(), view.getPaddingBottom());
                break;
            }
            case "padding_right": {
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingRight());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), next, view.getPaddingBottom());
                break;
            }
            case "padding_bottom": {
                int next = requireInt(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getPaddingBottom());
                view.setPadding(view.getPaddingLeft(), view.getPaddingTop(), view.getPaddingRight(), next);
                break;
            }
            case "margin_left":
            case "margin_right": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (!(lp instanceof ViewGroup.MarginLayoutParams)) {
                    throw new IllegalStateException("LayoutParams does not support margins");
                }
                ViewGroup.MarginLayoutParams mlp = (ViewGroup.MarginLayoutParams) lp;
                int v = requireInt(raw);
                boolean wasRel = mlp.isMarginRelative();
                int origStart = wasRel ? mlp.getMarginStart() : 0;
                int origEnd = wasRel ? mlp.getMarginEnd() : 0;
                int l = mlp.leftMargin;
                int r = mlp.rightMargin;
                if ("margin_left".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, buildHorizontalBaseline(nodeId, key, l, wasRel, origStart, origEnd));
                    l = v;
                } else {
                    if (recordUndo) saveOnce(nodeId, key, buildHorizontalBaseline(nodeId, key, r, wasRel, origStart, origEnd));
                    r = v;
                }
                // setMargins() clears relative start/end override so live edit applies immediately; baseline keeps RTL state
                mlp.setMargins(l, mlp.topMargin, r, mlp.bottomMargin);
                view.setLayoutParams(mlp);
                break;
            }
            case "margin_top":
            case "margin_bottom": {
                ViewGroup.LayoutParams lp = view.getLayoutParams();
                if (!(lp instanceof ViewGroup.MarginLayoutParams)) {
                    throw new IllegalStateException("LayoutParams does not support margins");
                }
                ViewGroup.MarginLayoutParams mlp = (ViewGroup.MarginLayoutParams) lp;
                int v = requireInt(raw);
                if ("margin_top".equals(key)) {
                    if (recordUndo) saveOnce(nodeId, key, mlp.topMargin);
                    mlp.topMargin = v;
                } else {
                    if (recordUndo) saveOnce(nodeId, key, mlp.bottomMargin);
                    mlp.bottomMargin = v;
                }
                // Direct vertical margin mutation preserves relative start/end RTL flags
                view.setLayoutParams(mlp);
                break;
            }
            case "bg_color": {
                Integer color = ViewInspector.parseColor(raw == null || raw == JSONObject.NULL ? null : String.valueOf(raw));
                if (color == null) throw new IllegalArgumentException("Invalid color: " + raw);
                if (recordUndo) saveOnce(nodeId, key, view.getBackground());
                view.setBackground(new ColorDrawable(color));
                break;
            }
            case "alpha": {
                float next = Math.max(0f, Math.min(1f, requireFiniteFloat(raw)));
                if (recordUndo) saveOnce(nodeId, key, view.getAlpha());
                view.setAlpha(next);
                break;
            }
            case "text": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                String next = (raw == null || raw == JSONObject.NULL) ? "" : String.valueOf(raw);
                if (recordUndo) saveOnce(nodeId, key, tv.getText());
                tv.setText(next);
                break;
            }
            case "text_color": {
                if (!(view instanceof TextView)) throw new IllegalArgumentException("Not a TextView");
                TextView tv = (TextView) view;
                Integer color = ViewInspector.parseColor(raw == null || raw == JSONObject.NULL ? null : String.valueOf(raw));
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
                float nextSp = Math.max(1f, requireFiniteFloat(raw));
                if (recordUndo) saveOnce(nodeId, key, new SavedTextSizePx(tv.getTextSize()));
                tv.setTextSize(TypedValue.COMPLEX_UNIT_SP, nextSp);
                break;
            }
            case "scale_x": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getScaleX());
                view.setScaleX(next);
                break;
            }
            case "scale_y": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getScaleY());
                view.setScaleY(next);
                break;
            }
            case "rotation": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getRotation());
                view.setRotation(next);
                break;
            }
            case "rotation_x": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getRotationX());
                view.setRotationX(next);
                break;
            }
            case "rotation_y": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getRotationY());
                view.setRotationY(next);
                break;
            }
            case "translation_x": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationX());
                view.setTranslationX(next);
                break;
            }
            case "translation_y": {
                float next = requireFiniteFloat(raw);
                if (recordUndo) saveOnce(nodeId, key, view.getTranslationY());
                view.setTranslationY(next);
                break;
            }
            default:
                if (key.startsWith("custom:")) {
                    applyCustomProperty(nodeId, view, key.substring("custom:".length()), valueObj, recordUndo);
                } else {
                    throw new IllegalArgumentException("Unsupported property: " + key);
                }
        }
        if (!isRenderOnlyProperty(key)) {
            view.requestLayout();
        }
        view.invalidate();
    }

    private static void applyCustomProperty(long nodeId, Object target, String propName, JSONObject valueObj, boolean recordUndo) throws Exception {
        String valType = valueObj.optString("type");
        Object raw = valueObj.opt("val");
        if (raw == JSONObject.NULL) {
            raw = null;
        }
        Object converted = raw;
        if ("Color".equals(valType)) {
            Integer c = ViewInspector.parseColor(raw != null ? String.valueOf(raw) : null);
            if (c == null) throw new IllegalArgumentException("Invalid custom color: " + raw);
            converted = c;
        }
        // Validate setter exists and accepts converted value BEFORE recording undo baseline
        Method setter = findCustomSetter(target, propName, converted);
        if (setter == null) {
            throw new NoSuchMethodException("Setter not found: set" + propName);
        }
        if (recordUndo) {
            Object cur = ComposeInspector.invokeZeroArg(target, "get" + propName);
            if (cur == null) cur = ComposeInspector.invokeZeroArg(target, "is" + propName);
            saveOnce(nodeId, "custom:" + propName, cur);
        }
        invokeResolvedCustomSetter(setter, target, converted);
    }

    private static Method findCustomSetter(Object target, String propName, Object val) {
        String setterName = "set" + propName;
        Class<?> cls = target.getClass();
        while (cls != null && !ViewInspector.isFrameworkClass(cls)) {
            for (Method m : cls.getDeclaredMethods()) {
                if (!setterName.equals(m.getName()) || m.getParameterTypes().length != 1) continue;
                Class<?> p = m.getParameterTypes()[0];
                if ((p == int.class || p == Integer.class) && val instanceof Number) return m;
                if ((p == float.class || p == Float.class) && val instanceof Number) return m;
                if ((p == boolean.class || p == Boolean.class) && val instanceof Boolean) return m;
                if (p == String.class) return m;
            }
            cls = cls.getSuperclass();
        }
        return null;
    }

    private static void invokeResolvedCustomSetter(Method m, Object target, Object val) throws Exception {
        m.setAccessible(true);
        Class<?> p = m.getParameterTypes()[0];
        if ((p == int.class || p == Integer.class) && val instanceof Number) {
            m.invoke(target, ((Number) val).intValue());
        } else if ((p == float.class || p == Float.class) && val instanceof Number) {
            m.invoke(target, ((Number) val).floatValue());
        } else if ((p == boolean.class || p == Boolean.class) && val instanceof Boolean) {
            m.invoke(target, val);
        } else if (p == String.class) {
            m.invoke(target, val == null ? null : String.valueOf(val));
        } else {
            throw new IllegalArgumentException("Incompatible value for " + m.getName() + ": " + val);
        }
    }

    static void invokeCustomSetter(Object target, String propName, Object val) throws Exception {
        Method m = findCustomSetter(target, propName, val);
        if (m == null) {
            throw new NoSuchMethodException("Setter not found: set" + propName);
        }
        invokeResolvedCustomSetter(m, target, val);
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
        Method m = findFloatSetter(layerTarget.getClass(), setter);
        if (m == null) {
            throw new NoSuchMethodException("Compose layer setter not found: " + setter);
        }
        if (recordUndo) {
            Object cur = ComposeInspector.invokeZeroArg(layerTarget, getter);
            if (cur instanceof Number) saveOnce(nodeId, key, ((Number) cur).floatValue());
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
