package dev.aui.agent;

import android.app.Activity;
import android.app.Application;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.ViewGroup;

import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Watches Activity transitions, Fragment transactions, Dialog/PopupWindow show/dismiss,
 * and in-Activity layout/drawer/pager changes, pushing debounced + post-animation settle
 * PageChanged events so the desktop UI stays in sync immediately.
 */
public final class PageChangeObserver {
    public interface Listener {
        void onPageChanged(String reason);
    }

    private static final long DEBOUNCE_MS = 150;
    private static final long ANIMATION_SETTLE_MS = 380;
    private static final long POLL_MS = 250;

    private final Handler mainHandler = new Handler(Looper.getMainLooper());
    private final AtomicBoolean installed = new AtomicBoolean(false);
    private final AtomicReference<Listener> activeListener = new AtomicReference<>(null);
    private long lastUiSignature = 0L;
    private String pendingReason = "ui_updated";

    private final Runnable notifyTask = () -> {
        Listener l = activeListener.get();
        if (l != null) {
            l.onPageChanged(pendingReason);
        }
    };

    private final Runnable settleTask = () -> {
        Listener l = activeListener.get();
        if (l != null) {
            lastUiSignature = computeUiSignature();
            l.onPageChanged(pendingReason + ":settled");
        }
    };

    private final Runnable pollTask = new Runnable() {
        @Override
        public void run() {
            if (activeListener.get() != null) {
                try {
                    long sig = computeUiSignature();
                    if (sig != lastUiSignature) {
                        lastUiSignature = sig;
                        scheduleNotify("ui_hierarchy_changed", true);
                    }
                } catch (Throwable ignored) {}
            }
            mainHandler.postDelayed(this, POLL_MS);
        }
    };

    public void setListener(Listener listener) {
        activeListener.set(listener);
        if (listener != null) {
            if (installed.compareAndSet(false, true)) {
                installCallbacks();
            } else {
                mainHandler.post(() -> lastUiSignature = computeUiSignature());
            }
        }
    }

    /** Clears listener only if it still matches `expected`, preventing stale client teardown races. */
    public void clearListener(Listener expected) {
        activeListener.compareAndSet(expected, null);
    }

    /** Resyncs baseline signature after a desktop-initiated property edit to avoid self-echo refresh. */
    public void syncSignatureNow() {
        try {
            lastUiSignature = computeUiSignature();
        } catch (Throwable ignored) {}
    }

    private void installCallbacks() {
        Application app = NodeRegistry.currentApplication();
        if (app != null) {
            app.registerActivityLifecycleCallbacks(new Application.ActivityLifecycleCallbacks() {
                @Override public void onActivityCreated(Activity a, Bundle b) {}
                @Override public void onActivityStarted(Activity a) {}
                @Override public void onActivityResumed(Activity a) {
                    scheduleNotify("activity_resumed:" + a.getClass().getSimpleName(), true);
                }
                @Override public void onActivityPaused(Activity a) {}
                @Override public void onActivityStopped(Activity a) {
                    scheduleNotify("activity_stopped:" + a.getClass().getSimpleName(), false);
                }
                @Override public void onActivitySaveInstanceState(Activity a, Bundle b) {}
                @Override public void onActivityDestroyed(Activity a) {
                    scheduleNotify("activity_destroyed:" + a.getClass().getSimpleName(), false);
                }
            });
        }
        mainHandler.post(() -> {
            lastUiSignature = computeUiSignature();
            mainHandler.postDelayed(pollTask, POLL_MS);
        });
    }

    private void scheduleNotify(String reason, boolean scheduleSettle) {
        pendingReason = reason;
        mainHandler.removeCallbacks(notifyTask);
        mainHandler.removeCallbacks(settleTask);
        mainHandler.postDelayed(notifyTask, DEBOUNCE_MS);
        if (scheduleSettle) {
            // Re-emit once after typical Dialog/Fragment transition animation completes
            mainHandler.postDelayed(settleTask, DEBOUNCE_MS + ANIMATION_SETTLE_MS);
        }
    }

    private static long computeUiSignature() {
        long h = 1469598103934665603L;
        List<View> roots = WindowCollector.getGlobalWindowViews();
        h = mix(h, roots.size());
        for (View root : roots) {
            if (root == null) continue;
            h = hashViewShallow(root, h, 0);
        }
        // Include active Fragments across all live Activities so Fragment swaps always trigger refresh
        Map<View, Activity> activities = WindowCollector.buildDecorToActivityMap();
        h = mix(h, activities.size());
        for (Activity act : activities.values()) {
            h = mix(h, System.identityHashCode(act));
            Object sfm = ComposeInspector.invokeZeroArg(act, "getSupportFragmentManager");
            if (sfm != null) {
                h = hashFragments(sfm, h, 0);
            }
        }
        return h;
    }

    private static long hashViewShallow(View v, long h, int depth) {
        h = mix(h, System.identityHashCode(v));
        h = mix(h, v.getVisibility());
        h = mix(h, v.getWidth());
        h = mix(h, v.getHeight());
        if (depth <= 4) {
            h = mix(h, v.getScrollX());
            h = mix(h, v.getScrollY());
        }
        if (depth < 6 && v instanceof ViewGroup) {
            ViewGroup vg = (ViewGroup) v;
            int count = vg.getChildCount();
            h = mix(h, count);
            int limit = Math.min(count, 16);
            for (int i = 0; i < limit; i++) {
                View child = vg.getChildAt(i);
                if (child != null) {
                    h = hashViewShallow(child, h, depth + 1);
                }
            }
        }
        return h;
    }

    private static long hashFragments(Object fm, long h, int depth) {
        if (fm == null || depth > 5) return h;
        Object frags = ComposeInspector.invokeZeroArg(fm, "getFragments");
        if (!(frags instanceof List)) return h;
        List<?> list = (List<?>) frags;
        h = mix(h, list.size());
        for (Object frag : list) {
            if (frag == null) continue;
            h = mix(h, System.identityHashCode(frag));
            Object hid = ComposeInspector.invokeZeroArg(frag, "isHidden");
            if (hid instanceof Boolean) h = mix(h, ((Boolean) hid) ? 4 : 0);
            Object vis = ComposeInspector.invokeZeroArg(frag, "isVisible");
            if (vis instanceof Boolean) h = mix(h, ((Boolean) vis) ? 1 : 0);
            Object res = ComposeInspector.invokeZeroArg(frag, "isResumed");
            if (res instanceof Boolean) h = mix(h, ((Boolean) res) ? 2 : 0);
            Object childFm = ComposeInspector.invokeZeroArg(frag, "getChildFragmentManager");
            if (childFm != null && childFm != fm) {
                h = hashFragments(childFm, h, depth + 1);
            }
        }
        return h;
    }

    private static long mix(long h, long v) {
        h ^= v;
        return h * 1099511628211L;
    }
}
