package dev.aui.agent;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.lang.reflect.Method;
import java.net.URL;
import java.net.URLClassLoader;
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
        testNetworkCapturePureHelpers();
        testComposeInspectorHelpers();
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
