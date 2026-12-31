package dev.aui.agent;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.view.PixelCopy;
import android.view.Surface;
import android.view.View;
import android.view.Window;

import java.io.ByteArrayOutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Composites all visible in-process windows (Activity, Dialog, PopupWindow) into a single
 * screen-aligned JPEG. Uses a single-window zero-copy PixelCopy fast path and pooled reusable
 * Bitmap/buffer instances to avoid 16MB per-snapshot native allocations.
 */
public final class ScreenCapturer {
    private static final long PIXEL_COPY_TIMEOUT_MS = 600;
    private static volatile Handler pixelCopyHandler;

    private static final Object POOL_LOCK = new Object();
    private static Bitmap pooledBitmap;
    private static ByteArrayOutputStream pooledBaos;

    private ScreenCapturer() {}

    public static final class WindowTarget {
        final View root;
        final Window window;
        final Surface surface;
        final int left;
        final int top;
        final int width;
        final int height;

        WindowTarget(View root, Window window, Surface surface, int left, int top, int width, int height) {
            this.root = root;
            this.window = window;
            this.surface = surface;
            this.left = left;
            this.top = top;
            this.width = width;
            this.height = height;
        }
    }

    public static final class CapturePlan {
        final int outW;
        final int outH;
        final float scale;
        final List<WindowTarget> targets;

        CapturePlan(int outW, int outH, float scale, List<WindowTarget> targets) {
            this.outW = outW;
            this.outH = outH;
            this.scale = scale;
            this.targets = targets;
        }
    }

    public static void releasePools() {
        synchronized (POOL_LOCK) {
            if (pooledBitmap != null && !pooledBitmap.isRecycled()) {
                pooledBitmap.recycle();
            }
            pooledBitmap = null;
            pooledBaos = null;
        }
    }

    private static Bitmap acquirePooledBitmap(int w, int h) {
        synchronized (POOL_LOCK) {
            if (pooledBitmap != null
                    && !pooledBitmap.isRecycled()
                    && pooledBitmap.getWidth() == w
                    && pooledBitmap.getHeight() == h) {
                Bitmap b = pooledBitmap;
                pooledBitmap = null;
                return b;
            }
        }
        return Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
    }

    private static void returnPooledBitmap(Bitmap bmp) {
        if (bmp == null || bmp.isRecycled()) return;
        synchronized (POOL_LOCK) {
            if (pooledBitmap == null) {
                pooledBitmap = bmp;
            } else {
                bmp.recycle();
            }
        }
    }

    private static ByteArrayOutputStream acquireBaos() {
        synchronized (POOL_LOCK) {
            if (pooledBaos != null) {
                ByteArrayOutputStream b = pooledBaos;
                pooledBaos = null;
                b.reset();
                return b;
            }
        }
        return new ByteArrayOutputStream(64 * 1024);
    }

    private static void returnBaos(ByteArrayOutputStream b) {
        if (b == null) return;
        // Drop oversized buffers (>2MB) to keep steady-state memory bounded
        if (b.size() > 2 * 1024 * 1024) return;
        synchronized (POOL_LOCK) {
            if (pooledBaos == null) {
                b.reset();
                pooledBaos = b;
            }
        }
    }

    /** Must be called on the main thread using the same WindowContext as WindowCollector.collectSnapshot(). */
    public static CapturePlan preparePlanOnMainThread(WindowCollector.WindowContext ctx) {
        int screenW = ctx.realSize[0];
        int screenH = ctx.realSize[1];

        // Cap short edge at 1080px and long edge at 1920px so landscape / foldable screens stay sharp
        int shortEdge = Math.min(screenW, screenH);
        int longEdge = Math.max(screenW, screenH);
        float scale = 1f;
        if (shortEdge > 1080) {
            scale = Math.min(scale, 1080f / shortEdge);
        }
        if (longEdge > 1920) {
            scale = Math.min(scale, 1920f / longEdge);
        }
        int outW = Math.max(1, Math.round(screenW * scale));
        int outH = Math.max(1, Math.round(screenH * scale));

        List<WindowTarget> targets = new ArrayList<>(ctx.roots.size());
        int[] loc = new int[2];
        for (View root : ctx.roots) {
            if (!WindowCollector.isVisibleWindowRoot(root)) {
                continue;
            }
            root.getLocationOnScreen(loc);
            Window win = resolveWindow(root, ctx.decorToActivity, ctx.dialogDecorToWindow);
            Surface surface = (win == null) ? resolveSurface(root) : null;
            targets.add(new WindowTarget(root, win, surface, loc[0], loc[1], root.getWidth(), root.getHeight()));
        }
        return new CapturePlan(outW, outH, scale, targets);
    }

    public static final class PendingCopy {
        private static final int STATE_PENDING = 0;
        private static final int STATE_FINISHED = 1;
        private static final int STATE_TIMED_OUT = 2;

        final Bitmap bitmap;
        final CountDownLatch latch;
        final AtomicInteger result;
        final AtomicInteger state;
        final long startNanos;

        PendingCopy(Bitmap bitmap, CountDownLatch latch, AtomicInteger result, AtomicInteger state, long startNanos) {
            this.bitmap = bitmap;
            this.latch = latch;
            this.result = result;
            this.state = state;
            this.startNanos = startNanos;
        }

        int awaitStatus() {
            long elapsedMs = (System.nanoTime() - startNanos) / 1_000_000L;
            long remainingMs = Math.max(1L, PIXEL_COPY_TIMEOUT_MS - elapsedMs);
            try {
                if (latch.await(remainingMs, TimeUnit.MILLISECONDS)) {
                    return result.get();
                }
                if (state.compareAndSet(STATE_PENDING, STATE_TIMED_OUT)) {
                    return COPY_TIMED_OUT;
                }
                // Callback raced and completed right as timeout expired; caller retains ownership
                return result.get();
            } catch (Throwable ignored) {
                if (state.compareAndSet(STATE_PENDING, STATE_TIMED_OUT)) {
                    return COPY_TIMED_OUT;
                }
                return COPY_UNAVAILABLE;
            }
        }

        void abandon() {
            if (!state.compareAndSet(STATE_PENDING, STATE_TIMED_OUT)) {
                if (!bitmap.isRecycled()) {
                    bitmap.recycle();
                }
            }
        }
    }

    private static boolean isFullCanvasTarget(WindowTarget target, CapturePlan plan) {
        int dstW = Math.max(1, Math.round(target.width * plan.scale));
        int dstH = Math.max(1, Math.round(target.height * plan.scale));
        return target.left == 0 && target.top == 0 && dstW == plan.outW && dstH == plan.outH;
    }

    private static PendingCopy dispatchPixelCopy(WindowTarget target, Bitmap dstBitmap) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return null;
        }
        if (target.window == null && (target.surface == null || !target.surface.isValid())) {
            return null;
        }
        CountDownLatch latch = new CountDownLatch(1);
        AtomicInteger copyResult = new AtomicInteger(PixelCopy.ERROR_UNKNOWN);
        AtomicInteger state = new AtomicInteger(PendingCopy.STATE_PENDING);
        try {
            Handler handler = getPixelCopyHandler();
            PixelCopy.OnPixelCopyFinishedListener listener = result -> {
                copyResult.set(result);
                boolean callerStillWaiting = state.compareAndSet(
                        PendingCopy.STATE_PENDING, PendingCopy.STATE_FINISHED);
                latch.countDown();
                if (!callerStillWaiting && !dstBitmap.isRecycled()) {
                    // Caller already timed out/abandoned; recycle late Bitmap safely off-main-thread
                    dstBitmap.recycle();
                }
            };
            long startNanos = System.nanoTime();
            if (target.window != null) {
                PixelCopy.request(target.window, dstBitmap, listener, handler);
            } else {
                PixelCopy.request(target.surface, dstBitmap, listener, handler);
            }
            return new PendingCopy(dstBitmap, latch, copyResult, state, startNanos);
        } catch (Throwable ignored) {
            return null;
        }
    }

    /**
     * Kicks off non-blocking PixelCopy for a full-screen primary window on the main thread so the
     * GPU readback overlaps with {@link WindowCollector#collectSnapshotBodyToBaos}.
     */
    public static PendingCopy startPrimaryCopyOnMainThread(CapturePlan plan) {
        if (plan == null || plan.targets.isEmpty() || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return null;
        }
        WindowTarget primary = plan.targets.get(0);
        if (!isFullCanvasTarget(primary, plan)) {
            return null;
        }
        if (primary.window == null && (primary.surface == null || !primary.surface.isValid())) {
            return null;
        }
        Bitmap direct = acquirePooledBitmap(plan.outW, plan.outH);
        PendingCopy pending = dispatchPixelCopy(primary, direct);
        if (pending == null) {
            returnPooledBitmap(direct);
        }
        return pending;
    }

    /** Executes remaining PixelCopy (dispatched in parallel) & overlay compositing off the main thread. */
    public static byte[] executePlanOffMainThread(CapturePlan plan, PendingCopy pendingPrimary) {
        Bitmap composite;
        int startIndex = 0;

        if (pendingPrimary != null && !plan.targets.isEmpty()) {
            int status = pendingPrimary.awaitStatus();
            if (status == PixelCopy.SUCCESS) {
                composite = pendingPrimary.bitmap;
                startIndex = 1;
                if (plan.targets.size() == 1) {
                    return compressAndReturn(composite);
                }
            } else if (status == COPY_TIMED_OUT) {
                // Async callback will recycle pendingPrimary.bitmap once PixelCopy settles
                return null;
            } else {
                // Do not retry PixelCopy on primary after a non-timeout failure; use software draw directly
                composite = pendingPrimary.bitmap;
                composite.eraseColor(Color.BLACK);
                Canvas primaryCanvas = new Canvas(composite);
                if (!drawRootSoftwareFallback(composite, primaryCanvas, plan.targets.get(0), plan.scale)) {
                    return null;
                }
                startIndex = 1;
                if (plan.targets.size() == 1) {
                    return compressAndReturn(composite);
                }
            }
        } else if (plan.targets.size() == 1 && isFullCanvasTarget(plan.targets.get(0), plan)) {
            WindowTarget target = plan.targets.get(0);
            Bitmap direct = acquirePooledBitmap(plan.outW, plan.outH);
            PendingCopy pending = dispatchPixelCopy(target, direct);
            if (pending != null) {
                int status = pending.awaitStatus();
                if (status == PixelCopy.SUCCESS) {
                    return compressAndReturn(direct);
                }
                if (status == COPY_TIMED_OUT) {
                    return null;
                }
            }
            direct.eraseColor(Color.BLACK);
            Canvas canvas = new Canvas(direct);
            if (drawRootSoftwareFallback(direct, canvas, target, plan.scale)) {
                return compressAndReturn(direct);
            }
            return null;
        } else {
            composite = acquirePooledBitmap(plan.outW, plan.outH);
            composite.eraseColor(Color.BLACK);
        }

        int remaining = plan.targets.size() - startIndex;
        PendingCopy[] overlayCopies = new PendingCopy[Math.max(0, remaining)];
        int[] overlayLefts = new int[Math.max(0, remaining)];
        int[] overlayTops = new int[Math.max(0, remaining)];

        // Dispatch all remaining window PixelCopy calls concurrently before awaiting any latch
        for (int idx = 0; idx < remaining; idx++) {
            WindowTarget target = plan.targets.get(startIndex + idx);
            int dstW = Math.max(1, Math.round(target.width * plan.scale));
            int dstH = Math.max(1, Math.round(target.height * plan.scale));
            overlayLefts[idx] = Math.round(target.left * plan.scale);
            overlayTops[idx] = Math.round(target.top * plan.scale);

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                    && (target.window != null || (target.surface != null && target.surface.isValid()))) {
                Bitmap winBmp = Bitmap.createBitmap(dstW, dstH, Bitmap.Config.ARGB_8888);
                PendingCopy pending = dispatchPixelCopy(target, winBmp);
                if (pending != null) {
                    overlayCopies[idx] = pending;
                } else {
                    winBmp.recycle();
                }
            }
        }

        Canvas canvas = new Canvas(composite);
        boolean anyDrawTimedOut = false;

        for (int idx = 0; idx < remaining; idx++) {
            WindowTarget target = plan.targets.get(startIndex + idx);
            PendingCopy pending = overlayCopies[idx];
            overlayCopies[idx] = null;
            if (pending != null) {
                int status = pending.awaitStatus();
                if (status == PixelCopy.SUCCESS) {
                    canvas.drawBitmap(pending.bitmap, overlayLefts[idx], overlayTops[idx], null);
                    pending.bitmap.recycle();
                    continue;
                }
                if (status != COPY_TIMED_OUT) {
                    pending.bitmap.recycle();
                }
            }
            if (!drawRootSoftwareFallback(composite, canvas, target, plan.scale)) {
                anyDrawTimedOut = true;
                for (int j = idx + 1; j < remaining; j++) {
                    if (overlayCopies[j] != null) {
                        overlayCopies[j].abandon();
                        overlayCopies[j] = null;
                    }
                }
                break;
            }
        }

        if (anyDrawTimedOut) {
            return null;
        }
        return compressAndReturn(composite);
    }

    private static byte[] compressAndReturn(Bitmap bmp) {
        ByteArrayOutputStream baos = acquireBaos();
        try {
            // JPEG 88 is ~5-10x faster and ~10x smaller than PNG on 1080x2400 screens across Android 8-16
            bmp.compress(Bitmap.CompressFormat.JPEG, 88, baos);
            return baos.toByteArray();
        } finally {
            returnBaos(baos);
            returnPooledBitmap(bmp);
        }
    }

    private static final int COPY_TIMED_OUT = -1001;
    private static final int COPY_UNAVAILABLE = -1002;

    /** Returns false if the main-thread draw timed out and the caller must abandon `composite`. */
    private static boolean drawRootSoftwareFallback(
            Bitmap composite,
            Canvas canvas,
            WindowTarget target,
            float scale
    ) {
        AtomicBoolean timedOut = new AtomicBoolean(false);
        try {
            NodeRegistry.runOnMainThread(() -> {
                if (timedOut.get()) return null;
                synchronized (composite) {
                    if (timedOut.get()) return null;
                    int save = canvas.save();
                    if (scale != 1f) {
                        canvas.scale(scale, scale);
                    }
                    canvas.translate(target.left, target.top);
                    try {
                        target.root.draw(canvas);
                    } catch (Throwable ignored) {}
                    canvas.restoreToCount(save);
                }
                return null;
            }, 1500);
            return true;
        } catch (Throwable ignored) {
            timedOut.set(true);
            return false;
        }
    }

    private static Window resolveWindow(
            View root,
            Map<View, Activity> decorToActivity,
            Map<View, Window> dialogDecorToWindow
    ) {
        Activity act = decorToActivity.get(root);
        if (act != null && act.getWindow() != null) {
            return act.getWindow();
        }
        Window dialogWin = dialogDecorToWindow.get(root);
        if (dialogWin != null) {
            return dialogWin;
        }
        Object win = ComposeInspector.readField(root, "mWindow");
        if (win instanceof Window) {
            return (Window) win;
        }
        return null;
    }

    private static Surface resolveSurface(View root) {
        try {
            Object vri = ComposeInspector.invokeZeroArg(root, "getViewRootImpl");
            if (vri == null) return null;
            Object surf = ComposeInspector.readField(vri, "mSurface");
            if (surf instanceof Surface && ((Surface) surf).isValid()) {
                return (Surface) surf;
            }
        } catch (Throwable ignored) {}
        return null;
    }

    private static Handler getPixelCopyHandler() {
        Handler h = pixelCopyHandler;
        if (h == null) {
            synchronized (ScreenCapturer.class) {
                h = pixelCopyHandler;
                if (h == null) {
                    HandlerThread thread = new HandlerThread("AuiPixelCopy");
                    thread.setDaemon(true);
                    thread.start();
                    h = new Handler(thread.getLooper());
                    pixelCopyHandler = h;
                }
            }
        }
        return h;
    }
}
