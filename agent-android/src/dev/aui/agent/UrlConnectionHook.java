package dev.aui.agent;

import android.util.Log;

import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.FilterInputStream;
import java.io.FilterOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.HttpURLConnection;
import java.net.ProtocolException;
import java.net.Proxy;
import java.net.URL;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.security.Permission;
import java.security.Principal;
import java.security.cert.Certificate;
import java.util.ArrayList;
import java.util.Hashtable;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

import javax.net.ssl.HostnameVerifier;
import javax.net.ssl.HttpsURLConnection;
import javax.net.ssl.SSLPeerUnverifiedException;
import javax.net.ssl.SSLSocketFactory;

/**
 * Intercepts HttpURLConnection / HttpsURLConnection traffic by wrapping the cached
 * "http" and "https" URLStreamHandler entries in java.net.URL.handlers.
 */
public final class UrlConnectionHook {
    private static final String TAG = "AuiAgentNet";

    private UrlConnectionHook() {}

    @SuppressWarnings("unchecked")
    public static boolean install() {
        try {
            // Ensure default http/https handlers are populated in URL.handlers
            new URL("http://127.0.0.1");
            new URL("https://127.0.0.1");

            Object raw = NativeBridge.getStaticObjectField(URL.class, "handlers", "Ljava/util/Hashtable;");
            if (raw == null) {
                try {
                    Field f = URL.class.getDeclaredField("handlers");
                    f.setAccessible(true);
                    raw = f.get(null);
                } catch (Throwable ignored) {}
            }
            if (!(raw instanceof Hashtable)) {
                Log.w(TAG, "URL.handlers hashtable not accessible");
                return false;
            }
            Hashtable<String, URLStreamHandler> handlers = (Hashtable<String, URLStreamHandler>) raw;
            boolean hookedAny = false;
            for (String proto : new String[]{"http", "https"}) {
                URLStreamHandler orig = handlers.get(proto);
                if (orig != null && !isDelegatingHandler(orig)) {
                    handlers.put(proto, new DelegatingStreamHandler(proto, orig));
                    hookedAny = true;
                } else if (orig != null) {
                    hookedAny = true;
                }
            }
            return hookedAny;
        } catch (Throwable t) {
            Log.w(TAG, "UrlConnectionHook install failed: " + t.getMessage());
            return false;
        }
    }

    private static boolean isDelegatingHandler(URLStreamHandler h) {
        return h instanceof DelegatingStreamHandler
                || DelegatingStreamHandler.class.getName().equals(h.getClass().getName());
    }

    static URLStreamHandler wrapHandlerForTest(String protocol, URLStreamHandler delegate) throws Exception {
        return new DelegatingStreamHandler(protocol, delegate);
    }

    static HttpURLConnection wrapConnectionForTest(HttpURLConnection delegate) {
        if (delegate instanceof HttpsURLConnection) {
            return new TrackingHttpsURLConnection((HttpsURLConnection) delegate);
        }
        return new TrackingHttpURLConnection(delegate);
    }

    static final class DelegatingStreamHandler extends URLStreamHandler {
        private final String protocol;
        private final URLStreamHandler delegate;
        private final Method openConn1;
        private final Method openConn2;
        private final Method defaultPortMethod;

        DelegatingStreamHandler(String protocol, URLStreamHandler delegate) throws Exception {
            this.protocol = protocol;
            this.delegate = delegate;
            this.openConn1 = findMethod(delegate.getClass(), "openConnection", URL.class);
            this.openConn2 = findOptionalMethod(delegate.getClass(), "openConnection", URL.class, Proxy.class);
            this.defaultPortMethod = findOptionalMethod(delegate.getClass(), "getDefaultPort");
        }

        private static Method findOptionalMethod(Class<?> cls, String name, Class<?>... params) {
            try {
                return findMethod(cls, name, params);
            } catch (Throwable ignored) {
                return null;
            }
        }

        private static Method findMethod(Class<?> cls, String name, Class<?>... params) throws NoSuchMethodException {
            Class<?> cur = cls;
            while (cur != null) {
                try {
                    Method m = cur.getDeclaredMethod(name, params);
                    m.setAccessible(true);
                    return m;
                } catch (NoSuchMethodException ignored) {
                    cur = cur.getSuperclass();
                }
            }
            throw new NoSuchMethodException(name);
        }

        @Override
        protected int getDefaultPort() {
            if (defaultPortMethod != null) {
                try {
                    Object res = defaultPortMethod.invoke(delegate);
                    if (res instanceof Integer && ((Integer) res) > 0) {
                        return (Integer) res;
                    }
                } catch (Throwable ignored) {}
            }
            if ("https".equalsIgnoreCase(protocol)) return 443;
            if ("http".equalsIgnoreCase(protocol)) return 80;
            return -1;
        }

        @Override
        protected URLConnection openConnection(URL u) throws IOException {
            return wrap(invokeOpen(openConn1, u));
        }

        @Override
        protected URLConnection openConnection(URL u, Proxy p) throws IOException {
            if (openConn2 != null) {
                return wrap(invokeOpen(openConn2, u, p));
            }
            return wrap(invokeOpen(openConn1, u));
        }

        private URLConnection invokeOpen(Method m, Object... args) throws IOException {
            try {
                return (URLConnection) m.invoke(delegate, args);
            } catch (java.lang.reflect.InvocationTargetException ite) {
                Throwable cause = ite.getCause();
                if (cause instanceof IOException) throw (IOException) cause;
                if (cause instanceof RuntimeException) throw (RuntimeException) cause;
                throw new IOException("openConnection failed", cause);
            } catch (Throwable t) {
                throw new IOException("openConnection reflection failed", t);
            }
        }

        private URLConnection wrap(URLConnection conn) {
            if (!NetworkCaptureManager.isCapturing() || conn == null) {
                return conn;
            }
            if (conn instanceof TrackingHttpsURLConnection || conn instanceof TrackingHttpURLConnection) {
                return conn;
            }
            if (conn instanceof HttpsURLConnection) {
                return new TrackingHttpsURLConnection((HttpsURLConnection) conn);
            }
            if (conn instanceof HttpURLConnection) {
                return new TrackingHttpURLConnection((HttpURLConnection) conn);
            }
            return conn;
        }
    }

    /** Shared capture state for both HttpURLConnection and HttpsURLConnection wrappers. */
    private static final class Tracker {
        private final HttpURLConnection delegate;
        private final long requestId;
        private final long startedAtMs;
        private final List<String[]> recordedReqHeaders = new ArrayList<>();
        private ByteArrayOutputStream reqBodyBuf = new ByteArrayOutputStream();
        private NetworkCaptureManager.DecodedBody cachedReqBody = null;
        private long reqBodyBytes = 0;
        private boolean reqBodyTruncated = false;
        private boolean reqBodyBinary = false;
        private String reqContentType = null;

        private final AtomicBoolean pendingEmitted = new AtomicBoolean(false);
        private final AtomicBoolean completedEmitted = new AtomicBoolean(false);
        private final AtomicBoolean bodyCaptured = new AtomicBoolean(false);
        private Integer statusCode = null;
        private String statusMessage = null;
        private List<String[]> respHeaders = new ArrayList<>();
        private String respContentType = null;
        private String respContentEncoding = null;
        private long respReportedLength = -1;

        Tracker(HttpURLConnection delegate) {
            this.delegate = delegate;
            this.requestId = NetworkCaptureManager.nextRequestId();
            this.startedAtMs = System.currentTimeMillis();
        }

        void onSetHeader(String key, String value) {
            if (key == null) return;
            synchronized (recordedReqHeaders) {
                for (int i = recordedReqHeaders.size() - 1; i >= 0; i--) {
                    if (recordedReqHeaders.get(i)[0].equalsIgnoreCase(key)) {
                        recordedReqHeaders.remove(i);
                    }
                }
                recordedReqHeaders.add(new String[]{key, value != null ? value : ""});
            }
            if ("Content-Type".equalsIgnoreCase(key)) {
                reqContentType = value;
                if (NetworkCaptureManager.isBinaryContentType(value)) {
                    reqBodyBinary = true;
                }
            }
        }

        void onAddHeader(String key, String value) {
            if (key == null) return;
            synchronized (recordedReqHeaders) {
                recordedReqHeaders.add(new String[]{key, value != null ? value : ""});
            }
            if ("Content-Type".equalsIgnoreCase(key)) {
                reqContentType = value;
                if (NetworkCaptureManager.isBinaryContentType(value)) {
                    reqBodyBinary = true;
                }
            }
        }

        OutputStream wrapOutputStream(OutputStream raw) {
            return new FilterOutputStream(raw) {
                @Override
                public void write(int b) throws IOException {
                    out.write(b);
                    recordReqByte((byte) b);
                }

                @Override
                public void write(byte[] b, int off, int len) throws IOException {
                    out.write(b, off, len);
                    recordReqBytes(b, off, len);
                }
            };
        }

        private synchronized void recordReqByte(byte b) {
            reqBodyBytes++;
            if (reqBodyBinary || reqBodyBuf == null) return;
            if (reqBodyBuf.size() < NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
                reqBodyBuf.write(b);
            } else {
                reqBodyTruncated = true;
            }
        }

        private synchronized void recordReqBytes(byte[] b, int off, int len) {
            if (len <= 0) return;
            reqBodyBytes += len;
            if (reqBodyBinary || reqBodyBuf == null) return;
            int remaining = NetworkCaptureManager.MAX_TEXT_BODY_BYTES - reqBodyBuf.size();
            if (remaining > 0) {
                int toCopy = Math.min(remaining, len);
                reqBodyBuf.write(b, off, toCopy);
                if (toCopy < len) {
                    reqBodyTruncated = true;
                }
            } else {
                reqBodyTruncated = true;
            }
        }

        private List<String[]> snapshotReqHeaders() {
            synchronized (recordedReqHeaders) {
                if (!recordedReqHeaders.isEmpty()) {
                    return new ArrayList<>(recordedReqHeaders);
                }
            }
            List<String[]> fallback = new ArrayList<>();
            try {
                Map<String, List<String>> props = delegate.getRequestProperties();
                if (props != null) {
                    for (Map.Entry<String, List<String>> e : props.entrySet()) {
                        if (e.getKey() == null || e.getValue() == null) continue;
                        for (String v : e.getValue()) {
                            fallback.add(new String[]{e.getKey(), v});
                        }
                    }
                }
            } catch (Throwable ignored) {}
            return fallback;
        }

        private synchronized NetworkCaptureManager.DecodedBody decodeReqBody(boolean releaseBuffer) {
            if (cachedReqBody != null) {
                if (releaseBuffer) reqBodyBuf = null;
                return cachedReqBody;
            }
            if (reqBodyBytes <= 0) {
                if (releaseBuffer) reqBodyBuf = null;
                return null;
            }
            NetworkCaptureManager.DecodedBody decoded;
            if (reqBodyBinary) {
                decoded = new NetworkCaptureManager.DecodedBody(null, reqBodyBytes, false, true);
            } else if (reqBodyBuf != null) {
                decoded = NetworkCaptureManager.decodeBody(
                        reqBodyBuf.toByteArray(),
                        reqBodyBytes,
                        reqBodyTruncated,
                        reqContentType,
                        null
                );
            } else {
                decoded = null;
            }
            if (releaseBuffer) {
                cachedReqBody = decoded;
                reqBodyBuf = null;
            }
            return decoded;
        }

        void emitPendingOnce() {
            if (!pendingEmitted.compareAndSet(false, true)) return;
            NetworkCaptureManager.DecodedBody reqBody = decodeReqBody(false);
            JSONObject rec = NetworkCaptureManager.buildRecordJson(
                    requestId,
                    startedAtMs,
                    null,
                    "Pending",
                    "HttpURLConnection",
                    delegate.getRequestMethod(),
                    delegate.getURL() != null ? delegate.getURL().toString() : "",
                    snapshotReqHeaders(),
                    OkHttpHook.HEADER_STAGE_APPLICATION,
                    reqBody,
                    reqContentType,
                    null,
                    null,
                    null,
                    null,
                    null,
                    null
            );
            NetworkCaptureManager.emitRecord(rec, requestId, 0L);
        }

        void captureResponseMeta() {
            if (statusCode != null) return;
            try {
                int code = delegate.getResponseCode();
                if (code > 0) {
                    statusCode = code;
                }
            } catch (Throwable ignored) {}
            try {
                statusMessage = delegate.getResponseMessage();
            } catch (Throwable ignored) {}
            try {
                respContentType = delegate.getContentType();
            } catch (Throwable ignored) {}
            try {
                respContentEncoding = delegate.getContentEncoding();
            } catch (Throwable ignored) {}
            try {
                respReportedLength = delegate.getContentLengthLong();
            } catch (Throwable ignored) {}
            try {
                Map<String, List<String>> fields = delegate.getHeaderFields();
                List<String[]> list = new ArrayList<>();
                if (fields != null) {
                    for (Map.Entry<String, List<String>> e : fields.entrySet()) {
                        if (e.getKey() == null || e.getValue() == null) continue;
                        for (String v : e.getValue()) {
                            list.add(new String[]{e.getKey(), v});
                        }
                    }
                }
                respHeaders = list;
            } catch (Throwable ignored) {}
        }

        /**
         * Prevents HEAD / 204 / 304 and 4xx/5xx responses (when caller skips getErrorStream/disconnect)
         * from staying permanently stuck in Pending. If caller later reads getErrorStream(),
         * TeeInputStream updates the record once with the captured error body.
         */
        void completeIfNoBodyExpected() {
            Integer code = statusCode;
            if (code == null) return;
            String method = delegate.getRequestMethod();
            if ("HEAD".equalsIgnoreCase(method) || code == 204 || code == 304) {
                emitCompleted(null, 0L, false, true);
            } else if (code >= 400) {
                boolean hasErrStream = false;
                try {
                    hasErrStream = delegate.getErrorStream() != null;
                } catch (Throwable ignored) {}
                emitCompleted(null, Math.max(0L, respReportedLength), false, !hasErrStream);
            }
        }

        InputStream wrapResponseStream(InputStream raw) {
            if (raw == null) return null;
            captureResponseMeta();
            boolean binary = NetworkCaptureManager.isBinaryContentType(respContentType);
            return new TeeInputStream(raw, binary);
        }

        void emitFailed(Throwable err) {
            if (!completedEmitted.compareAndSet(false, true)) return;
            bodyCaptured.set(true);
            long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
            NetworkCaptureManager.DecodedBody reqBody = decodeReqBody(true);
            String msg = err != null && err.getMessage() != null ? err.getMessage() : String.valueOf(err);
            String method = delegate.getRequestMethod();
            String urlStr = delegate.getURL() != null ? delegate.getURL().toString() : "";
            JSONObject rec = NetworkCaptureManager.buildRecordJson(
                    requestId,
                    startedAtMs,
                    dur,
                    "Failed",
                    "HttpURLConnection",
                    method,
                    urlStr,
                    snapshotReqHeaders(),
                    OkHttpHook.HEADER_STAGE_APPLICATION,
                    reqBody,
                    reqContentType,
                    statusCode,
                    statusMessage,
                    respHeaders,
                    null,
                    respContentType,
                    msg
            );
            JSONObject delta = NetworkCaptureManager.hasActiveListener()
                    ? NetworkCaptureManager.buildDeltaUpdateJson(
                            requestId, startedAtMs, dur, "Failed", "HttpURLConnection", method, urlStr,
                            null, OkHttpHook.HEADER_STAGE_APPLICATION,
                            statusCode, statusMessage, respHeaders, null, respContentType, msg)
                    : null;
            NetworkCaptureManager.emitRecordUpdate(rec, delta, requestId, 0L);
        }

        void emitCompleted(byte[] respBytes, long totalRespBytes, boolean truncated, boolean finalWithBody) {
            if (finalWithBody) {
                if (!bodyCaptured.compareAndSet(false, true)) return;
                completedEmitted.set(true);
            } else {
                if (!completedEmitted.compareAndSet(false, true)) return;
            }
            captureResponseMeta();
            long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
            NetworkCaptureManager.DecodedBody reqBody = decodeReqBody(true);
            long reported = Math.max(respReportedLength, totalRespBytes);
            NetworkCaptureManager.DecodedBody respBody = NetworkCaptureManager.decodeBody(
                    respBytes,
                    reported,
                    truncated,
                    respContentType,
                    respContentEncoding
            );
            String method = delegate.getRequestMethod();
            String urlStr = delegate.getURL() != null ? delegate.getURL().toString() : "";
            JSONObject rec = NetworkCaptureManager.buildRecordJson(
                    requestId,
                    startedAtMs,
                    dur,
                    "Completed",
                    "HttpURLConnection",
                    method,
                    urlStr,
                    snapshotReqHeaders(),
                    OkHttpHook.HEADER_STAGE_APPLICATION,
                    reqBody,
                    reqContentType,
                    statusCode,
                    statusMessage,
                    respHeaders,
                    respBody,
                    respContentType,
                    null
            );
            JSONObject delta = NetworkCaptureManager.hasActiveListener()
                    ? NetworkCaptureManager.buildDeltaUpdateJson(
                            requestId, startedAtMs, dur, "Completed", "HttpURLConnection", method, urlStr,
                            null, OkHttpHook.HEADER_STAGE_APPLICATION,
                            statusCode, statusMessage, respHeaders, respBody, respContentType, null)
                    : null;
            NetworkCaptureManager.emitRecordUpdate(rec, delta, requestId, 0L);
        }

        void onDisconnect() {
            if (pendingEmitted.get() && !completedEmitted.get()) {
                captureResponseMeta();
                if (statusCode != null) {
                    emitCompleted(null, Math.max(0L, respReportedLength), false, true);
                }
            }
            synchronized (this) {
                reqBodyBuf = null;
            }
        }

        private final class TeeInputStream extends FilterInputStream {
            private final boolean binary;
            private ByteArrayOutputStream buf;
            private long totalRead = 0L;
            private boolean truncated = false;
            private boolean finished = false;

            TeeInputStream(InputStream in, boolean binary) {
                super(in);
                this.binary = binary;
                this.buf = binary ? null : new ByteArrayOutputStream(4096);
            }

            @Override
            public int read() throws IOException {
                try {
                    int b = in.read();
                    if (b == -1) {
                        finish();
                    } else {
                        totalRead++;
                        ByteArrayOutputStream local = buf;
                        if (!binary && local != null) {
                            if (local.size() < NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
                                local.write(b);
                            } else {
                                truncated = true;
                            }
                        }
                    }
                    return b;
                } catch (IOException e) {
                    buf = null;
                    emitFailed(e);
                    throw e;
                }
            }

            @Override
            public int read(byte[] b, int off, int len) throws IOException {
                try {
                    int n = in.read(b, off, len);
                    if (n == -1) {
                        finish();
                    } else if (n > 0) {
                        totalRead += n;
                        ByteArrayOutputStream local = buf;
                        if (!binary && local != null) {
                            int remaining = NetworkCaptureManager.MAX_TEXT_BODY_BYTES - local.size();
                            if (remaining > 0) {
                                int toCopy = Math.min(remaining, n);
                                local.write(b, off, toCopy);
                                if (toCopy < n) truncated = true;
                            } else {
                                truncated = true;
                            }
                        }
                    }
                    return n;
                } catch (IOException e) {
                    buf = null;
                    emitFailed(e);
                    throw e;
                }
            }

            @Override
            public void close() throws IOException {
                try {
                    super.close();
                } finally {
                    finish();
                }
            }

            private void finish() {
                if (finished) return;
                finished = true;
                ByteArrayOutputStream local = buf;
                buf = null;
                byte[] captured = local != null ? local.toByteArray() : null;
                emitCompleted(captured, totalRead, truncated, true);
            }
        }
    }

    private static class TrackingHttpURLConnection extends HttpURLConnection {
        protected final HttpURLConnection delegate;
        protected final Tracker tracker;
        private InputStream wrappedInput;
        private InputStream wrappedError;
        private OutputStream wrappedOutput;

        TrackingHttpURLConnection(HttpURLConnection delegate) {
            super(delegate.getURL());
            this.delegate = delegate;
            this.tracker = new Tracker(delegate);
        }

        @Override
        public void connect() throws IOException {
            tracker.emitPendingOnce();
            try {
                delegate.connect();
            } catch (IOException e) {
                tracker.emitFailed(e);
                throw e;
            }
        }

        @Override
        public void disconnect() {
            tracker.onDisconnect();
            delegate.disconnect();
        }

        @Override
        public boolean usingProxy() {
            return delegate.usingProxy();
        }

        @Override
        public OutputStream getOutputStream() throws IOException {
            if (wrappedOutput == null) {
                wrappedOutput = tracker.wrapOutputStream(delegate.getOutputStream());
            }
            return wrappedOutput;
        }

        @Override
        public InputStream getInputStream() throws IOException {
            tracker.emitPendingOnce();
            try {
                InputStream raw = delegate.getInputStream();
                if (wrappedInput == null) {
                    wrappedInput = tracker.wrapResponseStream(raw);
                }
                return wrappedInput;
            } catch (IOException e) {
                tracker.captureResponseMeta();
                if (tracker.statusCode == null) {
                    tracker.emitFailed(e);
                } else {
                    tracker.completeIfNoBodyExpected();
                }
                throw e;
            }
        }

        @Override
        public InputStream getErrorStream() {
            InputStream raw = delegate.getErrorStream();
            if (raw == null) return null;
            if (wrappedError == null) {
                wrappedError = tracker.wrapResponseStream(raw);
            }
            return wrappedError;
        }

        @Override
        public int getResponseCode() throws IOException {
            tracker.emitPendingOnce();
            try {
                int code = delegate.getResponseCode();
                tracker.captureResponseMeta();
                tracker.completeIfNoBodyExpected();
                return code;
            } catch (IOException e) {
                tracker.emitFailed(e);
                throw e;
            }
        }

        @Override
        public String getResponseMessage() throws IOException {
            tracker.emitPendingOnce();
            try {
                String msg = delegate.getResponseMessage();
                tracker.captureResponseMeta();
                tracker.completeIfNoBodyExpected();
                return msg;
            } catch (IOException e) {
                tracker.emitFailed(e);
                throw e;
            }
        }

        @Override
        public void setRequestMethod(String method) throws ProtocolException {
            delegate.setRequestMethod(method);
        }

        @Override
        public String getRequestMethod() {
            return delegate.getRequestMethod();
        }

        @Override
        public void setRequestProperty(String key, String value) {
            tracker.onSetHeader(key, value);
            delegate.setRequestProperty(key, value);
        }

        @Override
        public void addRequestProperty(String key, String value) {
            tracker.onAddHeader(key, value);
            delegate.addRequestProperty(key, value);
        }

        @Override
        public String getRequestProperty(String key) {
            return delegate.getRequestProperty(key);
        }

        @Override
        public Map<String, List<String>> getRequestProperties() {
            return delegate.getRequestProperties();
        }

        @Override
        public String getHeaderField(int n) {
            tracker.emitPendingOnce();
            String v = delegate.getHeaderField(n);
            tracker.captureResponseMeta();
            tracker.completeIfNoBodyExpected();
            return v;
        }

        @Override
        public String getHeaderField(String name) {
            tracker.emitPendingOnce();
            String v = delegate.getHeaderField(name);
            tracker.captureResponseMeta();
            tracker.completeIfNoBodyExpected();
            return v;
        }

        @Override
        public String getHeaderFieldKey(int n) {
            tracker.emitPendingOnce();
            String v = delegate.getHeaderFieldKey(n);
            tracker.captureResponseMeta();
            tracker.completeIfNoBodyExpected();
            return v;
        }

        @Override
        public Map<String, List<String>> getHeaderFields() {
            tracker.emitPendingOnce();
            Map<String, List<String>> fields = delegate.getHeaderFields();
            tracker.captureResponseMeta();
            tracker.completeIfNoBodyExpected();
            return fields;
        }

        @Override
        public long getHeaderFieldDate(String name, long defaultValue) {
            return delegate.getHeaderFieldDate(name, defaultValue);
        }

        @Override
        public int getHeaderFieldInt(String name, int defaultValue) {
            return delegate.getHeaderFieldInt(name, defaultValue);
        }

        @Override
        public long getHeaderFieldLong(String name, long defaultValue) {
            return delegate.getHeaderFieldLong(name, defaultValue);
        }

        @Override
        public void setConnectTimeout(int timeout) {
            delegate.setConnectTimeout(timeout);
        }

        @Override
        public int getConnectTimeout() {
            return delegate.getConnectTimeout();
        }

        @Override
        public void setReadTimeout(int timeout) {
            delegate.setReadTimeout(timeout);
        }

        @Override
        public int getReadTimeout() {
            return delegate.getReadTimeout();
        }

        @Override
        public void setDoInput(boolean doinput) {
            delegate.setDoInput(doinput);
        }

        @Override
        public boolean getDoInput() {
            return delegate.getDoInput();
        }

        @Override
        public void setDoOutput(boolean dooutput) {
            delegate.setDoOutput(dooutput);
        }

        @Override
        public boolean getDoOutput() {
            return delegate.getDoOutput();
        }

        @Override
        public void setUseCaches(boolean usecaches) {
            delegate.setUseCaches(usecaches);
        }

        @Override
        public boolean getUseCaches() {
            return delegate.getUseCaches();
        }

        @Override
        public void setIfModifiedSince(long ifmodifiedsince) {
            delegate.setIfModifiedSince(ifmodifiedsince);
        }

        @Override
        public long getIfModifiedSince() {
            return delegate.getIfModifiedSince();
        }

        @Override
        public void setAllowUserInteraction(boolean allowuserinteraction) {
            delegate.setAllowUserInteraction(allowuserinteraction);
        }

        @Override
        public boolean getAllowUserInteraction() {
            return delegate.getAllowUserInteraction();
        }

        @Override
        public void setInstanceFollowRedirects(boolean followRedirects) {
            delegate.setInstanceFollowRedirects(followRedirects);
        }

        @Override
        public boolean getInstanceFollowRedirects() {
            return delegate.getInstanceFollowRedirects();
        }

        @Override
        public void setFixedLengthStreamingMode(int contentLength) {
            delegate.setFixedLengthStreamingMode(contentLength);
        }

        @Override
        public void setFixedLengthStreamingMode(long contentLength) {
            delegate.setFixedLengthStreamingMode(contentLength);
        }

        @Override
        public void setChunkedStreamingMode(int chunklen) {
            delegate.setChunkedStreamingMode(chunklen);
        }

        @Override
        public Permission getPermission() throws IOException {
            return delegate.getPermission();
        }

        @Override
        public String getContentEncoding() {
            return delegate.getContentEncoding();
        }

        @Override
        public int getContentLength() {
            return delegate.getContentLength();
        }

        @Override
        public long getContentLengthLong() {
            return delegate.getContentLengthLong();
        }

        @Override
        public String getContentType() {
            return delegate.getContentType();
        }

        @Override
        public long getDate() {
            return delegate.getDate();
        }

        @Override
        public long getExpiration() {
            return delegate.getExpiration();
        }

        @Override
        public long getLastModified() {
            return delegate.getLastModified();
        }

        @Override
        public URL getURL() {
            return delegate.getURL();
        }
    }

    private static final class TrackingHttpsURLConnection extends HttpsURLConnection {
        private final HttpsURLConnection httpsDelegate;
        private final TrackingHttpURLConnection httpProxy;

        TrackingHttpsURLConnection(HttpsURLConnection delegate) {
            super(delegate.getURL());
            this.httpsDelegate = delegate;
            this.httpProxy = new TrackingHttpURLConnection(delegate);
        }

        @Override
        public String getCipherSuite() {
            return httpsDelegate.getCipherSuite();
        }

        @Override
        public Certificate[] getLocalCertificates() {
            return httpsDelegate.getLocalCertificates();
        }

        @Override
        public Certificate[] getServerCertificates() throws SSLPeerUnverifiedException {
            return httpsDelegate.getServerCertificates();
        }

        @Override
        public Principal getPeerPrincipal() throws SSLPeerUnverifiedException {
            return httpsDelegate.getPeerPrincipal();
        }

        @Override
        public Principal getLocalPrincipal() {
            return httpsDelegate.getLocalPrincipal();
        }

        @Override
        public void setHostnameVerifier(HostnameVerifier v) {
            httpsDelegate.setHostnameVerifier(v);
        }

        @Override
        public HostnameVerifier getHostnameVerifier() {
            return httpsDelegate.getHostnameVerifier();
        }

        @Override
        public void setSSLSocketFactory(SSLSocketFactory sf) {
            httpsDelegate.setSSLSocketFactory(sf);
        }

        @Override
        public SSLSocketFactory getSSLSocketFactory() {
            return httpsDelegate.getSSLSocketFactory();
        }

        @Override
        public void connect() throws IOException {
            httpProxy.connect();
        }

        @Override
        public void disconnect() {
            httpProxy.disconnect();
        }

        @Override
        public boolean usingProxy() {
            return httpProxy.usingProxy();
        }

        @Override
        public OutputStream getOutputStream() throws IOException {
            return httpProxy.getOutputStream();
        }

        @Override
        public InputStream getInputStream() throws IOException {
            return httpProxy.getInputStream();
        }

        @Override
        public InputStream getErrorStream() {
            return httpProxy.getErrorStream();
        }

        @Override
        public int getResponseCode() throws IOException {
            return httpProxy.getResponseCode();
        }

        @Override
        public String getResponseMessage() throws IOException {
            return httpProxy.getResponseMessage();
        }

        @Override
        public void setRequestMethod(String method) throws ProtocolException {
            httpProxy.setRequestMethod(method);
        }

        @Override
        public String getRequestMethod() {
            return httpProxy.getRequestMethod();
        }

        @Override
        public void setRequestProperty(String key, String value) {
            httpProxy.setRequestProperty(key, value);
        }

        @Override
        public void addRequestProperty(String key, String value) {
            httpProxy.addRequestProperty(key, value);
        }

        @Override
        public String getRequestProperty(String key) {
            return httpProxy.getRequestProperty(key);
        }

        @Override
        public Map<String, List<String>> getRequestProperties() {
            return httpProxy.getRequestProperties();
        }

        @Override
        public String getHeaderField(int n) {
            return httpProxy.getHeaderField(n);
        }

        @Override
        public String getHeaderField(String name) {
            return httpProxy.getHeaderField(name);
        }

        @Override
        public String getHeaderFieldKey(int n) {
            return httpProxy.getHeaderFieldKey(n);
        }

        @Override
        public Map<String, List<String>> getHeaderFields() {
            return httpProxy.getHeaderFields();
        }

        @Override
        public void setConnectTimeout(int timeout) {
            httpProxy.setConnectTimeout(timeout);
        }

        @Override
        public int getConnectTimeout() {
            return httpProxy.getConnectTimeout();
        }

        @Override
        public void setReadTimeout(int timeout) {
            httpProxy.setReadTimeout(timeout);
        }

        @Override
        public int getReadTimeout() {
            return httpProxy.getReadTimeout();
        }

        @Override
        public void setDoInput(boolean doinput) {
            httpProxy.setDoInput(doinput);
        }

        @Override
        public boolean getDoInput() {
            return httpProxy.getDoInput();
        }

        @Override
        public void setDoOutput(boolean dooutput) {
            httpProxy.setDoOutput(dooutput);
        }

        @Override
        public boolean getDoOutput() {
            return httpProxy.getDoOutput();
        }

        @Override
        public void setUseCaches(boolean usecaches) {
            httpProxy.setUseCaches(usecaches);
        }

        @Override
        public boolean getUseCaches() {
            return httpProxy.getUseCaches();
        }

        @Override
        public void setIfModifiedSince(long ifmodifiedsince) {
            httpProxy.setIfModifiedSince(ifmodifiedsince);
        }

        @Override
        public long getIfModifiedSince() {
            return httpProxy.getIfModifiedSince();
        }

        @Override
        public void setAllowUserInteraction(boolean allowuserinteraction) {
            httpProxy.setAllowUserInteraction(allowuserinteraction);
        }

        @Override
        public boolean getAllowUserInteraction() {
            return httpProxy.getAllowUserInteraction();
        }

        @Override
        public void setInstanceFollowRedirects(boolean followRedirects) {
            httpProxy.setInstanceFollowRedirects(followRedirects);
        }

        @Override
        public boolean getInstanceFollowRedirects() {
            return httpProxy.getInstanceFollowRedirects();
        }

        @Override
        public void setFixedLengthStreamingMode(int contentLength) {
            httpProxy.setFixedLengthStreamingMode(contentLength);
        }

        @Override
        public void setFixedLengthStreamingMode(long contentLength) {
            httpProxy.setFixedLengthStreamingMode(contentLength);
        }

        @Override
        public void setChunkedStreamingMode(int chunklen) {
            httpProxy.setChunkedStreamingMode(chunklen);
        }

        @Override
        public Permission getPermission() throws IOException {
            return httpProxy.getPermission();
        }

        @Override
        public String getContentEncoding() {
            return httpProxy.getContentEncoding();
        }

        @Override
        public int getContentLength() {
            return httpProxy.getContentLength();
        }

        @Override
        public long getContentLengthLong() {
            return httpProxy.getContentLengthLong();
        }

        @Override
        public String getContentType() {
            return httpProxy.getContentType();
        }

        @Override
        public long getDate() {
            return httpProxy.getDate();
        }

        @Override
        public long getExpiration() {
            return httpProxy.getExpiration();
        }

        @Override
        public long getLastModified() {
            return httpProxy.getLastModified();
        }

        @Override
        public URL getURL() {
            return httpProxy.getURL();
        }
    }
}
