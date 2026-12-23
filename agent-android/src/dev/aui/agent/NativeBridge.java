package dev.aui.agent;

import android.util.Log;

/**
 * JNI/JVMTI bridge whose native methods are registered by jvmti_loader.c.
 */
public final class NativeBridge {
    private static final String TAG = "AuiAgent";

    private NativeBridge() {}

    private static native Object nativeGetStaticObjectField(Class<?> cls, String name, String sig);

    private static native Object[] nativeFindInstancesOfClass(Class<?> targetClass, int maxCount);

    public static Object getStaticObjectField(Class<?> cls, String name, String sig) {
        try {
            return nativeGetStaticObjectField(cls, name, sig);
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "NativeBridge.getStaticObjectField unavailable: " + e.getMessage());
            return null;
        } catch (Throwable t) {
            Log.w(TAG, "NativeBridge.getStaticObjectField failed: " + t.getMessage());
            return null;
        }
    }

    public static Object[] findInstancesOfClass(Class<?> targetClass, int maxCount) {
        try {
            return nativeFindInstancesOfClass(targetClass, maxCount);
        } catch (UnsatisfiedLinkError e) {
            Log.w(TAG, "NativeBridge.findInstancesOfClass unavailable: " + e.getMessage());
            return null;
        } catch (Throwable t) {
            Log.w(TAG, "NativeBridge.findInstancesOfClass failed: " + t.getMessage());
            return null;
        }
    }
}
