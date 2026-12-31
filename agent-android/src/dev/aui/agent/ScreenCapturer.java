package dev.aui.agent;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Rect;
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
 * screen-aligned JPEG, with:
 * - 64-bit content hash skip (0B FrameUnchanged when static)
 * - API 26 public {@code PixelCopy(srcRect)} lossless PNG dirty-rect patches (ΔRGB = 0)
 * - Pooled reusable Bitmap, hash strip, and output buffers
 */
public final class ScreenCapturer {
    private static final long PIXEL_COPY_TIMEOUT_MS = 600;
    public static final int DIRTY_RECT_VERSION = 1;
    public static final int DIRTY_FORMAT_PNG = 1;
    private static final int DIRTY_MARGIN_PX = 8;
    private static volatile Handler pixelCopyHandler;

    private static final Object POOL_LOCK = new Object();
    private static Bitmap pooledBitmap;
    private static ByteArrayOutputStream pooledBaos;
    private static int[] pooledHashStrip;

    /** Per-session frame hash state (reset on every new desktop connection). */
    public static final class SessionFrameState {
        volatile boolean hasLastFrame = false;
        volatile long lastFrameHash = 0L;
        volatile int lastFullW = 0;
        volatile int lastFullH = 0;

        public void reset() {
            hasLastFrame = false;
            lastFrameHash = 0L;
            lastFullW = 0;
            lastFullH = 0;
        }

        public void invalidateHash() {
            hasLastFrame = false;
        }
    }

    /** Result of a Wire v2 screenshot capture: full JPEG, unchanged (0B), or lossless dirty rect. */
    public static final class CaptureResult {
        public final byte[] payload;
        public final boolean unchanged;
        public final boolean isDirtyRect;

        CaptureResult(byte[] payload, boolean unchanged, boolean isDirtyRect) {
            this.payload = payload;
            this.unchanged = unchanged;
            this.isDirtyRect = isDirtyRect;
        }

        static CaptureResult unchanged() {
            return new CaptureResult(new byte[0], true, false);
        }

        static CaptureResult full(byte[] jpeg) {
            return new CaptureResult(jpeg, false, false);
        }

        static CaptureResult dirty(byte[] dirtyWirePayload) {
            return new CaptureResult(dirtyWirePayload, false, true);
        }
    }

    /** Main-thread prepared API 26 public PixelCopy(srcRect) plan for a single mutated node region. */
    public static final class DirtyRectPlan {
        final WindowTarget target;
        final Rect srcRect;
        final int fullW;
        final int fullH;
        final int dstX;
        final int dstY;
        final int dstW;
        final int dstH;

        DirtyRectPlan(WindowTarget target, Rect srcRect, int fullW, int fullH, int dstX, int dstY, int dstW, int dstH) {
            this.target = target;
            this.srcRect = srcRect;
            this.fullW = fullW;
            this.fullH = fullH;
            this.dstX = dstX;
            this.dstY = dstY;
            this.dstW = dstW;
            this.dstH = dstH;
        }
    }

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
            pooledHashStrip = null;
        }
    }

    /** Computes an exact 64-bit FNV-1a pixel hash over ARGB pixel rows (static-frame skip). */
    public static long computePixelsHash64(int[] pixels, int count, int width, int height) {
        long h = 0xcbf29ce484222325L;
        h = (h ^ width) * 0x100000001b3L;
        h = (h ^ height) * 0x100000001b3L;
        for (int i = 0; i < count; i++) {
            h = (h ^ (pixels[i] & 0xFFFFFFFFL)) * 0x100000001b3L;
        }
        return h;
    }

    private static long computeBitmapHash64(Bitmap bmp) {
        int w = bmp.getWidth();
        int h = bmp.getHeight();
        int stripRows = Math.min(32, Math.max(1, h));
        int needed = w * stripRows;
        int[] strip;
        synchronized (POOL_LOCK) {
            strip = (pooledHashStrip != null && pooledHashStrip.length >= needed)
                    ? pooledHashStrip
                    : null;
            if (strip != null) pooledHashStrip = null;
        }
        if (strip == null) {
            strip = new int[needed];
        }
        long hash = 0xcbf29ce484222325L;
        hash = (hash ^ w) * 0x100000001b3L;
        hash = (hash ^ h) * 0x100000001b3L;
        try {
            for (int y = 0; y < h; y += stripRows) {
                int rows = Math.min(stripRows, h - y);
                bmp.getPixels(strip, 0, w, 0, y, w, rows);
                int count = w * rows;
                int i = 0;
                int limit = count - 3;
                while (i < limit) {
                    hash = (hash ^ (strip[i] & 0xFFFFFFFFL)) * 0x100000001b3L;
                    hash = (hash ^ (strip[i + 1] & 0xFFFFFFFFL)) * 0x100000001b3L;
                    hash = (hash ^ (strip[i + 2] & 0xFFFFFFFFL)) * 0x100000001b3L;
                    hash = (hash ^ (strip[i + 3] & 0xFFFFFFFFL)) * 0x100000001b3L;
                    i += 4;
                }
                while (i < count) {
                    hash = (hash ^ (strip[i++] & 0xFFFFFFFFL)) * 0x100000001b3L;
                }
            }
            return hash;
        } finally {
            synchronized (POOL_LOCK) {
                if (pooledHashStrip == null && strip.length <= 128 * 1024) {
                    pooledHashStrip = strip;
                }
            }
        }
    }

    /** Encodes a lossless dirty-rect wire payload matching Rust `wire_v2_net.rs::DirtyRectPatch`. */
    public static byte[] encodeDirtyRectPayload(
            int fullW,
            int fullH,
            int x,
            int y,
            int w,
            int h,
            byte[] pngBytes
    ) {
        int len = pngBytes != null ? pngBytes.length : 0;
        byte[] out = new byte[18 + len];
        out[0] = (byte) DIRTY_RECT_VERSION;
        out[1] = (byte) DIRTY_FORMAT_PNG;
        putU16BE(out, 2, fullW);
        putU16BE(out, 4, fullH);
        putU16BE(out, 6, x);
        putU16BE(out, 8, y);
        putU16BE(out, 10, w);
        putU16BE(out, 12, h);
        out[14] = (byte) ((len >>> 24) & 0xFF);
        out[15] = (byte) ((len >>> 16) & 0xFF);
        out[16] = (byte) ((len >>> 8) & 0xFF);
        out[17] = (byte) (len & 0xFF);
        if (len > 0) {
            System.arraycopy(pngBytes, 0, out, 18, len);
        }
        return out;
    }

    private static void putU16BE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 8) & 0xFF);
        b[off + 1] = (byte) (v & 0xFF);
    }

    /** Prepares an API 26 public PixelCopy(srcRect) dirty-rect plan for {@code screenRect}. */
    public static DirtyRectPlan prepareDirtyRectPlanOnMainThread(
            CapturePlan plan,
            int screenLeft,
            int screenTop,
            int screenRight,
            int screenBottom
    ) {
        if (plan == null || plan.targets.isEmpty() || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return null;
        }
        // Only use single-window dirty rect on the topmost visible window so overlays are never missed
        WindowTarget top = plan.targets.get(plan.targets.size() - 1);
        if (top.window == null && (top.surface == null || !top.surface.isValid())) {
            return null;
        }
        int winR = top.left + top.width;
        int winB = top.top + top.height;
        int expL = Math.max(top.left, screenLeft - DIRTY_MARGIN_PX);
        int expT = Math.max(top.top, screenTop - DIRTY_MARGIN_PX);
        int expR = Math.min(winR, screenRight + DIRTY_MARGIN_PX);
        int expB = Math.min(winB, screenBottom + DIRTY_MARGIN_PX);
        if (expR <= expL || expB <= expT) {
            return null;
        }

        int dstX = Math.max(0, (int) Math.floor(expL * plan.scale));
        int dstY = Math.max(0, (int) Math.floor(expT * plan.scale));
        int dstR = Math.min(plan.outW, (int) Math.ceil(expR * plan.scale));
        int dstB = Math.min(plan.outH, (int) Math.ceil(expB * plan.scale));
        int dstW = dstR - dstX;
        int dstH = dstB - dstY;
        if (dstW <= 0 || dstH <= 0) {
            return null;
        }

        // Back-project destination pixel rectangle cleanly to window-local srcRect for exact alignment
        int srcL = Math.max(0, Math.min(top.width - 1, Math.round(dstX / plan.scale) - top.left));
        int srcT = Math.max(0, Math.min(top.height - 1, Math.round(dstY / plan.scale) - top.top));
        int srcR = Math.max(srcL + 1, Math.min(top.width, Math.round(dstR / plan.scale) - top.left));
        int srcB = Math.max(srcT + 1, Math.min(top.height, Math.round(dstB / plan.scale) - top.top));
        if (srcR <= srcL || srcB <= srcT) {
            return null;
        }
        return new DirtyRectPlan(top, new Rect(srcL, srcT, srcR, srcB), plan.outW, plan.outH, dstX, dstY, dstW, dstH);
    }

    /** Executes API 26 public PixelCopy(srcRect) and encodes a lossless PNG dirty-rect patch. */
    public static CaptureResult captureDirtyRectOffMainThread(
            DirtyRectPlan dirtyPlan,
            SessionFrameState frameState
    ) {
        if (dirtyPlan == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return null;
        }
        Bitmap patchBmp = Bitmap.createBitmap(dirtyPlan.dstW, dirtyPlan.dstH, Bitmap.Config.ARGB_8888);
        CountDownLatch latch = new CountDownLatch(1);
        AtomicInteger copyResult = new AtomicInteger(PixelCopy.ERROR_UNKNOWN);
        AtomicInteger state = new AtomicInteger(PendingCopy.STATE_PENDING);
        try {
            Handler handler = getPixelCopyHandler();
            PixelCopy.OnPixelCopyFinishedListener listener = result -> {
                copyResult.set(result);
                boolean callerWaiting = state.compareAndSet(PendingCopy.STATE_PENDING, PendingCopy.STATE_FINISHED);
                latch.countDown();
                if (!callerWaiting && !patchBmp.isRecycled()) {
                    patchBmp.recycle();
                }
            };
            if (dirtyPlan.target.window != null) {
                PixelCopy.request(dirtyPlan.target.window, dirtyPlan.srcRect, patchBmp, listener, handler);
            } else {
                PixelCopy.request(dirtyPlan.target.surface, dirtyPlan.srcRect, patchBmp, listener, handler);
            }
        } catch (Throwable ignored) {
            patchBmp.recycle();
            return null;
        }

        PendingCopy pending = new PendingCopy(patchBmp, latch, copyResult, state, System.nanoTime());
        int status = pending.awaitStatus();
        if (status != PixelCopy.SUCCESS) {
            if (status != COPY_TIMED_OUT && !patchBmp.isRecycled()) {
                patchBmp.recycle();
            }
            return null;
        }

        ByteArrayOutputStream baos = acquireBaos();
        try {
            // Lossless PNG preserves exact pixel RGB values (ΔRGB = 0 for color picker & bg_color tests)
            patchBmp.compress(Bitmap.CompressFormat.PNG, 100, baos);
            if (frameState != null) {
                frameState.invalidateHash();
            }
            byte[] wirePayload = encodeDirtyRectPayload(
                    dirtyPlan.fullW,
                    dirtyPlan.fullH,
                    dirtyPlan.dstX,
                    dirtyPlan.dstY,
                    dirtyPlan.dstW,
                    dirtyPlan.dstH,
                    baos.toByteArray());
            return CaptureResult.dirty(wirePayload);
        } finally {
            returnBaos(baos);
            if (!patchBmp.isRecycled()) {
                patchBmp.recycle();
            }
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

    /** Executes remaining PixelCopy & compositing off main thread (legacy byte[] signature). */
    public static byte[] executePlanOffMainThread(CapturePlan plan, PendingCopy pendingPrimary) {
        CaptureResult res = executePlanOffMainThreadWithHash(plan, pendingPrimary, null);
        return res != null ? res.payload : null;
    }

    /** Executes PixelCopy & compositing with 64-bit content-hash skip for Wire v2 static frames. */
    public static CaptureResult executePlanOffMainThreadWithHash(
            CapturePlan plan,
            PendingCopy pendingPrimary,
            SessionFrameState frameState
    ) {
        Bitmap composite;
        int startIndex = 0;

        if (pendingPrimary != null && !plan.targets.isEmpty()) {
            int status = pendingPrimary.awaitStatus();
            if (status == PixelCopy.SUCCESS) {
                composite = pendingPrimary.bitmap;
                startIndex = 1;
                if (plan.targets.size() == 1) {
                    return compressOrSkipAndReturn(composite, frameState);
                }
            } else if (status == COPY_TIMED_OUT) {
                return null;
            } else {
                composite = pendingPrimary.bitmap;
                composite.eraseColor(Color.BLACK);
                Canvas primaryCanvas = new Canvas(composite);
                if (!drawRootSoftwareFallback(composite, primaryCanvas, plan.targets.get(0), plan.scale)) {
                    return null;
                }
                startIndex = 1;
                if (plan.targets.size() == 1) {
                    return compressOrSkipAndReturn(composite, frameState);
                }
            }
        } else if (plan.targets.size() == 1 && isFullCanvasTarget(plan.targets.get(0), plan)) {
            WindowTarget target = plan.targets.get(0);
            Bitmap direct = acquirePooledBitmap(plan.outW, plan.outH);
            PendingCopy pending = dispatchPixelCopy(target, direct);
            if (pending != null) {
                int status = pending.awaitStatus();
                if (status == PixelCopy.SUCCESS) {
                    return compressOrSkipAndReturn(direct, frameState);
                }
                if (status == COPY_TIMED_OUT) {
                    return null;
                }
            }
            direct.eraseColor(Color.BLACK);
            Canvas canvas = new Canvas(direct);
            if (drawRootSoftwareFallback(direct, canvas, target, plan.scale)) {
                return compressOrSkipAndReturn(direct, frameState);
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
        return compressOrSkipAndReturn(composite, frameState);
    }

    private static CaptureResult compressOrSkipAndReturn(Bitmap bmp, SessionFrameState frameState) {
        if (frameState != null) {
            long hash = computeBitmapHash64(bmp);
            int w = bmp.getWidth();
            int h = bmp.getHeight();
            if (frameState.hasLastFrame
                    && frameState.lastFrameHash == hash
                    && frameState.lastFullW == w
                    && frameState.lastFullH == h) {
                returnPooledBitmap(bmp);
                return CaptureResult.unchanged();
            }
            frameState.lastFrameHash = hash;
            frameState.lastFullW = w;
            frameState.lastFullH = h;
            frameState.hasLastFrame = true;
        }
        ByteArrayOutputStream baos = acquireBaos();
        try {
            // JPEG 88 is ~5-10x faster and ~10x smaller than PNG on 1080x2400 screens across Android 8-16
            bmp.compress(Bitmap.CompressFormat.JPEG, 88, baos);
            return CaptureResult.full(baos.toByteArray());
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
