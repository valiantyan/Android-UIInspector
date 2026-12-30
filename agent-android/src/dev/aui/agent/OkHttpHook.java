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
 * Discovers live OkHttpClient instances via JVMTI IterateThroughHeap and injects dynamic Proxy
 * Interceptors into `interceptors` (for full call lifecycle & decompressed response peek) and
 * `networkInterceptors` (to observe post-Bridge / post-networkInterceptor wire requests on failure).
 * Derived clients via `newBuilder()` inherit both interceptors automatically.
 */
public final class OkHttpHook {
    private static final String TAG = "AuiAgentNet";
    static final String HEADER_STAGE_APPLICATION = "Application";
    static final String HEADER_STAGE_WIRE = "Wire";
    private static final String APP_HANDLER_CLASS_NAME = AuiInterceptorHandler.class.getName();
    private static final String NET_HANDLER_CLASS_NAME = AuiNetworkObserverHandler.class.getName();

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

    static boolean patchClient(
            Object client,
            Class<?> clientCls,
            Class<?> interceptorCls,
            ClassLoader appCl
    ) {
        boolean patchedApp = ensureInterceptorAtTail(
                client, clientCls, "interceptors", interceptorCls, appCl, false);
        boolean patchedNet = ensureInterceptorAtTail(
                client, clientCls, "networkInterceptors", interceptorCls, appCl, true);
        return patchedApp || patchedNet;
    }

    static boolean ensureClientTailAligned(
            Object client,
            Class<?> interceptorCls,
            ClassLoader appCl
    ) {
        if (client == null || interceptorCls == null || appCl == null) return false;
        Class<?> clientCls = client.getClass();
        if (isFieldTailAligned(client, clientCls, "interceptors", false)
                && isFieldTailAligned(client, clientCls, "networkInterceptors", true)) {
            return false;
        }
        return patchClient(client, clientCls, interceptorCls, appCl);
    }

    private static boolean isFieldTailAligned(
            Object client,
            Class<?> clientCls,
            String fieldName,
            boolean isNetworkObserver
    ) {
        try {
            Field f = findCachedField(
                    isNetworkObserver ? CLIENT_NET_INT_CACHE : CLIENT_APP_INT_CACHE,
                    clientCls,
                    fieldName);
            if (f == null) return true;
            Object existingObj = f.get(client);
            if (!(existingObj instanceof List)) return true;
            List<?> existing = (List<?>) existingObj;
            int n = existing.size();
            if (n == 0 || !isCurrentClassLoaderProxy(existing.get(n - 1), isNetworkObserver)) {
                return false;
            }
            for (int i = 0; i < n - 1; i++) {
                if (isOurInterceptorProxy(existing.get(i), isNetworkObserver)) {
                    return false;
                }
            }
            return true;
        } catch (Throwable ignored) {
            return true;
        }
    }

    private static boolean isCurrentClassLoaderProxy(Object it, boolean isNetworkObserver) {
        if (it == null || !Proxy.isProxyClass(it.getClass())) return false;
        InvocationHandler handler = Proxy.getInvocationHandler(it);
        return isNetworkObserver
                ? (handler instanceof AuiNetworkObserverHandler)
                : (handler instanceof AuiInterceptorHandler);
    }

    private static boolean isOurInterceptorProxy(Object it, boolean isNetworkObserver) {
        if (it == null || !Proxy.isProxyClass(it.getClass())) return false;
        InvocationHandler handler = Proxy.getInvocationHandler(it);
        if (handler == null) return false;
        if (isNetworkObserver) {
            return handler instanceof AuiNetworkObserverHandler
                    || NET_HANDLER_CLASS_NAME.equals(handler.getClass().getName());
        }
        return handler instanceof AuiInterceptorHandler
                || APP_HANDLER_CLASS_NAME.equals(handler.getClass().getName());
    }

    @SuppressWarnings("unchecked")
    private static boolean ensureInterceptorAtTail(
            Object client,
            Class<?> clientCls,
            String fieldName,
            Class<?> interceptorCls,
            ClassLoader appCl,
            boolean isNetworkObserver
    ) {
        synchronized (client) {
            try {
                Field f = findCachedField(
                        isNetworkObserver ? CLIENT_NET_INT_CACHE : CLIENT_APP_INT_CACHE,
                        clientCls,
                        fieldName);
                if (f == null) return false;
                Object existingObj = f.get(client);
                if (!(existingObj instanceof List)) return false;
                List<Object> existing = (List<Object>) existingObj;

                int ourCount = 0;
                Object reusableCurrentProxy = null;
                for (Object it : existing) {
                    if (isOurInterceptorProxy(it, isNetworkObserver)) {
                        ourCount++;
                        if (reusableCurrentProxy == null && isCurrentClassLoaderProxy(it, isNetworkObserver)) {
                            reusableCurrentProxy = it;
                        }
                    }
                }
                int size = existing.size();
                if (ourCount == 1
                        && size > 0
                        && isCurrentClassLoaderProxy(existing.get(size - 1), isNetworkObserver)) {
                    return false;
                }

                Object proxy = reusableCurrentProxy;
                if (proxy == null) {
                    InvocationHandler handler = isNetworkObserver
                            ? new AuiNetworkObserverHandler()
                            : new AuiInterceptorHandler(
                                    appCl, interceptorCls, readFieldQuiet(client, clientCls, "cookieJar"));
                    proxy = Proxy.newProxyInstance(
                            appCl,
                            new Class<?>[]{interceptorCls},
                            handler
                    );
                }
                List<Object> updated = new ArrayList<>(size - ourCount + 1);
                for (Object it : existing) {
                    if (!isOurInterceptorProxy(it, isNetworkObserver)) {
                        updated.add(it);
                    }
                }
                updated.add(proxy);
                f.set(client, Collections.unmodifiableList(updated));
                return true;
            } catch (Throwable t) {
                logWarn("Failed to patch OkHttpClient." + fieldName + ": " + t.getMessage());
                return false;
            }
        }
    }

    private static void logWarn(String msg) {
        try {
            Log.w(TAG, msg);
        } catch (Throwable ignored) {}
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

    private static final int MAX_CLASS_CACHE = 512;
    private static final int MAX_CL_CACHE = 64;
    private static final Object MISSING_REF = new Object();
    private static final ConcurrentHashMap<Class<?>, Object> CLIENT_APP_INT_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> CLIENT_NET_INT_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> PROCEED_CACHE = new ConcurrentHashMap<>();

    private static <K> void putBounded(ConcurrentHashMap<K, Object> cache, K key, Object value, int maxEntries) {
        if (cache.size() >= maxEntries) {
            cache.clear();
        }
        cache.put(key, value);
    }

    private static Field findCachedField(ConcurrentHashMap<Class<?>, Object> cache, Class<?> cls, String name) {
        Object cached = cache.get(cls);
        if (cached != null) return cached == MISSING_REF ? null : (Field) cached;
        Field found = findField(cls, name);
        putBounded(cache, cls, found != null ? found : MISSING_REF, MAX_CLASS_CACHE);
        return found;
    }
    private static final ConcurrentHashMap<Class<?>, Object> PEEK_BODY_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> BYTES_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_SIZE_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_NAME_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> HEADER_VAL_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> LOAD_COOKIES_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> WRITE_TO_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, Object> ONE_SHOT_CACHE = new ConcurrentHashMap<>();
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
        putBounded(cache, cls, found != null ? found : MISSING_REF, MAX_CLASS_CACHE);
        return found;
    }

    private static Method lookupCachedExact(ConcurrentHashMap<Class<?>, Object> cache, Class<?> cls, String name, Class<?>... params) {
        Object cached = cache.get(cls);
        if (cached != null) return cached == MISSING_REF ? null : (Method) cached;
        Method found = null;
        try {
            found = cls.getMethod(name, params);
        } catch (Throwable ignored) {}
        putBounded(cache, cls, found != null ? found : MISSING_REF, MAX_CLASS_CACHE);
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
        putBounded(OKIO_BUFFER_CACHE, cl, meta != null ? meta : MISSING_REF, MAX_CL_CACHE);
        return meta;
    }

    static final class RequestSlot {
        volatile Object wireRequest;
    }

    static final class CapturedRequest {
        final String method;
        final String url;
        final List<String[]> headers;
        final String headersStage;
        final boolean headersUpdated;

        CapturedRequest(
                String method,
                String url,
                List<String[]> headers,
                String headersStage,
                boolean headersUpdated
        ) {
            this.method = method;
            this.url = url;
            this.headers = headers;
            this.headersStage = headersStage;
            this.headersUpdated = headersUpdated;
        }
    }

    private static final ThreadLocal<RequestSlot> ACTIVE_WIRE_REQUEST = new ThreadLocal<>();

    static RequestSlot pushWireRequestSlot(RequestSlot nextSlot) {
        RequestSlot prev = ACTIVE_WIRE_REQUEST.get();
        ACTIVE_WIRE_REQUEST.set(nextSlot);
        return prev;
    }

    static void popWireRequestSlot(RequestSlot prevSlot) {
        if (prevSlot != null) {
            ACTIVE_WIRE_REQUEST.set(prevSlot);
        } else {
            ACTIVE_WIRE_REQUEST.remove();
        }
    }

    static CapturedRequest resolveFailedRequest(
            String initialMethod,
            String initialUrl,
            List<String[]> initialHeaders,
            Object observedWireReq
    ) {
        String finalMethod = resolveMethod(observedWireReq, initialMethod);
        String finalUrl = resolveUrl(observedWireReq, initialUrl);
        if (observedWireReq != null) {
            List<String[]> extracted = extractHeaders(invokeNoArg(observedWireReq, "headers"));
            if (!extracted.isEmpty() || initialHeaders.isEmpty()) {
                return new CapturedRequest(finalMethod, finalUrl, extracted, HEADER_STAGE_WIRE, true);
            }
        }
        return new CapturedRequest(finalMethod, finalUrl, initialHeaders, HEADER_STAGE_APPLICATION, false);
    }

    static CapturedRequest resolveCompletedRequest(
            Object initialReq,
            String initialMethod,
            String initialUrl,
            List<String[]> initialHeaders,
            Object response,
            Object observedWireReq,
            Object cookieJar
    ) {
        // CallServerInterceptor attaches the exact final wire Request (after BridgeInterceptor
        // and all networkInterceptors) onto response.networkResponse().request().
        Object networkResp = invokeNoArg(response, "networkResponse");
        Object networkRespReq = networkResp != null ? invokeNoArg(networkResp, "request") : null;
        Object wireReq = networkRespReq != null ? networkRespReq : observedWireReq;
        boolean fromWire = wireReq != null;
        Object finalReq = fromWire ? wireReq : invokeNoArg(response, "request");

        String finalMethod = resolveMethod(finalReq, initialMethod);
        String finalUrl = resolveUrl(finalReq, initialUrl);
        List<String[]> finalReqHeaders = initialHeaders;
        boolean headersUpdated = false;
        if (finalReq != null && (fromWire || finalReq != initialReq)) {
            List<String[]> extracted = extractHeaders(invokeNoArg(finalReq, "headers"));
            if (!fromWire) {
                appendCookieJarHeaders(extracted, invokeNoArg(finalReq, "url"), cookieJar);
            }
            if (!extracted.isEmpty() || initialHeaders.isEmpty()) {
                finalReqHeaders = extracted;
                headersUpdated = true;
            }
        }
        String stage = fromWire ? HEADER_STAGE_WIRE : HEADER_STAGE_APPLICATION;
        return new CapturedRequest(finalMethod, finalUrl, finalReqHeaders, stage, headersUpdated);
    }

    private static String resolveMethod(Object req, String fallback) {
        if (req == null) return fallback;
        Object m = invokeNoArg(req, "method");
        return m != null ? String.valueOf(m) : fallback;
    }

    private static String resolveUrl(Object req, String fallback) {
        if (req == null) return fallback;
        Object u = invokeNoArg(req, "url");
        return u != null ? u.toString() : fallback;
    }

    static List<String[]> extractHeaders(Object headersObj) {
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

    private static void appendCookieJarHeaders(List<String[]> headers, Object httpUrl, Object cookieJar) {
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

    private static Object resolveCallClient(Object chain) {
        if (chain == null) return null;
        Object call = invokeNoArg(chain, "call");
        if (call == null) {
            call = ComposeInspector.readField(chain, "call");
        }
        if (call == null) return null;
        Object client = invokeNoArg(call, "getClient");
        if (client == null) {
            client = ComposeInspector.readField(call, "client");
        }
        return client;
    }

    private static Object invokeNoArg(Object target, String name) {
        return ComposeInspector.invokeZeroArg(target, name);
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

    /**
     * Lightweight observer at the end of `networkInterceptors` so even failed calls after
     * ConnectInterceptor retain the post-Bridge / post-networkInterceptor wire request.
     */
    private static final class AuiNetworkObserverHandler implements InvocationHandler {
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
                return "AuiNetworkWireObserver";
            }
            if (!"intercept".equals(mName) || args == null || args.length != 1) {
                return null;
            }
            Object chain = args[0];
            Object request = invokeChecked(chain, "request");
            if (NetworkCaptureManager.isCapturing() && request != null) {
                RequestSlot slot = ACTIVE_WIRE_REQUEST.get();
                if (slot != null) {
                    slot.wireRequest = request;
                }
            }
            return proceed(chain, request);
        }
    }

    private static final class AuiInterceptorHandler implements InvocationHandler {
        private final ClassLoader appCl;
        private final Class<?> interceptorCls;
        private final Object cookieJar;

        AuiInterceptorHandler(ClassLoader appCl, Class<?> interceptorCls, Object cookieJar) {
            this.appCl = appCl;
            this.interceptorCls = interceptorCls;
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

            // Re-align any derived `newBuilder()` client whose app interceptors were added after our proxies.
            Object callClient = resolveCallClient(chain);
            if (callClient != null) {
                ensureClientTailAligned(callClient, interceptorCls, appCl);
            }

            long requestId = NetworkCaptureManager.nextRequestId();
            long startedAtMs = System.currentTimeMillis();

            String httpMethod = String.valueOf(invokeNoArg(request, "method"));
            Object httpUrl = invokeNoArg(request, "url");
            String urlStr = httpUrl != null ? httpUrl.toString() : "";
            List<String[]> reqHeaders = extractHeaders(invokeNoArg(request, "headers"));
            appendCookieJarHeaders(reqHeaders, httpUrl, cookieJar);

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
                    HEADER_STAGE_APPLICATION,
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

            RequestSlot slot = new RequestSlot();
            RequestSlot prevSlot = pushWireRequestSlot(slot);
            Object response;
            try {
                response = proceed(chain, request);
            } catch (Throwable err) {
                long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
                String msg = err.getMessage() != null ? err.getMessage() : err.toString();
                CapturedRequest resolved = resolveFailedRequest(
                        httpMethod, urlStr, reqHeaders, slot.wireRequest);
                JSONObject failed = NetworkCaptureManager.buildRecordJson(
                        requestId,
                        startedAtMs,
                        dur,
                        "Failed",
                        "OkHttp",
                        resolved.method,
                        resolved.url,
                        resolved.headers,
                        resolved.headersStage,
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
                                requestId, startedAtMs, dur, "Failed", "OkHttp",
                                resolved.method, resolved.url,
                                resolved.headersUpdated ? resolved.headers : null,
                                resolved.headersStage,
                                null, null, null, null, null, msg)
                        : null;
                NetworkCaptureManager.emitRecordUpdate(failed, failedDelta, requestId, reqCost);
                throw err;
            } finally {
                popWireRequestSlot(prevSlot);
            }

            try {
                long dur = Math.max(0L, System.currentTimeMillis() - startedAtMs);
                CapturedRequest resolved = resolveCompletedRequest(
                        request, httpMethod, urlStr, reqHeaders, response, slot.wireRequest, cookieJar);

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
                        resolved.method,
                        resolved.url,
                        resolved.headers,
                        resolved.headersStage,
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
                                requestId, startedAtMs, dur, "Completed", "OkHttp",
                                resolved.method, resolved.url,
                                resolved.headersUpdated ? resolved.headers : null,
                                resolved.headersStage,
                                statusCode, statusMsg, respHeaders, respBody, respContentType, null)
                        : null;
                NetworkCaptureManager.emitRecordUpdate(completed, completedDelta, requestId, totalCost);
            } catch (Throwable ignored) {}

            return response;
        }

        private static String extractMediaType(Object bodyObj) {
            if (bodyObj == null) return null;
            Object mt = invokeNoArg(bodyObj, "contentType");
            return mt != null ? mt.toString() : null;
        }

        private NetworkCaptureManager.DecodedBody extractRequestBody(Object reqBodyObj, String contentType) {
            return extractRequestBodySafe(reqBodyObj, contentType, appCl);
        }

        private NetworkCaptureManager.DecodedBody peekResponseBody(
                Object response,
                Object respBodyObj,
                String contentType,
                String contentEncoding
        ) {
            return peekResponseBodySafe(response, respBodyObj, contentType, contentEncoding);
        }
    }

    /**
     * Safely extracts small, provably replayable request bodies. Refuses unknown-length
     * ({@code contentLength() < 0}), oversized ({@code > 2MB}), one-shot, or non-verified streams
     * to prevent host OOM and accidental consumption of streaming uploads.
     */
    static NetworkCaptureManager.DecodedBody extractRequestBodySafe(
            Object reqBodyObj,
            String contentType,
            ClassLoader appCl
    ) {
        if (reqBodyObj == null) return null;
        long contentLen = -1L;
        try {
            Object lenObj = invokeNoArg(reqBodyObj, "contentLength");
            if (lenObj instanceof Long) contentLen = (Long) lenObj;
        } catch (Throwable ignored) {}

        if (NetworkCaptureManager.isBinaryContentType(contentType)) {
            return new NetworkCaptureManager.DecodedBody(null, Math.max(0L, contentLen), false, true);
        }
        if (contentLen == 0L) {
            return null;
        }
        // Unknown-length streaming uploads must never be buffered via unbounded writeTo()
        if (contentLen < 0L) {
            return new NetworkCaptureManager.DecodedBody(null, 0L, true, false);
        }
        if (contentLen > NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
            return new NetworkCaptureManager.DecodedBody(null, contentLen, true, false);
        }
        // Require explicit isOneShot() == false guarantee (except known in-memory FormBody)
        Class<?> bodyCls = reqBodyObj.getClass();
        Method oneShotM = lookupCachedExact(ONE_SHOT_CACHE, bodyCls, "isOneShot");
        if (oneShotM != null) {
            try {
                Object oneShot = oneShotM.invoke(reqBodyObj);
                if (!Boolean.FALSE.equals(oneShot)) {
                    return new NetworkCaptureManager.DecodedBody(null, contentLen, false, true);
                }
            } catch (Throwable ignored) {
                return new NetworkCaptureManager.DecodedBody(null, contentLen, false, true);
            }
        } else if (!"okhttp3.FormBody".equals(bodyCls.getName())) {
            return new NetworkCaptureManager.DecodedBody(null, contentLen, false, true);
        }

        try {
            OkioBufferMeta okio = lookupOkioBuffer(appCl);
            if (okio == null) return null;
            Method writeTo = lookupCachedOneArg(WRITE_TO_CACHE, bodyCls, "writeTo");
            if (writeTo == null) return null;
            Object buffer = okio.ctor.newInstance();
            writeTo.invoke(reqBodyObj, buffer);
            byte[] bytes = (byte[]) okio.readByteArray.invoke(buffer);
            return NetworkCaptureManager.decodeBody(bytes, Math.max(contentLen, bytes.length), false, contentType, null);
        } catch (Throwable ignored) {
            return new NetworkCaptureManager.DecodedBody(null, contentLen, false, false);
        }
    }

    static NetworkCaptureManager.DecodedBody peekResponseBodySafe(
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
