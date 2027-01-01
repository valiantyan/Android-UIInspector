package dev.aui.shell;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.net.LocalSocketAddress;
import android.os.Looper;
import android.util.Log;

import dev.aui.agent.BinarySnapshotWriter;
import dev.aui.agent.FrameIo;
import dev.aui.agent.WireV2Codec;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Persistent `uid=2000 (shell)` `app_process` Helper entry point packaged inside `aui_agent.dex`.
 *
 * Launched via:
 *   CLASSPATH=/data/local/tmp/aui_agent_<hash>.dex app_process / dev.aui.shell.ShellHelperEntry <socket_name>
 *
 * Design guarantees:
 * - Zero target-App intrusion, zero Root, works on non-debuggable Release packages.
 * - Single-client atomic preemption on `localabstract:<socket_name>`.
 * - Automatic clean exit (zero zombie `app_process`, zero FD leak) on client disconnect,
 *   explicit `Shutdown`, initial-connect timeout, or idle timeout.
 * - Parallel `UiAutomation` tree walk + `VirtualDisplay`/`SurfaceControl` JPEG 85 capture, with
 *   seamless `screenshot_fallback` signaling on OEM `SecurityException`, black frames, or fault injection.
 */
public final class ShellHelperEntry {
    private static final String TAG = "AuiShellHelper";
    public static final int PROTOCOL_VERSION = 2;
    private static final long DEFAULT_CONNECT_TIMEOUT_MS = 10_000L;
    private static final long DEFAULT_IDLE_TIMEOUT_MS = 60_000L;

    /** Pure session backend interface enabling deterministic Host-JVM Wire v2 roundtrip tests. */
    public interface SessionBackend {
        String probeHash();
        boolean isDisplayReady();
        String displayBackend();
        String displayError();
        ShellUiTreeCollector.CollectedTree collectTree(String packageName, int pid);
        ShellDisplayCapturer.CaptureOutcome captureScreenshot(boolean forceDisplayDenied);
        void setAutoSync(boolean enabled, ShellUiTreeCollector.PageChangeSink sink);
    }

    /** Pure lifecycle guard verifying single-client preemption & disconnect/idle clean exit rules. */
    public static final class LifecycleGuard {
        private final long connectTimeoutMs;
        private final long idleTimeoutMs;
        private final AtomicBoolean shutdown = new AtomicBoolean(false);
        private final AtomicBoolean everConnected = new AtomicBoolean(false);
        private final AtomicLong activeClientToken = new AtomicLong(0L);
        private final AtomicLong startMs;
        private final AtomicLong lastActivityMs;

        public LifecycleGuard(long nowMs, long connectTimeoutMs, long idleTimeoutMs) {
            this.connectTimeoutMs = Math.max(100L, connectTimeoutMs);
            this.idleTimeoutMs = Math.max(100L, idleTimeoutMs);
            this.startMs = new AtomicLong(nowMs);
            this.lastActivityMs = new AtomicLong(nowMs);
        }

        public long onClientAccepted(long nowMs) {
            everConnected.set(true);
            lastActivityMs.set(nowMs);
            return activeClientToken.incrementAndGet();
        }

        public void recordActivity(long nowMs) {
            lastActivityMs.set(nowMs);
        }

        /** Returns true iff this client was NOT preempted by a newer client and should terminate the helper. */
        public boolean onClientDisconnected(long token) {
            if (activeClientToken.compareAndSet(token, 0L)) {
                shutdown.set(true);
                return true;
            }
            return false;
        }

        public void requestShutdown() {
            shutdown.set(true);
        }

        public boolean shouldExit(long nowMs) {
            if (shutdown.get()) {
                return true;
            }
            if (!everConnected.get()) {
                return nowMs - startMs.get() >= connectTimeoutMs;
            }
            return nowMs - lastActivityMs.get() >= idleTimeoutMs;
        }

        public boolean isShutdown() {
            return shutdown.get();
        }
    }

    private ShellHelperEntry() {}

    public static void main(String[] args) {
        if (args == null || args.length == 0 || args[0] == null || args[0].trim().isEmpty()) {
            System.err.println("usage: ShellHelperEntry <socket_name> [--idle-timeout-ms=N] [--connect-timeout-ms=N] [--force-display-denied]");
            System.exit(2);
            return;
        }
        String socketName = args[0].trim();
        long idleTimeoutMs = DEFAULT_IDLE_TIMEOUT_MS;
        long connectTimeoutMs = DEFAULT_CONNECT_TIMEOUT_MS;
        boolean defaultForceDenied = false;
        String dexHash = extractDexHash(System.getenv("CLASSPATH"));

        for (int i = 1; i < args.length; i++) {
            String a = args[i];
            if (a == null) continue;
            if ("--force-display-denied".equals(a)) {
                defaultForceDenied = true;
            } else if (a.startsWith("--idle-timeout-ms=")) {
                idleTimeoutMs = parsePositiveLong(a.substring("--idle-timeout-ms=".length()), DEFAULT_IDLE_TIMEOUT_MS);
            } else if (a.startsWith("--connect-timeout-ms=")) {
                connectTimeoutMs = parsePositiveLong(a.substring("--connect-timeout-ms=".length()), DEFAULT_CONNECT_TIMEOUT_MS);
            } else if (a.startsWith("--dex-hash=")) {
                dexHash = a.substring("--dex-hash=".length());
            }
        }

        ensureMainLooperRunning();

        final boolean startupForceDenied = defaultForceDenied;
        final String resolvedHash = dexHash;
        ShellUiTreeCollector treeCollector = new ShellUiTreeCollector();
        ShellDisplayCapturer displayCapturer = new ShellDisplayCapturer();
        ExecutorService captureExec = Executors.newSingleThreadExecutor(r -> {
            Thread t = new Thread(r, "AuiShellCaptureExec");
            t.setDaemon(true);
            return t;
        });

        LocalServerSocket server = null;
        AtomicReference<LocalSocket> activeSocket = new AtomicReference<>(null);
        LifecycleGuard guard = new LifecycleGuard(System.currentTimeMillis(), connectTimeoutMs, idleTimeoutMs);
        AtomicReference<LocalServerSocket> serverRef = new AtomicReference<>(null);

        try {
            treeCollector.connect();
            if (!startupForceDenied) {
                ShellDisplayCapturer.DisplayMetricsInfo initInfo = displayCapturer.queryDisplayInfo();
                captureExec.submit(() -> displayCapturer.warmup(initInfo));
            }

            server = new LocalServerSocket(socketName);
            serverRef.set(server);
            Log.i(TAG, "ShellHelper listening on localabstract:" + socketName);

            Thread watchdog = new Thread(() -> {
                while (!guard.shouldExit(System.currentTimeMillis())) {
                    try {
                        Thread.sleep(100L);
                    } catch (InterruptedException ignored) {
                        break;
                    }
                }
                guard.requestShutdown();
                closeQuietly(activeSocket.getAndSet(null));
                wakeAndCloseServer(socketName, serverRef.get());
            }, "AuiShellWatchdog");
            watchdog.setDaemon(true);
            watchdog.start();

            SessionBackend backend = new SessionBackend() {
                private volatile ShellDisplayCapturer.DisplayMetricsInfo cachedInfo =
                        displayCapturer.queryDisplayInfo();

                @Override public String probeHash() { return resolvedHash; }
                @Override public boolean isDisplayReady() {
                    return !startupForceDenied && displayCapturer.isDisplayReady();
                }
                @Override public String displayBackend() {
                    return startupForceDenied ? "denied" : displayCapturer.activeBackend();
                }
                @Override public String displayError() {
                    return startupForceDenied ? "force_display_denied" : displayCapturer.permanentDenyReason();
                }

                @Override
                public ShellUiTreeCollector.CollectedTree collectTree(String packageName, int pid) {
                    ShellDisplayCapturer.DisplayMetricsInfo info = displayCapturer.queryDisplayInfo();
                    cachedInfo = info;
                    return treeCollector.collectTree(packageName, pid, info.width, info.height, info.density);
                }

                @Override
                public ShellDisplayCapturer.CaptureOutcome captureScreenshot(boolean forceDisplayDenied) {
                    return displayCapturer.captureJpeg(cachedInfo, startupForceDenied || forceDisplayDenied);
                }

                @Override
                public void setAutoSync(boolean enabled, ShellUiTreeCollector.PageChangeSink sink) {
                    treeCollector.setPageChangeSink(enabled ? sink : null);
                    treeCollector.setAutoSyncEnabled(enabled);
                }
            };

            while (!guard.isShutdown()) {
                LocalSocket client;
                try {
                    client = server.accept();
                } catch (IOException acceptErr) {
                    break;
                }
                if (guard.isShutdown()) {
                    closeQuietly(client);
                    break;
                }
                long token = guard.onClientAccepted(System.currentTimeMillis());
                LocalSocket prev = activeSocket.getAndSet(client);
                if (prev != null && prev != client) {
                    closeQuietly(prev);
                }
                final LocalSocket accepted = client;
                Thread clientThread = new Thread(() -> {
                    try {
                        InputStream in = new BufferedInputStream(accepted.getInputStream(), 16 * 1024);
                        OutputStream out = new BufferedOutputStream(accepted.getOutputStream(), 32 * 1024);
                        serveClient(in, out, backend, captureExec, guard, token);
                    } catch (Throwable t) {
                        Log.w(TAG, "ShellHelper client ended: " + t.getMessage());
                    } finally {
                        backend.setAutoSync(false, null);
                        activeSocket.compareAndSet(accepted, null);
                        closeQuietly(accepted);
                        FrameIo.releaseThreadLocals();
                        if (guard.onClientDisconnected(token)) {
                            wakeAndCloseServer(socketName, serverRef.get());
                        }
                    }
                }, "AuiShellClient");
                clientThread.setDaemon(true);
                clientThread.start();
            }
        } catch (Throwable t) {
            Log.e(TAG, "ShellHelper fatal error", t);
        } finally {
            guard.requestShutdown();
            closeQuietly(activeSocket.getAndSet(null));
            closeServerQuietly(server);
            treeCollector.disconnect();
            displayCapturer.release();
            captureExec.shutdownNow();
            FrameIo.releaseThreadLocals();
        }
        System.exit(0);
    }

    /**
     * Pure Wire v2 session loop over arbitrary streams, directly executable in Host-JVM unit tests.
     */
    public static void serveClient(
            InputStream rawIn,
            OutputStream rawOut,
            SessionBackend backend,
            ExecutorService captureExec,
            LifecycleGuard guard,
            long clientToken
    ) throws IOException {
        DataInputStream in = (rawIn instanceof DataInputStream)
                ? (DataInputStream) rawIn
                : new DataInputStream(rawIn);
        Object writeLock = new Object();
        AtomicBoolean open = new AtomicBoolean(true);
        AtomicLong snapGen = new AtomicLong(0L);
        WireV2Codec.Reassembler reassembler = new WireV2Codec.Reassembler();

        ShellUiTreeCollector.PageChangeSink pageSink = reason -> {
            if (!open.get()) return;
            try {
                JSONObject ev = new JSONObject();
                ev.put("msg", "PageChanged");
                ev.put("reason", reason);
                byte[] payload = ev.toString().getBytes(StandardCharsets.UTF_8);
                synchronized (writeLock) {
                    WireV2Codec.writeV2Frame(rawOut, 0, WireV2Codec.MSG_PUSH_EVENT, 0, payload, 0, payload.length);
                }
            } catch (Throwable ignored) {}
        };

        try {
            while (open.get() && (guard == null || !guard.isShutdown())) {
                WireV2Codec.Frame frag = WireV2Codec.readV2Frame(in);
                if (frag == null) {
                    break;
                }
                WireV2Codec.Frame frame = reassembler.push(frag);
                if (frame == null) {
                    continue;
                }
                if (guard != null) {
                    guard.recordActivity(System.currentTimeMillis());
                }
                if (frame.msgType == WireV2Codec.MSG_CANCEL_REQ) {
                    reassembler.discardReq(frame.reqId);
                    continue;
                }
                if (frame.msgType != WireV2Codec.MSG_JSON_REQ) {
                    continue;
                }
                JSONObject req;
                String cmd;
                try {
                    req = new JSONObject(new String(frame.payload, StandardCharsets.UTF_8));
                    cmd = req.optString("cmd");
                } catch (Throwable parseErr) {
                    writeJsonResp(rawOut, writeLock, frame.reqId, 0, errorJson("Invalid JSON: " + parseErr.getMessage()));
                    continue;
                }

                if ("Ping".equals(cmd)) {
                    JSONObject pong = buildPongJson(backend);
                    writeJsonResp(rawOut, writeLock, frame.reqId, WireV2Codec.FLAG_HIGH_PRIO, pong);
                } else if ("SetAutoSync".equals(cmd)) {
                    boolean enabled = req.optBoolean("enabled", false);
                    backend.setAutoSync(enabled, pageSink);
                    writeJsonResp(rawOut, writeLock, frame.reqId, WireV2Codec.FLAG_HIGH_PRIO, okResetDoneJson());
                } else if ("Shutdown".equals(cmd)) {
                    writeJsonResp(rawOut, writeLock, frame.reqId, WireV2Codec.FLAG_HIGH_PRIO, okResetDoneJson());
                    if (guard != null) {
                        guard.requestShutdown();
                    }
                    break;
                } else if ("GetShellSnapshot".equals(cmd) || "GetSnapshot".equals(cmd)) {
                    handleSnapshotRequest(req, frame.reqId, rawOut, writeLock, backend, captureExec, snapGen);
                } else {
                    writeJsonResp(rawOut, writeLock, frame.reqId, 0, errorJson("Unsupported shell helper cmd: " + cmd));
                }
            }
        } finally {
            open.set(false);
            backend.setAutoSync(false, null);
        }
    }

    private static void handleSnapshotRequest(
            JSONObject req,
            int reqId,
            OutputStream out,
            Object writeLock,
            SessionBackend backend,
            ExecutorService captureExec,
            AtomicLong snapGen
    ) throws IOException {
        String pkg = req.optString("package_name", "unknown");
        int pid = req.optInt("pid", 0);
        boolean includeShot = req.optBoolean("include_screenshot", true);
        boolean forceDenied = req.optBoolean("force_display_denied", false);

        Future<ShellDisplayCapturer.CaptureOutcome> shotFuture = null;
        if (includeShot) {
            if (captureExec != null) {
                shotFuture = captureExec.submit(() -> backend.captureScreenshot(forceDenied));
            }
        }

        ShellUiTreeCollector.CollectedTree collected;
        try {
            collected = backend.collectTree(pkg, pid);
        } catch (Throwable treeErr) {
            if (shotFuture != null) {
                shotFuture.cancel(true);
            }
            writeJsonResp(out, writeLock, reqId, 0, errorJson("UiAutomation collect failed: " + treeErr.getMessage()));
            return;
        }

        ShellDisplayCapturer.CaptureOutcome shotOutcome = null;
        if (includeShot) {
            if (shotFuture != null) {
                try {
                    shotOutcome = shotFuture.get(1500L, TimeUnit.MILLISECONDS);
                } catch (Throwable t) {
                    shotOutcome = ShellDisplayCapturer.CaptureOutcome.fallback(
                            backend.displayBackend(),
                            "Capture timed out or failed: " + t.getMessage());
                }
            } else {
                shotOutcome = backend.captureScreenshot(forceDenied);
            }
        }

        boolean hasShot = shotOutcome != null && shotOutcome.ok && shotOutcome.jpegBytes != null && shotOutcome.jpegBytes.length > 0;
        long gen = snapGen.incrementAndGet();
        byte[] snapBin = BinarySnapshotWriter.encodeFull(collected.flatTree, gen, hasShot);

        JSONObject meta = new JSONObject();
        try {
            meta.put("msg", "ShellSnapshotMeta");
            meta.put("node_flags_hex", ShellUiTreeCollector.bytesToHex(collected.nodeFlags));
            JSONArray winPkgs = new JSONArray();
            for (int i = 0; i < collected.windowPackages.size(); i++) {
                winPkgs.put(collected.windowPackages.get(i));
            }
            meta.put("window_packages", winPkgs);
            JSONObject overrides = new JSONObject();
            for (Map.Entry<Integer, String> e : collected.nodePackageOverrides.entrySet()) {
                overrides.put(String.valueOf(e.getKey()), e.getValue());
            }
            meta.put("node_pkg_overrides", overrides);
            if (!includeShot) {
                meta.put("screenshot_status", "skipped");
                meta.put("display_backend", backend.displayBackend());
            } else if (hasShot) {
                meta.put("screenshot_status", "ok");
                meta.put("display_backend", shotOutcome.backend);
            } else {
                meta.put("screenshot_status", "fallback");
                meta.put("display_backend", shotOutcome != null ? shotOutcome.backend : "denied");
                if (shotOutcome != null && shotOutcome.fallbackReason != null) {
                    meta.put("fallback_reason", shotOutcome.fallbackReason);
                }
            }
        } catch (Throwable ignored) {}

        byte[] metaBytes = meta.toString().getBytes(StandardCharsets.UTF_8);
        synchronized (writeLock) {
            WireV2Codec.writeV2Frame(
                    out,
                    WireV2Codec.FLAG_HAS_FOLLOWUP,
                    WireV2Codec.MSG_SNAPSHOT_BIN,
                    reqId,
                    snapBin,
                    0,
                    snapBin.length);
            WireV2Codec.writeV2Frame(
                    out,
                    hasShot ? WireV2Codec.FLAG_HAS_FOLLOWUP : 0,
                    WireV2Codec.MSG_JSON_RESP,
                    reqId,
                    metaBytes,
                    0,
                    metaBytes.length);
            if (hasShot) {
                WireV2Codec.writeV2Frame(
                        out,
                        0,
                        WireV2Codec.MSG_SCREENSHOT_BIN,
                        reqId,
                        shotOutcome.jpegBytes,
                        0,
                        shotOutcome.jpegBytes.length);
            }
        }
    }

    private static void writeJsonResp(
            OutputStream out,
            Object writeLock,
            int reqId,
            int flags,
            JSONObject obj
    ) throws IOException {
        byte[] bytes = obj.toString().getBytes(StandardCharsets.UTF_8);
        synchronized (writeLock) {
            WireV2Codec.writeV2Frame(out, flags, WireV2Codec.MSG_JSON_RESP, reqId, bytes, 0, bytes.length);
        }
    }

    private static JSONObject buildPongJson(SessionBackend backend) {
        JSONObject pong = new JSONObject();
        try {
            pong.put("msg", "Pong");
            pong.put("protocol_version", PROTOCOL_VERSION);
            if (backend.probeHash() != null) {
                pong.put("probe_hash", backend.probeHash());
            }
            pong.put("role", "shell_helper");
            pong.put("display_ready", backend.isDisplayReady());
            pong.put("display_backend", backend.displayBackend());
            if (backend.displayError() != null) {
                pong.put("display_error", backend.displayError());
            }
        } catch (JSONException ignored) {}
        return pong;
    }

    private static JSONObject okResetDoneJson() {
        JSONObject ack = new JSONObject();
        try {
            ack.put("msg", "ResetDone");
            ack.put("ok", true);
            ack.put("restored_count", 0);
        } catch (JSONException ignored) {}
        return ack;
    }

    private static JSONObject errorJson(String message) {
        JSONObject err = new JSONObject();
        try {
            err.put("msg", "Error");
            err.put("message", message != null ? message : "Unknown error");
        } catch (Throwable ignored) {}
        return err;
    }

    public static String extractDexHash(String text) {
        if (text == null || text.isEmpty()) return null;
        String marker = "aui_agent_";
        int idx = text.lastIndexOf(marker);
        if (idx < 0) return null;
        int start = idx + marker.length();
        int end = text.indexOf(".dex", start);
        if (end <= start) return null;
        String cand = text.substring(start, end);
        for (int i = 0; i < cand.length(); i++) {
            char c = cand.charAt(i);
            boolean hex = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
            if (!hex) return null;
        }
        return cand;
    }

    private static long parsePositiveLong(String raw, long fallback) {
        try {
            long v = Long.parseLong(raw.trim());
            return v > 0 ? v : fallback;
        } catch (Throwable ignored) {
            return fallback;
        }
    }

    private static void ensureMainLooperRunning() {
        if (Looper.getMainLooper() != null) {
            return;
        }
        CountDownLatch ready = new CountDownLatch(1);
        Thread looperThread = new Thread(() -> {
            try {
                Looper.prepareMainLooper();
            } catch (Throwable ignored) {}
            ready.countDown();
            try {
                Looper.loop();
            } catch (Throwable ignored) {}
        }, "AuiShellMainLooper");
        looperThread.setDaemon(true);
        looperThread.start();
        try {
            ready.await(1000L, TimeUnit.MILLISECONDS);
        } catch (InterruptedException ignored) {}
    }

    private static void closeQuietly(LocalSocket sock) {
        if (sock == null) return;
        try { sock.shutdownInput(); } catch (Throwable ignored) {}
        try { sock.shutdownOutput(); } catch (Throwable ignored) {}
        try { sock.close(); } catch (Throwable ignored) {}
    }

    private static void wakeAndCloseServer(String socketName, LocalServerSocket server) {
        // Connecting a dummy LocalSocket reliably unblocks Linux/Bionic accept() on abstract sockets
        if (socketName != null && !socketName.isEmpty()) {
            try (LocalSocket wake = new LocalSocket()) {
                wake.connect(new LocalSocketAddress(socketName, LocalSocketAddress.Namespace.ABSTRACT));
            } catch (Throwable ignored) {}
        }
        closeServerQuietly(server);
    }

    private static void closeServerQuietly(LocalServerSocket server) {
        if (server == null) return;
        try { server.close(); } catch (Throwable ignored) {}
    }
}
