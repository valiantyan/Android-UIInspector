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
import java.util.concurrent.LinkedBlockingDeque;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Entry point invoked via JNI from jvmti_loader.c.
 * Hosts an abstract LocalServerSocket so desktop connects directly via ADB smart-socket `localabstract:` without INTERNET permission.
 */
public final class AgentEntry {
    private static final String TAG = "AuiAgent";
    private static final AtomicBoolean STARTED = new AtomicBoolean(false);
    private static final PageChangeObserver OBSERVER = new PageChangeObserver();

    private AgentEntry() {}

    public static void start(String socketName) {
        if (!STARTED.compareAndSet(false, true)) {
            Log.i(TAG, "Agent already running, reusing existing server");
            return;
        }
        NetworkCaptureManager.ensureInstalledAsync();
        Thread serverThread = new Thread(() -> runServer(socketName), "AuiAgentServer");
        serverThread.setDaemon(true);
        serverThread.start();
    }

    private static void runServer(String socketName) {
        LocalServerSocket server = null;
        try {
            server = new LocalServerSocket(socketName);
            Log.i(TAG, "Listening on localabstract:" + socketName);
            while (true) {
                LocalSocket client = server.accept();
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
        LinkedBlockingDeque<String> pendingNetEvents = new LinkedBlockingDeque<>(1024);
        Object pushSignal = new Object();
        PageChangeObserver.Listener myListener = null;
        NetworkCaptureManager.Listener myNetListener = null;

        try (LocalSocket sock = client;
             DataInputStream in = new DataInputStream(new BufferedInputStream(sock.getInputStream(), 16 * 1024));
             OutputStream out = new BufferedOutputStream(sock.getOutputStream(), 16 * 1024)) {
            WindowCollector.ExposedBaos snapBaos = new WindowCollector.ExposedBaos(32 * 1024);
            WindowCollector.ExposedBaos frameBaos = new WindowCollector.ExposedBaos(32 * 1024);

            // Dedicated daemon push thread so main-thread PageChangeObserver and app network threads never block on socket I/O
            Thread pushThread = new Thread(() -> {
                while (clientOpen.get()) {
                    String reason = pendingPushReason.getAndSet(null);
                    String netPayload = pendingNetEvents.pollFirst();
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
                            FrameIo.writeJson(out, writeLock, ev.toString());
                        }
                        if (netPayload != null) {
                            FrameIo.writeJson(out, writeLock, netPayload);
                        }
                    } catch (Throwable ignored) {
                        break;
                    }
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
            myNetListener = recordJson -> {
                if (!clientOpen.get()) return;
                try {
                    JSONObject ev = new JSONObject();
                    ev.put("msg", "NetworkEvent");
                    ev.put("record", recordJson);
                    String payload = ev.toString();
                    while (!pendingNetEvents.offerLast(payload)) {
                        pendingNetEvents.pollFirst();
                    }
                    synchronized (pushSignal) {
                        pushSignal.notifyAll();
                    }
                } catch (Throwable ignored) {}
            };
            boolean listenerRegistered = false;

            while (true) {
                FrameIo.Frame frame = FrameIo.readFrame(in);
                if (frame == null) break;
                if (frame.kind != FrameIo.FRAME_JSON) continue;

                String body = new String(frame.payload, StandardCharsets.UTF_8);
                dispatchRequest(body, out, writeLock, snapBaos, frameBaos);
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
            synchronized (pushSignal) {
                pushSignal.notifyAll();
            }
            if (myListener != null) {
                OBSERVER.clearListener(myListener);
            }
            if (myNetListener != null) {
                NetworkCaptureManager.clearListener(myNetListener);
            }
        }
    }

    private static final byte[] SNAP_PREFIX_TRUE =
            "{\"msg\":\"Snapshot\",\"has_screenshot_frame\":true,\"snapshot\":".getBytes(StandardCharsets.UTF_8);
    private static final byte[] SNAP_PREFIX_FALSE =
            "{\"msg\":\"Snapshot\",\"has_screenshot_frame\":false,\"snapshot\":".getBytes(StandardCharsets.UTF_8);

    private static void dispatchRequest(
            String jsonStr,
            OutputStream out,
            Object writeLock,
            WindowCollector.ExposedBaos snapBaos,
            WindowCollector.ExposedBaos frameBaos
    ) throws IOException {
        try {
            JSONObject req = new JSONObject(jsonStr);
            String cmd = req.optString("cmd");
            switch (cmd) {
                case "Ping": {
                    JSONObject pong = new JSONObject();
                    pong.put("msg", "Pong");
                    FrameIo.writeJson(out, writeLock, pong.toString());
                    break;
                }
                case "GetSnapshot": {
                    // Do NOT trigger JVMTI IterateThroughHeap STW rescans inside GetSnapshot!
                    boolean includeShot = req.optBoolean("include_screenshot", true);
                    boolean includeProps = req.optBoolean("include_properties", false);
                    long propNodeId = req.optLong("property_node_id", 0L);
                    final ScreenCapturer.PendingCopy[] pendingHolder = new ScreenCapturer.PendingCopy[1];
                    ScreenCapturer.CapturePlan plan = NodeRegistry.runOnMainThread(() -> {
                        WindowCollector.WindowContext ctx = WindowCollector.captureWindowContext();
                        ScreenCapturer.CapturePlan p = includeShot ? ScreenCapturer.preparePlanOnMainThread(ctx) : null;
                        // Kick off non-blocking GPU PixelCopy before serializing the view tree
                        if (p != null) {
                            pendingHolder[0] = ScreenCapturer.startPrimaryCopyOnMainThread(p);
                        }
                        WindowCollector.collectSnapshotBodyToBaos(ctx, includeProps, propNodeId, snapBaos);
                        return p;
                    }, 5000);
                    byte[] shotBytes = plan != null
                            ? ScreenCapturer.executePlanOffMainThread(plan, pendingHolder[0])
                            : null;
                    boolean hasShot = shotBytes != null && shotBytes.length > 0;

                    frameBaos.reset();
                    byte[] prefix = hasShot ? SNAP_PREFIX_TRUE : SNAP_PREFIX_FALSE;
                    frameBaos.write(prefix);
                    frameBaos.write(snapBaos.buffer(), 0, snapBaos.length());
                    frameBaos.write('}');

                    synchronized (writeLock) {
                        FrameIo.writeJsonBytesLocked(out, frameBaos.buffer(), frameBaos.length());
                        if (hasShot) {
                            FrameIo.writeFrameLocked(out, FrameIo.FRAME_PNG, shotBytes);
                        }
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
                    NetworkCaptureManager.rescanOkHttpIfNoneAsync();
                    NetworkCaptureManager.writeHistoryResponseToBaos(frameBaos);
                    synchronized (writeLock) {
                        FrameIo.writeJsonBytesLocked(out, frameBaos.buffer(), frameBaos.length());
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
