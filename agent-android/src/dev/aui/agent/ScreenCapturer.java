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
 * screen-aligned PNG. Prefers GPU-accurate PixelCopy (API 26+) off the main thread so hardware
 * clipping (CardView outlines, Compose shaders, Lottie) matches the physical display, falling
 * back cleanly to View.draw(Canvas) when a window surface is unavailable.
 */
public final class ScreenCapturer {
    private static final long PIXEL_COPY_TIMEOUT_MS = 600;
    private static volatile Handler pixelCopyHandler;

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

        List<WindowTarget> targets = new ArrayList<>();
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

    /** Executes PixelCopy on the caller's background thread, falling back to View.draw on main thread. */
    public static byte[] executePlanOffMainThread(CapturePlan plan) {
        Bitmap composite = Bitmap.createBitmap(plan.outW, plan.outH, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(composite);
        canvas.drawColor(Color.BLACK);
        boolean anyDrawTimedOut = false;

        for (WindowTarget target : plan.targets) {
            int dstW = Math.max(1, Math.round(target.width * plan.scale));
            int dstH = Math.max(1, Math.round(target.height * plan.scale));
            int dstLeft = Math.round(target.left * plan.scale);
            int dstTop = Math.round(target.top * plan.scale);

            Bitmap winBmp = tryPixelCopy(target, dstW, dstH);
            if (winBmp != null) {
                canvas.drawBitmap(winBmp, dstLeft, dstTop, null);
                winBmp.recycle();
            } else if (!drawRootSoftwareFallback(composite, canvas, target, plan.scale)) {
                anyDrawTimedOut = true;
                break;
            }
        }

        // Never compress or recycle composite while a timed-out main-thread draw may still touch it
        if (anyDrawTimedOut) {
            return null;
        }
        ByteArrayOutputStream baos = new ByteArrayOutputStream(64 * 1024);
        // JPEG 88 is ~5-10x faster and ~10x smaller than PNG on 1080x2400 screens across Android 8-16
        composite.compress(Bitmap.CompressFormat.JPEG, 88, baos);
        composite.recycle();
        return baos.toByteArray();
    }

    private static Bitmap tryPixelCopy(WindowTarget target, int dstW, int dstH) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) {
            return null;
        }
        if (target.window == null && (target.surface == null || !target.surface.isValid())) {
            return null;
        }
        Bitmap bmp = Bitmap.createBitmap(dstW, dstH, Bitmap.Config.ARGB_8888);
        CountDownLatch latch = new CountDownLatch(1);
        AtomicInteger copyResult = new AtomicInteger(PixelCopy.ERROR_UNKNOWN);
        boolean completed = false;
        try {
            Handler handler = getPixelCopyHandler();
            PixelCopy.OnPixelCopyFinishedListener listener = result -> {
                copyResult.set(result);
                latch.countDown();
            };
            if (target.window != null) {
                PixelCopy.request(target.window, bmp, listener, handler);
            } else {
                PixelCopy.request(target.surface, bmp, listener, handler);
            }
            completed = latch.await(PIXEL_COPY_TIMEOUT_MS, TimeUnit.MILLISECONDS);
            if (completed && copyResult.get() == PixelCopy.SUCCESS) {
                return bmp;
            }
        } catch (Throwable ignored) {
            completed = true;
        }
        // Never recycle a Bitmap while an async PixelCopy may still be writing to it after timeout
        if (completed) {
            bmp.recycle();
        }
        return null;
    }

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
