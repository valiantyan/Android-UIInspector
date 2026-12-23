package dev.aui.agent;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.content.ContextWrapper;
import android.graphics.Rect;
import android.os.Build;
import android.os.Process;
import android.util.DisplayMetrics;
import android.util.JsonWriter;
import android.view.Display;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.view.WindowManager;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;

public final class WindowCollector {
    private static final int MAX_TOTAL_NODES = 1500;
    private static volatile boolean activityThreadResolved = false;
    private static volatile Method currentActivityThreadMethod = null;
    private static volatile Field mActivitiesField = null;

    /** ByteArrayOutputStream exposing its backing buffer to avoid full copies on frame write. */
    public static final class ExposedBaos extends ByteArrayOutputStream {
        public ExposedBaos(int initialCapacity) {
            super(initialCapacity);
        }

        public byte[] buffer() {
            return buf;
        }

        public int length() {
            return count;
        }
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

    /** Streams the Snapshot JSON body directly with JsonWriter (zero JSONObject DOM, reused Rect/loc). */
    public static void collectSnapshotBodyToBaos(
            WindowContext ctx,
            boolean includeProperties,
            long propertyNodeId,
            ExposedBaos out
    ) throws IOException, JSONException {
        out.reset();
        Application app = ctx.app;
        String pkg = app != null ? app.getPackageName() : "unknown";
        DisplayMetrics dm = app != null
                ? app.getResources().getDisplayMetrics()
                : new DisplayMetrics();

        int[] scratchLoc = new int[2];
        Rect scratchRect = new Rect();
        int[] budget = new int[]{MAX_TOTAL_NODES};

        OutputStreamWriter osw = new OutputStreamWriter(out, StandardCharsets.UTF_8);
        JsonWriter w = new JsonWriter(osw);
        w.beginObject();
        w.name("package_name").value(pkg);
        w.name("pid").value(Process.myPid());
        w.name("screen_width").value(ctx.realSize[0]);
        w.name("screen_height").value(ctx.realSize[1]);
        w.name("density").value(dm.density > 0 ? dm.density : 3.0f);
        w.name("read_only_mode").value(false);

        w.name("dirty_node_ids");
        ViewInspector.writeJsonArray(w, PropertyMutator.getAliveDirtyNodeIds());

        w.name("windows").beginArray();
        for (View root : ctx.roots) {
            if (budget[0] <= 0) break;
            writeWindowNode(
                    w, root, ctx.decorToActivity, ctx.dialogDecorToClass, ctx.fragmentMap,
                    budget, includeProperties, propertyNodeId, scratchLoc, scratchRect);
        }
        w.endArray();
        w.endObject();
        w.flush();
    }

    private static void writeWindowNode(
            JsonWriter w,
            View root,
            Map<View, Activity> decorToActivity,
            Map<View, String> dialogDecorToClass,
            Map<View, String> fragmentMap,
            int[] budget,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            Rect scratchRect
    ) throws IOException, JSONException {
        root.getLocationOnScreen(scratchLoc);
        int left = scratchLoc[0];
        int top = scratchLoc[1];
        Activity matchedActivity = decorToActivity.get(root);
        String matchedDialogClass = dialogDecorToClass.get(root);
        String kind = classifyWindowKind(root, matchedActivity, matchedDialogClass);
        String title = resolveWindowTitle(root, matchedActivity, matchedDialogClass);

        w.beginObject();
        w.name("window_id").value(NodeRegistry.idFor(root));
        w.name("kind").value(kind);
        w.name("title").value(title);
        w.name("bounds").beginObject();
        w.name("left").value(left);
        w.name("top").value(top);
        w.name("right").value(left + root.getWidth());
        w.name("bottom").value(top + root.getHeight());
        w.endObject();
        w.name("root");
        writeViewNode(w, root, fragmentMap, 0, budget, includeProperties, propertyNodeId, scratchLoc, scratchRect);
        w.endObject();
    }

    static void writeViewNode(
            JsonWriter w,
            View view,
            Map<View, String> fragmentMap,
            int depth,
            int[] budget,
            boolean includeProperties,
            long propertyNodeId,
            int[] scratchLoc,
            Rect scratchRect
    ) throws IOException, JSONException {
        budget[0]--;
        view.getLocationOnScreen(scratchLoc);
        int locX = scratchLoc[0];
        int locY = scratchLoc[1];

        long nodeId = NodeRegistry.idFor(view);
        boolean custom = ViewInspector.isCustomView(view);
        String resId = ViewInspector.getResourceEntryName(view);
        String layoutRes = ViewInspector.getSourceLayoutResName(view);
        String fragName = fragmentMap != null ? fragmentMap.get(view) : null;

        w.beginObject();
        w.name("node_id").value(nodeId);
        w.name("kind").value(custom ? "CustomView" : "XmlView");
        w.name("class_name").value(view.getClass().getName());
        w.name("simple_name").value(view.getClass().getSimpleName());
        if (resId != null) w.name("res_id_name").value(resId);
        if (layoutRes != null) w.name("source_layout_res").value(layoutRes);
        if (fragName != null) w.name("fragment_name").value(fragName);
        if (view instanceof TextView) {
            CharSequence t = ((TextView) view).getText();
            if (t != null && t.length() > 0) {
                String s = t.toString();
                w.name("text_preview").value(s.length() > 40 ? s.substring(0, 40) + "…" : s);
            }
        }
        CharSequence desc = view.getContentDescription();
        if (desc != null && desc.length() > 0) {
            w.name("content_desc").value(desc.toString());
        }
        if (ViewInspector.isTransparentBackground(view)) {
            w.name("transparent_bg").value(true);
        }

        float sx = view.getScaleX();
        float sy = view.getScaleY();
        int bw = Math.round(view.getWidth() * Math.abs(sx));
        int bh = Math.round(view.getHeight() * Math.abs(sy));
        w.name("bounds").beginObject();
        w.name("left").value(locX);
        w.name("top").value(locY);
        w.name("right").value(locX + Math.max(0, bw));
        w.name("bottom").value(locY + Math.max(0, bh));
        w.endObject();
        w.name("visible").value(isViewActuallyVisible(view, scratchRect));

        if (includeProperties || (propertyNodeId != 0L && nodeId == propertyNodeId)) {
            w.name("properties");
            ViewInspector.writeJsonArray(w, ViewInspector.collectProperties(view));
        }

        w.name("children").beginArray();
        if (depth < 64 && budget[0] > 0) {
            java.util.Set<View> embeddedInterop = null;
            if (ComposeInspector.isComposeHostView(view)) {
                embeddedInterop = Collections.newSetFromMap(new IdentityHashMap<>());
                ComposeInspector.writeComposeChildren(
                        w, view, locX, locY, fragmentMap, embeddedInterop, depth, budget,
                        includeProperties, propertyNodeId, scratchLoc, scratchRect);
            }
            if (view instanceof ViewGroup) {
                ViewGroup vg = (ViewGroup) view;
                int count = vg.getChildCount();
                if (count > 0) {
                    boolean needsZSort = false;
                    float prevZ = Float.NEGATIVE_INFINITY;
                    for (int i = 0; i < count; i++) {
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
                        View[] sorted = new View[count];
                        int n = 0;
                        for (int i = 0; i < count; i++) {
                            View child = vg.getChildAt(i);
                            if (child != null) sorted[n++] = child;
                        }
                        Arrays.sort(sorted, 0, n, Comparator.comparingDouble(View::getZ));
                        for (int i = 0; i < n && budget[0] > 0; i++) {
                            if (embeddedInterop != null && embeddedInterop.contains(sorted[i])) continue;
                            writeViewNode(w, sorted[i], fragmentMap, depth + 1, budget,
                                    includeProperties, propertyNodeId, scratchLoc, scratchRect);
                        }
                    } else {
                        for (int i = 0; i < count && budget[0] > 0; i++) {
                            View child = vg.getChildAt(i);
                            if (child != null && (embeddedInterop == null || !embeddedInterop.contains(child))) {
                                writeViewNode(w, child, fragmentMap, depth + 1, budget,
                                        includeProperties, propertyNodeId, scratchLoc, scratchRect);
                            }
                        }
                    }
                }
            }
        }
        w.endArray();
        w.endObject();
    }

    public static JSONObject collectSnapshot(WindowContext ctx) throws JSONException {
        Application app = ctx.app;
        String pkg = app != null ? app.getPackageName() : "unknown";
        DisplayMetrics dm = app != null
                ? app.getResources().getDisplayMetrics()
                : new DisplayMetrics();

        JSONArray windowsArr = new JSONArray();
        for (View root : ctx.roots) {
            windowsArr.put(buildWindowJson(root, ctx.decorToActivity, ctx.dialogDecorToClass, ctx.fragmentMap));
        }

        JSONObject snap = new JSONObject();
        snap.put("package_name", pkg);
        snap.put("pid", Process.myPid());
        snap.put("screen_width", ctx.realSize[0]);
        snap.put("screen_height", ctx.realSize[1]);
        snap.put("density", dm.density > 0 ? dm.density : 3.0f);
        snap.put("read_only_mode", false);
        snap.put("dirty_node_ids", PropertyMutator.getAliveDirtyNodeIds());
        snap.put("windows", windowsArr);
        return snap;
    }

    private static JSONObject buildWindowJson(
            View root,
            Map<View, Activity> decorToActivity,
            Map<View, String> dialogDecorToClass,
            Map<View, String> fragmentMap
    ) throws JSONException {
        int[] loc = new int[2];
        root.getLocationOnScreen(loc);
        JSONObject bounds = new JSONObject();
        bounds.put("left", loc[0]);
        bounds.put("top", loc[1]);
        bounds.put("right", loc[0] + root.getWidth());
        bounds.put("bottom", loc[1] + root.getHeight());

        Activity matchedActivity = decorToActivity.get(root);
        String matchedDialogClass = dialogDecorToClass.get(root);
        String kind = classifyWindowKind(root, matchedActivity, matchedDialogClass);
        String title = resolveWindowTitle(root, matchedActivity, matchedDialogClass);

        JSONObject win = new JSONObject();
        win.put("window_id", NodeRegistry.idFor(root));
        win.put("kind", kind);
        win.put("title", title);
        win.put("bounds", bounds);
        win.put("root", buildViewNodeJson(root, fragmentMap, 0, new int[]{MAX_TOTAL_NODES}));
        return win;
    }

    public static JSONObject buildViewNodeJson(View view, Map<View, String> fragmentMap, int depth) throws JSONException {
        return buildViewNodeJson(view, fragmentMap, depth, new int[]{MAX_TOTAL_NODES});
    }

    public static JSONObject buildViewNodeJson(View view, Map<View, String> fragmentMap, int depth, int[] budget) throws JSONException {
        budget[0]--;
        int[] loc = new int[2];
        view.getLocationOnScreen(loc);

        boolean custom = ViewInspector.isCustomView(view);
        String kind = custom ? "CustomView" : "XmlView";
        String resId = ViewInspector.getResourceEntryName(view);
        String layoutRes = ViewInspector.getSourceLayoutResName(view);
        String fragName = fragmentMap != null ? fragmentMap.get(view) : null;

        JSONObject obj = new JSONObject();
        obj.put("node_id", NodeRegistry.idFor(view));
        obj.put("kind", kind);
        obj.put("class_name", view.getClass().getName());
        obj.put("simple_name", view.getClass().getSimpleName());
        if (resId != null) obj.put("res_id_name", resId);
        if (layoutRes != null) obj.put("source_layout_res", layoutRes);
        if (fragName != null) obj.put("fragment_name", fragName);
        if (view instanceof TextView) {
            CharSequence t = ((TextView) view).getText();
            if (t != null && t.length() > 0) {
                String s = t.toString();
                obj.put("text_preview", s.length() > 40 ? s.substring(0, 40) + "…" : s);
            }
        }

        // Reflect scale transforms in bounds when View is scaled around pivot
        float sx = view.getScaleX();
        float sy = view.getScaleY();
        int bw = Math.round(view.getWidth() * Math.abs(sx));
        int bh = Math.round(view.getHeight() * Math.abs(sy));
        JSONObject rect = new JSONObject();
        rect.put("left", loc[0]);
        rect.put("top", loc[1]);
        rect.put("right", loc[0] + Math.max(0, bw));
        rect.put("bottom", loc[1] + Math.max(0, bh));
        obj.put("bounds", rect);
        obj.put("visible", isViewActuallyVisible(view));
        obj.put("properties", ViewInspector.collectProperties(view));

        JSONArray children = new JSONArray();
        if (depth < 64 && budget[0] > 0) {
            java.util.Set<View> embeddedInterop = null;
            if (ComposeInspector.isComposeHostView(view)) {
                embeddedInterop = Collections.newSetFromMap(new IdentityHashMap<>());
                JSONArray composeKids = ComposeInspector.collectComposeChildren(
                        view, loc[0], loc[1], fragmentMap, embeddedInterop, depth);
                for (int i = 0; i < composeKids.length(); i++) {
                    children.put(composeKids.get(i));
                }
            }
            if (view instanceof ViewGroup) {
                ViewGroup vg = (ViewGroup) view;
                int count = vg.getChildCount();
                if (count > 0) {
                    boolean needsZSort = false;
                    float prevZ = Float.NEGATIVE_INFINITY;
                    for (int i = 0; i < count; i++) {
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
                        View[] sorted = new View[count];
                        int n = 0;
                        for (int i = 0; i < count; i++) {
                            View child = vg.getChildAt(i);
                            if (child != null) sorted[n++] = child;
                        }
                        Arrays.sort(sorted, 0, n, Comparator.comparingDouble(View::getZ));
                        for (int i = 0; i < n && budget[0] > 0; i++) {
                            if (embeddedInterop != null && embeddedInterop.contains(sorted[i])) continue;
                            children.put(buildViewNodeJson(sorted[i], fragmentMap, depth + 1, budget));
                        }
                    } else {
                        for (int i = 0; i < count && budget[0] > 0; i++) {
                            View child = vg.getChildAt(i);
                            if (child != null && (embeddedInterop == null || !embeddedInterop.contains(child))) {
                                children.put(buildViewNodeJson(child, fragmentMap, depth + 1, budget));
                            }
                        }
                    }
                }
            }
        }
        obj.put("children", children);
        return obj;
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
        for (Activity act : decorToActivity.values()) {
            collectFragmentsForActivity(act, fragmentMap, dialogDecorToClass, dialogDecorToWindow);
        }
        for (View root : roots) {
            if (root == null) continue;
            Activity act = unwrapActivity(root.getContext());
            if (act != null && !decorToActivity.containsValue(act)) {
                collectFragmentsForActivity(act, fragmentMap, dialogDecorToClass, dialogDecorToWindow);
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
