package dev.aui.agent;

import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.Arrays;
import java.util.Iterator;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Full-duplex AUI Wire v2 session loop running inside the target Android process.
 * Architecture:
 * - Reader thread (caller thread): reads 12B Wire v2 frames, handles `CancelReq` immediately
 *   without closing the socket, and routes JSON requests to dedicated Interactive or Bulk workers.
 * - Interactive worker (high priority): Ping, GetNodeProperties, SetProperty, SetPropertyAndSync,
 *   Reset*, SetAutoSync, SetNetworkCapture, ClearNetworkHistory.
 * - Bulk worker (Latest-Wins for queued GetSnapshot): GetSnapshot (progressive tree-then-image),
 *   GetNetworkHistory / RescanNetworkClients (off-lock Zlib compression before enqueue).
 * - MuxTransport writer thread: drains Interactive before Bulk, chunking Bulk into 32 KiB slices.
 */
final class WireV2Session {
    private static final String TAG = "AuiAgent";
    private static final int MAX_RETAINED_BAOS_BYTES = 2 * 1024 * 1024;
    private static final int DEFAULT_BAOS_BYTES = 32 * 1024;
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
        NetworkCaptureManager.Listener netListener = utf8Envelope -> {
            if (!open.get() || utf8Envelope == null || utf8Envelope.length == 0) return;
            try {
                byte[] compressed = WireV2Codec.compressOffLockIfSmaller(
                        utf8Envelope, 0, utf8Envelope.length, WireV2Codec.WIRE_V2_COMPRESS_THRESHOLD);
                if (compressed != null) {
                    mux.enqueueBulk(WireV2Codec.FLAG_COMPRESSED, WireV2Codec.MSG_PUSH_EVENT, 0, compressed, null);
                } else {
                    mux.enqueueBulk(0, WireV2Codec.MSG_PUSH_EVENT, 0, utf8Envelope, null);
                }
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
                    handleInteractive(item, mux, baseline, observer, probeHash);
                }
            } finally {
                FrameIo.releaseThreadLocals();
            }
        }, "AuiV2Interactive");
        interactiveWorker.setDaemon(true);
        interactiveWorker.start();

        Thread bulkWorker = new Thread(() -> {
            WindowCollector.ExposedBaos netBaos = new WindowCollector.ExposedBaos(DEFAULT_BAOS_BYTES);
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
                    handleBulk(item, mux, baseline, netBaos);
                }
            } finally {
                FrameIo.releaseThreadLocals();
            }
        }, "AuiV2Bulk");
        bulkWorker.setDaemon(true);
        bulkWorker.start();

        observer.setListener(pageListener);
        NetworkCaptureManager.setListener(netListener);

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
                            // Latest-Wins coalescing for queued GetSnapshot before encoding/baseline mutation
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
            NetworkCaptureManager.clearListener(netListener);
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

    private static void handleInteractive(
            WorkItem item,
            MuxTransport mux,
            BinarySnapshotWriter.SessionBaseline baseline,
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
                    JSONArray props = NodeRegistry.runOnMainThread(() -> {
                        Object target = NodeRegistry.get(nodeId);
                        if (target == null) return null;
                        return ViewInspector.collectPropertiesForObject(target);
                    }, 3000);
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
                    JSONObject resp = new JSONObject();
                    resp.put("msg", "PropertyUpdated");
                    try {
                        NodeRegistry.runOnMainThread(() -> {
                            PropertyMutator.applyProperty(nodeId, key, val);
                            observer.syncSignatureNow();
                            return null;
                        }, 3000);
                        NodeRegistry.awaitNextFrame(50);
                        resp.put("ok", true);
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
                    long requestedBaseGen = req.optLong("base_snapshot_gen", 0L);
                    try {
                        NodeRegistry.runOnMainThread(() -> {
                            PropertyMutator.applyProperty(nodeId, key, val);
                            observer.syncSignatureNow();
                            return null;
                        }, 3000);
                        NodeRegistry.awaitNextFrame(50);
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
                            reqId, includeShot, false, nodeId, requestedBaseGen, true, mux, baseline);
                    break;
                }
                case "ResetProperty": {
                    long nodeId = req.getLong("node_id");
                    String key = req.getString("key");
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetProperty(nodeId, key);
                        observer.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
                    sendResetDone(mux, reqId, count);
                    break;
                }
                case "ResetNode": {
                    long nodeId = req.getLong("node_id");
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetNode(nodeId);
                        observer.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
                    sendResetDone(mux, reqId, count);
                    break;
                }
                case "ResetAll": {
                    int count = NodeRegistry.runOnMainThread(() -> {
                        int n = PropertyMutator.resetAll();
                        observer.syncSignatureNow();
                        return n;
                    }, 3000);
                    NodeRegistry.awaitNextFrame(50);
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
        } catch (Throwable t) {
            Log.w(TAG, "Wire v2 interactive error on " + item.cmd, t);
            sendError(mux, reqId, t.getMessage() != null ? t.getMessage() : t.toString());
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
            WindowCollector.ExposedBaos netBaos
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
                            reqId, includeShot, includeProps, propNodeId, requestedBaseGen, false, mux, baseline);
                    break;
                }
                case "GetNetworkHistory": {
                    NetworkCaptureManager.rescanOkHttpDebouncedAsync();
                    sendNetworkHistoryOffLock(reqId, mux, netBaos);
                    break;
                }
                case "RescanNetworkClients": {
                    NetworkCaptureManager.rescanOkHttpDebouncedSync();
                    sendNetworkHistoryOffLock(reqId, mux, netBaos);
                    break;
                }
                default: {
                    sendError(mux, reqId, "Unknown bulk cmd: " + item.cmd);
                    break;
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "Wire v2 bulk error on " + item.cmd, t);
            sendError(mux, reqId, t.getMessage() != null ? t.getMessage() : t.toString());
        }
    }

    /**
     * Progressive tree-then-image delivery:
     * 1. Main thread captures WindowContext, kicks off async GPU PixelCopy, collects FlatTree.
     * 2. Off main thread: immediately encodes uncompressed binary/delta tree & enqueues to MuxTransport.
     * 3. Off main thread: awaits PixelCopy completion + JPEG/PNG encode and enqueues `MSG_SCREENSHOT_BIN`
     *    as a 32 KiB chunked Bulk frame (yielding to interactive queries mid-transfer).
     */
    private static void collectAndSendSnapshotProgressive(
            int reqId,
            boolean includeShot,
            boolean includeProps,
            long propNodeId,
            long requestedBaseGen,
            boolean highPrioTree,
            MuxTransport mux,
            BinarySnapshotWriter.SessionBaseline baseline
    ) throws Exception {
        if (mux.isCancelled(reqId)) return;
        final ScreenCapturer.PendingCopy[] pendingHolder = new ScreenCapturer.PendingCopy[1];
        final ScreenCapturer.CapturePlan[] planHolder = new ScreenCapturer.CapturePlan[1];
        BinarySnapshotWriter.FlatTree tree = NodeRegistry.runOnMainThread(() -> {
            WindowCollector.WindowContext ctx = WindowCollector.captureWindowContext();
            ScreenCapturer.CapturePlan p = includeShot ? ScreenCapturer.preparePlanOnMainThread(ctx) : null;
            if (p != null) {
                pendingHolder[0] = ScreenCapturer.startPrimaryCopyOnMainThread(p);
                planHolder[0] = p;
            }
            return FlatTreeCollector.collectLiveTree(ctx, includeProps, propNodeId);
        }, 5000);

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

        // Tree arrives immediately (~4-6ms) while PixelCopy + JPEG encoding proceeds asynchronously
        if (highPrioTree) {
            mux.enqueueInteractive(flags, msgType, reqId, encoded.bytes);
        } else {
            mux.enqueueBulk(flags, msgType, reqId, encoded.bytes, null);
        }

        if (hasFollowup) {
            byte[] shotBytes = ScreenCapturer.executePlanOffMainThread(plan, pendingHolder[0]);
            if (mux.isCancelled(reqId)) return;
            byte[] payload = shotBytes != null ? shotBytes : EMPTY_BYTES;
            mux.enqueueBulk(0, WireV2Codec.MSG_SCREENSHOT_BIN, reqId, payload, MuxTransport.COALESCE_SCREENSHOT);
        }
    }

    private static void sendNetworkHistoryOffLock(
            int reqId,
            MuxTransport mux,
            WindowCollector.ExposedBaos netBaos
    ) {
        try {
            NetworkCaptureManager.writeHistoryResponseToBaos(netBaos);
            if (mux.isCancelled(reqId)) return;
            int len = netBaos.length();
            byte[] compressed = WireV2Codec.compressOffLockIfSmaller(
                    netBaos.buffer(), 0, len, WireV2Codec.WIRE_V2_COMPRESS_THRESHOLD);
            if (compressed != null) {
                mux.enqueueBulk(WireV2Codec.FLAG_COMPRESSED, WireV2Codec.MSG_JSON_RESP, reqId, compressed, null);
            } else {
                byte[] copy = Arrays.copyOf(netBaos.buffer(), len);
                mux.enqueueBulk(0, WireV2Codec.MSG_JSON_RESP, reqId, copy, null);
            }
        } finally {
            netBaos.shrinkIfOversized(MAX_RETAINED_BAOS_BYTES, DEFAULT_BAOS_BYTES);
        }
    }
}
