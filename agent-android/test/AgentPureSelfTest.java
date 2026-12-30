package dev.aui.agent;

import com.sun.net.httpserver.HttpServer;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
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
        long t0 = System.nanoTime();
        NetworkCaptureManager.DecodedBody sseBody = OkHttpHook.peekResponseBodySafe(
                new FakeSseResponse(),
                new FakeSseResponseBody(),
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

            WindowCollector.ExposedBaos histBaos = new WindowCollector.ExposedBaos(4096);
            NetworkCaptureManager.writeHistoryResponseToBaos(histBaos);
            String hist = toUtf8(histBaos);
            assertEq(5, NetworkCaptureManager.historySize(), "all 5 UrlConnection requests recorded");
            assertFalse(hist.contains("\"state\":\"Pending\""),
                    "none of 200/204/HEAD/404 requests stuck in Pending");
            assertTrue(hist.contains("\"request_headers_stage\":\"Application\""),
                    "UrlConnectionHook emits Application request_headers_stage");
            assertTrue(hist.contains("\"status_code\":204"), "implicit getHeaderFields 204 recorded");
            assertTrue(hist.contains("\"method\":\"HEAD\""), "HEAD request recorded as Completed");
            assertTrue(hist.contains("not_found"), "404 error body captured");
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
        NetworkCaptureManager.writeHistoryResponseToBaos(baos);
        String serialized = toUtf8(baos);
        assertTrue(serialized.contains("\"msg\":\"NetworkHistory\""), "production history envelope");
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

    public static void main(String[] args) throws Exception {
        testFastJsonWriterPrimitivesAndEscaping();
        testFastJsonWriterDeepNestingAndExposedBaos();
        testWindowCollectorFastPathPureMath();
        testNetworkCapturePureHelpers();
        testNetworkHostSafetyAndExactAccounting();
        testUrlConnectionHookDefaultPortAndLoopback();
        testComposeInspectorHelpers();
        testComposeBindingsDirectVectorAndNoModifierToString();
        testFrameIoNodeRegistryAndPropertyMutator();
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
