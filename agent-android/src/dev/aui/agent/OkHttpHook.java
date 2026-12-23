package dev.aui.agent;

import android.app.Application;
import android.util.Log;

import org.json.JSONObject;

import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Zero-dependency reflective OkHttp 3/4/5 hook.
 * Discovers live OkHttpClient instances via JVMTI IterateThroughHeap and injects a dynamic Proxy
 * Interceptor into `interceptors`. Derived clients via `newBuilder()` inherit the interceptor automatically.
 */
public final class OkHttpHook {
    private static final String TAG = "AuiAgentNet";

    private OkHttpHook() {}

    public static int installOrScan() {
        ClassLoader appCl = resolveAppClassLoader();
        if (appCl == null) return 0;

        Class<?> clientCls;
        Class<?> interceptorCls;
        try {
            clientCls = Class.forName("okhttp3.OkHttpClient", false, appCl);
            interceptorCls = Class.forName("okhttp3.Interceptor", false, appCl);
        } catch (Throwable ignored) {
            // App does not use OkHttp (or obfuscated package name)
            return 0;
        }

        Object[] instances = NativeBridge.findInstancesOfClass(clientCls, 64);
        if (instances == null || instances.length == 0) {
            return 0;
        }

        int newlyHooked = 0;
        for (Object client : instances) {
            if (client == null) continue;
            if (patchClient(client, clientCls, interceptorCls, appCl)) {
                newlyHooked++;
            }
        }
        return newlyHooked;
    }

    @SuppressWarnings("unchecked")
    private static boolean patchClient(
            Object client,
            Class<?> clientCls,
            Class<?> interceptorCls,
            ClassLoader appCl
    ) {
        try {
            Field f = findField(clientCls, "interceptors");
            if (f == null) return false;
            Object existingObj = f.get(client);
            if (!(existingObj instanceof List)) return false;
            List<Object> existing = (List<Object>) existingObj;
            for (Object it : existing) {
                if (it != null && Proxy.isProxyClass(it.getClass())
                        && Proxy.getInvocationHandler(it) instanceof AuiInterceptorHandler) {
                    return false;
                }
            }

            Object cookieJar = readFieldQuiet(client, clientCls, "cookieJar");
            Object proxy = Proxy.newProxyInstance(
                    appCl,
                    new Class<?>[]{interceptorCls},
                    new AuiInterceptorHandler(appCl, cookieJar)
            );
            List<Object> updated = new ArrayList<>(existing.size() + 1);
            updated.addAll(existing);
            updated.add(proxy);
            f.set(client, Collections.unmodifiableList(updated));
            return true;
        } catch (Throwable t) {
            Log.w(TAG, "Failed to patch OkHttpClient: " + t.getMessage());
            return false;
        }
    }

    private static ClassLoader resolveAppClassLoader() {
        try {
            Class<?> atCls = Class.forName("android.app.ActivityThread");
            Method m = atCls.getMethod("currentApplication");
            Object app = m.invoke(null);
            if (app instanceof Application) {
                return ((Application) app).getClassLoader();
            }
        } catch (Throwable ignored) {}
        return OkHttpHook.class.getClassLoader();
    }

    private static Field findField(Class<?> cls, String name) {
        Class<?> cur = cls;
        while (cur != null) {
            try {
                Field f = cur.getDeclaredField(name);
                f.setAccessible(true);
                return f;
            } catch (NoSuchFieldException ignored) {
                cur = cur.getSuperclass();
            }
        }
        return null;
    }

    private static Object readFieldQuiet(Object target, Class<?> cls, String name) {
        try {
            Field f = findField(cls, name);
            return f != null ? f.get(target) : null;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static final class OkioBufferMeta {
        final Constructor<?> ctor;
        final Method readByteArray;

        OkioBufferMeta(Constructor<?> ctor, Method readByteArray) {
            this.ctor = ctor;
            this.readByteArray = readByteArray;
        }
    }

    private static final Object MISSING_REF = new Object();
    private static final ConcurrentHashMap<Class<?>, Object> PROCEED_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> PEEK_BODY_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> BYTES_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_SIZE_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_NAME_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_VAL_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> LOAD_COOKIES_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> WRITE_TO_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<ClassLoader, Object> OKIO_BUFFER_CACHE = new ConcurrentHashMap<>();

    private static Method lookupCachedOneArg(ConcurrentHashMap<Class<?>, Object> cache, Class<?> cls, String name) {
        Object cached = cache.get(cls);
        if (cached != null) return cached == MISSING_REF ? null : (Method) cached;
        Method found = null;
        for (Method m : cls.getMethods()) {
            if (name.equals(m.getName()) && m.getParameterTypes().length == 1) {
                found = m;
                break;
            }
        }
        cache.put(cls, found != null ? found : MISSING_REF);
        return found;
    }

    private static Method lookupCachedExact(ConcurrentHashMap<Class<?>, Object> cache, Class<?> cls, String name, Class<?>... params) {
        Object cached = cache.get(cls);
        if (cached != null) return cached == MISSING_REF ? null : (Method) cached;
        Method found = null;
        try {
            found = cls.getMethod(name, params);
        } catch (Throwable ignored) {}
        cache.put(cls, found != null ? found : MISSING_REF);
        return found;
    }

    private static OkioBufferMeta lookupOkioBuffer(ClassLoader cl) {
        Object cached = OKIO_BUFFER_CACHE.get(cl);
        if (cached != null) return cached == MISSING_REF ? null : (OkioBufferMeta) cached;
        OkioBufferMeta meta = null;
        try {
            Class<?> bufferCls = Class.forName("okio.Buffer", false, cl);
            Constructor<?> ctor = bufferCls.getDeclaredConstructor();
            Method readByteArray = bufferCls.getMethod("readByteArray");
            meta = new OkioBufferMeta(ctor, readByteArray);
        } catch (Throwable ignored) {}
        OKIO_BUFFER_CACHE.put(cl, meta != null ? meta : MISSING_REF);
        return meta;
    }

    private static Object invokeNoArg(Object target, String name) {
        return ComposeInspector.invokeZeroArg(target, name);
    }

    private static final class AuiInterceptorHandler implements InvocationHandler {
        private final ClassLoader appCl;
        private final Object cookieJar;

        AuiInterceptorHandler(ClassLoader appCl, Object cookieJar) {
            this.appCl = appCl;
            this.cookieJar = cookieJar;
        }

        @Override
        public Object invoke(Object proxy, Method method, Object[] args) throws Throwable {
            String mName = method.getName();
            if ("equals".equals(mName) && args != null && args.length == 1) {
                return proxy == args[0];
            }
            if ("hashCode".equals(mName)) {
                return System.identityHashCode(proxy);
            }
            if ("toString".equals(mName)) {
                return "AuiNetworkInterceptor";
            }
            if (!"intercept".equals(mName) || args == null || args.length != 1) {
                return null;
            }

            Object chain = args[0];
            Object request = invokeChecked(chain, "request");
            if (!NetworkCaptureManager.isCapturing() || request == null) {
                return proceed(chain, request);
            }

            long requestId = NetworkCaptureManager.nextRequestId();
            long startedAtMs = System.currentTimeMillis();

            String httpMethod = String.valueOf(invokeNoArg(request, "method"));
            Object httpUrl = invokeNoArg(request, "url");
            String urlStr = httpUrl != null ? httpUrl.toString() : "";
            List<String[]> reqHeaders = extractHeaders(invokeNoArg(request, "headers"));
            appendCookieJarHeaders(reqHeaders, httpUrl);

            Object reqBodyObj = invokeNoArg(request, "body");
            String reqContentType = extractMediaType(reqBodyObj);
            NetworkCaptureManager.DecodedBody reqBody = extractRequestBody(reqBodyObj, reqContentType);
            long reqCost = reqBody != null && reqBody.text != null ? reqBody.text.length() : 0L;

            JSONObject pending = NetworkCaptureManager.buildRecordJson(
                    requestId,
                    startedAtMs,
                    null,
                    "Pending",
                    "OkHttp",
                    httpMethod,
                    urlStr,
                    reqHeaders,
                    reqBody,
                    reqContentType,
                    null,
                    null,
                    null,
                    null,
                    null,
                    null
            );
            NetworkCaptureManager.emitRecord(pending, requestId, reqCost);

            Object response;
            try {
                response = proceed(chain, request);
            } catch (Throwable err) {
                long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
                String msg = err.getMessage() != null ? err.getMessage() : err.toString();
                JSONObject failed = NetworkCaptureManager.buildRecordJson(
                        requestId,
                        startedAtMs,
                        dur,
                        "Failed",
                        "OkHttp",
                        httpMethod,
                        urlStr,
                        reqHeaders,
                        reqBody,
                        reqContentType,
                        null,
                        null,
                        null,
                        null,
                        null,
                        msg
                );
                JSONObject failedDelta = NetworkCaptureManager.hasActiveListener()
                        ? NetworkCaptureManager.buildDeltaUpdateJson(
                                requestId, startedAtMs, dur, "Failed", "OkHttp", httpMethod, urlStr,
                                null, null, null, null, null, msg)
                        : null;
                NetworkCaptureManager.emitRecordUpdate(failed, failedDelta, requestId, reqCost);
                throw err;
            }

            try {
                long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
                Object codeObj = invokeNoArg(response, "code");
                Integer statusCode = codeObj instanceof Integer ? (Integer) codeObj : null;
                Object msgObj = invokeNoArg(response, "message");
                String statusMsg = msgObj != null ? msgObj.toString() : null;
                List<String[]> respHeaders = extractHeaders(invokeNoArg(response, "headers"));

                String respContentEncoding = findHeader(respHeaders, "Content-Encoding");
                Object respBodyObj = invokeNoArg(response, "body");
                String respContentType = extractMediaType(respBodyObj);
                if (respContentType == null) {
                    respContentType = findHeader(respHeaders, "Content-Type");
                }
                NetworkCaptureManager.DecodedBody respBody = peekResponseBody(
                        response, respBodyObj, respContentType, respContentEncoding
                );
                long totalCost = reqCost + (respBody != null && respBody.text != null ? respBody.text.length() : 0L);

                JSONObject completed = NetworkCaptureManager.buildRecordJson(
                        requestId,
                        startedAtMs,
                        dur,
                        "Completed",
                        "OkHttp",
                        httpMethod,
                        urlStr,
                        reqHeaders,
                        reqBody,
                        reqContentType,
                        statusCode,
                        statusMsg,
                        respHeaders,
                        respBody,
                        respContentType,
                        null
                );
                JSONObject completedDelta = NetworkCaptureManager.hasActiveListener()
                        ? NetworkCaptureManager.buildDeltaUpdateJson(
                                requestId, startedAtMs, dur, "Completed", "OkHttp", httpMethod, urlStr,
                                statusCode, statusMsg, respHeaders, respBody, respContentType, null)
                        : null;
                NetworkCaptureManager.emitRecordUpdate(completed, completedDelta, requestId, totalCost);
            } catch (Throwable ignored) {}

            return response;
        }

        private static Object invokeChecked(Object target, String name) throws Throwable {
            Method m = ComposeInspector.findMethod(target.getClass(), name);
            if (m == null) throw new NoSuchMethodException(target.getClass().getName() + "." + name + "()");
            try {
                return m.invoke(target);
            } catch (InvocationTargetException ite) {
                throw ite.getCause() != null ? ite.getCause() : ite;
            }
        }

        private static Object proceed(Object chain, Object request) throws Throwable {
            try {
                Method proceedMethod = lookupCachedOneArg(PROCEED_CACHE, chain.getClass(), "proceed");
                if (proceedMethod == null) {
                    throw new NoSuchMethodException("Chain.proceed(Request)");
                }
                return proceedMethod.invoke(chain, request);
            } catch (InvocationTargetException ite) {
                throw ite.getCause() != null ? ite.getCause() : ite;
            }
        }

        private List<String[]> extractHeaders(Object headersObj) {
            List<String[]> list = new ArrayList<>();
            if (headersObj == null) return list;
            try {
                Class<?> cls = headersObj.getClass();
                Method sizeM = lookupCachedExact(HEADER_SIZE_CACHE, cls, "size");
                Method nameM = lookupCachedExact(HEADER_NAME_CACHE, cls, "name", int.class);
                Method valM = lookupCachedExact(HEADER_VAL_CACHE, cls, "value", int.class);
                if (sizeM == null || nameM == null || valM == null) return list;
                int n = (Integer) sizeM.invoke(headersObj);
                for (int i = 0; i < n; i++) {
                    String k = String.valueOf(nameM.invoke(headersObj, i));
                    String v = String.valueOf(valM.invoke(headersObj, i));
                    list.add(new String[]{k, v});
                }
            } catch (Throwable ignored) {}
            return list;
        }

        private void appendCookieJarHeaders(List<String[]> headers, Object httpUrl) {
            if (cookieJar == null || httpUrl == null) return;
            if (findHeader(headers, "Cookie") != null) return;
            try {
                Method loadM = lookupCachedOneArg(LOAD_COOKIES_CACHE, cookieJar.getClass(), "loadForRequest");
                if (loadM == null) return;
                Object cookiesObj = loadM.invoke(cookieJar, httpUrl);
                if (!(cookiesObj instanceof List)) return;
                List<?> cookies = (List<?>) cookiesObj;
                if (cookies.isEmpty()) return;
                StringBuilder sb = new StringBuilder();
                for (Object c : cookies) {
                    if (c == null) continue;
                    Object n = invokeNoArg(c, "name");
                    Object v = invokeNoArg(c, "value");
                    if (n == null) continue;
                    if (sb.length() > 0) sb.append("; ");
                    sb.append(n).append('=').append(v != null ? v : "");
                }
                if (sb.length() > 0) {
                    headers.add(new String[]{"Cookie", sb.toString()});
                }
            } catch (Throwable ignored) {}
        }

        private static String findHeader(List<String[]> headers, String target) {
            for (String[] kv : headers) {
                if (kv[0].equalsIgnoreCase(target)) {
                    return kv[1];
                }
            }
            return null;
        }

        private static String extractMediaType(Object bodyObj) {
            if (bodyObj == null) return null;
            Object mt = invokeNoArg(bodyObj, "contentType");
            return mt != null ? mt.toString() : null;
        }

        private NetworkCaptureManager.DecodedBody extractRequestBody(Object reqBodyObj, String contentType) {
            if (reqBodyObj == null) return null;
            long contentLen = -1L;
            try {
                Object lenObj = invokeNoArg(reqBodyObj, "contentLength");
                if (lenObj instanceof Long) contentLen = (Long) lenObj;
            } catch (Throwable ignored) {}

            if (NetworkCaptureManager.isBinaryContentType(contentType)) {
                return new NetworkCaptureManager.DecodedBody(null, Math.max(0L, contentLen), false, true);
            }
            // Never consume one-shot streaming request bodies
            try {
                Object oneShot = invokeNoArg(reqBodyObj, "isOneShot");
                if (Boolean.TRUE.equals(oneShot)) {
                    return new NetworkCaptureManager.DecodedBody(null, Math.max(0L, contentLen), false, true);
                }
            } catch (Throwable ignored) {}

            if (contentLen > NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
                return new NetworkCaptureManager.DecodedBody(null, contentLen, true, false);
            }

            try {
                OkioBufferMeta okio = lookupOkioBuffer(appCl);
                if (okio == null) return null;
                Method writeTo = lookupCachedOneArg(WRITE_TO_CACHE, reqBodyObj.getClass(), "writeTo");
                if (writeTo == null) return null;
                Object buffer = okio.ctor.newInstance();
                writeTo.invoke(reqBodyObj, buffer);
                byte[] bytes = (byte[]) okio.readByteArray.invoke(buffer);
                return NetworkCaptureManager.decodeBody(bytes, Math.max(contentLen, bytes.length), false, contentType, null);
            } catch (Throwable ignored) {
                return contentLen > 0
                        ? new NetworkCaptureManager.DecodedBody(null, contentLen, false, false)
                        : null;
            }
        }

        private NetworkCaptureManager.DecodedBody peekResponseBody(
                Object response,
                Object respBodyObj,
                String contentType,
                String contentEncoding
        ) {
            if (respBodyObj == null) return null;
            long reportedLen = -1L;
            try {
                Object lenObj = invokeNoArg(respBodyObj, "contentLength");
                if (lenObj instanceof Long) reportedLen = (Long) lenObj;
            } catch (Throwable ignored) {}

            if (NetworkCaptureManager.isBinaryContentType(contentType)) {
                return new NetworkCaptureManager.DecodedBody(null, Math.max(0L, reportedLen), false, true);
            }

            try {
                Method peekM = lookupCachedExact(PEEK_BODY_CACHE, response.getClass(), "peekBody", long.class);
                if (peekM == null) return null;
                long limit = NetworkCaptureManager.MAX_TEXT_BODY_BYTES + 1L;
                Object peeked = peekM.invoke(response, limit);
                if (peeked == null) return null;
                Method bytesM = lookupCachedExact(BYTES_CACHE, peeked.getClass(), "bytes");
                if (bytesM == null) return null;
                byte[] bytes = (byte[]) bytesM.invoke(peeked);
                boolean truncated = bytes.length > NetworkCaptureManager.MAX_TEXT_BODY_BYTES;
                return NetworkCaptureManager.decodeBody(
                        bytes,
                        Math.max(reportedLen, bytes.length),
                        truncated,
                        contentType,
                        contentEncoding
                );
            } catch (Throwable ignored) {
                return null;
            }
        }
    }
}
