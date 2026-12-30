package dev.aui.agent;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.content.ContextWrapper;
import android.graphics.Rect;
import android.os.Build;
import android.os.Process;
import android.util.DisplayMetrics;
import android.view.Display;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.TextView;
import android.util.Log;

import org.json.JSONException;

import java.io.IOException;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;

public final class WindowCollector {
    private static final String TAG = "AuiAgent";
    static final int MAX_TOTAL_NODES = 1500;
    static final int MIN_OVERLAY_WINDOW_BUDGET = 250;
    private static volatile int lastTotalViewNodes = 0;
    private static volatile int lastFastPathHits = 0;
    private static volatile int lastFastPathVerifyMismatches = 0;
    private static volatile boolean firstFastPathVerified = false;
    private static final byte[] K_PKG = FastJsonWriter.keyBytes("package_name");
    private static final byte[] K_PID = FastJsonWriter.keyBytes("pid");
    private static final byte[] K_SW = FastJsonWriter.keyBytes("screen_width");
    private static final byte[] K_SH = FastJsonWriter.keyBytes("screen_height");
    private static final byte[] K_DENSITY = FastJsonWriter.keyBytes("density");
    private static final byte[] K_RO = FastJsonWriter.keyBytes("read_only_mode");
    private static final byte[] K_TRUNCATED = FastJsonWriter.keyBytes("truncated");
    private static final byte[] K_DIRTY = FastJsonWriter.keyBytes("dirty_node_ids");
    private static final byte[] K_WINDOWS = FastJsonWriter.keyBytes("windows");
    private static final byte[] K_WIN_ID = FastJsonWriter.keyBytes("window_id");
    private static final byte[] K_KIND = FastJsonWriter.keyBytes("kind");
    private static final byte[] K_TITLE = FastJsonWriter.keyBytes("title");
    private static final byte[] K_BOUNDS = FastJsonWriter.keyBytes("bounds");
    private static final byte[] K_LEFT = FastJsonWriter.keyBytes("left");
    private static final byte[] K_TOP = FastJsonWriter.keyBytes("top");
    private static final byte[] K_RIGHT = FastJsonWriter.keyBytes("right");
    private static final byte[] K_BOTTOM = FastJsonWriter.keyBytes("bottom");
    private static final byte[] K_ROOT = FastJsonWriter.keyBytes("root");
    private static final byte[] K_NODE_ID = FastJsonWriter.keyBytes("node_id");
    private static final byte[] K_CLASS = FastJsonWriter.keyBytes("class_name");
    private static final byte[] K_SIMPLE = FastJsonWriter.keyBytes("simple_name");
    private static final byte[] K_RES_ID = FastJsonWriter.keyBytes("res_id_name");
    private static final byte[] K_LAYOUT = FastJsonWriter.keyBytes("source_layout_res");
    private static final byte[] K_FRAG = FastJsonWriter.keyBytes("fragment_name");
    private static final byte[] K_TEXT = FastJsonWriter.keyBytes("text_preview");
    private static final byte[] K_DESC = FastJsonWriter.keyBytes("content_desc");
    private static final byte[] K_TRANS = FastJsonWriter.keyBytes("transparent_bg");
    private static final byte[] K_VISIBLE = FastJsonWriter.keyBytes("visible");
    private static final byte[] K_PROPS = FastJsonWriter.keyBytes("properties");
    private static final byte[] K_CHILDREN = FastJsonWriter.keyBytes("children");
    private static volatile boolean activityThreadResolved = false;
    private static volatile Method currentActivityThreadMethod = null;
    private static volatile Field mActivitiesField = null;

    /**
     * Lock-free expandable byte buffer exposing its backing array and supporting prefix
     * reservation so snapshot serialization avoids 80k–420k synchronized ByteArrayOutputStream
     * monitor ops and eliminates the snapBaos -> frameBaos full-frame copy.
     */
    public static final class ExposedBaos {
        private byte[] buf;
        private int count;

        public ExposedBaos(int initialCapacity) {
            this.buf = new byte[Math.max(initialCapacity, 64)];
        }

        public byte[] buffer() {
            return buf;
        }

        public int length() {
            return count;
        }

        public int capacity() {
            return buf.length;
        }

        public void reset() {
            count = 0;
        }

        /** Resets the write cursor to {@code reserveBytes} so the caller can prepend a header in-place. */
        public void resetWithReserve(int reserveBytes) {
            int n = Math.max(0, reserveBytes);
            if (n > buf.length) {
                grow(n);
            }
            count = n;
        }

        /** Resets count to 0 and drops oversized backing arrays above {@code maxRetainedBytes}. */
        public void shrinkIfOversized(int maxRetainedBytes, int resetCapacity) {
            count = 0;
            if (buf.length > maxRetainedBytes) {
                buf = new byte[Math.max(resetCapacity, 64)];
            }
        }

        public void write(int b) {
            int c = count;
            if (c >= buf.length) {
                grow(c + 1);
            }
            buf[c] = (byte) b;
            count = c + 1;
        }

        public void write(byte[] src, int off, int len) {
            if (len <= 0) return;
            int c = count;
            int next = c + len;
            if (next > buf.length) {
                grow(next);
            }
            System.arraycopy(src, off, buf, c, len);
            count = next;
        }

        public void write(byte[] src) {
            write(src, 0, src.length);
        }

        private void grow(int minCap) {
            int oldCap = buf.length;
            int newCap = oldCap + (oldCap >> 1);
            if (newCap < minCap) {
                newCap = minCap;
            }
            buf = Arrays.copyOf(buf, newCap);
        }
    }

    public static int getLastTotalViewNodes() {
        return lastTotalViewNodes;
    }

    public static int getLastFastPathHits() {
        return lastFastPathHits;
    }

    public static int getLastFastPathVerifyMismatches() {
        return lastFastPathVerifyMismatches;
    }

    /** Re-arms the one-shot per-session fast-path coordinate parity check on new client connect. */
    static void resetFastPathVerification() {
        firstFastPathVerified = false;
    }

    /** Pure O(1) child origin helper shared with Host-JVM regression tests. */
    static int[] computeFastChildOrigin(
            int parentScreenX,
            int parentScreenY,
            int parentScrollX,
            int parentScrollY,
            int childLeft,
            int childTop
    ) {
        return new int[]{
                parentScreenX + childLeft - parentScrollX,
                parentScreenY + childTop - parentScrollY
        };
    }

    /** Pure clipped visibility check matching View.getGlobalVisibleRect under identity transforms. */
    static boolean isClippedRectVisible(
            int locX,
            int locY,
            int width,
            int height,
            int clipL,
            int clipT,
            int clipR,
            int clipB
    ) {
        if (width <= 0 || height <= 0) return false;
        int visL = Math.max(locX, clipL);
        int visT = Math.max(locY, clipT);
        int visR = Math.min(locX + width, clipR);
        int visB = Math.min(locY + height, clipB);
        return visR > visL && visB > visT;
    }

    /** Reserves guaranteed node budget for each non-bottom floating window (Dialog/PopupWindow). */
    static int computePerOverlayReserve(int windowCount, int totalBudget, int minOverlayBudget) {
        if (windowCount <= 1 || totalBudget <= 0) return 0;
        return Math.min(minOverlayBudget, Math.max(1, totalBudget / windowCount));
    }

    /** Simulates bottom-to-top budget rollover; returns {@code [alloc_0..alloc_{n-1}, truncated(0|1)]}. */
    static int[] allocateWindowBudgets(int[] windowNodeCounts, int totalBudget, int minOverlayBudget) {
        int n = windowNodeCounts.length;
        int[] out = new int[n + 1];
        int remaining = Math.max(0, totalBudget);
        int perOverlay = computePerOverlayReserve(n, remaining, minOverlayBudget);
        boolean anyTruncated = false;
        for (int i = 0; i < n; i++) {
            int overlaysAbove = (n - 1) - i;
            int cap = Math.max(0, remaining - overlaysAbove * perOverlay);
            if (cap == 0 && remaining > 0) cap = 1;
            int actual = Math.max(0, windowNodeCounts[i]);
            int used = Math.min(actual, cap);
            if (actual > cap) anyTruncated = true;
            out[i] = used;
            remaining -= used;
        }
        out[n] = anyTruncated ? 1 : 0;
        return out;
    }

    private WindowCollector() {}

    /** Shared per-snapshot window state collected once on the main thread for both tree and screenshot. */
    public static final class WindowContext {
        final Application app;
        final List<View> roots;
        final int[] realSize;
        final Map<View, Activity> decorToActivity;
        final Map<View, String> fragmentMap;
        final Map<View, String> dialogDecorToClass;
        final Map<View, Window> dialogDecorToWindow;

        WindowContext(
                Application app,
                List<View> roots,
                int[] realSize,
                Map<View, Activity> decorToActivity,
                Map<View, String> fragmentMap,
                Map<View, String> dialogDecorToClass,
                Map<View, Window> dialogDecorToWindow
        ) {
            this.app = app;
            this.roots = roots;
            this.realSize = realSize;
            this.decorToActivity = decorToActivity;
            this.fragmentMap = fragmentMap;
            this.dialogDecorToClass = dialogDecorToClass;
            this.dialogDecorToWindow = dialogDecorToWindow;
        }
    }

    /** Isolated API 29+ helper so Android 8.x (API 26-27) ART never resolves WindowInspector eagerly. */
    private static final class Api29Helper {
        static List<View> getGlobalWindowViews() {
            return android.view.inspector.WindowInspector.getGlobalWindowViews();
        }
    }

    /** Isolated API 30+ helper so Android 8-10 (API 26-29) ART never resolves WindowMetrics eagerly. */
    private static final class Api30Helper {
        static Rect getMaxWindowBounds(WindowManager wm) {
            return wm.getMaximumWindowMetrics().getBounds();
        }
    }

    @SuppressWarnings("unchecked")
    public static List<View> getGlobalWindowViews() {
        if (Build.VERSION.SDK_INT >= 29) {
            try {
                List<View> views = Api29Helper.getGlobalWindowViews();
                if (views != null && !views.isEmpty()) {
                    return new ArrayList<>(views);
                }
            } catch (Throwable ignored) {}
        }
        try {
            Class<?> wmg = Class.forName("android.view.WindowManagerGlobal");
            Method getInstance = wmg.getDeclaredMethod("getInstance");
            getInstance.setAccessible(true);
            Object instance = getInstance.invoke(null);
            Field viewsField = wmg.getDeclaredField("mViews");
            viewsField.setAccessible(true);
            Object list = viewsField.get(instance);
            if (list instanceof List) {
                return new ArrayList<>((List<View>) list);
            }
        } catch (Throwable ignored) {}
        return Collections.emptyList();
    }

    /** Filters out stopped/background/detached windows so snapshots & screenshots only inspect live visible windows. */
    public static List<View> getVisibleWindowViews() {
        List<View> all = getGlobalWindowViews();
        List<View> visible = new ArrayList<>(all.size());
        for (View root : all) {
            if (isVisibleWindowRoot(root)) {
                visible.add(root);
            }
        }
        return visible;
    }

    public static boolean isVisibleWindowRoot(View root) {
        return root != null
                && root.isAttachedToWindow()
                && root.getVisibility() == View.VISIBLE
                && root.getWindowVisibility() == View.VISIBLE
                && root.getWidth() > 0
                && root.getHeight() > 0;
    }

    /**
     * Resolves physical full-screen dimensions matching View.getLocationOnScreen() coordinates.
     */
    @SuppressWarnings("deprecation")
    public static int[] getRealScreenSize(Application app, List<View> roots) {
        int w = 0;
        int h = 0;
        if (app != null) {
            try {
                WindowManager wm = (WindowManager) app.getSystemService(Context.WINDOW_SERVICE);
                if (wm != null) {
                    if (Build.VERSION.SDK_INT >= 30) {
                        Rect b = Api30Helper.getMaxWindowBounds(wm);
                        w = b.width();
                        h = b.height();
                    } else {
                        Display display = wm.getDefaultDisplay();
                        if (display != null) {
                            DisplayMetrics realDm = new DisplayMetrics();
                            display.getRealMetrics(realDm);
                            w = realDm.widthPixels;
                            h = realDm.heightPixels;
                        }
                    }
                }
            } catch (Throwable ignored) {}
            if (w <= 0 || h <= 0) {
                DisplayMetrics dm = app.getResources().getDisplayMetrics();
                w = dm.widthPixels;
                h = dm.heightPixels;
            }
        }
        // Only fall back to window roots if WindowManager metrics were unavailable
        if (w <= 0 || h <= 0) {
            int[] loc = new int[2];
            for (View root : roots) {
                if (root == null) continue;
                root.getLocationOnScreen(loc);
                w = Math.max(w, loc[0] + root.getWidth());
                h = Math.max(h, loc[1] + root.getHeight());
            }
        }
        return new int[]{w > 0 ? w : 1080, h > 0 ? h : 2400};
    }

    /**
     * Reads all live Activity instances from ActivityThread.mActivities so DecorView -> Activity
     * matching works accurately on Android 8-16 even when DecorContext obscures Activity context.
     */
    public static Map<View, Activity> buildDecorToActivityMap() {
        Map<View, Activity> map = new IdentityHashMap<>();
        try {
            if (!activityThreadResolved) {
                synchronized (WindowCollector.class) {
                    if (!activityThreadResolved) {
                        Class<?> atCls = Class.forName("android.app.ActivityThread");
                        Method curAt = atCls.getDeclaredMethod("currentActivityThread");
                        curAt.setAccessible(true);
                        Field activitiesField = atCls.getDeclaredField("mActivities");
                        activitiesField.setAccessible(true);
                        currentActivityThreadMethod = curAt;
                        mActivitiesField = activitiesField;
                        activityThreadResolved = true;
                    }
                }
            }
            if (currentActivityThreadMethod == null || mActivitiesField == null) return map;
            Object at = currentActivityThreadMethod.invoke(null);
            if (at == null) return map;

            Object activitiesObj = mActivitiesField.get(at);
            if (activitiesObj instanceof Map) {
                for (Object record : ((Map<?, ?>) activitiesObj).values()) {
                    if (record == null) continue;
                    Object actObj = ComposeInspector.readField(record, "activity");
                    if (actObj instanceof Activity) {
                        Activity act = (Activity) actObj;
                        Window win = act.getWindow();
                        if (win != null) {
                            View decor = win.peekDecorView();
                            if (decor != null) {
                                map.put(decor, act);
                            }
                        }
                    }
                }
            }
        } catch (Throwable ignored) {}
        return map;
    }

    public static WindowContext captureWindowContext() {
        Application app = NodeRegistry.currentApplication();
        List<View> roots = getVisibleWindowViews();
        int[] realSize = getRealScreenSize(app, roots);
        Map<View, Activity> decorToActivity = buildDecorToActivityMap();
        Map<View, String> fragmentMap = new IdentityHashMap<>();
        Map<View, String> dialogDecorToClass = new IdentityHashMap<>();
        Map<View, Window> dialogDecorToWindow = new IdentityHashMap<>();
        buildFragmentAndDialogMaps(roots, decorToActivity, fragmentMap, dialogDecorToClass, dialogDecorToWindow);
        return new WindowContext(
                app,
                roots,
                realSize,
                decorToActivity,
                fragmentMap,
                dialogDecorToClass,
                dialogDecorToWindow
        );
    }

    /** Streams Snapshot JSON directly as UTF-8 bytes with O(1) top-down bounds & visibility pruning. */
    public static void collectSnapshotBodyToBaos(
            WindowContext ctx,
            boolean includeProperties,
            long propertyNodeId,
            ExposedBaos out
    ) throws IOException, JSONException {
        collectSnapshotBodyToBaos(ctx, includeProperties, propertyNodeId, out, 0);
    }

    /**
     * Streams Snapshot JSON into {@code out} after reserving {@code reservePrefixBytes} at index 0
     * so {@link AgentEntry} can prepend the envelope prefix in-place without copying the frame.
     */
    public static void collectSnapshotBodyToBaos(
            WindowContext ctx,
            boolean includeProperties,
            long propertyNodeId,
            ExposedBaos out,
            int reservePrefixBytes
    ) throws IOException, JSONException {
        NodeRegistry.expungeStale();
        out.resetWithReserve(reservePrefixBytes);
        Application app = ctx.app;
        String pkg = app != null ? app.getPackageName() : "unknown";
        DisplayMetrics dm = app != null
                ? app.getResources().getDisplayMetrics()
                : new DisplayMetrics();

        int[] scratchLoc = new int[2];
        int[] verifyLoc = firstFastPathVerified ? null : new int[2];
        Rect scratchRect = new Rect();
        int winCount = ctx.roots.size();
        int remainingBudget = MAX_TOTAL_NODES;
        int perOverlay = computePerOverlayReserve(winCount, remainingBudget, MIN_OVERLAY_WINDOW_BUDGET);
        boolean[] truncated = new boolean[]{false};
        int[] winBudget = new int[1];
        // [0]=totalViewNodes, [1]=fastPathHits, [2]=verifyMismatches
        int[] fastPathStats = new int[3];
        long screenArea = (long) ctx.realSize[0] * (long) ctx.realSize[1];

        FastJsonWriter w = new FastJsonWriter(out);
        w.beginObject();
        w.key(K_PKG).value(pkg);
        w.key(K_PID).value(Process.myPid());
        w.key(K_SW).value(ctx.realSize[0]);
        w.key(K_SH).value(ctx.realSize[1]);
        w.key(K_DENSITY).value(dm.density > 0 ? dm.density : 3.0f);
        w.key(K_RO).value(false);
        w.key(K_DIRTY).writeJsonArray(PropertyMutator.getAliveDirtyNodeIds());

        w.key(K_WINDOWS).beginArray();
        for (int i = 0; i < winCount; i++) {
            int overlaysAbove = (winCount - 1) - i;
            int cap = Math.max(0, remainingBudget - overlaysAbove * perOverlay);
            if (cap == 0 && remainingBudget > 0) cap = 1;
            if (cap <= 0) {
                truncated[0] = true;
                break;
            }
            winBudget[0] = cap;
            writeWindowNode(
                    w, ctx.roots.get(i), ctx.decorToActivity, ctx.dialogDecorToClass, ctx.fragmentMap,
                    winBudget, truncated, includeProperties, propertyNodeId, scratchLoc, verifyLoc,
                    scratchRect, screenArea, fastPathStats);
            int used = cap - Math.max(0, winBudget[0]);
            remainingBudget = Math.max(0, remainingBudget - used);
        }
        w.endArray();
        w.key(K_TRUNCATED).value(truncated[0]);
        w.endObject();

        lastTotalViewNodes = fastPathStats[0];
        lastFastPathHits = fastPathStats[1];
        if (verifyLoc != null && fastPathStats[0] > 0) {
            lastFastPathVerifyMismatches = fastPathStats[2];
            firstFastPathVerified = true;
            int pct = (fastPathStats[1] * 100) / fastPathStats[0];
            try {
                Log.i(TAG, "Snapshot fastPath=" + fastPathStats[1] + "/" + fastPathStats[0]
                        + " (" + pct + "%) verifyMismatches=" + fastPathStats[2]);
            } catch (Throwable ignored) {}
        }
    }

    private static void writeWindowNode(
            FastJsonWriter w,
            View root,
            Map<View, Activity> decorToActivity,
            Map<View, String> dialogDecorToClass,
            Map<View, String> fragmentMap,
            int[] budget,
            boolean[] truncated,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            int[] verifyLoc,
            Rect scratchRect,
            long screenArea,
            int[] fastPathStats
    ) throws IOException, JSONException {
        root.getLocationOnScreen(scratchLoc);
        int left = scratchLoc[0];
        int top = scratchLoc[1];
        boolean rootClipOk = root.getGlobalVisibleRect(scratchRect);
        int clipL = rootClipOk ? scratchRect.left : 0;
        int clipT = rootClipOk ? scratchRect.top : 0;
        int clipR = rootClipOk ? scratchRect.right : 0;
        int clipB = rootClipOk ? scratchRect.bottom : 0;
        Activity matchedActivity = decorToActivity.get(root);
        String matchedDialogClass = dialogDecorToClass.get(root);
        String kind = classifyWindowKind(root, matchedActivity, matchedDialogClass);
        String title = resolveWindowTitle(root, matchedActivity, matchedDialogClass);

        w.beginObject();
        w.key(K_WIN_ID).value(NodeRegistry.idFor(root));
        w.key(K_KIND).value(kind);
        w.key(K_TITLE).value(title);
        w.key(K_BOUNDS).beginObject();
        w.key(K_LEFT).value(left);
        w.key(K_TOP).value(top);
        w.key(K_RIGHT).value(left + root.getWidth());
        w.key(K_BOTTOM).value(top + root.getHeight());
        w.endObject();
        w.key(K_ROOT);
        writeViewNode(
                w, root, fragmentMap, 0, budget, truncated, includeProperties, propertyNodeId,
                scratchLoc, verifyLoc, scratchRect, left, top, 0, 0, false, true,
                clipL, clipT, clipR, clipB, screenArea, fastPathStats);
        w.endObject();
    }

    private static boolean isIdentityTransform(View view) {
        return view.getTranslationX() == 0f
                && view.getTranslationY() == 0f
                && view.getScaleX() == 1f
                && view.getScaleY() == 1f
                && view.getRotation() == 0f
                && view.getRotationX() == 0f
                && view.getRotationY() == 0f
                && view.getAnimation() == null;
    }

    static void writeViewNode(
            FastJsonWriter w,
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
            int[] fastPathStats
    ) throws IOException, JSONException {
        budget[0]--;
        if (fastPathStats != null) {
            fastPathStats[0]++;
        }
        boolean selfIdentity = isIdentityTransform(view);
        boolean hasIdentity = !parentTransformed && depth > 0 && selfIdentity;
        int locX;
        int locY;
        boolean childTransformed;
        if (depth == 0) {
            // Root origin already fetched once in writeWindowNode; activate O(1) fast path for children
            locX = parentScreenX;
            locY = parentScreenY;
            childTransformed = !selfIdentity;
        } else if (hasIdentity) {
            locX = parentScreenX + view.getLeft() - parentScrollX;
            locY = parentScreenY + view.getTop() - parentScrollY;
            childTransformed = false;
            if (fastPathStats != null) {
                fastPathStats[1]++;
                if (verifyLoc != null) {
                    view.getLocationOnScreen(verifyLoc);
                    if (verifyLoc[0] != locX || verifyLoc[1] != locY) {
                        fastPathStats[2]++;
                    }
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
        String resId = ViewInspector.getResourceEntryName(view);
        String layoutRes = ViewInspector.getSourceLayoutResName(view);
        String fragName = fragmentMap != null ? fragmentMap.get(view) : null;

        int vw = view.getWidth();
        int vh = view.getHeight();
        int bw;
        int bh;
        if (hasIdentity || (depth == 0 && selfIdentity)) {
            bw = vw;
            bh = vh;
        } else {
            float sx = view.getScaleX();
            float sy = view.getScaleY();
            bw = Math.round(vw * Math.abs(sx));
            bh = Math.round(vh * Math.abs(sy));
        }

        Rect ownClip = (!childTransformed) ? view.getClipBounds() : null;
        boolean selfVisible = parentVisible
                && view.getVisibility() == View.VISIBLE
                && view.getAlpha() > 0f;
        boolean visible;
        if (hasIdentity) {
            int effClipL = clipL;
            int effClipT = clipT;
            int effClipR = clipR;
            int effClipB = clipB;
            if (ownClip != null) {
                effClipL = Math.max(effClipL, locX + ownClip.left);
                effClipT = Math.max(effClipT, locY + ownClip.top);
                effClipR = Math.min(effClipR, locX + ownClip.right);
                effClipB = Math.min(effClipB, locY + ownClip.bottom);
            }
            visible = selfVisible && isClippedRectVisible(locX, locY, bw, bh, effClipL, effClipT, effClipR, effClipB);
        } else if (depth == 0) {
            visible = selfVisible && bw > 0 && bh > 0 && clipR > clipL && clipB > clipT;
        } else {
            visible = selfVisible
                    && bw > 0
                    && bh > 0
                    && view.getGlobalVisibleRect(scratchRect)
                    && scratchRect.width() > 0
                    && scratchRect.height() > 0;
        }

        int childCount = (view instanceof ViewGroup) ? ((ViewGroup) view).getChildCount() : 0;
        boolean isLeaf = childCount == 0 && !meta.isComposeHost;

        w.beginObject();
        w.key(K_NODE_ID).value(nodeId);
        w.key(K_KIND).value(meta.isCustom ? "CustomView" : "XmlView");
        w.key(K_CLASS).value(meta.className);
        w.key(K_SIMPLE).value(meta.simpleName);
        if (resId != null) w.key(K_RES_ID).value(resId);
        if (layoutRes != null) w.key(K_LAYOUT).value(layoutRes);
        if (fragName != null) w.key(K_FRAG).value(fragName);
        if (view instanceof TextView) {
            CharSequence t = ((TextView) view).getText();
            if (t != null && t.length() > 0) {
                w.key(K_TEXT).valueTruncated(t, 40);
            }
        }
        CharSequence desc = view.getContentDescription();
        if (desc != null && desc.length() > 0) {
            w.key(K_DESC).value(desc.toString());
        }
        if (visible && isLeaf && screenArea > 0L
                && (long) bw * (long) bh * 10L >= screenArea * 9L
                && ViewInspector.isTransparentBackground(view)) {
            w.key(K_TRANS).value(true);
        }

        w.key(K_BOUNDS).beginObject();
        w.key(K_LEFT).value(locX);
        w.key(K_TOP).value(locY);
        w.key(K_RIGHT).value(locX + Math.max(0, bw));
        w.key(K_BOTTOM).value(locY + Math.max(0, bh));
        w.endObject();
        w.key(K_VISIBLE).value(visible);

        if (includeProperties || (propertyNodeId != 0L && nodeId == propertyNodeId)) {
            w.key(K_PROPS).writeJsonArray(ViewInspector.collectProperties(view));
        }

        w.key(K_CHILDREN).beginArray();
        if (depth >= 64 || budget[0] <= 0) {
            if (truncated != null && (childCount > 0 || meta.isComposeHost)) {
                truncated[0] = true;
            }
        } else {
            java.util.Set<View> embeddedInterop = null;
            if (meta.isComposeHost) {
                embeddedInterop = Collections.newSetFromMap(new IdentityHashMap<>());
                ComposeInspector.writeComposeChildren(
                        w, view, locX, locY, fragmentMap, embeddedInterop, depth, budget, truncated,
                        includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect, screenArea, fastPathStats);
            }
            if (childCount > 0) {
                ViewGroup vg = (ViewGroup) view;
                int myScrollX = childTransformed ? 0 : vg.getScrollX();
                int myScrollY = childTransformed ? 0 : vg.getScrollY();
                int childClipL = clipL;
                int childClipT = clipT;
                int childClipR = clipR;
                int childClipB = clipB;
                if (!childTransformed) {
                    if (vg.getClipChildren()) {
                        if (locX > childClipL) childClipL = locX;
                        if (locY > childClipT) childClipT = locY;
                        if (locX + bw < childClipR) childClipR = locX + bw;
                        if (locY + bh < childClipB) childClipB = locY + bh;
                    }
                    if (ownClip != null) {
                        int cl = locX + ownClip.left;
                        int ct = locY + ownClip.top;
                        int cr = locX + ownClip.right;
                        int cb = locY + ownClip.bottom;
                        if (cl > childClipL) childClipL = cl;
                        if (ct > childClipT) childClipT = ct;
                        if (cr < childClipR) childClipR = cr;
                        if (cb < childClipB) childClipB = cb;
                    }
                }
                boolean needsZSort = false;
                float prevZ = Float.NEGATIVE_INFINITY;
                for (int i = 0; i < childCount; i++) {
                    View child = vg.getChildAt(i);
                    if (child == null) continue;
                    float z = child.getZ();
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
                        View child = vg.getChildAt(i);
                        if (child != null) sorted[n++] = child;
                    }
                    Arrays.sort(sorted, 0, n, Comparator.comparingDouble(View::getZ));
                    for (int i = 0; i < n; i++) {
                        if (embeddedInterop != null && embeddedInterop.contains(sorted[i])) continue;
                        if (budget[0] <= 0) {
                            if (truncated != null) truncated[0] = true;
                            break;
                        }
                        writeViewNode(w, sorted[i], fragmentMap, depth + 1, budget, truncated,
                                includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                                locX, locY, myScrollX, myScrollY, childTransformed, selfVisible,
                                childClipL, childClipT, childClipR, childClipB, screenArea, fastPathStats);
                    }
                } else {
                    for (int i = 0; i < childCount; i++) {
                        View child = vg.getChildAt(i);
                        if (child != null && (embeddedInterop == null || !embeddedInterop.contains(child))) {
                            if (budget[0] <= 0) {
                                if (truncated != null) truncated[0] = true;
                                break;
                            }
                            writeViewNode(w, child, fragmentMap, depth + 1, budget, truncated,
                                    includeProperties, propertyNodeId, scratchLoc, verifyLoc, scratchRect,
                                    locX, locY, myScrollX, myScrollY, childTransformed, selfVisible,
                                    childClipL, childClipT, childClipR, childClipB, screenArea, fastPathStats);
                        }
                    }
                }
            }
        }
        w.endArray();
        w.endObject();
    }

    private static String classifyWindowKind(View root, Activity matchedActivity, String matchedDialogClass) {
        if (matchedActivity != null) {
            return "Activity";
        }
        if (matchedDialogClass != null) {
            return "Dialog";
        }
        String cls = root.getClass().getName();
        if (cls.contains("PopupDecorView") || cls.contains("PopupBackgroundView")) {
            return "PopupWindow";
        }
        ViewGroup.LayoutParams lp = root.getLayoutParams();
        if (lp instanceof WindowManager.LayoutParams) {
            WindowManager.LayoutParams wlp = (WindowManager.LayoutParams) lp;
            if (wlp.type == WindowManager.LayoutParams.TYPE_TOAST) return "Toast";
            if (wlp.type == WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY) {
                return "PopupWindow";
            }
            if (wlp.type == WindowManager.LayoutParams.TYPE_APPLICATION_PANEL
                    || wlp.type == WindowManager.LayoutParams.TYPE_APPLICATION_SUB_PANEL) {
                return "PopupWindow";
            }
            if (wlp.type == WindowManager.LayoutParams.TYPE_BASE_APPLICATION) {
                return "Activity";
            }
            if (wlp.type == WindowManager.LayoutParams.TYPE_APPLICATION) {
                Object cb = extractWindowCallback(root);
                if (cb instanceof android.app.Dialog) return "Dialog";
                if (cb instanceof Activity) return "Activity";
                return "Dialog";
            }
        }
        Object cb = extractWindowCallback(root);
        if (cb instanceof android.app.Dialog) return "Dialog";
        if (cb instanceof Activity) return "Activity";
        return "Other";
    }

    private static String resolveWindowTitle(View root, Activity matchedActivity, String matchedDialogClass) {
        if (matchedActivity != null) {
            return matchedActivity.getClass().getName();
        }
        if (matchedDialogClass != null) {
            return matchedDialogClass;
        }
        if (root.getClass().getName().contains("PopupDecorView")) {
            Object outer = ComposeInspector.readField(root, "this$0");
            if (outer != null) {
                return outer.getClass().getName();
            }
        }
        Object cb = extractWindowCallback(root);
        if (cb instanceof Activity) {
            return cb.getClass().getName();
        }
        if (cb instanceof android.app.Dialog) {
            return cb.getClass().getName();
        }
        ViewGroup.LayoutParams lp = root.getLayoutParams();
        if (lp instanceof WindowManager.LayoutParams) {
            CharSequence t = ((WindowManager.LayoutParams) lp).getTitle();
            if (t != null && t.length() > 0) return t.toString();
        }
        return root.getClass().getSimpleName();
    }

    private static Object extractWindowCallback(View decorView) {
        try {
            Object win = ComposeInspector.readField(decorView, "mWindow");
            if (win instanceof Window) {
                return ((Window) win).getCallback();
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static Activity unwrapActivity(Context ctx) {
        int guard = 0;
        while (ctx instanceof ContextWrapper && guard++ < 10) {
            if (ctx instanceof Activity) return (Activity) ctx;
            ctx = ((ContextWrapper) ctx).getBaseContext();
        }
        return ctx instanceof Activity ? (Activity) ctx : null;
    }

    private static void buildFragmentAndDialogMaps(
            List<View> roots,
            Map<View, Activity> decorToActivity,
            Map<View, String> fragmentMap,
            Map<View, String> dialogDecorToClass,
            Map<View, Window> dialogDecorToWindow
    ) {
        // Scan only Activities backing currently visible window roots (skip stopped backstack Activities)
        IdentityHashMap<Activity, Boolean> scanned = new IdentityHashMap<>();
        for (View root : roots) {
            if (root == null) continue;
            Activity act = decorToActivity.get(root);
            if (act != null && scanned.put(act, Boolean.TRUE) == null) {
                collectFragmentsForActivity(act, fragmentMap, dialogDecorToClass, dialogDecorToWindow);
            }
            Activity ctxAct = unwrapActivity(root.getContext());
            if (ctxAct != null && scanned.put(ctxAct, Boolean.TRUE) == null) {
                collectFragmentsForActivity(ctxAct, fragmentMap, dialogDecorToClass, dialogDecorToWindow);
            }
        }
    }

    private static void collectFragmentsForActivity(
            Activity act,
            Map<View, String> map,
            Map<View, String> dialogDecorToClass,
            Map<View, Window> dialogDecorToWindow
    ) {
        Object sfm = ComposeInspector.invokeZeroArg(act, "getSupportFragmentManager");
        if (sfm != null) {
            collectFragmentsRecursive(sfm, map, dialogDecorToClass, dialogDecorToWindow, 0);
        }
    }

    private static boolean isViewActuallyVisible(View view) {
        return isViewActuallyVisible(view, new Rect());
    }

    private static boolean isViewActuallyVisible(View view, Rect visRect) {
        if (view == null || !view.isShown() || view.getAlpha() <= 0f) return false;
        if (view.getWidth() <= 0 || view.getHeight() <= 0) return false;
        return view.getGlobalVisibleRect(visRect) && visRect.width() > 0 && visRect.height() > 0;
    }

    private static boolean isFragmentVisibleOnScreen(Object frag, View fragView) {
        if (!isViewActuallyVisible(fragView)) return false;
        if (Boolean.TRUE.equals(ComposeInspector.invokeZeroArg(frag, "isHidden"))) return false;
        Object added = ComposeInspector.invokeZeroArg(frag, "isAdded");
        if (added instanceof Boolean && !((Boolean) added)) return false;
        Object vis = ComposeInspector.invokeZeroArg(frag, "isVisible");
        if (vis instanceof Boolean && !((Boolean) vis)) return false;
        return true;
    }

    private static void collectFragmentsRecursive(
            Object fragmentManager,
            Map<View, String> map,
            Map<View, String> dialogDecorToClass,
            Map<View, Window> dialogDecorToWindow,
            int depth
    ) {
        if (fragmentManager == null || depth > 8) return;
        Object frags = ComposeInspector.invokeZeroArg(fragmentManager, "getFragments");
        if (!(frags instanceof List)) return;
        for (Object frag : (List<?>) frags) {
            if (frag == null) continue;
            String fragClass = frag.getClass().getName();
            Object v = ComposeInspector.invokeZeroArg(frag, "getView");
            boolean onScreen = (v instanceof View) && isFragmentVisibleOnScreen(frag, (View) v);
            if (onScreen) {
                map.put((View) v, fragClass);
            }
            // Match active DialogFragment / BottomSheetDialogFragment to its Dialog DecorView & Window
            Object dialogObj = ComposeInspector.invokeZeroArg(frag, "getDialog");
            if (dialogObj instanceof android.app.Dialog && ((android.app.Dialog) dialogObj).isShowing()) {
                Window dWin = ((android.app.Dialog) dialogObj).getWindow();
                if (dWin != null) {
                    View decor = dWin.peekDecorView();
                    if (decor != null) {
                        dialogDecorToClass.put(decor, fragClass);
                        dialogDecorToWindow.put(decor, dWin);
                    }
                }
            }
            if (onScreen || dialogObj != null) {
                Object childFm = ComposeInspector.invokeZeroArg(frag, "getChildFragmentManager");
                if (childFm != null && childFm != fragmentManager) {
                    collectFragmentsRecursive(childFm, map, dialogDecorToClass, dialogDecorToWindow, depth + 1);
                }
            }
        }
    }
}
