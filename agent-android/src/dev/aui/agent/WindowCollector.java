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
import android.view.inspector.WindowInspector;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collections;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;

public final class WindowCollector {
    private WindowCollector() {}

    @SuppressWarnings("unchecked")
    public static List<View> getGlobalWindowViews() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                List<View> views = WindowInspector.getGlobalWindowViews();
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

    /**
     * Resolves physical full-screen dimensions matching View.getLocationOnScreen() coordinates.
     */
    public static int[] getRealScreenSize(Application app, List<View> roots) {
        int w = 0;
        int h = 0;
        if (app != null) {
            try {
                WindowManager wm = (WindowManager) app.getSystemService(Context.WINDOW_SERVICE);
                if (wm != null) {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        Rect b = wm.getMaximumWindowMetrics().getBounds();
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
        // Ensure dimensions cover every window root
        int[] loc = new int[2];
        for (View root : roots) {
            if (root == null) continue;
            root.getLocationOnScreen(loc);
            w = Math.max(w, loc[0] + root.getWidth());
            h = Math.max(h, loc[1] + root.getHeight());
        }
        return new int[]{w > 0 ? w : 1080, h > 0 ? h : 2400};
    }

    /**
     * Reads all live Activity instances from ActivityThread.mActivities so DecorView -> Activity
     * matching works accurately on Android 10-16 even when DecorContext obscures Activity context.
     */
    public static Map<View, Activity> buildDecorToActivityMap() {
        Map<View, Activity> map = new IdentityHashMap<>();
        try {
            Class<?> atCls = Class.forName("android.app.ActivityThread");
            Method curAt = atCls.getDeclaredMethod("currentActivityThread");
            curAt.setAccessible(true);
            Object at = curAt.invoke(null);
            if (at == null) return map;

            Field activitiesField = atCls.getDeclaredField("mActivities");
            activitiesField.setAccessible(true);
            Object activitiesObj = activitiesField.get(at);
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

    public static JSONObject collectSnapshot() throws JSONException {
        Application app = NodeRegistry.currentApplication();
        String pkg = app != null ? app.getPackageName() : "unknown";
        DisplayMetrics dm = app != null
                ? app.getResources().getDisplayMetrics()
                : new DisplayMetrics();

        List<View> roots = getGlobalWindowViews();
        int[] realSize = getRealScreenSize(app, roots);
        Map<View, Activity> decorToActivity = buildDecorToActivityMap();
        Map<View, String> fragmentMap = new IdentityHashMap<>();
        Map<View, String> dialogDecorToClass = new IdentityHashMap<>();
        buildFragmentAndDialogMaps(roots, decorToActivity, fragmentMap, dialogDecorToClass);

        JSONArray windowsArr = new JSONArray();
        for (View root : roots) {
            if (root == null) continue;
            windowsArr.put(buildWindowJson(root, decorToActivity, dialogDecorToClass, fragmentMap));
        }

        JSONObject snap = new JSONObject();
        snap.put("package_name", pkg);
        snap.put("pid", Process.myPid());
        snap.put("screen_width", realSize[0]);
        snap.put("screen_height", realSize[1]);
        snap.put("density", dm.density > 0 ? dm.density : 3.0f);
        snap.put("read_only_mode", false);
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
        win.put("root", buildViewNodeJson(root, fragmentMap, 0));
        return win;
    }

    public static JSONObject buildViewNodeJson(View view, Map<View, String> fragmentMap, int depth) throws JSONException {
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

        JSONObject rect = new JSONObject();
        rect.put("left", loc[0]);
        rect.put("top", loc[1]);
        rect.put("right", loc[0] + view.getWidth());
        rect.put("bottom", loc[1] + view.getHeight());
        obj.put("bounds", rect);
        obj.put("visible", isViewActuallyVisible(view));
        obj.put("properties", ViewInspector.collectProperties(view));

        JSONArray children = new JSONArray();
        if (depth < 64) {
            if (ComposeInspector.isComposeHostView(view)) {
                JSONArray composeKids = ComposeInspector.collectComposeChildren(view, loc[0], loc[1]);
                for (int i = 0; i < composeKids.length(); i++) {
                    children.put(composeKids.get(i));
                }
            }
            if (view instanceof ViewGroup) {
                ViewGroup vg = (ViewGroup) view;
                for (int i = 0; i < vg.getChildCount(); i++) {
                    View child = vg.getChildAt(i);
                    if (child != null) {
                        children.put(buildViewNodeJson(child, fragmentMap, depth + 1));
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
                // Activity DecorViews are already matched above via ActivityThread.mActivities;
                // secondary TYPE_APPLICATION windows sharing an Activity context are Dialogs/BottomSheets.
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
        // Check PopupWindow outer enclosing instance (`this$0`) on PopupDecorView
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
            Map<View, String> dialogDecorToClass
    ) {
        for (Activity act : decorToActivity.values()) {
            collectFragmentsForActivity(act, fragmentMap, dialogDecorToClass);
        }
        for (View root : roots) {
            Activity act = unwrapActivity(root.getContext());
            if (act != null && !decorToActivity.containsValue(act)) {
                collectFragmentsForActivity(act, fragmentMap, dialogDecorToClass);
            }
        }
    }

    private static void collectFragmentsForActivity(
            Activity act,
            Map<View, String> map,
            Map<View, String> dialogDecorToClass
    ) {
        Object sfm = ComposeInspector.invokeZeroArg(act, "getSupportFragmentManager");
        if (sfm != null) {
            collectFragmentsRecursive(sfm, map, dialogDecorToClass, 0);
        }
    }

    private static boolean isViewActuallyVisible(View view) {
        if (view == null || !view.isShown() || view.getAlpha() <= 0f) return false;
        if (view.getWidth() <= 0 || view.getHeight() <= 0) return false;
        Rect visRect = new Rect();
        return view.getGlobalVisibleRect(visRect) && visRect.width() > 0 && visRect.height() > 0;
    }

    private static boolean isFragmentVisibleOnScreen(Object frag, View fragView) {
        if (!isViewActuallyVisible(fragView)) return false;
        if (Boolean.TRUE.equals(ComposeInspector.invokeZeroArg(frag, "isHidden"))) return false;
        Object vis = ComposeInspector.invokeZeroArg(frag, "isVisible");
        if (vis instanceof Boolean && !((Boolean) vis)) return false;
        Object resumed = ComposeInspector.invokeZeroArg(frag, "isResumed");
        if (resumed instanceof Boolean && !((Boolean) resumed)) return false;
        return true;
    }

    private static void collectFragmentsRecursive(
            Object fragmentManager,
            Map<View, String> map,
            Map<View, String> dialogDecorToClass,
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
            // Match active DialogFragment / BottomSheetDialogFragment to its Dialog DecorView
            Object dialogObj = ComposeInspector.invokeZeroArg(frag, "getDialog");
            if (dialogObj instanceof android.app.Dialog && ((android.app.Dialog) dialogObj).isShowing()) {
                Window dWin = ((android.app.Dialog) dialogObj).getWindow();
                if (dWin != null) {
                    View decor = dWin.peekDecorView();
                    if (decor != null) {
                        dialogDecorToClass.put(decor, fragClass);
                    }
                }
            }
            // Only recurse into visible/active parent fragments (or DialogFragments) so hidden tabs'
            // child ViewPager fragments don't pollute the current page list.
            if (onScreen || dialogObj != null) {
                Object childFm = ComposeInspector.invokeZeroArg(frag, "getChildFragmentManager");
                if (childFm != null && childFm != fragmentManager) {
                    collectFragmentsRecursive(childFm, map, dialogDecorToClass, depth + 1);
                }
            }
        }
    }
}
