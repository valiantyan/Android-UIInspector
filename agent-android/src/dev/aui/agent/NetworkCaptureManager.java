package dev.aui.agent;

import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.zip.GZIPInputStream;
import java.util.zip.Inflater;

/**
 * Coordinates in-process HTTP/HTTPS capture (OkHttp + HttpURLConnection) with bounded
 * memory budgets (2 MB per text body, 32 MB total retained UTF-8 JSON budget, max 500 records).
 */
public final class NetworkCaptureManager {
    private static final String TAG = "AuiAgentNet";
    public static final int MAX_RECORDS = 500;
    public static final int MAX_TEXT_BODY_BYTES = 2 * 1024 * 1024;
    public static final long MAX_TOTAL_BODY_BYTES = 32L * 1024L * 1024L;
    static final long RESCAN_MIN_INTERVAL_MS = 5000L;
    private static final long INITIAL_OKHTTP_SCAN_DELAY_MS = 600L;

    public interface Listener {
        void onNetworkEventBytes(byte[] utf8Envelope);
    }

    public interface BinaryListener {
        void onNetworkBinaryRecord(BinaryNetFrame.RecordData record, boolean isDeltaUpdate);
    }

    private static final byte[] HISTORY_SUFFIX = "]}".getBytes(StandardCharsets.UTF_8);
    private static final byte[] NET_EVENT_PREFIX =
            "{\"msg\":\"NetworkEvent\",\"record\":".getBytes(StandardCharsets.UTF_8);

    private static final class StoredEntry {
        final long requestId;
        byte[] utf8Json;
        BinaryNetFrame.RecordData binaryData;
        long retainedBytes;

        StoredEntry(long requestId, byte[] utf8Json, BinaryNetFrame.RecordData binaryData, long retainedBytes) {
            this.requestId = requestId;
            this.utf8Json = utf8Json;
            this.binaryData = binaryData;
            this.retainedBytes = retainedBytes;
        }

        void recycleIfEvicted() {
            BinaryNetFrame.RecordData b = binaryData;
            if (b != null) {
                if (b.reqBodyUtf8 != null) b.reqBodyUtf8.recycleToPool();
                if (b.respBodyUtf8 != null) b.respBodyUtf8.recycleToPool();
            }
        }
    }

    private static final AtomicBoolean INSTALLED = new AtomicBoolean(false);
    private static final AtomicBoolean RESCANNING = new AtomicBoolean(false);
    private static final AtomicBoolean CAPTURING = new AtomicBoolean(true);
    private static final AtomicBoolean PAUSED_FOR_DISCONNECT = new AtomicBoolean(false);
    private static final AtomicLong NEXT_ID = new AtomicLong(1);
    private static final AtomicLong LAST_RESCAN_MS = new AtomicLong(0);
    private static final AtomicInteger HOOKED_OKHTTP_COUNT = new AtomicInteger(0);

    private static final Object LOCK = new Object();
    private static final ArrayDeque<StoredEntry> HISTORY = new ArrayDeque<>();
    private static final HashMap<Long, StoredEntry> BY_ID = new HashMap<>();
    private static long totalBodyBytes = 0L;
    private static volatile Listener activeListener = null;
    private static volatile BinaryListener activeBinaryListener = null;

    private NetworkCaptureManager() {}

    private static void logInfo(String msg) {
        try {
            Log.i(TAG, msg);
        } catch (Throwable ignored) {}
    }

    private static void logWarn(String msg, Throwable err) {
        try {
            Log.w(TAG, msg, err);
        } catch (Throwable ignored) {}
    }

    private static int scanOkHttpGuarded() {
        if (!RESCANNING.compareAndSet(false, true)) {
            return 0;
        }
        try {
            return OkHttpHook.installOrScan();
        } finally {
            RESCANNING.set(false);
        }
    }

    public static void ensureInstalledAsync() {
        if (!INSTALLED.compareAndSet(false, true)) {
            return;
        }
        Thread t = new Thread(() -> {
            try {
                boolean urlOk = UrlConnectionHook.install();
                // Defer the initial JVMTI heap scan slightly so cold-attach handshake + first snapshot avoid STW
                try {
                    Thread.sleep(INITIAL_OKHTTP_SCAN_DELAY_MS);
                } catch (InterruptedException ignored) {}
                int okHttpCount = scanOkHttpGuarded();
                HOOKED_OKHTTP_COUNT.addAndGet(okHttpCount);
                LAST_RESCAN_MS.set(System.currentTimeMillis());
                logInfo("Network hooks installed: urlConnection=" + urlOk + ", okHttpClients=" + okHttpCount);
                // One delayed follow-up scan to catch lazy DI/Retrofit singletons created right after startup
                if (okHttpCount == 0) {
                    try {
                        Thread.sleep(2500);
                    } catch (InterruptedException ignored) {}
                    int later = scanOkHttpGuarded();
                    HOOKED_OKHTTP_COUNT.addAndGet(later);
                    LAST_RESCAN_MS.set(System.currentTimeMillis());
                    if (later > 0) {
                        logInfo("Delayed OkHttp scan hooked " + later + " client(s)");
                    }
                }
            } catch (Throwable err) {
                logWarn("Network hook install error", err);
            }
        }, "AuiNetInstall");
        t.setDaemon(true);
        t.start();
    }

    public static int getHookedOkHttpCount() {
        return HOOKED_OKHTTP_COUNT.get();
    }

    static void setHookedOkHttpCountForTest(int count) {
        HOOKED_OKHTTP_COUNT.set(Math.max(0, count));
    }

    static void resetRescanTimestampForTest(long tsMs) {
        LAST_RESCAN_MS.set(tsMs);
    }

    /** Debounces JVMTI heap rescans to at most once per {@link #RESCAN_MIN_INTERVAL_MS} to avoid STW spam. */
    static boolean tryAcquireRescanSlot(long nowMs) {
        long prev = LAST_RESCAN_MS.get();
        if (prev > 0L && nowMs - prev < RESCAN_MIN_INTERVAL_MS) {
            return false;
        }
        return LAST_RESCAN_MS.compareAndSet(prev, nowMs);
    }

    public static void rescanOkHttpDebouncedAsync() {
        if (!CAPTURING.get()) return;
        if (!tryAcquireRescanSlot(System.currentTimeMillis())) return;

        Thread t = new Thread(() -> {
            try {
                int added = scanOkHttpGuarded();
                if (added > 0) {
                    HOOKED_OKHTTP_COUNT.addAndGet(added);
                    logInfo("Rescanned OkHttp and hooked " + added + " new client(s)");
                }
            } catch (Throwable ignored) {}
        }, "AuiNetRescan");
        t.setDaemon(true);
        t.start();
    }

    /** Debounced synchronous rescan invoked by manual "Rescan clients" button on the agent client thread. */
    public static int rescanOkHttpDebouncedSync() {
        if (!CAPTURING.get()) return HOOKED_OKHTTP_COUNT.get();
        if (!tryAcquireRescanSlot(System.currentTimeMillis())) {
            return HOOKED_OKHTTP_COUNT.get();
        }
        try {
            int added = scanOkHttpGuarded();
            if (added > 0) {
                int total = HOOKED_OKHTTP_COUNT.addAndGet(added);
                logInfo("Manual rescan hooked " + added + " new OkHttp client(s), total=" + total);
                return total;
            }
        } catch (Throwable ignored) {}
        return HOOKED_OKHTTP_COUNT.get();
    }

    public static boolean isCapturing() {
        return CAPTURING.get()
                && !PAUSED_FOR_DISCONNECT.get()
                && !ProbeCircuitBreaker.isTripped();
    }

    /** Enters zero-allocation passthrough state when the last desktop client disconnects. */
    public static void onClientDisconnected() {
        PAUSED_FOR_DISCONNECT.set(true);
    }

    /** Resumes capturing (if user-enabled and not circuit-broken) when a desktop client connects. */
    public static void onClientConnected() {
        PAUSED_FOR_DISCONNECT.set(false);
    }

    public static boolean isPausedForDisconnect() {
        return PAUSED_FOR_DISCONNECT.get();
    }

    /** Invoked by {@link ProbeCircuitBreaker} on trip: stops capture and releases all buffered entries. */
    static void pauseForCircuitBreak() {
        CAPTURING.set(false);
        clearHistory();
    }

    public static void setCapturing(boolean enabled) {
        CAPTURING.set(enabled);
        if (enabled && !PAUSED_FOR_DISCONNECT.get() && !ProbeCircuitBreaker.isTripped()) {
            ensureInstalledAsync();
            rescanOkHttpDebouncedAsync();
        }
    }

    public static long nextRequestId() {
        return NEXT_ID.getAndIncrement();
    }

    public static boolean hasActiveListener() {
        return activeListener != null || activeBinaryListener != null;
    }

    public static void setListener(Listener listener) {
        activeListener = listener;
    }

    public static void clearListener(Listener listener) {
        if (activeListener == listener) {
            activeListener = null;
        }
    }

    public static void setBinaryListener(BinaryListener listener) {
        activeBinaryListener = listener;
    }

    public static void clearBinaryListener(BinaryListener listener) {
        if (activeBinaryListener == listener) {
            activeBinaryListener = null;
        }
    }

    public static void clearHistory() {
        synchronized (LOCK) {
            for (StoredEntry e : HISTORY) {
                e.recycleIfEvicted();
            }
            HISTORY.clear();
            BY_ID.clear();
            totalBodyBytes = 0L;
        }
    }

    /** Returns a shallow snapshot of buffered records for Wire v2 per-record streaming history. */
    public static List<BinaryNetFrame.RecordData> snapshotHistoryForBinary() {
        synchronized (LOCK) {
            List<BinaryNetFrame.RecordData> out = new ArrayList<>(HISTORY.size());
            for (StoredEntry e : HISTORY) {
                BinaryNetFrame.RecordData data = toBinaryData(e);
                if (data != null) {
                    out.add(data);
                }
            }
            return out;
        }
    }

    /** Looks up a single buffered record by requestId (for high-priority FetchNetworkBody boost). */
    public static BinaryNetFrame.RecordData findRecordForBinary(long requestId) {
        synchronized (LOCK) {
            StoredEntry e = BY_ID.get(requestId);
            return e != null ? toBinaryData(e) : null;
        }
    }

    private static BinaryNetFrame.RecordData toBinaryData(StoredEntry e) {
        if (e.binaryData != null) {
            return e.binaryData;
        }
        if (e.utf8Json != null && e.utf8Json.length > 0) {
            return new BinaryNetFrame.RecordData(e.requestId, e.utf8Json, null, null, false);
        }
        return null;
    }

    /** Streams pre-encoded UTF-8 JSON records straight into {@code out} without building a DOM (v1 compat). */
    public static void writeHistoryResponseToBaos(WindowCollector.ExposedBaos out) {
        out.reset();
        String prefixStr = "{\"msg\":\"NetworkHistory\",\"capturing\":" + isCapturing()
                + ",\"hooked_okhttp_count\":" + HOOKED_OKHTTP_COUNT.get() + ",\"records\":[";
        byte[] prefix = prefixStr.getBytes(StandardCharsets.UTF_8);
        out.write(prefix, 0, prefix.length);
        boolean first = true;
        synchronized (LOCK) {
            for (StoredEntry entry : HISTORY) {
                if (entry.binaryData != null) {
                    if (!first) {
                        out.write(',');
                    } else {
                        first = false;
                    }
                    BinaryNetFrame.writeLegacyV1JsonToBaos(entry.binaryData, out);
                } else if (entry.utf8Json != null && entry.utf8Json.length > 0) {
                    if (!first) {
                        out.write(',');
                    } else {
                        first = false;
                    }
                    out.write(entry.utf8Json, 0, entry.utf8Json.length);
                }
            }
        }
        out.write(HISTORY_SUFFIX, 0, HISTORY_SUFFIX.length);
    }

    static long totalRetainedBytes() {
        synchronized (LOCK) {
            return totalBodyBytes;
        }
    }

    static int historySize() {
        synchronized (LOCK) {
            return HISTORY.size();
        }
    }

    static byte[] wrapNetworkEventEnvelope(byte[] recordUtf8) {
        byte[] out = new byte[NET_EVENT_PREFIX.length + recordUtf8.length + 1];
        System.arraycopy(NET_EVENT_PREFIX, 0, out, 0, NET_EVENT_PREFIX.length);
        System.arraycopy(recordUtf8, 0, out, NET_EVENT_PREFIX.length, recordUtf8.length);
        out[out.length - 1] = '}';
        return out;
    }

    /**
     * Zero-copy payload-separated binary record emission (Wire v2 hot path):
     * retains metadata JSON + raw 32 KiB UTF-8 body chunks directly without UTF-16 String or
     * JSON-in-JSON escaping, and only reconstructs legacy v1 JSON if a v1 Listener is attached.
     */
    public static void emitBinaryRecord(
            BinaryNetFrame.RecordData fullRecord,
            BinaryNetFrame.RecordData eventRecord
    ) {
        if (!isCapturing() || fullRecord == null) {
            return;
        }
        long exactBytes = fullRecord.retainedBytes();
        synchronized (LOCK) {
            StoredEntry existing = BY_ID.get(fullRecord.requestId);
            if (existing != null) {
                totalBodyBytes = Math.max(0L, totalBodyBytes - existing.retainedBytes);
                existing.utf8Json = null;
                existing.binaryData = fullRecord;
                existing.retainedBytes = exactBytes;
                totalBodyBytes += exactBytes;
            } else {
                StoredEntry created = new StoredEntry(fullRecord.requestId, null, fullRecord, exactBytes);
                HISTORY.addLast(created);
                BY_ID.put(fullRecord.requestId, created);
                totalBodyBytes += exactBytes;
            }
            evictOverBudgetLocked();
        }
        BinaryNetFrame.RecordData toPush = eventRecord != null ? eventRecord : fullRecord;
        BinaryListener binListener = activeBinaryListener;
        if (binListener != null) {
            try {
                binListener.onNetworkBinaryRecord(toPush, toPush.isDeltaUpdate);
            } catch (Throwable ignored) {}
        }
        Listener legacyListener = activeListener;
        if (legacyListener != null) {
            try {
                WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(512);
                BinaryNetFrame.writeLegacyV1JsonToBaos(toPush, baos);
                byte[] legacyBytes = new byte[baos.length()];
                System.arraycopy(baos.buffer(), 0, legacyBytes, 0, legacyBytes.length);
                legacyListener.onNetworkEventBytes(wrapNetworkEventEnvelope(legacyBytes));
            } catch (Throwable ignored) {}
        }
    }

    private static void evictOverBudgetLocked() {
        while (HISTORY.size() > MAX_RECORDS || (HISTORY.size() > 1 && totalBodyBytes > MAX_TOTAL_BODY_BYTES)) {
            StoredEntry evicted = HISTORY.pollFirst();
            if (evicted != null) {
                BY_ID.remove(evicted.requestId);
                totalBodyBytes = Math.max(0L, totalBodyBytes - evicted.retainedBytes);
                evicted.recycleIfEvicted();
            }
        }
    }

    public static void emitRecord(JSONObject recordJson, long requestId, long bodyCostBytes) {
        emitRecordUpdate(recordJson, recordJson, requestId, bodyCostBytes);
    }

    /**
     * Stores pre-encoded UTF-8 bytes in O(1) history map billed by exact {@code encoded.length}
     * (preventing 3x CJK under-accounting) and pushes pre-encoded envelope bytes without double
     * {@code org.json} serialization.
     */
    public static void emitRecordUpdate(
            JSONObject fullJson,
            JSONObject eventJson,
            long requestId,
            long ignoredBodyCostBytes
    ) {
        if (!isCapturing()) {
            return;
        }
        byte[] encoded = fullJson.toString().getBytes(StandardCharsets.UTF_8);
        long exactBytes = encoded.length;
        synchronized (LOCK) {
            StoredEntry existing = BY_ID.get(requestId);
            if (existing != null) {
                totalBodyBytes = Math.max(0L, totalBodyBytes - existing.retainedBytes);
                existing.utf8Json = encoded;
                existing.binaryData = null;
                existing.retainedBytes = exactBytes;
                totalBodyBytes += exactBytes;
            } else {
                StoredEntry created = new StoredEntry(requestId, encoded, null, exactBytes);
                HISTORY.addLast(created);
                BY_ID.put(requestId, created);
                totalBodyBytes += exactBytes;
            }
            evictOverBudgetLocked();
        }
        byte[] eventUtf8 = null;
        BinaryListener binListener = activeBinaryListener;
        if (binListener != null && eventJson != null) {
            try {
                eventUtf8 = (eventJson == fullJson)
                        ? encoded
                        : eventJson.toString().getBytes(StandardCharsets.UTF_8);
                binListener.onNetworkBinaryRecord(
                        new BinaryNetFrame.RecordData(requestId, eventUtf8, null, null, eventJson != fullJson),
                        eventJson != fullJson);
            } catch (Throwable ignored) {}
        }
        Listener listener = activeListener;
        if (listener != null && eventJson != null) {
            try {
                if (eventUtf8 == null) {
                    eventUtf8 = (eventJson == fullJson)
                            ? encoded
                            : eventJson.toString().getBytes(StandardCharsets.UTF_8);
                }
                listener.onNetworkEventBytes(wrapNetworkEventEnvelope(eventUtf8));
            } catch (Throwable ignored) {}
        }
    }

    public static boolean isBinaryContentType(String contentType) {
        if (contentType == null || contentType.isEmpty()) {
            return false;
        }
        String ct = contentType.toLowerCase(Locale.US);
        int semi = ct.indexOf(';');
        if (semi >= 0) {
            ct = ct.substring(0, semi).trim();
        }
        // Streaming event/NDJSON responses must NEVER be buffered/peeked (prevents SSE deadlock)
        if (ct.equals("text/event-stream")
                || ct.equals("application/x-ndjson")
                || ct.equals("application/stream+json")) {
            return true;
        }
        if (ct.startsWith("text/")
                || ct.contains("json")
                || ct.contains("xml")
                || ct.contains("javascript")
                || ct.contains("ecmascript")
                || ct.contains("graphql")
                || ct.equals("application/x-www-form-urlencoded")) {
            return false;
        }
        return ct.startsWith("image/")
                || ct.startsWith("video/")
                || ct.startsWith("audio/")
                || ct.startsWith("font/")
                || ct.equals("application/octet-stream")
                || ct.equals("application/pdf")
                || ct.equals("application/zip")
                || ct.equals("application/gzip")
                || ct.equals("application/x-gzip")
                || ct.equals("application/protobuf")
                || ct.equals("application/x-protobuf")
                || ct.equals("application/grpc")
                || ct.startsWith("multipart/");
    }

    public static boolean looksBinaryPayload(byte[] data, int len) {
        if (data == null || len <= 0) return false;
        int check = Math.min(len, 512);
        int suspicious = 0;
        for (int i = 0; i < check; i++) {
            int b = data[i] & 0xFF;
            if (b == 0) {
                return true;
            }
            if (b < 0x09 || (b > 0x0D && b < 0x20)) {
                suspicious++;
            }
        }
        return suspicious * 10 > check;
    }

    public static final class DecodedBody {
        public final String text;
        public final long totalBytes;
        public final boolean truncated;
        public final boolean binary;

        public DecodedBody(String text, long totalBytes, boolean truncated, boolean binary) {
            this.text = text;
            this.totalBytes = totalBytes;
            this.truncated = truncated;
            this.binary = binary;
        }
    }

    public static DecodedBody decodeBody(
            byte[] rawBytes,
            long reportedLength,
            boolean alreadyTruncated,
            String contentType,
            String contentEncoding
    ) {
        if (isBinaryContentType(contentType)) {
            long sz = reportedLength >= 0 ? reportedLength : (rawBytes != null ? rawBytes.length : 0);
            return new DecodedBody(null, sz, false, true);
        }
        if (rawBytes == null || rawBytes.length == 0) {
            return new DecodedBody(null, Math.max(0, reportedLength), false, false);
        }

        byte[] data = rawBytes;
        boolean truncated = alreadyTruncated;
        boolean[] decompTrunc = new boolean[1];
        if (isGzipEncoded(contentEncoding, data)) {
            byte[] gunzipped = tryGunzipBounded(data, MAX_TEXT_BODY_BYTES + 1, decompTrunc);
            if (gunzipped != null) {
                data = gunzipped;
                if (decompTrunc[0]) truncated = true;
            }
        } else if (isDeflateEncoded(contentEncoding)) {
            byte[] inflated = tryInflateBounded(data, MAX_TEXT_BODY_BYTES + 1, decompTrunc);
            if (inflated != null) {
                data = inflated;
                if (decompTrunc[0]) truncated = true;
            }
        }

        if (data.length > MAX_TEXT_BODY_BYTES) {
            truncated = true;
        }
        int effectiveLen = Math.min(data.length, MAX_TEXT_BODY_BYTES);
        if ((contentType == null || contentType.isEmpty()) && looksBinaryPayload(data, effectiveLen)) {
            long sz = reportedLength > 0 ? reportedLength : data.length;
            return new DecodedBody(null, sz, false, true);
        }

        int safeLen = trimUtf8Continuation(data, effectiveLen, truncated);
        String text = new String(data, 0, safeLen, StandardCharsets.UTF_8);
        long total = reportedLength > data.length ? reportedLength : data.length;
        return new DecodedBody(text, total, truncated, false);
    }

    private static boolean isGzipEncoded(String contentEncoding, byte[] data) {
        if (data.length < 2) return false;
        boolean magic = (data[0] == (byte) 0x1F) && (data[1] == (byte) 0x8B);
        if (!magic) return false;
        return contentEncoding == null || contentEncoding.toLowerCase(Locale.US).contains("gzip");
    }

    private static boolean isDeflateEncoded(String contentEncoding) {
        return contentEncoding != null && contentEncoding.toLowerCase(Locale.US).contains("deflate");
    }

    private static byte[] tryGunzipBounded(byte[] compressed, int limit, boolean[] outTruncated) {
        ByteArrayOutputStream out = new ByteArrayOutputStream(Math.min(compressed.length * 2, 65536));
        try (GZIPInputStream gis = new GZIPInputStream(new ByteArrayInputStream(compressed))) {
            byte[] buf = new byte[8192];
            int total = 0;
            int n;
            while ((n = gis.read(buf)) > 0) {
                int toWrite = Math.min(n, limit - total);
                if (toWrite > 0) {
                    out.write(buf, 0, toWrite);
                    total += toWrite;
                }
                if (total >= limit) {
                    if (outTruncated != null) outTruncated[0] = true;
                    break;
                }
            }
            return out.toByteArray();
        } catch (Throwable ignored) {
            if (out.size() > 0) {
                // Retain already-decompressed prefix when compressed input was truncated at 2MB
                if (outTruncated != null) outTruncated[0] = true;
                return out.toByteArray();
            }
            return null;
        }
    }

    private static byte[] tryInflateBounded(byte[] compressed, int limit, boolean[] outTruncated) {
        byte[] zlib = inflateWithMode(compressed, limit, false, outTruncated);
        if (zlib != null) return zlib;
        return inflateWithMode(compressed, limit, true, outTruncated);
    }

    private static byte[] inflateWithMode(byte[] compressed, int limit, boolean nowrap, boolean[] outTruncated) {
        Inflater inflater = new Inflater(nowrap);
        ByteArrayOutputStream out = new ByteArrayOutputStream(Math.min(compressed.length * 2, 65536));
        try {
            inflater.setInput(compressed);
            byte[] buf = new byte[8192];
            int total = 0;
            while (!inflater.finished() && total < limit) {
                int n = inflater.inflate(buf, 0, Math.min(buf.length, limit - total));
                if (n > 0) {
                    out.write(buf, 0, n);
                    total += n;
                } else {
                    if (inflater.needsInput() || inflater.needsDictionary()) {
                        if (!inflater.finished() && out.size() > 0 && outTruncated != null) {
                            outTruncated[0] = true;
                        }
                        break;
                    }
                    break;
                }
            }
            if (total >= limit && !inflater.finished() && outTruncated != null) {
                outTruncated[0] = true;
            }
            return out.size() > 0 ? out.toByteArray() : null;
        } catch (Throwable ignored) {
            if (out.size() > 0) {
                if (outTruncated != null) outTruncated[0] = true;
                return out.toByteArray();
            }
            return null;
        } finally {
            inflater.end();
        }
    }

    /**
     * Drops an incomplete trailing multi-byte UTF-8 sequence when data was truncated at {@code len}
     * (including exact {@code len == data.length} buffers capped at MAX_TEXT_BODY_BYTES).
     */
    static int trimUtf8Continuation(byte[] data, int len, boolean truncated) {
        if (len <= 0) return 0;
        if (len > data.length) len = data.length;
        if (!truncated && len == data.length) return len;
        if ((data[len - 1] & 0x80) == 0) return len;

        int i = len - 1;
        while (i > 0 && (len - i) < 4 && (data[i] & 0xC0) == 0x80) {
            i--;
        }
        int lead = data[i] & 0xFF;
        int expectedLen;
        if ((lead & 0xE0) == 0xC0) {
            expectedLen = 2;
        } else if ((lead & 0xF0) == 0xE0) {
            expectedLen = 3;
        } else if ((lead & 0xF8) == 0xF0) {
            expectedLen = 4;
        } else {
            return i > 0 ? i : len;
        }
        int avail = len - i;
        return avail < expectedLen ? i : len;
    }

    public static JSONArray headersToJson(List<String[]> headers) {
        JSONArray arr = new JSONArray();
        if (headers == null) return arr;
        for (String[] kv : headers) {
            if (kv == null || kv.length < 2 || kv[0] == null) continue;
            try {
                JSONObject o = new JSONObject();
                o.put("name", kv[0]);
                o.put("value", kv[1] != null ? kv[1] : "");
                arr.put(o);
            } catch (Throwable ignored) {}
        }
        return arr;
    }

    public static JSONObject buildRecordJson(
            long requestId,
            long startedAtMs,
            Long durationMs,
            String state,
            String stack,
            String method,
            String url,
            List<String[]> reqHeaders,
            DecodedBody reqBody,
            String reqContentType,
            Integer statusCode,
            String statusMessage,
            List<String[]> respHeaders,
            DecodedBody respBody,
            String respContentType,
            String error
    ) {
        return buildRecordJson(
                requestId,
                startedAtMs,
                durationMs,
                state,
                stack,
                method,
                url,
                reqHeaders,
                null,
                reqBody,
                reqContentType,
                statusCode,
                statusMessage,
                respHeaders,
                respBody,
                respContentType,
                error
        );
    }

    public static JSONObject buildRecordJson(
            long requestId,
            long startedAtMs,
            Long durationMs,
            String state,
            String stack,
            String method,
            String url,
            List<String[]> reqHeaders,
            String reqHeadersStage,
            DecodedBody reqBody,
            String reqContentType,
            Integer statusCode,
            String statusMessage,
            List<String[]> respHeaders,
            DecodedBody respBody,
            String respContentType,
            String error
    ) {
        JSONObject obj = new JSONObject();
        try {
            obj.put("request_id", requestId);
            obj.put("started_at_ms", startedAtMs);
            obj.put("tz_offset_ms", TimeZone.getDefault().getOffset(startedAtMs));
            if (durationMs != null) obj.put("duration_ms", durationMs);
            obj.put("state", state);
            obj.put("stack", stack);
            obj.put("method", method != null ? method : "GET");
            obj.put("url", url != null ? url : "");
            obj.put("request_headers", headersToJson(reqHeaders));
            if (reqHeadersStage != null && !reqHeadersStage.isEmpty()) {
                obj.put("request_headers_stage", reqHeadersStage);
            }
            if (reqBody != null) {
                if (reqBody.text != null) obj.put("request_body", reqBody.text);
                obj.put("request_body_bytes", reqBody.totalBytes);
                obj.put("request_body_truncated", reqBody.truncated);
                obj.put("request_body_binary", reqBody.binary);
            }
            if (reqContentType != null && !reqContentType.isEmpty()) {
                obj.put("request_content_type", reqContentType);
            }
            if (statusCode != null) obj.put("status_code", statusCode);
            if (statusMessage != null && !statusMessage.isEmpty()) {
                obj.put("status_message", statusMessage);
            }
            obj.put("response_headers", headersToJson(respHeaders));
            if (respBody != null) {
                if (respBody.text != null) obj.put("response_body", respBody.text);
                obj.put("response_body_bytes", respBody.totalBytes);
                obj.put("response_body_truncated", respBody.truncated);
                obj.put("response_body_binary", respBody.binary);
            }
            if (respContentType != null && !respContentType.isEmpty()) {
                obj.put("response_content_type", respContentType);
            }
            if (error != null && !error.isEmpty()) {
                obj.put("error", error);
            }
        } catch (Throwable ignored) {}
        return obj;
    }

    /** Builds a lightweight live update omitting request headers/body already sent in Pending. */
    public static JSONObject buildDeltaUpdateJson(
            long requestId,
            long startedAtMs,
            Long durationMs,
            String state,
            String stack,
            String method,
            String url,
            Integer statusCode,
            String statusMessage,
            List<String[]> respHeaders,
            DecodedBody respBody,
            String respContentType,
            String error
    ) {
        return buildDeltaUpdateJson(
                requestId,
                startedAtMs,
                durationMs,
                state,
                stack,
                method,
                url,
                null,
                null,
                statusCode,
                statusMessage,
                respHeaders,
                respBody,
                respContentType,
                error
        );
    }

    /**
     * Builds a lightweight live update omitting request body already sent in Pending, while
     * optionally carrying updated wire-level request headers and stage metadata.
     */
    public static JSONObject buildDeltaUpdateJson(
            long requestId,
            long startedAtMs,
            Long durationMs,
            String state,
            String stack,
            String method,
            String url,
            List<String[]> reqHeaders,
            String reqHeadersStage,
            Integer statusCode,
            String statusMessage,
            List<String[]> respHeaders,
            DecodedBody respBody,
            String respContentType,
            String error
    ) {
        JSONObject obj = buildRecordJson(
                requestId,
                startedAtMs,
                durationMs,
                state,
                stack,
                method,
                url,
                reqHeaders,
                reqHeadersStage,
                null,
                null,
                statusCode,
                statusMessage,
                respHeaders,
                respBody,
                respContentType,
                error
        );
        try {
            obj.put("delta_update", true);
        } catch (Throwable ignored) {}
        return obj;
    }

    public static List<String[]> copyHeaders(List<String[]> src) {
        return src == null ? new ArrayList<>() : new ArrayList<>(src);
    }
}
