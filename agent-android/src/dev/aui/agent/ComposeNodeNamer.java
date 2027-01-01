package dev.aui.agent;

import android.view.View;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Resolves human-readable Compose node names and optional source locations from read-only
 * CompositionData/SlotTable entries, MeasurePolicy classes, Modifier chains, and Semantics.
 */
final class ComposeNodeNamer {
    private static final int MAX_CACHE_ENTRIES = 2048;
    private static final int MAX_SLOT_GROUPS = 2000;
    private static final ConcurrentHashMap<Class<?>, String> MEASURE_POLICY_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, ModClassMeta> MOD_CLASS_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<ClassLoader, int[]> SLOT_TAG_IDS_CACHE = new ConcurrentHashMap<>();

    private static final class ModClassMeta {
        final boolean isFramework;
        final boolean isText;
        final boolean isImage;
        final boolean isCanvas;
        final String lazyName;
        final String summaryName;

        ModClassMeta(Class<?> modCls) {
            String clsName = modCls.getName();
            String simple = modCls.getSimpleName();
            this.isFramework = clsName.startsWith("androidx.compose.");
            this.isText = simple.contains("TextStringSimple")
                    || simple.contains("TextAnnotatedString")
                    || simple.contains("SelectableText");
            this.isImage = !this.isText && simple.contains("Painter");
            this.isCanvas = !this.isText && !this.isImage
                    && (simple.contains("DrawBehind")
                            || simple.contains("DrawWithContent")
                            || simple.contains("DrawWithCache"));
            if (clsName.contains("LazyStaggeredGrid")) this.lazyName = "LazyStaggeredGrid";
            else if (clsName.contains("LazyGrid")) this.lazyName = "LazyGrid";
            else if (clsName.contains("LazyList")) this.lazyName = "LazyList";
            else if (simple.contains("LazyLayout")) this.lazyName = "LazyLayout";
            else this.lazyName = null;
            this.summaryName = simple.isEmpty() ? null : simple.replace("Element", "");
        }
    }

    private static ModClassMeta modClassMeta(Class<?> modCls) {
        ModClassMeta cached = MOD_CLASS_CACHE.get(modCls);
        if (cached != null) return cached;
        ModClassMeta created = new ModClassMeta(modCls);
        if (MOD_CLASS_CACHE.size() >= MAX_CACHE_ENTRIES) {
            MOD_CLASS_CACHE.clear();
        }
        MOD_CLASS_CACHE.put(modCls, created);
        return created;
    }

    static final class ComposableOrigin {
        final String name;
        final String source;

        ComposableOrigin(String name, String source) {
            this.name = name;
            this.source = source;
        }
    }

    static final class ModifierHints {
        boolean isText;
        boolean isImage;
        boolean isCanvas;
        String lazyName;
        String sourceHint;
        String summary;
    }

    private ComposeNodeNamer() {}

    static String truncatePreview(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        String clean = raw.replace('\n', ' ').replace('\r', ' ').trim();
        if (clean.isEmpty()) return null;
        return clean.length() > 40 ? clean.substring(0, 40) + "…" : clean;
    }

    static String formatSimpleName(
            String composableName,
            boolean hasInteropView,
            String mpName,
            ModifierHints modHints,
            ComposeInspector.SemanticsInfo sem,
            String sourceHint
    ) {
        if (composableName != null && !composableName.isEmpty()) return composableName;
        if (hasInteropView) return "AndroidView";
        if (modHints != null && modHints.isText) return "Text";
        if (modHints != null && modHints.lazyName != null
                && (mpName == null || "SubcomposeLayout".equals(mpName) || "Box".equals(mpName))) {
            return modHints.lazyName;
        }
        if (modHints != null && modHints.isImage) {
            if (mpName == null || "Image".equals(mpName)) return "Image";
            if ("Box".equals(mpName)) return "Image".equals(sem.role) ? "Image" : "Icon";
            return mpName;
        }
        if ("Spacer".equals(mpName) && modHints != null && modHints.isCanvas) return "Canvas";
        if (mpName != null && !"Box".equals(mpName)) return mpName;
        if (sem.role != null && !sem.role.isEmpty()) return sem.role;
        if (mpName != null) return mpName;
        if (sem.text != null && !sem.text.isEmpty()) return "Text";
        if (sem.hasOnClick) return "Clickable";
        if (sourceHint != null) return sourceHint;
        return "ComposeNode";
    }

    static ModifierHints inspectModifiers(Object layoutNode, boolean buildSummary) {
        return inspectModifiers(layoutNode,
                layoutNode != null ? ComposeInspector.bindingsFor(layoutNode.getClass()) : null,
                buildSummary);
    }

    static ModifierHints inspectModifiers(
            Object layoutNode,
            ComposeInspector.ComposeBindings bindings,
            boolean buildSummary
    ) {
        ModifierHints hints = new ModifierHints();
        try {
            Object raw = (bindings != null && bindings.getModifierInfo != null)
                    ? bindings.getModifierInfo.invoke(layoutNode)
                    : ComposeInspector.invokeZeroArg(layoutNode, "getModifierInfo");
            if (raw instanceof List) {
                StringBuilder summarySb = buildSummary ? new StringBuilder() : null;
                int summaryCount = 0;
                List<?> infos = (List<?>) raw;
                for (int i = 0; i < infos.size(); i++) {
                    Object info = infos.get(i);
                    if (info == null) continue;
                    Object mod = ComposeInspector.invokeZeroArg(info, "getModifier");
                    if (mod == null) continue;
                    ModClassMeta meta = modClassMeta(mod.getClass());
                    if (meta.isText) hints.isText = true;
                    else if (meta.isImage) hints.isImage = true;
                    else if (meta.isCanvas) hints.isCanvas = true;
                    if (hints.lazyName == null && meta.lazyName != null) {
                        hints.lazyName = meta.lazyName;
                    }
                    // Never run mod.toString() across full skeleton trees; only probe on selected-node detail
                    if (buildSummary && hints.sourceHint == null && !meta.isFramework) {
                        hints.sourceHint = extractKtLine(mod.toString());
                    }
                    if (summarySb != null && summaryCount < 12 && meta.summaryName != null) {
                        if (summarySb.length() > 0) summarySb.append(" → ");
                        summarySb.append(meta.summaryName);
                        summaryCount++;
                    }
                }
                if (summarySb != null && summarySb.length() > 0) hints.summary = summarySb.toString();
            }
        } catch (Throwable ignored) {}
        return hints;
    }

    static String inferMeasurePolicyName(Object layoutNode) {
        return inferMeasurePolicyName(layoutNode,
                layoutNode != null ? ComposeInspector.bindingsFor(layoutNode.getClass()) : null);
    }

    static String inferMeasurePolicyName(Object layoutNode, ComposeInspector.ComposeBindings bindings) {
        try {
            Object mp = null;
            if (bindings != null) {
                if (bindings.getMeasurePolicy != null) {
                    mp = bindings.getMeasurePolicy.invoke(layoutNode);
                }
                if (mp == null && bindings.measurePolicyField != null) {
                    mp = bindings.measurePolicyField.get(layoutNode);
                }
            } else {
                mp = ComposeInspector.invokeZeroArg(layoutNode, "getMeasurePolicy");
                if (mp == null) mp = ComposeInspector.readField(layoutNode, "measurePolicy");
            }
            if (mp == null) return null;
            if ("MultiContentMeasurePolicyImpl".equals(mp.getClass().getSimpleName())) {
                Object inner = ComposeInspector.readField(mp, "measurePolicy");
                if (inner != null) mp = inner;
            }
            Class<?> cls = mp.getClass();
            String cached = MEASURE_POLICY_CACHE.get(cls);
            if (cached != null) return cached.isEmpty() ? null : cached;
            String resolved = classifyMeasurePolicyName(cls.getName());
            if (MEASURE_POLICY_CACHE.size() >= MAX_CACHE_ENTRIES) MEASURE_POLICY_CACHE.clear();
            MEASURE_POLICY_CACHE.put(cls, resolved != null ? resolved : "");
            return resolved;
        } catch (Throwable ignored) {
            return null;
        }
    }

    static String classifyMeasurePolicyName(String fqcn) {
        if (fqcn == null || fqcn.isEmpty()) return null;
        if (fqcn.contains("RootMeasurePolicy")) return "ComposeRoot";
        if (fqcn.contains("EmptyBoxMeasurePolicy") || fqcn.endsWith(".BoxMeasurePolicy")) return "Box";
        if (fqcn.endsWith(".ColumnMeasurePolicy")) return "Column";
        if (fqcn.endsWith(".RowMeasurePolicy")) return "Row";
        if (fqcn.endsWith(".SpacerMeasurePolicy")) return "Spacer";
        if (fqcn.contains("FlowLayoutKt$row")) return "FlowRow";
        if (fqcn.contains("FlowLayoutKt$column")) return "FlowColumn";
        if (fqcn.endsWith(".TextMeasurePolicy")
                || fqcn.endsWith(".LinksTextMeasurePolicy")
                || fqcn.equals("androidx.compose.foundation.text.EmptyMeasurePolicy")) {
            return "Text";
        }
        if (fqcn.contains("AndroidViewHolder")) return "AndroidView";
        if (fqcn.contains("LayoutNodeSubcompositionsState")) return "SubcomposeLayout";
        if (fqcn.contains("NoIntrinsicsMeasurePolicy")
                || fqcn.contains("EmptyFillMeasurePolicy")
                || fqcn.contains("ErrorMeasurePolicy")) {
            return null;
        }
        int dot = fqcn.lastIndexOf('.');
        String tail = dot >= 0 ? fqcn.substring(dot + 1) : fqcn;
        if (tail.endsWith("MeasurePolicy") && !tail.contains("$")) {
            String base = stripSuffix(tail, "MeasurePolicy");
            if (base.equals("AnimatedEnterExit")) return "AnimatedVisibility";
            if (base.equals("Animated")) return "AnimatedLayout";
            base = stripLayoutSuffix(base);
            return isCleanName(base) ? base : null;
        }
        int dollar = tail.indexOf('$');
        if (dollar > 0) {
            String outer = cleanOuterName(tail.substring(0, dollar));
            String rest = tail.substring(dollar + 1);
            if (!rest.startsWith("$ExternalSyntheticLambda")) {
                int nextDollar = rest.indexOf('$');
                String inner = nextDollar >= 0 ? rest.substring(0, nextDollar) : rest;
                String candidate = normalizeLambdaComponentName(inner);
                if (candidate != null) return candidate;
            }
            return isCleanName(outer) ? outer : null;
        }
        return isCleanName(tail) ? tail : null;
    }

    /**
     * Pure read-only extraction of Composable names/source locations from existing CompositionData
     * when inspection tables or SlotTable source information are already populated in the host app.
     */
    static Map<Object, ComposableOrigin> extractComposableOrigins(View composeView) {
        try {
            int[] tagIds = resolveSlotTagIds(composeView.getClass().getClassLoader());
            List<Object> tables = null;
            if (tagIds[0] != 0) {
                Object tag = composeView.getTag(tagIds[0]);
                if (tag instanceof Collection && !((Collection<?>) tag).isEmpty()) {
                    tables = new ArrayList<>((Collection<?>) tag);
                }
            }
            if ((tables == null || tables.isEmpty()) && tagIds[1] != 0) {
                Object wrapped = composeView.getTag(tagIds[1]);
                if (wrapped != null) {
                    Object original = ComposeInspector.invokeZeroArg(wrapped, "getOriginal");
                    if (original == null) original = ComposeInspector.readField(wrapped, "original");
                    if (original != null) {
                        Object slot = ComposeInspector.invokeFirstZeroArg(
                                original, "getSlotTable$runtime_release", "getSlotTable$runtime", "getSlotTable");
                        if (slot == null) slot = ComposeInspector.readField(original, "slotTable");
                        if (slot == null) slot = ComposeInspector.readField(original, "slotStorage");
                        if (slot != null) tables = Collections.singletonList(slot);
                    }
                }
            }
            if (tables == null || tables.isEmpty()) return null;

            Map<Object, ComposableOrigin> map = new IdentityHashMap<>();
            int[] budget = new int[]{MAX_SLOT_GROUPS};
            for (Object table : tables) {
                if (budget[0] <= 0) break;
                walkCompositionGroups(table, null, null, 0, budget, map);
            }
            return map.isEmpty() ? null : map;
        } catch (Throwable ignored) {
            return null;
        }
    }

    static String[] parseComposeSourceInfo(String src) {
        String name = null;
        String location = null;
        if (src == null || src.isEmpty()) return new String[]{null, null};
        int cOpen = src.indexOf("C(");
        if (cOpen >= 0) {
            int cClose = src.indexOf(')', cOpen + 2);
            if (cClose > cOpen + 2) name = src.substring(cOpen + 2, cClose).trim();
        }
        int colon = src.indexOf(':');
        if (colon >= 0 && colon + 1 < src.length()) {
            int hash = src.indexOf('#', colon + 1);
            String file = (hash > colon ? src.substring(colon + 1, hash) : src.substring(colon + 1)).trim();
            if (file.endsWith(".kt")) {
                String line = extractFirstComposeLine(src, colon);
                location = file + ":" + (line != null ? line : "1");
            }
        }
        return new String[]{name, location};
    }

    private static void walkCompositionGroups(
            Object container,
            String inheritedName,
            String inheritedSource,
            int depth,
            int[] budget,
            Map<Object, ComposableOrigin> out
    ) {
        if (container == null || depth > 64 || budget[0] <= 0) return;
        Object groupsObj = ComposeInspector.invokeZeroArg(container, "getCompositionGroups");
        if (!(groupsObj instanceof Iterable)) return;
        for (Object group : (Iterable<?>) groupsObj) {
            if (group == null || budget[0] <= 0) break;
            budget[0]--;
            String curName = inheritedName;
            String curSource = inheritedSource;
            Object srcObj = ComposeInspector.invokeZeroArg(group, "getSourceInfo");
            if (srcObj instanceof String) {
                String[] parsed = parseComposeSourceInfo((String) srcObj);
                if (parsed[0] != null && !isGenericComposableWrapper(parsed[0])) curName = parsed[0];
                if (parsed[1] != null) curSource = parsed[1];
            }
            Object node = ComposeInspector.invokeZeroArg(group, "getNode");
            if (node != null && (curName != null || curSource != null) && !out.containsKey(node)) {
                out.put(node, new ComposableOrigin(curName, curSource));
            }
            // Bail out early on root table when source information recording is disabled
            if (depth == 0 && srcObj == null && node == null && out.isEmpty()) {
                Object sub = ComposeInspector.invokeZeroArg(group, "getCompositionGroups");
                if (!(sub instanceof Iterable)) continue;
                boolean anyInfo = false;
                for (Object c : (Iterable<?>) sub) {
                    if (c != null && ComposeInspector.invokeZeroArg(c, "getSourceInfo") != null) {
                        anyInfo = true;
                        break;
                    }
                }
                if (!anyInfo) return;
            }
            walkCompositionGroups(group, curName, curSource, depth + 1, budget, out);
        }
    }

    private static String extractFirstComposeLine(String src, int colonIdx) {
        int at = src.indexOf('@');
        if (at <= 0 || at >= colonIdx) return null;
        int start = at;
        while (start > 0 && Character.isDigit(src.charAt(start - 1))) start--;
        return start < at ? src.substring(start, at) : null;
    }

    private static boolean isGenericComposableWrapper(String name) {
        return "ReusableComposeNode".equals(name)
                || "ComposeNode".equals(name)
                || "Layout".equals(name)
                || "MultiMeasureLayout".equals(name)
                || "CompositionLocalProvider".equals(name)
                || "ProvideTextStyle".equals(name)
                || "Remember".equals(name)
                || "remember".equals(name);
    }

    private static int[] resolveSlotTagIds(ClassLoader cl) {
        if (cl == null) return new int[]{0, 0};
        int[] cached = SLOT_TAG_IDS_CACHE.get(cl);
        if (cached != null) return cached;
        int[] ids = new int[]{0, 0};
        try {
            Class<?> rId = cl.loadClass("androidx.compose.ui.R$id");
            try { ids[0] = rId.getField("inspection_slot_table_set").getInt(null); } catch (Throwable ignored) {}
            try { ids[1] = rId.getField("wrapped_composition_tag").getInt(null); } catch (Throwable ignored) {}
        } catch (Throwable ignored) {}
        if (SLOT_TAG_IDS_CACHE.size() >= 64) SLOT_TAG_IDS_CACHE.clear();
        SLOT_TAG_IDS_CACHE.put(cl, ids);
        return ids;
    }

    private static String cleanOuterName(String outer) {
        String s = stripSuffix(stripSuffix(outer, "Kt"), "_android");
        if (s.startsWith("Android") && s.length() > 7 && Character.isUpperCase(s.charAt(7))) {
            s = s.substring(7);
        }
        return s;
    }

    private static String normalizeLambdaComponentName(String inner) {
        if (inner == null || inner.isEmpty() || !Character.isLetter(inner.charAt(0))) return null;
        if (inner.equals("Content") || inner.equals("measurePolicy") || inner.equals("Companion")
                || inner.equals("layoutNode") || inner.startsWith("lambda")
                || inner.equals("createMeasurePolicy") || inner.equals("SimpleLayout")) {
            return null;
        }
        if (inner.equals("CoreTextField")) return "TextField";
        if (inner.equals("SimpleStack")) return "PopupStack";
        String cleaned = stripLayoutSuffix(stripSuffix(inner, "Impl"));
        return isCleanName(cleaned) ? cleaned : null;
    }

    private static String stripLayoutSuffix(String s) {
        if (s.endsWith("Layout") && s.length() > 6
                && !s.equals("SubcomposeLayout") && !s.equals("FlowLayout")) {
            return s.substring(0, s.length() - 6);
        }
        return s;
    }

    private static String stripSuffix(String s, String suffix) {
        return s.endsWith(suffix) && s.length() > suffix.length()
                ? s.substring(0, s.length() - suffix.length())
                : s;
    }

    private static boolean isCleanName(String s) {
        return s != null && s.length() >= 2 && Character.isUpperCase(s.charAt(0))
                && !s.equals("LayoutNode") && !s.equals("MeasurePolicy") && !s.equals("Object");
    }

    private static String extractKtLine(String s) {
        if (s == null) return null;
        int search = 0;
        while (search < s.length()) {
            int ktIdx = s.indexOf(".kt:", search);
            if (ktIdx <= 0) break;
            int start = ktIdx;
            while (start > 0 && Character.isJavaIdentifierPart(s.charAt(start - 1))) start--;
            int end = ktIdx + 4;
            while (end < s.length() && Character.isDigit(s.charAt(end))) end++;
            if (end > ktIdx + 4) return s.substring(start, end);
            search = ktIdx + 4;
        }
        return null;
    }
}
