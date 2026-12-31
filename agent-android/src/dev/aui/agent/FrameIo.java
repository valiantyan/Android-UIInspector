package dev.aui.agent;

import java.io.DataInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.zip.Deflater;

public final class FrameIo {
    public static final byte FRAME_JSON = 1;
    public static final byte FRAME_PNG = 2;
    public static final byte FRAME_JSON_ZLIB = 3;
    private static final int MAX_FRAME_LEN = 64 * 1024 * 1024;
    private static final int COMPRESS_THRESHOLD = 1024;

    public static final class Frame {
        public final byte kind;
        public final byte[] payload;

        public Frame(byte kind, byte[] payload) {
            this.kind = kind;
            this.payload = payload;
        }
    }

    private static final int MAX_RETAINED_COMPRESS_BUF = 4 * 1024 * 1024;
    private static final ThreadLocal<byte[]> COMPRESS_BUF = new ThreadLocal<>();
    private static final ThreadLocal<Deflater> DEFLATER = new ThreadLocal<>();
    private static final ThreadLocal<Integer> lastCompressedLen = new ThreadLocal<>();

    private FrameIo() {}

    public static Frame readFrame(InputStream in) throws IOException {
        DataInputStream dis = (in instanceof DataInputStream) ? (DataInputStream) in : new DataInputStream(in);
        byte kind;
        try {
            kind = dis.readByte();
        } catch (EOFException eof) {
            return null;
        }
        int len = dis.readInt();
        if (len < 0 || len > MAX_FRAME_LEN) {
            throw new IOException("Invalid frame length: " + len);
        }
        byte[] payload = new byte[len];
        dis.readFully(payload);
        return new Frame(kind, payload);
    }

    /** Caller must hold writeLock. Writes 5-byte header + payload slice without copying. */
    public static void writeFrameLocked(OutputStream out, byte kind, byte[] payload, int off, int len) throws IOException {
        byte[] header = new byte[]{
                kind,
                (byte) ((len >>> 24) & 0xFF),
                (byte) ((len >>> 16) & 0xFF),
                (byte) ((len >>> 8) & 0xFF),
                (byte) (len & 0xFF)
        };
        out.write(header);
        if (len > 0) {
            out.write(payload, off, len);
        }
        out.flush();
    }

    /** Caller must hold writeLock. Writes 5-byte header + payload prefix without copying. */
    public static void writeFrameLocked(OutputStream out, byte kind, byte[] payload, int len) throws IOException {
        writeFrameLocked(out, kind, payload, 0, len);
    }

    public static void writeFrameLocked(OutputStream out, byte kind, byte[] payload) throws IOException {
        writeFrameLocked(out, kind, payload, 0, payload.length);
    }

    public static void writeFrame(OutputStream out, Object writeLock, byte kind, byte[] payload) throws IOException {
        synchronized (writeLock) {
            writeFrameLocked(out, kind, payload, 0, payload.length);
        }
    }

    /** Caller must hold writeLock. Compresses JSON payloads >= 1KB using fast zlib when smaller. */
    public static void writeJsonBytesLocked(OutputStream out, byte[] utf8, int len) throws IOException {
        writeJsonBytesLocked(out, utf8, 0, len);
    }

    /** Caller must hold writeLock. Compresses JSON payload slice >= 1KB using fast zlib when smaller. */
    public static void writeJsonBytesLocked(OutputStream out, byte[] utf8, int off, int len) throws IOException {
        if (len >= COMPRESS_THRESHOLD) {
            byte[] comp = tryCompressFast(utf8, off, len);
            if (comp != null) {
                Integer boxedLen = lastCompressedLen.get();
                int compLen = boxedLen != null ? boxedLen : 0;
                if (compLen > 0 && compLen < len) {
                    writeFrameLocked(out, FRAME_JSON_ZLIB, comp, 0, compLen);
                    return;
                }
            }
        }
        writeFrameLocked(out, FRAME_JSON, utf8, off, len);
    }

    /** Releases native Deflater z_stream and scratch buffers bound to the current thread. */
    public static void releaseThreadLocals() {
        Deflater deflater = DEFLATER.get();
        if (deflater != null) {
            DEFLATER.remove();
            try {
                deflater.end();
            } catch (Throwable ignored) {}
        }
        COMPRESS_BUF.remove();
        lastCompressedLen.remove();
    }

    /** Compresses payload slice off any lock and returns an owned compressed copy if strictly smaller. */
    static byte[] compressCopyOffLock(byte[] input, int off, int inputLen) {
        byte[] comp = tryCompressFast(input, off, inputLen);
        if (comp == null) return null;
        Integer boxedLen = lastCompressedLen.get();
        int compLen = boxedLen != null ? boxedLen : 0;
        if (compLen <= 0 || compLen >= inputLen) return null;
        return java.util.Arrays.copyOf(comp, compLen);
    }

    private static byte[] tryCompressFast(byte[] input, int off, int inputLen) {
        try {
            byte[] buf = COMPRESS_BUF.get();
            if (buf == null || buf.length < inputLen) {
                buf = new byte[Math.max(inputLen, 8192)];
                if (buf.length <= MAX_RETAINED_COMPRESS_BUF) {
                    COMPRESS_BUF.set(buf);
                } else {
                    COMPRESS_BUF.remove();
                }
            }
            Deflater deflater = DEFLATER.get();
            if (deflater == null) {
                deflater = new Deflater(Deflater.BEST_SPEED);
                DEFLATER.set(deflater);
            } else {
                deflater.reset();
            }
            deflater.setInput(input, off, inputLen);
            deflater.finish();
            int total = 0;
            while (!deflater.finished()) {
                if (total >= buf.length) {
                    // Compressed output would not be smaller than raw input
                    return null;
                }
                int n = deflater.deflate(buf, total, buf.length - total);
                if (n <= 0) {
                    break;
                }
                total += n;
            }
            if (!deflater.finished()) {
                return null;
            }
            lastCompressedLen.set(total);
            return buf;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static void writeJson(OutputStream out, Object writeLock, String json) throws IOException {
        byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
        synchronized (writeLock) {
            writeJsonBytesLocked(out, bytes, bytes.length);
        }
    }

    public static void writeJsonLocked(OutputStream out, String json) throws IOException {
        byte[] bytes = json.getBytes(StandardCharsets.UTF_8);
        writeJsonBytesLocked(out, bytes, bytes.length);
    }
}
