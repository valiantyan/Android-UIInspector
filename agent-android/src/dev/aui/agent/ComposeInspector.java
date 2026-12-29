package dev.aui.agent;

import android.view.View;

import org.json.JSONArray;
import org.json.JSONException;

import java.io.IOException;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Pure-reflection Jetpack Compose inspector (compatible with Compose 1.0–1.11+ on Android 8+).
 * Caches reflection lookups to avoid main-thread GC churn and never throws into the host app.
 */
public final class ComposeInspector {
    private static final Object MISSING = new Object();
    private static final ConcurrentHashMap<String, Object> METHOD_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<String, Object> FIELD_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<ClassLoader, Object> POSITION_METHOD_CACHE = new ConcurrentHashMap<>();

    private static final byte[] K_NODE_ID = FastJsonWriter.keyBytes("node_id");
    private static final byte[] K_KIND = FastJsonWriter.keyBytes("kind");
    private static final byte[] K_CLASS = FastJsonWriter.keyBytes("class_name");
    private static final byte[] K_SIMPLE = FastJsonWriter.keyBytes("simple_name");
    private static final byte[] K_RES_ID = FastJsonWriter.keyBytes("res_id_name");
    private static final byte[] K_COMPOSE_SRC = FastJsonWriter.keyBytes("compose_source");
    private static final byte[] K_TEXT = FastJsonWriter.keyBytes("text_preview");
    private static final byte[] K_DESC = FastJsonWriter.keyBytes("content_desc");
    private static final byte[] K_BOUNDS = FastJsonWriter.keyBytes("bounds");
    private static final byte[] K_LEFT = FastJsonWriter.keyBytes("left");
    private static final byte[] K_TOP = FastJsonWriter.keyBytes("top");
    private static final byte[] K_RIGHT = FastJsonWriter.keyBytes("right");
    private static final byte[] K_BOTTOM = FastJsonWriter.keyBytes("bottom");
    private static final byte[] K_VISIBLE = FastJsonWriter.keyBytes("visible");
    private static final byte[] K_PROPS = FastJsonWriter.keyBytes("properties");
    private static final byte[] K_CHILDREN = FastJsonWriter.keyBytes("children");

    static final class SemanticsInfo {
        String text;
        String contentDesc;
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
        return ViewInspector.classMeta(view.getClass()).isComposeHost;
    }

    public static JSONArray collectPropertiesForNode(Object layoutNode) throws JSONException {
        if (layoutNode == null) return new JSONArray();
        int[] bounds = extractBounds(layoutNode, 0, 0);
        SemanticsInfo sem = extractSemanticsInfo(layoutNode);
        ComposeNodeNamer.ModifierHints modHints = ComposeNodeNamer.inspectModifiers(layoutNode, true);
        return collectComposeProperties(layoutNode, bounds, sem, modHints.sourceHint, modHints.summary);
    }

    public static void writeComposeChildren(
            FastJsonWriter w,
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
            android.graphics.Rect scratchRect,
            long screenArea
    ) {
        try {
            Object rootLayoutNode = getRootLayoutNode(composeView);
            if (rootLayoutNode == null) return;
            Map<Object, ComposeNodeNamer.ComposableOrigin> origins = ComposeNodeNamer.extractComposableOrigins(composeView);
            writeLayoutNode(
                    w, rootLayoutNode, origins, hostLeft, hostTop, 0, fragmentMap, embeddedInteropViews,
                    viewDepth, budget, includeProperties, propertyNodeId, scratchLoc, scratchRect, screenArea);
        } catch (Throwable ignored) {}
    }

    private static void writeLayoutNode(
            FastJsonWriter w,
            Object layoutNode,
            Map<Object, ComposeNodeNamer.ComposableOrigin> origins,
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
            android.graphics.Rect scratchRect,
            long screenArea
    ) throws IOException, JSONException {
        if (layoutNode == null || depth > 48 || budget[0] <= 0) return;
        budget[0]--;

        long nodeId = NodeRegistry.idFor(layoutNode);
        int[] bounds = extractBounds(layoutNode, hostLeft, hostTop);
        SemanticsInfo sem = extractSemanticsInfo(layoutNode);
        Object interopHolder = findInteropViewHolder(layoutNode);
        ComposeNodeNamer.ComposableOrigin origin = origins != null ? origins.get(layoutNode) : null;
        boolean needProps = includeProperties || (propertyNodeId != 0L && nodeId == propertyNodeId);
        ComposeNodeNamer.ModifierHints modHints = ComposeNodeNamer.inspectModifiers(layoutNode, needProps);
        String sourceHint = (origin != null && origin.source != null) ? origin.source : modHints.sourceHint;
        String mpName = ComposeNodeNamer.inferMeasurePolicyName(layoutNode);
        String simpleName = ComposeNodeNamer.formatSimpleName(
                origin != null ? origin.name : null,
                interopHolder != null,
                mpName,
                modHints,
                sem,
                sourceHint);
        String rawPreview = (sem.text != null && !sem.text.isEmpty()) ? sem.text : sem.contentDesc;
        String textPreview = ComposeNodeNamer.truncatePreview(rawPreview);

        Object placedObj = invokeZeroArg(layoutNode, "isPlaced");
        boolean hasArea = bounds[2] > bounds[0] && bounds[3] > bounds[1];
        boolean visible = (placedObj instanceof Boolean)
                ? (((Boolean) placedObj) && hasArea)
                : hasArea;

        w.beginObject();
        w.key(K_NODE_ID).value(nodeId);
        w.key(K_KIND).value("ComposeNode");
        w.key(K_CLASS).value(ViewInspector.classMeta(layoutNode.getClass()).className);
        w.key(K_SIMPLE).value(simpleName);
        if (sem.testTag != null && !sem.testTag.isEmpty()) {
            w.key(K_RES_ID).value(sem.testTag);
        }
        if (sourceHint != null) {
            w.key(K_COMPOSE_SRC).value(sourceHint);
        }
        if (textPreview != null && !textPreview.isEmpty()) {
            w.key(K_TEXT).value(textPreview);
        }
        if (sem.contentDesc != null && !sem.contentDesc.isEmpty()) {
            w.key(K_DESC).value(sem.contentDesc);
        }
        w.key(K_BOUNDS).beginObject();
        w.key(K_LEFT).value(bounds[0]);
        w.key(K_TOP).value(bounds[1]);
        w.key(K_RIGHT).value(bounds[2]);
        w.key(K_BOTTOM).value(bounds[3]);
        w.endObject();
        w.key(K_VISIBLE).value(visible);

        if (needProps) {
            w.key(K_PROPS).writeJsonArray(
                    collectComposeProperties(layoutNode, bounds, sem, sourceHint, modHints.summary));
        }

        w.key(K_CHILDREN).beginArray();
        if (interopHolder instanceof View && viewDepth < 64 && budget[0] > 0) {
            View holderView = (View) interopHolder;
            if (embeddedInteropViews != null) {
                embeddedInteropViews.add(holderView);
            }
            WindowCollector.writeViewNode(
                    w, holderView, fragmentMap, viewDepth + 1, budget,
                    includeProperties, propertyNodeId, scratchLoc, scratchRect,
                    0, 0, 0, 0, true, true, screenArea);
        }
        for (Object child : getLayoutChildren(layoutNode)) {
            if (budget[0] <= 0) break;
            writeLayoutNode(
                    w, child, origins, hostLeft, hostTop, depth + 1, fragmentMap, embeddedInteropViews,
                    viewDepth, budget, includeProperties, propertyNodeId, scratchLoc, scratchRect, screenArea);
        }
        w.endArray();
        w.endObject();
    }

    private static Object findInteropViewHolder(Object layoutNode) {
        Object holder = invokeFirstZeroArg(
                layoutNode,
                "getInteropViewFactoryHolder$ui",
                "getInteropViewFactoryHolder$ui_release");
        if (holder == null) {
            holder = readField(layoutNode, "interopViewFactoryHolder");
        }
        if (holder == null) {
            holder = invokeZeroArg(layoutNode, "getInteropView");
        }
        return holder;
    }

    private static Object getRootLayoutNode(View composeView) {
        Object root = invokeZeroArg(composeView, "getRoot");
        if (root == null) {
            root = readField(composeView, "root");
        }
        return root;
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

    private static JSONArray collectComposeProperties(
            Object layoutNode,
            int[] bounds,
            SemanticsInfo sem,
            String sourceHint,
            String modifierChain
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
        if (sem.contentDesc != null) {
            props.put(ViewInspector.prop("content_desc", "ContentDescription", "Compose", "String", sem.contentDesc, false,
                    "Compose 语义无障碍描述"));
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

    public static Object findOwnedLayer(Object layoutNode) {
        try {
            Object coord = invokeFirstZeroArg(layoutNode, "getOuterCoordinator$ui", "getOuterCoordinator$ui_release");
            if (coord == null) {
                Object chain = readField(layoutNode, "nodes");
                if (chain != null) {
                    coord = invokeFirstZeroArg(chain, "getOuterCoordinator$ui", "getOuterCoordinator$ui_release");
                    if (coord == null) coord = readField(chain, "outerCoordinator");
                }
            } else if (coord.getClass().getSimpleName().contains("NodeChain")) {
                Object chain = coord;
                coord = invokeFirstZeroArg(chain, "getOuterCoordinator$ui", "getOuterCoordinator$ui_release");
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
            Object raw = invokeFirstZeroArg(
                    layoutNode,
                    "getZSortedChildren",
                    "getChildren$ui",
                    "getChildren$ui_release",
                    "getChildren");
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

    static SemanticsInfo extractSemanticsInfo(Object layoutNode) {
        SemanticsInfo info = new SemanticsInfo();
        try {
            Object sem = invokeFirstZeroArg(
                    layoutNode,
                    "getSemanticsConfiguration",
                    "getCollapsedSemantics$ui_release",
                    "getCollapsedSemantics$ui");
            if (sem == null) sem = readField(layoutNode, "_semanticsConfiguration");
            if (sem == null) sem = readField(layoutNode, "_collapsedSemantics");
            if (sem == null) return info;

            Iterable<?> entries = null;
            if (sem instanceof Iterable) {
                // SemanticsConfiguration implements Iterable<Map.Entry<...>> across Compose 1.0–1.11+
                entries = (Iterable<?>) sem;
            } else {
                Object propsMap = readField(sem, "props");
                if (propsMap instanceof Map) {
                    entries = ((Map<?, ?>) propsMap).entrySet();
                }
            }
            if (entries == null) return info;

            StringBuilder textSb = new StringBuilder();
            StringBuilder descSb = new StringBuilder();
            for (Object entryObj : entries) {
                if (!(entryObj instanceof Map.Entry)) continue;
                Map.Entry<?, ?> entry = (Map.Entry<?, ?>) entryObj;
                String keyName = extractSemanticsKeyName(entry.getKey());
                Object val = entry.getValue();
                if (keyName == null || val == null) continue;
                switch (keyName) {
                    case "TestTag":
                        info.testTag = String.valueOf(val).trim();
                        break;
                    case "Role":
                        info.role = String.valueOf(val).trim();
                        break;
                    case "StateDescription":
                        info.stateDesc = String.valueOf(val).trim();
                        break;
                    case "ToggleableState":
                        info.toggleState = String.valueOf(val).trim();
                        break;
                    case "Disabled":
                        info.disabled = true;
                        break;
                    case "Selected":
                        if (Boolean.TRUE.equals(val)) info.selected = true;
                        break;
                    case "OnClick":
                        info.hasOnClick = true;
                        break;
                    case "Text":
                    case "EditableText": {
                        String s = formatSemanticsValue(val);
                        if (!s.isEmpty()) {
                            if (textSb.length() > 0) textSb.append(" ");
                            textSb.append(s);
                        }
                        break;
                    }
                    case "ContentDescription": {
                        String s = formatSemanticsValue(val);
                        if (!s.isEmpty()) {
                            if (descSb.length() > 0) descSb.append(" ");
                            descSb.append(s);
                        }
                        break;
                    }
                    default:
                        break;
                }
            }
            String outText = textSb.toString().trim();
            if (!outText.isEmpty()) {
                info.text = outText;
            }
            String outDesc = descSb.toString().trim();
            if (!outDesc.isEmpty()) {
                info.contentDesc = outDesc;
            }
        } catch (Throwable ignored) {}
        return info;
    }

    private static String extractSemanticsKeyName(Object key) {
        if (key == null) return null;
        Object name = invokeZeroArg(key, "getName");
        if (name instanceof String) return (String) name;
        String s = String.valueOf(key);
        int idx = s.indexOf("AccessibilityKey:");
        if (idx >= 0) {
            return s.substring(idx + "AccessibilityKey:".length()).trim();
        }
        return s.trim();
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

    static Object invokeFirstZeroArg(Object target, String... methodNames) {
        if (target == null) return null;
        for (String name : methodNames) {
            Object res = invokeZeroArg(target, name);
            if (res != null) return res;
        }
        return null;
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
