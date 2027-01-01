package dev.aui.agent;

import android.app.Application;
import android.os.Handler;
import android.os.Looper;
import android.view.Choreographer;
import android.view.View;

import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.lang.ref.WeakReference;
import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.concurrent.Callable;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.Consumer;

public final class NodeRegistry {
    private static volatile Handler mainHandler;
    private static final AtomicLong NEXT_ID = new AtomicLong(1);
    private static final ReferenceQueue<Object> REF_QUEUE = new ReferenceQueue<>();
    private static final HashMap<Object, Long> OBJECT_TO_ID = new HashMap<>();
    private static final ConcurrentHashMap<Long, WeakIdentityKey> ID_TO_OBJECT = new ConcurrentHashMap<>();
    private static final LookupKey LOOKUP_KEY = new LookupKey();
    private static volatile Application cachedApp = null;

    private static Handler getMainHandler() {
        Handler h = mainHandler;
        if (h == null) {
            h = new Handler(Looper.getMainLooper());
            mainHandler = h;
        }
        return h;
    }

    /** Zero-allocation lookup probe reused exclusively under `synchronized NodeRegistry.idFor`. */
    private static final class LookupKey {
        Object target;
        int identityHash;

        void set(Object target) {
            this.target = target;
            this.identityHash = System.identityHashCode(target);
        }

        void clear() {
            this.target = null;
        }

        @Override
        public int hashCode() {
            return identityHash;
        }

        @Override
        public boolean equals(Object other) {
            if (this == other) return true;
            if (other instanceof WeakIdentityKey) {
                Object ref = ((WeakIdentityKey) other).get();
                return ref != null && ref == target;
            }
            if (other instanceof LookupKey) {
                return ((LookupKey) other).target == target;
            }
            return false;
        }
    }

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
            Object a = get();
            if (a == null) return false;
            if (other instanceof WeakIdentityKey) {
                return a == ((WeakIdentityKey) other).get();
            }
            if (other instanceof LookupKey) {
                return a == ((LookupKey) other).target;
            }
            return false;
        }
    }

    private NodeRegistry() {}

    /** Expunges GC'd WeakIdentityKeys once per snapshot instead of on every idFor() lookup. */
    public static synchronized void expungeStale() {
        expungeStaleEntries();
    }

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
        LOOKUP_KEY.set(target);
        try {
            Long existing = OBJECT_TO_ID.get(LOOKUP_KEY);
            if (existing != null) {
                return existing;
            }
        } finally {
            LOOKUP_KEY.clear();
        }
        long id = NEXT_ID.getAndIncrement();
        if ((id & 0xFFL) == 0L) {
            expungeStaleEntries();
        }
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

    /** Executes {@code task} via {@code poster} with a cancellation guard and circuit-breaker tracking. */
    static <T> T runWithTimeout(Consumer<Runnable> poster, Callable<T> task, long timeoutMs) throws Exception {
        return runWithTimeout(poster, task, timeoutMs, null, false);
    }

    static <T> T runWithTimeout(
            Consumer<Runnable> poster,
            Callable<T> task,
            long timeoutMs,
            String breakerOp,
            boolean trackBreaker
    ) throws Exception {
        AtomicBoolean cancelled = new AtomicBoolean(false);
        AtomicReference<T> result = new AtomicReference<>();
        AtomicReference<Throwable> error = new AtomicReference<>();
        CountDownLatch latch = new CountDownLatch(1);
        poster.accept(() -> {
            if (cancelled.get()) {
                latch.countDown();
                return;
            }
            try {
                T val = task.call();
                if (!cancelled.get()) {
                    result.set(val);
                }
            } catch (OutOfMemoryError oom) {
                ProbeCircuitBreaker.recordOom(oom);
                if (!cancelled.get()) {
                    error.set(oom);
                }
            } catch (Throwable t) {
                if (!cancelled.get()) {
                    error.set(t);
                }
            } finally {
                latch.countDown();
            }
        });
        if (!latch.await(timeoutMs, TimeUnit.MILLISECONDS)) {
            cancelled.set(true);
            if (trackBreaker) {
                ProbeCircuitBreaker.recordTimeout(breakerOp);
            }
            throw new IllegalStateException("Main thread task timed out after " + timeoutMs + "ms");
        }
        if (trackBreaker) {
            ProbeCircuitBreaker.recordSuccess();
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

    public static <T> T runOnMainThread(Callable<T> task, long timeoutMs) throws Exception {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            try {
                return task.call();
            } catch (OutOfMemoryError oom) {
                ProbeCircuitBreaker.recordOom(oom);
                throw oom;
            } catch (Exception e) {
                throw e;
            } catch (Throwable t) {
                throw new RuntimeException(t.getMessage() != null ? t.getMessage() : t.toString(), t);
            }
        }
        return runWithTimeout(r -> getMainHandler().post(r), task, timeoutMs, null, false);
    }

    /** Executes on main thread under the 150 ms hard timeout tracked by {@link ProbeCircuitBreaker}. */
    public static <T> T runOnMainThreadHardBudget(String op, Callable<T> task) throws Exception {
        return runOnMainThreadHardBudget(op, task, ProbeCircuitBreaker.HARD_TIMEOUT_MS);
    }

    public static <T> T runOnMainThreadHardBudget(String op, Callable<T> task, long timeoutMs) throws Exception {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            try {
                T val = task.call();
                ProbeCircuitBreaker.recordSuccess();
                return val;
            } catch (OutOfMemoryError oom) {
                ProbeCircuitBreaker.recordOom(oom);
                throw oom;
            } catch (Exception e) {
                throw e;
            } catch (Throwable t) {
                throw new RuntimeException(t.getMessage() != null ? t.getMessage() : t.toString(), t);
            }
        }
        return runWithTimeout(r -> getMainHandler().post(r), task, timeoutMs, op, true);
    }

    /**
     * Waits until the next Choreographer traversal has completed AND committed its frame to
     * RenderThread (not merely CALLBACK_ANIMATION, which precedes ViewRootImpl.doTraversal()).
     */
    public static void awaitNextFrame(long timeoutMs) {
        awaitNextFramePostTraversal(null, timeoutMs);
    }

    public static void awaitNextFramePostTraversal(View targetView, long timeoutMs) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            return;
        }
        long cappedTimeout = Math.max(timeoutMs, 16L);
        CountDownLatch latch = new CountDownLatch(1);
        Handler h = getMainHandler();
        h.post(() -> {
            try {
                // Choreographer.postFrameCallback runs in CALLBACK_ANIMATION BEFORE CALLBACK_TRAVERSAL.
                // Posting a runnable to the main Handler FROM inside the frame callback schedules it
                // strictly AFTER Choreographer.doFrame() finishes CALLBACK_TRAVERSAL & syncAndDrawFrame().
                Choreographer.getInstance().postFrameCallback(frameTimeNanos -> h.post(() -> {
                    if (targetView != null && targetView.isAttachedToWindow() && targetView.isDirty()) {
                        try {
                            Choreographer.getInstance().postFrameCallback(t2 -> h.post(latch::countDown));
                            return;
                        } catch (Throwable ignored) {}
                    }
                    latch.countDown();
                }));
            } catch (Throwable ignored) {
                latch.countDown();
            }
        });
        try {
            latch.await(cappedTimeout, TimeUnit.MILLISECONDS);
        } catch (InterruptedException ignored) {}
    }

    public static Application currentApplication() {
        Application cached = cachedApp;
        if (cached != null) return cached;
        try {
            Class<?> at = Class.forName("android.app.ActivityThread");
            Method m = at.getDeclaredMethod("currentApplication");
            m.setAccessible(true);
            Object app = m.invoke(null);
            if (app instanceof Application) {
                cachedApp = (Application) app;
                return cachedApp;
            }
        } catch (Throwable ignored) {}
        return null;
    }
}
