package dev.aui.agent;

import android.util.Log;

import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Host-app protection circuit breaker enforcing:
 * - 8 ms soft wall-clock budget for main-thread tree collection (early-stops non-core branches)
 * - 150 ms hard main-thread execution timeout (replaces 5,000 ms ANR-risk waits)
 * - Automatic trip on 2 consecutive timeouts OR any {@link OutOfMemoryError}:
 *   disables Compose reflection, auto-sync, and network capture, and purges all probe pools.
 * - Clean reset on reconnect or explicit manual recovery.
 */
public final class ProbeCircuitBreaker {
    private static final String TAG = "AuiAgent";
    public static final long SOFT_BUDGET_MS = 8L;
    public static final long SOFT_BUDGET_NANOS = SOFT_BUDGET_MS * 1_000_000L;
    public static final long HARD_TIMEOUT_MS = 150L;
    public static final int CONSECUTIVE_TIMEOUT_THRESHOLD = 2;

    private static final AtomicBoolean TRIPPED = new AtomicBoolean(false);
    private static final AtomicInteger CONSECUTIVE_TIMEOUTS = new AtomicInteger(0);
    private static final AtomicReference<String> TRIP_REASON = new AtomicReference<>(null);
    private static final AtomicLong TRIPPED_AT_MS = new AtomicLong(0L);
    private static final AtomicReference<Runnable> ON_TRIP_HOOK = new AtomicReference<>(null);

    private ProbeCircuitBreaker() {}

    /** Registers an optional hook (e.g. disabling PageChangeObserver auto-sync) invoked on trip. */
    public static void setOnTripHook(Runnable hook) {
        ON_TRIP_HOOK.set(hook);
    }

    public static boolean isTripped() {
        return TRIPPED.get();
    }

    public static boolean isComposeReflectionAllowed() {
        return !TRIPPED.get();
    }

    public static String getTripReason() {
        return TRIP_REASON.get();
    }

    public static int getConsecutiveTimeouts() {
        return CONSECUTIVE_TIMEOUTS.get();
    }

    public static long getTrippedAtMs() {
        return TRIPPED_AT_MS.get();
    }

    /** Computes a nanoTime deadline for the 8 ms main-thread soft budget. */
    public static long startSoftBudgetDeadlineNanos() {
        return System.nanoTime() + SOFT_BUDGET_NANOS;
    }

    public static boolean isSoftBudgetExceeded(long deadlineNanos) {
        return deadlineNanos > 0L && System.nanoTime() >= deadlineNanos;
    }

    public static void recordSuccess() {
        CONSECUTIVE_TIMEOUTS.set(0);
    }

    /**
     * Records a main-thread hard timeout. Trips the circuit breaker once consecutive timeouts
     * reach {@link #CONSECUTIVE_TIMEOUT_THRESHOLD} (2).
     *
     * @return {@code true} if this call tripped the breaker.
     */
    public static boolean recordTimeout(String op) {
        int count = CONSECUTIVE_TIMEOUTS.incrementAndGet();
        if (count >= CONSECUTIVE_TIMEOUT_THRESHOLD) {
            trip("consecutive_timeouts:" + count + ":" + (op != null ? op : "main"));
            return true;
        }
        return false;
    }

    /** Immediately trips the breaker and releases all pools on an OutOfMemoryError. */
    public static void recordOom(OutOfMemoryError oom) {
        String detail = oom != null && oom.getMessage() != null ? oom.getMessage() : "oom";
        trip("oom:" + detail);
    }

    public static void trip(String reason) {
        String normalized = (reason != null && !reason.isEmpty()) ? reason : "unknown";
        boolean firstTrip = TRIPPED.compareAndSet(false, true);
        TRIP_REASON.set(normalized);
        TRIPPED_AT_MS.set(System.currentTimeMillis());

        // Shed all non-essential activity and release every retained probe pool immediately
        try {
            NetworkCaptureManager.pauseForCircuitBreak();
        } catch (Throwable ignored) {}
        try {
            StreamingNetworkTee.clearPool();
        } catch (Throwable ignored) {}
        try {
            ScreenCapturer.releasePools();
        } catch (Throwable ignored) {}
        try {
            ReflectCache.clear();
        } catch (Throwable ignored) {}
        try {
            FrameIo.releaseThreadLocals();
        } catch (Throwable ignored) {}

        Runnable hook = ON_TRIP_HOOK.get();
        if (hook != null) {
            try {
                hook.run();
            } catch (Throwable ignored) {}
        }

        if (firstTrip) {
            try {
                Log.w(TAG, "ProbeCircuitBreaker TRIPPED (" + normalized
                        + "): disabled Compose reflection, auto-sync & network capture, purged pools");
            } catch (Throwable ignored) {}
        }
    }

    /** Resets tripped state on fresh client reconnect or explicit manual recovery. */
    public static void reset() {
        boolean wasTripped = TRIPPED.getAndSet(false);
        CONSECUTIVE_TIMEOUTS.set(0);
        TRIP_REASON.set(null);
        TRIPPED_AT_MS.set(0L);
        if (wasTripped) {
            try {
                Log.i(TAG, "ProbeCircuitBreaker RESET: probe capabilities restored");
            } catch (Throwable ignored) {}
        }
    }
}
