package dev.aui.agent;

import java.io.IOException;
import java.io.OutputStream;
import java.util.ArrayDeque;
import java.util.Iterator;
import java.util.LinkedHashSet;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Full-duplex AUI Wire v2 multiplexed outbound scheduler with:
 * - Zero compression under writer lock (callers compress before enqueue)
 * - Strict Interactive priority over Bulk
 * - Latest-Wins coalescing on tagged Bulk categories (e.g. snapshot/screenshot)
 * - 32 KiB Bulk fragment chunking yielding between chunks to check Interactive queue & cancellations
 * - Explicit CancelReq(reqId) tracking without tearing down the active socket
 */
public final class MuxTransport {
    private static final int MAX_CANCELLED_HISTORY = 256;
    private static final int MAX_BULK_QUEUE_BYTES = 16 * 1024 * 1024;

    public static final String COALESCE_SNAPSHOT_TREE = "snapshot_tree";
    public static final String COALESCE_SCREENSHOT = "screenshot";

    static final class OutboundMsg {
        final int flags;
        final int msgType;
        final int reqId;
        final byte[] payload;
        final String coalesceTag;
        int offset;

        OutboundMsg(int flags, int msgType, int reqId, byte[] payload, String coalesceTag) {
            this.flags = flags;
            this.msgType = msgType;
            this.reqId = reqId;
            this.payload = payload;
            this.coalesceTag = coalesceTag;
            this.offset = 0;
        }
    }

    private final OutputStream out;
    private final Object queueLock = new Object();
    private final ArrayDeque<OutboundMsg> interactiveQueue = new ArrayDeque<>();
    private final ArrayDeque<OutboundMsg> bulkQueue = new ArrayDeque<>();
    private final LinkedHashSet<Integer> cancelledReqIds = new LinkedHashSet<>();
    private final AtomicBoolean open = new AtomicBoolean(true);
    private final Thread writerThread;
    private long bulkQueuedBytes = 0L;
    private boolean writing = false;

    public MuxTransport(OutputStream out, String threadName) {
        this.out = out;
        this.writerThread = new Thread(this::runWriterLoop, threadName);
        this.writerThread.setDaemon(true);
        this.writerThread.start();
    }

    public boolean isOpen() {
        return open.get();
    }

    public boolean isCancelled(int reqId) {
        if (reqId == 0) return false;
        synchronized (queueLock) {
            return cancelledReqIds.contains(reqId);
        }
    }

    /** Marks {@code reqId} cancelled and evicts any queued unsent bulk messages for it. */
    public void markCancelled(int reqId) {
        if (reqId == 0) return;
        synchronized (queueLock) {
            cancelledReqIds.add(reqId);
            while (cancelledReqIds.size() > MAX_CANCELLED_HISTORY) {
                Iterator<Integer> it = cancelledReqIds.iterator();
                if (it.hasNext()) {
                    it.next();
                    it.remove();
                } else {
                    break;
                }
            }
            Iterator<OutboundMsg> it = bulkQueue.iterator();
            while (it.hasNext()) {
                OutboundMsg m = it.next();
                if (m.reqId == reqId && m.offset == 0) {
                    bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - m.payload.length);
                    it.remove();
                }
            }
            queueLock.notifyAll();
        }
    }

    public void enqueueInteractive(int flags, int msgType, int reqId, byte[] payload) {
        if (!open.get() || payload == null) return;
        synchronized (queueLock) {
            if (!open.get()) return;
            interactiveQueue.addLast(new OutboundMsg(
                    flags | WireV2Codec.FLAG_HIGH_PRIO, msgType, reqId, payload, null));
            queueLock.notifyAll();
        }
    }

    /** Enqueues pre-encoded (and optionally pre-compressed) Bulk bytes with Latest-Wins coalescing. */
    public void enqueueBulk(int flags, int msgType, int reqId, byte[] payload, String coalesceTag) {
        if (!open.get() || payload == null) return;
        synchronized (queueLock) {
            if (!open.get()) return;
            if (reqId != 0 && cancelledReqIds.contains(reqId)) {
                return;
            }
            if (coalesceTag != null) {
                Iterator<OutboundMsg> it = bulkQueue.iterator();
                while (it.hasNext()) {
                    OutboundMsg old = it.next();
                    if (coalesceTag.equals(old.coalesceTag) && old.offset == 0) {
                        bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - old.payload.length);
                        it.remove();
                        if (old.reqId != 0 && old.reqId != reqId && !cancelledReqIds.contains(old.reqId)) {
                            interactiveQueue.addLast(new OutboundMsg(
                                    WireV2Codec.FLAG_HIGH_PRIO,
                                    WireV2Codec.MSG_CANCEL_REQ,
                                    old.reqId,
                                    new byte[0],
                                    null));
                        }
                    }
                }
            }
            while (!bulkQueue.isEmpty() && bulkQueuedBytes + payload.length > MAX_BULK_QUEUE_BYTES) {
                OutboundMsg first = bulkQueue.peekFirst();
                if (first != null && first.offset > 0) {
                    // Never evict an already-started fragmented message mid-stream
                    break;
                }
                OutboundMsg evicted = bulkQueue.pollFirst();
                if (evicted != null) {
                    bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - evicted.payload.length);
                }
            }
            bulkQueue.addLast(new OutboundMsg(flags & ~WireV2Codec.FLAG_HIGH_PRIO, msgType, reqId, payload, coalesceTag));
            bulkQueuedBytes += payload.length;
            queueLock.notifyAll();
        }
    }

    private void runWriterLoop() {
        try {
            while (open.get()) {
                OutboundMsg msg;
                boolean isInteractive;
                synchronized (queueLock) {
                    while (open.get() && interactiveQueue.isEmpty() && bulkQueue.isEmpty()) {
                        try {
                            queueLock.wait(500);
                        } catch (InterruptedException ignored) {}
                    }
                    if (!open.get() && interactiveQueue.isEmpty() && bulkQueue.isEmpty()) {
                        break;
                    }
                    if (!interactiveQueue.isEmpty()) {
                        msg = interactiveQueue.pollFirst();
                        isInteractive = true;
                        writing = true;
                    } else if (!bulkQueue.isEmpty()) {
                        msg = bulkQueue.pollFirst();
                        isInteractive = false;
                        writing = true;
                        if (msg != null) {
                            bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - msg.payload.length);
                        }
                    } else {
                        continue;
                    }
                }
                if (msg == null) {
                    synchronized (queueLock) {
                        writing = false;
                    }
                    continue;
                }

                try {
                    if (!isInteractive && msg.reqId != 0 && msg.offset == 0 && isCancelled(msg.reqId)) {
                        continue;
                    }

                    if (isInteractive || msg.payload.length <= WireV2Codec.MUX_BULK_CHUNK_SIZE) {
                        WireV2Codec.writeV2Frame(
                                out, msg.flags, msg.msgType, msg.reqId, msg.payload, 0, msg.payload.length);
                    } else {
                        // Yield after every 32 KiB Bulk fragment so Interactive frames preempt within <= 2.35ms
                        int remaining = msg.payload.length - msg.offset;
                        int chunkLen = Math.min(remaining, WireV2Codec.MUX_BULK_CHUNK_SIZE);
                        boolean more = (msg.offset + chunkLen) < msg.payload.length;
                        int chunkFlags = more
                                ? (msg.flags | WireV2Codec.FLAG_MORE_FRAG)
                                : (msg.flags & ~WireV2Codec.FLAG_MORE_FRAG);
                        WireV2Codec.writeV2Frame(
                                out, chunkFlags, msg.msgType, msg.reqId, msg.payload, msg.offset, chunkLen);
                        if (more) {
                            msg.offset += chunkLen;
                            if (msg.reqId != 0 && isCancelled(msg.reqId)) {
                                // Send a 0-byte CancelReq notification so peer discards partial reassembly cleanly
                                WireV2Codec.writeCancelFrame(out, msg.reqId);
                                continue;
                            }
                            synchronized (queueLock) {
                                if (open.get()) {
                                    bulkQueue.addFirst(msg);
                                    bulkQueuedBytes += msg.payload.length;
                                }
                            }
                        }
                    }
                } finally {
                    synchronized (queueLock) {
                        writing = false;
                        queueLock.notifyAll();
                    }
                }
            }
        } catch (IOException ignored) {
            // Peer disconnected
        } finally {
            open.set(false);
            FrameIo.releaseThreadLocals();
        }
    }

    public void closeAndJoin(long timeoutMs) {
        open.set(false);
        synchronized (queueLock) {
            interactiveQueue.clear();
            bulkQueue.clear();
            bulkQueuedBytes = 0L;
            queueLock.notifyAll();
        }
        writerThread.interrupt();
        try {
            writerThread.join(timeoutMs);
        } catch (InterruptedException ignored) {}
    }

    /** Drains queued frames cleanly before stopping (used by Host-JVM deterministic tests). */
    public void drainAndClose(long timeoutMs) {
        long deadline = System.currentTimeMillis() + timeoutMs;
        synchronized (queueLock) {
            while ((!interactiveQueue.isEmpty() || !bulkQueue.isEmpty() || writing) && open.get()) {
                long rem = deadline - System.currentTimeMillis();
                if (rem <= 0) break;
                try {
                    queueLock.wait(Math.min(rem, 50));
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }
        closeAndJoin(timeoutMs);
    }
}
