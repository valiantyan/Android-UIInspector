package dev.aui.agent;

import android.util.JsonWriter;
import android.view.View;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.IOException;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Pure-reflection Jetpack Compose inspector (compatible with Compose 1.0–1.8+ on Android 8+).
 * Caches reflection lookups to avoid main-thread GC churn and never throws into the host app.
 */
public final class ComposeInspector {
    private static final String COMPOSE_VIEW_CLASS = "androidx.compose.ui.platform.AndroidComposeView";
    private static final Object MISSING = new Object();
    private static final ConcurrentHashMap<String, Object> METHOD_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Object> FIELD_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<ClassLoader, Object> POSITION_METHOD_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Boolean> COMPOSE_HOST_CACHE = new ConcurrentHashMap<>();

    private static final class SemanticsInfo {
        String text;
        String testTag;
        String role;
        String stateDesc;
        String toggleState;
        boolean disabled;
        boolean selected;
        boolean hasOnClick;
    }

    private ComposeInspector() {}

    public static boolean isComposeHostView(View view) {
        Class<?> cls = view.getClass();
        Boolean cached = COMPOSE_HOST_CACHE.get(cls);
        if (cached != null) return cached;
        boolean found = false;
        Class<?> c = cls;
        while (c != null) {
            if (COMPOSE_VIEW_CLASS.equals(c.getName())) {
                found = true;
                break;
            }
            c = c.getSuperclass();
        }
        if (COMPOSE_HOST_CACHE.size() < 512) {
            COMPOSE_HOST_CACHE.put(cls, found);
        }
        return found;
    }

    public static JSONArray collectPropertiesForNode(Object layoutNode) throws JSONException {
        if (layoutNode == null) return new JSONArray();
        int[] bounds = extractBounds(layoutNode, 0, 0);
        SemanticsInfo sem = extractSemanticsInfo(layoutNode);
        String sourceHint = extractComposeSourceHint(layoutNode);
        return collectComposeProperties(layoutNode, bounds, sem, sourceHint);
    }

    public static void writeComposeChildren(
            JsonWriter w,
            View composeView,
            int hostLeft,
            int hostTop,
            Map<View, String> fragmentMap,
            java.util.Set<View> embeddedInteropViews,
            int viewDepth,
            int[] budget,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            android.graphics.Rect scratchRect
    ) {
        try {
            Object rootLayoutNode = getRootLayoutNode(composeView);
            if (rootLayoutNode == null) return;
            writeLayoutNode(
                    w, rootLayoutNode, hostLeft, hostTop, 0, fragmentMap, embeddedInteropViews,
                    viewDepth, budget, includeProperties, propertyNodeId, scratchLoc, scratchRect);
        } catch (Throwable ignored) {}
    }

    private static void writeLayoutNode(
            JsonWriter w,
            Object layoutNode,
            int hostLeft,
            int hostTop,
            int depth,
            Map<View, String> fragmentMap,
            java.util.Set<View> embeddedInteropViews,
            int viewDepth,
            int[] budget,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            android.graphics.Rect scratchRect
    ) throws IOException, JSONException {
        if (layoutNode == null || depth > 48 || budget[0] <= 0) return;
        budget[0]--;

        long nodeId = NodeRegistry.idFor(layoutNode);
        int[] bounds = extractBounds(layoutNode, hostLeft, hostTop);
        SemanticsInfo sem = extractSemanticsInfo(layoutNode);
        String textPreview = sem.text;
        String sourceHint = extractComposeSourceHint(layoutNode);
        String simpleName = formatComposeSimpleName(sem, sourceHint);

        Object placedObj = invokeZeroArg(layoutNode, "isPlaced");
        boolean hasArea = bounds[2] > bounds[0] && bounds[3] > bounds[1];
        boolean visible = (placedObj instanceof Boolean)
                ? (((Boolean) placedObj) && hasArea)
                : hasArea;

        w.beginObject();
        w.name("node_id").value(nodeId);
        w.name("kind").value("ComposeNode");
        w.name("class_name").value(layoutNode.getClass().getName());
        w.name("simple_name").value(simpleName);
        if (sem.testTag != null && !sem.testTag.isEmpty()) {
            w.name("res_id_name").value(sem.testTag);
        }
        if (sourceHint != null) {
            w.name("compose_source").value(sourceHint);
        }
        if (textPreview != null && !textPreview.isEmpty()) {
            w.name("text_preview").value(textPreview);
        }
        w.name("bounds");
        w.beginObject();
        w.name("left").value(bounds[0]);
        w.name("top").value(bounds[1]);
        w.name("right").value(bounds[2]);
        w.name("bottom").value(bounds[3]);
        w.endObject();
        w.name("visible").value(visible);

        if (includeProperties || (propertyNodeId != 0L && nodeId == propertyNodeId)) {
            w.name("properties");
            ViewInspector.writeJsonArray(w, collectComposeProperties(layoutNode, bounds, sem, sourceHint));
        }

        w.name("children").beginArray();
        Object interopHolder = invokeZeroArg(layoutNode, "getInteropViewFactoryHolder$ui_release");
        if (interopHolder == null) {
            interopHolder = readField(layoutNode, "interopViewFactoryHolder");
        }
        if (interopHolder instanceof View && viewDepth < 64 && budget[0] > 0) {
            View holderView = (View) interopHolder;
            if (embeddedInteropViews != null) {
                embeddedInteropViews.add(holderView);
            }
            WindowCollector.writeViewNode(
                    w, holderView, fragmentMap, viewDepth + 1, budget,
                    includeProperties, propertyNodeId, scratchLoc, scratchRect);
        }
        for (Object child : getLayoutChildren(layoutNode)) {
            if (budget[0] <= 0) break;
            writeLayoutNode(
                    w, child, hostLeft, hostTop, depth + 1, fragmentMap, embeddedInteropViews,
                    viewDepth, budget, includeProperties, propertyNodeId, scratchLoc, scratchRect);
        }
        w.endArray();
        w.endObject();
    }

    private static Object getRootLayoutNode(View composeView) {
        Object root = invokeZeroArg(composeView, "getRoot");
        if (root == null) {
            root = readField(composeView, "root");
        }
        return root;
    }

    public static JSONArray collectComposeChildren(View composeView, int hostLeft, int hostTop) {
        return collectComposeChildren(composeView, hostLeft, hostTop, null, null, 0);
    }

    public static JSONArray collectComposeChildren(
            View composeView,
            int hostLeft,
            int hostTop,
            Map<View, String> fragmentMap,
            java.util.Set<View> embeddedInteropViews,
            int viewDepth
    ) {
        JSONArray children = new JSONArray();
        try {
            Object rootLayoutNode = getRootLayoutNode(composeView);
            if (rootLayoutNode == null) {
                return children;
            }
            JSONObject rootJson = buildLayoutNodeJson(
                    rootLayoutNode, hostLeft, hostTop, 0, fragmentMap, embeddedInteropViews, viewDepth);
            if (rootJson != null) {
                children.put(rootJson);
            }
        } catch (Throwable ignored) {
            // Safe degradation: host AndroidComposeView still remains inspectable as a View.
        }
        return children;
    }

    /** Lightweight structural + text signature for Compose in-page change detection. */
    public static long hashComposeTree(View composeView, long h, int[] budget) {
        try {
            Object rootLayoutNode = getRootLayoutNode(composeView);
            if (rootLayoutNode != null) {
                return hashLayoutNode(rootLayoutNode, h, 0, budget);
            }
        } catch (Throwable ignored) {}
        return h;
    }

    private static long hashLayoutNode(Object layoutNode, long h, int depth, int[] budget) {
        if (layoutNode == null || depth > 24 || budget[0] <= 0) {
            return h;
        }
        budget[0]--;
        h = ViewInspector.mix(h, System.identityHashCode(layoutNode));
        boolean placed = Boolean.TRUE.equals(invokeZeroArg(layoutNode, "isPlaced"));
        h = ViewInspector.mix(h, placed ? 1 : 0);
        if (!placed && depth > 0) {
            return h;
        }
        Object wObj = invokeZeroArg(layoutNode, "getWidth");
        Object hObj = invokeZeroArg(layoutNode, "getHeight");
        if (wObj instanceof Integer) h = ViewInspector.mix(h, (Integer) wObj);
        if (hObj instanceof Integer) h = ViewInspector.mix(h, (Integer) hObj);
        // Skip heavy Semantics string allocations during periodic polling
        List<Object> children = getLayoutChildren(layoutNode);
        h = ViewInspector.mix(h, children.size());
        for (Object child : children) {
            if (budget[0] <= 0) break;
            h = hashLayoutNode(child, h, depth + 1, budget);
        }
        return h;
    }

    public static JSONObject buildLayoutNodeJson(Object layoutNode, int hostLeft, int hostTop, int depth) throws JSONException {
        return buildLayoutNodeJson(layoutNode, hostLeft, hostTop, depth, null, null, 0);
    }

    private static JSONObject buildLayoutNodeJson(
            Object layoutNode,
            int hostLeft,
            int hostTop,
            int depth,
            Map<View, String> fragmentMap,
            java.util.Set<View> embeddedInteropViews,
            int viewDepth
    ) throws JSONException {
        if (layoutNode == null || depth > 48) return null;

        long nodeId = NodeRegistry.idFor(layoutNode);
        int[] bounds = extractBounds(layoutNode, hostLeft, hostTop);
        SemanticsInfo sem = extractSemanticsInfo(layoutNode);
        String textPreview = sem.text;
        String sourceHint = extractComposeSourceHint(layoutNode);

        String simpleName = formatComposeSimpleName(sem, sourceHint);

        JSONObject obj = new JSONObject();
        obj.put("node_id", nodeId);
        obj.put("kind", "ComposeNode");
        obj.put("class_name", layoutNode.getClass().getName());
        obj.put("simple_name", simpleName);
        if (sem.testTag != null && !sem.testTag.isEmpty()) {
            obj.put("res_id_name", sem.testTag);
        }
        if (sourceHint != null) {
            obj.put("compose_source", sourceHint);
        }
        if (textPreview != null && !textPreview.isEmpty()) {
            obj.put("text_preview", textPreview);
        }

        JSONObject rect = new JSONObject();
        rect.put("left", bounds[0]);
        rect.put("top", bounds[1]);
        rect.put("right", bounds[2]);
        rect.put("bottom", bounds[3]);
        obj.put("bounds", rect);

        Object placedObj = invokeZeroArg(layoutNode, "isPlaced");
        boolean hasArea = bounds[2] > bounds[0] && bounds[3] > bounds[1];
        boolean visible = (placedObj instanceof Boolean)
                ? (((Boolean) placedObj) && hasArea)
                : hasArea;
        obj.put("visible", visible);
        obj.put("properties", collectComposeProperties(layoutNode, bounds, sem, sourceHint));

        JSONArray childArray = new JSONArray();
        // Keep AndroidView (interopViewFactoryHolder) nested under its real Compose parent
        Object interopHolder = invokeZeroArg(layoutNode, "getInteropViewFactoryHolder$ui_release");
        if (interopHolder == null) {
            interopHolder = readField(layoutNode, "interopViewFactoryHolder");
        }
        if (interopHolder instanceof View && viewDepth < 64) {
            View holderView = (View) interopHolder;
            if (embeddedInteropViews != null) {
                embeddedInteropViews.add(holderView);
            }
            childArray.put(WindowCollector.buildViewNodeJson(holderView, fragmentMap, viewDepth + 1));
        }
        for (Object child : getLayoutChildren(layoutNode)) {
            JSONObject cJson = buildLayoutNodeJson(
                    child, hostLeft, hostTop, depth + 1, fragmentMap, embeddedInteropViews, viewDepth);
            if (cJson != null) {
                childArray.put(cJson);
            }
        }
        obj.put("children", childArray);
        return obj;
    }

    private static String formatComposeSimpleName(SemanticsInfo sem, String sourceHint) {
        String rolePrefix = (sem.role != null && !sem.role.isEmpty()) ? (sem.role + " ") : "";
        if (sem.text != null && !sem.text.isEmpty()) {
            String trimmed = sem.text.length() > 24 ? sem.text.substring(0, 24) + "…" : sem.text;
            return "Compose(" + rolePrefix + "\"" + trimmed + "\")";
        }
        if (sem.testTag != null && !sem.testTag.isEmpty()) {
            return "Compose[" + rolePrefix + "#" + sem.testTag + "]";
        }
        if (sem.role != null && !sem.role.isEmpty()) {
            return "Compose[" + sem.role + "]";
        }
        if (sourceHint != null) {
            return "Compose[" + sourceHint + "]";
        }
        return "ComposeNode";
    }

    public static JSONArray collectComposeProperties(
            Object layoutNode,
            int[] bounds,
            SemanticsInfo sem,
            String sourceHint
    ) throws JSONException {
        JSONArray props = new JSONArray();

        int w = Math.max(0, bounds[2] - bounds[0]);
        int h = Math.max(0, bounds[3] - bounds[1]);
        props.put(ViewInspector.prop("width", "Width (px)", "Layout", "Int", w, false,
                "Compose 测量尺寸由 Modifier/重组决定"));
        props.put(ViewInspector.prop("height", "Height (px)", "Layout", "Int", h, false,
                "Compose 测量尺寸由 Modifier/重组决定"));

        if (sem.text != null) {
            props.put(ViewInspector.prop("text", "Semantics Text", "Typography", "String", sem.text, false,
                    "Compose 不可变文本状态（零侵入模式只读）"));
        }
        if (sem.role != null) {
            props.put(ViewInspector.prop("compose_role", "Role", "Compose", "String", sem.role, false,
                    "Compose 语义角色"));
        }
        if (sem.stateDesc != null && !sem.stateDesc.isEmpty()) {
            props.put(ViewInspector.prop("compose_state_desc", "StateDesc", "Compose", "String", sem.stateDesc, false, null));
        }
        if (sem.toggleState != null && !sem.toggleState.isEmpty()) {
            props.put(ViewInspector.prop("compose_toggle", "ToggleState", "Compose", "String", sem.toggleState, false, null));
        }
        StringBuilder semFlags = new StringBuilder();
        if (sem.disabled) semFlags.append("disabled ");
        if (sem.selected) semFlags.append("selected ");
        if (sem.hasOnClick) semFlags.append("clickable ");
        if (semFlags.length() > 0) {
            props.put(ViewInspector.prop("compose_flags", "Semantics", "Compose", "String",
                    semFlags.toString().trim(), false, null));
        }
        if (sourceHint != null) {
            props.put(ViewInspector.prop("compose_source", "Source", "Compose", "String", sourceHint, false,
                    "Compose 源码位置"));
        }
        String modifierChain = extractModifierSummary(layoutNode);
        if (modifierChain != null) {
            props.put(ViewInspector.prop("compose_modifiers", "Modifiers", "Compose", "String", modifierChain, false,
                    "来自 LayoutNode.getModifierInfo()"));
        }

        // Compose GraphicsLayer transforms if an OwnedLayer is attached to outerCoordinator
        Object ownedLayer = findOwnedLayer(layoutNode);
        Object layerTarget = unwrapLayerTarget(ownedLayer);
        boolean hasLayer = layerTarget != null;
        String layerRoReason = hasLayer ? null : "该 Compose 节点未挂载独立 GraphicsLayer（仅支持挂载层的变换热改）";

        props.put(ViewInspector.prop("alpha", "Alpha", "Appearance", "Float",
                hasLayer ? readFloatProp(layerTarget, "getAlpha", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("scale_x", "Scale X", "Transform", "Float",
                hasLayer ? readFloatProp(layerTarget, "getScaleX", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("scale_y", "Scale Y", "Transform", "Float",
                hasLayer ? readFloatProp(layerTarget, "getScaleY", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("rotation", "Rotation (°)", "Transform", "Float",
                hasLayer ? readFloatProp(layerTarget, "getRotationZ", 0.0f) : 0.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("translation_x", "Translation X", "Transform", "Float",
                hasLayer ? readFloatProp(layerTarget, "getTranslationX", 0.0f) : 0.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("translation_y", "Translation Y", "Transform", "Float",
                hasLayer ? readFloatProp(layerTarget, "getTranslationY", 0.0f) : 0.0, hasLayer, layerRoReason));
        return props;
    }

    private static String extractModifierSummary(Object layoutNode) {
        try {
            Object raw = invokeZeroArg(layoutNode, "getModifierInfo");
            if (!(raw instanceof List)) return null;
            List<?> infos = (List<?>) raw;
            if (infos.isEmpty()) return null;
            StringBuilder sb = new StringBuilder();
            int count = 0;
            for (Object info : infos) {
                if (info == null || count >= 12) break;
                Object mod = invokeZeroArg(info, "getModifier");
                if (mod == null) continue;
                String name = mod.getClass().getSimpleName();
                if (name.isEmpty()) continue;
                if (sb.length() > 0) sb.append(" → ");
                sb.append(name.replace("Element", ""));
                count++;
            }
            return sb.length() > 0 ? sb.toString() : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object findOwnedLayer(Object layoutNode) {
        try {
            Object coord = invokeZeroArg(layoutNode, "getOuterCoordinator$ui_release");
            if (coord == null) {
                Object chain = readField(layoutNode, "nodes");
                if (chain != null) {
                    coord = invokeZeroArg(chain, "getOuterCoordinator$ui_release");
                    if (coord == null) coord = readField(chain, "outerCoordinator");
                }
            } else if (coord.getClass().getSimpleName().contains("NodeChain")) {
                Object chain = coord;
                coord = invokeZeroArg(chain, "getOuterCoordinator$ui_release");
                if (coord == null) coord = readField(chain, "outerCoordinator");
            }
            if (coord == null) return null;
            Object layer = invokeZeroArg(coord, "getLayer");
            if (layer == null) layer = readField(coord, "layer");
            return layer;
        } catch (Throwable ignored) {
            return null;
        }
    }

    /**
     * Unwraps Compose 1.7+ GraphicsLayerOwnedLayer -> graphicsLayer or Compose 1.0–1.6 RenderNodeLayer -> renderNode
     * to the concrete object exposing getAlpha/setAlpha/getScaleX/setScaleX/etc.
     */
    public static Object unwrapLayerTarget(Object ownedLayer) {
        if (ownedLayer == null) return null;
        if (findMethod(ownedLayer.getClass(), "getAlpha") != null) {
            return ownedLayer;
        }
        Object inner = readField(ownedLayer, "graphicsLayer");
        if (inner != null && findMethod(inner.getClass(), "getAlpha") != null) {
            return inner;
        }
        inner = readField(ownedLayer, "renderNode");
        if (inner != null && findMethod(inner.getClass(), "getAlpha") != null) {
            return inner;
        }
        return null;
    }

    private static List<Object> getLayoutChildren(Object layoutNode) {
        List<Object> list = new ArrayList<>();
        try {
            Object raw = invokeZeroArg(layoutNode, "getZSortedChildren");
            if (raw == null) raw = invokeZeroArg(layoutNode, "getChildren$ui_release");
            if (raw == null) raw = invokeZeroArg(layoutNode, "getChildren");
            if (raw == null) return list;

            if (raw instanceof Collection) {
                list.addAll((Collection<?>) raw);
            } else {
                // androidx.compose.runtime.collection.MutableVector
                Object asList = invokeZeroArg(raw, "asMutableList");
                if (asList instanceof Collection) {
                    list.addAll((Collection<?>) asList);
                }
            }
        } catch (Throwable ignored) {}
        return list;
    }

    private static Method resolvePositionInRootMethod(ClassLoader cl) {
        if (cl == null) return null;
        Object cached = POSITION_METHOD_CACHE.get(cl);
        if (cached != null) {
            return cached == MISSING ? null : (Method) cached;
        }
        Method found = null;
        try {
            Class<?> lcKt = cl.loadClass("androidx.compose.ui.layout.LayoutCoordinatesKt");
            for (Method m : lcKt.getDeclaredMethods()) {
                if ("positionInRoot".equals(m.getName()) && m.getParameterTypes().length == 1) {
                    m.setAccessible(true);
                    found = m;
                    break;
                }
            }
        } catch (Throwable ignored) {}
        POSITION_METHOD_CACHE.put(cl, found != null ? found : MISSING);
        return found;
    }

    private static int[] extractBounds(Object layoutNode, int hostLeft, int hostTop) {
        int left = hostLeft;
        int top = hostTop;
        int width = 0;
        int height = 0;
        try {
            Object wObj = invokeZeroArg(layoutNode, "getWidth");
            Object hObj = invokeZeroArg(layoutNode, "getHeight");
            if (wObj instanceof Integer) width = (Integer) wObj;
            if (hObj instanceof Integer) height = (Integer) hObj;

            Object coord = invokeZeroArg(layoutNode, "getCoordinates");
            if (coord != null) {
                Method posMethod = resolvePositionInRootMethod(coord.getClass().getClassLoader());
                if (posMethod != null) {
                    Object offsetLong = posMethod.invoke(null, coord);
                    if (offsetLong instanceof Long) {
                        long packed = (Long) offsetLong;
                        float x = Float.intBitsToFloat((int) (packed >> 32));
                        float y = Float.intBitsToFloat((int) (packed & 0xFFFFFFFFL));
                        left = hostLeft + Math.round(x);
                        top = hostTop + Math.round(y);
                    }
                }
            }
        } catch (Throwable ignored) {}
        return new int[]{left, top, left + Math.max(0, width), top + Math.max(0, height)};
    }

    private static SemanticsInfo extractSemanticsInfo(Object layoutNode) {
        SemanticsInfo info = new SemanticsInfo();
        try {
            Object sem = invokeZeroArg(layoutNode, "getCollapsedSemantics$ui_release");
            if (sem == null) sem = readField(layoutNode, "_collapsedSemantics");
            if (sem == null) return info;

            Iterable<?> entries = null;
            if (sem instanceof Iterable) {
                // SemanticsConfiguration implements Iterable<Map.Entry<...>> across Compose 1.0–1.8+
                entries = (Iterable<?>) sem;
            } else {
                Object propsMap = readField(sem, "props");
                if (propsMap instanceof Map) {
                    entries = ((Map<?, ?>) propsMap).entrySet();
                }
            }
            if (entries == null) return info;

            StringBuilder textSb = new StringBuilder();
            for (Object entryObj : entries) {
                if (!(entryObj instanceof Map.Entry)) continue;
                Map.Entry<?, ?> entry = (Map.Entry<?, ?>) entryObj;
                String keyStr = String.valueOf(entry.getKey());
                Object val = entry.getValue();
                if (val == null) continue;
                if (keyStr.contains("TestTag")) {
                    info.testTag = String.valueOf(val).trim();
                } else if (keyStr.contains("Role")) {
                    info.role = String.valueOf(val).trim();
                } else if (keyStr.contains("StateDescription")) {
                    info.stateDesc = String.valueOf(val).trim();
                } else if (keyStr.contains("ToggleableState")) {
                    info.toggleState = String.valueOf(val).trim();
                } else if (keyStr.contains("Disabled")) {
                    info.disabled = true;
                } else if (keyStr.contains("Selected") && Boolean.TRUE.equals(val)) {
                    info.selected = true;
                } else if (keyStr.contains("OnClick")) {
                    info.hasOnClick = true;
                } else if (keyStr.contains("Text") || keyStr.contains("ContentDescription")) {
                    String s = formatSemanticsValue(val);
                    if (!s.isEmpty()) {
                        if (textSb.length() > 0) textSb.append(" ");
                        textSb.append(s);
                    }
                }
            }
            String out = textSb.toString().trim();
            if (!out.isEmpty()) {
                info.text = out;
            }
        } catch (Throwable ignored) {}
        return info;
    }

    private static String formatSemanticsValue(Object val) {
        if (val instanceof List) {
            StringBuilder sb = new StringBuilder();
            for (Object item : (List<?>) val) {
                if (item == null) continue;
                String s = item.toString().trim();
                if (!s.isEmpty()) {
                    if (sb.length() > 0) sb.append(" ");
                    sb.append(s);
                }
            }
            return sb.toString();
        }
        return String.valueOf(val).trim();
    }

    private static String extractComposeSourceHint(Object layoutNode) {
        // 1. Prefer Modifier.Node / ModifierInfo toString hints skipping androidx.compose internal frames
        try {
            Object raw = invokeZeroArg(layoutNode, "getModifierInfo");
            if (raw instanceof List) {
                for (Object info : (List<?>) raw) {
                    if (info == null) continue;
                    Object mod = invokeZeroArg(info, "getModifier");
                    if (mod == null) continue;
                    String clsName = mod.getClass().getName();
                    if (clsName.startsWith("androidx.compose.")) continue;
                    String hint = extractKtLine(mod.toString());
                    if (hint != null) return hint;
                }
            }
        } catch (Throwable ignored) {}
        // 2. Fallback to legacy Modifier chain toString()
        try {
            Object modifier = invokeZeroArg(layoutNode, "getModifier");
            if (modifier != null) {
                return extractKtLine(modifier.toString());
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static String extractKtLine(String s) {
        if (s == null) return null;
        int search = 0;
        while (search < s.length()) {
            int ktIdx = s.indexOf(".kt:", search);
            if (ktIdx <= 0) break;
            int start = ktIdx;
            while (start > 0 && Character.isJavaIdentifierPart(s.charAt(start - 1))) {
                start--;
            }
            int end = ktIdx + 4;
            while (end < s.length() && Character.isDigit(s.charAt(end))) {
                end++;
            }
            if (end > ktIdx + 4) {
                return s.substring(start, end);
            }
            search = ktIdx + 4;
        }
        return null;
    }

    private static double readFloatProp(Object target, String getter, float fallback) {
        Object val = invokeZeroArg(target, getter);
        if (val instanceof Number) {
            return ViewInspector.round2(((Number) val).floatValue());
        }
        return ViewInspector.round2(fallback);
    }

    static Method findMethod(Class<?> cls, String methodName) {
        String cacheKey = cls.getName() + "#" + methodName;
        Object cached = METHOD_CACHE.get(cacheKey);
        if (cached != null) {
            return cached == MISSING ? null : (Method) cached;
        }
        Class<?> c = cls;
        Method found = null;
        while (c != null) {
            try {
                Method m = c.getDeclaredMethod(methodName);
                m.setAccessible(true);
                found = m;
                break;
            } catch (NoSuchMethodException ignored) {
                c = c.getSuperclass();
            } catch (Throwable ignored) {
                break;
            }
        }
        METHOD_CACHE.put(cacheKey, found != null ? found : MISSING);
        return found;
    }

    static Object invokeZeroArg(Object target, String methodName) {
        if (target == null) return null;
        Method m = findMethod(target.getClass(), methodName);
        if (m == null) return null;
        try {
            return m.invoke(target);
        } catch (Throwable ignored) {
            return null;
        }
    }

    static Object readField(Object target, String fieldName) {
        if (target == null) return null;
        String cacheKey = target.getClass().getName() + "#" + fieldName;
        Object cached = FIELD_CACHE.get(cacheKey);
        Field f;
        if (cached != null) {
            if (cached == MISSING) return null;
            f = (Field) cached;
        } else {
            f = null;
            Class<?> c = target.getClass();
            while (c != null) {
                try {
                    Field df = c.getDeclaredField(fieldName);
                    df.setAccessible(true);
                    f = df;
                    break;
                } catch (NoSuchFieldException ignored) {
                    c = c.getSuperclass();
                } catch (Throwable ignored) {
                    break;
                }
            }
            FIELD_CACHE.put(cacheKey, f != null ? f : MISSING);
        }
        if (f == null) return null;
        try {
            return f.get(target);
        } catch (Throwable ignored) {
            return null;
        }
    }
}
