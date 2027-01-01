package dev.aui.agent;

import android.app.Activity;
import android.app.Application;
import android.graphics.drawable.Drawable;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.View;
import android.view.ViewGroup;
import android.view.ViewTreeObserver;
import android.widget.CompoundButton;
import android.widget.ImageView;
import android.widget.TextView;

import java.lang.ref.WeakReference;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.WeakHashMap;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Event-driven page/UI change observer using ActivityLifecycleCallbacks + ViewTreeObserver
 * (OnGlobalLayout) + OnAttachStateChangeListener hooks without per-frame OnDraw storms.
 * Idle apps incur zero tree walks.
 */
public final class PageChangeObserver {
    public interface Listener {
        void onPageChanged(String reason);
    }

    private static final long DEBOUNCE_MS = 180;
    private static final long ANIMATION_SETTLE_MS = 420;
    private static final long MIN_PUSH_INTERVAL_MS = 850;
    private static final long WINDOW_WATCH_MS = 2000;
    private static final int MAX_VIEW_DEPTH = 32;
    private static final int MAX_VISIBLE_NODES = 600;
    private static final int MAX_TEXT_SAMPLE_LEN = 128;

    private static final class RootHook {
        final WeakReference<View> viewRef;
        final ViewTreeObserver.OnGlobalLayoutListener layoutListener;
        final View.OnAttachStateChangeListener attachListener;

        RootHook(
                View view,
                ViewTreeObserver.OnGlobalLayoutListener layoutListener,
                View.OnAttachStateChangeListener attachListener
        ) {
            this.viewRef = new WeakReference<>(view);
            this.layoutListener = layoutListener;
            this.attachListener = attachListener;
        }

        void detach() {
            View v = viewRef.get();
            if (v == null) return;
            try {
                v.removeOnAttachStateChangeListener(attachListener);
            } catch (Throwable ignored) {}
            try {
                ViewTreeObserver vto = v.getViewTreeObserver();
                if (vto != null && vto.isAlive()) {
                    vto.removeOnGlobalLayoutListener(layoutListener);
                }
            } catch (Throwable ignored) {}
        }
    }

    private volatile Handler mainHandler;
    private final AtomicBoolean installed = new AtomicBoolean(false);
    private final AtomicBoolean watching = new AtomicBoolean(false);
    private final AtomicBoolean autoSyncEnabled = new AtomicBoolean(true);
    private final AtomicBoolean dirtyFlag = new AtomicBoolean(false);
    private final AtomicBoolean checkScheduled = new AtomicBoolean(false);
    private final AtomicReference<Listener> activeListener = new AtomicReference<>(null);
    private final WeakHashMap<View, RootHook> hookedRoots = new WeakHashMap<>();
    private volatile long lastPushUptimeMs = 0L;
    private long lastUiSignature = 0L;
    private String pendingReason = "ui_updated";

    private Handler getMainHandler() {
        Handler h = mainHandler;
        if (h == null) {
            h = new Handler(Looper.getMainLooper());
            mainHandler = h;
        }
        return h;
    }

    private final Runnable checkDirtyTask = () -> {
        checkScheduled.set(false);
        if (!dirtyFlag.getAndSet(false)) return;
        if (activeListener.get() == null || !autoSyncEnabled.get()) return;
        try {
            long sig = computeUiSignature();
            if (sig != lastUiSignature) {
                lastUiSignature = sig;
                scheduleNotify("ui_hierarchy_changed", true);
            }
        } catch (Throwable ignored) {}
    };

    private final Runnable notifyTask = () -> {
        Listener l = activeListener.get();
        if (l != null && autoSyncEnabled.get()) {
            try {
                lastUiSignature = computeUiSignature();
            } catch (Throwable ignored) {}
            lastPushUptimeMs = android.os.SystemClock.uptimeMillis();
            l.onPageChanged(pendingReason);
        }
    };

    private final Runnable settleTask = () -> {
        Listener l = activeListener.get();
        if (l != null && autoSyncEnabled.get()) {
            try {
                lastUiSignature = computeUiSignature();
            } catch (Throwable ignored) {}
            lastPushUptimeMs = android.os.SystemClock.uptimeMillis();
            l.onPageChanged(pendingReason + ":settled");
        }
    };

    /** Lightweight O(windows) watcher that only attaches/detaches ViewTreeObserver hooks on new Dialogs/Popups. */
    private final Runnable windowWatchTask = new Runnable() {
        @Override
        public void run() {
            if (activeListener.get() == null || !autoSyncEnabled.get()) {
                watching.set(false);
                detachAllHooks();
                return;
            }
            boolean rosterChanged = syncWindowHooks();
            if (rosterChanged) {
                markDirty();
            }
            if (activeListener.get() != null && autoSyncEnabled.get()) {
                getMainHandler().postDelayed(this, WINDOW_WATCH_MS);
            } else {
                watching.set(false);
            }
        }
    };

    private void markDirty() {
        if (activeListener.get() == null || !autoSyncEnabled.get()) return;
        dirtyFlag.set(true);
        if (checkScheduled.compareAndSet(false, true)) {
            getMainHandler().postDelayed(checkDirtyTask, DEBOUNCE_MS);
        }
    }

    private boolean syncWindowHooks() {
        boolean changed = false;
        List<View> visible = WindowCollector.getVisibleWindowViews();
        // Detach stale or disappeared window roots
        Iterator<Map.Entry<View, RootHook>> it = hookedRoots.entrySet().iterator();
        while (it.hasNext()) {
            Map.Entry<View, RootHook> entry = it.next();
            View v = entry.getKey();
            if (v == null || !visible.contains(v) || !v.isAttachedToWindow()) {
                entry.getValue().detach();
                it.remove();
                changed = true;
            }
        }
        // Attach layout + detach listeners to newly appeared window roots (no per-frame OnDraw storm)
        for (View root : visible) {
            if (root == null || hookedRoots.containsKey(root)) continue;
            try {
                ViewTreeObserver vto = root.getViewTreeObserver();
                if (vto != null && vto.isAlive()) {
                    ViewTreeObserver.OnGlobalLayoutListener layoutL = this::markDirty;
                    View.OnAttachStateChangeListener attachL = new View.OnAttachStateChangeListener() {
                        @Override
                        public void onViewAttachedToWindow(View v) {}

                        @Override
                        public void onViewDetachedFromWindow(View v) {
                            RootHook removed = hookedRoots.remove(v);
                            if (removed != null) {
                                removed.detach();
                            } else {
                                try {
                                    v.removeOnAttachStateChangeListener(this);
                                } catch (Throwable ignored) {}
                            }
                        }
                    };
                    vto.addOnGlobalLayoutListener(layoutL);
                    root.addOnAttachStateChangeListener(attachL);
                    hookedRoots.put(root, new RootHook(root, layoutL, attachL));
                    changed = true;
                }
            } catch (Throwable ignored) {}
        }
        return changed;
    }

    private void detachAllHooks() {
        List<RootHook> hooks = new ArrayList<>(hookedRoots.values());
        hookedRoots.clear();
        for (RootHook hook : hooks) {
            hook.detach();
        }
    }

    public void setListener(Listener listener) {
        activeListener.set(listener);
        if (listener != null) {
            if (!installed.get()) {
                installCallbacks();
            }
            if (autoSyncEnabled.get()) {
                startWatching();
            }
        }
    }

    public void setAutoSyncEnabled(boolean enabled) {
        autoSyncEnabled.set(enabled);
        if (!enabled) {
            stopWatching();
        } else if (activeListener.get() != null) {
            startWatching();
        }
    }

    /** Clears listener only if it still matches `expected`, detaching all ViewTreeObserver hooks cleanly. */
    public void clearListener(Listener expected) {
        if (activeListener.compareAndSet(expected, null)) {
            stopWatching();
        }
    }

    private void stopWatching() {
        watching.set(false);
        dirtyFlag.set(false);
        checkScheduled.set(false);
        Handler h = getMainHandler();
        h.removeCallbacks(windowWatchTask);
        h.removeCallbacks(checkDirtyTask);
        h.removeCallbacks(notifyTask);
        h.removeCallbacks(settleTask);
        h.post(this::detachAllHooks);
    }

    /** Resyncs baseline signature after a desktop-initiated property edit/reset to avoid self-echo refresh. */
    public void syncSignatureNow() {
        try {
            lastUiSignature = computeUiSignature();
            dirtyFlag.set(false);
        } catch (Throwable ignored) {}
    }

    private void startWatching() {
        Handler h = getMainHandler();
        h.post(() -> {
            if (activeListener.get() == null || !autoSyncEnabled.get()) return;
            syncWindowHooks();
            try {
                lastUiSignature = computeUiSignature();
            } catch (Throwable ignored) {}
            if (watching.compareAndSet(false, true)) {
                h.removeCallbacks(windowWatchTask);
                h.postDelayed(windowWatchTask, WINDOW_WATCH_MS);
            }
        });
    }

    private void installCallbacks() {
        Application app = NodeRegistry.currentApplication();
        if (app != null && installed.compareAndSet(false, true)) {
            app.registerActivityLifecycleCallbacks(new Application.ActivityLifecycleCallbacks() {
                @Override public void onActivityCreated(Activity a, Bundle b) {}
                @Override public void onActivityStarted(Activity a) {}
                @Override public void onActivityResumed(Activity a) {
                    if (activeListener.get() != null && autoSyncEnabled.get()) {
                        getMainHandler().post(PageChangeObserver.this::syncWindowHooks);
                        scheduleNotify("activity_resumed:" + a.getClass().getSimpleName(), true);
                    }
                }
                @Override public void onActivityPaused(Activity a) {}
                @Override public void onActivityStopped(Activity a) {
                    if (activeListener.get() != null && autoSyncEnabled.get()) {
                        getMainHandler().post(PageChangeObserver.this::syncWindowHooks);
                        scheduleNotify("activity_stopped:" + a.getClass().getSimpleName(), false);
                    }
                }
                @Override public void onActivitySaveInstanceState(Activity a, Bundle b) {}
                @Override public void onActivityDestroyed(Activity a) {
                    if (activeListener.get() != null && autoSyncEnabled.get()) {
                        getMainHandler().post(PageChangeObserver.this::syncWindowHooks);
                        scheduleNotify("activity_destroyed:" + a.getClass().getSimpleName(), false);
                    }
                }
            });
        }
    }

    private void scheduleNotify(String reason, boolean scheduleSettle) {
        if (!autoSyncEnabled.get()) return;
        pendingReason = reason;
        long now = android.os.SystemClock.uptimeMillis();
        long elapsed = now - lastPushUptimeMs;
        long delay = elapsed < MIN_PUSH_INTERVAL_MS
                ? Math.max(DEBOUNCE_MS, MIN_PUSH_INTERVAL_MS - elapsed)
                : DEBOUNCE_MS;
        Handler h = getMainHandler();
        h.removeCallbacks(notifyTask);
        h.removeCallbacks(settleTask);
        h.postDelayed(notifyTask, delay);
        if (scheduleSettle) {
            h.postDelayed(settleTask, delay + ANIMATION_SETTLE_MS);
        }
    }

    private static long computeUiSignature() {
        long h = 1469598103934665603L;
        int[] budget = new int[]{MAX_VISIBLE_NODES};
        long deadlineNanos = System.nanoTime() + 400_000L; // 0.4ms wall-clock budget for 120Hz zero-jank
        List<View> roots = WindowCollector.getVisibleWindowViews();
        h = ViewInspector.mix(h, roots.size());
        for (View root : roots) {
            if (System.nanoTime() >= deadlineNanos) break;
            h = hashVisibleViewTree(root, h, 0, budget, deadlineNanos);
        }
        if (System.nanoTime() < deadlineNanos) {
            Map<View, Activity> activities = WindowCollector.buildDecorToActivityMap();
            IdentityHashMap<Activity, Boolean> seen = new IdentityHashMap<>();
            for (View root : roots) {
                if (System.nanoTime() >= deadlineNanos) break;
                Activity act = activities.get(root);
                if (act == null || seen.put(act, Boolean.TRUE) != null) continue;
                h = ViewInspector.mix(h, System.identityHashCode(act));
                Object sfm = ComposeInspector.invokeZeroArg(act, "getSupportFragmentManager");
                if (sfm != null) {
                    h = hashFragments(sfm, h, 0);
                }
            }
        }
        return h;
    }

    private static long hashVisibleViewTree(View v, long h, int depth, int[] budget, long deadlineNanos) {
        if (budget[0] <= 0 || System.nanoTime() >= deadlineNanos) return h;
        budget[0]--;

        int vis = v.getVisibility();
        h = ViewInspector.mix(h, System.identityHashCode(v));
        h = ViewInspector.mix(h, vis);
        if (vis != View.VISIBLE) {
            return h;
        }

        h = ViewInspector.mix(h, v.getLeft());
        h = ViewInspector.mix(h, v.getTop());
        h = ViewInspector.mix(h, v.getWidth());
        h = ViewInspector.mix(h, v.getHeight());
        h = ViewInspector.mix(h, v.getScrollX());
        h = ViewInspector.mix(h, v.getScrollY());
        h = ViewInspector.mix(h, Math.round(v.getTranslationX()));
        h = ViewInspector.mix(h, Math.round(v.getTranslationY()));
        h = ViewInspector.mix(h, Math.round(v.getAlpha() * 100f));

        int flags = (v.isSelected() ? 1 : 0)
                | (v.isEnabled() ? 2 : 0)
                | (v.isActivated() ? 4 : 0)
                | (v.isFocused() ? 8 : 0);
        if (v instanceof CompoundButton && ((CompoundButton) v).isChecked()) {
            flags |= 16;
        }
        h = ViewInspector.mix(h, flags);

        Drawable bg = v.getBackground();
        if (bg != null) {
            h = ViewInspector.mix(h, System.identityHashCode(bg.getCurrent()));
        }
        if (v instanceof ImageView) {
            Drawable d = ((ImageView) v).getDrawable();
            if (d != null) {
                h = ViewInspector.mix(h, System.identityHashCode(d.getCurrent()));
            }
        }
        if (v instanceof TextView) {
            CharSequence text = ((TextView) v).getText();
            if (text != null) {
                int len = text.length();
                h = ViewInspector.mix(h, len);
                int sample = Math.min(len, MAX_TEXT_SAMPLE_LEN);
                for (int i = 0; i < sample; i++) {
                    h = ViewInspector.mix(h, text.charAt(i));
                }
            }
        }

        if (ComposeInspector.isComposeHostView(v) && ProbeCircuitBreaker.isComposeReflectionAllowed()) {
            h = ComposeInspector.hashComposeTree(v, h, budget);
        }

        if (depth < MAX_VIEW_DEPTH && v instanceof ViewGroup) {
            ViewGroup vg = (ViewGroup) v;
            int count = vg.getChildCount();
            h = ViewInspector.mix(h, count);
            for (int i = 0; i < count; i++) {
                if (budget[0] <= 0 || System.nanoTime() >= deadlineNanos) break;
                View child = vg.getChildAt(i);
                if (child != null) {
                    h = hashVisibleViewTree(child, h, depth + 1, budget, deadlineNanos);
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
        h = ViewInspector.mix(h, list.size());
        for (Object frag : list) {
            if (frag == null) continue;
            h = ViewInspector.mix(h, System.identityHashCode(frag));
            Object hid = ComposeInspector.invokeZeroArg(frag, "isHidden");
            if (hid instanceof Boolean) h = ViewInspector.mix(h, ((Boolean) hid) ? 4 : 0);
            Object vis = ComposeInspector.invokeZeroArg(frag, "isVisible");
            if (vis instanceof Boolean) h = ViewInspector.mix(h, ((Boolean) vis) ? 1 : 0);
            Object res = ComposeInspector.invokeZeroArg(frag, "isResumed");
            if (res instanceof Boolean) h = ViewInspector.mix(h, ((Boolean) res) ? 2 : 0);
            Object childFm = ComposeInspector.invokeZeroArg(frag, "getChildFragmentManager");
            if (childFm != null && childFm != fm) {
                h = hashFragments(childFm, h, depth + 1);
            }
        }
        return h;
    }
}
