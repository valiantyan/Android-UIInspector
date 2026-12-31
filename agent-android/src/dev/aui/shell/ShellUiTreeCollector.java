package dev.aui.shell;

import android.accessibilityservice.AccessibilityServiceInfo;
import android.app.UiAutomation;
import android.graphics.Rect;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
import android.util.Log;
import android.view.accessibility.AccessibilityEvent;
import android.view.accessibility.AccessibilityNodeInfo;
import android.view.accessibility.AccessibilityWindowInfo;

import dev.aui.agent.BinarySnapshotWriter;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;

/**
 * Persistent `UiAutomation` multi-window hierarchy collector running under `uid=2000 (shell)`.
 * Skips `waitForIdle()`, recycles every obtained window/node in `finally`, encodes straight into
 * `BinarySnapshotWriter.FlatTree` (`readOnlyMode = true`), and provides rate-limited debounced
 * read-only `PageChanged` notifications.
 */
public final class ShellUiTreeCollector {
    private static final String TAG = "AuiShellHelper";
    static final int MAX_NODES = 2000;
    static final int MAX_DEPTH = 96;
    static final long DEBOUNCE_DELAY_MS = 180L;
    static final long MIN_EMIT_INTERVAL_MS = 250L;

    public static final int FLAG_CLICKABLE = 1 << 0;
    public static final int FLAG_LONG_CLICKABLE = 1 << 1;
    public static final int FLAG_DISABLED = 1 << 2;
    public static final int FLAG_SELECTED = 1 << 3;
    public static final int FLAG_FOCUSABLE = 1 << 4;
    public static final int FLAG_CHECKED = 1 << 5;

    public interface PageChangeSink {
        void onPageChanged(String reason);
    }

    /** Pure abstraction over AccessibilityNodeInfo so Host-JVM tests verify tree mapping & recycle(). */
    public interface NodeAdapter {
        CharSequence getClassName();
        String getViewIdResourceName();
        CharSequence getText();
        CharSequence getContentDescription();
        CharSequence getPackageName();
        void getBoundsInScreen(int[] outLtrb);
        boolean isVisibleToUser();
        boolean isClickable();
        boolean isLongClickable();
        boolean isEnabled();
        boolean isSelected();
        boolean isFocusable();
        boolean isChecked();
        int getChildCount();
        NodeAdapter getChild(int index);
        void recycle();
    }

    /** Pure abstraction over AccessibilityWindowInfo so Host-JVM tests verify multi-window sorting & recycle(). */
    public interface WindowAdapter {
        int getId();
        int getType();
        int getLayer();
        CharSequence getTitle();
        void getBoundsInScreen(int[] outLtrb);
        NodeAdapter getRoot();
        void recycle();
    }

    public static final class CollectedTree {
        public final BinarySnapshotWriter.FlatTree flatTree;
        public final byte[] nodeFlags;
        public final List<String> windowPackages;
        public final Map<Integer, String> nodePackageOverrides;

        CollectedTree(
                BinarySnapshotWriter.FlatTree flatTree,
                byte[] nodeFlags,
                List<String> windowPackages,
                Map<Integer, String> nodePackageOverrides
        ) {
            this.flatTree = flatTree;
            this.nodeFlags = nodeFlags;
            this.windowPackages = windowPackages;
            this.nodePackageOverrides = nodePackageOverrides;
        }
    }

    /** Pure rate-limited debouncer for accessibility events (testable on Host-JVM). */
    public static final class EventDebouncer {
        private final long minIntervalMs;
        private long lastEmitMs = Long.MIN_VALUE / 4;
        private String pendingReason = null;

        public EventDebouncer(long minIntervalMs) {
            this.minIntervalMs = Math.max(0L, minIntervalMs);
        }

        public synchronized String recordAndCheckImmediate(String reason, long nowMs) {
            if (reason == null || reason.isEmpty()) {
                return null;
            }
            if (nowMs - lastEmitMs >= minIntervalMs) {
                lastEmitMs = nowMs;
                pendingReason = null;
                return reason;
            }
            pendingReason = reason;
            return null;
        }

        public synchronized String flushIfDue(long nowMs) {
            if (pendingReason != null && nowMs - lastEmitMs >= minIntervalMs) {
                String out = pendingReason;
                pendingReason = null;
                lastEmitMs = nowMs;
                return out;
            }
            return null;
        }

        public synchronized void reset() {
            pendingReason = null;
        }
    }

    private final HandlerThread uiAutoThread;
    private final Handler uiAutoHandler;
    private UiAutomation uiAutomation;
    private final AtomicBoolean connected = new AtomicBoolean(false);
    private final AtomicBoolean autoSyncEnabled = new AtomicBoolean(false);
    private volatile PageChangeSink pageChangeSink;
    private final EventDebouncer debouncer = new EventDebouncer(MIN_EMIT_INTERVAL_MS);
    private final Runnable flushDebounceTask = this::flushPendingEvent;

    public ShellUiTreeCollector() {
        this.uiAutoThread = new HandlerThread("AuiShellUiAuto");
        this.uiAutoThread.setDaemon(true);
        this.uiAutoThread.start();
        this.uiAutoHandler = new Handler(this.uiAutoThread.getLooper());
    }

    public synchronized void connect() throws Exception {
        if (connected.get()) {
            return;
        }
        Class<?> connCls = Class.forName("android.app.UiAutomationConnection");
        Object conn = connCls.getDeclaredConstructor().newInstance();
        Class<?> iConnCls = Class.forName("android.app.IUiAutomationConnection");

        UiAutomation automation;
        try {
            Constructor<UiAutomation> ctor =
                    UiAutomation.class.getDeclaredConstructor(Looper.class, iConnCls);
            ctor.setAccessible(true);
            automation = ctor.newInstance(uiAutoThread.getLooper(), conn);
        } catch (NoSuchMethodException e) {
            throw new IllegalStateException("Unsupported UiAutomation constructor", e);
        }

        boolean invokedConnect = false;
        try {
            Method m = UiAutomation.class.getDeclaredMethod("connect", int.class);
            m.setAccessible(true);
            m.invoke(automation, UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
            invokedConnect = true;
        } catch (Throwable ignored) {
            // Fall through to 0-arg connect() on older/custom ROMs
        }
        if (!invokedConnect) {
            Method m0 = UiAutomation.class.getDeclaredMethod("connect");
            m0.setAccessible(true);
            m0.invoke(automation);
        }

        try {
            AccessibilityServiceInfo info = automation.getServiceInfo();
            if (info != null) {
                info.flags |= AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS
                        | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS;
                info.eventTypes = AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED
                        | AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED
                        | AccessibilityEvent.TYPE_WINDOWS_CHANGED;
                info.feedbackType = AccessibilityServiceInfo.FEEDBACK_GENERIC;
                info.notificationTimeout = 100;
                automation.setServiceInfo(info);
            }
        } catch (Throwable t) {
            Log.w(TAG, "setServiceInfo partial failure: " + t.getMessage());
        }

        automation.setOnAccessibilityEventListener(this::onAccessibilityEvent);
        this.uiAutomation = automation;
        this.connected.set(true);
    }

    public void setPageChangeSink(PageChangeSink sink) {
        this.pageChangeSink = sink;
    }

    public void setAutoSyncEnabled(boolean enabled) {
        autoSyncEnabled.set(enabled);
        if (!enabled) {
            debouncer.reset();
            uiAutoHandler.removeCallbacks(flushDebounceTask);
        }
    }

    private void onAccessibilityEvent(AccessibilityEvent event) {
        if (!autoSyncEnabled.get() || event == null) {
            return;
        }
        int type = event.getEventType();
        String reason;
        if (type == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) {
            reason = "window_state_changed";
        } else if (type == AccessibilityEvent.TYPE_WINDOWS_CHANGED) {
            reason = "windows_changed";
        } else if (type == AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED) {
            reason = "window_content_changed";
        } else {
            return;
        }
        long now = System.currentTimeMillis();
        String immediate = debouncer.recordAndCheckImmediate(reason, now);
        if (immediate != null) {
            PageChangeSink sink = pageChangeSink;
            if (sink != null) {
                sink.onPageChanged(immediate);
            }
        } else {
            uiAutoHandler.removeCallbacks(flushDebounceTask);
            uiAutoHandler.postDelayed(flushDebounceTask, DEBOUNCE_DELAY_MS);
        }
    }

    private void flushPendingEvent() {
        if (!autoSyncEnabled.get()) {
            return;
        }
        String due = debouncer.flushIfDue(System.currentTimeMillis());
        if (due != null) {
            PageChangeSink sink = pageChangeSink;
            if (sink != null) {
                sink.onPageChanged(due);
            }
        }
    }

    public CollectedTree collectTree(
            String targetPackage,
            int targetPid,
            int screenW,
            int screenH,
            float density
    ) {
        UiAutomation auto = this.uiAutomation;
        if (auto == null || !connected.get()) {
            throw new IllegalStateException("UiAutomation not connected");
        }
        List<WindowAdapter> adapters = new ArrayList<>();
        try {
            List<AccessibilityWindowInfo> rawWins = auto.getWindows();
            if (rawWins != null && !rawWins.isEmpty()) {
                for (int i = 0; i < rawWins.size(); i++) {
                    AccessibilityWindowInfo w = rawWins.get(i);
                    if (w != null) {
                        adapters.add(new AndroidWindowAdapter(w));
                    }
                }
            }
        } catch (Throwable t) {
            Log.w(TAG, "getWindows failed, trying active root: " + t.getMessage());
        }

        if (adapters.isEmpty()) {
            AccessibilityNodeInfo activeRoot = null;
            try {
                activeRoot = auto.getRootInActiveWindow();
            } catch (Throwable ignored) {}
            if (activeRoot != null) {
                final AccessibilityNodeInfo rootRef = activeRoot;
                adapters.add(new SingleRootWindowAdapter(rootRef, targetPackage, screenW, screenH));
            }
        }

        return collectFromAdapters(adapters, targetPackage, targetPid, screenW, screenH, density);
    }

    /** Pure multi-window tree builder directly executable on Host-JVM tests (guarantees recycle()). */
    public static CollectedTree collectFromAdapters(
            List<WindowAdapter> windows,
            String targetPackage,
            int targetPid,
            int screenW,
            int screenH,
            float density
    ) {
        String safePkg = (targetPackage != null && !targetPackage.isEmpty()) ? targetPackage : "unknown";
        BinarySnapshotWriter.FlatTree tree = new BinarySnapshotWriter.FlatTree();
        tree.packageName = safePkg;
        tree.pid = targetPid;
        tree.screenWidth = screenW;
        tree.screenHeight = screenH;
        tree.density = density > 0f ? density : 3.0f;
        tree.readOnlyMode = true;

        List<String> windowPackages = new ArrayList<>();
        Map<Integer, String> nodePackageOverrides = new HashMap<>();
        ByteAccumulator flagAcc = new ByteAccumulator(256);

        if (windows == null || windows.isEmpty()) {
            return new CollectedTree(tree, new byte[0], windowPackages, nodePackageOverrides);
        }

        // Partition app/IME windows vs pure system chrome so StatusBar/NavBar do not obscure app windows.
        List<WindowAdapter> appAndIme = new ArrayList<>();
        List<WindowAdapter> systemOnly = new ArrayList<>();
        try {
            for (int i = 0; i < windows.size(); i++) {
                WindowAdapter w = windows.get(i);
                if (w == null) continue;
                int t = w.getType();
                if (t == AccessibilityWindowInfo.TYPE_APPLICATION
                        || t == AccessibilityWindowInfo.TYPE_INPUT_METHOD) {
                    appAndIme.add(w);
                } else {
                    systemOnly.add(w);
                }
            }

            List<WindowAdapter> chosen = appAndIme.isEmpty() ? systemOnly : appAndIme;
            Collections.sort(chosen, Comparator.comparingInt(WindowAdapter::getLayer));

            long[] nextNodeId = new long[]{1L};
            int[] tmpBounds = new int[4];

            for (int i = 0; i < chosen.size(); i++) {
                WindowAdapter w = chosen.get(i);
                if (tree.nodes.size() >= MAX_NODES) {
                    tree.truncated = true;
                    break;
                }
                NodeAdapter root = null;
                try {
                    root = w.getRoot();
                    if (root == null) {
                        continue;
                    }
                    int winIdx = tree.windows.size();
                    tmpBounds[0] = tmpBounds[1] = tmpBounds[2] = tmpBounds[3] = 0;
                    w.getBoundsInScreen(tmpBounds);
                    int wL = tmpBounds[0];
                    int wT = tmpBounds[1];
                    int wR = tmpBounds[2];
                    int wB = tmpBounds[3];
                    if (wR <= wL || wB <= wT) {
                        tmpBounds[0] = tmpBounds[1] = tmpBounds[2] = tmpBounds[3] = 0;
                        root.getBoundsInScreen(tmpBounds);
                        wL = tmpBounds[0];
                        wT = tmpBounds[1];
                        wR = tmpBounds[2];
                        wB = tmpBounds[3];
                    }

                    String rootPkg = charSeqToNonEmpty(root.getPackageName());
                    String winPkg = rootPkg != null ? rootPkg : safePkg;
                    String winTitle = charSeqToNonEmpty(w.getTitle());
                    String displayTitle = winTitle != null ? winTitle : winPkg;

                    BinarySnapshotWriter.FlatWindow fw = new BinarySnapshotWriter.FlatWindow();
                    fw.windowId = w.getId() > 0 ? w.getId() : (winIdx + 1L);
                    fw.kind = mapWindowKind(w.getType(), wL, wT, wR, wB, screenW, screenH);
                    fw.title = displayTitle;
                    fw.left = wL;
                    fw.top = wT;
                    fw.right = wR;
                    fw.bottom = wB;
                    fw.rootIdx = tree.nodes.size();
                    int beforeNodes = tree.nodes.size();

                    tree.windows.add(fw);
                    windowPackages.add(winPkg);

                    walkNode(
                            tree,
                            winIdx,
                            winPkg,
                            -1,
                            0,
                            root,
                            nextNodeId,
                            flagAcc,
                            nodePackageOverrides,
                            tmpBounds);

                    fw.nodeCount = tree.nodes.size() - beforeNodes;
                    if (fw.nodeCount == 0) {
                        tree.windows.remove(tree.windows.size() - 1);
                        windowPackages.remove(windowPackages.size() - 1);
                    }
                } finally {
                    safeRecycle(root);
                }
            }
        } finally {
            for (int i = 0; i < windows.size(); i++) {
                safeRecycle(windows.get(i));
            }
        }

        return new CollectedTree(tree, flagAcc.toByteArray(), windowPackages, nodePackageOverrides);
    }

    private static void walkNode(
            BinarySnapshotWriter.FlatTree tree,
            int winIdx,
            String winPkg,
            int parentIdx,
            int depth,
            NodeAdapter node,
            long[] nextNodeId,
            ByteAccumulator flagAcc,
            Map<Integer, String> nodePackageOverrides,
            int[] tmpBounds
    ) {
        if (tree.nodes.size() >= MAX_NODES) {
            tree.truncated = true;
            return;
        }
        String className = charSeqToNonEmpty(node.getClassName());
        if (className == null) {
            className = "android.view.View";
        }
        String simpleName = extractSimpleName(className);
        String resId = extractShortResId(node.getViewIdResourceName());
        String rawText = charSeqToNonEmpty(node.getText());
        String contentDesc = charSeqToNonEmpty(node.getContentDescription());
        String textPreview = rawText != null ? rawText : contentDesc;
        String nodePkg = charSeqToNonEmpty(node.getPackageName());

        tmpBounds[0] = tmpBounds[1] = tmpBounds[2] = tmpBounds[3] = 0;
        node.getBoundsInScreen(tmpBounds);
        boolean visible = node.isVisibleToUser();

        BinarySnapshotWriter.FlatNode fn = new BinarySnapshotWriter.FlatNode();
        fn.nodeId = nextNodeId[0]++;
        fn.parentIdx = parentIdx;
        fn.left = tmpBounds[0];
        fn.top = tmpBounds[1];
        fn.right = tmpBounds[2];
        fn.bottom = tmpBounds[3];
        fn.windowIdx = winIdx;
        fn.depth = depth;
        fn.kind = BinarySnapshotWriter.KIND_XML_VIEW;
        fn.flags = visible ? BinarySnapshotWriter.NODE_FLAG_VISIBLE : 0;
        fn.className = className;
        fn.simpleName = simpleName;
        fn.resIdName = resId;
        fn.textPreview = truncatePreview(textPreview);
        fn.contentDesc = truncatePreview(contentDesc);

        int idx = tree.addNode(fn);
        flagAcc.add((byte) packInteractionFlags(node));
        if (nodePkg != null && !nodePkg.equals(winPkg)) {
            nodePackageOverrides.put(idx, nodePkg);
        }

        if (depth < MAX_DEPTH) {
            int childCount = Math.max(0, node.getChildCount());
            for (int i = 0; i < childCount; i++) {
                if (tree.nodes.size() >= MAX_NODES) {
                    tree.truncated = true;
                    break;
                }
                NodeAdapter child = null;
                try {
                    child = node.getChild(i);
                    if (child != null) {
                        walkNode(
                                tree,
                                winIdx,
                                winPkg,
                                idx,
                                depth + 1,
                                child,
                                nextNodeId,
                                flagAcc,
                                nodePackageOverrides,
                                tmpBounds);
                    }
                } finally {
                    safeRecycle(child);
                }
            }
        }
        tree.finishNode(idx);
    }

    public static int packInteractionFlags(NodeAdapter node) {
        int f = 0;
        if (node.isClickable()) f |= FLAG_CLICKABLE;
        if (node.isLongClickable()) f |= FLAG_LONG_CLICKABLE;
        if (!node.isEnabled()) f |= FLAG_DISABLED;
        if (node.isSelected()) f |= FLAG_SELECTED;
        if (node.isFocusable()) f |= FLAG_FOCUSABLE;
        if (node.isChecked()) f |= FLAG_CHECKED;
        return f;
    }

    public static int mapWindowKind(
            int a11yWindowType,
            int left,
            int top,
            int right,
            int bottom,
            int screenW,
            int screenH
    ) {
        if (a11yWindowType == AccessibilityWindowInfo.TYPE_INPUT_METHOD) {
            return BinarySnapshotWriter.WIN_POPUP;
        }
        if (a11yWindowType == AccessibilityWindowInfo.TYPE_APPLICATION) {
            int w = Math.max(0, right - left);
            int h = Math.max(0, bottom - top);
            if (screenW > 0 && screenH > 0 && w > 0 && h > 0
                    && (w < (int) (screenW * 0.92f) || h < (int) (screenH * 0.72f))) {
                return BinarySnapshotWriter.WIN_DIALOG;
            }
            return BinarySnapshotWriter.WIN_ACTIVITY;
        }
        return BinarySnapshotWriter.WIN_OTHER;
    }

    public static String extractShortResId(String raw) {
        if (raw == null || raw.isEmpty()) return null;
        int slash = raw.lastIndexOf('/');
        return slash >= 0 && slash + 1 < raw.length() ? raw.substring(slash + 1) : raw;
    }

    public static String extractSimpleName(String className) {
        if (className == null || className.isEmpty()) return "View";
        int dot = className.lastIndexOf('.');
        return dot >= 0 && dot + 1 < className.length() ? className.substring(dot + 1) : className;
    }

    public static String bytesToHex(byte[] data) {
        if (data == null || data.length == 0) return "";
        final char[] hex = "0123456789abcdef".toCharArray();
        char[] out = new char[data.length * 2];
        for (int i = 0; i < data.length; i++) {
            int v = data[i] & 0xFF;
            out[i * 2] = hex[v >>> 4];
            out[i * 2 + 1] = hex[v & 0x0F];
        }
        return new String(out);
    }

    private static String charSeqToNonEmpty(CharSequence cs) {
        if (cs == null || cs.length() == 0) return null;
        return cs.toString();
    }

    private static String truncatePreview(String s) {
        if (s == null) return null;
        return s.length() <= 256 ? s : s.substring(0, 256);
    }

    private static void safeRecycle(NodeAdapter n) {
        if (n == null) return;
        try {
            n.recycle();
        } catch (Throwable ignored) {}
    }

    private static void safeRecycle(WindowAdapter w) {
        if (w == null) return;
        try {
            w.recycle();
        } catch (Throwable ignored) {}
    }

    public synchronized void disconnect() {
        autoSyncEnabled.set(false);
        pageChangeSink = null;
        debouncer.reset();
        uiAutoHandler.removeCallbacksAndMessages(null);
        UiAutomation auto = this.uiAutomation;
        this.uiAutomation = null;
        connected.set(false);
        if (auto != null) {
            try {
                auto.setOnAccessibilityEventListener(null);
            } catch (Throwable ignored) {}
            try {
                Method disc = UiAutomation.class.getDeclaredMethod("disconnect");
                disc.setAccessible(true);
                disc.invoke(auto);
            } catch (Throwable ignored) {}
        }
        try {
            uiAutoThread.quitSafely();
        } catch (Throwable ignored) {}
    }

    private static final class ByteAccumulator {
        private byte[] buf;
        private int len;

        ByteAccumulator(int cap) {
            this.buf = new byte[Math.max(16, cap)];
        }

        void add(byte b) {
            if (len == buf.length) {
                buf = java.util.Arrays.copyOf(buf, buf.length * 2);
            }
            buf[len++] = b;
        }

        byte[] toByteArray() {
            return java.util.Arrays.copyOf(buf, len);
        }
    }

    private static final class AndroidNodeAdapter implements NodeAdapter {
        private final AccessibilityNodeInfo inner;
        private final Rect rect = new Rect();

        AndroidNodeAdapter(AccessibilityNodeInfo inner) {
            this.inner = inner;
        }

        @Override public CharSequence getClassName() { return inner.getClassName(); }
        @Override public String getViewIdResourceName() { return inner.getViewIdResourceName(); }
        @Override public CharSequence getText() { return inner.getText(); }
        @Override public CharSequence getContentDescription() { return inner.getContentDescription(); }
        @Override public CharSequence getPackageName() { return inner.getPackageName(); }
        @Override public void getBoundsInScreen(int[] outLtrb) {
            inner.getBoundsInScreen(rect);
            outLtrb[0] = rect.left;
            outLtrb[1] = rect.top;
            outLtrb[2] = rect.right;
            outLtrb[3] = rect.bottom;
        }
        @Override public boolean isVisibleToUser() { return inner.isVisibleToUser(); }
        @Override public boolean isClickable() { return inner.isClickable(); }
        @Override public boolean isLongClickable() { return inner.isLongClickable(); }
        @Override public boolean isEnabled() { return inner.isEnabled(); }
        @Override public boolean isSelected() { return inner.isSelected(); }
        @Override public boolean isFocusable() { return inner.isFocusable(); }
        @Override public boolean isChecked() { return inner.isChecked(); }
        @Override public int getChildCount() { return inner.getChildCount(); }

        @Override
        public NodeAdapter getChild(int index) {
            AccessibilityNodeInfo c = inner.getChild(index);
            return c != null ? new AndroidNodeAdapter(c) : null;
        }

        @Override
        @SuppressWarnings("deprecation")
        public void recycle() {
            inner.recycle();
        }
    }

    private static final class AndroidWindowAdapter implements WindowAdapter {
        private final AccessibilityWindowInfo inner;
        private final Rect rect = new Rect();

        AndroidWindowAdapter(AccessibilityWindowInfo inner) {
            this.inner = inner;
        }

        @Override public int getId() { return inner.getId(); }
        @Override public int getType() { return inner.getType(); }
        @Override public int getLayer() { return inner.getLayer(); }
        @Override public CharSequence getTitle() { return inner.getTitle(); }
        @Override public void getBoundsInScreen(int[] outLtrb) {
            inner.getBoundsInScreen(rect);
            outLtrb[0] = rect.left;
            outLtrb[1] = rect.top;
            outLtrb[2] = rect.right;
            outLtrb[3] = rect.bottom;
        }

        @Override
        public NodeAdapter getRoot() {
            AccessibilityNodeInfo r = inner.getRoot();
            return r != null ? new AndroidNodeAdapter(r) : null;
        }

        @Override
        @SuppressWarnings("deprecation")
        public void recycle() {
            inner.recycle();
        }
    }

    private static final class SingleRootWindowAdapter implements WindowAdapter {
        private final AccessibilityNodeInfo root;
        private final String title;
        private final int screenW;
        private final int screenH;

        SingleRootWindowAdapter(AccessibilityNodeInfo root, String title, int screenW, int screenH) {
            this.root = root;
            this.title = title;
            this.screenW = screenW;
            this.screenH = screenH;
        }

        @Override public int getId() { return 1; }
        @Override public int getType() { return AccessibilityWindowInfo.TYPE_APPLICATION; }
        @Override public int getLayer() { return 0; }
        @Override public CharSequence getTitle() { return title; }
        @Override public void getBoundsInScreen(int[] outLtrb) {
            outLtrb[0] = 0;
            outLtrb[1] = 0;
            outLtrb[2] = screenW;
            outLtrb[3] = screenH;
        }
        @Override public NodeAdapter getRoot() { return new AndroidNodeAdapter(root); }
        @Override public void recycle() {}
    }
}
