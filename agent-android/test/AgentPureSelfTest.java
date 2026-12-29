package dev.aui.agent;

import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Iterator;
import java.util.LinkedHashMap;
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

    public static void main(String[] args) throws Exception {
        testFastJsonWriterPrimitivesAndEscaping();
        testNetworkCapturePureHelpers();
        testComposeInspectorHelpers();
        if (args.length > 0 && !args[0].isEmpty()) {
            writeSnapshotContractFixture(Path.of(args[0]));
        }
        System.out.println("AgentPureSelfTest passed (" + checks + " assertions)");
    }
}
