package dev.aui.agent;

import android.util.Log;
import android.view.View;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.Iterator;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Full-duplex AUI Wire v2 session loop running inside the target Android process:
 * - Reader thread: reads 12B Wire v2 frames, handles `CancelReq` immediately without closing socket.
 * - Interactive worker (high priority): Ping, GetNodeProperties, SetProperty (with await_frame:false
 *   fast path), SetPropertyAndSync (with dirty-rect PNG support), FetchNetworkBody priority boost,
 *   GetDirtyScreenshot, Reset*, ResetCircuitBreaker, SetAutoSync, SetNetworkCapture, ClearNetworkHistory.
 * - Bulk worker (Latest-Wins for queued GetSnapshot): progressive tree-then-image with 64-bit
 *   FrameUnchanged skip, and per-record streamed `MSG_NET_HISTORY_BIN` (zero giant frame concat).
 * - Network live pushes use zero-copy payload-separated `MSG_NET_EVENT_BIN` + deferred 64 KiB
 *   `MSG_NET_BODY_CHUNK_BIN` for bodies > 256 KiB.
 */
final class WireV2Session {
    private static final String TAG = "AuiAgent";
    private static final byte[] EMPTY_BYTES = new byte[0];

    private static final class WorkItem {
        final int reqId;
        final String cmd;
        final JSONObject req;

        WorkItem(int reqId, String cmd, JSONObject req) {
            this.reqId = reqId;
            this.cmd = cmd;
            this.req = req;
        }
    }

    private WireV2Session() {}

    static void run(
            DataInputStream in,
            OutputStream clientOut,
            PageChangeObserver observer,
            String probeHash
    ) throws IOException {
        AtomicBoolean open = new AtomicBoolean(true);
        MuxTransport mux = new MuxTransport(clientOut, "AuiMuxWriter");
        BinarySnapshotWriter.SessionBaseline baseline = new BinarySnapshotWriter.SessionBaseline();
        ScreenCapturer.SessionFrameState frameState = new ScreenCapturer.SessionFrameState();

        Object interactiveLock = new Object();
        ArrayDeque<WorkItem> interactiveQueue = new ArrayDeque<>();
        Object bulkLock = new Object();
        ArrayDeque<WorkItem> bulkQueue = new ArrayDeque<>();

        PageChangeObserver.Listener pageListener = reason -> {
            if (!open.get()) return;
            try {
                JSONObject ev = new JSONObject();
                ev.put("msg", "PageChanged");
                ev.put("reason", reason);
                byte[] bytes = ev.toString().getBytes(StandardCharsets.UTF_8);
                mux.enqueueInteractive(0, WireV2Codec.MSG_PUSH_EVENT, 0, bytes);
            } catch (Throwable ignored) {}
        };
        NetworkCaptureManager.BinaryListener netBinListener = (record, isDelta) -> {
            if (!open.get() || record == null) return;
            try {
                enqueueNetworkRecordEvent(mux, record, true);
            } catch (OutOfMemoryError oom) {
                ProbeCircuitBreaker.recordOom(oom);
            } catch (Throwable ignored) {}
        };

        Thread interactiveWorker = new Thread(() -> {
            try {
                while (open.get() && mux.isOpen()) {
                    WorkItem item;
                    synchronized (interactiveLock) {
                        while (open.get() && mux.isOpen() && interactiveQueue.isEmpty()) {
                            try {
                                interactiveLock.wait(500);
                            } catch (InterruptedException ignored) {}
                        }
                        if (!open.get() || !mux.isOpen()) break;
                        item = interactiveQueue.pollFirst();
                    }
                    if (item == null || mux.isCancelled(item.reqId)) continue;
                    handleInteractive(item, mux, baseline, frameState, observer, probeHash);
                }
            } finally {
                FrameIo.releaseThreadLocals();
            }
        }, "AuiV2Interactive");
        interactiveWorker.setDaemon(true);
        interactiveWorker.start();

        Thread bulkWorker = new Thread(() -> {
            try {
                while (open.get() && mux.isOpen()) {
                    WorkItem item;
                    synchronized (bulkLock) {
                        while (open.get() && mux.isOpen() && bulkQueue.isEmpty()) {
                            try {
                                bulkLock.wait(500);
                            } catch (InterruptedException ignored) {}
                        }
                        if (!open.get() || !mux.isOpen()) break;
                        item = bulkQueue.pollFirst();
                    }
                    if (item == null || mux.isCancelled(item.reqId)) continue;
                    handleBulk(item, mux, baseline, frameState);
                }
            } finally {
                FrameIo.releaseThreadLocals();
            }
        }, "AuiV2Bulk");
        bulkWorker.setDaemon(true);
        bulkWorker.start();

        observer.setListener(pageListener);
        NetworkCaptureManager.setBinaryListener(netBinListener);

        WireV2Codec.Reassembler reassembler = new WireV2Codec.Reassembler();
        try {
            while (open.get() && mux.isOpen()) {
                WireV2Codec.Frame frag = WireV2Codec.readV2Frame(in);
                if (frag == null) break;
                WireV2Codec.Frame frame = reassembler.push(frag);
                if (frame == null) continue;

                if (frame.msgType == WireV2Codec.MSG_CANCEL_REQ) {
                    reassembler.discardReq(frame.reqId);
                    mux.markCancelled(frame.reqId);
                    evictQueued(interactiveLock, interactiveQueue, frame.reqId);
                    evictQueued(bulkLock, bulkQueue, frame.reqId);
                    continue;
                }
                if (frame.msgType != WireV2Codec.MSG_JSON_REQ) {
                    continue;
                }
                String jsonStr = new String(frame.payload, StandardCharsets.UTF_8);
                JSONObject req;
                String cmd;
                try {
                    req = new JSONObject(jsonStr);
                    cmd = req.optString("cmd");
                } catch (Throwable parseErr) {
                    sendError(mux, frame.reqId, "Invalid JSON request: " + parseErr.getMessage());
                    continue;
                }
                WorkItem item = new WorkItem(frame.reqId, cmd, req);
                if (isBulkCmd(cmd)) {
                    synchronized (bulkLock) {
                        if ("GetSnapshot".equals(cmd)) {
                            Iterator<WorkItem> it = bulkQueue.iterator();
                            while (it.hasNext()) {
                                WorkItem old = it.next();
                                if ("GetSnapshot".equals(old.cmd)) {
                                    it.remove();
                                    mux.markCancelled(old.reqId);
                                    mux.enqueueInteractive(0, WireV2Codec.MSG_CANCEL_REQ, old.reqId, EMPTY_BYTES);
                                }
                            }
                        }
                        bulkQueue.addLast(item);
                        bulkLock.notifyAll();
                    }
                } else {
                    synchronized (interactiveLock) {
                        interactiveQueue.addLast(item);
                        interactiveLock.notifyAll();
                    }
                }
            }
        } finally {
            open.set(false);
            observer.clearListener(pageListener);
            NetworkCaptureManager.clearBinaryListener(netBinListener);
            synchronized (interactiveLock) {
                interactiveQueue.clear();
                interactiveLock.notifyAll();
            }
            synchronized (bulkLock) {
                bulkQueue.clear();
                bulkLock.notifyAll();
            }
            interactiveWorker.interrupt();
            bulkWorker.interrupt();
            try {
                interactiveWorker.join(500);
            } catch (InterruptedException ignored) {}
            try {
                bulkWorker.join(500);
            } catch (InterruptedException ignored) {}
            mux.closeAndJoin(500);
            baseline.clear();
            frameState.reset();
        }
    }

    private static boolean isBulkCmd(String cmd) {
        return "GetSnapshot".equals(cmd)
                || "GetNetworkHistory".equals(cmd)
                || "RescanNetworkClients".equals(cmd);
    }

    private static void evictQueued(Object lock, ArrayDeque<WorkItem> queue, int reqId) {
        synchronized (lock) {
            Iterator<WorkItem> it = queue.iterator();
            while (it.hasNext()) {
                if (it.next().reqId == reqId) {
                    it.remove();
                }
            }
        }
    }

    private static void sendJsonInteractive(MuxTransport mux, int reqId, JSONObject obj) {
        if (mux.isCancelled(reqId)) return;
        byte[] bytes = obj.toString().getBytes(StandardCharsets.UTF_8);
        mux.enqueueInteractive(0, WireV2Codec.MSG_JSON_RESP, reqId, bytes);
    }

    private static void sendError(MuxTransport mux, int reqId, String message) {
        try {
            JSONObject err = new JSONObject();
            err.put("msg", "Error");
            err.put("message", message != null ? message : "Unknown error");
            sendJsonInteractive(mux, reqId, err);
        } catch (Throwable ignored) {}
    }

    /**
     * Pushes a live payload-separated `MSG_NET_EVENT_BIN` frame; bodies > 256 KiB send metadata
     * immediately and trickle body data in 64 KiB `MSG_NET_BODY_CHUNK_BIN` frames on Bulk queue.
     */
    static void enqueueNetworkRecordEvent(MuxTransport mux, BinaryNetFrame.RecordData rec, boolean deferLarge) {
        MuxTransport.PayloadSource eventPayload = BinaryNetFrame.buildRecordPayload(rec, false, deferLarge);
        if (eventPayload.length() <= 4096) {
            mux.enqueueInteractiveSource(0, WireV2Codec.MSG_NET_EVENT_BIN, 0, eventPayload);
        } else {
            mux.enqueueBulkSource(0, WireV2Codec.MSG_NET_EVENT_BIN, 0, eventPayload, null);
        }
        if (deferLarge) {
            if (rec.reqBodyLen() > BinaryNetFrame.DEFERRED_BODY_THRESHOLD) {
                enqueueDeferredBodyChunks(mux, rec.requestId, false, rec.reqBodyUtf8, false);
            }
            if (rec.respBodyLen() > BinaryNetFrame.DEFERRED_BODY_THRESHOLD) {
                enqueueDeferredBodyChunks(mux, rec.requestId, true, rec.respBodyUtf8, false);
            }
        }
    }

    private static void enqueueDeferredBodyChunks(
            MuxTransport mux,
            long requestId,
            boolean isResponse,
            StreamingNetworkTee.ChunkedBytes body,
            boolean highPrio
    ) {
        if (body == null || body.isEmpty()) return;
        int total = body.length();
        String tag = "net_chunk:" + requestId;
        for (int off = 0; off < total; off += BinaryNetFrame.BODY_CHUNK_SIZE) {
            int len = Math.min(BinaryNetFrame.BODY_CHUNK_SIZE, total - off);
            MuxTransport.PayloadSource chunk =
                    BinaryNetFrame.buildBodyChunkPayload(requestId, isResponse, body, off, len);
            if (highPrio) {
                mux.enqueueInteractiveSource(0, WireV2Codec.MSG_NET_BODY_CHUNK_BIN, 0, chunk);
            } else {
                mux.enqueueBulkSource(0, WireV2Codec.MSG_NET_BODY_CHUNK_BIN, 0, chunk, tag);
            }
        }
    }

    private static JSONObject buildSingleNodeJsonOnMainThread(long nodeId) {
        Object target = NodeRegistry.get(nodeId);
        if (!(target instanceof View)) return null;
        try {
            View v = (View) target;
            int[] loc = new int[2];
            v.getLocationOnScreen(loc);
            int w = Math.max(0, Math.round(v.getWidth() * Math.abs(v.getScaleX())));
            int h = Math.max(0, Math.round(v.getHeight() * Math.abs(v.getScaleY())));
            ViewInspector.ClassMeta meta = ViewInspector.classMeta(v.getClass());
            JSONObject bounds = new JSONObject();
            bounds.put("left", loc[0]);
            bounds.put("top", loc[1]);
            bounds.put("right", loc[0] + w);
            bounds.put("bottom", loc[1] + h);
            JSONObject node = new JSONObject();
            node.put("node_id", nodeId);
            node.put("kind", meta.isCustom ? "CustomView" : "XmlView");
            node.put("class_name", meta.className);
            node.put("simple_name", meta.simpleName);
            String resId = ViewInspector.getResourceEntryName(v);
            if (resId != null) node.put("res_id_name", resId);
            node.put("bounds", bounds);
            node.put("visible", v.getVisibility() == View.VISIBLE && v.getAlpha() > 0f && w > 0 && h > 0);
            node.put("properties", new JSONArray());
            node.put("children", new JSONArray());
            return node;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static int[] captureNodeScreenRectOnMainThread(long nodeId) {
        Object target = NodeRegistry.get(nodeId);
        if (!(target instanceof View)) return null;
        View v = (View) target;
        if (!v.isAttachedToWindow()) return null;
        int[] loc = new int[2];
        v.getLocationOnScreen(loc);
        int w = Math.max(1, Math.round(v.getWidth() * Math.abs(v.getScaleX())));
        int h = Math.max(1, Math.round(v.getHeight() * Math.abs(v.getScaleY())));
        return new int[]{loc[0], loc[1], loc[0] + w, loc[1] + h};
    }

    private static int[] unionRect(int[] a, int[] b) {
        if (a == null) return b;
        if (b == null) return a;
        return new int[]{
                Math.min(a[0], b[0]),
                Math.min(a[1], b[1]),
                Math.max(a[2], b[2]),
                Math.max(a[3], b[3])
        };
    }

    private static void handleInteractive(
            WorkItem item,
            MuxTransport mux,
            BinarySnapshotWriter.SessionBaseline baseline,
            ScreenCapturer.SessionFrameState frameState,
            PageChangeObserver observer,
            String probeHash
    ) {
        int reqId = item.reqId;
        JSONObject req = item.req;
        try {
            switch (item.cmd) {
                case "Ping": {
                    JSONObject pong = new JSONObject();
                    pong.put("msg", "Pong");
                    pong.put("protocol_version", AgentEntry.PROTOCOL_VERSION);
                    if (probeHash != null && !probeHash.isEmpty()) {
                        pong.put("probe_hash", probeHash);
                    }
                    sendJsonInteractive(mux, reqId, pong);
                    break;
                }
                case "GetNodeProperties": {
                    long nodeId = req.getLong("node_id");
                    if (mux.isCancelled(reqId)) return;
                    JSONArray props = NodeRegistry.runOnMainThreadHardBudget("GetNodeProperties", () -> {
                        Object target = NodeRegistry.get(nodeId);
                        if (target == null) return null;
                        return ViewInspector.collectPropertiesForObject(target);
                    });
                    if (mux.isCancelled(reqId)) return;
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "NodeProperties");
                    resp.put("node_id", nodeId);
                    resp.put("found", props != null);
                    resp.put("properties", props != null ? props : new JSONArray());
                    sendJsonInteractive(mux, reqId, resp);
                    break;
                }
                case "SetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    JSONObject val = req.getJSONObject("value");
                    boolean awaitFrame = req.optBoolean("await_frame", true);
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "PropertyUpdated");
                    try {
                        final View[] targetViewHolder = new View[1];
                        JSONObject updatedNode = NodeRegistry.runOnMainThreadHardBudget("SetProperty", () -> {
                            Object target = NodeRegistry.get(nodeId);
                            if (target instanceof View) targetViewHolder[0] = (View) target;
                            PropertyMutator.applyProperty(nodeId, key, val);
                            if (awaitFrame) {
                                observer.syncSignatureNow();
                            }
                            return buildSingleNodeJsonOnMainThread(nodeId);
                        }, 300);
                        frameState.invalidateHash();
                        if (awaitFrame) {
                            NodeRegistry.awaitNextFramePostTraversal(targetViewHolder[0], 80);
                        }
                        resp.put("ok", true);
                        if (updatedNode != null) {
                            resp.put("node", updatedNode);
                        }
                    } catch (Throwable err) {
                        resp.put("ok", false);
                        resp.put("error", err.getMessage() != null ? err.getMessage() : err.toString());
                    }
                    sendJsonInteractive(mux, reqId, resp);
                    break;
                }
                case "SetPropertyAndSync": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    JSONObject val = req.getJSONObject("value");
                    boolean includeShot = req.optBoolean("include_screenshot", true);
                    boolean preferDirty = req.optBoolean("prefer_dirty_rect", false);
                    long requestedBaseGen = req.optLong("base_snapshot_gen", 0L);
                    final int[][] preRectHolder = new int[1][];
                    final View[] targetViewHolder = new View[1];
                    try {
                        NodeRegistry.runOnMainThreadHardBudget("SetPropertyAndSync", () -> {
                            Object target = NodeRegistry.get(nodeId);
                            if (target instanceof View) targetViewHolder[0] = (View) target;
                            preRectHolder[0] = captureNodeScreenRectOnMainThread(nodeId);
                            PropertyMutator.applyProperty(nodeId, key, val);
                            observer.syncSignatureNow();
                            return null;
                        }, 300);
                        frameState.invalidateHash();
                        NodeRegistry.awaitNextFramePostTraversal(targetViewHolder[0], 80);
                    } catch (Throwable err) {
                        JSONObject fail = new JSONObject();
                        fail.put("msg", "PropertyUpdated");
                        fail.put("ok", false);
                        fail.put("error", err.getMessage() != null ? err.getMessage() : err.toString());
                        sendJsonInteractive(mux, reqId, fail);
                        return;
                    }
                    if (mux.isCancelled(reqId)) return;
                    collectAndSendSnapshotProgressive(
                            reqId, includeShot, false, nodeId, requestedBaseGen,
                            true, preferDirty, preRectHolder[0], mux, baseline, frameState);
                    break;
                }
                case "GetDirtyScreenshot": {
                    long nodeId = req.optLong("node_id", 0L);
                    boolean awaitFrame = req.optBoolean("await_frame", true);
                    int[] explicitRect = parseOptionalRect(req.optJSONObject("dirty_rect"));
                    handleGetDirtyScreenshot(reqId, nodeId, explicitRect, awaitFrame, mux, frameState);
                    break;
                }
                case "FetchNetworkBody": {
                    long netReqId = req.getLong("request_id");
                    mux.evictQueuedBulkByTag("net_chunk:" + netReqId);
                    BinaryNetFrame.RecordData found = NetworkCaptureManager.findRecordForBinary(netReqId);
                    if (found != null) {
                        if (found.reqBodyLen() > 0) {
                            enqueueDeferredBodyChunks(mux, netReqId, false, found.reqBodyUtf8, true);
                        }
                        if (found.respBodyLen() > 0) {
                            enqueueDeferredBodyChunks(mux, netReqId, true, found.respBodyUtf8, true);
                        }
                    }
                    sendResetDone(mux, reqId, found != null ? 1 : 0);
                    break;
                }
                case "ResetCircuitBreaker": {
                    ProbeCircuitBreaker.reset();
                    observer.setAutoSyncEnabled(true);
                    NetworkCaptureManager.setCapturing(true);
                    sendResetDone(mux, reqId, 1);
                    break;
                }
                case "ResetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    final View[] targetViewHolder = new View[1];
                    int count = NodeRegistry.runOnMainThreadHardBudget("ResetProperty", () -> {
                        Object target = NodeRegistry.get(nodeId);
                        if (target instanceof View) targetViewHolder[0] = (View) target;
                        int n = PropertyMutator.resetProperty(nodeId, key);
                        observer.syncSignatureNow();
                        return n;
                    }, 300);
                    frameState.invalidateHash();
                    NodeRegistry.awaitNextFramePostTraversal(targetViewHolder[0], 80);
                    sendResetDone(mux, reqId, count);
                    break;
                }
                case "ResetNode": {
                    long nodeId = req.getLong("node_id");
                    final View[] targetViewHolder = new View[1];
                    int count = NodeRegistry.runOnMainThreadHardBudget("ResetNode", () -> {
                        Object target = NodeRegistry.get(nodeId);
                        if (target instanceof View) targetViewHolder[0] = (View) target;
                        int n = PropertyMutator.resetNode(nodeId);
                        observer.syncSignatureNow();
                        return n;
                    }, 300);
                    frameState.invalidateHash();
                    NodeRegistry.awaitNextFramePostTraversal(targetViewHolder[0], 80);
                    sendResetDone(mux, reqId, count);
                    break;
                }
                case "ResetAll": {
                    int count = NodeRegistry.runOnMainThreadHardBudget("ResetAll", () -> {
                        int n = PropertyMutator.resetAll();
                        observer.syncSignatureNow();
                        return n;
                    }, 300);
                    frameState.invalidateHash();
                    NodeRegistry.awaitNextFramePostTraversal(null, 80);
                    sendResetDone(mux, reqId, count);
                    break;
                }
                case "SetAutoSync": {
                    observer.setAutoSyncEnabled(req.optBoolean("enabled", true));
                    sendResetDone(mux, reqId, 0);
                    break;
                }
                case "SetNetworkCapture": {
                    NetworkCaptureManager.setCapturing(req.optBoolean("enabled", true));
                    sendResetDone(mux, reqId, 0);
                    break;
                }
                case "ClearNetworkHistory": {
                    NetworkCaptureManager.clearHistory();
                    sendResetDone(mux, reqId, 0);
                    break;
                }
                default: {
                    sendError(mux, reqId, "Unknown cmd: " + item.cmd);
                    break;
                }
            }
        } catch (OutOfMemoryError oom) {
            ProbeCircuitBreaker.recordOom(oom);
            sendError(mux, reqId, "Probe OOM circuit-broken");
        } catch (Throwable t) {
            Log.w(TAG, "Wire v2 interactive error on " + item.cmd, t);
            sendError(mux, reqId, t.getMessage() != null ? t.getMessage() : t.toString());
        }
    }

    private static int[] parseOptionalRect(JSONObject obj) {
        if (obj == null) return null;
        if (!obj.has("left") || !obj.has("top") || !obj.has("right") || !obj.has("bottom")) {
            return null;
        }
        return new int[]{
                obj.optInt("left"),
                obj.optInt("top"),
                obj.optInt("right"),
                obj.optInt("bottom")
        };
    }

    private static void handleGetDirtyScreenshot(
            int reqId,
            long nodeId,
            int[] explicitRect,
            boolean awaitFrame,
            MuxTransport mux,
            ScreenCapturer.SessionFrameState frameState
    ) throws Exception {
        if (awaitFrame) {
            Object target = nodeId != 0L ? NodeRegistry.get(nodeId) : null;
            NodeRegistry.awaitNextFramePostTraversal(target instanceof View ? (View) target : null, 80);
        }
        final ScreenCapturer.DirtyRectPlan[] dirtyHolder = new ScreenCapturer.DirtyRectPlan[1];
        final ScreenCapturer.CapturePlan[] fullPlanHolder = new ScreenCapturer.CapturePlan[1];
        final ScreenCapturer.PendingCopy[] pendingFullHolder = new ScreenCapturer.PendingCopy[1];
        NodeRegistry.runOnMainThreadHardBudget("GetDirtyScreenshot", () -> {
            WindowCollector.WindowContext ctx = WindowCollector.captureWindowContext();
            ScreenCapturer.CapturePlan plan = ScreenCapturer.preparePlanOnMainThread(ctx);
            int[] rect = explicitRect != null
                    ? explicitRect
                    : (nodeId != 0L ? captureNodeScreenRectOnMainThread(nodeId) : null);
            if (rect != null) {
                dirtyHolder[0] = ScreenCapturer.prepareDirtyRectPlanOnMainThread(
                        plan, rect[0], rect[1], rect[2], rect[3]);
            }
            if (dirtyHolder[0] == null) {
                fullPlanHolder[0] = plan;
                pendingFullHolder[0] = ScreenCapturer.startPrimaryCopyOnMainThread(plan);
            }
            return null;
        });

        if (mux.isCancelled(reqId)) return;
        if (dirtyHolder[0] != null) {
            ScreenCapturer.CaptureResult dirty =
                    ScreenCapturer.captureDirtyRectOffMainThread(dirtyHolder[0], frameState);
            if (dirty != null && dirty.isDirtyRect) {
                mux.enqueueInteractive(0, WireV2Codec.MSG_SCREENSHOT_DIRTY_BIN, reqId, dirty.payload);
                return;
            }
        }
        if (fullPlanHolder[0] != null) {
            ScreenCapturer.CaptureResult full = ScreenCapturer.executePlanOffMainThreadWithHash(
                    fullPlanHolder[0], pendingFullHolder[0], frameState);
            if (mux.isCancelled(reqId)) return;
            if (full != null && full.unchanged) {
                mux.enqueueInteractive(0, WireV2Codec.MSG_FRAME_UNCHANGED, reqId, EMPTY_BYTES);
            } else {
                byte[] bytes = full != null && full.payload != null ? full.payload : EMPTY_BYTES;
                mux.enqueueBulk(0, WireV2Codec.MSG_SCREENSHOT_BIN, reqId, bytes, MuxTransport.COALESCE_SCREENSHOT);
            }
        } else {
            mux.enqueueInteractive(0, WireV2Codec.MSG_SCREENSHOT_BIN, reqId, EMPTY_BYTES);
        }
    }

    private static void sendResetDone(MuxTransport mux, int reqId, int count) throws Exception {
        JSONObject resp = new JSONObject();
        resp.put("msg", "ResetDone");
        resp.put("ok", true);
        resp.put("restored_count", count);
        sendJsonInteractive(mux, reqId, resp);
    }

    private static void handleBulk(
            WorkItem item,
            MuxTransport mux,
            BinarySnapshotWriter.SessionBaseline baseline,
            ScreenCapturer.SessionFrameState frameState
    ) {
        int reqId = item.reqId;
        JSONObject req = item.req;
        try {
            switch (item.cmd) {
                case "GetSnapshot": {
                    boolean includeShot = req.optBoolean("include_screenshot", true);
                    boolean includeProps = req.optBoolean("include_properties", false);
                    long propNodeId = req.optLong("property_node_id", 0L);
                    long requestedBaseGen = req.optLong("base_snapshot_gen", 0L);
                    collectAndSendSnapshotProgressive(
                            reqId, includeShot, includeProps, propNodeId, requestedBaseGen,
                            false, false, null, mux, baseline, frameState);
                    break;
                }
                case "GetNetworkHistory": {
                    NetworkCaptureManager.rescanOkHttpDebouncedAsync();
                    streamNetworkHistoryBinary(reqId, mux);
                    break;
                }
                case "RescanNetworkClients": {
                    NetworkCaptureManager.rescanOkHttpDebouncedSync();
                    streamNetworkHistoryBinary(reqId, mux);
                    break;
                }
                default: {
                    sendError(mux, reqId, "Unknown bulk cmd: " + item.cmd);
                    break;
                }
            }
        } catch (OutOfMemoryError oom) {
            ProbeCircuitBreaker.recordOom(oom);
            sendError(mux, reqId, "Probe OOM circuit-broken");
        } catch (Throwable t) {
            Log.w(TAG, "Wire v2 bulk error on " + item.cmd, t);
            sendError(mux, reqId, t.getMessage() != null ? t.getMessage() : t.toString());
        }
    }

    /**
     * Streams buffered network history ONE RECORD PER FRAME via `MSG_NET_HISTORY_BIN` (zero giant
     * frame concatenation), deferring bodies > 256 KiB to 64 KiB low-prio chunks.
     */
    private static void streamNetworkHistoryBinary(int reqId, MuxTransport mux) {
        List<BinaryNetFrame.RecordData> records = NetworkCaptureManager.snapshotHistoryForBinary();
        int sent = 0;
        for (int i = 0; i < records.size(); i++) {
            if (mux.isCancelled(reqId)) return;
            BinaryNetFrame.RecordData rec = records.get(i);
            MuxTransport.PayloadSource payload = BinaryNetFrame.buildRecordPayload(rec, true, true);
            mux.enqueueBulkSource(
                    WireV2Codec.FLAG_HAS_FOLLOWUP,
                    WireV2Codec.MSG_NET_HISTORY_BIN,
                    reqId,
                    payload,
                    null);
            sent++;
        }
        if (mux.isCancelled(reqId)) return;
        byte[] endPayload = BinaryNetFrame.encodeHistoryEndPayload(
                NetworkCaptureManager.isCapturing(),
                NetworkCaptureManager.getHookedOkHttpCount(),
                sent);
        mux.enqueueBulk(0, WireV2Codec.MSG_NET_HISTORY_BIN, reqId, endPayload, null);

        // Trickle deferred > 256 KiB bodies after the history list is already visible on desktop
        for (int i = 0; i < records.size(); i++) {
            BinaryNetFrame.RecordData rec = records.get(i);
            if (rec.reqBodyLen() > BinaryNetFrame.DEFERRED_BODY_THRESHOLD) {
                enqueueDeferredBodyChunks(mux, rec.requestId, false, rec.reqBodyUtf8, false);
            }
            if (rec.respBodyLen() > BinaryNetFrame.DEFERRED_BODY_THRESHOLD) {
                enqueueDeferredBodyChunks(mux, rec.requestId, true, rec.respBodyUtf8, false);
            }
        }
    }

    private static void collectAndSendSnapshotProgressive(
            int reqId,
            boolean includeShot,
            boolean includeProps,
            long propNodeId,
            long requestedBaseGen,
            boolean highPrioTree,
            boolean preferDirtyRect,
            int[] preMutationRect,
            MuxTransport mux,
            BinarySnapshotWriter.SessionBaseline baseline,
            ScreenCapturer.SessionFrameState frameState
    ) throws Exception {
        if (mux.isCancelled(reqId)) return;
        final ScreenCapturer.PendingCopy[] pendingHolder = new ScreenCapturer.PendingCopy[1];
        final ScreenCapturer.CapturePlan[] planHolder = new ScreenCapturer.CapturePlan[1];
        final ScreenCapturer.DirtyRectPlan[] dirtyHolder = new ScreenCapturer.DirtyRectPlan[1];

        BinarySnapshotWriter.FlatTree tree = NodeRegistry.runOnMainThreadHardBudget("GetSnapshot", () -> {
            WindowCollector.WindowContext ctx = WindowCollector.captureWindowContext();
            ScreenCapturer.CapturePlan p = includeShot ? ScreenCapturer.preparePlanOnMainThread(ctx) : null;
            if (p != null) {
                if (preferDirtyRect && propNodeId != 0L) {
                    int[] postRect = captureNodeScreenRectOnMainThread(propNodeId);
                    int[] dirtyBox = unionRect(preMutationRect, postRect);
                    if (dirtyBox != null) {
                        dirtyHolder[0] = ScreenCapturer.prepareDirtyRectPlanOnMainThread(
                                p, dirtyBox[0], dirtyBox[1], dirtyBox[2], dirtyBox[3]);
                    }
                }
                if (dirtyHolder[0] == null) {
                    pendingHolder[0] = ScreenCapturer.startPrimaryCopyOnMainThread(p);
                }
                planHolder[0] = p;
            }
            return FlatTreeCollector.collectLiveTree(ctx, includeProps, propNodeId);
        });

        if (mux.isCancelled(reqId)) return;

        ScreenCapturer.CapturePlan plan = planHolder[0];
        boolean hasFollowup = plan != null;
        BinarySnapshotWriter.EncodedResult encoded =
                BinarySnapshotWriter.encodeWithBaseline(tree, baseline, requestedBaseGen, hasFollowup);
        int msgType = encoded.isDelta
                ? WireV2Codec.MSG_DELTA_SNAPSHOT_BIN
                : WireV2Codec.MSG_SNAPSHOT_BIN;
        int flags = (encoded.isDelta ? WireV2Codec.FLAG_DELTA : 0)
                | (hasFollowup ? WireV2Codec.FLAG_HAS_FOLLOWUP : 0);

        if (highPrioTree) {
            mux.enqueueInteractive(flags, msgType, reqId, encoded.bytes);
        } else {
            mux.enqueueBulk(flags, msgType, reqId, encoded.bytes, null);
        }

        if (hasFollowup) {
            if (dirtyHolder[0] != null) {
                ScreenCapturer.CaptureResult dirty =
                        ScreenCapturer.captureDirtyRectOffMainThread(dirtyHolder[0], frameState);
                if (mux.isCancelled(reqId)) return;
                if (dirty != null && dirty.isDirtyRect) {
                    mux.enqueueInteractive(0, WireV2Codec.MSG_SCREENSHOT_DIRTY_BIN, reqId, dirty.payload);
                    return;
                }
                // Fall back to full capture if dirty PixelCopy failed
            }
            ScreenCapturer.CaptureResult res =
                    ScreenCapturer.executePlanOffMainThreadWithHash(plan, pendingHolder[0], frameState);
            if (mux.isCancelled(reqId)) return;
            if (res != null && res.unchanged) {
                mux.enqueueBulk(0, WireV2Codec.MSG_FRAME_UNCHANGED, reqId, EMPTY_BYTES, null);
            } else {
                byte[] payload = (res != null && res.payload != null) ? res.payload : EMPTY_BYTES;
                mux.enqueueBulk(0, WireV2Codec.MSG_SCREENSHOT_BIN, reqId, payload, MuxTransport.COALESCE_SCREENSHOT);
            }
        }
    }
}
