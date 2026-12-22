package dev.aui.agent;

import java.io.DataInputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;

public final class FrameIo {
    public static final byte FRAME_JSON = 1;
    public static final byte FRAME_PNG = 2;
    private static final int MAX_FRAME_LEN = 64 * 1024 * 1024;

    public static final class Frame {
        public final byte kind;
        public final byte[] payload;

        public Frame(byte kind, byte[] payload) {
            this.kind = kind;
            this.payload = payload;
        }
    }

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

    /** Caller must hold writeLock. Writes 5-byte header + payload without duplicating large buffers. */
    public static void writeFrameLocked(OutputStream out, byte kind, byte[] payload) throws IOException {
        int len = payload.length;
        byte[] header = new byte[]{
                kind,
                (byte) ((len >>> 24) & 0xFF),
                (byte) ((len >>> 16) & 0xFF),
                (byte) ((len >>> 8) & 0xFF),
                (byte) (len & 0xFF)
        };
        out.write(header);
        if (len > 0) {
            out.write(payload);
        }
        out.flush();
    }

    public static void writeFrame(OutputStream out, Object writeLock, byte kind, byte[] payload) throws IOException {
        synchronized (writeLock) {
            writeFrameLocked(out, kind, payload);
        }
    }

    public static void writeJson(OutputStream out, Object writeLock, String json) throws IOException {
        writeFrame(out, writeLock, FRAME_JSON, json.getBytes(StandardCharsets.UTF_8));
    }

    public static void writeJsonLocked(OutputStream out, String json) throws IOException {
        writeFrameLocked(out, FRAME_JSON, json.getBytes(StandardCharsets.UTF_8));
    }
}
