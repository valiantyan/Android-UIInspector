package dev.aui.agent;

import java.io.IOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.TimeZone;

/**
 * Payload-separated binary network frames (`MSG_NET_EVENT_BIN`, `MSG_NET_HISTORY_BIN`,
 * `MSG_NET_BODY_CHUNK_BIN`) matching Rust `crates/inspector-protocol/src/wire_v2_net.rs` bit-for-bit.
 *
 * Writes compact metadata JSON (~500B) via {@link FastJsonWriter} and streams raw UTF-8 body
 * {@link StreamingNetworkTee.ChunkedBytes} directly into Wire v2 frames without UTF-16 conversion
 * or JSON-in-JSON escaping.
 */
public final class BinaryNetFrame {
    public static final int VERSION = 1;

    public static final int BODY_FLAG_HAS_REQ = 1 << 0;
    public static final int BODY_FLAG_HAS_RESP = 1 << 1;
    public static final int BODY_FLAG_REQ_DEFERRED = 1 << 2;
    public static final int BODY_FLAG_RESP_DEFERRED = 1 << 3;

    public static final int HIST_FLAG_RECORD = 1 << 0;
    public static final int HIST_FLAG_END = 1 << 1;

    public static final int CHUNK_FLAG_RESPONSE = 1 << 0;
    public static final int CHUNK_FLAG_FINAL = 1 << 1;

    public static final int DEFERRED_BODY_THRESHOLD = 256 * 1024;
    public static final int BODY_CHUNK_SIZE = 64 * 1024;

    private static final byte[] K_REQ_ID = FastJsonWriter.keyBytes("request_id");
    private static final byte[] K_STARTED = FastJsonWriter.keyBytes("started_at_ms");
    private static final byte[] K_TZ = FastJsonWriter.keyBytes("tz_offset_ms");
    private static final byte[] K_DUR = FastJsonWriter.keyBytes("duration_ms");
    private static final byte[] K_STATE = FastJsonWriter.keyBytes("state");
    private static final byte[] K_STACK = FastJsonWriter.keyBytes("stack");
    private static final byte[] K_METHOD = FastJsonWriter.keyBytes("method");
    private static final byte[] K_URL = FastJsonWriter.keyBytes("url");
    private static final byte[] K_REQ_HDRS = FastJsonWriter.keyBytes("request_headers");
    private static final byte[] K_STAGE = FastJsonWriter.keyBytes("request_headers_stage");
    private static final byte[] K_REQ_BYTES = FastJsonWriter.keyBytes("request_body_bytes");
    private static final byte[] K_REQ_TRUNC = FastJsonWriter.keyBytes("request_body_truncated");
    private static final byte[] K_REQ_BIN = FastJsonWriter.keyBytes("request_body_binary");
    private static final byte[] K_REQ_CT = FastJsonWriter.keyBytes("request_content_type");
    private static final byte[] K_STATUS = FastJsonWriter.keyBytes("status_code");
    private static final byte[] K_STATUS_MSG = FastJsonWriter.keyBytes("status_message");
    private static final byte[] K_RESP_HDRS = FastJsonWriter.keyBytes("response_headers");
    private static final byte[] K_RESP_BYTES = FastJsonWriter.keyBytes("response_body_bytes");
    private static final byte[] K_RESP_TRUNC = FastJsonWriter.keyBytes("response_body_truncated");
    private static final byte[] K_RESP_BIN = FastJsonWriter.keyBytes("response_body_binary");
    private static final byte[] K_RESP_CT = FastJsonWriter.keyBytes("response_content_type");
    private static final byte[] K_ERROR = FastJsonWriter.keyBytes("error");
    private static final byte[] K_DELTA = FastJsonWriter.keyBytes("delta_update");
    private static final byte[] K_NAME = FastJsonWriter.keyBytes("name");
    private static final byte[] K_VALUE = FastJsonWriter.keyBytes("value");

    private BinaryNetFrame() {}

    /** Payload-separated network record keeping metadata JSON and raw UTF-8 bodies apart. */
    public static final class RecordData {
        public final long requestId;
        public final byte[] metaJsonUtf8;
        public final StreamingNetworkTee.ChunkedBytes reqBodyUtf8;
        public final StreamingNetworkTee.ChunkedBytes respBodyUtf8;
        public final boolean isDeltaUpdate;

        public RecordData(
                long requestId,
                byte[] metaJsonUtf8,
                StreamingNetworkTee.ChunkedBytes reqBodyUtf8,
                StreamingNetworkTee.ChunkedBytes respBodyUtf8,
                boolean isDeltaUpdate
        ) {
            this.requestId = requestId;
            this.metaJsonUtf8 = metaJsonUtf8 != null ? metaJsonUtf8 : new byte[0];
            this.reqBodyUtf8 = reqBodyUtf8;
            this.respBodyUtf8 = respBodyUtf8;
            this.isDeltaUpdate = isDeltaUpdate;
        }

        public int reqBodyLen() {
            return reqBodyUtf8 != null ? reqBodyUtf8.length() : 0;
        }

        public int respBodyLen() {
            return respBodyUtf8 != null ? respBodyUtf8.length() : 0;
        }

        public long retainedBytes() {
            return (long) metaJsonUtf8.length + reqBodyLen() + respBodyLen();
        }
    }

    /** Encodes compact metadata JSON (~400-600B) via FastJsonWriter, omitting request/response bodies. */
    public static byte[] encodeMetaJson(
            long requestId,
            long startedAtMs,
            Long durationMs,
            String state,
            String stack,
            String method,
            String url,
            List<String[]> reqHeaders,
            String reqHeadersStage,
            StreamingNetworkTee.RawBody reqBody,
            String reqContentType,
            Integer statusCode,
            String statusMessage,
            List<String[]> respHeaders,
            StreamingNetworkTee.RawBody respBody,
            String respContentType,
            String error,
            boolean deltaUpdate
    ) {
        WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(512);
        FastJsonWriter w = new FastJsonWriter(baos);
        w.beginObject();
        w.key(K_REQ_ID).value(requestId);
        w.key(K_STARTED).value(startedAtMs);
        w.key(K_TZ).value(TimeZone.getDefault().getOffset(startedAtMs));
        if (durationMs != null) {
            w.key(K_DUR).value(durationMs.longValue());
        }
        w.key(K_STATE).value(state != null ? state : "Pending");
        w.key(K_STACK).value(stack != null ? stack : "OkHttp");
        w.key(K_METHOD).value(method != null ? method : "GET");
        w.key(K_URL).value(url != null ? url : "");
        writeHeadersArray(w, K_REQ_HDRS, reqHeaders);
        if (reqHeadersStage != null && !reqHeadersStage.isEmpty()) {
            w.key(K_STAGE).value(reqHeadersStage);
        }
        if (reqBody != null) {
            w.key(K_REQ_BYTES).value(reqBody.totalBytes);
            w.key(K_REQ_TRUNC).value(reqBody.truncated);
            w.key(K_REQ_BIN).value(reqBody.binary);
        }
        if (reqContentType != null && !reqContentType.isEmpty()) {
            w.key(K_REQ_CT).value(reqContentType);
        }
        if (statusCode != null) {
            w.key(K_STATUS).value(statusCode.intValue());
        }
        if (statusMessage != null && !statusMessage.isEmpty()) {
            w.key(K_STATUS_MSG).value(statusMessage);
        }
        writeHeadersArray(w, K_RESP_HDRS, respHeaders);
        if (respBody != null) {
            w.key(K_RESP_BYTES).value(respBody.totalBytes);
            w.key(K_RESP_TRUNC).value(respBody.truncated);
            w.key(K_RESP_BIN).value(respBody.binary);
        }
        if (respContentType != null && !respContentType.isEmpty()) {
            w.key(K_RESP_CT).value(respContentType);
        }
        if (error != null && !error.isEmpty()) {
            w.key(K_ERROR).value(error);
        }
        if (deltaUpdate) {
            w.key(K_DELTA).value(true);
        }
        w.endObject();
        byte[] exact = new byte[baos.length()];
        System.arraycopy(baos.buffer(), 0, exact, 0, exact.length);
        return exact;
    }

    private static void writeHeadersArray(FastJsonWriter w, byte[] key, List<String[]> headers) {
        w.key(key).beginArray();
        if (headers != null) {
            for (int i = 0; i < headers.size(); i++) {
                String[] kv = headers.get(i);
                if (kv == null || kv.length < 2 || kv[0] == null) continue;
                w.beginObject()
                        .key(K_NAME).value(kv[0])
                        .key(K_VALUE).value(kv[1] != null ? kv[1] : "")
                        .endObject();
            }
        }
        w.endArray();
    }

    /** Zero-copy streaming payload source for `MSG_NET_EVENT_BIN` or `MSG_NET_HISTORY_BIN` record. */
    public static MuxTransport.PayloadSource buildRecordPayload(
            RecordData rec,
            boolean isHistoryRecord,
            boolean deferLargeBodies
    ) {
        int rawReqLen = rec.reqBodyLen();
        int rawRespLen = rec.respBodyLen();
        boolean deferReq = deferLargeBodies && rawReqLen > DEFERRED_BODY_THRESHOLD;
        boolean deferResp = deferLargeBodies && rawRespLen > DEFERRED_BODY_THRESHOLD;
        int inlineReqLen = deferReq ? 0 : rawReqLen;
        int inlineRespLen = deferResp ? 0 : rawRespLen;

        int bodyFlags = 0;
        if (inlineReqLen > 0) bodyFlags |= BODY_FLAG_HAS_REQ;
        if (inlineRespLen > 0) bodyFlags |= BODY_FLAG_HAS_RESP;
        if (deferReq) bodyFlags |= BODY_FLAG_REQ_DEFERRED;
        if (deferResp) bodyFlags |= BODY_FLAG_RESP_DEFERRED;

        byte[] prefix = buildRecordPrefix(isHistoryRecord, bodyFlags, rec.metaJsonUtf8.length);
        byte[] reqLenBe = encodeU32BE(inlineReqLen);
        byte[] respLenBe = encodeU32BE(inlineRespLen);

        final int pLen = prefix.length;
        final int mLen = rec.metaJsonUtf8.length;
        final int totalLen = pLen + mLen + 4 + inlineReqLen + 4 + inlineRespLen;
        final StreamingNetworkTee.ChunkedBytes reqSrc = inlineReqLen > 0 ? rec.reqBodyUtf8 : null;
        final StreamingNetworkTee.ChunkedBytes respSrc = inlineRespLen > 0 ? rec.respBodyUtf8 : null;

        return new MuxTransport.PayloadSource() {
            @Override
            public int length() {
                return totalLen;
            }

            @Override
            public void writeRange(OutputStream out, int off, int len) throws IOException {
                int pos = off;
                int rem = len;
                int cursor = 0;

                // 1. Fixed prefix
                int written = writeSegment(out, prefix, pos, rem, cursor);
                pos += written;
                rem -= written;
                cursor += pLen;
                if (rem <= 0) return;

                // 2. Meta JSON UTF-8
                written = writeSegment(out, rec.metaJsonUtf8, pos, rem, cursor);
                pos += written;
                rem -= written;
                cursor += mLen;
                if (rem <= 0) return;

                // 3. Request body length + raw UTF-8 chunks
                written = writeSegment(out, reqLenBe, pos, rem, cursor);
                pos += written;
                rem -= written;
                cursor += 4;
                if (rem <= 0) return;

                if (reqSrc != null && inlineReqLen > 0) {
                    written = writeChunkedSegment(out, reqSrc, inlineReqLen, pos, rem, cursor);
                    pos += written;
                    rem -= written;
                    cursor += inlineReqLen;
                    if (rem <= 0) return;
                }

                // 4. Response body length + raw UTF-8 chunks
                written = writeSegment(out, respLenBe, pos, rem, cursor);
                pos += written;
                rem -= written;
                cursor += 4;
                if (rem <= 0) return;

                if (respSrc != null && inlineRespLen > 0) {
                    writeChunkedSegment(out, respSrc, inlineRespLen, pos, rem, cursor);
                }
            }
        };
    }

    /** Builds a 64 KiB (or smaller) `MSG_NET_BODY_CHUNK_BIN` zero-copy payload source. */
    public static MuxTransport.PayloadSource buildBodyChunkPayload(
            long requestId,
            boolean isResponse,
            StreamingNetworkTee.ChunkedBytes body,
            int offset,
            int chunkLen
    ) {
        int totalBodyBytes = body != null ? body.length() : 0;
        boolean isFinal = (offset + chunkLen) >= totalBodyBytes;
        int flags = (isResponse ? CHUNK_FLAG_RESPONSE : 0) | (isFinal ? CHUNK_FLAG_FINAL : 0);

        byte[] hdr = new byte[22];
        hdr[0] = (byte) VERSION;
        hdr[1] = (byte) flags;
        putU64BE(hdr, 2, requestId);
        putU32BE(hdr, 10, offset);
        putU32BE(hdr, 14, totalBodyBytes);
        putU32BE(hdr, 18, chunkLen);

        final int totalLen = hdr.length + chunkLen;
        return new MuxTransport.PayloadSource() {
            @Override
            public int length() {
                return totalLen;
            }

            @Override
            public void writeRange(OutputStream out, int off, int len) throws IOException {
                int pos = off;
                int rem = len;
                int written = writeSegment(out, hdr, pos, rem, 0);
                pos += written;
                rem -= written;
                if (rem <= 0 || body == null || chunkLen <= 0) return;
                int bodyRelOff = pos - hdr.length;
                body.writeRange(out, offset + bodyRelOff, Math.min(rem, chunkLen - bodyRelOff));
            }
        };
    }

    /** Encodes the compact terminal `MSG_NET_HISTORY_BIN` end-of-stream marker (11 bytes). */
    public static byte[] encodeHistoryEndPayload(boolean capturing, int hookedOkHttpCount, int recordCount) {
        byte[] out = new byte[11];
        out[0] = (byte) VERSION;
        out[1] = (byte) HIST_FLAG_END;
        out[2] = (byte) (capturing ? 1 : 0);
        putU32BE(out, 3, hookedOkHttpCount);
        putU32BE(out, 7, recordCount);
        return out;
    }

    /** Streams a full `MSG_NET_EVENT_BIN` Wire v2 frame directly to {@code out} with zero body copy. */
    public static void writeEventFrameDirect(
            OutputStream out,
            int reqId,
            RecordData rec,
            boolean deferLargeBodies
    ) throws IOException {
        MuxTransport.PayloadSource src = buildRecordPayload(rec, false, deferLargeBodies);
        WireV2Codec.writeV2FrameFromSource(out, 0, WireV2Codec.MSG_NET_EVENT_BIN, reqId, src, 0, src.length());
    }

    /** Reconstructs legacy v1 UTF-8 JSON (with escaped body strings) ONLY when needed by v1 clients. */
    public static void writeLegacyV1JsonToBaos(RecordData rec, WindowCollector.ExposedBaos out) {
        int metaLen = rec.metaJsonUtf8.length;
        if (metaLen < 2 || rec.metaJsonUtf8[metaLen - 1] != '}') {
            out.write(rec.metaJsonUtf8, 0, metaLen);
            return;
        }
        int reqLen = rec.reqBodyLen();
        int respLen = rec.respBodyLen();
        if (reqLen == 0 && respLen == 0) {
            out.write(rec.metaJsonUtf8, 0, metaLen);
            return;
        }
        // Strip trailing '}' and append escaped request_body / response_body fields via FastJsonWriter
        out.write(rec.metaJsonUtf8, 0, metaLen - 1);
        FastJsonWriter w = new FastJsonWriter(out);
        if (reqLen > 0) {
            out.write(',');
            byte[] k = "\"request_body\":".getBytes(StandardCharsets.UTF_8);
            out.write(k, 0, k.length);
            w.value(rec.reqBodyUtf8.toUtf8String());
        }
        if (respLen > 0) {
            out.write(',');
            byte[] k = "\"response_body\":".getBytes(StandardCharsets.UTF_8);
            out.write(k, 0, k.length);
            w.value(rec.respBodyUtf8.toUtf8String());
        }
        out.write('}');
    }

    private static byte[] buildRecordPrefix(boolean isHistoryRecord, int bodyFlags, int metaLen) {
        if (isHistoryRecord) {
            byte[] p = new byte[7];
            p[0] = (byte) VERSION;
            p[1] = (byte) HIST_FLAG_RECORD;
            p[2] = (byte) bodyFlags;
            putU32BE(p, 3, metaLen);
            return p;
        }
        byte[] p = new byte[6];
        p[0] = (byte) VERSION;
        p[1] = (byte) bodyFlags;
        putU32BE(p, 2, metaLen);
        return p;
    }

    private static int writeSegment(
            OutputStream out,
            byte[] seg,
            int reqOff,
            int reqLen,
            int segStart
    ) throws IOException {
        int segEnd = segStart + seg.length;
        if (reqOff >= segEnd || reqOff + reqLen <= segStart) return 0;
        int localStart = Math.max(0, reqOff - segStart);
        int count = Math.min(reqLen, seg.length - localStart);
        if (count > 0) {
            out.write(seg, localStart, count);
        }
        return count;
    }

    private static int writeChunkedSegment(
            OutputStream out,
            StreamingNetworkTee.ChunkedBytes src,
            int srcLen,
            int reqOff,
            int reqLen,
            int segStart
    ) throws IOException {
        int segEnd = segStart + srcLen;
        if (reqOff >= segEnd || reqOff + reqLen <= segStart) return 0;
        int localStart = Math.max(0, reqOff - segStart);
        int count = Math.min(reqLen, srcLen - localStart);
        if (count > 0) {
            src.writeRange(out, localStart, count);
        }
        return count;
    }

    private static byte[] encodeU32BE(int v) {
        byte[] b = new byte[4];
        putU32BE(b, 0, v);
        return b;
    }

    private static void putU32BE(byte[] b, int off, int v) {
        b[off] = (byte) ((v >>> 24) & 0xFF);
        b[off + 1] = (byte) ((v >>> 16) & 0xFF);
        b[off + 2] = (byte) ((v >>> 8) & 0xFF);
        b[off + 3] = (byte) (v & 0xFF);
    }

    private static void putU64BE(byte[] b, int off, long v) {
        b[off] = (byte) ((v >>> 56) & 0xFFL);
        b[off + 1] = (byte) ((v >>> 48) & 0xFFL);
        b[off + 2] = (byte) ((v >>> 40) & 0xFFL);
        b[off + 3] = (byte) ((v >>> 32) & 0xFFL);
        b[off + 4] = (byte) ((v >>> 24) & 0xFFL);
        b[off + 5] = (byte) ((v >>> 16) & 0xFFL);
        b[off + 6] = (byte) ((v >>> 8) & 0xFFL);
        b[off + 7] = (byte) (v & 0xFFL);
    }
}
