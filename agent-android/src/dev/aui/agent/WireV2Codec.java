package dev.aui.agent;

import java.io.DataInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.HashMap;
import java.util.Map;

/**
 * Zero-dependency AUI Wire v2 framing and primitive binary encoding helpers.
 * Header layout (12 bytes):
 *   [0]     magic    = 0xA2
 *   [1]     flags    = FLAG_COMPRESSED | FLAG_HIGH_PRIO | FLAG_MORE_FRAG | FLAG_DELTA | FLAG_HAS_FOLLOWUP
 *   [2..4]  msg_type = u16 BE
 *   [4..8]  req_id   = u32 BE (0 = unsolicited push event)
 *   [8..12] len      = u32 BE (strictly <= 64 MiB)
 */
public final class WireV2Codec {
    public static final byte WIRE_V2_MAGIC = (byte) 0xA2;
    public static final int WIRE_V2_HEADER_LEN = 12;
    public static final int MUX_BULK_CHUNK_SIZE = 32 * 1024;
    public static final int MAX_FRAME_LEN = 64 * 1024 * 1024;
    public static final int MAX_INFLIGHT_REASSEMBLIES = 64;
    public static final int WIRE_V2_COMPRESS_THRESHOLD = 16 * 1024;

    public static final int FLAG_COMPRESSED = 1 << 0;
    public static final int FLAG_HIGH_PRIO = 1 << 1;
    public static final int FLAG_MORE_FRAG = 1 << 2;
    public static final int FLAG_DELTA = 1 << 3;
    public static final int FLAG_HAS_FOLLOWUP = 1 << 4;

    public static final int MSG_JSON_REQ = 1;
    public static final int MSG_JSON_RESP = 2;
    public static final int MSG_SNAPSHOT_BIN = 3;
    public static final int MSG_DELTA_SNAPSHOT_BIN = 4;
    public static final int MSG_SCREENSHOT_BIN = 5;
    public static final int MSG_PUSH_EVENT = 6;
    public static final int MSG_CANCEL_REQ = 7;
    public static final int MSG_NET_EVENT_BIN = 8;
    public static final int MSG_NET_HISTORY_BIN = 9;
    public static final int MSG_NET_BODY_CHUNK_BIN = 10;
    public static final int MSG_SCREENSHOT_DIRTY_BIN = 11;
    public static final int MSG_FRAME_UNCHANGED = 12;

    private WireV2Codec() {}

    public static final class Frame {
        public final int flags;
        public final int msgType;
        public final int reqId;
        public final byte[] payload;

        public Frame(int flags, int msgType, int reqId, byte[] payload) {
            this.flags = flags;
            this.msgType = msgType;
            this.reqId = reqId;
            this.payload = payload;
        }
    }

    /** Bounded multi-fragment reassembler for inbound Wire v2 messages. */
    public static final class Reassembler {
        private static final class Partial {
            int flags;
            final WindowCollector.ExposedBaos buf;

            Partial(int flags, int initialCap) {
                this.flags = flags;
                this.buf = new WindowCollector.ExposedBaos(Math.max(initialCap, 256));
            }
        }

        private final Map<Long, Partial> partials = new HashMap<>();

        private static long keyOf(int reqId, int msgType) {
            return (((long) reqId) << 16) | (msgType & 0xFFFFL);
        }

        public void discardReq(int reqId) {
            partials.entrySet().removeIf(e -> (int) (e.getKey() >>> 16) == reqId);
        }

        public Frame push(Frame frag) throws IOException {
            long key = keyOf(frag.reqId, frag.msgType);
            boolean more = (frag.flags & FLAG_MORE_FRAG) != 0;
            Partial existing = partials.get(key);
            if (!more && existing == null) {
                return new Frame(frag.flags & ~FLAG_MORE_FRAG, frag.msgType, frag.reqId, frag.payload);
            }
            if (existing != null) {
                long nextLen = (long) existing.buf.length() + frag.payload.length;
                if (nextLen > MAX_FRAME_LEN) {
                    partials.remove(key);
                    throw new IOException("Reassembled Wire v2 frame exceeds 64MB: " + nextLen);
                }
                existing.buf.write(frag.payload, 0, frag.payload.length);
                existing.flags |= (frag.flags & ~FLAG_MORE_FRAG);
                if (more) {
                    return null;
                }
                partials.remove(key);
                byte[] combined = new byte[existing.buf.length()];
                System.arraycopy(existing.buf.buffer(), 0, combined, 0, combined.length);
                return new Frame(existing.flags & ~FLAG_MORE_FRAG, frag.msgType, frag.reqId, combined);
            }
            if (partials.size() >= MAX_INFLIGHT_REASSEMBLIES) {
                throw new IOException("Too many concurrent Wire v2 fragmented streams");
            }
            Partial p = new Partial(frag.flags & ~FLAG_MORE_FRAG, frag.payload.length);
            p.buf.write(frag.payload, 0, frag.payload.length);
            partials.put(key, p);
            return null;
        }
    }

    public static Frame readV2Frame(InputStream in) throws IOException {
        DataInputStream dis = (in instanceof DataInputStream) ? (DataInputStream) in : new DataInputStream(in);
        byte magic;
        try {
            magic = dis.readByte();
        } catch (EOFException eof) {
            return null;
        }
        if (magic != WIRE_V2_MAGIC) {
            throw new IOException("Invalid Wire v2 magic: 0x" + Integer.toHexString(magic & 0xFF));
        }
        int flags = dis.readUnsignedByte();
        int msgType = dis.readUnsignedShort();
        int reqId = dis.readInt();
        int len = dis.readInt();
        if (len < 0 || len > MAX_FRAME_LEN) {
            throw new IOException("Invalid Wire v2 frame length: " + len);
        }
        byte[] payload = len == 0 ? new byte[0] : new byte[len];
        if (len > 0) {
            dis.readFully(payload);
        }
        return new Frame(flags, msgType, reqId, payload);
    }

    public static void writeV2Frame(
            OutputStream out,
            int flags,
            int msgType,
            int reqId,
            byte[] payload,
            int off,
            int len
    ) throws IOException {
        if (len < 0 || len > MAX_FRAME_LEN) {
            throw new IOException("Wire v2 payload length out of range: " + len);
        }
        byte[] hdr = new byte[]{
                WIRE_V2_MAGIC,
                (byte) (flags & 0xFF),
                (byte) ((msgType >>> 8) & 0xFF),
                (byte) (msgType & 0xFF),
                (byte) ((reqId >>> 24) & 0xFF),
                (byte) ((reqId >>> 16) & 0xFF),
                (byte) ((reqId >>> 8) & 0xFF),
                (byte) (reqId & 0xFF),
                (byte) ((len >>> 24) & 0xFF),
                (byte) ((len >>> 16) & 0xFF),
                (byte) ((len >>> 8) & 0xFF),
                (byte) (len & 0xFF)
        };
        out.write(hdr);
        if (len > 0) {
            out.write(payload, off, len);
        }
        out.flush();
    }

    /** Zero-copy Wire v2 frame write directly from a {@link MuxTransport.PayloadSource}. */
    public static void writeV2FrameFromSource(
            OutputStream out,
            int flags,
            int msgType,
            int reqId,
            MuxTransport.PayloadSource source,
            int off,
            int len
    ) throws IOException {
        if (len < 0 || len > MAX_FRAME_LEN) {
            throw new IOException("Wire v2 payload length out of range: " + len);
        }
        byte[] hdr = new byte[]{
                WIRE_V2_MAGIC,
                (byte) (flags & 0xFF),
                (byte) ((msgType >>> 8) & 0xFF),
                (byte) (msgType & 0xFF),
                (byte) ((reqId >>> 24) & 0xFF),
                (byte) ((reqId >>> 16) & 0xFF),
                (byte) ((reqId >>> 8) & 0xFF),
                (byte) (reqId & 0xFF),
                (byte) ((len >>> 24) & 0xFF),
                (byte) ((len >>> 16) & 0xFF),
                (byte) ((len >>> 8) & 0xFF),
                (byte) (len & 0xFF)
        };
        out.write(hdr);
        if (len > 0 && source != null) {
            source.writeRange(out, off, len);
        }
        out.flush();
    }

    public static void writeCancelFrame(OutputStream out, int reqId) throws IOException {
        writeV2Frame(out, FLAG_HIGH_PRIO, MSG_CANCEL_REQ, reqId, new byte[0], 0, 0);
    }

    /** Compresses payload off any writer lock using FrameIo's thread-local Deflater when smaller. */
    public static byte[] compressOffLockIfSmaller(byte[] input, int off, int len, int threshold) {
        if (len < threshold) {
            return null;
        }
        return FrameIo.compressCopyOffLock(input, off, len);
    }

    // ---- Binary encoding helpers matching Rust `wire_v2.rs` bit-for-bit ----

    public static void writeU32BE(WindowCollector.ExposedBaos out, int v) {
        out.write((v >>> 24) & 0xFF);
        out.write((v >>> 16) & 0xFF);
        out.write((v >>> 8) & 0xFF);
        out.write(v & 0xFF);
    }

    public static void writeU64BE(WindowCollector.ExposedBaos out, long v) {
        out.write((int) ((v >>> 56) & 0xFFL));
        out.write((int) ((v >>> 48) & 0xFFL));
        out.write((int) ((v >>> 40) & 0xFFL));
        out.write((int) ((v >>> 32) & 0xFFL));
        out.write((int) ((v >>> 24) & 0xFFL));
        out.write((int) ((v >>> 16) & 0xFFL));
        out.write((int) ((v >>> 8) & 0xFFL));
        out.write((int) (v & 0xFFL));
    }

    public static void writeVarintU32(WindowCollector.ExposedBaos out, int value) {
        int v = value;
        while ((v & ~0x7F) != 0) {
            out.write((v & 0x7F) | 0x80);
            v >>>= 7;
        }
        out.write(v & 0x7F);
    }

    public static void writeVarintU64(WindowCollector.ExposedBaos out, long value) {
        long v = value;
        while ((v & ~0x7FL) != 0L) {
            out.write(((int) v & 0x7F) | 0x80);
            v >>>= 7;
        }
        out.write((int) v & 0x7F);
    }

    public static void writeZigZagI32(WindowCollector.ExposedBaos out, int value) {
        int zz = (value << 1) ^ (value >> 31);
        writeVarintU32(out, zz);
    }
}
