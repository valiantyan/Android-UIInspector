package dev.aui.agent;

import android.app.Application;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.util.DisplayMetrics;
import android.view.View;

import java.io.ByteArrayOutputStream;
import java.util.List;

/**
 * Composites all visible in-process windows (Activity, Dialog, PopupWindow) into a single
 * screen-aligned PNG on the main thread so hit-testing coordinates match pixel-for-pixel.
 */
public final class ScreenCapturer {
    private ScreenCapturer() {}

    public static byte[] capturePng() {
        Application app = NodeRegistry.currentApplication();
        List<View> roots = WindowCollector.getGlobalWindowViews();
        int[] realSize = WindowCollector.getRealScreenSize(app, roots);
        int screenW = realSize[0];
        int screenH = realSize[1];

        // Downscale slightly if > 1080px wide to keep transfer snappy while preserving aspect ratio
        float scale = screenW > 1080 ? (1080f / screenW) : 1f;
        int outW = Math.max(1, Math.round(screenW * scale));
        int outH = Math.max(1, Math.round(screenH * scale));

        Bitmap bitmap = Bitmap.createBitmap(outW, outH, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bitmap);
        canvas.drawColor(Color.BLACK);
        if (scale != 1f) {
            canvas.scale(scale, scale);
        }

        int[] loc = new int[2];
        for (View root : roots) {
            if (root == null || root.getVisibility() != View.VISIBLE || root.getWidth() <= 0 || root.getHeight() <= 0) {
                continue;
            }
            root.getLocationOnScreen(loc);
            int save = canvas.save();
            canvas.translate(loc[0], loc[1]);
            try {
                root.draw(canvas);
            } catch (Throwable ignored) {}
            canvas.restoreToCount(save);
        }

        ByteArrayOutputStream baos = new ByteArrayOutputStream(64 * 1024);
        bitmap.compress(Bitmap.CompressFormat.PNG, 90, baos);
        bitmap.recycle();
        return baos.toByteArray();
    }
}
