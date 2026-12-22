package dev.aui.agent;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.util.Log;
import android.view.View;

import org.json.JSONObject;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Entry point invoked via JNI from jvmti_loader.c.
 * Hosts an abstract LocalServerSocket so desktop connects over `adb forward` without INTERNET permission.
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
        PageChangeObserver.Listener myListener = null;
        try (LocalSocket sock = client;
             InputStream in = sock.getInputStream();
             OutputStream out = sock.getOutputStream()) {

            myListener = reason -> {
                try {
                    JSONObject ev = new JSONObject();
                    ev.put("msg", "PageChanged");
                    ev.put("reason", reason);
                    FrameIo.writeJson(out, writeLock, ev.toString());
                } catch (Throwable ignored) {}
            };
            OBSERVER.setListener(myListener);

            while (true) {
                FrameIo.Frame frame = FrameIo.readFrame(in);
                if (frame == null) break;
                if (frame.kind != FrameIo.FRAME_JSON) continue;

                String body = new String(frame.payload, StandardCharsets.UTF_8);
                dispatchRequest(body, out, writeLock);
            }
        } catch (IOException ignored) {
            // Client disconnected normally
        } catch (Throwable t) {
            Log.e(TAG, "Client handler error", t);
        } finally {
            if (myListener != null) {
                OBSERVER.clearListener(myListener);
            }
        }
    }

    private static void dispatchRequest(String jsonStr, OutputStream out, Object writeLock) throws IOException {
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
                    boolean includeShot = req.optBoolean("include_screenshot", true);
                    Object[] result = NodeRegistry.runOnMainThread(() -> {
                        JSONObject snap = WindowCollector.collectSnapshot();
                        ScreenCapturer.CapturePlan plan = includeShot
                                ? ScreenCapturer.preparePlanOnMainThread()
                                : null;
                        return new Object[]{snap, plan};
                    }, 5000);
                    JSONObject snap = (JSONObject) result[0];
                    ScreenCapturer.CapturePlan plan = (ScreenCapturer.CapturePlan) result[1];
                    byte[] png = plan != null
                            ? ScreenCapturer.executePlanOffMainThread(plan)
                            : null;

                    JSONObject resp = new JSONObject();
                    resp.put("msg", "Snapshot");
                    resp.put("snapshot", snap);
                    resp.put("has_screenshot_frame", png != null && png.length > 0);
                    synchronized (writeLock) {
                        FrameIo.writeJson(out, writeLock, resp.toString());
                        if (png != null && png.length > 0) {
                            FrameIo.writeFrame(out, writeLock, FrameIo.FRAME_PNG, png);
                        }
                    }
                    break;
                }
                case "SetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    JSONObject val = req.getJSONObject("value");
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "PropertyUpdated");
                    try {
                        JSONObject updatedNode = NodeRegistry.runOnMainThread(() -> {
                            PropertyMutator.applyProperty(nodeId, key, val);
                            OBSERVER.syncSignatureNow();
                            Object target = NodeRegistry.get(nodeId);
                            if (target instanceof View) {
                                return WindowCollector.buildViewNodeJson((View) target, null, 0);
                            }
                            return null;
                        }, 3000);
                        resp.put("ok", true);
                        if (updatedNode != null) resp.put("node", updatedNode);
                    } catch (Throwable err) {
                        resp.put("ok", false);
                        resp.put("error", err.getMessage() != null ? err.getMessage() : err.toString());
                    }
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "ResetNode": {
                    long nodeId = req.getLong("node_id");
                    int count = NodeRegistry.runOnMainThread(() -> PropertyMutator.resetNode(nodeId), 3000);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "ResetDone");
                    resp.put("ok", true);
                    resp.put("restored_count", count);
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                case "ResetAll": {
                    int count = NodeRegistry.runOnMainThread(PropertyMutator::resetAll, 3000);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "ResetDone");
                    resp.put("ok", true);
                    resp.put("restored_count", count);
                    FrameIo.writeJson(out, writeLock, resp.toString());
                    break;
                }
                default: {
                    JSONObject err = new JSONObject();
                    err.put("msg", "Error");
                    err.put("message", "Unknown cmd: " + cmd);
                    FrameIo.writeJson(out, writeLock, err.toString());
                }
            }
        } catch (Throwable t) {
            try {
                JSONObject err = new JSONObject();
                err.put("msg", "Error");
                err.put("message", t.getMessage() != null ? t.getMessage() : t.toString());
                FrameIo.writeJson(out, writeLock, err.toString());
            } catch (Throwable ignored) {}
        }
    }
}
