package dev.aui.agent;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.nio.charset.StandardCharsets;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Locale;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.zip.GZIPInputStream;
import java.util.zip.Inflater;

/**
 * Zero-dependency streaming network Tee for OkHttp 3/4/5 and unknown-length uploads:
 * - Wraps {@code okio.Source} via JDK {@link Proxy} using a 32 KiB chunked buffer pool so response
 *   bodies stream non-blockingly with at most 2 MiB captured, then pure 0-alloc passthrough.
 * - Falls back automatically when obfuscated apps lack standard {@code okio.Source} signatures.
 * - Provides {@link BoundedCountingSink} locking unknown-length uploads to a strict 2 MiB cap
 *   while counting exact total bytes and never consuming one-shot streams.
 */
public final class StreamingNetworkTee {
    public static final int CHUNK_SIZE = 32 * 1024;
    private static final int MAX_POOLED_CHUNKS = 8;

    private static final Object POOL_LOCK = new Object();
    private static final ArrayDeque<byte[]> CHUNK_POOL = new ArrayDeque<>(MAX_POOLED_CHUNKS);

    private StreamingNetworkTee() {}

    static byte[] acquireChunk() {
        synchronized (POOL_LOCK) {
            byte[] reused = CHUNK_POOL.pollFirst();
            if (reused != null && reused.length == CHUNK_SIZE) {
                return reused;
            }
        }
        return new byte[CHUNK_SIZE];
    }

    static void recycleChunk(byte[] chunk) {
        if (chunk == null || chunk.length != CHUNK_SIZE) return;
        synchronized (POOL_LOCK) {
            if (CHUNK_POOL.size() < MAX_POOLED_CHUNKS) {
                CHUNK_POOL.addFirst(chunk);
            }
        }
    }

    public static void clearPool() {
        synchronized (POOL_LOCK) {
            CHUNK_POOL.clear();
        }
    }

    /**
     * Non-flattening 32 KiB chunk list storing up to 2 MiB of raw UTF-8 bytes with zero
     * doubling reallocations and zero UTF-16 String expansion.
     */
    public static final class ChunkedBytes {
        private final ArrayList<byte[]> chunks = new ArrayList<>(4);
        private final int maxBytes;
        private int totalLen = 0;

        public ChunkedBytes(int maxBytes) {
            this.maxBytes = Math.max(0, maxBytes);
        }

        public static ChunkedBytes wrapSingle(byte[] data) {
            if (data == null || data.length == 0) return new ChunkedBytes(0);
            ChunkedBytes cb = new ChunkedBytes(data.length);
            cb.chunks.add(data);
            cb.totalLen = data.length;
            return cb;
        }

        public int length() {
            return totalLen;
        }

        public boolean isEmpty() {
            return totalLen == 0;
        }

        public int remainingCapacity() {
            return Math.max(0, maxBytes - totalLen);
        }

        public int append(byte[] src, int off, int len) {
            if (src == null || len <= 0 || totalLen >= maxBytes) return 0;
            int toCopy = Math.min(len, maxBytes - totalLen);
            int written = 0;
            while (written < toCopy) {
                int chunkIdx = totalLen / CHUNK_SIZE;
                int chunkOff = totalLen % CHUNK_SIZE;
                byte[] chunk;
                if (chunkIdx < chunks.size()) {
                    chunk = chunks.get(chunkIdx);
                } else {
                    chunk = acquireChunk();
                    chunks.add(chunk);
                }
                int space = chunk.length - chunkOff;
                int step = Math.min(toCopy - written, space);
                System.arraycopy(src, off + written, chunk, chunkOff, step);
                totalLen += step;
                written += step;
            }
            return written;
        }

        public byte byteAt(int index) {
            if (chunks.size() == 1 && chunks.get(0).length != CHUNK_SIZE) {
                return chunks.get(0)[index];
            }
            return chunks.get(index / CHUNK_SIZE)[index % CHUNK_SIZE];
        }

        public void trimTo(int newLength) {
            if (newLength >= 0 && newLength < totalLen) {
                totalLen = newLength;
            }
        }

        public boolean hasGzipMagic() {
            return totalLen >= 2 && byteAt(0) == (byte) 0x1F && byteAt(1) == (byte) 0x8B;
        }

        public boolean looksBinary() {
            int check = Math.min(totalLen, 512);
            if (check <= 0) return false;
            int suspicious = 0;
            for (int i = 0; i < check; i++) {
                int b = byteAt(i) & 0xFF;
                if (b == 0) return true;
                if (b < 0x09 || (b > 0x0D && b < 0x20)) suspicious++;
            }
            return suspicious * 10 > check;
        }

        /** Writes byte range [off, off + len) directly to {@code out} without flattening. */
        public void writeRange(OutputStream out, int off, int len) throws IOException {
            if (len <= 0 || off >= totalLen) return;
            int end = Math.min(totalLen, off + len);
            if (chunks.size() == 1 && chunks.get(0).length != CHUNK_SIZE) {
                out.write(chunks.get(0), off, end - off);
                return;
            }
            int pos = off;
            while (pos < end) {
                int chunkIdx = pos / CHUNK_SIZE;
                int chunkOff = pos % CHUNK_SIZE;
                byte[] chunk = chunks.get(chunkIdx);
                int step = Math.min(end - pos, chunk.length - chunkOff);
                out.write(chunk, chunkOff, step);
                pos += step;
            }
        }

        public void writeRangeToBaos(WindowCollector.ExposedBaos out, int off, int len) {
            if (len <= 0 || off >= totalLen) return;
            int end = Math.min(totalLen, off + len);
            if (chunks.size() == 1 && chunks.get(0).length != CHUNK_SIZE) {
                out.write(chunks.get(0), off, end - off);
                return;
            }
            int pos = off;
            while (pos < end) {
                int chunkIdx = pos / CHUNK_SIZE;
                int chunkOff = pos % CHUNK_SIZE;
                byte[] chunk = chunks.get(chunkIdx);
                int step = Math.min(end - pos, chunk.length - chunkOff);
                out.write(chunk, chunkOff, step);
                pos += step;
            }
        }

        /** Only used for legacy v1 JSON reconstruction or small test assertions. */
        public byte[] toByteArray() {
            if (totalLen == 0) return new byte[0];
            if (chunks.size() == 1 && chunks.get(0).length == totalLen) {
                return chunks.get(0);
            }
            byte[] out = new byte[totalLen];
            int pos = 0;
            for (int i = 0; i < chunks.size() && pos < totalLen; i++) {
                byte[] c = chunks.get(i);
                int step = Math.min(totalLen - pos, c.length);
                System.arraycopy(c, 0, out, pos, step);
                pos += step;
            }
            return out;
        }

        public String toUtf8String() {
            if (totalLen == 0) return "";
            byte[] flat = toByteArray();
            return new String(flat, 0, flat.length, StandardCharsets.UTF_8);
        }

        public InputStream openInputStream() {
            if (chunks.size() == 1) {
                return new ByteArrayInputStream(chunks.get(0), 0, totalLen);
            }
            return new InputStream() {
                private int pos = 0;

                @Override
                public int read() {
                    if (pos >= totalLen) return -1;
                    return byteAt(pos++) & 0xFF;
                }

                @Override
                public int read(byte[] b, int off, int len) {
                    if (pos >= totalLen) return -1;
                    int step = Math.min(len, totalLen - pos);
                    int written = 0;
                    while (written < step) {
                        int ci = pos / CHUNK_SIZE;
                        int co = pos % CHUNK_SIZE;
                        byte[] c = chunks.get(ci);
                        int n = Math.min(step - written, c.length - co);
                        System.arraycopy(c, co, b, off + written, n);
                        pos += n;
                        written += n;
                    }
                    return written;
                }
            };
        }

        /** Recycles full-sized 32 KiB chunks back to the bounded pool when evicted from history. */
        public void recycleToPool() {
            for (int i = 0; i < chunks.size(); i++) {
                recycleChunk(chunks.get(i));
            }
            chunks.clear();
            totalLen = 0;
        }
    }

    /** Raw UTF-8 captured body avoiding UTF-16 {@link String} and JSON-in-JSON escaping. */
    public static final class RawBody {
        public final ChunkedBytes utf8Chunks;
        public final long totalBytes;
        public final boolean truncated;
        public final boolean binary;

        public RawBody(ChunkedBytes utf8Chunks, long totalBytes, boolean truncated, boolean binary) {
            this.utf8Chunks = utf8Chunks;
            this.totalBytes = totalBytes;
            this.truncated = truncated;
            this.binary = binary;
        }

        public int capturedBytes() {
            return utf8Chunks != null ? utf8Chunks.length() : 0;
        }
    }

    /**
     * Bounded counting sink capping captured bytes strictly at {@code maxCaptureBytes} (2 MiB)
     * while counting exact total bytes written and discarding excess with zero allocations.
     */
    public static final class BoundedCountingSink extends OutputStream {
        private final ChunkedBytes buffer;
        private final int maxCaptureBytes;
        private long totalWritten = 0L;
        private boolean truncated = false;

        public BoundedCountingSink(int maxCaptureBytes) {
            this.maxCaptureBytes = Math.max(0, maxCaptureBytes);
            this.buffer = new ChunkedBytes(this.maxCaptureBytes);
        }

        @Override
        public void write(int b) {
            totalWritten++;
            if (buffer.length() < maxCaptureBytes) {
                buffer.append(new byte[]{(byte) b}, 0, 1);
            } else {
                truncated = true;
            }
        }

        @Override
        public void write(byte[] b, int off, int len) {
            if (b == null || len <= 0) return;
            totalWritten += len;
            int rem = buffer.remainingCapacity();
            if (rem > 0) {
                int toCopy = Math.min(rem, len);
                buffer.append(b, off, toCopy);
                if (len > toCopy) {
                    truncated = true;
                }
            } else {
                truncated = true;
            }
        }

        public long totalWritten() {
            return totalWritten;
        }

        public boolean isTruncated() {
            return truncated;
        }

        public ChunkedBytes capturedChunks() {
            return buffer;
        }

        /** Wraps this sink as a dynamic JDK Proxy implementing {@code okio.Sink} when available. */
        public Object asOkioSinkProxy(ClassLoader appCl) {
            if (appCl == null) return null;
            try {
                Class<?> sinkCls = Class.forName("okio.Sink", false, appCl);
                Class<?> timeoutCls = Class.forName("okio.Timeout", false, appCl);
                Object noneTimeout = null;
                try {
                    noneTimeout = timeoutCls.getField("NONE").get(null);
                } catch (Throwable ignored) {}
                final Object timeoutObj = noneTimeout;
                return Proxy.newProxyInstance(appCl, new Class<?>[]{sinkCls}, new InvocationHandler() {
                    @Override
                    public Object invoke(Object proxy, Method method, Object[] args) throws Throwable {
                        String m = method.getName();
                        if ("write".equals(m) && args != null && args.length == 2
                                && args[0] != null && args[1] instanceof Long) {
                            Object srcBuf = args[0];
                            long byteCount = (Long) args[1];
                            if (byteCount <= 0L) return null;
                            long before = totalWritten;
                            int rem = buffer.remainingCapacity();
                            if (rem > 0) {
                                long toCopy = Math.min(rem, byteCount);
                                copyFromOkioBuffer(srcBuf, 0L, toCopy, BoundedCountingSink.this);
                                if (byteCount > toCopy) {
                                    truncated = true;
                                }
                            } else {
                                truncated = true;
                            }
                            totalWritten = before + byteCount;
                            skipOkioBuffer(srcBuf, byteCount);
                            return null;
                        }
                        if ("timeout".equals(m)) return timeoutObj;
                        if ("flush".equals(m) || "close".equals(m)) return null;
                        if ("equals".equals(m) && args != null && args.length == 1) return proxy == args[0];
                        if ("hashCode".equals(m)) return System.identityHashCode(proxy);
                        if ("toString".equals(m)) return "AuiBoundedCountingSink";
                        return null;
                    }
                });
            } catch (Throwable ignored) {
                return null;
            }
        }
    }

    public interface TeeCompletionCallback {
        void onStreamComplete(RawBody body);
    }

    /** Zero-copy UTF-8 body decoder retaining 32 KiB chunks without UTF-16 String allocation. */
    public static RawBody decodeRawBody(
            ChunkedBytes raw,
            long reportedLength,
            boolean alreadyTruncated,
            String contentType,
            String contentEncoding
    ) {
        if (NetworkCaptureManager.isBinaryContentType(contentType)) {
            long sz = reportedLength >= 0 ? reportedLength : (raw != null ? raw.length() : 0L);
            return new RawBody(null, sz, false, true);
        }
        if (raw == null || raw.isEmpty()) {
            return new RawBody(null, Math.max(0L, reportedLength), false, false);
        }

        ChunkedBytes data = raw;
        boolean truncated = alreadyTruncated;
        boolean[] decompTrunc = new boolean[1];
        if (isGzipEncoded(contentEncoding, data)) {
            ChunkedBytes gunzipped = tryGunzipBoundedChunked(
                    data, NetworkCaptureManager.MAX_TEXT_BODY_BYTES, decompTrunc);
            if (gunzipped != null) {
                data = gunzipped;
                if (decompTrunc[0]) truncated = true;
            }
        } else if (isDeflateEncoded(contentEncoding)) {
            ChunkedBytes inflated = tryInflateBoundedChunked(
                    data, NetworkCaptureManager.MAX_TEXT_BODY_BYTES, decompTrunc);
            if (inflated != null) {
                data = inflated;
                if (decompTrunc[0]) truncated = true;
            }
        }

        if (data.length() > NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
            data.trimTo(NetworkCaptureManager.MAX_TEXT_BODY_BYTES);
            truncated = true;
        }
        if ((contentType == null || contentType.isEmpty()) && data.looksBinary()) {
            long sz = reportedLength > 0 ? reportedLength : data.length();
            return new RawBody(null, sz, false, true);
        }
        int safeLen = trimUtf8ContinuationChunked(data, data.length(), truncated);
        data.trimTo(safeLen);
        long total = Math.max(reportedLength, data.length());
        return new RawBody(data, total, truncated, false);
    }

    static int trimUtf8ContinuationChunked(ChunkedBytes data, int len, boolean truncated) {
        if (len <= 0) return 0;
        if (len > data.length()) len = data.length();
        if (!truncated && len == data.length()) return len;
        if ((data.byteAt(len - 1) & 0x80) == 0) return len;

        int i = len - 1;
        while (i > 0 && (len - i) < 4 && (data.byteAt(i) & 0xC0) == 0x80) {
            i--;
        }
        int lead = data.byteAt(i) & 0xFF;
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

    private static boolean isGzipEncoded(String contentEncoding, ChunkedBytes data) {
        if (!data.hasGzipMagic()) return false;
        return contentEncoding == null || contentEncoding.toLowerCase(Locale.US).contains("gzip");
    }

    private static boolean isDeflateEncoded(String contentEncoding) {
        return contentEncoding != null && contentEncoding.toLowerCase(Locale.US).contains("deflate");
    }

    private static ChunkedBytes tryGunzipBoundedChunked(ChunkedBytes compressed, int limit, boolean[] outTrunc) {
        ChunkedBytes out = new ChunkedBytes(limit);
        byte[] tmp = acquireChunk();
        try (GZIPInputStream gis = new GZIPInputStream(compressed.openInputStream())) {
            int n;
            while ((n = gis.read(tmp, 0, Math.min(tmp.length, 8192))) > 0) {
                int rem = out.remainingCapacity();
                if (rem > 0) {
                    int w = Math.min(n, rem);
                    out.append(tmp, 0, w);
                    if (n > w) {
                        if (outTrunc != null) outTrunc[0] = true;
                        break;
                    }
                } else {
                    if (outTrunc != null) outTrunc[0] = true;
                    break;
                }
            }
            return out;
        } catch (Throwable ignored) {
            if (!out.isEmpty()) {
                if (outTrunc != null) outTrunc[0] = true;
                return out;
            }
            return null;
        } finally {
            recycleChunk(tmp);
        }
    }

    private static ChunkedBytes tryInflateBoundedChunked(ChunkedBytes compressed, int limit, boolean[] outTrunc) {
        byte[] flat = compressed.toByteArray();
        ChunkedBytes zlib = inflateMode(flat, limit, false, outTrunc);
        if (zlib != null) return zlib;
        return inflateMode(flat, limit, true, outTrunc);
    }

    private static ChunkedBytes inflateMode(byte[] compressed, int limit, boolean nowrap, boolean[] outTrunc) {
        Inflater inflater = new Inflater(nowrap);
        ChunkedBytes out = new ChunkedBytes(limit);
        byte[] tmp = acquireChunk();
        try {
            inflater.setInput(compressed);
            while (!inflater.finished() && out.remainingCapacity() > 0) {
                int n = inflater.inflate(tmp, 0, Math.min(8192, out.remainingCapacity()));
                if (n > 0) {
                    out.append(tmp, 0, n);
                } else {
                    if (inflater.needsInput() || inflater.needsDictionary()) {
                        if (!inflater.finished() && !out.isEmpty() && outTrunc != null) {
                            outTrunc[0] = true;
                        }
                        break;
                    }
                    break;
                }
            }
            if (out.remainingCapacity() == 0 && !inflater.finished() && outTrunc != null) {
                outTrunc[0] = true;
            }
            return !out.isEmpty() ? out : null;
        } catch (Throwable ignored) {
            if (!out.isEmpty()) {
                if (outTrunc != null) outTrunc[0] = true;
                return out;
            }
            return null;
        } finally {
            inflater.end();
            recycleChunk(tmp);
        }
    }

    private static long readOkioBufferSize(Object buffer) {
        Method sizeM = ReflectCache.findZeroArgMethod(buffer.getClass(), "size");
        if (sizeM == null) return -1L;
        try {
            Object v = sizeM.invoke(buffer);
            return v instanceof Long ? (Long) v : -1L;
        } catch (Throwable ignored) {
            return -1L;
        }
    }

    private static void copyFromOkioBuffer(Object buffer, long offset, long byteCount, OutputStream dst) {
        if (byteCount <= 0L) return;
        Method copyM = ReflectCache.findMethod(buffer.getClass(), "copyTo", OutputStream.class, long.class, long.class);
        if (copyM != null) {
            try {
                copyM.invoke(buffer, dst, offset, byteCount);
                return;
            } catch (Throwable ignored) {}
        }
        // Secondary fallback if custom/test Buffer exposes copyTo(byte[], int, long, int) or readByteArray
        Method readArr = ReflectCache.findZeroArgMethod(buffer.getClass(), "readByteArray");
        if (readArr != null && offset == 0L) {
            try {
                byte[] all = (byte[]) readArr.invoke(buffer);
                if (all != null) {
                    dst.write(all, 0, (int) Math.min(all.length, byteCount));
                }
            } catch (Throwable ignored) {}
        }
    }

    private static void skipOkioBuffer(Object buffer, long byteCount) {
        if (byteCount <= 0L) return;
        Method skipM = ReflectCache.findMethod(buffer.getClass(), "skip", long.class);
        if (skipM != null) {
            try {
                skipM.invoke(buffer, byteCount);
            } catch (Throwable ignored) {}
        }
    }

    /**
     * Wraps an OkHttp Response's {@code okio.Source} with a non-blocking JDK Proxy streaming Tee.
     * Returns the rebuilt Response on success, or {@code null} when obfuscated / incompatible so
     * callers can fall back safely without consuming the original response stream.
     */
    public static Object wrapResponseStreaming(
            Object response,
            Object respBodyObj,
            String contentType,
            String contentEncoding,
            ClassLoader appCl,
            TeeCompletionCallback callback
    ) {
        if (response == null || respBodyObj == null || appCl == null || callback == null) {
            return null;
        }
        if (NetworkCaptureManager.isBinaryContentType(contentType)) {
            return null;
        }
        try {
            Class<?> sourceCls = Class.forName("okio.Source", false, appCl);
            Class<?> bufferedSourceCls = Class.forName("okio.BufferedSource", false, appCl);
            Class<?> okioCls = Class.forName("okio.Okio", false, appCl);
            Class<?> mediaTypeCls = Class.forName("okhttp3.MediaType", false, appCl);
            Class<?> respBodyCls = Class.forName("okhttp3.ResponseBody", false, appCl);

            Method okioBufferM = ReflectCache.findMethod(okioCls, "buffer", sourceCls);
            Method sourceM = ReflectCache.findZeroArgMethod(respBodyObj.getClass(), "source");
            Method newBuilderM = ReflectCache.findZeroArgMethod(response.getClass(), "newBuilder");
            Method createBodyM = resolveCreateResponseBodyMethod(respBodyCls, mediaTypeCls, bufferedSourceCls);
            if (okioBufferM == null || sourceM == null || newBuilderM == null || createBodyM == null) {
                return null;
            }

            Object realSource = sourceM.invoke(respBodyObj);
            if (realSource == null) return null;
            Method readM = ReflectCache.findMethod(realSource.getClass(), "read",
                    Class.forName("okio.Buffer", false, appCl), long.class);
            if (readM == null) return null;

            Object mediaTypeObj = ReflectCache.invokeZeroArg(respBodyObj, "contentType");
            Object lenObj = ReflectCache.invokeZeroArg(respBodyObj, "contentLength");
            long reportedLen = lenObj instanceof Long ? (Long) lenObj : -1L;

            TeeSourceHandler handler = new TeeSourceHandler(
                    realSource, readM, reportedLen, contentType, contentEncoding, callback);
            Object proxySource = Proxy.newProxyInstance(appCl, new Class<?>[]{sourceCls}, handler);
            Object wrappedBufferedSource = okioBufferM.invoke(null, proxySource);
            if (wrappedBufferedSource == null) return null;

            Object wrappedBody = invokeCreateResponseBody(
                    createBodyM, respBodyCls, mediaTypeObj, reportedLen, wrappedBufferedSource);
            if (wrappedBody == null) return null;

            Object builder = newBuilderM.invoke(response);
            if (builder == null) return null;
            Method bodySetter = ReflectCache.findMethod(builder.getClass(), "body", respBodyCls);
            Method buildM = ReflectCache.findZeroArgMethod(builder.getClass(), "build");
            if (bodySetter == null || buildM == null) return null;
            builder = bodySetter.invoke(builder, wrappedBody);
            return buildM.invoke(builder);
        } catch (Throwable ignored) {
            // Safe obfuscation / signature mismatch fallback: caller keeps original untouched response
            return null;
        }
    }

    /** Creates a standalone Proxy okio.Source Tee (usable by Host-JVM benchmarks & unit tests). */
    static Object createProxySourceTee(
            Object realSource,
            Class<?> sourceInterface,
            Class<?> bufferClass,
            ClassLoader cl,
            long reportedLen,
            String contentType,
            String contentEncoding,
            TeeCompletionCallback callback
    ) {
        Method readM = ReflectCache.findMethod(realSource.getClass(), "read", bufferClass, long.class);
        if (readM == null) return null;
        TeeSourceHandler handler = new TeeSourceHandler(
                realSource, readM, reportedLen, contentType, contentEncoding, callback);
        return Proxy.newProxyInstance(cl, new Class<?>[]{sourceInterface}, handler);
    }

    private static Method resolveCreateResponseBodyMethod(
            Class<?> respBodyCls,
            Class<?> mediaTypeCls,
            Class<?> bufferedSourceCls
    ) {
        Method m = ReflectCache.findMethod(respBodyCls, "create", mediaTypeCls, long.class, bufferedSourceCls);
        if (m != null) return m;
        return ReflectCache.findMethod(respBodyCls, "create", bufferedSourceCls, mediaTypeCls, long.class);
    }

    private static Object invokeCreateResponseBody(
            Method createM,
            Class<?> respBodyCls,
            Object mediaTypeObj,
            long contentLength,
            Object bufferedSource
    ) throws Exception {
        Class<?>[] p = createM.getParameterTypes();
        if (p.length == 3 && p[1] == long.class) {
            return createM.invoke(null, mediaTypeObj, contentLength, bufferedSource);
        }
        return createM.invoke(null, bufferedSource, mediaTypeObj, contentLength);
    }

    private static final class TeeSourceHandler implements InvocationHandler {
        private final Object realSource;
        private final Method realReadM;
        private final long reportedLen;
        private final String contentType;
        private final String contentEncoding;
        private final TeeCompletionCallback callback;
        private final ChunkedBytes captured = new ChunkedBytes(NetworkCaptureManager.MAX_TEXT_BODY_BYTES);
        private final OutputStream captureAdapter = new OutputStream() {
            @Override public void write(int b) {
                captured.append(new byte[]{(byte) b}, 0, 1);
            }
            @Override public void write(byte[] b, int off, int len) {
                captured.append(b, off, len);
            }
        };
        private final AtomicBoolean finalized = new AtomicBoolean(false);
        private long totalSeen = 0L;
        private boolean capped = false;
        private boolean truncated = false;

        TeeSourceHandler(
                Object realSource,
                Method realReadM,
                long reportedLen,
                String contentType,
                String contentEncoding,
                TeeCompletionCallback callback
        ) {
            this.realSource = realSource;
            this.realReadM = realReadM;
            this.reportedLen = reportedLen;
            this.contentType = contentType;
            this.contentEncoding = contentEncoding;
            this.callback = callback;
        }

        private void finishOnce() {
            if (!finalized.compareAndSet(false, true)) return;
            try {
                long total = Math.max(reportedLen, totalSeen);
                RawBody rawBody = decodeRawBody(captured, total, truncated, contentType, contentEncoding);
                callback.onStreamComplete(rawBody);
            } catch (OutOfMemoryError oom) {
                ProbeCircuitBreaker.recordOom(oom);
            } catch (Throwable ignored) {}
        }

        @Override
        public Object invoke(Object proxy, Method method, Object[] args) throws Throwable {
            String m = method.getName();
            if ("read".equals(m) && args != null && args.length == 2 && args[0] != null) {
                Object sink = args[0];
                long beforeSize = capped ? -1L : readOkioBufferSize(sink);
                long bytesRead;
                try {
                    bytesRead = (Long) realReadM.invoke(realSource, args[0], args[1]);
                } catch (InvocationTargetException ite) {
                    finishOnce();
                    throw ite.getCause() != null ? ite.getCause() : ite;
                }
                if (bytesRead > 0L) {
                    totalSeen += bytesRead;
                    if (!capped && NetworkCaptureManager.isCapturing() && beforeSize >= 0L) {
                        int rem = captured.remainingCapacity();
                        if (rem > 0) {
                            long toCopy = Math.min(rem, bytesRead);
                            copyFromOkioBuffer(sink, beforeSize, toCopy, captureAdapter);
                            if (bytesRead > toCopy || captured.remainingCapacity() == 0) {
                                if (bytesRead > toCopy) truncated = true;
                                if (captured.remainingCapacity() == 0) capped = true;
                            }
                        } else {
                            capped = true;
                            truncated = true;
                        }
                    } else if (capped) {
                        truncated = true;
                    }
                } else if (bytesRead == -1L) {
                    finishOnce();
                }
                return bytesRead;
            }
            if ("close".equals(m)) {
                try {
                    Method closeM = ReflectCache.findZeroArgMethod(realSource.getClass(), "close");
                    if (closeM != null) closeM.invoke(realSource);
                } catch (InvocationTargetException ite) {
                    throw ite.getCause() != null ? ite.getCause() : ite;
                } finally {
                    finishOnce();
                }
                return null;
            }
            if ("timeout".equals(m)) {
                Method timeoutM = ReflectCache.findZeroArgMethod(realSource.getClass(), "timeout");
                return timeoutM != null ? timeoutM.invoke(realSource) : null;
            }
            if ("equals".equals(m) && args != null && args.length == 1) {
                return proxy == args[0];
            }
            if ("hashCode".equals(m)) return System.identityHashCode(proxy);
            if ("toString".equals(m)) return "AuiStreamingOkioSourceTee";
            return null;
        }
    }
}
