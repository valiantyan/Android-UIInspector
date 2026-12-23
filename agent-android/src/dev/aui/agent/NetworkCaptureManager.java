package dev.aui.agent;

import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.TimeZone;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.zip.GZIPInputStream;

/**
 * Coordinates in-process HTTP/HTTPS capture (OkHttp + HttpURLConnection) with bounded
 * memory budgets (2 MB per text body, 32 MB total retained body budget, max 500 records).
 */
public final class NetworkCaptureManager {
    private static final String TAG = "AuiAgentNet";
    public static final int MAX_RECORDS = 500;
    public static final int MAX_TEXT_BODY_BYTES = 2 * 1024 * 1024;
    public static final long MAX_TOTAL_BODY_BYTES = 32L * 1024L * 1024L;
    private static final long RESCAN_MIN_INTERVAL_MS = 5000L;

    public interface Listener {
        void onNetworkRecord(JSONObject recordJson);
    }

    private static final class StoredEntry {
        final long requestId;
        JSONObject json;
        long bodyBytesCost;

        StoredEntry(long requestId, JSONObject json, long bodyBytesCost) {
            this.requestId = requestId;
            this.json = json;
            this.bodyBytesCost = bodyBytesCost;
        }
    }

    private static final AtomicBoolean INSTALLED = new AtomicBoolean(false);
    private static final AtomicBoolean CAPTURING = new AtomicBoolean(true);
    private static final AtomicLong NEXT_ID = new AtomicLong(1);
    private static final AtomicLong LAST_RESCAN_MS = new AtomicLong(0);

    private static final Object LOCK = new Object();
    private static final ArrayDeque<StoredEntry> HISTORY = new ArrayDeque<>();
    private static long totalBodyBytes = 0L;
    private static volatile Listener activeListener = null;

    private NetworkCaptureManager() {}

    public static void ensureInstalledAsync() {
        if (!INSTALLED.compareAndSet(false, true)) {
            return;
        }
        Thread t = new Thread(() -> {
            try {
                boolean urlOk = UrlConnectionHook.install();
                int okHttpCount = OkHttpHook.installOrScan();
                LAST_RESCAN_MS.set(System.currentTimeMillis());
                Log.i(TAG, "Network hooks installed: urlConnection=" + urlOk + ", okHttpClients=" + okHttpCount);
                // One delayed follow-up scan to catch lazy DI/Retrofit singletons created right after startup
                if (okHttpCount == 0) {
                    try {
                        Thread.sleep(2500);
                    } catch (InterruptedException ignored) {}
                    int later = OkHttpHook.installOrScan();
                    LAST_RESCAN_MS.set(System.currentTimeMillis());
                    if (later > 0) {
                        Log.i(TAG, "Delayed OkHttp scan hooked " + later + " client(s)");
                    }
                }
            } catch (Throwable err) {
                Log.w(TAG, "Network hook install error", err);
            }
        }, "AuiNetInstall");
        t.setDaemon(true);
        t.start();
    }

    public static void rescanOkHttpDebouncedAsync() {
        if (!CAPTURING.get()) return;
        long now = System.currentTimeMillis();
        long prev = LAST_RESCAN_MS.get();
        if (now - prev < RESCAN_MIN_INTERVAL_MS) return;
        if (!LAST_RESCAN_MS.compareAndSet(prev, now)) return;

        Thread t = new Thread(() -> {
            try {
                int added = OkHttpHook.installOrScan();
                if (added > 0) {
                    Log.i(TAG, "Rescanned OkHttp and hooked " + added + " new client(s)");
                }
            } catch (Throwable ignored) {}
        }, "AuiNetRescan");
        t.setDaemon(true);
        t.start();
    }

    public static boolean isCapturing() {
        return CAPTURING.get();
    }

    public static void setCapturing(boolean enabled) {
        CAPTURING.set(enabled);
        if (enabled) {
            ensureInstalledAsync();
            rescanOkHttpDebouncedAsync();
        }
    }

    public static long nextRequestId() {
        return NEXT_ID.getAndIncrement();
    }

    public static void setListener(Listener listener) {
        activeListener = listener;
    }

    public static void clearListener(Listener listener) {
        if (activeListener == listener) {
            activeListener = null;
        }
    }

    public static void clearHistory() {
        synchronized (LOCK) {
            HISTORY.clear();
            totalBodyBytes = 0L;
        }
    }

    public static JSONArray snapshotHistoryJson() {
        JSONArray arr = new JSONArray();
        synchronized (LOCK) {
            for (StoredEntry entry : HISTORY) {
                arr.put(entry.json);
            }
        }
        return arr;
    }

    public static void emitRecord(JSONObject recordJson, long requestId, long bodyCostBytes) {
        if (!CAPTURING.get()) {
            return;
        }
        synchronized (LOCK) {
            StoredEntry existing = null;
            for (StoredEntry entry : HISTORY) {
                if (entry.requestId == requestId) {
                    existing = entry;
                    break;
                }
            }
            if (existing != null) {
                totalBodyBytes = Math.max(0L, totalBodyBytes - existing.bodyBytesCost);
                existing.json = recordJson;
                existing.bodyBytesCost = bodyCostBytes;
                totalBodyBytes += bodyCostBytes;
            } else {
                HISTORY.addLast(new StoredEntry(requestId, recordJson, bodyCostBytes));
                totalBodyBytes += bodyCostBytes;
            }
            while (HISTORY.size() > MAX_RECORDS || (HISTORY.size() > 1 && totalBodyBytes > MAX_TOTAL_BODY_BYTES)) {
                StoredEntry evicted = HISTORY.pollFirst();
                if (evicted != null) {
                    totalBodyBytes = Math.max(0L, totalBodyBytes - evicted.bodyBytesCost);
                }
            }
        }
        Listener listener = activeListener;
        if (listener != null) {
            try {
                listener.onNetworkRecord(recordJson);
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
        if (isGzipEncoded(contentEncoding, data)) {
            byte[] gunzipped = tryGunzipBounded(data, MAX_TEXT_BODY_BYTES + 1);
            if (gunzipped != null) {
                data = gunzipped;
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

        int safeLen = trimUtf8Continuation(data, effectiveLen);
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

    private static byte[] tryGunzipBounded(byte[] compressed, int limit) {
        try (GZIPInputStream gis = new GZIPInputStream(new ByteArrayInputStream(compressed))) {
            ByteArrayOutputStream out = new ByteArrayOutputStream(Math.min(compressed.length * 2, 65536));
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
                    break;
                }
            }
            return out.toByteArray();
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static int trimUtf8Continuation(byte[] data, int len) {
        if (len >= data.length || len <= 0) return len;
        int end = len;
        while (end > 0 && (data[end] & 0xC0) == 0x80) {
            end--;
        }
        return end > 0 ? end : len;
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

    public static List<String[]> copyHeaders(List<String[]> src) {
        return src == null ? new ArrayList<>() : new ArrayList<>(src);
    }
}
