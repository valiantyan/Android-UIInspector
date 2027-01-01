package dev.aui.shell;

import android.graphics.Bitmap;
import android.graphics.PixelFormat;
import android.graphics.Rect;
import android.hardware.display.DisplayManager;
import android.hardware.display.VirtualDisplay;
import android.media.Image;
import android.media.ImageReader;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.IBinder;
import android.util.Log;
import android.view.Surface;

import java.io.ByteArrayOutputStream;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * High-speed `uid=2000 (shell)` screenshot capturer prioritizing persistent `VirtualDisplay` /
 * `SurfaceControl` mirror + `ImageReader` JPEG 85, with strict all-black frame detection and
 * deterministic OEM `SecurityException` / `forceDisplayDenied` fallback signaling.
 */
public final class ShellDisplayCapturer {
    private static final String TAG = "AuiShellDisplay";
    private static final int JPEG_QUALITY = 85;
    private static final long FIRST_FRAME_TIMEOUT_MS = 450L;
    private static final int SAMPLE_GRID = 16;

    public static final class DisplayMetricsInfo {
        public final int width;
        public final int height;
        public final int rotation;
        public final float density;
        public final int layerStack;

        public DisplayMetricsInfo(int width, int height, int rotation, float density, int layerStack) {
            this.width = width;
            this.height = height;
            this.rotation = rotation;
            this.density = density;
            this.layerStack = layerStack;
        }
    }

    public static final class CaptureOutcome {
        public final boolean ok;
        public final String backend;
        public final byte[] jpegBytes;
        public final String fallbackReason;

        private CaptureOutcome(boolean ok, String backend, byte[] jpegBytes, String fallbackReason) {
            this.ok = ok;
            this.backend = backend;
            this.jpegBytes = jpegBytes;
            this.fallbackReason = fallbackReason;
        }

        public static CaptureOutcome ok(String backend, byte[] jpegBytes) {
            return new CaptureOutcome(true, backend, jpegBytes, null);
        }

        public static CaptureOutcome fallback(String backend, String reason) {
            return new CaptureOutcome(false, backend, null, reason);
        }
    }

    /** Abstraction enabling Host-JVM tests of SecurityException / black-frame / caching logic. */
    public interface CaptureProvider {
        String backendName();
        byte[] acquireLatestJpeg() throws Throwable;
    }

    private final Object lock = new Object();
    private HandlerThread imageThread;
    private Handler imageHandler;
    private ImageReader imageReader;
    private VirtualDisplay virtualDisplay;
    private IBinder surfaceControlDisplay;
    private String activeBackend = "uninitialized";
    private int configuredScreenW;
    private int configuredScreenH;
    private int configuredRotation = -1;
    private int captureW;
    private int captureH;
    private CountDownLatch firstFrameLatch;
    private Bitmap reusableBitmap;
    private byte[] reusableCompactBuf;
    private ByteArrayOutputStream reusableBaos;
    private byte[] lastValidJpeg;
    private boolean permanentlyDenied;
    private String permanentDenyReason;

    public DisplayMetricsInfo queryDisplayInfo() {
        try {
            Class<?> dmgCls = Class.forName("android.hardware.display.DisplayManagerGlobal");
            Object dmg = dmgCls.getDeclaredMethod("getInstance").invoke(null);
            Object info = dmgCls.getDeclaredMethod("getDisplayInfo", int.class).invoke(dmg, 0);
            if (info != null) {
                int w = readIntField(info, "logicalWidth", 1080);
                int h = readIntField(info, "logicalHeight", 2400);
                int rot = readIntField(info, "rotation", 0);
                int dpi = readIntField(info, "logicalDensityDpi", 480);
                int layerStack = readIntField(info, "layerStack", 0);
                float density = dpi > 0 ? (dpi / 160.0f) : 3.0f;
                if (w > 0 && h > 0) {
                    return new DisplayMetricsInfo(w, h, rot, density, layerStack);
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "DisplayManagerGlobal.getDisplayInfo failed: " + t.getMessage());
        }
        return new DisplayMetricsInfo(1080, 2400, 0, 3.0f, 0);
    }

    /** Caps short edge at 1080 and long edge at 1920, aligning to 4px for GPU ImageReader strides. */
    public static int[] computeCaptureSize(int screenW, int screenH) {
        int safeW = Math.max(4, screenW);
        int safeH = Math.max(4, screenH);
        int shortEdge = Math.min(safeW, safeH);
        int longEdge = Math.max(safeW, safeH);
        float scale = 1.0f;
        if (shortEdge > 1080) {
            scale = Math.min(scale, 1080.0f / shortEdge);
        }
        if (longEdge > 1920) {
            scale = Math.min(scale, 1920.0f / longEdge);
        }
        int outW = Math.max(4, (Math.round(safeW * scale) + 2) & ~3);
        int outH = Math.max(4, (Math.round(safeH * scale) + 2) & ~3);
        return new int[]{outW, outH};
    }

    /**
     * Pure all-black frame detector for RGBA_8888 buffers (zero heap allocation, <0.1ms).
     * Returns true ONLY when every sampled pixel across a 16x16 grid and the middle scanline has
     * exact RGB == (0, 0, 0), distinguishing OEM/FLAG_SECURE blackout from dark-theme UIs (#0B1220).
     */
    public static boolean isAllBlackRgba(
            byte[] data,
            int width,
            int height,
            int rowStride,
            int pixelStride
    ) {
        if (data == null || width <= 0 || height <= 0 || pixelStride < 3 || rowStride < width * pixelStride) {
            return true;
        }
        int stepX = Math.max(1, width / SAMPLE_GRID);
        int stepY = Math.max(1, height / SAMPLE_GRID);
        for (int y = stepY / 2; y < height; y += stepY) {
            int rowOff = y * rowStride;
            for (int x = stepX / 2; x < width; x += stepX) {
                int off = rowOff + x * pixelStride;
                if (off + 2 >= data.length) {
                    continue;
                }
                if ((data[off] | data[off + 1] | data[off + 2]) != 0) {
                    return false;
                }
            }
        }
        // Double-check full center scanline so sparse single-line UI never triggers false blackouts
        int midRow = (height / 2) * rowStride;
        for (int x = 0; x < width; x++) {
            int off = midRow + x * pixelStride;
            if (off + 2 >= data.length) {
                break;
            }
            if ((data[off] | data[off + 1] | data[off + 2]) != 0) {
                return false;
            }
        }
        return true;
    }

    /** Same zero-allocation all-black check directly on an ImageReader direct ByteBuffer. */
    private static boolean isAllBlackRgbaBuffer(
            ByteBuffer buf,
            int width,
            int height,
            int rowStride,
            int pixelStride
    ) {
        if (buf == null || width <= 0 || height <= 0 || pixelStride < 3 || rowStride < width * pixelStride) {
            return true;
        }
        int limit = buf.limit();
        int stepX = Math.max(1, width / SAMPLE_GRID);
        int stepY = Math.max(1, height / SAMPLE_GRID);
        for (int y = stepY / 2; y < height; y += stepY) {
            int rowOff = y * rowStride;
            for (int x = stepX / 2; x < width; x += stepX) {
                int off = rowOff + x * pixelStride;
                if (off + 2 >= limit) {
                    continue;
                }
                if ((buf.get(off) | buf.get(off + 1) | buf.get(off + 2)) != 0) {
                    return false;
                }
            }
        }
        int midRow = (height / 2) * rowStride;
        for (int x = 0; x < width; x++) {
            int off = midRow + x * pixelStride;
            if (off + 2 >= limit) {
                break;
            }
            if ((buf.get(off) | buf.get(off + 1) | buf.get(off + 2)) != 0) {
                return false;
            }
        }
        return true;
    }

    /** Strips GPU row-stride padding from RGBA_8888 planes into tight `width * height * 4` bytes. */
    public static byte[] compactRgbaRows(
            byte[] src,
            int width,
            int height,
            int rowStride,
            int pixelStride,
            byte[] reusableDst
    ) {
        int tightRow = width * 4;
        int total = tightRow * height;
        byte[] dst = (reusableDst != null && reusableDst.length >= total) ? reusableDst : new byte[total];
        if (pixelStride == 4 && rowStride == tightRow) {
            System.arraycopy(src, 0, dst, 0, total);
            return dst;
        }
        for (int y = 0; y < height; y++) {
            int srcRow = y * rowStride;
            int dstRow = y * tightRow;
            if (pixelStride == 4) {
                System.arraycopy(src, srcRow, dst, dstRow, tightRow);
            } else {
                for (int x = 0; x < width; x++) {
                    int s = srcRow + x * pixelStride;
                    int d = dstRow + x * 4;
                    dst[d] = src[s];
                    dst[d + 1] = src[s + 1];
                    dst[d + 2] = src[s + 2];
                    dst[d + 3] = pixelStride >= 4 ? src[s + 3] : (byte) 0xFF;
                }
            }
        }
        return dst;
    }

    /** Pure policy runner shared by Host-JVM tests to verify exception & fault-injection fallback. */
    public static CaptureOutcome runCapturePolicy(CaptureProvider provider, boolean forceDisplayDenied) {
        if (forceDisplayDenied) {
            return CaptureOutcome.fallback(
                    "denied",
                    "Simulated VirtualDisplay permission denied (force_display_denied)");
        }
        try {
            byte[] jpeg = provider.acquireLatestJpeg();
            if (jpeg == null || jpeg.length < 4
                    || (jpeg[0] & 0xFF) != 0xFF || (jpeg[1] & 0xFF) != 0xD8) {
                return CaptureOutcome.fallback(
                        provider.backendName(),
                        "VirtualDisplay produced empty or invalid JPEG frame");
            }
            return CaptureOutcome.ok(provider.backendName(), jpeg);
        } catch (Throwable t) {
            Throwable root = unwrapThrowable(t);
            String reason = root.getClass().getSimpleName()
                    + (root.getMessage() != null ? (": " + root.getMessage()) : "");
            return CaptureOutcome.fallback("denied", reason);
        }
    }

    public boolean isDisplayReady() {
        synchronized (lock) {
            return !permanentlyDenied && (virtualDisplay != null || surfaceControlDisplay != null);
        }
    }

    public String activeBackend() {
        synchronized (lock) {
            return permanentlyDenied ? "denied" : activeBackend;
        }
    }

    public String permanentDenyReason() {
        synchronized (lock) {
            return permanentDenyReason;
        }
    }

    /** Eagerly sets up mirror display on startup so the first snapshot has a warm frame ready. */
    public void warmup(DisplayMetricsInfo info) {
        synchronized (lock) {
            if (permanentlyDenied) return;
            try {
                ensureDisplayLocked(info);
            } catch (Throwable t) {
                Throwable root = unwrapThrowable(t);
                permanentlyDenied = true;
                permanentDenyReason = root.getClass().getSimpleName()
                        + (root.getMessage() != null ? (": " + root.getMessage()) : "");
                activeBackend = "denied";
                releaseDisplayOnlyLocked();
                Log.w(TAG, "VirtualDisplay warmup denied/failed: " + permanentDenyReason);
            }
        }
    }

    public CaptureOutcome captureJpeg(DisplayMetricsInfo info, boolean forceDisplayDenied) {
        if (forceDisplayDenied) {
            return CaptureOutcome.fallback(
                    "denied",
                    "Simulated VirtualDisplay permission denied (force_display_denied)");
        }
        synchronized (lock) {
            if (permanentlyDenied) {
                return CaptureOutcome.fallback(
                        "denied",
                        permanentDenyReason != null ? permanentDenyReason : "VirtualDisplay unavailable");
            }
            try {
                ensureDisplayLocked(info);
            } catch (Throwable t) {
                Throwable root = unwrapThrowable(t);
                permanentlyDenied = true;
                permanentDenyReason = root.getClass().getSimpleName()
                        + (root.getMessage() != null ? (": " + root.getMessage()) : "");
                activeBackend = "denied";
                releaseDisplayOnlyLocked();
                return CaptureOutcome.fallback("denied", permanentDenyReason);
            }

            if (lastValidJpeg == null && firstFrameLatch != null) {
                try {
                    firstFrameLatch.await(FIRST_FRAME_TIMEOUT_MS, TimeUnit.MILLISECONDS);
                } catch (InterruptedException ignored) {}
            }

            Image image = null;
            try {
                image = imageReader != null ? imageReader.acquireLatestImage() : null;
                if (image != null) {
                    Image.Plane[] planes = image.getPlanes();
                    if (planes == null || planes.length == 0) {
                        return CaptureOutcome.fallback(activeBackend, "ImageReader returned empty planes");
                    }
                    Image.Plane plane = planes[0];
                    ByteBuffer buf = plane.getBuffer();
                    if (buf == null) {
                        return CaptureOutcome.fallback(activeBackend, "ImageReader plane buffer is null");
                    }
                    int rowStride = plane.getRowStride();
                    int pixelStride = plane.getPixelStride();
                    if (isAllBlackRgbaBuffer(buf, captureW, captureH, rowStride, pixelStride)) {
                        return CaptureOutcome.fallback(
                                activeBackend,
                                "VirtualDisplay returned all-black frame (OEM or FLAG_SECURE restriction)");
                    }
                    byte[] jpeg = encodeImagePlaneToJpegLocked(buf, captureW, captureH, rowStride, pixelStride);
                    if (jpeg == null || jpeg.length < 4) {
                        return CaptureOutcome.fallback(activeBackend, "JPEG encode returned empty buffer");
                    }
                    lastValidJpeg = jpeg;
                    return CaptureOutcome.ok(activeBackend, jpeg);
                }
            } catch (Throwable t) {
                Throwable root = unwrapThrowable(t);
                return CaptureOutcome.fallback(
                        activeBackend,
                        root.getClass().getSimpleName()
                                + (root.getMessage() != null ? (": " + root.getMessage()) : ""));
            } finally {
                if (image != null) {
                    try {
                        image.close();
                    } catch (Throwable ignored) {}
                }
            }

            // Screen was static since the previous valid frame: reuse latest verified JPEG in 0ms
            if (lastValidJpeg != null) {
                return CaptureOutcome.ok(activeBackend, lastValidJpeg);
            }
            return CaptureOutcome.fallback(
                    activeBackend,
                    "VirtualDisplay produced no frame within " + FIRST_FRAME_TIMEOUT_MS + "ms");
        }
    }

    private byte[] encodeImagePlaneToJpegLocked(
            ByteBuffer buf,
            int w,
            int h,
            int rowStride,
            int pixelStride
    ) {
        if (reusableBitmap == null
                || reusableBitmap.isRecycled()
                || reusableBitmap.getWidth() != w
                || reusableBitmap.getHeight() != h) {
            if (reusableBitmap != null && !reusableBitmap.isRecycled()) {
                reusableBitmap.recycle();
            }
            reusableBitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        }

        int tightRow = w * 4;
        buf.rewind();
        if (pixelStride == 4 && rowStride == tightRow) {
            reusableBitmap.copyPixelsFromBuffer(buf);
        } else {
            int total = tightRow * h;
            if (reusableCompactBuf == null || reusableCompactBuf.length < total) {
                reusableCompactBuf = new byte[total];
            }
            for (int y = 0; y < h; y++) {
                buf.position(y * rowStride);
                if (pixelStride == 4) {
                    buf.get(reusableCompactBuf, y * tightRow, tightRow);
                } else {
                    int dstRow = y * tightRow;
                    for (int x = 0; x < w; x++) {
                        int s = y * rowStride + x * pixelStride;
                        int d = dstRow + x * 4;
                        reusableCompactBuf[d] = buf.get(s);
                        reusableCompactBuf[d + 1] = buf.get(s + 1);
                        reusableCompactBuf[d + 2] = buf.get(s + 2);
                        reusableCompactBuf[d + 3] = pixelStride >= 4 ? buf.get(s + 3) : (byte) 0xFF;
                    }
                }
            }
            reusableBitmap.copyPixelsFromBuffer(ByteBuffer.wrap(reusableCompactBuf, 0, total));
        }

        if (reusableBaos == null) {
            reusableBaos = new ByteArrayOutputStream(64 * 1024);
        } else {
            reusableBaos.reset();
        }
        reusableBitmap.compress(Bitmap.CompressFormat.JPEG, JPEG_QUALITY, reusableBaos);
        return reusableBaos.toByteArray();
    }

    private void ensureDisplayLocked(DisplayMetricsInfo info) throws Exception {
        if ((virtualDisplay != null || surfaceControlDisplay != null)
                && configuredScreenW == info.width
                && configuredScreenH == info.height
                && configuredRotation == info.rotation) {
            return;
        }
        releaseDisplayOnlyLocked();
        lastValidJpeg = null;

        int[] cap = computeCaptureSize(info.width, info.height);
        captureW = cap[0];
        captureH = cap[1];
        configuredScreenW = info.width;
        configuredScreenH = info.height;
        configuredRotation = info.rotation;

        if (imageThread == null) {
            imageThread = new HandlerThread("AuiShellDisplay");
            imageThread.setDaemon(true);
            imageThread.start();
            imageHandler = new Handler(imageThread.getLooper());
        }
        firstFrameLatch = new CountDownLatch(1);
        imageReader = ImageReader.newInstance(captureW, captureH, PixelFormat.RGBA_8888, 2);
        final CountDownLatch latchRef = firstFrameLatch;
        imageReader.setOnImageAvailableListener(reader -> latchRef.countDown(), imageHandler);
        Surface surface = imageReader.getSurface();

        // API 34+ removed SurfaceControl.createDisplay in favor of DisplayManager.createVirtualDisplay;
        // API 26-33 uses SurfaceControl.createDisplay(..., secure=false) directly without needing a Context.
        if (Build.VERSION.SDK_INT >= 34) {
            try {
                virtualDisplay = createVirtualDisplayApi34(captureW, captureH, surface);
                activeBackend = "virtual_display";
                return;
            } catch (Throwable t) {
                Throwable root = unwrapThrowable(t);
                if (root instanceof SecurityException) {
                    throw (SecurityException) root;
                }
                // Fall through to SurfaceControl reflection in case OEM backported it
            }
        }

        try {
            surfaceControlDisplay = createSurfaceControlDisplay(
                    info.width, info.height, captureW, captureH, info.layerStack, surface);
            activeBackend = "surface_control";
            return;
        } catch (Throwable scErr) {
            Throwable root = unwrapThrowable(scErr);
            if (root instanceof SecurityException) {
                throw (SecurityException) root;
            }
            // Secondary attempt: DisplayManager.createVirtualDisplay if available on custom ROM
            try {
                virtualDisplay = createVirtualDisplayApi34(captureW, captureH, surface);
                activeBackend = "virtual_display";
                return;
            } catch (Throwable dmErr) {
                throw (root instanceof Exception) ? (Exception) root : new RuntimeException(root);
            }
        }
    }

    private static VirtualDisplay createVirtualDisplayApi34(int w, int h, Surface surface) throws Exception {
        Method m = DisplayManager.class.getDeclaredMethod(
                "createVirtualDisplay",
                String.class,
                int.class,
                int.class,
                int.class,
                Surface.class);
        m.setAccessible(true);
        Object vd = m.invoke(null, "aui-shell-cap", w, h, 0, surface);
        if (!(vd instanceof VirtualDisplay)) {
            throw new IllegalStateException("DisplayManager.createVirtualDisplay returned null");
        }
        return (VirtualDisplay) vd;
    }

    private static IBinder createSurfaceControlDisplay(
            int screenW,
            int screenH,
            int capW,
            int capH,
            int layerStack,
            Surface surface
    ) throws Exception {
        Class<?> sc = Class.forName("android.view.SurfaceControl");
        Method createDisplay = sc.getDeclaredMethod("createDisplay", String.class, boolean.class);
        createDisplay.setAccessible(true);
        // secure=false is required on Android 12+ (API 31+) under uid=2000 (shell)
        IBinder token = (IBinder) createDisplay.invoke(null, "aui-shell-cap", Boolean.FALSE);
        if (token == null) {
            throw new SecurityException("SurfaceControl.createDisplay returned null token");
        }

        Method openTx = sc.getDeclaredMethod("openTransaction");
        Method closeTx = sc.getDeclaredMethod("closeTransaction");
        Method setSurface = sc.getDeclaredMethod("setDisplaySurface", IBinder.class, Surface.class);
        Method setProj = sc.getDeclaredMethod(
                "setDisplayProjection", IBinder.class, int.class, Rect.class, Rect.class);
        Method setStack = sc.getDeclaredMethod("setDisplayLayerStack", IBinder.class, int.class);
        openTx.setAccessible(true);
        closeTx.setAccessible(true);
        setSurface.setAccessible(true);
        setProj.setAccessible(true);
        setStack.setAccessible(true);

        Rect layerStackRect = new Rect(0, 0, screenW, screenH);
        Rect displayRect = new Rect(0, 0, capW, capH);
        openTx.invoke(null);
        try {
            setSurface.invoke(null, token, surface);
            setProj.invoke(null, token, 0, layerStackRect, displayRect);
            setStack.invoke(null, token, layerStack);
        } finally {
            closeTx.invoke(null);
        }
        return token;
    }

    private void releaseDisplayOnlyLocked() {
        if (virtualDisplay != null) {
            try {
                virtualDisplay.release();
            } catch (Throwable ignored) {}
            virtualDisplay = null;
        }
        if (surfaceControlDisplay != null) {
            try {
                Class<?> sc = Class.forName("android.view.SurfaceControl");
                Method destroy = sc.getDeclaredMethod("destroyDisplay", IBinder.class);
                destroy.setAccessible(true);
                destroy.invoke(null, surfaceControlDisplay);
            } catch (Throwable ignored) {}
            surfaceControlDisplay = null;
        }
        if (imageReader != null) {
            try {
                imageReader.close();
            } catch (Throwable ignored) {}
            imageReader = null;
        }
    }

    public void release() {
        synchronized (lock) {
            releaseDisplayOnlyLocked();
            if (reusableBitmap != null && !reusableBitmap.isRecycled()) {
                reusableBitmap.recycle();
            }
            reusableBitmap = null;
            reusableCompactBuf = null;
            reusableBaos = null;
            lastValidJpeg = null;
            if (imageThread != null) {
                try {
                    imageThread.quitSafely();
                } catch (Throwable ignored) {}
                imageThread = null;
                imageHandler = null;
            }
        }
    }

    private static int readIntField(Object obj, String name, int fallback) {
        try {
            Field f = obj.getClass().getDeclaredField(name);
            f.setAccessible(true);
            return f.getInt(obj);
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    private static Throwable unwrapThrowable(Throwable t) {
        Throwable cur = t;
        while (cur instanceof InvocationTargetException && cur.getCause() != null) {
            cur = cur.getCause();
        }
        return cur;
    }
}
