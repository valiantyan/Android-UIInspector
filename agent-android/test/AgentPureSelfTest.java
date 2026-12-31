package dev.aui.agent;

import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.accessibility.AccessibilityWindowInfo;
import com.sun.net.httpserver.HttpServer;
import dev.aui.shell.ShellDisplayCapturer;
import dev.aui.shell.ShellHelperEntry;
import dev.aui.shell.ShellUiTreeCollector;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.WeakReference;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.net.HttpURLConnection;
import java.net.InetSocketAddress;
import java.net.URL;
import java.net.URLClassLoader;
import java.net.URLConnection;
import java.net.URLStreamHandler;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.zip.Deflater;
import java.util.zip.GZIPInputStream;
import java.util.zip.GZIPOutputStream;

/**
 * Host-JVM pure-logic self-test for Android probe helpers that have zero Android Runtime
 * dependencies (never invoke android.util.Log or org.json.* since android.jar contains stubs).
 * Excluded from aui_agent.dex; executed directly by scripts/check.sh.
 */
public final class AgentPureSelfTest {
    private static int checks = 0;

    private AgentPureSelfTest() {}

    private static void assertEq(Object expected, Object actual, String label) {
        checks++;
        if (expected == null ? actual != null : !expected.equals(actual)) {
            throw new AssertionError(label + ": expected=" + expected + ", actual=" + actual);
        }
    }

    private static void assertTrue(boolean cond, String label) {
        checks++;
        if (!cond) {
            throw new AssertionError(label + ": expected true");
        }
    }

    private static void assertFalse(boolean cond, String label) {
        checks++;
        if (cond) {
            throw new AssertionError(label + ": expected false");
        }
    }

    private static String toUtf8(WindowCollector.ExposedBaos baos) {
        return new String(baos.buffer(), 0, baos.length(), StandardCharsets.UTF_8);
    }

    private static byte[] gzip(byte[] raw) throws Exception {
        ByteArrayOutputStream baos = new ByteArrayOutputStream();
        try (GZIPOutputStream gos = new GZIPOutputStream(baos)) {
            gos.write(raw);
        }
        return baos.toByteArray();
    }

    private static void testFastJsonWriterPrimitivesAndEscaping() {
        WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(256);
        FastJsonWriter w = new FastJsonWriter(baos);
        byte[] rawKey = FastJsonWriter.keyBytes("raw");
        byte[] rawVal = "{\"nested\":true}".getBytes(StandardCharsets.UTF_8);

        w.beginObject()
                .key("ascii").value("hello")
                .key("esc").value("\"\\/\b\f\n\r\t\u0001")
                .key("cjk").value("你好世界")
                .key("emoji").value("\uD83D\uDE80")
                .key("bad_hi").value("a\uD83Db")
                .key("bad_lo").value("c\uDE80d")
                .key("zero").value(0L)
                .key("pos").value(42)
                .key("neg").value(-1234567890123L)
                .key("min_long").value(Long.MIN_VALUE)
                .key("fnan").value(Float.NaN)
                .key("finf").value(Float.POSITIVE_INFINITY)
                .key("dnan").value(Double.NaN)
                .key("dinf").value(Double.NEGATIVE_INFINITY)
                .key("b_true").value(true)
                .key("b_false").value(false)
                .key("null_s").value((String) null)
                .key("null_v").nullValue()
                .key(rawKey).writeRawBytes(rawVal, 0, rawVal.length)
                .key("arr").beginArray().value(1).value("x").nullValue().endArray()
                .endObject();

        String expected = "{"
                + "\"ascii\":\"hello\","
                + "\"esc\":\"\\\"\\\\/\\b\\f\\n\\r\\t\\u0001\","
                + "\"cjk\":\"你好世界\","
                + "\"emoji\":\"\uD83D\uDE80\","
                + "\"bad_hi\":\"a\uFFFDb\","
                + "\"bad_lo\":\"c\uFFFDd\","
                + "\"zero\":0,"
                + "\"pos\":42,"
                + "\"neg\":-1234567890123,"
                + "\"min_long\":-9223372036854775808,"
                + "\"fnan\":0,"
                + "\"finf\":0,"
                + "\"dnan\":0,"
                + "\"dinf\":0,"
                + "\"b_true\":true,"
                + "\"b_false\":false,"
                + "\"null_s\":null,"
                + "\"null_v\":null,"
                + "\"raw\":{\"nested\":true},"
                + "\"arr\":[1,\"x\",null]"
                + "}";
        assertEq(expected, toUtf8(baos), "FastJsonWriter primitives/escaping/UTF-8");
    }

    private static void writeSnapshotContractFixture(Path outPath) throws Exception {
        WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(1024);
        FastJsonWriter w = new FastJsonWriter(baos);
        w.beginObject()
                .key("msg").value("Snapshot")
                .key("has_screenshot_frame").value(true)
                .key("snapshot").beginObject()
                .key("package_name").value("com.example.contract")
                .key("pid").value(1234)
                .key("screen_width").value(1080)
                .key("screen_height").value(2400)
                .key("density").value(2.75f)
                .key("read_only_mode").value(false)
                .key("dirty_node_ids").beginArray().value(7).endArray()
                .key("windows").beginArray()
                .beginObject()
                .key("window_id").value(1)
                .key("kind").value("Activity")
                .key("title").value("MainActivity")
                .key("bounds").beginObject()
                .key("left").value(0).key("top").value(0).key("right").value(1080).key("bottom").value(2400)
                .endObject()
                .key("root").beginObject()
                .key("node_id").value(7)
                .key("kind").value("XmlView")
                .key("class_name").value("android.widget.TextView")
                .key("simple_name").value("TextView")
                .key("res_id_name").value("title")
                .key("source_layout_res").value("activity_main")
                .key("text_preview").value("你好 \"UI\"\n\uD83D\uDE80")
                .key("transparent_bg").value(false)
                .key("bounds").beginObject()
                .key("left").value(10).key("top").value(20).key("right").value(300).key("bottom").value(90)
                .endObject()
                .key("visible").value(true)
                .key("properties").beginArray()
                .beginObject()
                .key("key").value("alpha_int").key("label").value("AlphaInt").key("group").value("Appearance")
                .key("value").beginObject().key("type").value("Int").key("val").value(255).endObject()
                .key("editable").value(true)
                .endObject()
                .beginObject()
                .key("key").value("bg_color").key("label").value("Background").key("group").value("Appearance")
                .key("value").beginObject().key("type").value("Color").key("val").value("#FF112233").endObject()
                .key("editable").value(true)
                .endObject()
                .beginObject()
                .key("key").value("text").key("label").value("Text").key("group").value("Typography")
                .key("value").beginObject().key("type").value("String").key("val").value("你好 \uD83D\uDE80").endObject()
                .key("editable").value(true)
                .endObject()
                .endArray()
                .key("children").beginArray().endArray()
                .endObject()
                .endObject()
                .endArray()
                .endObject()
                .endObject();

        if (outPath.getParent() != null) {
            Files.createDirectories(outPath.getParent());
        }
        Files.write(outPath, java.util.Arrays.copyOf(baos.buffer(), baos.length()));
    }

    private static void testNetworkCapturePureHelpers() throws Exception {
        // isBinaryContentType
        assertFalse(NetworkCaptureManager.isBinaryContentType("application/json; charset=utf-8"), "json text");
        assertFalse(NetworkCaptureManager.isBinaryContentType("text/plain"), "text/plain");
        assertFalse(NetworkCaptureManager.isBinaryContentType("application/xml"), "xml");
        assertFalse(NetworkCaptureManager.isBinaryContentType("application/javascript"), "js");
        assertFalse(NetworkCaptureManager.isBinaryContentType("application/graphql"), "graphql");
        assertFalse(NetworkCaptureManager.isBinaryContentType("application/x-www-form-urlencoded"), "form");
        assertTrue(NetworkCaptureManager.isBinaryContentType("image/png"), "image/png");
        assertTrue(NetworkCaptureManager.isBinaryContentType("video/mp4"), "video/mp4");
        assertTrue(NetworkCaptureManager.isBinaryContentType("audio/mpeg"), "audio/mpeg");
        assertTrue(NetworkCaptureManager.isBinaryContentType("font/woff2"), "font/woff2");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/pdf"), "pdf");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/octet-stream"), "octet-stream");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/gzip"), "gzip");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/x-protobuf"), "protobuf");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/grpc"), "grpc");
        assertTrue(NetworkCaptureManager.isBinaryContentType("multipart/form-data; boundary=xyz"), "multipart");

        // looksBinaryPayload
        assertTrue(NetworkCaptureManager.looksBinaryPayload(new byte[]{1, 2, 0, 3}, 4), "NUL byte");
        byte[] ctrl = new byte[20];
        java.util.Arrays.fill(ctrl, (byte) 'a');
        ctrl[0] = 0x01;
        ctrl[1] = 0x02;
        ctrl[2] = 0x03;
        assertTrue(NetworkCaptureManager.looksBinaryPayload(ctrl, ctrl.length), ">10% control chars");
        byte[] okJson = "{\"msg\":\"你好\"}".getBytes(StandardCharsets.UTF_8);
        assertFalse(NetworkCaptureManager.looksBinaryPayload(okJson, okJson.length), "UTF-8 JSON");

        // decodeBody: binary content type
        NetworkCaptureManager.DecodedBody binCt = NetworkCaptureManager.decodeBody(
                new byte[]{1, 2, 3}, 123, false, "image/png", null);
        assertTrue(binCt.binary, "binary content-type flag");
        assertEq(null, binCt.text, "binary content-type text");
        assertEq(123L, binCt.totalBytes, "binary content-type size");

        // decodeBody: empty payload
        NetworkCaptureManager.DecodedBody empty = NetworkCaptureManager.decodeBody(
                new byte[0], 0, false, "application/json", null);
        assertFalse(empty.binary, "empty not binary");
        assertEq(null, empty.text, "empty text null");

        // decodeBody: gzip auto-decompression
        byte[] plain = "{\"hello\":\"世界\"}".getBytes(StandardCharsets.UTF_8);
        byte[] gz = gzip(plain);
        NetworkCaptureManager.DecodedBody gunzipped = NetworkCaptureManager.decodeBody(
                gz, gz.length, false, "application/json", "gzip");
        assertFalse(gunzipped.binary, "gunzipped not binary");
        assertFalse(gunzipped.truncated, "gunzipped not truncated");
        assertEq("{\"hello\":\"世界\"}", gunzipped.text, "gunzipped text");

        // decodeBody: binary sniffing with unknown content-type
        NetworkCaptureManager.DecodedBody sniffed = NetworkCaptureManager.decodeBody(
                new byte[]{'x', 0x00, 'y'}, 3, false, null, null);
        assertTrue(sniffed.binary, "sniffed binary");
        assertEq(null, sniffed.text, "sniffed text null");

        // decodeBody: truncation + UTF-8 multi-byte boundary safety at MAX_TEXT_BODY_BYTES
        int limit = NetworkCaptureManager.MAX_TEXT_BODY_BYTES;
        byte[] huge = new byte[limit + 2];
        java.util.Arrays.fill(huge, (byte) 'a');
        byte[] cjk = "中".getBytes(StandardCharsets.UTF_8);
        assertEq(3, cjk.length, "CJK 3-byte UTF-8");
        huge[limit - 1] = cjk[0];
        huge[limit] = cjk[1];
        huge[limit + 1] = cjk[2];
        NetworkCaptureManager.DecodedBody trunc = NetworkCaptureManager.decodeBody(
                huge, huge.length, false, "text/plain; charset=utf-8", null);
        assertTrue(trunc.truncated, "over-limit truncated");
        assertFalse(trunc.binary, "over-limit not binary");
        assertEq(limit - 1, trunc.text.length(), "UTF-8 boundary trimmed cleanly");
        assertFalse(trunc.text.endsWith("\uFFFD"), "no trailing replacement char");
        assertEq((long) huge.length, trunc.totalBytes, "totalBytes preserved");
    }

    private static byte[] deflateBytes(byte[] raw, boolean nowrap) {
        Deflater def = new Deflater(Deflater.DEFAULT_COMPRESSION, nowrap);
        try {
            def.setInput(raw);
            def.finish();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            byte[] buf = new byte[4096];
            while (!def.finished()) {
                int n = def.deflate(buf);
                if (n <= 0) break;
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        } finally {
            def.end();
        }
    }

    private static void testFastJsonWriterDeepNestingAndExposedBaos() {
        // 1. 150-level nested objects + arrays must not throw ArrayIndexOutOfBoundsException
        WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(64);
        FastJsonWriter w = new FastJsonWriter(baos);
        int depth = 150;
        for (int i = 0; i < depth; i++) {
            w.beginObject().key("a").value(i).key("next");
        }
        w.beginArray().value(1).value(2).endArray();
        for (int i = 0; i < depth; i++) {
            w.endObject();
        }
        String deepJson = toUtf8(baos);
        assertTrue(deepJson.contains("\"a\":149,\"next\":[1,2]"), "150-level deep JSON valid with commas");
        assertTrue(deepJson.endsWith("}}}"), "150-level deep JSON closed cleanly");

        // 2. ExposedBaos prefix reservation & >2MB shrink
        WindowCollector.ExposedBaos big = new WindowCollector.ExposedBaos(64);
        byte[] prefix = "{\"msg\":\"Snapshot\",\"snapshot\":".getBytes(StandardCharsets.UTF_8);
        big.resetWithReserve(prefix.length);
        byte[] payload = new byte[3 * 1024 * 1024];
        Arrays.fill(payload, (byte) 'x');
        big.write(payload, 0, payload.length);
        System.arraycopy(prefix, 0, big.buffer(), 0, prefix.length);
        big.write('}');
        assertTrue(big.capacity() > 2 * 1024 * 1024, "grew above 2MB");
        assertEq((byte) '{', big.buffer()[0], "prefix written in place at offset 0");
        assertEq((byte) '}', big.buffer()[big.length() - 1], "closing brace written");
        big.shrinkIfOversized(2 * 1024 * 1024, 32 * 1024);
        assertEq(0, big.length(), "shrink resets length to 0");
        assertEq(32 * 1024, big.capacity(), "shrink drops oversized backing array");

        // 3. FastJsonWriter.valueTruncated streams via charAt without calling toString()
        CharSequence noToStringCs = new CharSequence() {
            private final String backing = "012345678901234567890123456789012345678\uD83D\uDE80TAIL";
            @Override public int length() { return backing.length(); }
            @Override public char charAt(int index) { return backing.charAt(index); }
            @Override public CharSequence subSequence(int start, int end) { throw new AssertionError("subSequence forbidden"); }
            @Override public String toString() { throw new AssertionError("toString forbidden on TextView preview"); }
        };
        WindowCollector.ExposedBaos truncBaos = new WindowCollector.ExposedBaos(128);
        new FastJsonWriter(truncBaos).beginObject().key("t").valueTruncated(noToStringCs, 40).endObject();
        String truncJson = toUtf8(truncBaos);
        // Surrogate at index 39-40 must not be split -> 39 ASCII digits + ellipsis
        assertEq("{\"t\":\"012345678901234567890123456789012345678\u2026\"}", truncJson,
                "valueTruncated avoids toString() and surrogate split");
    }

    private static void testWindowCollectorFastPathPureMath() {
        int[] origin = WindowCollector.computeFastChildOrigin(100, 200, 15, 500, 24, 540);
        assertEq(109, origin[0], "O(1) fastPath X with scroll");
        assertEq(240, origin[1], "O(1) fastPath Y with scroll");
        assertTrue(WindowCollector.isClippedRectVisible(10, 150, 200, 80, 0, 120, 1080, 2400),
                "visible inside parent clip");
        assertFalse(WindowCollector.isClippedRectVisible(10, 20, 200, 80, 0, 120, 1080, 2400),
                "scrolled above parent clip is invisible");
        assertFalse(WindowCollector.isClippedRectVisible(10, 150, 0, 80, 0, 120, 1080, 2400),
                "zero-width node is invisible");
    }

    @SuppressWarnings("unused")
    private static final class FakeMutableVector {
        Object[] content;
        int size;

        FakeMutableVector(Object[] content, int size) {
            this.content = content;
            this.size = size;
        }

        public List<Object> asMutableList() {
            throw new AssertionError("ComposeInspector must read MutableVector.content[] directly without asMutableList()");
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeThrowingModifier {
        @Override
        public String toString() {
            throw new AssertionError("modifier.toString() must not be invoked during skeleton snapshot");
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeCustomModifierElement {
        private final boolean allowToString;

        FakeCustomModifierElement(boolean allowToString) {
            this.allowToString = allowToString;
        }

        @Override
        public String toString() {
            if (!allowToString) {
                throw new AssertionError("custom mod.toString() must not run when buildSummary=false");
            }
            return "SampleModifier(SampleCard.kt:88)";
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeModifierInfo {
        private final Object mod;

        FakeModifierInfo(Object mod) {
            this.mod = mod;
        }

        public Object getModifier() {
            return mod;
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeComposeLayoutNodeWithVector {
        private final FakeMutableVector children;
        private final List<FakeModifierInfo> modInfos;

        FakeComposeLayoutNodeWithVector(FakeMutableVector children, List<FakeModifierInfo> modInfos) {
            this.children = children;
            this.modInfos = modInfos;
        }

        public FakeMutableVector getZSortedChildren() {
            return children;
        }

        public List<FakeModifierInfo> getModifierInfo() {
            return modInfos;
        }

        public Object getModifier() {
            return new FakeThrowingModifier();
        }
    }

    private static void testComposeBindingsDirectVectorAndNoModifierToString() {
        Object c1 = new Object();
        Object c2 = new Object();
        // Backing array has trailing stale slot beyond size=2
        FakeMutableVector vec = new FakeMutableVector(new Object[]{c1, c2, new Object()}, 2);
        FakeComposeLayoutNodeWithVector skelNode = new FakeComposeLayoutNodeWithVector(
                vec,
                Collections.singletonList(new FakeModifierInfo(new FakeCustomModifierElement(false)))
        );
        ComposeInspector.ComposeBindings b = ComposeInspector.bindingsFor(FakeComposeLayoutNodeWithVector.class);
        ComposeInspector.ChildSeq seq = ComposeInspector.extractChildren(skelNode, b);
        assertEq(2, seq.size, "MutableVector.content[] direct read respects size");
        assertTrue(seq.get(0) == c1 && seq.get(1) == c2, "MutableVector.content[] returns exact children");

        // Skeleton pass (buildSummary=false) must NOT call modifier.toString() or mod.toString()
        ComposeNodeNamer.ModifierHints skelHints = ComposeNodeNamer.inspectModifiers(skelNode, b, false);
        assertEq(null, skelHints.sourceHint, "skeleton pass skips mod.toString()");

        // Selected-node detail pass (buildSummary=true) still extracts custom modifier source hint & summary
        FakeComposeLayoutNodeWithVector detailNode = new FakeComposeLayoutNodeWithVector(
                vec,
                Collections.singletonList(new FakeModifierInfo(new FakeCustomModifierElement(true)))
        );
        ComposeNodeNamer.ModifierHints detailHints = ComposeNodeNamer.inspectModifiers(detailNode, b, true);
        assertEq("SampleCard.kt:88", detailHints.sourceHint, "detail pass extracts custom modifier .kt:line");
        assertTrue(detailHints.summary != null && detailHints.summary.contains("FakeCustomModifier"),
                "detail pass builds modifier summary");
    }

    @SuppressWarnings("unused")
    private static final class FakeSseResponseBody {
        public long contentLength() { return -1L; }
    }

    @SuppressWarnings("unused")
    private static final class FakeSseResponse {
        public Object peekBody(long byteCount) throws InterruptedException {
            Thread.sleep(500);
            throw new AssertionError("peekBody must NEVER be called for SSE/NDJSON streaming responses");
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeUnknownLengthUploadBody {
        final AtomicBoolean writeCalled = new AtomicBoolean(false);
        public long contentLength() { return -1L; }
        public boolean isOneShot() { return false; }
        public void writeTo(Object sink) {
            writeCalled.set(true);
            // Would allocate 50MB if mistakenly invoked
            byte[] huge = new byte[50 * 1024 * 1024];
            if (huge.length < 0) throw new IllegalStateException();
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeOneShotBody {
        final AtomicBoolean writeCalled = new AtomicBoolean(false);
        public long contentLength() { return 64L; }
        public boolean isOneShot() { return true; }
        public void writeTo(Object sink) { writeCalled.set(true); }
    }

    @SuppressWarnings("unused")
    private static final class FakeNoOneShotMethodBody {
        final AtomicBoolean writeCalled = new AtomicBoolean(false);
        public long contentLength() { return 64L; }
        public void writeTo(Object sink) { writeCalled.set(true); }
    }

    private static void testNetworkHostSafetyAndExactAccounting() throws Exception {
        // 1. Streaming content-types excluded from buffering
        assertTrue(NetworkCaptureManager.isBinaryContentType("text/event-stream"), "SSE excluded");
        assertTrue(NetworkCaptureManager.isBinaryContentType("text/event-stream; charset=utf-8"), "SSE with charset excluded");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/x-ndjson"), "NDJSON excluded");
        assertTrue(NetworkCaptureManager.isBinaryContentType("application/stream+json"), "stream+json excluded");

        // 2. SSE response passes through in <5ms without invoking peekBody
        // Warm up OkHttpHook and test-fixture class loading before timing so CI cold <clinit> does not skew latency.
        FakeSseResponse fakeSseResp = new FakeSseResponse();
        FakeSseResponseBody fakeSseBody = new FakeSseResponseBody();
        OkHttpHook.peekResponseBodySafe(fakeSseResp, fakeSseBody, "text/event-stream; charset=utf-8", null);
        long t0 = System.nanoTime();
        NetworkCaptureManager.DecodedBody sseBody = OkHttpHook.peekResponseBodySafe(
                fakeSseResp,
                fakeSseBody,
                "text/event-stream; charset=utf-8",
                null
        );
        long sseElapsedMs = (System.nanoTime() - t0) / 1_000_000L;
        assertTrue(sseElapsedMs < 5L, "SSE response bypasses peekBody in <5ms (actual=" + sseElapsedMs + "ms)");
        assertTrue(sseBody != null && sseBody.binary && sseBody.text == null, "SSE marked non-buffered");

        // 3. 50MB unknown-length upload refused without calling writeTo (zero huge allocation)
        Runtime rt = Runtime.getRuntime();
        long memBefore = rt.totalMemory() - rt.freeMemory();
        FakeUnknownLengthUploadBody unknownBody = new FakeUnknownLengthUploadBody();
        NetworkCaptureManager.DecodedBody unknownRes = OkHttpHook.extractRequestBodySafe(
                unknownBody, "application/json", AgentPureSelfTest.class.getClassLoader());
        long memAfter = rt.totalMemory() - rt.freeMemory();
        assertFalse(unknownBody.writeCalled.get(), "unknown-length upload must NOT invoke writeTo");
        assertTrue(unknownRes != null && unknownRes.truncated && unknownRes.text == null,
                "unknown-length upload marked truncated without buffering");
        assertTrue(memAfter - memBefore <= 3L * 1024L * 1024L,
                "50MB unknown-length upload probe alloc <= 3MB");

        // 4. One-shot & missing isOneShot() refused without calling writeTo
        FakeOneShotBody oneShot = new FakeOneShotBody();
        OkHttpHook.extractRequestBodySafe(oneShot, "application/json", AgentPureSelfTest.class.getClassLoader());
        assertFalse(oneShot.writeCalled.get(), "isOneShot=true must NOT invoke writeTo");
        FakeNoOneShotMethodBody noOneShot = new FakeNoOneShotMethodBody();
        OkHttpHook.extractRequestBodySafe(noOneShot, "application/json", AgentPureSelfTest.class.getClassLoader());
        assertFalse(noOneShot.writeCalled.get(), "missing isOneShot() must NOT invoke writeTo");

        // 5. Full 2MB exact-length truncated UTF-8 trims incomplete trailing multi-byte sequence
        int limit = NetworkCaptureManager.MAX_TEXT_BODY_BYTES;
        byte[] exactBuf = new byte[limit];
        Arrays.fill(exactBuf, (byte) 'a');
        byte[] cjk = "中".getBytes(StandardCharsets.UTF_8);
        exactBuf[limit - 2] = cjk[0];
        exactBuf[limit - 1] = cjk[1]; // incomplete 2-of-3 bytes at exact 2MB cut
        NetworkCaptureManager.DecodedBody exactTrunc = NetworkCaptureManager.decodeBody(
                exactBuf, limit + 100L, true, "text/plain; charset=utf-8", null);
        assertTrue(exactTrunc.truncated, "exact 2MB alreadyTruncated preserved");
        assertEq(limit - 2, exactTrunc.text.length(), "exact 2MB trims 2-of-3 trailing UTF-8 bytes");
        assertFalse(exactTrunc.text.endsWith("\uFFFD"), "exact 2MB no trailing replacement char");

        // 6. Truncated gzip retains already-decompressed prefix instead of dropping it
        StringBuilder bigJson = new StringBuilder("{\"items\":[");
        for (int i = 0; i < 600; i++) {
            if (i > 0) bigJson.append(',');
            bigJson.append("\"row_").append(i).append("_你好\"");
        }
        bigJson.append("]}");
        byte[] fullGzip = gzip(bigJson.toString().getBytes(StandardCharsets.UTF_8));
        byte[] truncatedGzip = Arrays.copyOf(fullGzip, fullGzip.length - 16);
        NetworkCaptureManager.DecodedBody partialGz = NetworkCaptureManager.decodeBody(
                truncatedGzip, fullGzip.length, true, "application/json", "gzip");
        assertTrue(partialGz.truncated, "truncated gzip sets truncated=true");
        assertTrue(partialGz.text != null && partialGz.text.startsWith("{\"items\":[\"row_0_你好\""),
                "truncated gzip retains decompressed prefix");

        // 7. Deflate decompression (both zlib-wrapped RFC 1950 and raw RFC 1951)
        String deflateSrc = "{\"compression\":\"deflate_世界\"}";
        byte[] rawSrcBytes = deflateSrc.getBytes(StandardCharsets.UTF_8);
        NetworkCaptureManager.DecodedBody zlibDeflate = NetworkCaptureManager.decodeBody(
                deflateBytes(rawSrcBytes, false), rawSrcBytes.length, false, "application/json", "deflate");
        assertEq(deflateSrc, zlibDeflate.text, "RFC 1950 zlib deflate decoded");
        NetworkCaptureManager.DecodedBody rawDeflate = NetworkCaptureManager.decodeBody(
                deflateBytes(rawSrcBytes, true), rawSrcBytes.length, false, "application/json", "deflate");
        assertEq(deflateSrc, rawDeflate.text, "RFC 1951 raw deflate decoded");

        // 8. CJK exact byte accounting in NetworkCaptureManager (encoded.length vs 3x under-counted char length)
        NetworkCaptureManager.clearHistory();
        StringBuilder cjkSb = new StringBuilder(10_000);
        for (int i = 0; i < 10_000; i++) cjkSb.append('中');
        String cjkBody = cjkSb.toString();
        AtomicReference<byte[]> pushedEnvelope = new AtomicReference<>();
        NetworkCaptureManager.Listener testListener = pushedEnvelope::set;
        NetworkCaptureManager.setListener(testListener);
        try {
            org.json.JSONObject rec = NetworkCaptureManager.buildRecordJson(
                    501L, 1700000000000L, 10L, "Completed", "OkHttp", "POST", "https://example.com/cjk",
                    Collections.emptyList(), OkHttpHook.HEADER_STAGE_WIRE,
                    new NetworkCaptureManager.DecodedBody(cjkBody, cjkBody.getBytes(StandardCharsets.UTF_8).length, false, false),
                    "text/plain", 200, "OK", Collections.emptyList(), null, null, null);
            NetworkCaptureManager.emitRecord(rec, 501L, cjkBody.length());
            long retained = NetworkCaptureManager.totalRetainedBytes();
            assertTrue(retained >= 30_000L, "CJK retained byte accounting >= 30KB UTF-8 (actual=" + retained + ")");
            byte[] env = pushedEnvelope.get();
            assertTrue(env != null && new String(env, StandardCharsets.UTF_8).startsWith("{\"msg\":\"NetworkEvent\",\"record\":{"),
                    "listener receives pre-encoded NetworkEvent UTF-8 envelope bytes");
        } finally {
            NetworkCaptureManager.clearListener(testListener);
            NetworkCaptureManager.clearHistory();
        }

        // 9. PendingNetQueue enforces 16 MiB byte cap
        AgentEntry.PendingNetQueue pq = new AgentEntry.PendingNetQueue(
                AgentEntry.MAX_PENDING_NET_EVENTS, AgentEntry.MAX_PENDING_NET_BYTES);
        byte[] oneMb = new byte[1024 * 1024];
        for (int i = 0; i < 20; i++) {
            assertTrue(pq.offer(oneMb), "1MB offer succeeds with eviction");
        }
        assertTrue(pq.totalBytes() <= AgentEntry.MAX_PENDING_NET_BYTES, "PendingNetQueue bounded <= 16 MiB");
        assertEq(16, pq.size(), "PendingNetQueue retains latest 16 x 1MB entries");
        assertFalse(pq.offer(new byte[17 * 1024 * 1024]), "PendingNetQueue rejects single entry > 16 MiB");
    }

    private static void testUrlConnectionHookDefaultPortAndLoopback() throws Exception {
        // 1. DelegatingStreamHandler.getDefaultPort() fixes URL.equals for default ports
        //    Test both fallback (no overridden getDefaultPort -> https=443 / http=80) and reflection delegation (custom port)
        URLStreamHandler bareHandler = new URLStreamHandler() {
            @Override
            protected URLConnection openConnection(URL u) {
                return null;
            }
        };
        URLStreamHandler httpsHandler = UrlConnectionHook.wrapHandlerForTest("https", bareHandler);
        URL uHttpsExplicit = new URL("https", "a.com", 443, "/x", httpsHandler);
        URL uHttpsDefault = new URL("https", "a.com", -1, "/x", httpsHandler);
        assertTrue(uHttpsExplicit.equals(uHttpsDefault),
                "URL(\"https://a.com:443/x\").equals(URL(\"https://a.com/x\")) must be true");
        assertEq(uHttpsExplicit.hashCode(), uHttpsDefault.hashCode(), "HTTPS default-port URL hashCode equal");

        URLStreamHandler httpHandler = UrlConnectionHook.wrapHandlerForTest("http", bareHandler);
        URL uHttpExplicit = new URL("http", "a.com", 80, "/x", httpHandler);
        URL uHttpDefault = new URL("http", "a.com", -1, "/x", httpHandler);
        assertTrue(uHttpExplicit.equals(uHttpDefault),
                "URL(\"http://a.com:80/x\").equals(URL(\"http://a.com/x\")) must be true");

        URLStreamHandler customPortDelegate = new URLStreamHandler() {
            @Override protected URLConnection openConnection(URL u) { return null; }
            @Override protected int getDefaultPort() { return 8443; }
        };
        URLStreamHandler delegatedHandler = UrlConnectionHook.wrapHandlerForTest("https", customPortDelegate);
        URL uDelegatedExplicit = new URL("https", "a.com", 8443, "/x", delegatedHandler);
        URL uDelegatedDefault = new URL("https", "a.com", -1, "/x", delegatedHandler);
        assertTrue(uDelegatedExplicit.equals(uDelegatedDefault),
                "DelegatingStreamHandler delegates custom getDefaultPort() via reflection");

        // 2. Real loopback HttpServer verifying implicit getHeaderFields, 204/HEAD/404 completion, Application stage & buffer release
        HttpServer server = HttpServer.create(new InetSocketAddress("127.0.0.1", 0), 0);
        server.createContext("/ok", ex -> {
            byte[] reqBytes = ex.getRequestBody().readAllBytes();
            byte[] resp = ("echo:" + new String(reqBytes, StandardCharsets.UTF_8)).getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().add("Content-Type", "text/plain; charset=utf-8");
            ex.sendResponseHeaders(200, resp.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(resp);
            }
        });
        server.createContext("/nocontent", ex -> {
            ex.sendResponseHeaders(204, -1);
            ex.close();
        });
        server.createContext("/head", ex -> {
            ex.getResponseHeaders().add("X-Head", "1");
            ex.sendResponseHeaders(200, -1);
            ex.close();
        });
        server.createContext("/err404", ex -> {
            byte[] body = "{\"error\":\"not_found\"}".getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().add("Content-Type", "application/json");
            ex.sendResponseHeaders(404, body.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(body);
            }
        });
        server.createContext("/query", ex -> {
            String q = ex.getRequestURI().getRawQuery();
            String clientHdr = ex.getRequestHeaders().getFirst("X-Client");
            byte[] body = ("{\"q\":\"" + q + "\",\"client\":\"" + clientHdr + "\"}").getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().add("Content-Type", "application/json; charset=utf-8");
            ex.getResponseHeaders().add("X-Resp-Tag", "query-ok");
            ex.sendResponseHeaders(200, body.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(body);
            }
        });
        server.createContext("/chunked-gzip", ex -> {
            byte[] gz;
            try {
                gz = gzip("{\"chunked\":true,\"msg\":\"hello-chunked\"}".getBytes(StandardCharsets.UTF_8));
            } catch (Exception e) {
                throw new IOException(e);
            }
            ex.getResponseHeaders().add("Content-Type", "application/json");
            ex.getResponseHeaders().add("Content-Encoding", "gzip");
            // responseLength == 0 triggers HTTP/1.1 Transfer-Encoding: chunked in JDK HttpServer
            ex.sendResponseHeaders(200, 0);
            try (OutputStream os = ex.getResponseBody()) {
                int mid = gz.length / 2;
                os.write(gz, 0, mid);
                os.flush();
                os.write(gz, mid, gz.length - mid);
            }
        });
        server.createContext("/notmodified", ex -> {
            ex.getResponseHeaders().add("ETag", "\"v1\"");
            ex.sendResponseHeaders(304, -1);
            ex.close();
        });
        server.createContext("/err500", ex -> {
            byte[] body = "{\"error\":\"internal_boom\"}".getBytes(StandardCharsets.UTF_8);
            ex.getResponseHeaders().add("Content-Type", "application/json");
            ex.getResponseHeaders().add("X-Err-Id", "e500");
            ex.sendResponseHeaders(500, body.length);
            try (OutputStream os = ex.getResponseBody()) {
                os.write(body);
            }
        });
        server.start();
        int port = server.getAddress().getPort();
        NetworkCaptureManager.clearHistory();
        try {
            // a) POST /ok: request + response bodies captured, stage == Application, buffers cleared after completion
            HttpURLConnection cOk = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/ok").openConnection());
            cOk.setRequestMethod("POST");
            cOk.setDoOutput(true);
            cOk.setRequestProperty("Content-Type", "text/plain");
            try (OutputStream os = cOk.getOutputStream()) {
                os.write("ping".getBytes(StandardCharsets.UTF_8));
            }
            InputStream is = cOk.getInputStream();
            String respText = new String(is.readAllBytes(), StandardCharsets.UTF_8);
            is.close();
            assertEq("echo:ping", respText, "HttpURLConnection POST echo");
            // Verify TeeInputStream.buf and Tracker.reqBodyBuf are released (null) after completion
            Field teeBufF = is.getClass().getDeclaredField("buf");
            teeBufF.setAccessible(true);
            assertEq(null, teeBufF.get(is), "TeeInputStream.buf cleared after finish");
            Field trackerF = cOk.getClass().getDeclaredField("tracker");
            trackerF.setAccessible(true);
            Object tracker = trackerF.get(cOk);
            Field reqBufF = tracker.getClass().getDeclaredField("reqBodyBuf");
            reqBufF.setAccessible(true);
            assertEq(null, reqBufF.get(tracker), "Tracker.reqBodyBuf cleared after completion");

            // b) 204 No Content via getHeaderFields() implicit connect (never calling getInputStream or disconnect)
            HttpURLConnection c204 = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/nocontent").openConnection());
            assertTrue(c204.getHeaderFields() != null, "getHeaderFields implicit connect");

            // c) HEAD request via getResponseCode() only
            HttpURLConnection cHead = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/head").openConnection());
            cHead.setRequestMethod("HEAD");
            assertEq(200, cHead.getResponseCode(), "HEAD response code 200");

            // d) 404 without calling getErrorStream() or disconnect() must NOT stay Pending
            HttpURLConnection c404Skip = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/err404").openConnection());
            boolean threw404 = false;
            try {
                c404Skip.getInputStream();
            } catch (IOException expected) {
                threw404 = true;
            }
            assertTrue(threw404, "404 throws IOException on getInputStream");

            // e) 404 reading getErrorStream() updates record with error body
            HttpURLConnection c404Read = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/err404").openConnection());
            assertEq(404, c404Read.getResponseCode(), "404 status code");
            try (InputStream errIs = c404Read.getErrorStream()) {
                assertEq("{\"error\":\"not_found\"}",
                        new String(errIs.readAllBytes(), StandardCharsets.UTF_8), "404 error stream body");
            }

            // f) GET with query string & request/response headers
            HttpURLConnection cGet = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/query?a=1&b=2").openConnection());
            cGet.setRequestMethod("GET");
            cGet.setRequestProperty("X-Client", "aui-test");
            cGet.setRequestProperty("Accept", "application/json");
            assertEq(200, cGet.getResponseCode(), "GET /query 200");
            try (InputStream getIs = cGet.getInputStream()) {
                assertEq("{\"q\":\"a=1&b=2\",\"client\":\"aui-test\"}",
                        new String(getIs.readAllBytes(), StandardCharsets.UTF_8), "GET /query response");
            }

            // g) Chunked + gzip response: caller reads raw gzip intact while capture decodes JSON text
            HttpURLConnection cChunk = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/chunked-gzip").openConnection());
            assertEq(200, cChunk.getResponseCode(), "GET /chunked-gzip 200");
            byte[] rawGzResp;
            try (InputStream chunkIs = cChunk.getInputStream()) {
                rawGzResp = chunkIs.readAllBytes();
            }
            try (GZIPInputStream gis = new GZIPInputStream(new ByteArrayInputStream(rawGzResp))) {
                assertEq("{\"chunked\":true,\"msg\":\"hello-chunked\"}",
                        new String(gis.readAllBytes(), StandardCharsets.UTF_8),
                        "caller receives intact raw gzip stream on chunked response");
            }

            // h) 304 Not Modified (empty body -> Completed)
            HttpURLConnection c304 = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/notmodified").openConnection());
            assertEq(304, c304.getResponseCode(), "304 Not Modified status");

            // i) 500 Internal Server Error + custom response header + error stream body
            HttpURLConnection c500 = UrlConnectionHook.wrapConnectionForTest(
                    (HttpURLConnection) new URL("http://127.0.0.1:" + port + "/err500").openConnection());
            assertEq(500, c500.getResponseCode(), "500 status");
            try (InputStream err500 = c500.getErrorStream()) {
                assertEq("{\"error\":\"internal_boom\"}",
                        new String(err500.readAllBytes(), StandardCharsets.UTF_8), "500 error body");
            }

            WindowCollector.ExposedBaos histBaos = new WindowCollector.ExposedBaos(4096);
            NetworkCaptureManager.writeHistoryResponseToBaos(histBaos);
            String hist = toUtf8(histBaos);
            assertEq(9, NetworkCaptureManager.historySize(), "all 9 UrlConnection requests recorded");
            assertFalse(hist.contains("\"state\":\"Pending\""),
                    "none of 200/204/304/HEAD/404/500/chunked requests stuck in Pending");
            assertTrue(hist.contains("\"request_headers_stage\":\"Application\""),
                    "UrlConnectionHook emits Application request_headers_stage");
            assertTrue(hist.contains("\"status_code\":204"), "implicit getHeaderFields 204 recorded");
            assertTrue(hist.contains("\"status_code\":304"), "304 Not Modified recorded");
            assertTrue(hist.contains("\"status_code\":500"), "500 status recorded");
            String histLower = hist.toLowerCase(java.util.Locale.US);
            assertTrue(histLower.contains("\"x-client\"") && hist.contains("aui-test"), "GET request header captured");
            assertTrue(histLower.contains("\"x-resp-tag\"") && hist.contains("query-ok"), "GET response header captured");
            assertTrue(histLower.contains("\"x-err-id\"") && hist.contains("e500"), "500 response header captured");
            assertTrue(hist.contains("hello-chunked"), "chunked gzip response transparently decoded into history");
            assertTrue(hist.contains("\"method\":\"HEAD\""), "HEAD request recorded as Completed");
            assertTrue(hist.contains("not_found"), "404 error body captured");
            assertTrue(hist.contains("internal_boom"), "500 error body captured");
        } finally {
            server.stop(0);
            NetworkCaptureManager.clearHistory();
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeViewPropTarget implements PropertyMutator.ViewAdapter {
        Object background;
        float textSizePx;
        CharSequence text;
        boolean marginRelative;
        int marginStart;
        int marginEnd;
        int marginLeft;
        int marginTop;
        int marginRight;
        int marginBottom;
        String tagText;

        public String getTagText() { return tagText; }
        public void setTagText(String v) { this.tagText = v; }

        @Override public Object getBackground() { return background; }
        @Override public void setBackground(Object d) { this.background = d; }
        @Override public void setBackgroundColor(int argb) { this.background = Integer.valueOf(argb); }
        @Override public float getTextSizePx() { return textSizePx; }
        @Override public void setTextSizeSp(float sp) { this.textSizePx = sp * 2.75f; }
        @Override public void setTextSizePx(float px) { this.textSizePx = px; }
        @Override public CharSequence getText() { return text; }
        @Override public void setText(CharSequence t) { this.text = t; }
        @Override public boolean isMarginRelative() { return marginRelative; }
        @Override public int getMarginStart() { return marginStart; }
        @Override public int getMarginEnd() { return marginEnd; }
        @Override public int getMarginLeft() { return marginLeft; }
        @Override public int getMarginTop() { return marginTop; }
        @Override public int getMarginRight() { return marginRight; }
        @Override public int getMarginBottom() { return marginBottom; }
        @Override public void setMargins(int l, int t, int r, int b) {
            this.marginLeft = l;
            this.marginTop = t;
            this.marginRight = r;
            this.marginBottom = b;
            this.marginRelative = false;
        }
        @Override public void setTopMargin(int t) { this.marginTop = t; }
        @Override public void setBottomMargin(int b) { this.marginBottom = b; }
        @Override public void restoreRelativeMargins(int start, int end) {
            this.marginRelative = true;
            this.marginStart = start;
            this.marginEnd = end;
        }
        @Override public void requestLayoutAndInvalidate() {}
    }

    @SuppressWarnings("unused")
    private static final class FakeComposeOwnedLayer {
        float alpha = 1.0f;
        float scaleX = 1.0f;
        public float getAlpha() { return alpha; }
        public void setAlpha(float v) { this.alpha = v; }
        public float getScaleX() { return scaleX; }
        public void setScaleX(float v) { this.scaleX = v; }
        public void invalidate() {}
    }

    @SuppressWarnings("unused")
    private static final class FakeComposeCoord {
        private final FakeComposeOwnedLayer layer;
        FakeComposeCoord(FakeComposeOwnedLayer layer) { this.layer = layer; }
        public FakeComposeOwnedLayer getLayer() { return layer; }
    }

    @SuppressWarnings("unused")
    private static final class FakeComposeLayerNode {
        private final FakeComposeCoord coord;
        FakeComposeLayerNode(FakeComposeOwnedLayer layer) { this.coord = new FakeComposeCoord(layer); }
        public FakeComposeCoord getOuterCoordinator$ui_release() { return coord; }
    }

    private static void testFrameIoNodeRegistryAndPropertyMutator() throws Exception {
        // 1. FrameIo small, compressible, incompressible, slice write & releaseThreadLocals
        ByteArrayOutputStream wire = new ByteArrayOutputStream();
        Object lock = new Object();
        String small = "{\"msg\":\"Pong\",\"protocol_version\":1}";
        FrameIo.writeJson(wire, lock, small);

        byte[] prefix = "{\"msg\":\"Snapshot\",\"data\":\"".getBytes(StandardCharsets.UTF_8);
        StringBuilder rep = new StringBuilder();
        for (int i = 0; i < 3000; i++) rep.append('A');
        byte[] body = (rep.toString() + "\"}").getBytes(StandardCharsets.UTF_8);
        byte[] combined = new byte[10 + prefix.length + body.length];
        System.arraycopy(prefix, 0, combined, 10, prefix.length);
        System.arraycopy(body, 0, combined, 10 + prefix.length, body.length);
        FrameIo.writeJsonBytesLocked(wire, combined, 10, prefix.length + body.length);

        // Incompressible >=1KB payload falls back to FRAME_JSON
        byte[] rand = new byte[1500];
        new Random(42).nextBytes(rand);
        FrameIo.writeJsonBytesLocked(wire, rand, 0, rand.length);

        // Release Deflater ThreadLocal cleanly and confirm subsequent write still works
        FrameIo.releaseThreadLocals();
        FrameIo.writeJson(wire, lock, small);
        FrameIo.releaseThreadLocals();

        ByteArrayInputStream bis = new ByteArrayInputStream(wire.toByteArray());
        FrameIo.Frame f1 = FrameIo.readFrame(bis);
        assertEq(FrameIo.FRAME_JSON, f1.kind, "small JSON uncompressed");
        assertEq(small, new String(f1.payload, StandardCharsets.UTF_8), "small JSON roundtrip");
        FrameIo.Frame f2 = FrameIo.readFrame(bis);
        assertEq(FrameIo.FRAME_JSON_ZLIB, f2.kind, "compressible slice uses FRAME_JSON_ZLIB");
        assertTrue(f2.payload.length < prefix.length + body.length, "compressed slice smaller than raw");
        FrameIo.Frame f3 = FrameIo.readFrame(bis);
        assertEq(FrameIo.FRAME_JSON, f3.kind, "incompressible >=1KB falls back to FRAME_JSON");
        FrameIo.Frame f4 = FrameIo.readFrame(bis);
        assertEq(small, new String(f4.payload, StandardCharsets.UTF_8), "FrameIo works after releaseThreadLocals");

        // 2. AgentEntry.extractProbeHash
        assertEq("1a2b3c4d", AgentEntry.extractProbeHash("/data/user/0/pkg/code_cache/aui_agent_1a2b3c4d.dex"),
                "extractProbeHash valid hex");
        assertEq(null, AgentEntry.extractProbeHash("/data/user/0/pkg/code_cache/aui_agent_nothex!.dex"),
                "extractProbeHash rejects non-hex");
        assertEq(null, AgentEntry.extractProbeHash(null), "extractProbeHash handles null");

        // 3. NodeRegistry.runWithTimeout cancellation guard stops late queued work from running
        AtomicReference<Runnable> queuedTask = new AtomicReference<>();
        AtomicInteger executedCount = new AtomicInteger(0);
        boolean timedOut = false;
        try {
            NodeRegistry.runWithTimeout(queuedTask::set, () -> {
                executedCount.incrementAndGet();
                return "late";
            }, 15);
        } catch (IllegalStateException expected) {
            timedOut = true;
        }
        assertTrue(timedOut, "runWithTimeout throws on timeout");
        assertTrue(queuedTask.get() != null, "runnable was posted");
        queuedTask.get().run(); // simulate main Looper finally dequeuing the stale task
        assertEq(0, executedCount.get(), "cancelled timed-out task must NEVER execute");

        // 4. PropertyMutator: validate-before-save, Drawable baseline, raw px textSize, RTL margin, null String, ResetProperty
        PropertyMutator.resetAll();
        FakeViewPropTarget target = new FakeViewPropTarget();
        Object originalDrawable = new Object();
        target.background = originalDrawable;
        target.textSizePx = 42.5f;
        target.text = "Init";
        target.marginRelative = true;
        target.marginStart = 16;
        target.marginEnd = 24;
        target.marginLeft = 24;
        target.marginTop = 10;
        target.marginRight = 16;
        target.marginBottom = 12;
        target.tagText = null;
        long vid = NodeRegistry.idFor(target);

        // Invalid inputs MUST throw without recording dirty baselines
        boolean badColorThrew = false;
        try {
            PropertyMutator.applyProperty(vid, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "not-hex"));
        } catch (IllegalArgumentException expected) {
            badColorThrew = true;
        }
        assertTrue(badColorThrew, "invalid color rejected");
        boolean badCustomThrew = false;
        try {
            PropertyMutator.applyProperty(vid, "custom:DoesNotExist", new org.json.JSONObject().put("type", "String").put("val", "x"));
        } catch (NoSuchMethodException expected) {
            badCustomThrew = true;
        }
        assertTrue(badCustomThrew, "missing custom setter rejected");
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "failed edits must NOT pollute ORIGINALS");

        // Mutate bg_color, text_size_sp, margin_top (preserves RTL), margin_left (clears RTL), custom:TagText (null -> "abc")
        PropertyMutator.applyProperty(vid, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "#FFFF0000"));
        assertTrue(target.background != originalDrawable, "bg_color overwritten");
        PropertyMutator.applyProperty(vid, "text_size_sp", new org.json.JSONObject().put("type", "Float").put("val", 20.0));
        assertEq(55.0f, target.textSizePx, "text_size_sp mutated");
        PropertyMutator.applyProperty(vid, "margin_top", new org.json.JSONObject().put("type", "Int").put("val", 30));
        assertTrue(target.marginRelative, "margin_top edit must preserve RTL relative flags");
        PropertyMutator.applyProperty(vid, "margin_left", new org.json.JSONObject().put("type", "Int").put("val", 50));
        assertFalse(target.marginRelative, "margin_left edit clears relative flag during live override");
        PropertyMutator.applyProperty(vid, "custom:TagText", new org.json.JSONObject().put("type", "String").put("val", "abc"));
        assertEq("abc", target.tagText, "custom String mutated");

        // Single-property restores
        assertEq(1, PropertyMutator.resetProperty(vid, "bg_color"), "resetProperty bg_color");
        assertTrue(target.background == originalDrawable, "bg_color single reset restores exact original Drawable");
        assertEq(1, PropertyMutator.resetProperty(vid, "text_size_sp"), "resetProperty text_size_sp");
        assertEq(42.5f, target.textSizePx, "text_size_sp single reset restores exact raw px baseline");
        assertEq(1, PropertyMutator.resetProperty(vid, "margin_left"), "resetProperty margin_left");
        assertEq(24, target.marginLeft, "margin_left restored");
        assertTrue(target.marginRelative && target.marginStart == 16 && target.marginEnd == 24,
                "margin_left single reset restores RTL start/end margins");
        assertEq(1, PropertyMutator.resetProperty(vid, "custom:TagText"), "resetProperty custom:TagText");
        assertEq(null, target.tagText, "null String custom prop restores null (not literal \"null\")");
        assertEq(1, PropertyMutator.resetProperty(vid, "margin_top"), "resetProperty margin_top");
        assertEq(10, target.marginTop, "margin_top restored");
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "all single-property resets clear dirty state");

        // Compose GraphicsLayer single-property restore
        FakeComposeOwnedLayer layer = new FakeComposeOwnedLayer();
        FakeComposeLayerNode cNode = new FakeComposeLayerNode(layer);
        long cid = NodeRegistry.idFor(cNode);
        PropertyMutator.applyProperty(cid, "alpha", new org.json.JSONObject().put("type", "Float").put("val", 0.5));
        PropertyMutator.applyProperty(cid, "scale_x", new org.json.JSONObject().put("type", "Float").put("val", 1.5));
        assertEq(0.5f, layer.alpha, "compose alpha mutated");
        assertEq(1.5f, layer.scaleX, "compose scale_x mutated");
        assertEq(1, PropertyMutator.resetProperty(cid, "alpha"), "compose single resetProperty alpha");
        assertEq(1.0f, layer.alpha, "compose alpha restored");
        assertEq(1.5f, layer.scaleX, "compose scale_x untouched by alpha reset");
        assertEq(1, PropertyMutator.getAliveDirtyNodeIds().length(), "compose node still dirty for scale_x");
        assertEq(1, PropertyMutator.resetProperty(cid, "scale_x"), "compose single resetProperty scale_x");
        assertEq(1.0f, layer.scaleX, "compose scale_x restored");
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "compose node clean after both resets");
    }

    private static final class FakeSemKey {
        private final String name;

        FakeSemKey(String name) {
            this.name = name;
        }

        public String getName() {
            return name;
        }

        @Override
        public String toString() {
            return "AccessibilityKey: " + name;
        }
    }

    private static final class FakeSemConfig implements Iterable<Map.Entry<FakeSemKey, Object>> {
        private final Map<FakeSemKey, Object> entries = new LinkedHashMap<>();

        FakeSemConfig put(String key, Object val) {
            entries.put(new FakeSemKey(key), val);
            return this;
        }

        @Override
        public Iterator<Map.Entry<FakeSemKey, Object>> iterator() {
            return entries.entrySet().iterator();
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeCompose111Node {
        private final FakeSemConfig cfg;

        FakeCompose111Node(FakeSemConfig cfg) {
            this.cfg = cfg;
        }

        public FakeSemConfig getSemanticsConfiguration() {
            return cfg;
        }
    }

    @SuppressWarnings("unused")
    private static final class FakeCompose16Node {
        private final FakeSemConfig cfg;

        FakeCompose16Node(FakeSemConfig cfg) {
            this.cfg = cfg;
        }

        public FakeSemConfig getCollapsedSemantics$ui_release() {
            return cfg;
        }
    }

    private static void testComposeInspectorHelpers() {
        // MeasurePolicy classification across Compose 1.0-1.11 + Material3 + Coil + custom composables
        assertEq("ComposeRoot", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.ui.layout.RootMeasurePolicy"), "RootMeasurePolicy");
        assertEq("Box", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.BoxMeasurePolicy"), "BoxMeasurePolicy");
        assertEq("Box", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.BoxKt$EmptyBoxMeasurePolicy$1"), "EmptyBoxMeasurePolicy");
        assertEq("Column", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.ColumnMeasurePolicy"), "ColumnMeasurePolicy");
        assertEq("Row", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.RowMeasurePolicy"), "RowMeasurePolicy");
        assertEq("Spacer", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.SpacerMeasurePolicy"), "SpacerMeasurePolicy");
        assertEq("FlowRow", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.FlowLayoutKt$rowMeasurementHelper$1$1"), "FlowRow");
        assertEq("FlowColumn", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.FlowLayoutKt$columnMeasurementHelper$1$1"), "FlowColumn");
        assertEq("Image", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.ImageKt$Image$1$1"), "ImageKt");
        assertEq("Text", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.text.EmptyMeasurePolicy"), "EmptyMeasurePolicy");
        assertEq("Text", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.text.LinksTextMeasurePolicy"), "LinksTextMeasurePolicy");
        assertEq("TextField", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.text.CoreTextFieldKt$CoreTextField$8$1$1$2"), "CoreTextField");
        assertEq("TopAppBar", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.material3.TopAppBarMeasurePolicy"), "TopAppBar");
        assertEq("Chip", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.material3.ChipLayoutMeasurePolicy"), "ChipLayout");
        assertEq("NavigationBarItem", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.material3.NavigationBarKt$NavigationBarItemLayout$1$1"), "NavigationBarItem");
        assertEq("NavigationSuiteScaffold", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldKt$NavigationSuiteScaffoldLayout$2$1"), "NavigationSuiteScaffold");
        assertEq("AsyncImage", ComposeNodeNamer.classifyMeasurePolicyName("coil.compose.AsyncImageKt$Content$2"), "AsyncImage");
        assertEq("Scrollbar", ComposeNodeNamer.classifyMeasurePolicyName("com.google.samples.apps.nowinandroid.core.designsystem.component.scrollbar.ScrollbarKt$Scrollbar$5$2$1"), "Custom Scrollbar");
        assertEq("SubcomposeLayout", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.ui.layout.LayoutNodeSubcompositionsState$createMeasurePolicy$1"), "SubcomposeLayout");
        assertEq("Dialog", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.ui.window.AndroidDialog_androidKt$DialogLayout$1$1"), "Dialog");
        assertEq("Box", ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.foundation.layout.BoxKt$$ExternalSyntheticLambda0"), "Indy lambda");
        assertEq(null, ComposeNodeNamer.classifyMeasurePolicyName("androidx.compose.ui.spatial.EmptyFillMeasurePolicy"), "Generic EmptyFill");

        // SlotTable sourceInfo parsing
        String[] parsed = ComposeNodeNamer.parseComposeSourceInfo(
                "C(NewsResourceCardExpanded)P(1,2)45@1820L123:NewsResourceCard.kt#2w3rfo");
        assertEq("NewsResourceCardExpanded", parsed[0], "sourceInfo name");
        assertEq("NewsResourceCard.kt:45", parsed[1], "sourceInfo file:line");
        String[] parsedNoLine = ComposeNodeNamer.parseComposeSourceInfo("CC(Column):Column.kt#2w3rfo");
        assertEq("Column", parsedNoLine[0], "sourceInfo CC name");
        assertEq("Column.kt:1", parsedNoLine[1], "sourceInfo fallback line");

        // Compose 1.11 semantics extraction + ensuring GetTextLayoutResult does NOT pollute text
        FakeSemConfig cfg111 = new FakeSemConfig()
                .put("Text", Arrays.asList("Now in Android"))
                .put("GetTextLayoutResult", "AccessibilityAction(label=null, action=Function1)")
                .put("ContentDescription", Arrays.asList("Search"))
                .put("TestTag", "niaTopAppBar")
                .put("Role", "Button")
                .put("OnClick", "AccessibilityAction(label=null)")
                .put("Selected", Boolean.TRUE);
        ComposeInspector.SemanticsInfo sem111 = ComposeInspector.extractSemanticsInfo(new FakeCompose111Node(cfg111));
        assertEq("Now in Android", sem111.text, "Compose 1.11 text");
        assertEq("Search", sem111.contentDesc, "Compose 1.11 contentDesc");
        assertEq("niaTopAppBar", sem111.testTag, "Compose 1.11 testTag");
        assertEq("Button", sem111.role, "Compose 1.11 role");
        assertTrue(sem111.hasOnClick, "Compose 1.11 clickable");
        assertTrue(sem111.selected, "Compose 1.11 selected");

        // Compose 1.0-1.7 legacy semantics extraction
        FakeSemConfig cfg16 = new FakeSemConfig()
                .put("EditableText", "Hello")
                .put("Disabled", "Unit");
        ComposeInspector.SemanticsInfo sem16 = ComposeInspector.extractSemanticsInfo(new FakeCompose16Node(cfg16));
        assertEq("Hello", sem16.text, "Compose 1.6 EditableText");
        assertTrue(sem16.disabled, "Compose 1.6 disabled");

        // Simple name priority
        ComposeInspector.SemanticsInfo emptySem = new ComposeInspector.SemanticsInfo();
        ComposeNodeNamer.ModifierHints textMod = new ComposeNodeNamer.ModifierHints();
        textMod.isText = true;
        assertEq("Text", ComposeNodeNamer.formatSimpleName(null, false, "Box", textMod, emptySem, null), "Text modifier wins");
        assertEq("NewsCard", ComposeNodeNamer.formatSimpleName("NewsCard", false, "Column", null, emptySem, null), "Composable origin wins");
        assertEq("AndroidView", ComposeNodeNamer.formatSimpleName(null, true, "Box", null, emptySem, null), "Interop AndroidView");
        ComposeNodeNamer.ModifierHints iconMod = new ComposeNodeNamer.ModifierHints();
        iconMod.isImage = true;
        assertEq("Icon", ComposeNodeNamer.formatSimpleName(null, false, "Box", iconMod, emptySem, null), "Box+Painter -> Icon");
        assertEq("Image", ComposeNodeNamer.formatSimpleName(null, false, "Image", iconMod, emptySem, null), "Image+Painter -> Image");
        ComposeNodeNamer.ModifierHints canvasMod = new ComposeNodeNamer.ModifierHints();
        canvasMod.isCanvas = true;
        assertEq("Canvas", ComposeNodeNamer.formatSimpleName(null, false, "Spacer", canvasMod, emptySem, null), "Spacer+DrawBehind -> Canvas");
        ComposeNodeNamer.ModifierHints lazyMod = new ComposeNodeNamer.ModifierHints();
        lazyMod.lazyName = "LazyStaggeredGrid";
        assertEq("LazyStaggeredGrid", ComposeNodeNamer.formatSimpleName(null, false, "SubcomposeLayout", lazyMod, emptySem, null), "Subcompose+Lazy -> LazyStaggeredGrid");
        assertEq("Button", ComposeNodeNamer.formatSimpleName(null, false, "Box", null, sem111, null), "Box+Role -> Button");
        assertEq("Column", ComposeNodeNamer.formatSimpleName(null, false, "Column", null, emptySem, null), "Column kept");
        assertEq("ComposeNode", ComposeNodeNamer.formatSimpleName(null, false, null, null, emptySem, null), "Fallback ComposeNode");

        // Preview truncation & newline normalization
        assertEq("line1 line2", ComposeNodeNamer.truncatePreview("line1\nline2"), "newline collapse");
        assertEq("1234567890123456789012345678901234567890…",
                ComposeNodeNamer.truncatePreview("12345678901234567890123456789012345678901"), "40-char truncation");
    }

    // ---- Host-JVM reflective OkHttp 3/4/5 simulation for Shift Left regression guard ----

    @SuppressWarnings("unused")
    public static final class FakeHeaders {
        private final List<String[]> entries;

        FakeHeaders(List<String[]> entries) {
            this.entries = new ArrayList<>(entries);
        }

        public int size() {
            return entries.size();
        }

        public String name(int i) {
            return entries.get(i)[0];
        }

        public String value(int i) {
            return entries.get(i)[1];
        }

        String get(String key) {
            for (String[] kv : entries) {
                if (kv[0].equalsIgnoreCase(key)) return kv[1];
            }
            return null;
        }

        FakeHeaders withHeader(String k, String v) {
            List<String[]> next = new ArrayList<>();
            for (String[] kv : entries) {
                if (!kv[0].equalsIgnoreCase(k)) next.add(kv);
            }
            next.add(new String[]{k, v});
            return new FakeHeaders(next);
        }

        FakeHeaders withoutHeader(String k) {
            List<String[]> next = new ArrayList<>();
            for (String[] kv : entries) {
                if (!kv[0].equalsIgnoreCase(k)) next.add(kv);
            }
            return new FakeHeaders(next);
        }
    }

    @SuppressWarnings("unused")
    public static final class FakeRequest {
        private final String method;
        private final String url;
        private final FakeHeaders headers;

        FakeRequest(String method, String url, FakeHeaders headers) {
            this.method = method;
            this.url = url;
            this.headers = headers;
        }

        public String method() {
            return method;
        }

        public String url() {
            return url;
        }

        public FakeHeaders headers() {
            return headers;
        }

        FakeRequest withHeaders(FakeHeaders next) {
            return new FakeRequest(method, url, next);
        }
    }

    @SuppressWarnings("unused")
    public static final class FakeResponse {
        private final FakeRequest request;
        private final FakeResponse networkResponse;
        private final int code;
        private final String message;

        FakeResponse(FakeRequest request, FakeResponse networkResponse, int code, String message) {
            this.request = request;
            this.networkResponse = networkResponse;
            this.code = code;
            this.message = message;
        }

        public FakeRequest request() {
            return request;
        }

        public FakeResponse networkResponse() {
            return networkResponse;
        }

        public int code() {
            return code;
        }

        public String message() {
            return message;
        }
    }

    public interface FakeInterceptor {
        FakeResponse intercept(FakeChain chain) throws IOException;
    }

    public static final class FakeChain {
        private final List<FakeInterceptor> list;
        private final int index;
        private final FakeRequest request;
        private final FakeTerminal terminal;

        FakeChain(List<FakeInterceptor> list, int index, FakeRequest request, FakeTerminal terminal) {
            this.list = list;
            this.index = index;
            this.request = request;
            this.terminal = terminal;
        }

        public FakeRequest request() {
            return request;
        }

        public FakeResponse proceed(FakeRequest nextRequest) throws IOException {
            if (index >= list.size()) {
                return terminal.execute(nextRequest);
            }
            FakeInterceptor interceptor = list.get(index);
            FakeChain next = new FakeChain(list, index + 1, nextRequest, terminal);
            return interceptor.intercept(next);
        }
    }

    @FunctionalInterface
    private interface FakeTerminal {
        FakeResponse execute(FakeRequest request) throws IOException;
    }

    @SuppressWarnings("unused")
    private static final class FakeOkHttpClient {
        private List<FakeInterceptor> interceptors;
        private List<FakeInterceptor> networkInterceptors;

        FakeOkHttpClient(List<FakeInterceptor> interceptors, List<FakeInterceptor> networkInterceptors) {
            this.interceptors = Collections.unmodifiableList(new ArrayList<>(interceptors));
            this.networkInterceptors = Collections.unmodifiableList(new ArrayList<>(networkInterceptors));
        }

        List<FakeInterceptor> getInterceptors() {
            return interceptors;
        }

        List<FakeInterceptor> getNetworkInterceptors() {
            return networkInterceptors;
        }

        FakeOkHttpClient derive(List<FakeInterceptor> extraApp, List<FakeInterceptor> extraNet) {
            List<FakeInterceptor> nextApp = new ArrayList<>(interceptors);
            nextApp.addAll(extraApp);
            List<FakeInterceptor> nextNet = new ArrayList<>(networkInterceptors);
            nextNet.addAll(extraNet);
            return new FakeOkHttpClient(nextApp, nextNet);
        }
    }

    private static final class ChildFirstOkHttpHookLoader extends URLClassLoader {
        ChildFirstOkHttpHookLoader(URL[] urls, ClassLoader parent) {
            super(urls, parent);
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            if (name.equals("dev.aui.agent.OkHttpHook") || name.startsWith("dev.aui.agent.OkHttpHook$")) {
                Class<?> loaded = findLoadedClass(name);
                if (loaded == null) {
                    loaded = findClass(name);
                }
                if (resolve) resolveClass(loaded);
                return loaded;
            }
            return super.loadClass(name, resolve);
        }
    }

    private static String findHeaderValue(List<String[]> headers, String name) {
        for (String[] kv : headers) {
            if (kv[0].equalsIgnoreCase(name)) return kv[1];
        }
        return null;
    }

    private static FakeRequest runAppInterceptors(List<FakeInterceptor> interceptors, FakeRequest start) {
        FakeRequest cur = start;
        for (FakeInterceptor it : interceptors) {
            if (java.lang.reflect.Proxy.isProxyClass(it.getClass())) {
                continue;
            }
            try {
                FakeRequest[] captured = new FakeRequest[1];
                it.intercept(new FakeChain(Collections.emptyList(), 0, cur, req -> {
                    captured[0] = req;
                    return new FakeResponse(req, null, 200, "OK");
                }));
                if (captured[0] != null) cur = captured[0];
            } catch (IOException e) {
                throw new AssertionError("unexpected IOException in app interceptor", e);
            }
        }
        return cur;
    }

    private static List<OkHttpHook.CapturedRequest> testOkHttpHookPipelineOrderingAndStages() throws Exception {
        ClassLoader cl = AgentPureSelfTest.class.getClassLoader();
        FakeInterceptor mdcExtractor = chain -> {
            FakeRequest req = chain.request();
            FakeHeaders h = req.headers()
                    .withHeader("traceId", "")
                    .withHeader("rawTraceId", "")
                    .withHeader("businessTag", "APP-API")
                    .withHeader("dev-uid", "u_test_1");
            return chain.proceed(req.withHeaders(h));
        };
        FakeInterceptor bridgeInterceptor = chain -> {
            FakeRequest req = chain.request();
            FakeHeaders h = req.headers()
                    .withHeader("Host", "qa-bff.vansound.com")
                    .withHeader("Connection", "Keep-Alive")
                    .withHeader("Accept-Encoding", "gzip")
                    .withHeader("User-Agent", "okhttp/4.11.0");
            return chain.proceed(req.withHeaders(h));
        };
        FakeInterceptor traceLogInterceptor = chain -> {
            FakeRequest req = chain.request();
            FakeHeaders h = req.headers()
                    .withoutHeader("traceId")
                    .withoutHeader("rawTraceId")
                    .withoutHeader("businessTag")
                    .withHeader("dev-trace-id", "e58992d624544ef68a1daedf0b539706");
            return chain.proceed(req.withHeaders(h));
        };

        // 1. Normal Completed request -> Wire headers (no traceId/rawTraceId/businessTag; has Host + dev-trace-id)
        FakeOkHttpClient directClient = new FakeOkHttpClient(
                Collections.singletonList(mdcExtractor),
                Collections.singletonList(traceLogInterceptor)
        );
        assertTrue(OkHttpHook.patchClient(directClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                "patchClient hooks direct OkHttpClient");
        assertFalse(OkHttpHook.patchClient(directClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                "second patchClient on aligned client is no-op");
        assertEq(2, directClient.getInterceptors().size(), "direct interceptors size");
        assertEq(2, directClient.getNetworkInterceptors().size(), "direct networkInterceptors size");

        FakeRequest initialReq = new FakeRequest(
                "GET",
                "https://qa-bff.vansound.com/api/messages/unread/stats",
                new FakeHeaders(Collections.emptyList())
        );
        FakeRequest appReq = runAppInterceptors(directClient.getInterceptors(), initialReq);
        List<String[]> appHeaders = OkHttpHook.extractHeaders(appReq.headers());
        assertEq("", findHeaderValue(appHeaders, "traceId"), "pre-wire app headers contain empty traceId");
        assertEq("", findHeaderValue(appHeaders, "rawTraceId"), "pre-wire app headers contain empty rawTraceId");
        assertEq("APP-API", findHeaderValue(appHeaders, "businessTag"), "pre-wire app headers contain businessTag");

        OkHttpHook.RequestSlot slot1 = new OkHttpHook.RequestSlot();
        OkHttpHook.RequestSlot prev1 = OkHttpHook.pushWireRequestSlot(slot1);
        FakeResponse completedResp;
        try {
            List<FakeInterceptor> netChain = new ArrayList<>();
            netChain.add(bridgeInterceptor);
            netChain.addAll(directClient.getNetworkInterceptors());
            completedResp = new FakeChain(netChain, 0, appReq, wireReq -> {
                FakeResponse netResp = new FakeResponse(wireReq, null, 200, "OK");
                return new FakeResponse(appReq, netResp, 200, "OK");
            }).proceed(appReq);
        } finally {
            OkHttpHook.popWireRequestSlot(prev1);
        }
        OkHttpHook.CapturedRequest completedWire = OkHttpHook.resolveCompletedRequest(
                appReq, appReq.method(), appReq.url(), appHeaders, completedResp, slot1.wireRequest, null);
        assertEq(OkHttpHook.HEADER_STAGE_WIRE, completedWire.headersStage, "completed stage must be Wire");
        assertTrue(completedWire.headersUpdated, "completed headers must update over Pending");
        assertEq("qa-bff.vansound.com", findHeaderValue(completedWire.headers, "Host"), "completed Host");
        assertEq("e58992d624544ef68a1daedf0b539706",
                findHeaderValue(completedWire.headers, "dev-trace-id"), "completed dev-trace-id");
        assertEq(null, findHeaderValue(completedWire.headers, "traceId"), "completed must strip traceId");
        assertEq(null, findHeaderValue(completedWire.headers, "rawTraceId"), "completed must strip rawTraceId");
        assertEq(null, findHeaderValue(completedWire.headers, "businessTag"), "completed must strip businessTag");

        // 2. Derived newBuilder() client: base rawClient hooked BEFORE app adds MdcExtractor & TraceLogInterceptor.
        // Without tail repositioning, AuiNetworkObserverHandler sits BEFORE TraceLogInterceptor and captures stale traceId!
        FakeOkHttpClient rawClient = new FakeOkHttpClient(Collections.emptyList(), Collections.emptyList());
        assertTrue(OkHttpHook.patchClient(rawClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                "patchClient hooks base rawClient");
        FakeOkHttpClient derivedClient = rawClient.derive(
                Collections.singletonList(mdcExtractor),
                Collections.singletonList(traceLogInterceptor)
        );
        // Reposition via patchClient AND verify ensureClientTailAligned on a second derived copy
        FakeOkHttpClient derivedClient2 = rawClient.derive(
                Collections.singletonList(mdcExtractor),
                Collections.singletonList(traceLogInterceptor)
        );
        assertTrue(OkHttpHook.patchClient(derivedClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                "patchClient must reposition proxies to tail on derived client");
        assertTrue(OkHttpHook.ensureClientTailAligned(derivedClient2, FakeInterceptor.class, cl),
                "ensureClientTailAligned must reposition proxies to tail on first request");
        assertFalse(OkHttpHook.ensureClientTailAligned(derivedClient2, FakeInterceptor.class, cl),
                "ensureClientTailAligned becomes no-op once aligned");
        assertEq(2, derivedClient.getInterceptors().size(), "derived interceptors preserved without duplicates");
        assertEq(2, derivedClient.getNetworkInterceptors().size(), "derived networkInterceptors preserved without duplicates");
        assertTrue(java.lang.reflect.Proxy.isProxyClass(derivedClient.getInterceptors().get(1).getClass()),
                "AuiInterceptorHandler must be at tail of derived interceptors");
        assertTrue(java.lang.reflect.Proxy.isProxyClass(derivedClient.getNetworkInterceptors().get(1).getClass()),
                "AuiNetworkObserverHandler must be at tail of derived networkInterceptors");

        // Post-connect failure (CallServerInterceptor throws SocketTimeoutException) on derivedClient:
        // Must still capture post-TraceLogInterceptor wire headers (dev-trace-id, NO traceId/rawTraceId/businessTag).
        OkHttpHook.RequestSlot slot2 = new OkHttpHook.RequestSlot();
        OkHttpHook.RequestSlot prev2 = OkHttpHook.pushWireRequestSlot(slot2);
        boolean sawPostConnectErr = false;
        try {
            List<FakeInterceptor> netChain = new ArrayList<>();
            netChain.add(bridgeInterceptor);
            netChain.addAll(derivedClient.getNetworkInterceptors());
            new FakeChain(netChain, 0, appReq, wireReq -> {
                throw new IOException("Read timed out");
            }).proceed(appReq);
        } catch (IOException expected) {
            sawPostConnectErr = true;
        } finally {
            OkHttpHook.popWireRequestSlot(prev2);
        }
        assertTrue(sawPostConnectErr, "post-connect IOException thrown");
        OkHttpHook.CapturedRequest failedPostConnect = OkHttpHook.resolveFailedRequest(
                appReq.method(), appReq.url(), appHeaders, slot2.wireRequest);
        assertEq(OkHttpHook.HEADER_STAGE_WIRE, failedPostConnect.headersStage,
                "post-connect failure on derived client must report Wire stage");
        assertTrue(failedPostConnect.headersUpdated, "post-connect failure must replace Pending headers");
        assertEq("e58992d624544ef68a1daedf0b539706",
                findHeaderValue(failedPostConnect.headers, "dev-trace-id"),
                "post-connect failure on derived client must have dev-trace-id");
        assertEq(null, findHeaderValue(failedPostConnect.headers, "traceId"),
                "post-connect failure on derived client must not retain traceId");
        assertEq(null, findHeaderValue(failedPostConnect.headers, "rawTraceId"),
                "post-connect failure on derived client must not retain rawTraceId");
        assertEq(null, findHeaderValue(failedPostConnect.headers, "businessTag"),
                "post-connect failure on derived client must not retain businessTag");

        // 3. Pre-connect failure (reproduces https://10.90.1.50:30402 SSLHandshakeException before networkInterceptors):
        // networkInterceptors NEVER execute, so slot.wireRequest is null and stage MUST be Application (not Wire!).
        FakeRequest preConnectReq = new FakeRequest(
                "GET",
                "https://10.90.1.50:30402/api/messages/unread/stats",
                appReq.headers()
        );
        OkHttpHook.CapturedRequest failedPreConnect = OkHttpHook.resolveFailedRequest(
                preConnectReq.method(), preConnectReq.url(), appHeaders, null);
        assertEq(OkHttpHook.HEADER_STAGE_APPLICATION, failedPreConnect.headersStage,
                "pre-connect failure must report Application stage, not Wire");
        assertFalse(failedPreConnect.headersUpdated, "pre-connect failure has no updated wire headers");
        assertEq("", findHeaderValue(failedPreConnect.headers, "traceId"), "pre-connect retains app headers honestly");

        // 4. Cache-only completed response (networkResponse == null && observedWireReq == null) -> Application stage
        FakeResponse cacheOnlyResp = new FakeResponse(appReq, null, 200, "OK");
        OkHttpHook.CapturedRequest cacheOnly = OkHttpHook.resolveCompletedRequest(
                appReq, appReq.method(), appReq.url(), appHeaders, cacheOnlyResp, null, null);
        assertEq(OkHttpHook.HEADER_STAGE_APPLICATION, cacheOnly.headersStage,
                "cache-only response without networkResponse must report Application stage");

        // 5. Cross-ClassLoader duplicate injection guard (reproduces double DEX attach into same PID)
        URL classesUrl = OkHttpHook.class.getProtectionDomain().getCodeSource().getLocation();
        try (ChildFirstOkHttpHookLoader foreignCl = new ChildFirstOkHttpHookLoader(new URL[]{classesUrl}, cl)) {
            Class<?> foreignHook = foreignCl.loadClass("dev.aui.agent.OkHttpHook");
            assertTrue(foreignHook != OkHttpHook.class, "foreign OkHttpHook loaded in distinct ClassLoader");
            Method foreignPatch = foreignHook.getDeclaredMethod(
                    "patchClient", Object.class, Class.class, Class.class, ClassLoader.class);
            foreignPatch.setAccessible(true);
            FakeOkHttpClient dupClient = new FakeOkHttpClient(
                    Collections.singletonList(mdcExtractor),
                    Collections.singletonList(traceLogInterceptor)
            );
            assertTrue((Boolean) foreignPatch.invoke(null, dupClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                    "foreign OkHttpHook patches client first");
            assertTrue(OkHttpHook.patchClient(dupClient, FakeOkHttpClient.class, FakeInterceptor.class, cl),
                    "current OkHttpHook replaces foreign ClassLoader proxy");
            assertEq(2, dupClient.getInterceptors().size(),
                    "cross-ClassLoader re-attach must not duplicate AuiInterceptorHandler");
            assertEq(2, dupClient.getNetworkInterceptors().size(),
                    "cross-ClassLoader re-attach must not duplicate AuiNetworkObserverHandler");
        }

        return Arrays.asList(completedWire, failedPostConnect, failedPreConnect);
    }

    private static void writeNetworkContractFixture(
            Path outPath,
            List<OkHttpHook.CapturedRequest> samples
    ) throws Exception {
        NetworkCaptureManager.clearHistory();
        String[] states = new String[]{"Completed", "Failed", "Failed"};
        Integer[] codes = new Integer[]{200, null, null};
        String[] errors = new String[]{null, "Read timed out", "SSLHandshakeException: Trust anchor not found"};
        for (int i = 0; i < samples.size(); i++) {
            OkHttpHook.CapturedRequest cap = samples.get(i);
            long reqId = i + 1L;
            org.json.JSONObject rec = NetworkCaptureManager.buildRecordJson(
                    reqId,
                    1700000000000L + i,
                    45L,
                    states[i],
                    "OkHttp",
                    cap.method,
                    cap.url,
                    cap.headers,
                    cap.headersStage,
                    null,
                    null,
                    codes[i],
                    codes[i] != null ? "OK" : null,
                    Collections.emptyList(),
                    null,
                    null,
                    errors[i]
            );
            NetworkCaptureManager.emitRecord(rec, reqId, 0L);
        }
        WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(1024);
        NetworkCaptureManager.setHookedOkHttpCountForTest(2);
        try {
            NetworkCaptureManager.writeHistoryResponseToBaos(baos);
        } finally {
            NetworkCaptureManager.setHookedOkHttpCountForTest(0);
        }
        String serialized = toUtf8(baos);
        assertTrue(serialized.contains("\"msg\":\"NetworkHistory\""), "production history envelope");
        assertTrue(serialized.contains("\"hooked_okhttp_count\":2"), "production hooked_okhttp_count");
        assertTrue(serialized.contains("\"request_headers_stage\":\"Wire\""), "production Wire stage");
        assertTrue(serialized.contains("\"request_headers_stage\":\"Application\""), "production Application stage");

        // Also exercise production buildDeltaUpdateJson + FastJsonWriter.writeJsonObject via real shim
        org.json.JSONObject delta = NetworkCaptureManager.buildDeltaUpdateJson(
                99L,
                1700000000099L,
                12L,
                "Completed",
                "OkHttp",
                "GET",
                "https://api.example.com/delta",
                samples.get(0).headers,
                samples.get(0).headersStage,
                200,
                "OK",
                Collections.emptyList(),
                null,
                null,
                null
        );
        assertTrue(delta.optBoolean("delta_update", false), "buildDeltaUpdateJson sets delta_update=true");
        assertEq(OkHttpHook.HEADER_STAGE_WIRE, delta.optString("request_headers_stage", ""),
                "buildDeltaUpdateJson preserves request_headers_stage");

        if (outPath.getParent() != null) {
            Files.createDirectories(outPath.getParent());
        }
        Files.write(outPath, Arrays.copyOf(baos.buffer(), baos.length()));
        NetworkCaptureManager.clearHistory();
    }

    // ---- WP-04 Host-JVM pure-logic test suites ----

    @SuppressWarnings("unused")
    private static final class FakeConstraintLp {
        int startToStart = 0;
        int topToBottom = 0x7f0a0012;
        int leftToLeft = -1;
        int baselineToBaseline = -1;
    }

    @SuppressWarnings("unused")
    private static final class FakeEmptyConstraintLp {
        int startToStart = -1;
        int topToTop = -1;
    }

    @SuppressWarnings("unused")
    private static final class FakeCustomPropWidget {
        private int badgeColor = 0xFF112233;
        private float cornerRadius = 12.345f;
        private int maxItems = 7;
        private boolean highlighted = true;
        private String subtitle = "Hot";
        private String nullText = null;
        private int onlyGetter = 99;

        public int getBadgeColor() { return badgeColor; }
        public void setBadgeColor(int v) { this.badgeColor = v; }
        public float getCornerRadius() { return cornerRadius; }
        public void setCornerRadius(float v) { this.cornerRadius = v; }
        public int getMaxItems() { return maxItems; }
        public void setMaxItems(int v) { this.maxItems = v; }
        public boolean isHighlighted() { return highlighted; }
        public void setHighlighted(boolean v) { this.highlighted = v; }
        public String getSubtitle() { return subtitle; }
        public void setSubtitle(String v) { this.subtitle = v; }
        public String getNullText() { return nullText; }
        public void setNullText(String v) { this.nullText = v; }
        public int getOnlyGetter() { return onlyGetter; }
        public String getMismatchType() { return "x"; }
        public void setMismatchType(int v) {}
    }

    @SuppressWarnings("unused")
    private static final class FakeManyCustomPropsWidget {
        public int getP01() { return 1; } public void setP01(int v) {}
        public int getP02() { return 2; } public void setP02(int v) {}
        public int getP03() { return 3; } public void setP03(int v) {}
        public int getP04() { return 4; } public void setP04(int v) {}
        public int getP05() { return 5; } public void setP05(int v) {}
        public int getP06() { return 6; } public void setP06(int v) {}
        public int getP07() { return 7; } public void setP07(int v) {}
        public int getP08() { return 8; } public void setP08(int v) {}
        public int getP09() { return 9; } public void setP09(int v) {}
        public int getP10() { return 10; } public void setP10(int v) {}
        public int getP11() { return 11; } public void setP11(int v) {}
        public int getP12() { return 12; } public void setP12(int v) {}
        public int getP13() { return 13; } public void setP13(int v) {}
        public int getP14() { return 14; } public void setP14(int v) {}
        public int getP15() { return 15; } public void setP15(int v) {}
        public int getP16() { return 16; } public void setP16(int v) {}
        public int getP17() { return 17; } public void setP17(int v) {}
        public int getP18() { return 18; } public void setP18(int v) {}
    }

    private static void testFrameIoBoundariesAndInteropFixture(Path frameBinOut) throws Exception {
        // 1. Exact 1KB (1024-byte) compression threshold boundary: 1023B stays FRAME_JSON, 1024B compresses
        byte[] below = new byte[1023];
        Arrays.fill(below, (byte) 'A');
        byte[] atThreshold = new byte[1024];
        Arrays.fill(atThreshold, (byte) 'A');

        ByteArrayOutputStream thresholdWire = new ByteArrayOutputStream();
        FrameIo.writeJsonBytesLocked(thresholdWire, below, 0, below.length);
        FrameIo.writeJsonBytesLocked(thresholdWire, atThreshold, 0, atThreshold.length);
        ByteArrayInputStream thresholdIn = new ByteArrayInputStream(thresholdWire.toByteArray());

        FrameIo.Frame fBelow = FrameIo.readFrame(thresholdIn);
        assertEq(FrameIo.FRAME_JSON, fBelow.kind, "1023B payload stays uncompressed FRAME_JSON");
        assertEq(1023, fBelow.payload.length, "1023B payload exact length");
        assertTrue(Arrays.equals(below, fBelow.payload), "1023B payload exact bytes");

        FrameIo.Frame fAt = FrameIo.readFrame(thresholdIn);
        assertEq(FrameIo.FRAME_JSON_ZLIB, fAt.kind, "1024B compressible payload uses FRAME_JSON_ZLIB");
        assertTrue(fAt.payload.length < 1024, "1024B compressed payload smaller than raw");

        // 2. >64MB and negative frame length rejection + EOF/truncated handling
        int overLimit = 64 * 1024 * 1024 + 1;
        byte[] overHdr = new byte[]{
                FrameIo.FRAME_JSON,
                (byte) ((overLimit >>> 24) & 0xFF),
                (byte) ((overLimit >>> 16) & 0xFF),
                (byte) ((overLimit >>> 8) & 0xFF),
                (byte) (overLimit & 0xFF)
        };
        boolean overThrew = false;
        try {
            FrameIo.readFrame(new ByteArrayInputStream(overHdr));
        } catch (IOException expected) {
            overThrew = expected.getMessage() != null && expected.getMessage().contains("Invalid frame length");
        }
        assertTrue(overThrew, "FrameIo.readFrame rejects >64MB length header");

        byte[] negHdr = new byte[]{FrameIo.FRAME_JSON, (byte) 0xFF, (byte) 0xFF, (byte) 0xFF, (byte) 0xFF};
        boolean negThrew = false;
        try {
            FrameIo.readFrame(new ByteArrayInputStream(negHdr));
        } catch (IOException expected) {
            negThrew = expected.getMessage() != null && expected.getMessage().contains("Invalid frame length");
        }
        assertTrue(negThrew, "FrameIo.readFrame rejects negative frame length");

        assertEq(null, FrameIo.readFrame(new ByteArrayInputStream(new byte[0])), "EOF returns null frame");
        boolean truncThrew = false;
        try {
            FrameIo.readFrame(new ByteArrayInputStream(new byte[]{FrameIo.FRAME_JSON, 0, 0, 0, 10, '{', '}'}));
        } catch (EOFException expected) {
            truncThrew = true;
        }
        assertTrue(truncThrew, "truncated frame payload throws EOFException");

        // 3. Java -> Rust binary FrameIo interop fixture (small JSON, >=1KB compressed Snapshot, incompressible fallback, PNG)
        ByteArrayOutputStream interopWire = new ByteArrayOutputStream();
        String pongJson = "{\"msg\":\"Pong\",\"protocol_version\":1,\"probe_hash\":\"feedface\"}";
        FrameIo.writeJsonLocked(interopWire, pongJson);

        StringBuilder repeated = new StringBuilder(1400);
        for (int i = 0; i < 1400; i++) repeated.append('Z');
        String bigErrJson = "{\"msg\":\"Error\",\"message\":\"" + repeated + "\"}";
        FrameIo.writeJsonLocked(interopWire, bigErrJson);

        byte[] incompressible = new byte[1500];
        new Random(20261230L).nextBytes(incompressible);
        FrameIo.writeJsonBytesLocked(interopWire, incompressible, 0, incompressible.length);

        byte[] fakePng = new byte[]{(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 0x1A, '\n', 1, 2, 3, 4};
        FrameIo.writeFrameLocked(interopWire, FrameIo.FRAME_PNG, fakePng);
        FrameIo.releaseThreadLocals();

        byte[] wireBytes = interopWire.toByteArray();
        ByteArrayInputStream verifyIn = new ByteArrayInputStream(wireBytes);
        assertEq(FrameIo.FRAME_JSON, FrameIo.readFrame(verifyIn).kind, "interop frame 1 is FRAME_JSON");
        assertEq(FrameIo.FRAME_JSON_ZLIB, FrameIo.readFrame(verifyIn).kind, "interop frame 2 is FRAME_JSON_ZLIB");
        FrameIo.Frame fIncomp = FrameIo.readFrame(verifyIn);
        assertEq(FrameIo.FRAME_JSON, fIncomp.kind, "interop frame 3 falls back to FRAME_JSON");
        assertTrue(Arrays.equals(incompressible, fIncomp.payload), "interop frame 3 preserves random bytes");
        FrameIo.Frame fPng = FrameIo.readFrame(verifyIn);
        assertEq(FrameIo.FRAME_PNG, fPng.kind, "interop frame 4 is FRAME_PNG");
        assertTrue(Arrays.equals(fakePng, fPng.payload), "interop frame 4 preserves PNG bytes");

        if (frameBinOut != null) {
            if (frameBinOut.getParent() != null) {
                Files.createDirectories(frameBinOut.getParent());
            }
            Files.write(frameBinOut, wireBytes);
        }
    }

    private static void testViewInspectorPureFunctions() throws Exception {
        // 1. Framework class classification & ClassMeta
        String[] fwNames = new String[]{
                null, "android.widget.TextView", "androidx.recyclerview.widget.RecyclerView",
                "com.android.internal.policy.DecorView", "com.google.android.material.button.MaterialButton",
                "java.lang.Object", "kotlin.Unit", "kotlinx.coroutines.Job",
                "com.airbnb.lottie.LottieAnimationView", "com.bumptech.glide.Glide",
                "com.squareup.okhttp3.OkHttpClient", "coil.compose.AsyncImage"
        };
        for (String fw : fwNames) {
            assertTrue(ViewInspector.isFrameworkClassName(fw), "framework class: " + fw);
        }
        assertFalse(ViewInspector.isFrameworkClassName("com.demo.widget.PriceBadgeView"), "custom class");
        assertFalse(ViewInspector.isFrameworkClassName("dev.aui.sample.CustomCard"), "sample custom class");

        ViewInspector.ClassMeta customMeta = ViewInspector.classMeta(FakeCustomPropWidget.class);
        assertTrue(customMeta.isCustom, "FakeCustomPropWidget is custom");
        assertFalse(customMeta.isComposeHost, "FakeCustomPropWidget is not ComposeHost");
        assertEq("FakeCustomPropWidget", customMeta.simpleName, "ClassMeta simpleName");
        assertTrue(ViewInspector.isFrameworkClass(null), "null class is framework");
        assertTrue(ViewInspector.isFrameworkClass(String.class), "String.class is framework");
        assertFalse(ViewInspector.isFrameworkClass(FakeCustomPropWidget.class), "custom class not framework");

        // 2. Color formatting & parsing
        assertEq("#FF112233", ViewInspector.formatColor(0xFF112233), "formatColor opaque");
        assertEq("#00000000", ViewInspector.formatColor(0x00000000), "formatColor transparent");
        assertEq("#80ABCDEF", ViewInspector.formatColor(0x80ABCDEF), "formatColor translucent");
        assertEq(Integer.valueOf(0xFF112233), ViewInspector.parseColor("#112233"), "parseColor 6-hex with #");
        assertEq(Integer.valueOf(0xFFAABBCC), ViewInspector.parseColor("  aabbcc "), "parseColor 6-hex trimmed");
        assertEq(Integer.valueOf(0x80112233), ViewInspector.parseColor("#80112233"), "parseColor 8-hex");
        assertEq(Integer.valueOf(0x00000000), ViewInspector.parseColor("00000000"), "parseColor 8-hex zero");
        assertEq(null, ViewInspector.parseColor(null), "parseColor null");
        assertEq(null, ViewInspector.parseColor("#123"), "parseColor 3-hex rejected");
        assertEq(null, ViewInspector.parseColor("#1234567"), "parseColor 7-hex rejected");
        assertEq(null, ViewInspector.parseColor("#GGGGGG"), "parseColor non-hex rejected");

        // 3. Visibility, rounding, FNV mix & layoutModeEnum
        assertEq("VISIBLE", ViewInspector.visibilityName(View.VISIBLE), "visibilityName VISIBLE");
        assertEq("INVISIBLE", ViewInspector.visibilityName(View.INVISIBLE), "visibilityName INVISIBLE");
        assertEq("GONE", ViewInspector.visibilityName(View.GONE), "visibilityName GONE");
        assertEq(View.VISIBLE, ViewInspector.parseVisibility("visible"), "parseVisibility visible");
        assertEq(View.INVISIBLE, ViewInspector.parseVisibility("INVISIBLE"), "parseVisibility INVISIBLE");
        assertEq(View.GONE, ViewInspector.parseVisibility("gone"), "parseVisibility gone");
        assertEq(View.VISIBLE, ViewInspector.parseVisibility("unknown"), "parseVisibility fallback VISIBLE");

        assertEq(1.23, ViewInspector.round2(1.234f), "round2 down");
        assertEq(1.24, ViewInspector.round2(1.236f), "round2 up");
        long hSeed = 1469598103934665603L;
        assertEq(ViewInspector.mix(hSeed, 42L), ViewInspector.mix(hSeed, 42L), "mix is deterministic");
        assertTrue(ViewInspector.mix(ViewInspector.mix(hSeed, 17L), 1L)
                != ViewInspector.mix(ViewInspector.mix(hSeed, 1L), 17L), "chained mix is order-sensitive");

        assertEq("MATCH_PARENT", ViewInspector.layoutModeEnum(ViewGroup.LayoutParams.MATCH_PARENT), "MATCH_PARENT");
        assertEq("WRAP_CONTENT", ViewInspector.layoutModeEnum(ViewGroup.LayoutParams.WRAP_CONTENT), "WRAP_CONTENT");
        assertEq("FIXED", ViewInspector.layoutModeEnum(0), "FIXED 0");
        assertEq("FIXED", ViewInspector.layoutModeEnum(320), "FIXED 320");

        // 4. Gravity formatting
        assertEq("NONE (-1)", ViewInspector.formatGravity(-1), "UNSPECIFIED_GRAVITY 0xffffffff");
        assertEq("NO_GRAVITY", ViewInspector.formatGravity(Gravity.NO_GRAVITY), "NO_GRAVITY");
        assertEq("start|top", ViewInspector.formatGravity(Gravity.START | Gravity.TOP), "start|top");
        assertEq("end|bottom", ViewInspector.formatGravity(Gravity.END | Gravity.BOTTOM), "end|bottom");
        assertEq("center_horizontal|center_vertical",
                ViewInspector.formatGravity(Gravity.CENTER_HORIZONTAL | Gravity.CENTER_VERTICAL), "center");
        assertEq("left", ViewInspector.formatGravity(Gravity.LEFT), "left");
        assertEq("right", ViewInspector.formatGravity(Gravity.RIGHT), "right");
        assertEq("0x8", ViewInspector.formatGravity(0x00000008), "unknown gravity bitmask hex");

        // 5. Constraint summary extraction
        assertEq("startToStart=parent, topToBottom=0x7f0a0012",
                ViewInspector.extractConstraintSummaryFromObject(new FakeConstraintLp()),
                "constraint summary formats parent & hex target ID");
        assertEq(null, ViewInspector.extractConstraintSummaryFromObject(new FakeEmptyConstraintLp()),
                "unconstrained LayoutParams returns null");

        // 6. prop() JSON structure
        org.json.JSONObject pRo = ViewInspector.prop("width", "Width", "Layout", "Int", 1080, false, "root readonly");
        assertEq("width", pRo.optString("key"), "prop key");
        assertEq("Layout", pRo.optString("group"), "prop group");
        assertEq(false, pRo.optBoolean("editable"), "prop editable");
        assertEq("root readonly", pRo.optString("readonly_reason"), "prop readonly_reason");
        assertEq("Int", pRo.optJSONObject("value").optString("type"), "prop value type");
        assertEq(1080, pRo.optJSONObject("value").optInt("val"), "prop value val");
        org.json.JSONObject pEd = ViewInspector.prop("alpha", "Alpha", "Appearance", "Float", 0.5, true, null);
        assertFalse(pEd.has("readonly_reason"), "editable prop omits null readonly_reason");

        // 7. Custom View reflected property extraction & 16-property cap
        org.json.JSONArray customProps = new org.json.JSONArray();
        ViewInspector.collectCustomPropertiesFromObject(new FakeCustomPropWidget(), customProps);
        assertEq(5, customProps.length(), "5 valid non-null getter/setter pairs extracted");
        // Alphabetically sorted: BadgeColor, CornerRadius, Highlighted, MaxItems, Subtitle
        assertEq("custom:BadgeColor", customProps.optJSONObject(0).optString("key"), "sorted #0 BadgeColor");
        assertEq("Color", customProps.optJSONObject(0).optJSONObject("value").optString("type"), "color heuristic");
        assertEq("#FF112233", customProps.optJSONObject(0).optJSONObject("value").optString("val"), "color formatted");
        assertEq("custom:CornerRadius", customProps.optJSONObject(1).optString("key"), "sorted #1 CornerRadius");
        assertEq("Float", customProps.optJSONObject(1).optJSONObject("value").optString("type"), "float prop");
        assertEq(12.35, customProps.optJSONObject(1).optJSONObject("value").optDouble("val"), "float rounded2");
        assertEq("custom:Highlighted", customProps.optJSONObject(2).optString("key"), "sorted #2 Highlighted");
        assertEq("Bool", customProps.optJSONObject(2).optJSONObject("value").optString("type"), "bool prop");
        assertEq("custom:MaxItems", customProps.optJSONObject(3).optString("key"), "sorted #3 MaxItems");
        assertEq("Int", customProps.optJSONObject(3).optJSONObject("value").optString("type"), "int prop");
        assertEq("custom:Subtitle", customProps.optJSONObject(4).optString("key"), "sorted #4 Subtitle");
        assertEq("Hot", customProps.optJSONObject(4).optJSONObject("value").optString("val"), "string prop");

        org.json.JSONArray cappedProps = new org.json.JSONArray();
        ViewInspector.collectCustomPropertiesFromObject(new FakeManyCustomPropsWidget(), cappedProps);
        assertEq(16, cappedProps.length(), "custom properties capped at 16");
    }

    private static long allocateEphemeralRegisteredObject(List<WeakReference<Object>> sentinelOut) {
        Object ephemeral = new byte[64 * 1024];
        sentinelOut.add(new WeakReference<>(ephemeral));
        return NodeRegistry.idFor(ephemeral);
    }

    private static void forceGcUntilCleared(WeakReference<?> sentinel) throws Exception {
        long deadline = System.nanoTime() + 3_000_000_000L;
        while (sentinel.get() != null && System.nanoTime() < deadline) {
            byte[][] pressure = new byte[64][];
            for (int i = 0; i < pressure.length; i++) {
                pressure[i] = new byte[32 * 1024];
            }
            System.gc();
            Thread.sleep(15);
        }
        // One extra nudge so ReferenceQueue receives the cleared WeakIdentityKey
        System.gc();
        Thread.sleep(20);
    }

    private static void testNodeRegistryWeakGcAndReallocation() throws Exception {
        assertEq(0L, NodeRegistry.idFor(null), "idFor(null) == 0");

        // Identity semantics: distinct objects with equal value get distinct IDs
        String a = new String("identical-content");
        String b = new String("identical-content");
        long idA = NodeRegistry.idFor(a);
        long idB = NodeRegistry.idFor(b);
        assertTrue(idA > 0 && idB > idA, "distinct equal objects get strictly increasing IDs");
        assertEq(idA, NodeRegistry.idFor(a), "idFor is stable for same instance");
        assertTrue(NodeRegistry.get(idA) == a && NodeRegistry.get(idB) == b, "get returns exact instances");

        // Weak GC reclamation + expungeStale + re-allocation
        List<WeakReference<Object>> sentinels = new ArrayList<>();
        long deadId = allocateEphemeralRegisteredObject(sentinels);
        assertTrue(deadId > idB, "ephemeral object got fresh ID");
        forceGcUntilCleared(sentinels.get(0));
        assertEq(null, sentinels.get(0).get(), "ephemeral object was garbage collected");

        NodeRegistry.expungeStale();
        assertEq(null, NodeRegistry.get(deadId), "NodeRegistry.get returns null after GC + expungeStale");

        // Verify ID_TO_OBJECT map dropped the stale entry (no memory leak)
        Field idMapField = NodeRegistry.class.getDeclaredField("ID_TO_OBJECT");
        idMapField.setAccessible(true);
        Map<?, ?> idMap = (Map<?, ?>) idMapField.get(null);
        assertFalse(idMap.containsKey(deadId), "ID_TO_OBJECT purged collected entry");

        // Post-GC allocation issues strictly greater ID and stays retrievable
        Object reborn = new Object();
        long rebornId = NodeRegistry.idFor(reborn);
        assertTrue(rebornId > deadId, "re-allocated object gets strictly greater monotonic ID");
        assertTrue(NodeRegistry.get(rebornId) == reborn, "re-allocated object retrievable");
    }

    private static long mutateEphemeralTargetForGc(List<WeakReference<Object>> sentinelOut) throws Exception {
        FakeViewPropTarget deadTarget = new FakeViewPropTarget();
        deadTarget.background = new Object();
        sentinelOut.add(new WeakReference<>(deadTarget));
        long id = NodeRegistry.idFor(deadTarget);
        PropertyMutator.applyProperty(id, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "#FF123456"));
        return id;
    }

    private static void testPropertyMutatorGuardsAndFullResetPaths() throws Exception {
        PropertyMutator.resetAll();

        // 1. canonicalKey normalization
        assertEq("width", PropertyMutator.canonicalKey("width_mode"), "canonicalKey width_mode");
        assertEq("height", PropertyMutator.canonicalKey("height_mode"), "canonicalKey height_mode");
        assertEq("alpha", PropertyMutator.canonicalKey("alpha"), "canonicalKey alpha");

        // 2. Read-only property guards & detached node rejection
        FakeViewPropTarget target = new FakeViewPropTarget();
        Object origBg = new Object();
        target.background = origBg;
        target.textSizePx = 36.0f;
        target.text = "Hello";
        target.marginRelative = true;
        target.marginStart = 12;
        target.marginEnd = 20;
        target.marginLeft = 12;
        target.marginRight = 20;
        long vid = NodeRegistry.idFor(target);

        for (String roKey : new String[]{"res_id", "class_name"}) {
            boolean roThrew = false;
            try {
                PropertyMutator.applyProperty(vid, roKey, new org.json.JSONObject().put("type", "String").put("val", "x"));
            } catch (IllegalArgumentException expected) {
                roThrew = expected.getMessage() != null && expected.getMessage().contains("read-only");
            }
            assertTrue(roThrew, "read-only guard blocks " + roKey);
        }

        boolean missingNodeThrew = false;
        try {
            PropertyMutator.applyProperty(999_999_999L, "bg_color",
                    new org.json.JSONObject().put("type", "Color").put("val", "#FFFFFFFF"));
        } catch (IllegalStateException expected) {
            missingNodeThrew = true;
        }
        assertTrue(missingNodeThrew, "detached/unknown nodeId throws IllegalStateException");

        // 3. Invalid parameter rejections must not dirty ORIGINALS
        Object[] badFloats = new Object[]{Double.NaN, Double.POSITIVE_INFINITY, "not-a-number"};
        for (Object bad : badFloats) {
            boolean threw = false;
            try {
                PropertyMutator.applyProperty(vid, "text_size_sp",
                        new org.json.JSONObject().put("type", "Float").put("val", bad));
            } catch (IllegalArgumentException expected) {
                threw = true;
            }
            assertTrue(threw, "invalid float rejected: " + bad);
        }
        boolean badIntThrew = false;
        try {
            PropertyMutator.applyProperty(vid, "margin_left",
                    new org.json.JSONObject().put("type", "Int").put("val", "twelve"));
        } catch (IllegalArgumentException expected) {
            badIntThrew = true;
        }
        assertTrue(badIntThrew, "non-numeric int rejected");
        boolean unsupportedKeyThrew = false;
        try {
            PropertyMutator.applyProperty(vid, "no_such_key",
                    new org.json.JSONObject().put("type", "Int").put("val", 1));
        } catch (IllegalArgumentException expected) {
            unsupportedKeyThrew = true;
        }
        assertTrue(unsupportedKeyThrew, "unsupported property key rejected");
        boolean badCustomColorThrew = false;
        try {
            PropertyMutator.applyProperty(vid, "custom:TagText",
                    new org.json.JSONObject().put("type", "Color").put("val", "not-color"));
        } catch (IllegalArgumentException expected) {
            badCustomColorThrew = true;
        }
        assertTrue(badCustomColorThrew, "invalid custom Color rejected");

        // Compose read-only & missing-layer rejections
        FakeComposeLayerNode validCompose = new FakeComposeLayerNode(new FakeComposeOwnedLayer());
        long cidValid = NodeRegistry.idFor(validCompose);
        boolean composeRoThrew = false;
        try {
            PropertyMutator.applyProperty(cidValid, "text",
                    new org.json.JSONObject().put("type", "Float").put("val", 1.0));
        } catch (IllegalArgumentException expected) {
            composeRoThrew = expected.getMessage() != null && expected.getMessage().contains("read-only");
        }
        assertTrue(composeRoThrew, "Compose unsupported property rejected as read-only");

        Object noLayerCompose = new Object();
        long cidNoLayer = NodeRegistry.idFor(noLayerCompose);
        boolean noLayerThrew = false;
        try {
            PropertyMutator.applyProperty(cidNoLayer, "alpha",
                    new org.json.JSONObject().put("type", "Float").put("val", 0.5));
        } catch (IllegalStateException expected) {
            noLayerThrew = true;
        }
        assertTrue(noLayerThrew, "Compose node without GraphicsLayer throws IllegalStateException");
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "all rejected mutations left ORIGINALS clean");

        // 4. Double mutation preserves FIRST baseline, and dual horizontal margin RTL restore waits for both
        PropertyMutator.applyProperty(vid, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "#FFFF0000"));
        PropertyMutator.applyProperty(vid, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "#FF00FF00"));
        assertEq(1, PropertyMutator.resetProperty(vid, "bg_color"), "resetProperty after double edit");
        assertTrue(target.background == origBg, "double edit preserved FIRST original Drawable baseline");
        assertEq(0, PropertyMutator.resetProperty(vid, "bg_color"), "second resetProperty returns 0");
        assertEq(0, PropertyMutator.resetProperty(vid, ""), "empty key resetProperty returns 0");

        PropertyMutator.applyProperty(vid, "margin_left", new org.json.JSONObject().put("type", "Int").put("val", 40));
        PropertyMutator.applyProperty(vid, "margin_right", new org.json.JSONObject().put("type", "Int").put("val", 60));
        assertFalse(target.marginRelative, "both horizontal edits clear relative flag");
        assertEq(1, PropertyMutator.resetProperty(vid, "margin_left"), "reset margin_left only");
        assertEq(12, target.marginLeft, "margin_left restored");
        assertFalse(target.marginRelative, "RTL must NOT restore while margin_right is still dirty");
        assertEq(1, PropertyMutator.resetProperty(vid, "margin_right"), "reset margin_right");
        assertEq(20, target.marginRight, "margin_right restored");
        assertTrue(target.marginRelative && target.marginStart == 12 && target.marginEnd == 20,
                "RTL restored once both horizontal margins are clean");

        // 5. resetNode isolates target node while resetAll clears remaining nodes
        FakeViewPropTarget target2 = new FakeViewPropTarget();
        target2.text = "KeepMeDirty";
        long vid2 = NodeRegistry.idFor(target2);
        PropertyMutator.applyProperty(vid, "text", new org.json.JSONObject().put("type", "String").put("val", "Changed1"));
        PropertyMutator.applyProperty(vid, "margin_bottom", new org.json.JSONObject().put("type", "Int").put("val", 99));
        PropertyMutator.applyProperty(vid2, "text", new org.json.JSONObject().put("type", "String").put("val", "Changed2"));
        assertEq(2, PropertyMutator.resetNode(vid), "resetNode restores both dirty props on vid");
        assertEq("Hello", target.text.toString(), "vid text restored");
        assertEq(0, target.marginBottom, "vid margin_bottom restored");
        assertEq("Changed2", target2.text.toString(), "vid2 untouched by resetNode(vid)");
        assertEq(1, PropertyMutator.getAliveDirtyNodeIds().length(), "only vid2 remains dirty");
        assertEq(1, PropertyMutator.resetAll(), "resetAll restores vid2");
        assertEq("KeepMeDirty", target2.text.toString(), "vid2 restored by resetAll");
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "all baselines clean");

        // 6. purgeDeadBaselines removes GC'd targets automatically
        List<WeakReference<Object>> deadRefs = new ArrayList<>();
        mutateEphemeralTargetForGc(deadRefs);
        forceGcUntilCleared(deadRefs.get(0));
        assertEq(null, deadRefs.get(0).get(), "ephemeral mutated target collected");
        PropertyMutator.purgeDeadBaselines();
        assertEq(0, PropertyMutator.getAliveDirtyNodeIds().length(), "purgeDeadBaselines removed dead baseline");
    }

    private static void testNetworkCaptureManagerEvictionAndSuppression() {
        NetworkCaptureManager.clearHistory();
        try {
            // 1. Capacity eviction (> MAX_RECORDS = 500) + in-place update accounting
            for (long id = 1; id <= 520; id++) {
                org.json.JSONObject rec = NetworkCaptureManager.buildRecordJson(
                        id, 1700000000000L + id, 5L, "Completed", "OkHttp", "GET",
                        "https://example.com/item/" + id,
                        Collections.emptyList(), OkHttpHook.HEADER_STAGE_WIRE,
                        null, null, 200, "OK", Collections.emptyList(), null, null, null);
                NetworkCaptureManager.emitRecord(rec, id, 0L);
            }
            assertEq(NetworkCaptureManager.MAX_RECORDS, NetworkCaptureManager.historySize(),
                    "history capped at MAX_RECORDS (500)");
            WindowCollector.ExposedBaos capBaos = new WindowCollector.ExposedBaos(4096);
            NetworkCaptureManager.writeHistoryResponseToBaos(capBaos);
            String capJson = toUtf8(capBaos);
            assertFalse(capJson.contains("\"request_id\":1,"), "oldest record #1 evicted");
            assertFalse(capJson.contains("\"request_id\":20,"), "oldest record #20 evicted");
            assertTrue(capJson.contains("\"request_id\":21,"), "record #21 retained");
            assertTrue(capJson.contains("\"request_id\":520,"), "newest record #520 retained");

            long beforeUpdateBytes = NetworkCaptureManager.totalRetainedBytes();
            org.json.JSONObject bigger520 = NetworkCaptureManager.buildRecordJson(
                    520L, 1700000000520L, 12L, "Completed", "OkHttp", "GET",
                    "https://example.com/item/520",
                    Collections.emptyList(), OkHttpHook.HEADER_STAGE_WIRE,
                    null, null, 200, "OK", Collections.emptyList(),
                    new NetworkCaptureManager.DecodedBody("X".repeat(2000), 2000, false, false),
                    "text/plain", null);
            NetworkCaptureManager.emitRecord(bigger520, 520L, 0L);
            assertEq(NetworkCaptureManager.MAX_RECORDS, NetworkCaptureManager.historySize(),
                    "in-place update keeps history size at 500");
            assertTrue(NetworkCaptureManager.totalRetainedBytes() >= beforeUpdateBytes + 2000L,
                    "in-place update adjusts totalRetainedBytes accurately");

            // 2. Byte-budget eviction (> MAX_TOTAL_BODY_BYTES = 32 MiB)
            NetworkCaptureManager.clearHistory();
            String bigChunk = "B".repeat(1_500_000);
            for (long id = 1001; id <= 1025; id++) {
                org.json.JSONObject rec = NetworkCaptureManager.buildRecordJson(
                        id, 1700000000000L + id, 10L, "Completed", "OkHttp", "POST",
                        "https://example.com/bulk/" + id,
                        Collections.emptyList(), OkHttpHook.HEADER_STAGE_WIRE,
                        null, null, 200, "OK", Collections.emptyList(),
                        new NetworkCaptureManager.DecodedBody(bigChunk, bigChunk.length(), false, false),
                        "text/plain", null);
                NetworkCaptureManager.emitRecord(rec, id, 0L);
            }
            assertTrue(NetworkCaptureManager.totalRetainedBytes() <= NetworkCaptureManager.MAX_TOTAL_BODY_BYTES,
                    "byte-budget eviction keeps totalRetainedBytes <= 32 MiB (actual="
                            + NetworkCaptureManager.totalRetainedBytes() + ")");
            assertTrue(NetworkCaptureManager.historySize() > 0 && NetworkCaptureManager.historySize() < 25,
                    "byte-budget evicted oldest oversized records (size=" + NetworkCaptureManager.historySize() + ")");

            // 3. Capturing disabled suppresses recording and marks capturing=false in history
            NetworkCaptureManager.clearHistory();
            NetworkCaptureManager.setCapturing(false);
            org.json.JSONObject suppressed = NetworkCaptureManager.buildRecordJson(
                    2001L, 1700000000000L, 1L, "Completed", "OkHttp", "GET",
                    "https://example.com/suppressed",
                    Collections.emptyList(), null, null, null, 200, "OK",
                    Collections.emptyList(), null, null, null);
            NetworkCaptureManager.emitRecord(suppressed, 2001L, 0L);
            assertEq(0, NetworkCaptureManager.historySize(), "capturing=false suppresses emitRecord");
            WindowCollector.ExposedBaos offBaos = new WindowCollector.ExposedBaos(256);
            NetworkCaptureManager.writeHistoryResponseToBaos(offBaos);
            assertTrue(toUtf8(offBaos).startsWith("{\"msg\":\"NetworkHistory\",\"capturing\":false,"),
                    "writeHistoryResponseToBaos reports capturing=false");
        } finally {
            try {
                Field capF = NetworkCaptureManager.class.getDeclaredField("CAPTURING");
                capF.setAccessible(true);
                ((AtomicBoolean) capF.get(null)).set(true);
            } catch (Throwable t) {
                throw new AssertionError("failed to restore NetworkCaptureManager.CAPTURING", t);
            }
            NetworkCaptureManager.clearHistory();
        }
    }

    private static void testWp08OverlayBudgetConstraintIdsAndNetworkDebounce() {
        // 1. WindowCollector floating-window guaranteed budget + rollover + truncated flag
        assertEq(0, WindowCollector.computePerOverlayReserve(1, 1500, 250), "single window needs no overlay reserve");
        assertEq(250, WindowCollector.computePerOverlayReserve(2, 1500, 250), "2 windows reserve 250 for overlay");
        assertEq(150, WindowCollector.computePerOverlayReserve(10, 1500, 250), "many windows clamp reserve to total/N");

        // Large bottom Activity (3000 nodes) + Dialog (120 nodes): Activity capped at 1250, Dialog gets full 120, truncated=1
        int[] starved = WindowCollector.allocateWindowBudgets(new int[]{3000, 120}, 1500, 250);
        assertEq(1250, starved[0], "bottom Activity capped leaving 250 reserve");
        assertEq(120, starved[1], "top Dialog preserves all 120 nodes");
        assertEq(1, starved[2], "truncated=1 when bottom Activity exceeded cap");

        // Unused Activity budget rolls forward to large Dialog (400 + 800 <= 1500, truncated=0)
        int[] rollover = WindowCollector.allocateWindowBudgets(new int[]{400, 800}, 1500, 250);
        assertEq(400, rollover[0], "Activity uses 400");
        assertEq(800, rollover[1], "Dialog receives unused rollover budget");
        assertEq(0, rollover[2], "no truncation when combined <= 1500");

        // 3 windows: Activity(2000) + Dialog(200) + PopupWindow(180)
        int[] threeWin = WindowCollector.allocateWindowBudgets(new int[]{2000, 200, 180}, 1500, 250);
        assertEq(1000, threeWin[0], "Activity leaves 2x250 reserve for 2 overlays");
        assertEq(200, threeWin[1], "Dialog keeps full 200");
        assertEq(180, threeWin[2], "PopupWindow keeps full 180");
        assertEq(1, threeWin[3], "truncated=1 because Activity truncated");

        // Single window under vs over budget
        int[] singleOk = WindowCollector.allocateWindowBudgets(new int[]{900}, 1500, 250);
        assertEq(900, singleOk[0], "single window under cap");
        assertEq(0, singleOk[1], "single window under cap not truncated");
        int[] singleOver = WindowCollector.allocateWindowBudgets(new int[]{1600}, 1500, 250);
        assertEq(1500, singleOver[0], "single window capped at 1500");
        assertEq(1, singleOver[1], "single window over cap sets truncated=1");

        // 2. ViewInspector.extractConstraintSummary resolves @id/ via RES_ENTRY_CACHE with hex fallback
        int cachedId = 0x7f0a0012;
        ViewInspector.cacheResourceEntryNameForTest(cachedId, "toolbar_title");
        try {
            String summary = ViewInspector.extractConstraintSummaryFromObject(new FakeConstraintLp());
            assertEq("startToStart=parent, topToBottom=@id/toolbar_title", summary,
                    "constraint summary resolves cached @id/ name");
        } finally {
            ViewInspector.cacheResourceEntryNameForTest(cachedId, null);
        }
        String fallbackHex = ViewInspector.extractConstraintSummaryFromObject(new FakeConstraintLp());
        assertEq("startToStart=parent, topToBottom=0x7f0a0012", fallbackHex,
                "uncached constraint ID safely falls back to hex");

        // 3. NetworkCaptureManager debounced rescan & hooked_okhttp_count serialization
        NetworkCaptureManager.resetRescanTimestampForTest(0L);
        assertTrue(NetworkCaptureManager.tryAcquireRescanSlot(10_000L), "initial rescan slot acquired");
        assertFalse(NetworkCaptureManager.tryAcquireRescanSlot(10_000L + NetworkCaptureManager.RESCAN_MIN_INTERVAL_MS - 1L),
                "rapid rescan suppressed within 5s debounce window");
        assertTrue(NetworkCaptureManager.tryAcquireRescanSlot(10_000L + NetworkCaptureManager.RESCAN_MIN_INTERVAL_MS),
                "rescan allowed once 5s debounce interval elapses");
        NetworkCaptureManager.resetRescanTimestampForTest(0L);

        NetworkCaptureManager.clearHistory();
        NetworkCaptureManager.setHookedOkHttpCountForTest(4);
        try {
            assertEq(4, NetworkCaptureManager.getHookedOkHttpCount(), "getHookedOkHttpCount returns 4");
            WindowCollector.ExposedBaos baos = new WindowCollector.ExposedBaos(256);
            NetworkCaptureManager.writeHistoryResponseToBaos(baos);
            String json = toUtf8(baos);
            assertTrue(json.contains("\"hooked_okhttp_count\":4"), "history JSON embeds hooked_okhttp_count");
        } finally {
            NetworkCaptureManager.setHookedOkHttpCountForTest(0);
        }
    }

    private static BinarySnapshotWriter.FlatNode makeWireNode(
            long id,
            int parentIdx,
            int winIdx,
            int depth,
            int kind,
            int flags,
            int l, int t, int r, int b,
            String cls,
            String smp,
            String resId,
            String layoutRes,
            String frag,
            String composeSrc,
            String text,
            String desc
    ) {
        BinarySnapshotWriter.FlatNode n = new BinarySnapshotWriter.FlatNode();
        n.nodeId = id;
        n.parentIdx = parentIdx;
        n.windowIdx = winIdx;
        n.depth = depth;
        n.kind = kind;
        n.flags = flags;
        n.left = l;
        n.top = t;
        n.right = r;
        n.bottom = b;
        n.className = cls;
        n.simpleName = smp;
        n.resIdName = resId;
        n.sourceLayoutRes = layoutRes;
        n.fragmentName = frag;
        n.composeSource = composeSrc;
        n.textPreview = text;
        n.contentDesc = desc;
        return n;
    }

    private static void testWireV2BinarySnapshotDeltaMuxAndFixture(Path outPath) throws Exception {
        // 1. Build base multi-window FlatTree (Activity + Dialog, XML + CustomView + Compose, CJK + emoji)
        BinarySnapshotWriter.FlatTree base = new BinarySnapshotWriter.FlatTree();
        base.packageName = "com.example.wirev2";
        base.pid = 4321;
        base.screenWidth = 1080;
        base.screenHeight = 2400;
        base.density = 2.75f;
        base.dirtyNodeIds.add(102L);

        BinarySnapshotWriter.FlatWindow w0 = new BinarySnapshotWriter.FlatWindow();
        w0.windowId = 1L;
        w0.kind = BinarySnapshotWriter.WIN_ACTIVITY;
        w0.title = "com.example.wirev2.MainActivity";
        w0.left = 0; w0.top = 0; w0.right = 1080; w0.bottom = 2400;
        w0.rootIdx = 0;
        base.windows.add(w0);

        int r0 = base.addNode(makeWireNode(
                100L, -1, 0, 0, BinarySnapshotWriter.KIND_XML_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 0, 1080, 2400, "android.widget.FrameLayout", "FrameLayout",
                "android:content", "activity_main", null, null, null, null));
        int n1 = base.addNode(makeWireNode(
                101L, r0, 0, 1, BinarySnapshotWriter.KIND_XML_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 0, 1080, 200, "android.widget.LinearLayout", "LinearLayout",
                "header", "activity_main", "HomeFragment", null, null, null));
        int n2 = base.addNode(makeWireNode(
                102L, n1, 0, 2, BinarySnapshotWriter.KIND_CUSTOM_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                16, 20, 400, 120, "com.example.wirev2.TitleBadge", "TitleBadge",
                "tv_title", "activity_main", null, null, "你好 Wire v2 🚀", "标题描述"));
        base.finishNode(n2);
        int n3 = base.addNode(makeWireNode(
                103L, n1, 0, 2, BinarySnapshotWriter.KIND_XML_VIEW,
                BinarySnapshotWriter.NODE_FLAG_VISIBLE | BinarySnapshotWriter.NODE_FLAG_TRANSPARENT_BG,
                420, 20, 600, 120, "android.view.View", "View",
                "obsolete_spacer", null, null, null, null, null));
        base.finishNode(n3);
        base.finishNode(n1);
        int n4 = base.addNode(makeWireNode(
                104L, r0, 0, 1, BinarySnapshotWriter.KIND_COMPOSE_NODE, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 220, 1080, 1000, "androidx.compose.ui.node.LayoutNode", "ProfileCard",
                "profile_card", null, null, "ProfileScreen.kt:42", "Compose 卡片", null));
        int n5 = base.addNode(makeWireNode(
                105L, n4, 0, 2, BinarySnapshotWriter.KIND_COMPOSE_NODE, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                24, 260, 300, 340, "androidx.compose.ui.node.LayoutNode", "BuyButton",
                "btn_buy", null, null, "ProfileScreen.kt:88", "立即购买", "Buy CTA"));
        base.finishNode(n5);
        base.finishNode(n4);
        base.finishNode(r0);
        w0.nodeCount = base.nodes.size() - w0.rootIdx;

        BinarySnapshotWriter.SessionBaseline baseline = new BinarySnapshotWriter.SessionBaseline();
        BinarySnapshotWriter.EncodedResult fullRes =
                BinarySnapshotWriter.encodeWithBaseline(base, baseline, 0L, true);
        assertFalse(fullRes.isDelta, "initial encode must be full binary snapshot");
        assertEq(1L, fullRes.snapshotGen, "first snapshot_gen == 1");

        // 2. Build mutated next tree: modify 102 text+bounds, delete 103, add 106 under 101, keep 104+105 subtree intact (COPY_SUBTREE), embed props on 102
        BinarySnapshotWriter.FlatTree next = new BinarySnapshotWriter.FlatTree();
        next.packageName = "com.example.wirev2";
        next.pid = 4321;
        next.screenWidth = 1080;
        next.screenHeight = 2400;
        next.density = 2.75f;
        next.dirtyNodeIds.add(102L);
        next.embeddedPropsJson.put(102L,
                "[{\"key\":\"text\",\"label\":\"Text\",\"group\":\"Typography\",\"value\":{\"type\":\"String\",\"val\":\"已热更 🎉\"},\"editable\":true}]"
                        .getBytes(StandardCharsets.UTF_8));

        BinarySnapshotWriter.FlatWindow nw0 = new BinarySnapshotWriter.FlatWindow();
        nw0.windowId = 1L;
        nw0.kind = BinarySnapshotWriter.WIN_ACTIVITY;
        nw0.title = "com.example.wirev2.MainActivity";
        nw0.left = 0; nw0.top = 0; nw0.right = 1080; nw0.bottom = 2400;
        nw0.rootIdx = 0;
        next.windows.add(nw0);

        int nr0 = next.addNode(makeWireNode(
                100L, -1, 0, 0, BinarySnapshotWriter.KIND_XML_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 0, 1080, 2400, "android.widget.FrameLayout", "FrameLayout",
                "android:content", "activity_main", null, null, null, null));
        int nn1 = next.addNode(makeWireNode(
                101L, nr0, 0, 1, BinarySnapshotWriter.KIND_XML_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 0, 1080, 200, "android.widget.LinearLayout", "LinearLayout",
                "header", "activity_main", "HomeFragment", null, null, null));
        int nn2 = next.addNode(makeWireNode(
                102L, nn1, 0, 2, BinarySnapshotWriter.KIND_CUSTOM_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                16, 20, 480, 140, "com.example.wirev2.TitleBadge", "TitleBadge",
                "tv_title", "activity_main", null, null, "已热更 🎉", "标题描述"));
        next.finishNode(nn2);
        int nn6 = next.addNode(makeWireNode(
                106L, nn1, 0, 2, BinarySnapshotWriter.KIND_XML_VIEW, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                500, 20, 720, 120, "android.widget.Button", "Button",
                "btn_new", "activity_main", null, null, "新增按钮", null));
        next.finishNode(nn6);
        next.finishNode(nn1);
        int nn4 = next.addNode(makeWireNode(
                104L, nr0, 0, 1, BinarySnapshotWriter.KIND_COMPOSE_NODE, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                0, 220, 1080, 1000, "androidx.compose.ui.node.LayoutNode", "ProfileCard",
                "profile_card", null, null, "ProfileScreen.kt:42", "Compose 卡片", null));
        int nn5 = next.addNode(makeWireNode(
                105L, nn4, 0, 2, BinarySnapshotWriter.KIND_COMPOSE_NODE, BinarySnapshotWriter.NODE_FLAG_VISIBLE,
                24, 260, 300, 340, "androidx.compose.ui.node.LayoutNode", "BuyButton",
                "btn_buy", null, null, "ProfileScreen.kt:88", "立即购买", "Buy CTA"));
        next.finishNode(nn5);
        next.finishNode(nn4);
        next.finishNode(nr0);
        nw0.nodeCount = next.nodes.size() - nw0.rootIdx;

        BinarySnapshotWriter.EncodedResult deltaRes =
                BinarySnapshotWriter.encodeWithBaseline(next, baseline, fullRes.snapshotGen, false);
        assertTrue(deltaRes.isDelta, "second encode with matching base_gen must emit DeltaSnapshot");
        assertEq(2L, deltaRes.snapshotGen, "second snapshot_gen == 2");
        byte[] nextFullBytes = BinarySnapshotWriter.encodeFull(next, deltaRes.snapshotGen, false);
        assertTrue(deltaRes.bytes.length < nextFullBytes.length,
                "DeltaSnapshot must be smaller than full binary (" + deltaRes.bytes.length + " vs " + nextFullBytes.length + ")");

        // 3. Verify MuxTransport 32 KiB Bulk chunking + deterministic mid-stream Interactive preemption
        byte[] bigBulk = new byte[80 * 1024];
        for (int i = 0; i < bigBulk.length; i++) {
            bigBulk[i] = (byte) ((i * 31 + 7) & 0xFF);
        }
        ByteArrayOutputStream muxWire = new ByteArrayOutputStream();
        AtomicReference<MuxTransport> muxRef = new AtomicReference<>();
        AtomicInteger flushCounter = new AtomicInteger(0);
        byte[] hiPayload = "{\"msg\":\"Pong\",\"protocol_version\":2}".getBytes(StandardCharsets.UTF_8);
        OutputStream interceptOut = new OutputStream() {
            @Override public void write(int b) { muxWire.write(b); }
            @Override public void write(byte[] b, int off, int len) { muxWire.write(b, off, len); }
            @Override public void flush() {
                if (flushCounter.incrementAndGet() == 1) {
                    MuxTransport m = muxRef.get();
                    if (m != null) {
                        m.enqueueInteractive(0, WireV2Codec.MSG_JSON_RESP, 105, hiPayload);
                    }
                }
            }
        };
        MuxTransport mux = new MuxTransport(interceptOut, "AuiTestMux");
        muxRef.set(mux);
        mux.enqueueBulk(0, WireV2Codec.MSG_SCREENSHOT_BIN, 104, bigBulk, MuxTransport.COALESCE_SCREENSHOT);
        mux.drainAndClose(2000);

        byte[] muxBytes = muxWire.toByteArray();
        ByteArrayInputStream muxIn = new ByteArrayInputStream(muxBytes);
        WireV2Codec.Frame f1 = WireV2Codec.readV2Frame(muxIn);
        WireV2Codec.Frame f2 = WireV2Codec.readV2Frame(muxIn);
        WireV2Codec.Frame f3 = WireV2Codec.readV2Frame(muxIn);
        WireV2Codec.Frame f4 = WireV2Codec.readV2Frame(muxIn);
        assertEq(null, WireV2Codec.readV2Frame(muxIn), "exactly 4 Wire v2 frames emitted");
        assertEq(WireV2Codec.MSG_SCREENSHOT_BIN, f1.msgType, "frame 1 is first 32KiB bulk chunk");
        assertEq(WireV2Codec.MUX_BULK_CHUNK_SIZE, f1.payload.length, "chunk 1 == 32 KiB");
        assertTrue((f1.flags & WireV2Codec.FLAG_MORE_FRAG) != 0, "chunk 1 sets FLAG_MORE_FRAG");
        assertEq(WireV2Codec.MSG_JSON_RESP, f2.msgType, "frame 2 preempted mid-bulk by high-prio Interactive");
        assertEq(105, f2.reqId, "frame 2 reqId == 105");
        assertTrue((f2.flags & WireV2Codec.FLAG_HIGH_PRIO) != 0, "frame 2 sets FLAG_HIGH_PRIO");
        assertEq(WireV2Codec.MUX_BULK_CHUNK_SIZE, f3.payload.length, "chunk 2 == 32 KiB");
        assertEq(16 * 1024, f4.payload.length, "chunk 3 == 16 KiB");
        assertTrue((f4.flags & WireV2Codec.FLAG_MORE_FRAG) == 0, "final chunk clears FLAG_MORE_FRAG");

        WireV2Codec.Reassembler reasm = new WireV2Codec.Reassembler();
        assertEq(null, reasm.push(f1), "partial chunk 1 buffered");
        WireV2Codec.Frame hiOut = reasm.push(f2);
        assertEq(105, hiOut.reqId, "interactive passes through immediately");
        assertEq(null, reasm.push(f3), "partial chunk 2 buffered");
        WireV2Codec.Frame fullBulkOut = reasm.push(f4);
        assertTrue(Arrays.equals(bigBulk, fullBulkOut.payload), "reassembled 80KiB bulk matches byte-for-byte");

        // 4. Verify MuxTransport markCancelled stops remaining bulk chunks & emits CancelReq
        ByteArrayOutputStream cancelWire = new ByteArrayOutputStream();
        AtomicReference<MuxTransport> cancelMuxRef = new AtomicReference<>();
        AtomicInteger cancelFlushes = new AtomicInteger(0);
        OutputStream cancelIntercept = new OutputStream() {
            @Override public void write(int b) { cancelWire.write(b); }
            @Override public void write(byte[] b, int off, int len) { cancelWire.write(b, off, len); }
            @Override public void flush() {
                if (cancelFlushes.incrementAndGet() == 1) {
                    MuxTransport m = cancelMuxRef.get();
                    if (m != null) m.markCancelled(201);
                }
            }
        };
        MuxTransport cancelMux = new MuxTransport(cancelIntercept, "AuiTestCancelMux");
        cancelMuxRef.set(cancelMux);
        cancelMux.enqueueBulk(0, WireV2Codec.MSG_SCREENSHOT_BIN, 201, bigBulk, null);
        cancelMux.drainAndClose(2000);
        ByteArrayInputStream cancelIn = new ByteArrayInputStream(cancelWire.toByteArray());
        WireV2Codec.Frame cf1 = WireV2Codec.readV2Frame(cancelIn);
        WireV2Codec.Frame cf2 = WireV2Codec.readV2Frame(cancelIn);
        assertEq(WireV2Codec.MSG_SCREENSHOT_BIN, cf1.msgType, "cancelled stream stops after first 32KiB chunk");
        assertEq(WireV2Codec.MSG_CANCEL_REQ, cf2.msgType, "cancelled stream emits 12B CancelReq");
        assertEq(201, cf2.reqId, "CancelReq carries cancelled reqId");
        assertEq(null, WireV2Codec.readV2Frame(cancelIn), "no remaining bulk chunks sent after cancel");

        // 5. Verify WireV2Codec rejects bad magic & oversized len
        boolean badMagicThrew = false;
        try {
            WireV2Codec.readV2Frame(new ByteArrayInputStream(new byte[]{0x01, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0}));
        } catch (IOException expected) {
            badMagicThrew = true;
        }
        assertTrue(badMagicThrew, "WireV2Codec rejects invalid magic");

        // 6. Write cross-language Wire v2 binary contract fixture for Rust inspector-protocol verification
        if (outPath != null) {
            if (outPath.getParent() != null) {
                Files.createDirectories(outPath.getParent());
            }
            ByteArrayOutputStream fixture = new ByteArrayOutputStream();
            WireV2Codec.writeV2Frame(
                    fixture, WireV2Codec.FLAG_HAS_FOLLOWUP, WireV2Codec.MSG_SNAPSHOT_BIN, 101,
                    fullRes.bytes, 0, fullRes.bytes.length);
            WireV2Codec.writeV2Frame(
                    fixture, WireV2Codec.FLAG_DELTA, WireV2Codec.MSG_DELTA_SNAPSHOT_BIN, 102,
                    deltaRes.bytes, 0, deltaRes.bytes.length);
            WireV2Codec.writeV2Frame(
                    fixture, 0, WireV2Codec.MSG_SNAPSHOT_BIN, 103,
                    nextFullBytes, 0, nextFullBytes.length);
            fixture.write(muxBytes);
            WireV2Codec.writeCancelFrame(fixture, 106);
            Files.write(outPath, fixture.toByteArray());
        }
    }

    private static final class ChildFirstBytesClassLoader extends ClassLoader {
        private final String targetName;
        private final byte[] classBytes;

        ChildFirstBytesClassLoader(ClassLoader parent, String targetName, byte[] classBytes) {
            super(parent);
            this.targetName = targetName;
            this.classBytes = classBytes;
        }

        @Override
        protected Class<?> loadClass(String name, boolean resolve) throws ClassNotFoundException {
            if (targetName.equals(name)) {
                Class<?> existing = findLoadedClass(name);
                if (existing == null) {
                    existing = defineClass(name, classBytes, 0, classBytes.length);
                }
                if (resolve) resolveClass(existing);
                return existing;
            }
            return super.loadClass(name, resolve);
        }
    }

    public static final class MultiClSample {
        @SuppressWarnings("unused")
        private final int marker = 7;

        public String tag() {
            return "multi-cl";
        }
    }

    private static final class RenderSplitAdapter implements PropertyMutator.ViewAdapter {
        int layoutCalls = 0;
        int invalidateOnlyCalls = 0;
        Object bg = null;
        CharSequence text = "hi";
        float textSizePx = 30f;

        @Override public Object getBackground() { return bg; }
        @Override public void setBackground(Object d) { bg = d; }
        @Override public void setBackgroundColor(int argb) { bg = argb; }
        @Override public float getTextSizePx() { return textSizePx; }
        @Override public void setTextSizeSp(float sp) { textSizePx = sp * 3f; }
        @Override public void setTextSizePx(float px) { textSizePx = px; }
        @Override public CharSequence getText() { return text; }
        @Override public void setText(CharSequence t) { text = t; }
        @Override public boolean isMarginRelative() { return false; }
        @Override public int getMarginStart() { return 0; }
        @Override public int getMarginEnd() { return 0; }
        @Override public int getMarginLeft() { return 0; }
        @Override public int getMarginTop() { return 0; }
        @Override public int getMarginRight() { return 0; }
        @Override public int getMarginBottom() { return 0; }
        @Override public void setMargins(int l, int t, int r, int b) {}
        @Override public void setTopMargin(int t) {}
        @Override public void setBottomMargin(int b) {}
        @Override public void restoreRelativeMargins(int s, int e) {}
        @Override public void requestLayoutAndInvalidate() { layoutCalls++; }
        @Override public void invalidateOnly() { invalidateOnlyCalls++; }
    }

    private static void testWp13ReflectCacheCircuitBreakerStreamingTeeAndFixture(Path wp13OutPath) throws Exception {
        // 1. ReflectCache multi-ClassLoader isolation (two distinct Class<?> instances with identical binary name!)
        ReflectCache.clear();
        String clsName = MultiClSample.class.getName();
        String resPath = clsName.replace('.', '/') + ".class";
        byte[] classBytes;
        try (InputStream in = AgentPureSelfTest.class.getClassLoader().getResourceAsStream(resPath)) {
            assertTrue(in != null, "MultiClSample class bytes available");
            classBytes = in.readAllBytes();
        }
        ClassLoader cl1 = new ChildFirstBytesClassLoader(AgentPureSelfTest.class.getClassLoader(), clsName, classBytes);
        ClassLoader cl2 = new ChildFirstBytesClassLoader(AgentPureSelfTest.class.getClassLoader(), clsName, classBytes);
        Class<?> c1 = cl1.loadClass(clsName);
        Class<?> c2 = cl2.loadClass(clsName);
        assertTrue(c1 != c2, "two ClassLoaders define distinct Class<?> objects");
        Field f1 = ReflectCache.findField(c1, "marker");
        Field f2 = ReflectCache.findField(c2, "marker");
        Method m1 = ReflectCache.findZeroArgMethod(c1, "tag");
        Method m2 = ReflectCache.findZeroArgMethod(c2, "tag");
        assertTrue(f1 != null && f2 != null && f1 != f2, "ReflectCache isolates Field handles across ClassLoaders");
        assertTrue(m1 != null && m2 != null && m1 != m2, "ReflectCache isolates Method handles across ClassLoaders");
        assertTrue(ReflectCache.findField(c1, "marker") == f1, "ReflectCache returns cached Field hit");
        assertTrue(ReflectCache.cachedClassCount() >= 2, "ReflectCache tracks distinct Class<?> keys");
        ReflectCache.clear();
        assertEq(0, ReflectCache.cachedClassCount(), "ReflectCache.clear empties cache");

        // 2. ProbeCircuitBreaker: 8ms soft budget, 150ms hard timeout, consecutive 2 timeouts & OOM trip + reset
        ProbeCircuitBreaker.reset();
        assertEq(8L, ProbeCircuitBreaker.SOFT_BUDGET_MS, "soft budget is 8ms");
        assertEq(150L, ProbeCircuitBreaker.HARD_TIMEOUT_MS, "hard timeout is 150ms");
        assertEq(2, ProbeCircuitBreaker.CONSECUTIVE_TIMEOUT_THRESHOLD, "consecutive timeout threshold is 2");
        assertFalse(ProbeCircuitBreaker.isTripped(), "breaker initially closed");
        assertTrue(ProbeCircuitBreaker.isComposeReflectionAllowed(), "compose allowed initially");

        AtomicBoolean hookFired = new AtomicBoolean(false);
        ProbeCircuitBreaker.setOnTripHook(() -> hookFired.set(true));
        NetworkCaptureManager.onClientConnected();
        NetworkCaptureManager.setCapturing(true);

        // First timeout does NOT trip; success resets counter back to 0
        assertFalse(ProbeCircuitBreaker.recordTimeout("GetSnapshot"), "1st timeout must not trip");
        assertFalse(ProbeCircuitBreaker.isTripped(), "still closed after 1 timeout");
        ProbeCircuitBreaker.recordSuccess();
        assertEq(0, ProbeCircuitBreaker.getConsecutiveTimeouts(), "success resets consecutive timeout count");

        // Two consecutive timeouts MUST trip breaker, fire hook, pause capture, disable compose, clear ReflectCache
        ReflectCache.findField(c1, "marker");
        assertFalse(ProbeCircuitBreaker.recordTimeout("GetSnapshot"), "1st of 2 consecutive timeouts");
        assertTrue(ProbeCircuitBreaker.recordTimeout("GetSnapshot"), "2nd consecutive timeout trips breaker");
        assertTrue(ProbeCircuitBreaker.isTripped(), "breaker is tripped");
        assertTrue(hookFired.get(), "onTripHook invoked on trip");
        assertFalse(ProbeCircuitBreaker.isComposeReflectionAllowed(), "compose disabled while tripped");
        assertFalse(NetworkCaptureManager.isCapturing(), "network capture paused while tripped");
        assertEq(0, ReflectCache.cachedClassCount(), "ReflectCache purged on trip");

        // Manual / reconnect reset restores clean state, then OOM trips immediately
        ProbeCircuitBreaker.reset();
        NetworkCaptureManager.setCapturing(true);
        assertFalse(ProbeCircuitBreaker.isTripped(), "reset closes breaker");
        ProbeCircuitBreaker.recordOom(new OutOfMemoryError("simulated oom"));
        assertTrue(ProbeCircuitBreaker.isTripped(), "OOM immediately trips breaker");
        assertTrue(ProbeCircuitBreaker.getTripReason().startsWith("oom:"), "trip reason records OOM");
        ProbeCircuitBreaker.reset();
        ProbeCircuitBreaker.setOnTripHook(null);
        NetworkCaptureManager.setCapturing(true);

        // 3. Disconnect 0-alloc passthrough
        NetworkCaptureManager.clearHistory();
        NetworkCaptureManager.onClientDisconnected();
        assertFalse(NetworkCaptureManager.isCapturing(), "disconnected pauses capturing");
        byte[] ignoredMeta = BinaryNetFrame.encodeMetaJson(
                888L, 1_700_000_000_000L, 1L, "Completed", "OkHttp",
                "GET", "https://example.com/ignored", Collections.emptyList(),
                OkHttpHook.HEADER_STAGE_WIRE, null, null, 200, "OK",
                Collections.emptyList(), null, null, null, false);
        NetworkCaptureManager.emitBinaryRecord(
                new BinaryNetFrame.RecordData(888L, ignoredMeta, null, null, false), null);
        assertEq(0, NetworkCaptureManager.historySize(), "disconnected passthrough drops capture allocations");
        NetworkCaptureManager.onClientConnected();
        assertTrue(NetworkCaptureManager.isCapturing(), "reconnected resumes capturing");

        // 4. PropertyMutator render-only vs layout separation
        assertTrue(PropertyMutator.isRenderOnlyProperty("alpha"), "alpha is render-only");
        assertTrue(PropertyMutator.isRenderOnlyProperty("bg_color"), "bg_color is render-only");
        assertTrue(PropertyMutator.isRenderOnlyProperty("text_color"), "text_color is render-only");
        assertTrue(PropertyMutator.isRenderOnlyProperty("rotation"), "rotation is render-only");
        assertTrue(PropertyMutator.isRenderOnlyProperty("scale_x"), "scale_x is render-only");
        assertTrue(PropertyMutator.isRenderOnlyProperty("translation_y"), "translation_y is render-only");
        assertFalse(PropertyMutator.isRenderOnlyProperty("width"), "width is layout");
        assertFalse(PropertyMutator.isRenderOnlyProperty("padding_left"), "padding_left is layout");
        assertFalse(PropertyMutator.isRenderOnlyProperty("margin_top"), "margin_top is layout");

        PropertyMutator.resetAll();
        RenderSplitAdapter rsa = new RenderSplitAdapter();
        long rId = NodeRegistry.idFor(rsa);
        PropertyMutator.applyProperty(rId, "bg_color", new org.json.JSONObject().put("type", "Color").put("val", "#FF00FF00"));
        assertEq(0, rsa.layoutCalls, "bg_color must NOT call requestLayout()");
        assertEq(1, rsa.invalidateOnlyCalls, "bg_color calls invalidateOnly()");
        PropertyMutator.applyProperty(rId, "margin_top", new org.json.JSONObject().put("type", "Int").put("val", 12));
        assertEq(1, rsa.layoutCalls, "margin_top calls requestLayout()");
        PropertyMutator.resetAll();

        // 5. StreamingNetworkTee obfuscation fallback & BoundedCountingSink 2 MiB hard cap
        assertEq(null, StreamingNetworkTee.wrapResponseStreaming(
                new Object(), new Object(), "application/json", null,
                AgentPureSelfTest.class.getClassLoader(), b -> {}),
                "obfuscated response safely falls back to null");
        StreamingNetworkTee.BoundedCountingSink sink =
                new StreamingNetworkTee.BoundedCountingSink(NetworkCaptureManager.MAX_TEXT_BODY_BYTES);
        byte[] fill = new byte[64 * 1024];
        Arrays.fill(fill, (byte) 'B');
        for (int i = 0; i < 40; i++) {
            sink.write(fill, 0, fill.length);
        }
        assertEq(40L * 64L * 1024L, sink.totalWritten(), "BoundedCountingSink counts exact bytes");
        assertEq(NetworkCaptureManager.MAX_TEXT_BODY_BYTES, sink.capturedChunks().length(), "BoundedCountingSink hard-caps at 2 MiB");
        assertTrue(sink.isTruncated(), "BoundedCountingSink marks truncated > 2 MiB");

        // 6. ScreenCapturer 64-bit pixel hash parity
        int[] px1 = new int[]{0xFF00FF00, 0xFF00FF00, 0xFF112233, 0xFF445566};
        int[] px2 = new int[]{0xFF00FF00, 0xFF00FF00, 0xFF112233, 0xFF445566};
        int[] px3 = new int[]{0xFF00FF00, 0xFF00FF01, 0xFF112233, 0xFF445566};
        long h1 = ScreenCapturer.computePixelsHash64(px1, 4, 2, 2);
        long h2 = ScreenCapturer.computePixelsHash64(px2, 4, 2, 2);
        long h3 = ScreenCapturer.computePixelsHash64(px3, 4, 2, 2);
        assertEq(h1, h2, "identical pixels produce identical 64-bit hash");
        assertTrue(h1 != h3, "single-LSB pixel change alters 64-bit hash");

        // 7. Cross-language WP-13 Java->Rust binary contract fixture
        if (wp13OutPath != null) {
            if (wp13OutPath.getParent() != null) {
                Files.createDirectories(wp13OutPath.getParent());
            }
            List<String[]> reqHdrs = Collections.singletonList(new String[]{"X-Demo", "wp13"});
            List<String[]> respHdrs = Collections.singletonList(new String[]{"Content-Type", "application/json"});
            byte[] reqRawBytes = "{\"k\":\"请求\\\"引号\\\"中文\"}".getBytes(StandardCharsets.UTF_8);
            byte[] respRawBytes = "{\"ok\":true,\"note\":\"载荷分离零转义\\n换行\"}".getBytes(StandardCharsets.UTF_8);
            StreamingNetworkTee.ChunkedBytes reqChunks = StreamingNetworkTee.ChunkedBytes.wrapSingle(reqRawBytes);
            StreamingNetworkTee.ChunkedBytes respChunks = StreamingNetworkTee.ChunkedBytes.wrapSingle(respRawBytes);
            StreamingNetworkTee.RawBody reqRaw = new StreamingNetworkTee.RawBody(reqChunks, reqRawBytes.length, false, false);
            StreamingNetworkTee.RawBody respRaw = new StreamingNetworkTee.RawBody(respChunks, respRawBytes.length, false, false);
            byte[] meta = BinaryNetFrame.encodeMetaJson(
                    701L, 1_700_000_001_000L, 18L, "Completed", "OkHttp",
                    "POST", "https://api.example.com/v2/wp13",
                    reqHdrs, OkHttpHook.HEADER_STAGE_WIRE, reqRaw, "application/json",
                    200, "OK", respHdrs, respRaw, "application/json", null, false);
            BinaryNetFrame.RecordData rec = new BinaryNetFrame.RecordData(701L, meta, reqChunks, respChunks, false);

            ByteArrayOutputStream fixture = new ByteArrayOutputStream();
            // Frame 1: MSG_NET_EVENT_BIN (also self-assert raw UTF-8 body is carried verbatim without JSON-in-JSON escaping)
            MuxTransport.PayloadSource evSrc = BinaryNetFrame.buildRecordPayload(rec, false, false);
            ByteArrayOutputStream evCheck = new ByteArrayOutputStream();
            evSrc.writeRange(evCheck, 0, evSrc.length());
            byte[] evBytes = evCheck.toByteArray();
            assertEq(6 + meta.length + 4 + reqRawBytes.length + 4 + respRawBytes.length, evBytes.length,
                    "MSG_NET_EVENT_BIN exact raw payload length");
            String evTail = new String(evBytes, evBytes.length - respRawBytes.length, respRawBytes.length, StandardCharsets.UTF_8);
            assertEq(new String(respRawBytes, StandardCharsets.UTF_8), evTail,
                    "MSG_NET_EVENT_BIN carries raw UTF-8 response body verbatim without double escaping");
            BinaryNetFrame.writeEventFrameDirect(fixture, 0, rec, false);
            // Frame 2 & 3: MSG_NET_HISTORY_BIN (record + end)
            MuxTransport.PayloadSource histRec = BinaryNetFrame.buildRecordPayload(rec, true, false);
            WireV2Codec.writeV2FrameFromSource(
                    fixture, WireV2Codec.FLAG_HAS_FOLLOWUP, WireV2Codec.MSG_NET_HISTORY_BIN,
                    201, histRec, 0, histRec.length());
            byte[] histEnd = BinaryNetFrame.encodeHistoryEndPayload(true, 3, 1);
            WireV2Codec.writeV2Frame(fixture, 0, WireV2Codec.MSG_NET_HISTORY_BIN, 201, histEnd, 0, histEnd.length);
            // Frame 4 & 5: MSG_NET_BODY_CHUNK_BIN (2 chunks)
            byte[] chunkedBodyBytes = "{\"part1\":\"上半段\",\"part2\":\"下半段-中文OK\"}".getBytes(StandardCharsets.UTF_8);
            StreamingNetworkTee.ChunkedBytes bigChunks = StreamingNetworkTee.ChunkedBytes.wrapSingle(chunkedBodyBytes);
            int half = chunkedBodyBytes.length / 2;
            MuxTransport.PayloadSource c1Src = BinaryNetFrame.buildBodyChunkPayload(702L, true, bigChunks, 0, half);
            MuxTransport.PayloadSource c2Src = BinaryNetFrame.buildBodyChunkPayload(702L, true, bigChunks, half, chunkedBodyBytes.length - half);
            WireV2Codec.writeV2FrameFromSource(fixture, 0, WireV2Codec.MSG_NET_BODY_CHUNK_BIN, 0, c1Src, 0, c1Src.length());
            WireV2Codec.writeV2FrameFromSource(fixture, 0, WireV2Codec.MSG_NET_BODY_CHUNK_BIN, 0, c2Src, 0, c2Src.length());
            // Frame 6: MSG_SCREENSHOT_DIRTY_BIN (real minimal PNG signature payload)
            byte[] fakePng = new byte[]{(byte) 0x89, 'P', 'N', 'G', '\r', '\n', 0x1A, '\n', 0, 1, 2, 3};
            byte[] dirtyPayload = ScreenCapturer.encodeDirtyRectPayload(864, 1920, 40, 80, 120, 60, fakePng);
            WireV2Codec.writeV2Frame(fixture, 0, WireV2Codec.MSG_SCREENSHOT_DIRTY_BIN, 202, dirtyPayload, 0, dirtyPayload.length);
            // Frame 7: MSG_FRAME_UNCHANGED (0 bytes)
            WireV2Codec.writeV2Frame(fixture, 0, WireV2Codec.MSG_FRAME_UNCHANGED, 203, new byte[0], 0, 0);

            Files.write(wp13OutPath, fixture.toByteArray());
        }
    }

    private static final class MockShellNode implements ShellUiTreeCollector.NodeAdapter {
        final String className;
        final String resId;
        final String text;
        final String contentDesc;
        final String pkg;
        final int[] bounds;
        final boolean visible;
        final boolean clickable;
        final boolean longClickable;
        final boolean enabled;
        final boolean selected;
        final boolean focusable;
        final boolean checked;
        final List<MockShellNode> children;
        final AtomicInteger recycleCounter;
        boolean recycled = false;

        MockShellNode(
                String className, String resId, String text, String contentDesc, String pkg,
                int[] bounds, boolean visible, boolean clickable, boolean longClickable,
                boolean enabled, boolean selected, boolean focusable, boolean checked,
                List<MockShellNode> children, AtomicInteger recycleCounter
        ) {
            this.className = className;
            this.resId = resId;
            this.text = text;
            this.contentDesc = contentDesc;
            this.pkg = pkg;
            this.bounds = bounds;
            this.visible = visible;
            this.clickable = clickable;
            this.longClickable = longClickable;
            this.enabled = enabled;
            this.selected = selected;
            this.focusable = focusable;
            this.checked = checked;
            this.children = children;
            this.recycleCounter = recycleCounter;
        }

        @Override public CharSequence getClassName() { return className; }
        @Override public String getViewIdResourceName() { return resId; }
        @Override public CharSequence getText() { return text; }
        @Override public CharSequence getContentDescription() { return contentDesc; }
        @Override public CharSequence getPackageName() { return pkg; }
        @Override public void getBoundsInScreen(int[] outLtrb) { System.arraycopy(bounds, 0, outLtrb, 0, 4); }
        @Override public boolean isVisibleToUser() { return visible; }
        @Override public boolean isClickable() { return clickable; }
        @Override public boolean isLongClickable() { return longClickable; }
        @Override public boolean isEnabled() { return enabled; }
        @Override public boolean isSelected() { return selected; }
        @Override public boolean isFocusable() { return focusable; }
        @Override public boolean isChecked() { return checked; }
        @Override public int getChildCount() { return children.size(); }
        @Override public ShellUiTreeCollector.NodeAdapter getChild(int index) { return children.get(index); }
        @Override public void recycle() {
            if (!recycled) {
                recycled = true;
                recycleCounter.incrementAndGet();
            }
        }
    }

    private static final class MockShellWindow implements ShellUiTreeCollector.WindowAdapter {
        final int id;
        final int type;
        final int layer;
        final String title;
        final int[] bounds;
        final MockShellNode root;
        final AtomicInteger recycleCounter;
        boolean recycled = false;

        MockShellWindow(int id, int type, int layer, String title, int[] bounds, MockShellNode root, AtomicInteger recycleCounter) {
            this.id = id;
            this.type = type;
            this.layer = layer;
            this.title = title;
            this.bounds = bounds;
            this.root = root;
            this.recycleCounter = recycleCounter;
        }

        @Override public int getId() { return id; }
        @Override public int getType() { return type; }
        @Override public int getLayer() { return layer; }
        @Override public CharSequence getTitle() { return title; }
        @Override public void getBoundsInScreen(int[] outLtrb) { System.arraycopy(bounds, 0, outLtrb, 0, 4); }
        @Override public ShellUiTreeCollector.NodeAdapter getRoot() { return root; }
        @Override public void recycle() {
            if (!recycled) {
                recycled = true;
                recycleCounter.incrementAndGet();
            }
        }
    }

    private static void testWp15ShellHelperTreeDisplayProtocolAndLifecycle() throws Exception {
        // 1. Multi-window sorting, system-bar filtering, flags packing, and 100% recycle() guarantee
        AtomicInteger nodeRecycles = new AtomicInteger(0);
        AtomicInteger winRecycles = new AtomicInteger(0);
        MockShellNode btn = new MockShellNode(
                "android.widget.CheckBox", "com.example.inspectordemo.release:id/cb_agree",
                "Agree", "Terms box", "com.example.inspectordemo.release",
                new int[]{40, 200, 440, 300}, true,
                true, true, false, true, true, true,
                Collections.emptyList(), nodeRecycles);
        MockShellNode actRoot = new MockShellNode(
                "android.widget.FrameLayout", null, null, null, "com.example.inspectordemo.release",
                new int[]{0, 0, 1080, 2400}, true,
                false, false, true, false, false, false,
                Collections.singletonList(btn), nodeRecycles);
        MockShellNode dlgRoot = new MockShellNode(
                "android.widget.LinearLayout", "com.example.inspectordemo.release:id/dialog_box",
                null, "Confirm Dialog", "com.other.overlay",
                new int[]{100, 600, 980, 1400}, true,
                false, false, true, false, false, false,
                Collections.emptyList(), nodeRecycles);
        MockShellNode sysRoot = new MockShellNode(
                "android.widget.FrameLayout", null, "12:00", null, "com.android.systemui",
                new int[]{0, 0, 1080, 80}, true,
                false, false, true, false, false, false,
                Collections.emptyList(), nodeRecycles);

        List<ShellUiTreeCollector.WindowAdapter> windows = Arrays.asList(
                new MockShellWindow(20, AccessibilityWindowInfo.TYPE_APPLICATION, 10, "DialogTitle",
                        new int[]{100, 600, 980, 1400}, dlgRoot, winRecycles),
                new MockShellWindow(30, AccessibilityWindowInfo.TYPE_SYSTEM, 100, "StatusBar",
                        new int[]{0, 0, 1080, 80}, sysRoot, winRecycles),
                new MockShellWindow(10, AccessibilityWindowInfo.TYPE_APPLICATION, 1, "MainActivity",
                        new int[]{0, 0, 1080, 2400}, actRoot, winRecycles)
        );

        ShellUiTreeCollector.CollectedTree collected = ShellUiTreeCollector.collectFromAdapters(
                windows, "com.example.inspectordemo.release", 4242, 1080, 2400, 3.0f);
        assertTrue(collected.flatTree.readOnlyMode, "shell tree marks readOnlyMode=true");
        assertEq(2, collected.flatTree.windows.size(), "system chrome filtered out when app windows exist");
        // Sorted ascending by layer: layer=1 Activity first, layer=10 Dialog second (topmost)
        assertEq(BinarySnapshotWriter.WIN_ACTIVITY, collected.flatTree.windows.get(0).kind, "layer 1 is Activity");
        assertEq(BinarySnapshotWriter.WIN_DIALOG, collected.flatTree.windows.get(1).kind, "layer 10 smaller bounds is Dialog");
        assertEq(3, collected.flatTree.nodes.size(), "3 nodes collected across Activity + Dialog");
        assertEq("cb_agree", collected.flatTree.nodes.get(1).resIdName, "resId stripped after slash");
        assertEq(0x3F, collected.nodeFlags[1] & 0xFF, "all 6 interaction flags packed cleanly");
        assertEq("003f00", ShellUiTreeCollector.bytesToHex(collected.nodeFlags), "hex flags encoding");
        // Every window (including skipped StatusBar) and every visited node MUST be recycled
        assertEq(3, winRecycles.get(), "all 3 WindowAdapters recycled including filtered system window");
        assertEq(3, nodeRecycles.get(), "all 3 visited NodeAdapters recycled cleanly");

        // 2. EventDebouncer rate-limiting
        ShellUiTreeCollector.EventDebouncer deb = new ShellUiTreeCollector.EventDebouncer(250L);
        assertEq("window_state_changed", deb.recordAndCheckImmediate("window_state_changed", 1000L), "first event emits");
        assertEq(null, deb.recordAndCheckImmediate("window_content_changed", 1050L), "burst within interval suppressed");
        assertEq(null, deb.flushIfDue(1200L), "not due before minIntervalMs");
        assertEq("window_content_changed", deb.flushIfDue(1260L), "trailing event flushes once due");
        assertEq(null, deb.flushIfDue(1600L), "no duplicate flush after drain");

        // 3. ShellDisplayCapturer scaling, all-black detection, row-stride compaction, and OEM fallback policy
        int[] sz = ShellDisplayCapturer.computeCaptureSize(1080, 2400);
        assertEq(864, sz[0], "1080x2400 scaled width aligned to 4px");
        assertEq(1920, sz[1], "1080x2400 scaled height capped at 1920");

        int w = 32, h = 32, stride = 32 * 4 + 16; // padded GPU row stride
        byte[] allBlack = new byte[stride * h];
        // Alpha=0xFF, RGB=0x000000 everywhere -> all-black frame MUST be detected!
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                allBlack[y * stride + x * 4 + 3] = (byte) 0xFF;
            }
        }
        assertTrue(ShellDisplayCapturer.isAllBlackRgba(allBlack, w, h, stride, 4), "pure black RGBA detected");

        // Dark-theme UI (#0B1220) must NOT be falsely flagged as black
        byte[] darkUi = Arrays.copyOf(allBlack, allBlack.length);
        for (int y = 0; y < h; y++) {
            for (int x = 0; x < w; x++) {
                int off = y * stride + x * 4;
                darkUi[off] = 0x0B;
                darkUi[off + 1] = 0x12;
                darkUi[off + 2] = 0x20;
            }
        }
        assertFalse(ShellDisplayCapturer.isAllBlackRgba(darkUi, w, h, stride, 4), "dark-theme UI not flagged black");

        // Single non-black pixel on center scanline prevents false black detection
        byte[] sparse = Arrays.copyOf(allBlack, allBlack.length);
        sparse[(h / 2) * stride + 5 * 4] = 0x40;
        assertFalse(ShellDisplayCapturer.isAllBlackRgba(sparse, w, h, stride, 4), "single lit pixel not black");

        // Row compaction removes padding bytes faithfully
        byte[] compacted = ShellDisplayCapturer.compactRgbaRows(darkUi, w, h, stride, 4, null);
        assertEq(w * h * 4, compacted.length, "compacted tight RGBA length");
        assertEq((byte) 0x0B, compacted[(h - 1) * w * 4], "last row R preserved after stride compaction");
        assertEq((byte) 0x20, compacted[(h - 1) * w * 4 + 2], "last row B preserved after stride compaction");

        // Capture policy: valid JPEG, SecurityException denial, NoSuchMethodError, empty frame, forceDisplayDenied
        byte[] validJpeg = new byte[]{(byte) 0xFF, (byte) 0xD8, (byte) 0xFF, (byte) 0xE0, 0x01, 0x02};
        ShellDisplayCapturer.CaptureOutcome okRes = ShellDisplayCapturer.runCapturePolicy(
                new ShellDisplayCapturer.CaptureProvider() {
                    @Override public String backendName() { return "surface_control"; }
                    @Override public byte[] acquireLatestJpeg() { return validJpeg; }
                }, false);
        assertTrue(okRes.ok, "valid JPEG succeeds");
        assertEq("surface_control", okRes.backend, "backend preserved");

        ShellDisplayCapturer.CaptureOutcome forcedRes = ShellDisplayCapturer.runCapturePolicy(
                new ShellDisplayCapturer.CaptureProvider() {
                    @Override public String backendName() { return "surface_control"; }
                    @Override public byte[] acquireLatestJpeg() { return validJpeg; }
                }, true);
        assertFalse(forcedRes.ok, "forceDisplayDenied triggers fallback");
        assertEq("denied", forcedRes.backend, "forced denial marks backend denied");

        ShellDisplayCapturer.CaptureOutcome secRes = ShellDisplayCapturer.runCapturePolicy(
                new ShellDisplayCapturer.CaptureProvider() {
                    @Override public String backendName() { return "virtual_display"; }
                    @Override public byte[] acquireLatestJpeg() { throw new SecurityException("OEM blocked"); }
                }, false);
        assertFalse(secRes.ok, "SecurityException falls back without throwing");
        assertTrue(secRes.fallbackReason.contains("SecurityException"), "reason records SecurityException");

        ShellDisplayCapturer.CaptureOutcome emptyRes = ShellDisplayCapturer.runCapturePolicy(
                new ShellDisplayCapturer.CaptureProvider() {
                    @Override public String backendName() { return "virtual_display"; }
                    @Override public byte[] acquireLatestJpeg() { return new byte[0]; }
                }, false);
        assertFalse(emptyRes.ok, "empty JPEG falls back cleanly");

        // 4. LifecycleGuard single-client preemption & idle/connect timeouts
        ShellHelperEntry.LifecycleGuard guard = new ShellHelperEntry.LifecycleGuard(1000L, 5000L, 10000L);
        assertFalse(guard.shouldExit(5500L), "before connect timeout stays alive");
        assertTrue(guard.shouldExit(6000L), "unconnected helper exits at connect timeout");

        ShellHelperEntry.LifecycleGuard guard2 = new ShellHelperEntry.LifecycleGuard(1000L, 5000L, 10000L);
        long tok1 = guard2.onClientAccepted(1500L);
        long tok2 = guard2.onClientAccepted(2000L);
        assertFalse(guard2.onClientDisconnected(tok1), "preempted client #1 disconnect must NOT stop helper");
        assertFalse(guard2.isShutdown(), "helper stays alive for active client #2");
        guard2.recordActivity(9000L);
        assertFalse(guard2.shouldExit(15000L), "recent activity extends idle timeout");
        assertTrue(guard2.shouldExit(19500L), "idle timeout triggers clean exit");
        assertTrue(guard2.onClientDisconnected(tok2), "active client #2 disconnect triggers clean exit");
        assertTrue(guard2.isShutdown(), "guard marked shutdown after active disconnect");
        assertEq("deadbeef", ShellHelperEntry.extractDexHash("/data/local/tmp/aui_agent_deadbeef.dex"), "extractDexHash");

        // 5. Full Wire v2 ShellHelperEntry.serveClient protocol roundtrip (Ping, Snapshot ok, Snapshot denied, AutoSync, Shutdown)
        ByteArrayOutputStream reqStream = new ByteArrayOutputStream();
        WireV2Codec.writeV2Frame(reqStream, WireV2Codec.FLAG_HIGH_PRIO, WireV2Codec.MSG_JSON_REQ, 1,
                "{\"cmd\":\"Ping\"}".getBytes(StandardCharsets.UTF_8), 0, 14);
        byte[] snapReq1 = "{\"cmd\":\"GetShellSnapshot\",\"package_name\":\"com.example.inspectordemo.release\",\"pid\":4242,\"include_screenshot\":true,\"force_display_denied\":false}".getBytes(StandardCharsets.UTF_8);
        WireV2Codec.writeV2Frame(reqStream, 0, WireV2Codec.MSG_JSON_REQ, 2, snapReq1, 0, snapReq1.length);
        byte[] snapReq2 = "{\"cmd\":\"GetShellSnapshot\",\"package_name\":\"com.example.inspectordemo.release\",\"pid\":4242,\"include_screenshot\":true,\"force_display_denied\":true}".getBytes(StandardCharsets.UTF_8);
        WireV2Codec.writeV2Frame(reqStream, 0, WireV2Codec.MSG_JSON_REQ, 3, snapReq2, 0, snapReq2.length);
        byte[] autoReq = "{\"cmd\":\"SetAutoSync\",\"enabled\":true}".getBytes(StandardCharsets.UTF_8);
        WireV2Codec.writeV2Frame(reqStream, WireV2Codec.FLAG_HIGH_PRIO, WireV2Codec.MSG_JSON_REQ, 4, autoReq, 0, autoReq.length);
        byte[] shutReq = "{\"cmd\":\"Shutdown\"}".getBytes(StandardCharsets.UTF_8);
        WireV2Codec.writeV2Frame(reqStream, WireV2Codec.FLAG_HIGH_PRIO, WireV2Codec.MSG_JSON_REQ, 5, shutReq, 0, shutReq.length);

        ByteArrayOutputStream respStream = new ByteArrayOutputStream();
        ShellHelperEntry.LifecycleGuard srvGuard = new ShellHelperEntry.LifecycleGuard(0L, 5000L, 60000L);
        long srvTok = srvGuard.onClientAccepted(10L);
        ShellHelperEntry.SessionBackend mockBackend = new ShellHelperEntry.SessionBackend() {
            @Override public String probeHash() { return "cafebabe"; }
            @Override public boolean isDisplayReady() { return true; }
            @Override public String displayBackend() { return "surface_control"; }
            @Override public String displayError() { return null; }
            @Override public ShellUiTreeCollector.CollectedTree collectTree(String pkg, int pid) { return collected; }
            @Override public ShellDisplayCapturer.CaptureOutcome captureScreenshot(boolean forceDenied) {
                if (forceDenied) {
                    return ShellDisplayCapturer.CaptureOutcome.fallback("denied", "SecurityException: forced");
                }
                return ShellDisplayCapturer.CaptureOutcome.ok("surface_control", validJpeg);
            }
            @Override public void setAutoSync(boolean enabled, ShellUiTreeCollector.PageChangeSink sink) {
                if (enabled && sink != null) {
                    sink.onPageChanged("window_state_changed");
                }
            }
        };
        ShellHelperEntry.serveClient(
                new ByteArrayInputStream(reqStream.toByteArray()),
                respStream,
                mockBackend,
                null,
                srvGuard,
                srvTok);
        assertTrue(srvGuard.isShutdown(), "Shutdown cmd marks LifecycleGuard shutdown");

        ByteArrayInputStream respIn = new ByteArrayInputStream(respStream.toByteArray());
        // Resp 1: Pong
        WireV2Codec.Frame r1 = WireV2Codec.readV2Frame(respIn);
        assertEq(WireV2Codec.MSG_JSON_RESP, r1.msgType, "Pong frame type");
        assertTrue(new String(r1.payload, StandardCharsets.UTF_8).contains("\"role\":\"shell_helper\""), "Pong role");
        // Resp 2: Snapshot ok (tree + meta(has_followup) + jpeg)
        WireV2Codec.Frame r2a = WireV2Codec.readV2Frame(respIn);
        WireV2Codec.Frame r2b = WireV2Codec.readV2Frame(respIn);
        WireV2Codec.Frame r2c = WireV2Codec.readV2Frame(respIn);
        assertEq(WireV2Codec.MSG_SNAPSHOT_BIN, r2a.msgType, "snap1 binary tree");
        assertEq(WireV2Codec.MSG_JSON_RESP, r2b.msgType, "snap1 meta json");
        assertTrue((r2b.flags & WireV2Codec.FLAG_HAS_FOLLOWUP) != 0, "snap1 meta flags screenshot followup");
        assertEq(WireV2Codec.MSG_SCREENSHOT_BIN, r2c.msgType, "snap1 jpeg frame");
        assertEq(validJpeg.length, r2c.payload.length, "snap1 jpeg bytes");
        // Resp 3: Snapshot force_display_denied (tree + meta(no followup, status=fallback))
        WireV2Codec.Frame r3a = WireV2Codec.readV2Frame(respIn);
        WireV2Codec.Frame r3b = WireV2Codec.readV2Frame(respIn);
        assertEq(WireV2Codec.MSG_SNAPSHOT_BIN, r3a.msgType, "snap2 binary tree");
        assertEq(WireV2Codec.MSG_JSON_RESP, r3b.msgType, "snap2 meta json");
        assertEq(0, r3b.flags & WireV2Codec.FLAG_HAS_FOLLOWUP, "denied snap omits screenshot frame");
        String meta3 = new String(r3b.payload, StandardCharsets.UTF_8);
        assertTrue(meta3.contains("\"screenshot_status\":\"fallback\""), "denied meta reports fallback");
        // Resp 4: SetAutoSync triggers push PageChanged + ResetDone ack
        WireV2Codec.Frame r4a = WireV2Codec.readV2Frame(respIn);
        WireV2Codec.Frame r4b = WireV2Codec.readV2Frame(respIn);
        assertEq(WireV2Codec.MSG_PUSH_EVENT, r4a.msgType, "PageChanged push frame");
        assertEq(WireV2Codec.MSG_JSON_RESP, r4b.msgType, "SetAutoSync ack frame");
        // Resp 5: Shutdown ack
        WireV2Codec.Frame r5 = WireV2Codec.readV2Frame(respIn);
        assertEq(WireV2Codec.MSG_JSON_RESP, r5.msgType, "Shutdown ack frame");
    }

    public static void main(String[] args) throws Exception {
        testFastJsonWriterPrimitivesAndEscaping();
        testFastJsonWriterDeepNestingAndExposedBaos();
        testWindowCollectorFastPathPureMath();
        testNetworkCapturePureHelpers();
        testNetworkHostSafetyAndExactAccounting();
        testNetworkCaptureManagerEvictionAndSuppression();
        testWp08OverlayBudgetConstraintIdsAndNetworkDebounce();
        testUrlConnectionHookDefaultPortAndLoopback();
        testComposeInspectorHelpers();
        testComposeBindingsDirectVectorAndNoModifierToString();
        testFrameIoNodeRegistryAndPropertyMutator();
        testFrameIoBoundariesAndInteropFixture(
                args.length > 2 && !args[2].isEmpty() ? Path.of(args[2]) : null);
        testWireV2BinarySnapshotDeltaMuxAndFixture(
                args.length > 3 && !args[3].isEmpty() ? Path.of(args[3]) : null);
        testWp13ReflectCacheCircuitBreakerStreamingTeeAndFixture(
                args.length > 4 && !args[4].isEmpty() ? Path.of(args[4]) : null);
        testWp15ShellHelperTreeDisplayProtocolAndLifecycle();
        testViewInspectorPureFunctions();
        testNodeRegistryWeakGcAndReallocation();
        testPropertyMutatorGuardsAndFullResetPaths();
        List<OkHttpHook.CapturedRequest> netSamples = testOkHttpHookPipelineOrderingAndStages();
        if (args.length > 0 && !args[0].isEmpty()) {
            writeSnapshotContractFixture(Path.of(args[0]));
        }
        if (args.length > 1 && !args[1].isEmpty()) {
            writeNetworkContractFixture(Path.of(args[1]), netSamples);
        }
        System.out.println("AgentPureSelfTest passed (" + checks + " assertions)");
    }
}
