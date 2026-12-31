package dev.aui.agent;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Entry point invoked via JNI from jvmti_loader.c.
 * Hosts an abstract LocalServerSocket so desktop connects directly via ADB smart-socket `localabstract:` without INTERNET permission.
 */
public final class AgentEntry {
    public static final int PROTOCOL_VERSION = 2;
    private static final String TAG = "AuiAgent";
    private static final int MAX_RETAINED_BAOS_BYTES = 2 * 1024 * 1024;
    private static final int DEFAULT_BAOS_BYTES = 32 * 1024;
    static final int MAX_PENDING_NET_EVENTS = 1024;
    static final long MAX_PENDING_NET_BYTES = 16L * 1024L * 1024L;

    private static final AtomicBoolean STARTED = new AtomicBoolean(false);
    private static final PageChangeObserver OBSERVER = new PageChangeObserver();
    private static final AtomicReference<LocalSocket> ACTIVE_CLIENT = new AtomicReference<>(null);
    private static volatile String probeHash = null;

    private AgentEntry() {}

    /** Bounded FIFO queue storing pre-encoded UTF-8 NetworkEvent frames under a strict byte budget. */
    static final class PendingNetQueue {
        private final int maxEvents;
        private final long maxBytes;
        private final ArrayDeque<byte[]> deque = new ArrayDeque<>();
        private long totalBytes = 0L;

        PendingNetQueue(int maxEvents, long maxBytes) {
            this.maxEvents = maxEvents;
            this.maxBytes = maxBytes;
        }

        synchronized boolean offer(byte[] payload) {
            if (payload == null || payload.length == 0 || payload.length > maxBytes) {
                return false;
            }
            while (deque.size() >= maxEvents
                    || (!deque.isEmpty() && totalBytes + payload.length > maxBytes)) {
                byte[] evicted = deque.pollFirst();
                if (evicted != null) {
                    totalBytes = Math.max(0L, totalBytes - evicted.length);
                }
            }
            deque.addLast(payload);
            totalBytes += payload.length;
            return true;
        }

        synchronized byte[] poll() {
            byte[] next = deque.pollFirst();
            if (next != null) {
                totalBytes = Math.max(0L, totalBytes - next.length);
            }
            return next;
        }

        synchronized boolean isEmpty() {
            return deque.isEmpty();
        }

        synchronized int size() {
            return deque.size();
        }

        synchronized long totalBytes() {
            return totalBytes;
        }

        synchronized void clear() {
            deque.clear();
            totalBytes = 0L;
        }
    }

    public static void start(String socketName) {
        start(socketName, null);
    }

    public static void start(String socketName, String dexPath) {
        if (probeHash == null) {
            String parsed = extractProbeHash(dexPath);
            if (parsed == null) {
                parsed = extractProbeHash(String.valueOf(AgentEntry.class.getClassLoader()));
            }
            if (parsed != null) {
                probeHash = parsed;
            }
        }
        if (!STARTED.compareAndSet(false, true)) {
            Log.i(TAG, "Agent already running, reusing existing server");
            return;
        }
        ProbeCircuitBreaker.setOnTripHook(() -> OBSERVER.setAutoSyncEnabled(false));
        NetworkCaptureManager.ensureInstalledAsync();
        Thread serverThread = new Thread(() -> runServer(socketName), "AuiAgentServer");
        serverThread.setDaemon(true);
        serverThread.start();
    }

    /** Extracts the 8-hex content hash from `.../aui_agent_<hash>.dex` for Ping/Pong handshake verification. */
    static String extractProbeHash(String text) {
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

    private static void closeQuietly(LocalSocket sock) {
        if (sock == null) return;
        try {
            sock.shutdownInput();
        } catch (Throwable ignored) {}
        try {
            sock.shutdownOutput();
        } catch (Throwable ignored) {}
        try {
            sock.close();
        } catch (Throwable ignored) {}
    }

    private static void runServer(String socketName) {
        LocalServerSocket server = null;
        try {
            server = new LocalServerSocket(socketName);
            Log.i(TAG, "Listening on localabstract:" + socketName);
            while (true) {
                LocalSocket client = server.accept();
                // Single-client preemption: immediately close superseded socket so old threads & FDs exit cleanly
                LocalSocket prev = ACTIVE_CLIENT.getAndSet(client);
                if (prev != null && prev != client) {
                    closeQuietly(prev);
                }
                Thread clientThread = new Thread(() -> handleClient(client), "AuiAgentClient");
                clientThread.setDaemon(true);
                clientThread.start();
            }
        } catch (Throwable t) {
            Log.e(TAG, "Server stopped unexpectedly", t);
            STARTED.set(false);
        } finally {
            if (server != null) {
                try {
                    server.close();
                } catch (IOException ignored) {}
            }
        }
    }

    private static void handleClient(LocalSocket client) {
        Object writeLock = new Object();
        AtomicBoolean clientOpen = new AtomicBoolean(true);
        AtomicReference<String> pendingPushReason = new AtomicReference<>(null);
        PendingNetQueue pendingNetEvents = new PendingNetQueue(MAX_PENDING_NET_EVENTS, MAX_PENDING_NET_BYTES);
        Object pushSignal = new Object();
        PageChangeObserver.Listener myListener = null;
        NetworkCaptureManager.Listener myNetListener = null;
        DataInputStream in = null;
        OutputStream out = null;
        Thread pushThread = null;

        try {
            ProbeCircuitBreaker.reset();
            NetworkCaptureManager.onClientConnected();
            WindowCollector.resetFastPathVerification();
            in = new DataInputStream(new BufferedInputStream(client.getInputStream(), 16 * 1024));
            final OutputStream clientOut = new BufferedOutputStream(client.getOutputStream(), 16 * 1024);
            out = clientOut;
            WindowCollector.ExposedBaos[] snapBaosRef = new WindowCollector.ExposedBaos[]{
                    new WindowCollector.ExposedBaos(DEFAULT_BAOS_BYTES)
            };
            WindowCollector.ExposedBaos frameBaos = new WindowCollector.ExposedBaos(DEFAULT_BAOS_BYTES);

            // Dedicated daemon push thread so main-thread PageChangeObserver and app network threads never block on socket I/O
            pushThread = new Thread(() -> {
                try {
                    while (clientOpen.get()) {
                        String reason = pendingPushReason.getAndSet(null);
                        byte[] netPayload = pendingNetEvents.poll();
                        if (reason == null && netPayload == null) {
                            synchronized (pushSignal) {
                                if (clientOpen.get()
                                        && pendingPushReason.get() == null
                                        && pendingNetEvents.isEmpty()) {
                                    try {
                                        pushSignal.wait(1000);
                                    } catch (InterruptedException ignored) {}
                                }
                            }
                            continue;
                        }
                        try {
                            if (reason != null) {
                                JSONObject ev = new JSONObject();
                                ev.put("msg", "PageChanged");
                                ev.put("reason", reason);
                                FrameIo.writeJson(clientOut, writeLock, ev.toString());
                            }
                            if (netPayload != null) {
                                synchronized (writeLock) {
                                    FrameIo.writeJsonBytesLocked(clientOut, netPayload, 0, netPayload.length);
                                }
                            }
                        } catch (Throwable ignored) {
                            break;
                        }
                    }
                } finally {
                    FrameIo.releaseThreadLocals();
                }
            }, "AuiAgentPush");
            pushThread.setDaemon(true);
            pushThread.start();

            myListener = reason -> {
                if (!clientOpen.get()) return;
                pendingPushReason.set(reason);
                synchronized (pushSignal) {
                    pushSignal.notifyAll();
                }
            };
            myNetListener = utf8Envelope -> {
                if (!clientOpen.get()) return;
                try {
                    if (pendingNetEvents.offer(utf8Envelope)) {
                        synchronized (pushSignal) {
                            pushSignal.notifyAll();
                        }
                    }
                } catch (Throwable ignored) {}
            };
            boolean listenerRegistered = false;

            while (true) {
                FrameIo.Frame frame = FrameIo.readFrame(in);
                if (frame == null) break;
                if (frame.kind != FrameIo.FRAME_JSON) continue;

                String body = new String(frame.payload, StandardCharsets.UTF_8);
                if (!listenerRegistered && tryNegotiateWireV2Handshake(body, clientOut, writeLock)) {
                    // Stop legacy v1 push thread before handing clientOut exclusively to MuxTransport
                    clientOpen.set(false);
                    synchronized (pushSignal) {
                        pushSignal.notifyAll();
                    }
                    pushThread.interrupt();
                    try {
                        pushThread.join(500);
                    } catch (InterruptedException ignored) {}
                    pushThread = null;
                    WireV2Session.run(in, clientOut, OBSERVER, probeHash);
                    break;
                }
                dispatchRequest(body, clientOut, writeLock, snapBaosRef, frameBaos);
                // Register observers only after replying to the initial handshake frame so push events never race Pong
                if (!listenerRegistered) {
                    listenerRegistered = true;
                    OBSERVER.setListener(myListener);
                    NetworkCaptureManager.setListener(myNetListener);
                }
            }
        } catch (IOException ignored) {
            // Client disconnected normally
        } catch (Throwable t) {
            Log.e(TAG, "Client handler error", t);
        } finally {
            clientOpen.set(false);
            pendingNetEvents.clear();
            if (myListener != null) {
                OBSERVER.clearListener(myListener);
            }
            if (myNetListener != null) {
                NetworkCaptureManager.clearListener(myNetListener);
            }
            synchronized (pushSignal) {
                pushSignal.notifyAll();
            }
            // Wait for pushThread to exit BEFORE closing OutputStream to prevent write/close race
            if (pushThread != null) {
                pushThread.interrupt();
                try {
                    pushThread.join(500);
                } catch (InterruptedException ignored) {}
            }
            if (out != null) {
                try {
                    out.close();
                } catch (Throwable ignored) {}
            }
            if (in != null) {
                try {
                    in.close();
                } catch (Throwable ignored) {}
            }
            closeQuietly(client);
            if (ACTIVE_CLIENT.compareAndSet(client, null)) {
                // Last active desktop disconnected: enter 0-alloc passthrough state until reconnect
                NetworkCaptureManager.onClientDisconnected();
                StreamingNetworkTee.clearPool();
            }
            ScreenCapturer.releasePools();
            FrameIo.releaseThreadLocals();
            PropertyMutator.purgeDeadBaselines();
        }
    }

    /**
     * Handles the initial v1 Ping handshake when the desktop explicitly requests Wire v2 (`"wire_v2":true`).
     * Replies with v1 `Pong { protocol_version: 2, probe_hash }` and returns true so the socket immediately
     * switches to Wire v2 binary multiplexing before any push listeners are registered.
     */
    private static boolean tryNegotiateWireV2Handshake(
            String jsonStr,
            OutputStream out,
            Object writeLock
    ) throws IOException {
        try {
            JSONObject req = new JSONObject(jsonStr);
            if (!"Ping".equals(req.optString("cmd")) || !req.optBoolean("wire_v2", false)) {
                return false;
            }
            JSONObject pong = new JSONObject();
            pong.put("msg", "Pong");
            pong.put("protocol_version", PROTOCOL_VERSION);
            String hash = probeHash;
            if (hash != null && !hash.isEmpty()) {
                pong.put("probe_hash", hash);
            }
            FrameIo.writeJson(out, writeLock, pong.toString());
            return true;
        } catch (IOException io) {
            throw io;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static final byte[] SNAP_PREFIX_TRUE =
            "{\"msg\":\"Snapshot\",\"has_screenshot_frame\":true,\"snapshot\":".getBytes(StandardCharsets.UTF_8);
    private static final byte[] SNAP_PREFIX_FALSE =
            "{\"msg\":\"Snapshot\",\"has_screenshot_frame\":false,\"snapshot\":".getBytes(StandardCharsets.UTF_8);
    private static final int SNAP_PREFIX_MAX = Math.max(SNAP_PREFIX_TRUE.length, SNAP_PREFIX_FALSE.length);

    private static void dispatchRequest(
            String jsonStr,
            OutputStream out,
            Object writeLock,
            WindowCollector.ExposedBaos[] snapBaosRef,
            WindowCollector.ExposedBaos frameBaos
    ) throws IOException {
        try {
            JSONObject req = new JSONObject(jsonStr);
            String cmd = req.optString("cmd");
            switch (cmd) {
                case "Ping": {
                    JSONObject pong = new JSONObject();
                    pong.put("msg", "Pong");
                    pong.put("protocol_version", PROTOCOL_VERSION);
                    String hash = probeHash;
                    if (hash != null && !hash.isEmpty()) {
                        pong.put("probe_hash", hash);
                    }
                    FrameIo.writeJson(out, writeLock, pong.toString());
                    break;
                }
                case "GetSnapshot": {
                    // Do NOT trigger JVMTI IterateThroughHeap STW rescans inside GetSnapshot!
                    boolean includeShot = req.optBoolean("include_screenshot", true);
                    boolean includeProps = req.optBoolean("include_properties", false);
                    long propNodeId = req.optLong("property_node_id", 0L);
                    final WindowCollector.ExposedBaos snapBaos = snapBaosRef[0];
                    final ScreenCapturer.PendingCopy[] pendingHolder = new ScreenCapturer.PendingCopy[1];
                    ScreenCapturer.CapturePlan plan;
                    try {
                        plan = NodeRegistry.runOnMainThread(() -> {
                            WindowCollector.WindowContext ctx = WindowCollector.captureWindowContext();
                            ScreenCapturer.CapturePlan p = includeShot ? ScreenCapturer.preparePlanOnMainThread(ctx) : null;
                            // Kick off non-blocking GPU PixelCopy before serializing the view tree
                            if (p != null) {
                                pendingHolder[0] = ScreenCapturer.startPrimaryCopyOnMainThread(p);
                            }
                            WindowCollector.collectSnapshotBodyToBaos(
                                    ctx, includeProps, propNodeId, snapBaos, SNAP_PREFIX_MAX);
                            return p;
                        }, 5000);
                    } catch (Throwable err) {
                        // Detach snapBaos so any late main-thread task can never corrupt subsequent frames
                        snapBaosRef[0] = new WindowCollector.ExposedBaos(DEFAULT_BAOS_BYTES);
                        throw err;
                    }
                    byte[] shotBytes = plan != null
                            ? ScreenCapturer.executePlanOffMainThread(plan, pendingHolder[0])
                            : null;
                    boolean hasShot = shotBytes != null && shotBytes.length > 0;

                    try {
                        // Prepend envelope prefix directly into reserved leading bytes (zero snapBaos->frameBaos copy)
                        byte[] prefix = hasShot ? SNAP_PREFIX_TRUE : SNAP_PREFIX_FALSE;
                        int start = SNAP_PREFIX_MAX - prefix.length;
                        System.arraycopy(prefix, 0, snapBaos.buffer(), start, prefix.length);
                        snapBaos.write('}');

                        synchronized (writeLock) {
                            FrameIo.writeJsonBytesLocked(out, snapBaos.buffer(), start, snapBaos.length() - start);
                            if (hasShot) {
                                FrameIo.writeFrameLocked(out, FrameIo.FRAME_PNG, shotBytes);
                            }
                        }
                    } finally {
                        snapBaos.shrinkIfOversized(MAX_RETAINED_BAOS_BYTES, DEFAULT_BAOS_BYTES);
                    }
                    break;
                }
                case "GetNodeProperties": {
                    long nodeId = req.getLong("node_id");
                    JSONArray props = NodeRegistry.runOnMainThread(() -> {
                        Object target = NodeRegistry.get(nodeId);
                        if (target == null) return null;
                        return ViewInspector.collectPropertiesForObject(target);
                    }, 3000);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "NodeProperties");
                    resp.put("node_id", nodeId);
                    resp.put("found", props != null);
                    resp.put("properties", props != null ? props : new JSONArray());
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "SetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    JSONObject val = req.getJSONObject("value");
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "PropertyUpdated");
                    try {
                        NodeRegistry.runOnMainThread(() -> {
                            PropertyMutator.applyProperty(nodeId, key, val);
                            OBSERVER.syncSignatureNow();
                            return null;
                        }, 3000);
                        NodeRegistry.awaitNextFrame(50);
                        resp.put("ok", true);
                    } catch (Throwable err) {
                        resp.put("ok", false);
                        resp.put("error", err.getMessage() != null ? err.getMessage() : err.toString());
                    }
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "ResetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetProperty(nodeId, key);
                        OBSERVER.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "ResetDone");
                    resp.put("ok", true);
                    resp.put("restored_count", count);
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "ResetNode": {
                    long nodeId = req.getLong("node_id");
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetNode(nodeId);
                        OBSERVER.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "ResetDone");
                    resp.put("ok", true);
                    resp.put("restored_count", count);
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "ResetAll": {
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetAll();
                        OBSERVER.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "ResetDone");
                    resp.put("ok", true);
                    resp.put("restored_count", count);
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "SetAutoSync": {
                    boolean enabled = req.optBoolean("enabled", true);
                    OBSERVER.setAutoSyncEnabled(enabled);
                    JSONObject ok = new JSONObject();
                    ok.put("msg", "ResetDone");
                    ok.put("ok", true);
                    ok.put("restored_count", 0);
                    FrameIo.writeJson(out, writeLock, ok.toString());
                    break;
                }
                case "SetNetworkCapture": {
                    boolean enabled = req.optBoolean("enabled", true);
                    NetworkCaptureManager.setCapturing(enabled);
                    JSONObject ok = new JSONObject();
                    ok.put("msg", "ResetDone");
                    ok.put("ok", true);
                    ok.put("restored_count", 0);
                    FrameIo.writeJson(out, writeLock, ok.toString());
                    break;
                }
                case "GetNetworkHistory": {
                    NetworkCaptureManager.rescanOkHttpDebouncedAsync();
                    try {
                        NetworkCaptureManager.writeHistoryResponseToBaos(frameBaos);
                        synchronized (writeLock) {
                            FrameIo.writeJsonBytesLocked(out, frameBaos.buffer(), 0, frameBaos.length());
                        }
                    } finally {
                        frameBaos.shrinkIfOversized(MAX_RETAINED_BAOS_BYTES, DEFAULT_BAOS_BYTES);
                    }
                    break;
                }
                case "RescanNetworkClients": {
                    NetworkCaptureManager.rescanOkHttpDebouncedSync();
                    try {
                        NetworkCaptureManager.writeHistoryResponseToBaos(frameBaos);
                        synchronized (writeLock) {
                            FrameIo.writeJsonBytesLocked(out, frameBaos.buffer(), 0, frameBaos.length());
                        }
                    } finally {
                        frameBaos.shrinkIfOversized(MAX_RETAINED_BAOS_BYTES, DEFAULT_BAOS_BYTES);
                    }
                    break;
                }
                case "ClearNetworkHistory": {
                    NetworkCaptureManager.clearHistory();
                    JSONObject ok = new JSONObject();
                    ok.put("msg", "ResetDone");
                    ok.put("ok", true);
                    ok.put("restored_count", 0);
                    FrameIo.writeJson(out, writeLock, ok.toString());
                    break;
                }
                default: {
                    JSONObject err = new JSONObject();
                    err.put("msg", "Error");
                    err.put("message", "Unknown cmd: " + cmd);
                    FrameIo.writeJson(out, writeLock, err.toString());
                }
            }
        } catch (IOException io) {
            throw io;
        } catch (Throwable t) {
            JSONObject err = new JSONObject();
            try {
                err.put("msg", "Error");
                err.put("message", t.getMessage() != null ? t.getMessage() : t.toString());
            } catch (Throwable ignored) {}
            FrameIo.writeJson(out, writeLock, err.toString());
        }
    }
}
