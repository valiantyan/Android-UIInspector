package dev.aui.agent;

import android.app.Activity;
import android.app.Application;
import android.graphics.Rect;
import android.os.Process;
import android.util.DisplayMetrics;
import android.util.Log;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;

import org.json.JSONArray;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.Map;
import java.util.Set;

/**
 * Live Android View + Jetpack Compose hierarchy collector writing directly into
 * {@link BinarySnapshotWriter.FlatTree} without intermediate JSON serialization.
 */
public final class FlatTreeCollector {
    private static final String TAG = "AuiAgent";

    private FlatTreeCollector() {}

    private static int windowKindCode(String kind) {
        if ("Activity".equals(kind)) return BinarySnapshotWriter.WIN_ACTIVITY;
        if ("Dialog".equals(kind)) return BinarySnapshotWriter.WIN_DIALOG;
        if ("PopupWindow".equals(kind)) return BinarySnapshotWriter.WIN_POPUP;
        if ("Toast".equals(kind)) return BinarySnapshotWriter.WIN_TOAST;
        return BinarySnapshotWriter.WIN_OTHER;
    }

    private static String truncateTextPreview(CharSequence cs) {
        if (cs == null || cs.length() == 0) return null;
        int len = cs.length();
        if (len <= 40) return cs.toString();
        int cut = 40;
        if (Character.isHighSurrogate(cs.charAt(cut - 1))) {
            cut--;
        }
        StringBuilder sb = new StringBuilder(cut + 1);
        for (int i = 0; i < cut; i++) {
            sb.append(cs.charAt(i));
        }
        sb.append('\u2026');
        return sb.toString();
    }

    public static BinarySnapshotWriter.FlatTree collectLiveTree(
            WindowCollector.WindowContext ctx,
            boolean includeProperties,
            long propertyNodeId
    ) {
        NodeRegistry.expungeStale();
        BinarySnapshotWriter.FlatTree tree = new BinarySnapshotWriter.FlatTree();
        Application app = ctx.app;
        tree.packageName = app != null ? app.getPackageName() : "unknown";
        tree.pid = Process.myPid();
        tree.screenWidth = ctx.realSize[0];
        tree.screenHeight = ctx.realSize[1];
        DisplayMetrics dm = app != null ? app.getResources().getDisplayMetrics() : new DisplayMetrics();
        tree.density = dm.density > 0 ? dm.density : 3.0f;
        tree.readOnlyMode = false;

        JSONArray dirty = PropertyMutator.getAliveDirtyNodeIds();
        for (int i = 0; i < dirty.length(); i++) {
            long did = dirty.optLong(i, 0L);
            if (did != 0L) tree.dirtyNodeIds.add(did);
        }

        int[] scratchLoc = new int[2];
        int[] verifyLoc = WindowCollector.firstFastPathVerified ? null : new int[2];
        Rect scratchRect = new Rect();
        int winCount = ctx.roots.size();
        int remainingBudget = WindowCollector.MAX_TOTAL_NODES;
        int perOverlay = WindowCollector.computePerOverlayReserve(
                winCount, remainingBudget, WindowCollector.MIN_OVERLAY_WINDOW_BUDGET);
        boolean[] truncated = new boolean[]{false};
        int[] winBudget = new int[1];
        int[] fastPathStats = new int[3];
        long screenArea = (long) ctx.realSize[0] * (long) ctx.realSize[1];
        long softBudgetDeadline = ProbeCircuitBreaker.startSoftBudgetDeadlineNanos();

        for (int i = 0; i < winCount; i++) {
            int overlaysAbove = (winCount - 1) - i;
            int cap = Math.max(0, remainingBudget - overlaysAbove * perOverlay);
            if (cap == 0 && remainingBudget > 0) cap = 1;
            if (cap <= 0) {
                truncated[0] = true;
                break;
            }
            winBudget[0] = cap;
            View root = ctx.roots.get(i);
            root.getLocationOnScreen(scratchLoc);
            int left = scratchLoc[0];
            int top = scratchLoc[1];
            boolean rootClipOk = root.getGlobalVisibleRect(scratchRect);
            int clipL = rootClipOk ? scratchRect.left : 0;
            int clipT = rootClipOk ? scratchRect.top : 0;
            int clipR = rootClipOk ? scratchRect.right : 0;
            int clipB = rootClipOk ? scratchRect.bottom : 0;
            Activity matchedActivity = ctx.decorToActivity.get(root);
            String matchedDialogClass = ctx.dialogDecorToClass.get(root);

            BinarySnapshotWriter.FlatWindow fw = new BinarySnapshotWriter.FlatWindow();
            fw.windowId = NodeRegistry.idFor(root);
            fw.kind = windowKindCode(WindowCollector.classifyWindowKind(root, matchedActivity, matchedDialogClass));
            fw.title = WindowCollector.resolveWindowTitle(root, matchedActivity, matchedDialogClass);
            fw.left = left;
            fw.top = top;
            fw.right = left + root.getWidth();
            fw.bottom = top + root.getHeight();
            fw.rootIdx = tree.nodes.size();
            int winIdx = tree.windows.size();
            tree.windows.add(fw);

            collectViewNode(
                    tree, winIdx, -1, root, ctx.fragmentMap, 0, winBudget, truncated,
                    includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                    left, top, 0, 0, false, true, clipL, clipT, clipR, clipB, screenArea,
                    fastPathStats, softBudgetDeadline);
            fw.nodeCount = tree.nodes.size() - fw.rootIdx;
            int used = cap - Math.max(0, winBudget[0]);
            remainingBudget = Math.max(0, remainingBudget - used);
        }
        tree.truncated = truncated[0];

        WindowCollector.lastTotalViewNodes = fastPathStats[0];
        WindowCollector.lastFastPathHits = fastPathStats[1];
        if (verifyLoc != null && fastPathStats[0] > 0) {
            WindowCollector.lastFastPathVerifyMismatches = fastPathStats[2];
            WindowCollector.firstFastPathVerified = true;
            int pct = (fastPathStats[1] * 100) / fastPathStats[0];
            try {
                Log.i(TAG, "Snapshot fastPath=" + fastPathStats[1] + "/" + fastPathStats[0]
                        + " (" + pct + "%) verifyMismatches=" + fastPathStats[2]);
            } catch (Throwable ignored) {}
        }
        return tree;
    }

    private static void collectViewNode(
            BinarySnapshotWriter.FlatTree tree,
            int winIdx,
            int parentIdx,
            View view,
            Map<View, String> fragmentMap,
            int depth,
            int[] budget,
            boolean[] truncated,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            int[] verifyLoc,
            Rect scratchRect,
            int parentScreenX,
            int parentScreenY,
            int parentScrollX,
            int parentScrollY,
            boolean parentTransformed,
            boolean parentVisible,
            int clipL,
            int clipT,
            int clipR,
            int clipB,
            long screenArea,
            int[] fastPathStats,
            long softBudgetDeadline
    ) {
        budget[0]--;
        fastPathStats[0]++;
        boolean selfIdentity = WindowCollector.isIdentityTransform(view);
        boolean hasIdentity = !parentTransformed && depth > 0 && selfIdentity;
        int locX;
        int locY;
        boolean childTransformed;
        if (depth == 0) {
            locX = parentScreenX;
            locY = parentScreenY;
            childTransformed = !selfIdentity;
        } else if (hasIdentity) {
            locX = parentScreenX + view.getLeft() - parentScrollX;
            locY = parentScreenY + view.getTop() - parentScrollY;
            childTransformed = false;
            fastPathStats[1]++;
            if (verifyLoc != null) {
                view.getLocationOnScreen(verifyLoc);
                if (verifyLoc[0] != locX || verifyLoc[1] != locY) {
                    fastPathStats[2]++;
                }
            }
        } else {
            view.getLocationOnScreen(scratchLoc);
            locX = scratchLoc[0];
            locY = scratchLoc[1];
            childTransformed = true;
        }

        long nodeId = NodeRegistry.idFor(view);
        ViewInspector.ClassMeta meta = ViewInspector.classMeta(view.getClass());
        int vw = view.getWidth();
        int vh = view.getHeight();
        int bw = (hasIdentity || (depth == 0 && selfIdentity)) ? vw : Math.round(vw * Math.abs(view.getScaleX()));
        int bh = (hasIdentity || (depth == 0 && selfIdentity)) ? vh : Math.round(vh * Math.abs(view.getScaleY()));

        Rect ownClip = (!childTransformed) ? view.getClipBounds() : null;
        boolean selfVisible = parentVisible && view.getVisibility() == View.VISIBLE && view.getAlpha() > 0f;
        boolean visible;
        if (hasIdentity) {
            int effL = ownClip != null ? Math.max(clipL, locX + ownClip.left) : clipL;
            int effT = ownClip != null ? Math.max(clipT, locY + ownClip.top) : clipT;
            int effR = ownClip != null ? Math.min(clipR, locX + ownClip.right) : clipR;
            int effB = ownClip != null ? Math.min(clipB, locY + ownClip.bottom) : clipB;
            visible = selfVisible && WindowCollector.isClippedRectVisible(locX, locY, bw, bh, effL, effT, effR, effB);
        } else if (depth == 0) {
            visible = selfVisible && bw > 0 && bh > 0 && clipR > clipL && clipB > clipT;
        } else {
            visible = selfVisible && bw > 0 && bh > 0
                    && view.getGlobalVisibleRect(scratchRect)
                    && scratchRect.width() > 0 && scratchRect.height() > 0;
        }

        int childCount = (view instanceof ViewGroup) ? ((ViewGroup) view).getChildCount() : 0;
        boolean isLeaf = childCount == 0 && !meta.isComposeHost;

        BinarySnapshotWriter.FlatNode node = new BinarySnapshotWriter.FlatNode();
        node.nodeId = nodeId;
        node.parentIdx = parentIdx;
        node.windowIdx = winIdx;
        node.depth = depth;
        node.kind = meta.isCustom ? BinarySnapshotWriter.KIND_CUSTOM_VIEW : BinarySnapshotWriter.KIND_XML_VIEW;
        node.className = meta.className;
        node.simpleName = meta.simpleName;
        node.resIdName = ViewInspector.getResourceEntryName(view);
        node.sourceLayoutRes = ViewInspector.getSourceLayoutResName(view);
        node.fragmentName = fragmentMap != null ? fragmentMap.get(view) : null;
        if (view instanceof TextView) {
            node.textPreview = truncateTextPreview(((TextView) view).getText());
        }
        CharSequence desc = view.getContentDescription();
        if (desc != null && desc.length() > 0) {
            node.contentDesc = desc.toString();
        }
        boolean transBg = visible && isLeaf && screenArea > 0L
                && (long) bw * (long) bh * 10L >= screenArea * 9L
                && ViewInspector.isTransparentBackground(view);
        node.flags = (visible ? BinarySnapshotWriter.NODE_FLAG_VISIBLE : 0)
                | (transBg ? BinarySnapshotWriter.NODE_FLAG_TRANSPARENT_BG : 0);
        node.left = locX;
        node.top = locY;
        node.right = locX + Math.max(0, bw);
        node.bottom = locY + Math.max(0, bh);

        int idx = tree.addNode(node);
        boolean softExceeded = ProbeCircuitBreaker.isSoftBudgetExceeded(softBudgetDeadline);
        if ((includeProperties && !softExceeded) || (propertyNodeId != 0L && nodeId == propertyNodeId)) {
            try {
                JSONArray props = ViewInspector.collectProperties(view);
                tree.embeddedPropsJson.put(nodeId, props.toString().getBytes(StandardCharsets.UTF_8));
            } catch (Throwable ignored) {}
        }

        // Soft budget (8ms) stops non-core branches (off-screen/deep subtrees & Compose reflection)
        // without chopping the visible root hierarchy during cold first-frame JIT warmup.
        if (depth >= 64 || budget[0] <= 0 || (softExceeded && (!visible || depth >= 12))) {
            if (childCount > 0 || meta.isComposeHost) truncated[0] = true;
            tree.finishNode(idx);
            return;
        }

        Set<View> embeddedInterop = null;
        if (meta.isComposeHost
                && ProbeCircuitBreaker.isComposeReflectionAllowed()
                && !softExceeded) {
            embeddedInterop = Collections.newSetFromMap(new IdentityHashMap<>());
            collectComposeChildren(
                    tree, winIdx, idx, view, locX, locY, fragmentMap, embeddedInterop, depth,
                    budget, truncated, includeProperties, propertyNodeId, scratchLoc, verifyLoc,
                    scratchRect, screenArea, fastPathStats, softBudgetDeadline);
        }

        if (childCount > 0) {
            ViewGroup vg = (ViewGroup) view;
            int myScrollX = childTransformed ? 0 : vg.getScrollX();
            int myScrollY = childTransformed ? 0 : vg.getScrollY();
            int cL = clipL, cT = clipT, cR = clipR, cB = clipB;
            if (!childTransformed) {
                if (vg.getClipChildren()) {
                    if (locX > cL) cL = locX;
                    if (locY > cT) cT = locY;
                    if (locX + bw < cR) cR = locX + bw;
                    if (locY + bh < cB) cB = locY + bh;
                }
                if (ownClip != null) {
                    if (locX + ownClip.left > cL) cL = locX + ownClip.left;
                    if (locY + ownClip.top > cT) cT = locY + ownClip.top;
                    if (locX + ownClip.right < cR) cR = locX + ownClip.right;
                    if (locY + ownClip.bottom < cB) cB = locY + ownClip.bottom;
                }
            }
            boolean needsZSort = false;
            float prevZ = Float.NEGATIVE_INFINITY;
            for (int i = 0; i < childCount; i++) {
                View ch = vg.getChildAt(i);
                if (ch == null) continue;
                float z = ch.getZ();
                if (z < prevZ) {
                    needsZSort = true;
                    break;
                }
                prevZ = z;
            }
            if (needsZSort) {
                View[] sorted = new View[childCount];
                int n = 0;
                for (int i = 0; i < childCount; i++) {
                    View ch = vg.getChildAt(i);
                    if (ch != null) sorted[n++] = ch;
                }
                Arrays.sort(sorted, 0, n, Comparator.comparingDouble(View::getZ));
                for (int i = 0; i < n; i++) {
                    if (embeddedInterop != null && embeddedInterop.contains(sorted[i])) continue;
                    if (budget[0] <= 0) {
                        truncated[0] = true;
                        break;
                    }
                    collectViewNode(tree, winIdx, idx, sorted[i], fragmentMap, depth + 1, budget, truncated,
                            includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                            locX, locY, myScrollX, myScrollY, childTransformed, selfVisible,
                            cL, cT, cR, cB, screenArea, fastPathStats, softBudgetDeadline);
                }
            } else {
                for (int i = 0; i < childCount; i++) {
                    View ch = vg.getChildAt(i);
                    if (ch == null || (embeddedInterop != null && embeddedInterop.contains(ch))) continue;
                    if (budget[0] <= 0) {
                        truncated[0] = true;
                        break;
                    }
                    collectViewNode(tree, winIdx, idx, ch, fragmentMap, depth + 1, budget, truncated,
                            includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                            locX, locY, myScrollX, myScrollY, childTransformed, selfVisible,
                            cL, cT, cR, cB, screenArea, fastPathStats, softBudgetDeadline);
                }
            }
        }
        tree.finishNode(idx);
    }

    private static void collectComposeChildren(
            BinarySnapshotWriter.FlatTree tree,
            int winIdx,
            int parentIdx,
            View composeView,
            int hostLeft,
            int hostTop,
            Map<View, String> fragmentMap,
            Set<View> embeddedInterop,
            int viewDepth,
            int[] budget,
            boolean[] truncated,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            int[] verifyLoc,
            Rect scratchRect,
            long screenArea,
            int[] fastPathStats,
            long softBudgetDeadline
    ) {
        try {
            Object rootLayoutNode = ComposeInspector.getRootLayoutNode(composeView);
            if (rootLayoutNode == null) return;
            ComposeInspector.ComposeBindings b = ComposeInspector.bindingsFor(rootLayoutNode.getClass());
            Map<Object, ComposeNodeNamer.ComposableOrigin> origins =
                    ComposeNodeNamer.extractComposableOrigins(composeView);
            collectLayoutNode(
                    tree, winIdx, parentIdx, rootLayoutNode, b, origins, hostLeft, hostTop,
                    0, viewDepth + 1, fragmentMap, embeddedInterop, budget, truncated,
                    includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                    screenArea, fastPathStats, softBudgetDeadline);
        } catch (Throwable ignored) {}
    }

    private static void collectLayoutNode(
            BinarySnapshotWriter.FlatTree tree,
            int winIdx,
            int parentIdx,
            Object layoutNode,
            ComposeInspector.ComposeBindings b,
            Map<Object, ComposeNodeNamer.ComposableOrigin> origins,
            int hostLeft,
            int hostTop,
            int composeDepth,
            int treeDepth,
            Map<View, String> fragmentMap,
            Set<View> embeddedInterop,
            int[] budget,
            boolean[] truncated,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            int[] verifyLoc,
            Rect scratchRect,
            long screenArea,
            int[] fastPathStats,
            long softBudgetDeadline
    ) {
        if (layoutNode == null) return;
        if (composeDepth > 48 || budget[0] <= 0
                || ProbeCircuitBreaker.isSoftBudgetExceeded(softBudgetDeadline)) {
            truncated[0] = true;
            return;
        }
        budget[0]--;
        if (b == null) b = ComposeInspector.bindingsFor(layoutNode.getClass());

        long nodeId = NodeRegistry.idFor(layoutNode);
        int[] bounds = ComposeInspector.extractBounds(layoutNode, b, hostLeft, hostTop);
        ComposeInspector.SemanticsInfo sem = ComposeInspector.extractSemanticsInfo(layoutNode, b);
        Object interopHolder = ComposeInspector.findInteropViewHolder(layoutNode, b);
        ComposeNodeNamer.ComposableOrigin origin = origins != null ? origins.get(layoutNode) : null;
        boolean needProps = includeProperties || (propertyNodeId != 0L && nodeId == propertyNodeId);
        ComposeNodeNamer.ModifierHints modHints = ComposeNodeNamer.inspectModifiers(layoutNode, b, needProps);
        String sourceHint = (origin != null && origin.source != null) ? origin.source : modHints.sourceHint;
        if (sourceHint != null) {
            ComposeInspector.LAST_COMPOSE_SOURCES.put(layoutNode, sourceHint);
        }
        String mpName = ComposeNodeNamer.inferMeasurePolicyName(layoutNode, b);
        String simpleName = ComposeNodeNamer.formatSimpleName(
                origin != null ? origin.name : null,
                interopHolder != null, mpName, modHints, sem, sourceHint);
        String rawPreview = (sem.text != null && !sem.text.isEmpty()) ? sem.text : sem.contentDesc;
        String textPreview = ComposeNodeNamer.truncatePreview(rawPreview);

        Object placedObj = ComposeInspector.invokeQuiet(b.isPlaced, layoutNode);
        boolean hasArea = bounds[2] > bounds[0] && bounds[3] > bounds[1];
        boolean visible = (placedObj instanceof Boolean) ? (((Boolean) placedObj) && hasArea) : hasArea;

        BinarySnapshotWriter.FlatNode node = new BinarySnapshotWriter.FlatNode();
        node.nodeId = nodeId;
        node.parentIdx = parentIdx;
        node.windowIdx = winIdx;
        node.depth = treeDepth;
        node.kind = BinarySnapshotWriter.KIND_COMPOSE_NODE;
        node.className = ViewInspector.classMeta(layoutNode.getClass()).className;
        node.simpleName = simpleName;
        if (sem.testTag != null && !sem.testTag.isEmpty()) node.resIdName = sem.testTag;
        node.composeSource = sourceHint;
        if (textPreview != null && !textPreview.isEmpty()) node.textPreview = textPreview;
        if (sem.contentDesc != null && !sem.contentDesc.isEmpty()) node.contentDesc = sem.contentDesc;
        node.left = bounds[0];
        node.top = bounds[1];
        node.right = bounds[2];
        node.bottom = bounds[3];
        node.flags = visible ? BinarySnapshotWriter.NODE_FLAG_VISIBLE : 0;

        int idx = tree.addNode(node);
        if (needProps) {
            try {
                JSONArray props = ComposeInspector.collectPropertiesForNode(layoutNode);
                tree.embeddedPropsJson.put(nodeId, props.toString().getBytes(StandardCharsets.UTF_8));
            } catch (Throwable ignored) {}
        }

        if (interopHolder instanceof View) {
            if (treeDepth < 64 && budget[0] > 0) {
                View hv = (View) interopHolder;
                if (embeddedInterop != null) embeddedInterop.add(hv);
                collectViewNode(tree, winIdx, idx, hv, fragmentMap, treeDepth + 1, budget, truncated,
                        includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                        0, 0, 0, 0, true, true, 0, 0, 0, 0, screenArea, fastPathStats, softBudgetDeadline);
            } else {
                truncated[0] = true;
            }
        }
        ComposeInspector.ChildSeq children = ComposeInspector.extractChildren(layoutNode, b);
        for (int i = 0; i < children.size; i++) {
            Object child = children.get(i);
            if (child == null) continue;
            if (budget[0] <= 0 || ProbeCircuitBreaker.isSoftBudgetExceeded(softBudgetDeadline)) {
                truncated[0] = true;
                break;
            }
            ComposeInspector.ComposeBindings childB =
                    (child.getClass() == layoutNode.getClass()) ? b : ComposeInspector.bindingsFor(child.getClass());
            collectLayoutNode(tree, winIdx, idx, child, childB, origins, hostLeft, hostTop,
                    composeDepth + 1, treeDepth + 1, fragmentMap, embeddedInterop, budget, truncated,
                    includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                    screenArea, fastPathStats, softBudgetDeadline);
        }
        tree.finishNode(idx);
    }
}
