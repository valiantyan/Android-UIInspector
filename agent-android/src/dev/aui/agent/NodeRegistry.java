package dev.aui.agent;

import android.app.Application;
import android.os.Handler;
import android.os.Looper;

import java.lang.ref.WeakReference;
import java.lang.reflect.Method;
import java.util.IdentityHashMap;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public final class NodeRegistry {
    private static final Handler MAIN_HANDLER = new Handler(Looper.getMainLooper());
    private static final AtomicLong NEXT_ID = new AtomicLong(1);
    private static final IdentityHashMap<Object, Long> OBJECT_TO_ID = new IdentityHashMap<>();
    private static final ConcurrentHashMap<Long, WeakReference<Object>> ID_TO_OBJECT = new ConcurrentHashMap<>();

    private NodeRegistry() {}

    public static synchronized long idFor(Object target) {
        if (target == null) return 0L;
        Long existing = OBJECT_TO_ID.get(target);
        if (existing != null) {
            return existing;
        }
        long id = NEXT_ID.getAndIncrement();
        OBJECT_TO_ID.put(target, id);
        ID_TO_OBJECT.put(id, new WeakReference<>(target));
        return id;
    }

    public static Object get(long id) {
        WeakReference<Object> ref = ID_TO_OBJECT.get(id);
        return ref != null ? ref.get() : null;
    }

    public static <T> T runOnMainThread(Callable<T> task, long timeoutMs) throws Exception {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            return task.call();
        }
        AtomicReference<T> result = new AtomicReference<>();
        AtomicReference<Exception> error = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        MAIN_HANDLER.post(() -> {
            try {
                result.set(task.call());
            } catch (Exception e) {
                error.set(e);
            } finally {
                latch.countDown();
            }
        });
        if (!latch.await(timeoutMs, TimeUnit.MILLISECONDS)) {
            throw new IllegalStateException("Main thread task timed out after " + timeoutMs + "ms");
        }
        if (error.get() != null) {
            throw error.get();
        }
        return result.get();
    }

    public static Application currentApplication() {
        try {
            Class<?> atCls = Class.forName("android.app.ActivityThread");
            Method m = atCls.getDeclaredMethod("currentApplication");
            m.setAccessible(true);
            return (Application) m.invoke(null);
        } catch (Throwable ignored) {
            return null;
        }
    }
}
