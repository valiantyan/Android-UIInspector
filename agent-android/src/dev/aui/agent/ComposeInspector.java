package dev.aui.agent;

import android.view.View;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collection;
import java.util.List;

/**
 * Pure-reflection Jetpack Compose inspector.
 * Resilient to Compose version differences: every reflective lookup falls back cleanly
 * and never throws into the host app.
 */
public final class ComposeInspector {
    private static final String COMPOSE_VIEW_CLASS = "androidx.compose.ui.platform.AndroidComposeView";

    private ComposeInspector() {}

    public static boolean isComposeHostView(View view) {
        Class<?> c = view.getClass();
        while (c != null) {
            if (COMPOSE_VIEW_CLASS.equals(c.getName())) return true;
            c = c.getSuperclass();
        }
        return false;
    }

    public static JSONArray collectComposeChildren(View composeView, int hostLeft, int hostTop) {
        JSONArray children = new JSONArray();
        try {
            Object rootLayoutNode = invokeZeroArg(composeView, "getRoot");
            if (rootLayoutNode == null) {
                rootLayoutNode = readField(composeView, "root");
            }
            if (rootLayoutNode == null) {
                return children;
            }
            JSONObject rootJson = buildLayoutNodeJson(rootLayoutNode, hostLeft, hostTop, 0);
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
            Object rootLayoutNode = invokeZeroArg(composeView, "getRoot");
            if (rootLayoutNode == null) {
                rootLayoutNode = readField(composeView, "root");
            }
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
        h = mix(h, System.identityHashCode(layoutNode));
        boolean placed = Boolean.TRUE.equals(invokeZeroArg(layoutNode, "isPlaced"));
        h = mix(h, placed ? 1 : 0);
        if (!placed && depth > 0) {
            return h;
        }
        Object wObj = invokeZeroArg(layoutNode, "getWidth");
        Object hObj = invokeZeroArg(layoutNode, "getHeight");
        if (wObj instanceof Integer) h = mix(h, (Integer) wObj);
        if (hObj instanceof Integer) h = mix(h, (Integer) hObj);
        String text = extractSemanticsText(layoutNode);
        if (text != null) {
            h = mix(h, text.hashCode());
        }
        List<Object> children = getLayoutChildren(layoutNode);
        h = mix(h, children.size());
        for (Object child : children) {
            if (budget[0] <= 0) break;
            h = hashLayoutNode(child, h, depth + 1, budget);
        }
        return h;
    }

    private static long mix(long h, long v) {
        h ^= v;
        return h * 1099511628211L;
    }

    public static JSONObject buildLayoutNodeJson(Object layoutNode, int hostLeft, int hostTop, int depth) throws JSONException {
        if (layoutNode == null || depth > 48) return null;

        long nodeId = NodeRegistry.idFor(layoutNode);
        int[] bounds = extractBounds(layoutNode, hostLeft, hostTop);
        String textPreview = extractSemanticsText(layoutNode);
        String sourceHint = extractComposeSourceHint(layoutNode);

        String simpleName = "ComposeNode";
        if (textPreview != null && !textPreview.isEmpty()) {
            String trimmed = textPreview.length() > 24 ? textPreview.substring(0, 24) + "…" : textPreview;
            simpleName = "Compose(\"" + trimmed + "\")";
        } else if (sourceHint != null) {
            simpleName = "Compose[" + sourceHint + "]";
        }

        JSONObject obj = new JSONObject();
        obj.put("node_id", nodeId);
        obj.put("kind", "ComposeNode");
        obj.put("class_name", layoutNode.getClass().getName());
        obj.put("simple_name", simpleName);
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

        boolean placed = Boolean.TRUE.equals(invokeZeroArg(layoutNode, "isPlaced"));
        obj.put("visible", placed || (bounds[2] > bounds[0] && bounds[3] > bounds[1]));
        obj.put("properties", collectComposeProperties(layoutNode, bounds, textPreview, sourceHint));

        JSONArray childArray = new JSONArray();
        for (Object child : getLayoutChildren(layoutNode)) {
            JSONObject cJson = buildLayoutNodeJson(child, hostLeft, hostTop, depth + 1);
            if (cJson != null) {
                childArray.put(cJson);
            }
        }
        obj.put("children", childArray);
        return obj;
    }

    public static JSONArray collectComposeProperties(Object layoutNode, int[] bounds, String textPreview, String sourceHint) throws JSONException {
        JSONArray props = new JSONArray();
        props.put(ViewInspector.prop("class_name", "Compose Node", "Identity", "String",
                layoutNode.getClass().getName(), false, "只读类型"));
        if (sourceHint != null) {
            props.put(ViewInspector.prop("compose_source", "Source", "Identity", "String",
                    sourceHint, false, "Compose 源码位置"));
        }

        int w = Math.max(0, bounds[2] - bounds[0]);
        int h = Math.max(0, bounds[3] - bounds[1]);
        props.put(ViewInspector.prop("width", "Width (px)", "Layout", "Int", w, false,
                "Compose 测量尺寸由 Modifier/重组决定"));
        props.put(ViewInspector.prop("height", "Height (px)", "Layout", "Int", h, false,
                "Compose 测量尺寸由 Modifier/重组决定"));

        if (textPreview != null) {
            props.put(ViewInspector.prop("text", "Semantics Text", "Typography", "String", textPreview, false,
                    "Compose 不可变文本状态（零侵入模式只读）"));
        }

        // Compose GraphicsLayer transforms if an OwnedLayer is attached to outerCoordinator
        Object layer = findOwnedLayer(layoutNode);
        boolean hasLayer = layer != null;
        String layerRoReason = hasLayer ? null : "该 Compose 节点未挂载独立 GraphicsLayer（仅支持挂载层的变换热改）";

        props.put(ViewInspector.prop("alpha", "Alpha", "Appearance", "Float",
                hasLayer ? readFloatProp(layer, "getAlpha", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("scale_x", "Scale X", "Transform", "Float",
                hasLayer ? readFloatProp(layer, "getScaleX", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("scale_y", "Scale Y", "Transform", "Float",
                hasLayer ? readFloatProp(layer, "getScaleY", 1.0f) : 1.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("rotation", "Rotation (°)", "Transform", "Float",
                hasLayer ? readFloatProp(layer, "getRotationZ", 0.0f) : 0.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("translation_x", "Translation X", "Transform", "Float",
                hasLayer ? readFloatProp(layer, "getTranslationX", 0.0f) : 0.0, hasLayer, layerRoReason));
        props.put(ViewInspector.prop("translation_y", "Translation Y", "Transform", "Float",
                hasLayer ? readFloatProp(layer, "getTranslationY", 0.0f) : 0.0, hasLayer, layerRoReason));

        props.put(ViewInspector.prop("bg_color", "Background", "Compose", "Color", "#00000000", false,
                "Compose 私有绘制颜色在零侵入模式下只读"));
        return props;
    }

    public static Object findOwnedLayer(Object layoutNode) {
        try {
            Object coord = invokeZeroArg(layoutNode, "getOuterCoordinator$ui_release");
            if (coord == null) coord = readField(layoutNode, "nodes");
            if (coord != null && coord.getClass().getSimpleName().contains("NodeChain")) {
                coord = invokeZeroArg(coord, "getOuterCoordinator$ui_release");
                if (coord == null) coord = readField(coord, "outerCoordinator");
            }
            if (coord == null) return null;
            Object layer = invokeZeroArg(coord, "getLayer");
            if (layer == null) layer = readField(coord, "layer");
            return layer;
        } catch (Throwable ignored) {
            return null;
        }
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
                Class<?> lcKt = Class.forName("androidx.compose.ui.layout.LayoutCoordinatesKt");
                for (Method m : lcKt.getDeclaredMethods()) {
                    if ("positionInWindow".equals(m.getName()) && m.getParameterTypes().length == 1) {
                        m.setAccessible(true);
                        Object offsetLong = m.invoke(null, coord);
                        if (offsetLong instanceof Long) {
                            long packed = (Long) offsetLong;
                            float x = Float.intBitsToFloat((int) (packed >> 32));
                            float y = Float.intBitsToFloat((int) (packed & 0xFFFFFFFFL));
                            left = hostLeft + Math.round(x);
                            top = hostTop + Math.round(y);
                        }
                        break;
                    }
                }
            }
        } catch (Throwable ignored) {}
        return new int[]{left, top, left + Math.max(0, width), top + Math.max(0, height)};
    }

    private static String extractSemanticsText(Object layoutNode) {
        try {
            Object sem = invokeZeroArg(layoutNode, "getCollapsedSemantics$ui_release");
            if (sem == null) sem = readField(layoutNode, "_collapsedSemantics");
            if (sem == null) return null;
            Object propsMap = readField(sem, "props");
            if (!(propsMap instanceof java.util.Map)) return null;
            StringBuilder sb = new StringBuilder();
            for (Object entryObj : ((java.util.Map<?, ?>) propsMap).entrySet()) {
                java.util.Map.Entry<?, ?> entry = (java.util.Map.Entry<?, ?>) entryObj;
                String keyStr = String.valueOf(entry.getKey());
                if (keyStr.contains("Text") || keyStr.contains("ContentDescription")) {
                    if (sb.length() > 0) sb.append(" ");
                    sb.append(entry.getValue());
                }
            }
            String out = sb.toString().trim();
            return out.isEmpty() ? null : out;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static String extractComposeSourceHint(Object layoutNode) {
        // Best-effort extraction from Modifier/Node toString() when Compose debug source info is attached
        try {
            Object modifier = invokeZeroArg(layoutNode, "getModifier");
            if (modifier != null) {
                String s = modifier.toString();
                int ktIdx = s.indexOf(".kt:");
                if (ktIdx > 0) {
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
                }
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static double readFloatProp(Object target, String getter, float fallback) {
        Object val = invokeZeroArg(target, getter);
        if (val instanceof Number) {
            return ViewInspector.round2(((Number) val).floatValue());
        }
        return ViewInspector.round2(fallback);
    }

    static Object invokeZeroArg(Object target, String methodName) {
        if (target == null) return null;
        Class<?> c = target.getClass();
        while (c != null) {
            try {
                Method m = c.getDeclaredMethod(methodName);
                m.setAccessible(true);
                return m.invoke(target);
            } catch (NoSuchMethodException ignored) {
                c = c.getSuperclass();
            } catch (Throwable ignored) {
                return null;
            }
        }
        return null;
    }

    static Object readField(Object target, String fieldName) {
        if (target == null) return null;
        Class<?> c = target.getClass();
        while (c != null) {
            try {
                Field f = c.getDeclaredField(fieldName);
                f.setAccessible(true);
                return f.get(target);
            } catch (NoSuchFieldException ignored) {
                c = c.getSuperclass();
            } catch (Throwable ignored) {
                return null;
            }
        }
        return null;
    }
}
