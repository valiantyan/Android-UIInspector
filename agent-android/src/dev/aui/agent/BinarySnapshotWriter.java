package dev.aui.agent;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * Pure-Java zero-dependency AUI Wire v2 binary snapshot & 64-bit fingerprint DeltaSnapshot writer.
 * Writes uncompressed preorder flat nodes + UTF-8 String Intern Table directly matching
 * Rust `crates/inspector-protocol/src/{wire_v2,wire_v2_delta}.rs` bit-for-bit.
 */
public final class BinarySnapshotWriter {
    public static final int VERSION = 2;

    static final int SNAP_FLAG_READ_ONLY = 1 << 0;
    static final int SNAP_FLAG_TRUNCATED = 1 << 1;
    static final int SNAP_FLAG_HAS_SCREENSHOT = 1 << 2;

    public static final int NODE_FLAG_VISIBLE = 1 << 0;
    public static final int NODE_FLAG_TRANSPARENT_BG = 1 << 1;

    static final int FIELD_RES_ID = 1 << 0;
    static final int FIELD_SOURCE_LAYOUT = 1 << 1;
    static final int FIELD_FRAGMENT = 1 << 2;
    static final int FIELD_COMPOSE_SRC = 1 << 3;
    static final int FIELD_TEXT_PREVIEW = 1 << 4;
    static final int FIELD_CONTENT_DESC = 1 << 5;

    public static final int DELTA_OP_COPY_SUBTREE = 0;
    public static final int DELTA_OP_REUSE_NODE = 1;
    public static final int DELTA_OP_FULL_NODE = 2;

    public static final int KIND_XML_VIEW = 0;
    public static final int KIND_CUSTOM_VIEW = 1;
    public static final int KIND_COMPOSE_NODE = 2;

    public static final int WIN_ACTIVITY = 0;
    public static final int WIN_DIALOG = 1;
    public static final int WIN_POPUP = 2;
    public static final int WIN_TOAST = 3;
    public static final int WIN_OTHER = 4;

    private static final long FNV_OFFSET_BASIS = 0xcbf29ce484222325L;
    private static final long FNV_PRIME = 0x100000001b3L;

    private BinarySnapshotWriter() {}

    /** Flat preorder node record used by both live Android collector and Host-JVM contract tests. */
    public static final class FlatNode {
        public long nodeId;
        public int parentIdx; // -1 for window root
        public int subtreeEnd;
        public int left, top, right, bottom;
        public int windowIdx;
        public int depth;
        public int kind;
        public int flags;
        public int childCount;
        public String className;
        public String simpleName;
        public String resIdName;
        public String sourceLayoutRes;
        public String fragmentName;
        public String composeSource;
        public String textPreview;
        public String contentDesc;
        long contentFp;
        long subtreeFp;
    }

    public static final class FlatWindow {
        public long windowId;
        public int kind;
        public String title;
        public int left, top, right, bottom;
        public int rootIdx;
        public int nodeCount;
    }

    public static final class FlatTree {
        public String packageName = "unknown";
        public int pid;
        public int screenWidth;
        public int screenHeight;
        public float density = 3.0f;
        public boolean readOnlyMode;
        public boolean truncated;
        public final List<Long> dirtyNodeIds = new ArrayList<>();
        public final List<FlatWindow> windows = new ArrayList<>();
        public final List<FlatNode> nodes = new ArrayList<>();
        public final Map<Long, byte[]> embeddedPropsJson = new LinkedHashMap<>();

        public int addNode(FlatNode n) {
            int idx = nodes.size();
            n.subtreeEnd = idx + 1;
            if (n.parentIdx >= 0) {
                nodes.get(n.parentIdx).childCount++;
            }
            nodes.add(n);
            return idx;
        }

        public void finishNode(int idx) {
            nodes.get(idx).subtreeEnd = nodes.size();
        }
    }

    /** Per-session delta baseline holding the last transmitted 64-bit node & subtree fingerprints. */
    public static final class SessionBaseline {
        private long nextGen = 1L;
        private long lastSentGen = 0L;
        private final HashMap<Long, long[]> prevFps = new HashMap<>();

        public synchronized long allocGen() {
            return nextGen++;
        }

        public synchronized boolean matchesBaseGen(long requestedBaseGen) {
            return requestedBaseGen != 0L && requestedBaseGen == lastSentGen && !prevFps.isEmpty();
        }

        public synchronized long[] getPrevFp(long nodeId) {
            return prevFps.get(nodeId);
        }

        public synchronized void updateFromTree(long gen, FlatTree tree) {
            lastSentGen = gen;
            prevFps.clear();
            for (int i = 0; i < tree.nodes.size(); i++) {
                FlatNode n = tree.nodes.get(i);
                prevFps.put(n.nodeId, new long[]{n.contentFp, n.subtreeFp});
            }
        }

        public synchronized void clear() {
            lastSentGen = 0L;
            prevFps.clear();
        }
    }

    public static final class EncodedResult {
        public final boolean isDelta;
        public final long snapshotGen;
        public final byte[] bytes;

        EncodedResult(boolean isDelta, long snapshotGen, byte[] bytes) {
            this.isDelta = isDelta;
            this.snapshotGen = snapshotGen;
            this.bytes = bytes;
        }
    }

    private static final class StringTable {
        final WindowCollector.ExposedBaos slab = new WindowCollector.ExposedBaos(4096);
        int count = 0;
        private int[] lensArr = new int[256];
        private final HashMap<String, Integer> map = new HashMap<>(256);

        int intern(String s) {
            String nonNull = s != null ? s : "";
            Integer existing = map.get(nonNull);
            if (existing != null) return existing;
            int id = count++;
            byte[] utf8 = nonNull.getBytes(StandardCharsets.UTF_8);
            slab.write(utf8, 0, utf8.length);
            if (id >= lensArr.length) {
                lensArr = Arrays.copyOf(lensArr, lensArr.length * 2);
            }
            lensArr[id] = utf8.length;
            map.put(nonNull, id);
            return id;
        }

        void writeTo(WindowCollector.ExposedBaos out) {
            WireV2Codec.writeVarintU32(out, count);
            WireV2Codec.writeVarintU32(out, slab.length());
            for (int i = 0; i < count; i++) {
                WireV2Codec.writeVarintU32(out, lensArr[i]);
            }
            out.write(slab.buffer(), 0, slab.length());
        }
    }

    // ---- Deterministic 64-bit FNV-1a fingerprinting matching Rust bit-for-bit ----

    private static long fnvU8(long h, int b) {
        return (h ^ (b & 0xFFL)) * FNV_PRIME;
    }

    private static long fnvU32(long h, int v) {
        h = fnvU8(h, v >>> 24);
        h = fnvU8(h, v >>> 16);
        h = fnvU8(h, v >>> 8);
        return fnvU8(h, v);
    }

    private static long fnvU64(long h, long v) {
        h = fnvU8(h, (int) (v >>> 56));
        h = fnvU8(h, (int) (v >>> 48));
        h = fnvU8(h, (int) (v >>> 40));
        h = fnvU8(h, (int) (v >>> 32));
        h = fnvU8(h, (int) (v >>> 24));
        h = fnvU8(h, (int) (v >>> 16));
        h = fnvU8(h, (int) (v >>> 8));
        return fnvU8(h, (int) v);
    }

    private static long fnvBytes(long h, byte[] bytes) {
        h = fnvU32(h, bytes.length);
        for (byte b : bytes) {
            h = fnvU8(h, b);
        }
        return h;
    }

    private static long fnvStr(long h, String s) {
        return fnvBytes(h, (s != null ? s : "").getBytes(StandardCharsets.UTF_8));
    }

    private static long fnvOptStr(long h, String s) {
        if (s != null) {
            h = fnvU8(h, 1);
            return fnvBytes(h, s.getBytes(StandardCharsets.UTF_8));
        }
        return fnvU8(h, 0);
    }

    public static void computeFingerprints(FlatTree tree) {
        int n = tree.nodes.size();
        for (int i = n - 1; i >= 0; i--) {
            FlatNode node = tree.nodes.get(i);
            long h = FNV_OFFSET_BASIS;
            h = fnvU64(h, node.nodeId);
            h = fnvU8(h, node.kind);
            h = fnvU8(h, node.flags);
            h = fnvU32(h, node.left);
            h = fnvU32(h, node.top);
            h = fnvU32(h, node.right);
            h = fnvU32(h, node.bottom);
            h = fnvStr(h, node.className);
            h = fnvStr(h, node.simpleName);
            h = fnvOptStr(h, node.resIdName);
            h = fnvOptStr(h, node.sourceLayoutRes);
            h = fnvOptStr(h, node.fragmentName);
            h = fnvOptStr(h, node.composeSource);
            h = fnvOptStr(h, node.textPreview);
            h = fnvOptStr(h, node.contentDesc);
            node.contentFp = h;

            long sh = fnvU64(FNV_OFFSET_BASIS, h);
            sh = fnvU32(sh, node.childCount);
            int c = i + 1;
            while (c < node.subtreeEnd) {
                FlatNode child = tree.nodes.get(c);
                sh = fnvU64(sh, child.subtreeFp);
                c = child.subtreeEnd;
            }
            node.subtreeFp = sh;
        }
    }

    private static int packKindAndFlags(int kind, int flags) {
        int p = kind & 0x03;
        if ((flags & NODE_FLAG_VISIBLE) != 0) p |= (1 << 2);
        if ((flags & NODE_FLAG_TRANSPARENT_BG) != 0) p |= (1 << 3);
        return p;
    }

    /** Encodes a full binary snapshot (`MSG_SNAPSHOT_BIN`) — uncompressed straight to bytes. */
    public static byte[] encodeFull(FlatTree tree, long snapshotGen, boolean hasScreenshotFollowup) {
        StringTable strings = new StringTable();
        int pkgId = strings.intern(tree.packageName);
        int winCount = tree.windows.size();
        int[] winTitleIds = new int[winCount];
        for (int i = 0; i < winCount; i++) {
            winTitleIds[i] = strings.intern(tree.windows.get(i).title);
        }

        int nodeCount = tree.nodes.size();
        int[] clsIds = new int[nodeCount];
        int[] smpIds = new int[nodeCount];
        int[] resIds = new int[nodeCount];
        int[] layIds = new int[nodeCount];
        int[] fragIds = new int[nodeCount];
        int[] compIds = new int[nodeCount];
        int[] txtIds = new int[nodeCount];
        int[] descIds = new int[nodeCount];
        for (int i = 0; i < nodeCount; i++) {
            FlatNode n = tree.nodes.get(i);
            clsIds[i] = strings.intern(n.className);
            smpIds[i] = strings.intern(n.simpleName);
            resIds[i] = n.resIdName != null ? strings.intern(n.resIdName) : -1;
            layIds[i] = n.sourceLayoutRes != null ? strings.intern(n.sourceLayoutRes) : -1;
            fragIds[i] = n.fragmentName != null ? strings.intern(n.fragmentName) : -1;
            compIds[i] = n.composeSource != null ? strings.intern(n.composeSource) : -1;
            txtIds[i] = n.textPreview != null ? strings.intern(n.textPreview) : -1;
            descIds[i] = n.contentDesc != null ? strings.intern(n.contentDesc) : -1;
        }

        WindowCollector.ExposedBaos out = new WindowCollector.ExposedBaos(
                Math.max(512, strings.slab.length() + nodeCount * 28));
        out.write(VERSION);
        int sflags = 0;
        if (tree.readOnlyMode) sflags |= SNAP_FLAG_READ_ONLY;
        if (tree.truncated) sflags |= SNAP_FLAG_TRUNCATED;
        if (hasScreenshotFollowup) sflags |= SNAP_FLAG_HAS_SCREENSHOT;
        out.write(sflags);
        WireV2Codec.writeU64BE(out, snapshotGen);
        WireV2Codec.writeU32BE(out, tree.pid);
        WireV2Codec.writeU32BE(out, tree.screenWidth);
        WireV2Codec.writeU32BE(out, tree.screenHeight);
        WireV2Codec.writeU32BE(out, Float.floatToIntBits(tree.density));
        WireV2Codec.writeVarintU32(out, pkgId);

        WireV2Codec.writeVarintU32(out, tree.dirtyNodeIds.size());
        for (int i = 0; i < tree.dirtyNodeIds.size(); i++) {
            WireV2Codec.writeVarintU64(out, tree.dirtyNodeIds.get(i));
        }

        strings.writeTo(out);

        WireV2Codec.writeVarintU32(out, winCount);
        for (int i = 0; i < winCount; i++) {
            FlatWindow w = tree.windows.get(i);
            WireV2Codec.writeVarintU64(out, w.windowId);
            out.write(w.kind & 0xFF);
            WireV2Codec.writeVarintU32(out, winTitleIds[i]);
            WireV2Codec.writeZigZagI32(out, w.left);
            WireV2Codec.writeZigZagI32(out, w.top);
            WireV2Codec.writeZigZagI32(out, w.right);
            WireV2Codec.writeZigZagI32(out, w.bottom);
            WireV2Codec.writeVarintU32(out, w.rootIdx);
            WireV2Codec.writeVarintU32(out, w.nodeCount);
        }

        WireV2Codec.writeVarintU32(out, nodeCount);
        for (int i = 0; i < nodeCount; i++) {
            FlatNode n = tree.nodes.get(i);
            WireV2Codec.writeVarintU64(out, n.nodeId);
            int parentDelta = n.parentIdx < 0 ? 0 : (i - n.parentIdx);
            WireV2Codec.writeVarintU32(out, parentDelta);
            WireV2Codec.writeVarintU32(out, n.subtreeEnd - i);
            WireV2Codec.writeZigZagI32(out, n.left);
            WireV2Codec.writeZigZagI32(out, n.top);
            WireV2Codec.writeZigZagI32(out, n.right);
            WireV2Codec.writeZigZagI32(out, n.bottom);
            WireV2Codec.writeVarintU32(out, n.windowIdx);
            WireV2Codec.writeVarintU32(out, n.depth);
            out.write(packKindAndFlags(n.kind, n.flags));
            WireV2Codec.writeVarintU32(out, n.childCount);

            int mask = 0;
            if (resIds[i] >= 0) mask |= FIELD_RES_ID;
            if (layIds[i] >= 0) mask |= FIELD_SOURCE_LAYOUT;
            if (fragIds[i] >= 0) mask |= FIELD_FRAGMENT;
            if (compIds[i] >= 0) mask |= FIELD_COMPOSE_SRC;
            if (txtIds[i] >= 0) mask |= FIELD_TEXT_PREVIEW;
            if (descIds[i] >= 0) mask |= FIELD_CONTENT_DESC;
            out.write(mask);
            WireV2Codec.writeVarintU32(out, clsIds[i]);
            WireV2Codec.writeVarintU32(out, smpIds[i]);
            if (resIds[i] >= 0) WireV2Codec.writeVarintU32(out, resIds[i]);
            if (layIds[i] >= 0) WireV2Codec.writeVarintU32(out, layIds[i]);
            if (fragIds[i] >= 0) WireV2Codec.writeVarintU32(out, fragIds[i]);
            if (compIds[i] >= 0) WireV2Codec.writeVarintU32(out, compIds[i]);
            if (txtIds[i] >= 0) WireV2Codec.writeVarintU32(out, txtIds[i]);
            if (descIds[i] >= 0) WireV2Codec.writeVarintU32(out, descIds[i]);
        }

        writeEmbeddedProps(out, tree);
        return Arrays.copyOf(out.buffer(), out.length());
    }

    /** Encodes an incremental `DeltaSnapshot` (`MSG_DELTA_SNAPSHOT_BIN`) against {@code baseline}. */
    public static byte[] encodeDelta(
            FlatTree tree,
            SessionBaseline baseline,
            long baseGen,
            long snapshotGen,
            boolean hasScreenshotFollowup
    ) {
        computeFingerprints(tree);
        StringTable strings = new StringTable();
        int pkgId = strings.intern(tree.packageName);
        int winCount = tree.windows.size();
        int[] winTitleIds = new int[winCount];
        for (int i = 0; i < winCount; i++) {
            winTitleIds[i] = strings.intern(tree.windows.get(i).title);
        }

        WindowCollector.ExposedBaos opsBuf = new WindowCollector.ExposedBaos(512);
        int[] opCount = new int[]{0};
        for (int i = 0; i < winCount; i++) {
            FlatWindow w = tree.windows.get(i);
            if (w.nodeCount > 0) {
                emitDeltaSubtree(tree, w.rootIdx, baseline, strings, opsBuf, opCount);
            }
        }

        WindowCollector.ExposedBaos out = new WindowCollector.ExposedBaos(
                128 + strings.slab.length() + opsBuf.length());
        out.write(VERSION);
        int sflags = 0;
        if (tree.readOnlyMode) sflags |= SNAP_FLAG_READ_ONLY;
        if (tree.truncated) sflags |= SNAP_FLAG_TRUNCATED;
        if (hasScreenshotFollowup) sflags |= SNAP_FLAG_HAS_SCREENSHOT;
        out.write(sflags);
        WireV2Codec.writeU64BE(out, snapshotGen);
        WireV2Codec.writeU64BE(out, baseGen);
        WireV2Codec.writeU32BE(out, tree.pid);
        WireV2Codec.writeU32BE(out, tree.screenWidth);
        WireV2Codec.writeU32BE(out, tree.screenHeight);
        WireV2Codec.writeU32BE(out, Float.floatToIntBits(tree.density));
        WireV2Codec.writeVarintU32(out, pkgId);

        WireV2Codec.writeVarintU32(out, tree.dirtyNodeIds.size());
        for (int i = 0; i < tree.dirtyNodeIds.size(); i++) {
            WireV2Codec.writeVarintU64(out, tree.dirtyNodeIds.get(i));
        }

        strings.writeTo(out);

        WireV2Codec.writeVarintU32(out, winCount);
        for (int i = 0; i < winCount; i++) {
            FlatWindow w = tree.windows.get(i);
            WireV2Codec.writeVarintU64(out, w.windowId);
            out.write(w.kind & 0xFF);
            WireV2Codec.writeVarintU32(out, winTitleIds[i]);
            WireV2Codec.writeZigZagI32(out, w.left);
            WireV2Codec.writeZigZagI32(out, w.top);
            WireV2Codec.writeZigZagI32(out, w.right);
            WireV2Codec.writeZigZagI32(out, w.bottom);
            WireV2Codec.writeVarintU32(out, w.nodeCount);
        }

        WireV2Codec.writeVarintU32(out, tree.nodes.size());
        WireV2Codec.writeVarintU32(out, opCount[0]);
        out.write(opsBuf.buffer(), 0, opsBuf.length());
        writeEmbeddedProps(out, tree);
        return Arrays.copyOf(out.buffer(), out.length());
    }

    private static void emitDeltaSubtree(
            FlatTree tree,
            int idx,
            SessionBaseline baseline,
            StringTable strings,
            WindowCollector.ExposedBaos opsBuf,
            int[] opCount
    ) {
        FlatNode n = tree.nodes.get(idx);
        long[] prev = baseline.getPrevFp(n.nodeId);
        if (prev != null) {
            if (prev[0] == n.contentFp && prev[1] == n.subtreeFp) {
                opsBuf.write(DELTA_OP_COPY_SUBTREE);
                WireV2Codec.writeVarintU64(opsBuf, n.nodeId);
                opCount[0]++;
                return;
            }
            if (prev[0] == n.contentFp) {
                opsBuf.write(DELTA_OP_REUSE_NODE);
                WireV2Codec.writeVarintU64(opsBuf, n.nodeId);
                WireV2Codec.writeVarintU32(opsBuf, n.childCount);
                opCount[0]++;
                int c = idx + 1;
                while (c < n.subtreeEnd) {
                    emitDeltaSubtree(tree, c, baseline, strings, opsBuf, opCount);
                    c = tree.nodes.get(c).subtreeEnd;
                }
                return;
            }
        }

        opsBuf.write(DELTA_OP_FULL_NODE);
        WireV2Codec.writeVarintU64(opsBuf, n.nodeId);
        WireV2Codec.writeZigZagI32(opsBuf, n.left);
        WireV2Codec.writeZigZagI32(opsBuf, n.top);
        WireV2Codec.writeZigZagI32(opsBuf, n.right);
        WireV2Codec.writeZigZagI32(opsBuf, n.bottom);
        opsBuf.write(packKindAndFlags(n.kind, n.flags));
        WireV2Codec.writeVarintU32(opsBuf, n.childCount);

        int mask = 0;
        if (n.resIdName != null) mask |= FIELD_RES_ID;
        if (n.sourceLayoutRes != null) mask |= FIELD_SOURCE_LAYOUT;
        if (n.fragmentName != null) mask |= FIELD_FRAGMENT;
        if (n.composeSource != null) mask |= FIELD_COMPOSE_SRC;
        if (n.textPreview != null) mask |= FIELD_TEXT_PREVIEW;
        if (n.contentDesc != null) mask |= FIELD_CONTENT_DESC;
        opsBuf.write(mask);
        WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.className));
        WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.simpleName));
        if (n.resIdName != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.resIdName));
        if (n.sourceLayoutRes != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.sourceLayoutRes));
        if (n.fragmentName != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.fragmentName));
        if (n.composeSource != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.composeSource));
        if (n.textPreview != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.textPreview));
        if (n.contentDesc != null) WireV2Codec.writeVarintU32(opsBuf, strings.intern(n.contentDesc));
        opCount[0]++;

        int c = idx + 1;
        while (c < n.subtreeEnd) {
            emitDeltaSubtree(tree, c, baseline, strings, opsBuf, opCount);
            c = tree.nodes.get(c).subtreeEnd;
        }
    }

    private static void writeEmbeddedProps(WindowCollector.ExposedBaos out, FlatTree tree) {
        WireV2Codec.writeVarintU32(out, tree.embeddedPropsJson.size());
        for (Map.Entry<Long, byte[]> e : tree.embeddedPropsJson.entrySet()) {
            WireV2Codec.writeVarintU64(out, e.getKey());
            byte[] json = e.getValue();
            WireV2Codec.writeVarintU32(out, json.length);
            out.write(json, 0, json.length);
        }
    }

    /** Encodes either `DeltaSnapshot` (if {@code requestedBaseGen} matches {@code baseline}) or full binary. */
    public static EncodedResult encodeWithBaseline(
            FlatTree tree,
            SessionBaseline baseline,
            long requestedBaseGen,
            boolean hasScreenshotFollowup
    ) {
        computeFingerprints(tree);
        long nextGen = baseline != null ? baseline.allocGen() : 1L;
        boolean useDelta = baseline != null && baseline.matchesBaseGen(requestedBaseGen);
        byte[] bytes = useDelta
                ? encodeDelta(tree, baseline, requestedBaseGen, nextGen, hasScreenshotFollowup)
                : encodeFull(tree, nextGen, hasScreenshotFollowup);
        if (baseline != null) {
            baseline.updateFromTree(nextGen, tree);
        }
        return new EncodedResult(useDelta, nextGen, bytes);
    }
}
