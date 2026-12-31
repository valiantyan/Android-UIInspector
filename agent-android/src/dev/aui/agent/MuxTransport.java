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

    /** Zero-copy streaming payload abstraction avoiding multi-megabyte contiguous copies. */
    public interface PayloadSource {
        int length();
        void writeRange(OutputStream out, int off, int len) throws IOException;
    }

    static final class OutboundMsg {
        final int flags;
        final int msgType;
        final int reqId;
        final byte[] payload;
        final PayloadSource source;
        final String coalesceTag;
        int offset;

        OutboundMsg(int flags, int msgType, int reqId, byte[] payload, String coalesceTag) {
            this.flags = flags;
            this.msgType = msgType;
            this.reqId = reqId;
            this.payload = payload;
            this.source = null;
            this.coalesceTag = coalesceTag;
            this.offset = 0;
        }

        OutboundMsg(int flags, int msgType, int reqId, PayloadSource source, String coalesceTag) {
            this.flags = flags;
            this.msgType = msgType;
            this.reqId = reqId;
            this.payload = null;
            this.source = source;
            this.coalesceTag = coalesceTag;
            this.offset = 0;
        }

        int totalLength() {
            return source != null ? source.length() : (payload != null ? payload.length : 0);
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
                    bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - m.totalLength());
                    it.remove();
                }
            }
            queueLock.notifyAll();
        }
    }

    /** Evicts unsent bulk messages carrying {@code coalesceTag} (e.g. when promoting a body fetch). */
    public void evictQueuedBulkByTag(String coalesceTag) {
        if (coalesceTag == null) return;
        synchronized (queueLock) {
            Iterator<OutboundMsg> it = bulkQueue.iterator();
            while (it.hasNext()) {
                OutboundMsg m = it.next();
                if (coalesceTag.equals(m.coalesceTag) && m.offset == 0) {
                    bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - m.totalLength());
                    it.remove();
                }
            }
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

    public void enqueueInteractiveSource(int flags, int msgType, int reqId, PayloadSource source) {
        if (!open.get() || source == null) return;
        synchronized (queueLock) {
            if (!open.get()) return;
            interactiveQueue.addLast(new OutboundMsg(
                    flags | WireV2Codec.FLAG_HIGH_PRIO, msgType, reqId, source, null));
            queueLock.notifyAll();
        }
    }

    /** Enqueues pre-encoded (and optionally pre-compressed) Bulk bytes with Latest-Wins coalescing. */
    public void enqueueBulk(int flags, int msgType, int reqId, byte[] payload, String coalesceTag) {
        if (!open.get() || payload == null) return;
        enqueueBulkMsg(new OutboundMsg(flags & ~WireV2Codec.FLAG_HIGH_PRIO, msgType, reqId, payload, coalesceTag));
    }

    /** Enqueues a zero-copy streaming Bulk payload source with 32 KiB preemption chunking. */
    public void enqueueBulkSource(int flags, int msgType, int reqId, PayloadSource source, String coalesceTag) {
        if (!open.get() || source == null) return;
        enqueueBulkMsg(new OutboundMsg(flags & ~WireV2Codec.FLAG_HIGH_PRIO, msgType, reqId, source, coalesceTag));
    }

    private void enqueueBulkMsg(OutboundMsg msg) {
        int payloadLen = msg.totalLength();
        synchronized (queueLock) {
            if (!open.get()) return;
            if (msg.reqId != 0 && cancelledReqIds.contains(msg.reqId)) {
                return;
            }
            if (msg.coalesceTag != null && !msg.coalesceTag.startsWith("net_chunk:")) {
                Iterator<OutboundMsg> it = bulkQueue.iterator();
                while (it.hasNext()) {
                    OutboundMsg old = it.next();
                    if (msg.coalesceTag.equals(old.coalesceTag) && old.offset == 0) {
                        bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - old.totalLength());
                        it.remove();
                        if (old.reqId != 0 && old.reqId != msg.reqId && !cancelledReqIds.contains(old.reqId)) {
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
            while (!bulkQueue.isEmpty() && bulkQueuedBytes + payloadLen > MAX_BULK_QUEUE_BYTES) {
                OutboundMsg first = bulkQueue.peekFirst();
                if (first != null && first.offset > 0) {
                    // Never evict an already-started fragmented message mid-stream
                    break;
                }
                OutboundMsg evicted = bulkQueue.pollFirst();
                if (evicted != null) {
                    bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - evicted.totalLength());
                }
            }
            bulkQueue.addLast(msg);
            bulkQueuedBytes += payloadLen;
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
                            bulkQueuedBytes = Math.max(0L, bulkQueuedBytes - msg.totalLength());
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

                    int totalLen = msg.totalLength();
                    if (isInteractive && totalLen <= WireV2Codec.MUX_BULK_CHUNK_SIZE) {
                        writeMsgSlice(msg, msg.flags, 0, totalLen);
                    } else if (!isInteractive && totalLen <= WireV2Codec.MUX_BULK_CHUNK_SIZE) {
                        writeMsgSlice(msg, msg.flags, 0, totalLen);
                    } else {
                        // Yield after every 32 KiB fragment so Ping / Interactive frames preempt within <= 2.35ms
                        int remaining = totalLen - msg.offset;
                        int chunkLen = Math.min(remaining, WireV2Codec.MUX_BULK_CHUNK_SIZE);
                        boolean more = (msg.offset + chunkLen) < totalLen;
                        int chunkFlags = more
                                ? (msg.flags | WireV2Codec.FLAG_MORE_FRAG)
                                : (msg.flags & ~WireV2Codec.FLAG_MORE_FRAG);
                        writeMsgSlice(msg, chunkFlags, msg.offset, chunkLen);
                        if (more) {
                            msg.offset += chunkLen;
                            if (msg.reqId != 0 && isCancelled(msg.reqId)) {
                                // Send a 0-byte CancelReq notification so peer discards partial reassembly cleanly
                                WireV2Codec.writeCancelFrame(out, msg.reqId);
                                continue;
                            }
                            synchronized (queueLock) {
                                if (open.get()) {
                                    if (isInteractive) {
                                        interactiveQueue.addLast(msg);
                                    } else {
                                        bulkQueue.addFirst(msg);
                                        bulkQueuedBytes += totalLen;
                                    }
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

    private void writeMsgSlice(OutboundMsg msg, int flags, int off, int len) throws IOException {
        if (msg.source != null) {
            WireV2Codec.writeV2FrameFromSource(out, flags, msg.msgType, msg.reqId, msg.source, off, len);
        } else {
            WireV2Codec.writeV2Frame(out, flags, msg.msgType, msg.reqId, msg.payload, off, len);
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
