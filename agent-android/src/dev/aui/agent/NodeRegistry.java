package dev.aui.agent;

import android.app.Application;
import android.os.Handler;
import android.os.Looper;

import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

public final class NodeRegistry {
    private static final Handler MAIN_HANDLER = new Handler(Looper.getMainLooper());
    private static final AtomicLong NEXT_ID = new AtomicLong(1);
    private static final ReferenceQueue<Object> REF_QUEUE = new ReferenceQueue<>();
    private static final HashMap<WeakIdentityKey, Long> OBJECT_TO_ID = new HashMap<>();
    private static final ConcurrentHashMap<Long, WeakIdentityKey> ID_TO_OBJECT = new ConcurrentHashMap<>();

    private static final class WeakIdentityKey extends WeakReference<Object> {
        final int identityHash;
        long assignedId;

        WeakIdentityKey(Object referent, ReferenceQueue<Object> queue) {
            super(referent, queue);
            this.identityHash = System.identityHashCode(referent);
        }

        @Override
        public int hashCode() {
            return identityHash;
        }

        @Override
        public boolean equals(Object other) {
            if (this == other) return true;
            if (!(other instanceof WeakIdentityKey)) return false;
            Object a = get();
            Object b = ((WeakIdentityKey) other).get();
            return a != null && a == b;
        }
    }

    private NodeRegistry() {}

    private static void expungeStaleEntries() {
        Reference<?> ref;
        while ((ref = REF_QUEUE.poll()) != null) {
            if (ref instanceof WeakIdentityKey) {
                WeakIdentityKey stale = (WeakIdentityKey) ref;
                OBJECT_TO_ID.remove(stale);
                if (stale.assignedId != 0L) {
                    ID_TO_OBJECT.remove(stale.assignedId, stale);
                }
            }
        }
    }

    public static synchronized long idFor(Object target) {
        if (target == null) return 0L;
        expungeStaleEntries();
        WeakIdentityKey lookup = new WeakIdentityKey(target, null);
        Long existing = OBJECT_TO_ID.get(lookup);
        if (existing != null) {
            return existing;
        }
        long id = NEXT_ID.getAndIncrement();
        WeakIdentityKey key = new WeakIdentityKey(target, REF_QUEUE);
        key.assignedId = id;
        OBJECT_TO_ID.put(key, id);
        ID_TO_OBJECT.put(id, key);
        return id;
    }

    public static Object get(long id) {
        WeakIdentityKey ref = ID_TO_OBJECT.get(id);
        if (ref == null) return null;
        Object obj = ref.get();
        if (obj == null) {
            ID_TO_OBJECT.remove(id, ref);
        }
        return obj;
    }

    public static <T> T runOnMainThread(Callable<T> task, long timeoutMs) throws Exception {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            try {
                return task.call();
            } catch (Exception e) {
                throw e;
            } catch (Throwable t) {
                throw new RuntimeException(t.getMessage() != null ? t.getMessage() : t.toString(), t);
            }
        }
        AtomicReference<T> result = new AtomicReference<>();
        AtomicReference<Throwable> error = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        MAIN_HANDLER.post(() -> {
            try {
                result.set(task.call());
            } catch (Throwable t) {
                error.set(t);
            } finally {
                latch.countDown();
            }
        });
        if (!latch.await(timeoutMs, TimeUnit.MILLISECONDS)) {
            throw new IllegalStateException("Main thread task timed out after " + timeoutMs + "ms");
        }
        Throwable t = error.get();
        if (t != null) {
            if (t instanceof Exception) {
                throw (Exception) t;
            }
            throw new RuntimeException(t.getMessage() != null ? t.getMessage() : t.toString(), t);
        }
        return result.get();
    }

    public static Application currentApplication() {
        try {
            Class<?> at = Class.forName("android.app.ActivityThread");
            Method m = at.getDeclaredMethod("currentApplication");
            m.setAccessible(true);
            Object app = m.invoke(null);
            if (app instanceof Application) {
                return (Application) app;
            }
        } catch (Throwable ignored) {}
        return null;
    }
}
