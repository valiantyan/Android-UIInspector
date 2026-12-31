package dev.aui.agent;

import com.sun.management.ThreadMXBean;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PipedInputStream;
import java.io.PipedOutputStream;
import java.lang.management.ManagementFactory;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Host-JVM performance & allocation gate benchmark for WP-13:
 * 1. Verifies 2 MiB ASCII JSON and 2 MiB CJK JSON through StreamingNetworkTee + MSG_NET_EVENT_BIN
 *    incur total cumulative thread allocation <= 3 MiB (measured via ThreadMXBean.getThreadAllocatedBytes).
 * 2. Verifies 50 MiB unknown-length upload through BoundedCountingSink allocates <= 3 MiB.
 * 3. Verifies disconnect 0-alloc passthrough allocates 0 bytes when disconnected.
 * 4. Verifies 100 req/s concurrent network traffic + 13.6 MB/s throttled loopback keeps Ping P99 < 15 ms.
 */
public final class NetworkPerfBench {
    private static final long THREE_MIB = 3L * 1024L * 1024L;
    private static final double USB_13_6_MBPS = 13.6 * 1024.0 * 1024.0;

    private NetworkPerfBench() {}

    /** Minimal okio.Buffer simulation matching Okio 1/2/3 copyTo(OutputStream, long, long) + size(). */
    public static final class FakeOkioBuffer {
        private byte[] buf = new byte[64 * 1024];
        private int len = 0;

        public long size() {
            return len;
        }

        public void writeBytes(byte[] src, int off, int count) {
            if (len + count > buf.length) {
                buf = Arrays.copyOf(buf, Math.max(buf.length * 2, len + count));
            }
            System.arraycopy(src, off, buf, len, count);
            len += count;
        }

        public void copyTo(OutputStream out, long offset, long byteCount) throws IOException {
            out.write(buf, (int) offset, (int) byteCount);
        }

        public void clear() {
            len = 0;
        }
    }

    public interface FakeOkioSource {
        long read(FakeOkioBuffer sink, long byteCount) throws IOException;
        Object timeout();
        void close() throws IOException;
    }

    private static final class ByteArrayFakeSource implements FakeOkioSource {
        private final byte[] data;
        private int pos = 0;

        ByteArrayFakeSource(byte[] data) {
            this.data = data;
        }

        @Override
        public long read(FakeOkioBuffer sink, long byteCount) {
            if (pos >= data.length) return -1L;
            int n = (int) Math.min(byteCount, data.length - pos);
            sink.writeBytes(data, pos, n);
            pos += n;
            return n;
        }

        @Override
        public Object timeout() {
            return null;
        }

        @Override
        public void close() {}
    }

    /** Null sink counting transmitted bytes without retaining them in heap. */
    private static final class CountingNullOutputStream extends OutputStream {
        long bytesWritten = 0L;

        @Override public void write(int b) { bytesWritten++; }
        @Override public void write(byte[] b, int off, int len) { bytesWritten += len; }
    }

    /** Token-bucket throttled OutputStream simulating real 13.6 MB/s USB 2.0 ADB bandwidth. */
    private static final class TokenBucketOutputStream extends OutputStream {
        private final OutputStream delegate;
        private final double bytesPerNs;
        private final long startNs;
        private long sentBytes = 0L;

        TokenBucketOutputStream(OutputStream delegate, double bytesPerSec) {
            this.delegate = delegate;
            this.bytesPerNs = bytesPerSec / 1_000_000_000.0;
            this.startNs = System.nanoTime();
        }

        private void throttle(int len) {
            sentBytes += len;
            long expectedNs = (long) (sentBytes / bytesPerNs);
            long elapsedNs = System.nanoTime() - startNs;
            long sleepNs = expectedNs - elapsedNs;
            if (sleepNs > 500_000L) {
                try {
                    Thread.sleep(sleepNs / 1_000_000L, (int) (sleepNs % 1_000_000L));
                } catch (InterruptedException ignored) {}
            }
        }

        @Override
        public synchronized void write(int b) throws IOException {
            delegate.write(b);
            throttle(1);
        }

        @Override
        public synchronized void write(byte[] b, int off, int len) throws IOException {
            delegate.write(b, off, len);
            throttle(len);
        }

        @Override
        public synchronized void flush() throws IOException {
            delegate.flush();
        }

        @Override
        public synchronized void close() throws IOException {
            delegate.close();
        }
    }

    private static byte[] build2MiBAsciiJson() {
        int target = 2 * 1024 * 1024;
        ByteArrayOutputStream baos = new ByteArrayOutputStream(target + 128);
        byte[] prefix = "{\"items\":[".getBytes(StandardCharsets.UTF_8);
        byte[] item = "{\"id\":1024,\"status\":\"ok\",\"path\":\"/api/v2/items\",\"tag\":\"alpha\"}".getBytes(StandardCharsets.UTF_8);
        baos.write(prefix, 0, prefix.length);
        boolean first = true;
        while (baos.size() + item.length + 4 < target) {
            if (!first) baos.write(',');
            first = false;
            baos.write(item, 0, item.length);
        }
        baos.write(']');
        baos.write('}');
        return baos.toByteArray();
    }

    private static byte[] build2MiBCjkJson() {
        int target = 2 * 1024 * 1024;
        ByteArrayOutputStream baos = new ByteArrayOutputStream(target + 128);
        byte[] prefix = "{\"items\":[".getBytes(StandardCharsets.UTF_8);
        byte[] item = "{\"标题\":\"零拷贝流式抓包性能基准测试\",\"内容\":\"中文字符三字节编码无二次转义\"}".getBytes(StandardCharsets.UTF_8);
        baos.write(prefix, 0, prefix.length);
        boolean first = true;
        while (baos.size() + item.length + 4 < target) {
            if (!first) baos.write(',');
            first = false;
            baos.write(item, 0, item.length);
        }
        baos.write(']');
        baos.write('}');
        return baos.toByteArray();
    }

    private static long measureStreamingTeeAndBinaryFrame(
            ThreadMXBean mxBean,
            String label,
            byte[] payload
    ) throws Exception {
        StreamingNetworkTee.clearPool();
        NetworkCaptureManager.onClientConnected();
        NetworkCaptureManager.setCapturing(true);
        ProbeCircuitBreaker.reset();

        List<String[]> headers = Collections.singletonList(new String[]{"Content-Type", "application/json"});
        // Pre-warm reflection cache & classes outside measurement (steady-state JIT)
        FakeOkioBuffer warmBuf = new FakeOkioBuffer();
        AtomicReference<StreamingNetworkTee.RawBody> warmOut = new AtomicReference<>();
        FakeOkioSource warmTee = (FakeOkioSource) StreamingNetworkTee.createProxySourceTee(
                new ByteArrayFakeSource("{\"warm\":1}".getBytes(StandardCharsets.UTF_8)),
                FakeOkioSource.class,
                FakeOkioBuffer.class,
                NetworkPerfBench.class.getClassLoader(),
                10L,
                "application/json",
                null,
                warmOut::set);
        while (warmTee.read(warmBuf, 32 * 1024) != -1L) {
            warmBuf.clear();
        }
        warmTee.close();
        StreamingNetworkTee.clearPool();

        FakeOkioBuffer readBuf = new FakeOkioBuffer();
        CountingNullOutputStream wireOut = new CountingNullOutputStream();
        AtomicReference<StreamingNetworkTee.RawBody> capturedRef = new AtomicReference<>();

        long tid = Thread.currentThread().getId();
        long allocBefore = mxBean.getThreadAllocatedBytes(tid);

        FakeOkioSource tee = (FakeOkioSource) StreamingNetworkTee.createProxySourceTee(
                new ByteArrayFakeSource(payload),
                FakeOkioSource.class,
                FakeOkioBuffer.class,
                NetworkPerfBench.class.getClassLoader(),
                payload.length,
                "application/json; charset=utf-8",
                null,
                capturedRef::set);
        while (tee.read(readBuf, 32 * 1024) != -1L) {
            readBuf.clear();
        }
        tee.close();

        StreamingNetworkTee.RawBody rawBody = capturedRef.get();
        if (rawBody == null || rawBody.utf8Chunks == null || rawBody.utf8Chunks.length() != payload.length) {
            throw new AssertionError(label + ": captured length mismatch");
        }
        byte[] meta = BinaryNetFrame.encodeMetaJson(
                9001L, 1_700_000_000_000L, 12L, "Completed", "OkHttp",
                "GET", "https://bench.local/api/v2/big",
                headers, OkHttpHook.HEADER_STAGE_WIRE,
                null, null, 200, "OK", headers,
                rawBody, "application/json", null, false);
        BinaryNetFrame.RecordData rec = new BinaryNetFrame.RecordData(9001L, meta, null, rawBody.utf8Chunks, false);
        BinaryNetFrame.writeEventFrameDirect(wireOut, 0, rec, false);

        long allocAfter = mxBean.getThreadAllocatedBytes(tid);
        long allocated = Math.max(0L, allocAfter - allocBefore);

        if (wireOut.bytesWritten < payload.length + meta.length) {
            throw new AssertionError(label + ": wire output too small: " + wireOut.bytesWritten);
        }
        System.out.printf(
                "[WP-13 NetworkPerfBench] %s: payload=%d B (%.2f MiB), total_alloc=%d B (%.2f MiB), wire=%d B%n",
                label, payload.length, payload.length / (1024.0 * 1024.0),
                allocated, allocated / (1024.0 * 1024.0), wireOut.bytesWritten);
        if (allocated > THREE_MIB) {
            throw new AssertionError(label + " allocation " + allocated + " exceeded 3 MiB limit (" + THREE_MIB + ")");
        }
        return allocated;
    }

    private static void bench50MiBUnknownLengthUpload(ThreadMXBean mxBean) {
        StreamingNetworkTee.clearPool();
        byte[] chunk = new byte[32 * 1024];
        Arrays.fill(chunk, (byte) 'a');
        long totalToWrite = 50L * 1024L * 1024L;

        long tid = Thread.currentThread().getId();
        long allocBefore = mxBean.getThreadAllocatedBytes(tid);

        StreamingNetworkTee.BoundedCountingSink sink =
                new StreamingNetworkTee.BoundedCountingSink(NetworkCaptureManager.MAX_TEXT_BODY_BYTES);
        long written = 0L;
        while (written < totalToWrite) {
            int n = (int) Math.min(chunk.length, totalToWrite - written);
            sink.write(chunk, 0, n);
            written += n;
        }

        long allocAfter = mxBean.getThreadAllocatedBytes(tid);
        long allocated = Math.max(0L, allocAfter - allocBefore);

        if (sink.totalWritten() != totalToWrite || !sink.isTruncated()
                || sink.capturedChunks().length() != NetworkCaptureManager.MAX_TEXT_BODY_BYTES) {
            throw new AssertionError("BoundedCountingSink invariant failed: written="
                    + sink.totalWritten() + ", captured=" + sink.capturedChunks().length());
        }
        System.out.printf(
                "[WP-13 NetworkPerfBench] 50 MiB upload BoundedCountingSink: total_written=%d B, captured=%d B, total_alloc=%.2f MiB%n",
                sink.totalWritten(), sink.capturedChunks().length(), allocated / (1024.0 * 1024.0));
        if (allocated > THREE_MIB) {
            throw new AssertionError("50 MiB upload allocation exceeded 3 MiB: " + allocated);
        }
    }

    private static void benchDisconnectZeroAllocPassthrough(ThreadMXBean mxBean) {
        NetworkCaptureManager.onClientDisconnected();
        try {
            if (NetworkCaptureManager.isCapturing()) {
                throw new AssertionError("Expected isCapturing() == false when disconnected");
            }
            // Warm up loop
            for (int i = 0; i < 200; i++) {
                if (NetworkCaptureManager.isCapturing()) throw new AssertionError("unexpected");
            }
            long tid = Thread.currentThread().getId();
            long before = mxBean.getThreadAllocatedBytes(tid);
            int passed = 0;
            for (int i = 0; i < 1000; i++) {
                if (!NetworkCaptureManager.isCapturing()) {
                    passed++;
                }
            }
            long after = mxBean.getThreadAllocatedBytes(tid);
            long allocated = Math.max(0L, after - before);
            System.out.printf(
                    "[WP-13 NetworkPerfBench] Disconnect passthrough (1000x): passed=%d, alloc=%d B%n",
                    passed, allocated);
            if (passed != 1000 || allocated != 0L) {
                throw new AssertionError("Expected 0-alloc passthrough, got alloc=" + allocated);
            }
        } finally {
            NetworkCaptureManager.onClientConnected();
        }
    }

    private static void bench100ReqPerSecThrottledPingP99() throws Exception {
        PipedInputStream pipeIn = new PipedInputStream(256 * 1024);
        PipedOutputStream pipeOut = new PipedOutputStream(pipeIn);
        TokenBucketOutputStream throttledOut = new TokenBucketOutputStream(pipeOut, USB_13_6_MBPS);
        MuxTransport mux = new MuxTransport(throttledOut, "AuiBenchMuxWriter");

        final int totalPings = 40;
        final long[] pingStartNs = new long[totalPings + 1];
        final long[] pingRttNs = new long[totalPings];
        final AtomicInteger pongsSeen = new AtomicInteger(0);
        final CountDownLatch allPongs = new CountDownLatch(totalPings);
        final AtomicBoolean stopNet = new AtomicBoolean(false);
        final AtomicInteger netFramesSeen = new AtomicInteger(0);
        final AtomicInteger chunkFramesSeen = new AtomicInteger(0);

        // Prepare reusable records: 95% 4 KiB normal APIs + 5% 320 KiB deferred large bodies (> 256 KiB)
        byte[] smallBodyBytes = new byte[4 * 1024];
        Arrays.fill(smallBodyBytes, (byte) 'x');
        byte[] largeBodyBytes = new byte[320 * 1024];
        Arrays.fill(largeBodyBytes, (byte) 'z');
        List<String[]> hdrs = Collections.singletonList(new String[]{"Content-Type", "application/json"});
        StreamingNetworkTee.RawBody smallRaw = new StreamingNetworkTee.RawBody(
                StreamingNetworkTee.ChunkedBytes.wrapSingle(smallBodyBytes), smallBodyBytes.length, false, false);
        StreamingNetworkTee.RawBody largeRaw = new StreamingNetworkTee.RawBody(
                StreamingNetworkTee.ChunkedBytes.wrapSingle(largeBodyBytes), largeBodyBytes.length, false, false);
        byte[] smallMeta = BinaryNetFrame.encodeMetaJson(
                1L, 1_700_000_000_000L, 5L, "Completed", "OkHttp",
                "GET", "https://bench.local/api/v2/small", hdrs, OkHttpHook.HEADER_STAGE_WIRE,
                null, null, 200, "OK", hdrs, smallRaw, "application/json", null, false);
        byte[] largeMeta = BinaryNetFrame.encodeMetaJson(
                2L, 1_700_000_000_000L, 25L, "Completed", "OkHttp",
                "GET", "https://bench.local/api/v2/large", hdrs, OkHttpHook.HEADER_STAGE_WIRE,
                null, null, 200, "OK", hdrs, largeRaw, "application/json", null, false);

        Thread reader = new Thread(() -> {
            WireV2Codec.Reassembler reassembler = new WireV2Codec.Reassembler();
            try (DataInputStream dis = new DataInputStream(pipeIn)) {
                while (true) {
                    WireV2Codec.Frame frag = WireV2Codec.readV2Frame(dis);
                    if (frag == null) break;
                    WireV2Codec.Frame frame = reassembler.push(frag);
                    if (frame == null) continue;
                    if (frame.msgType == WireV2Codec.MSG_JSON_RESP && frame.reqId >= 1 && frame.reqId <= totalPings) {
                        long rtt = System.nanoTime() - pingStartNs[frame.reqId];
                        int idx = pongsSeen.getAndIncrement();
                        if (idx < totalPings) {
                            pingRttNs[idx] = rtt;
                        }
                        allPongs.countDown();
                    } else if (frame.msgType == WireV2Codec.MSG_NET_EVENT_BIN) {
                        netFramesSeen.incrementAndGet();
                    } else if (frame.msgType == WireV2Codec.MSG_NET_BODY_CHUNK_BIN) {
                        chunkFramesSeen.incrementAndGet();
                    }
                }
            } catch (IOException ignored) {}
        }, "AuiBenchReader");
        reader.setDaemon(true);
        reader.start();

        // 100 req/s concurrent network producer (10ms interval)
        Thread netProducer = new Thread(() -> {
            long seq = 0L;
            while (!stopNet.get()) {
                seq++;
                boolean isLarge = (seq % 10L) == 0L;
                BinaryNetFrame.RecordData rec = isLarge
                        ? new BinaryNetFrame.RecordData(seq, largeMeta, null, largeRaw.utf8Chunks, false)
                        : new BinaryNetFrame.RecordData(seq, smallMeta, null, smallRaw.utf8Chunks, false);
                WireV2Session.enqueueNetworkRecordEvent(mux, rec, true);
                try {
                    Thread.sleep(10);
                } catch (InterruptedException ignored) {
                    break;
                }
            }
        }, "AuiBenchNet100Rps");
        netProducer.setDaemon(true);
        netProducer.start();

        // Let traffic build up briefly, then fire Ping every 35ms (total ~1.4s = ~140 net reqs @ 100 req/s)
        Thread.sleep(50);
        byte[] pongBytes = "{\"msg\":\"Pong\",\"protocol_version\":2}".getBytes(StandardCharsets.UTF_8);
        for (int i = 1; i <= totalPings; i++) {
            pingStartNs[i] = System.nanoTime();
            mux.enqueueInteractive(0, WireV2Codec.MSG_JSON_RESP, i, pongBytes);
            Thread.sleep(35);
        }

        boolean finished = allPongs.await(5, TimeUnit.SECONDS);
        stopNet.set(true);
        netProducer.join(500);
        mux.closeAndJoin(500);
        pipeOut.close();
        reader.join(500);

        if (!finished || pongsSeen.get() < totalPings) {
            throw new AssertionError("Missing Ping replies: got " + pongsSeen.get() + "/" + totalPings);
        }
        List<Double> rttMs = new ArrayList<>(totalPings);
        for (int i = 0; i < totalPings; i++) {
            rttMs.add(pingRttNs[i] / 1_000_000.0);
        }
        Collections.sort(rttMs);
        double p50 = rttMs.get(rttMs.size() / 2);
        double p99 = rttMs.get(Math.min(rttMs.size() - 1, (int) Math.ceil(rttMs.size() * 0.99) - 1));
        double max = rttMs.get(rttMs.size() - 1);
        System.out.printf(
                "[WP-13 NetworkPerfBench] 100 req/s + 13.6 MB/s loopback: pings=%d, net_events=%d, body_chunks=%d, Ping p50=%.2f ms, p99=%.2f ms, max=%.2f ms%n",
                totalPings, netFramesSeen.get(), chunkFramesSeen.get(), p50, p99, max);
        if (netFramesSeen.get() < 50 || chunkFramesSeen.get() < 10) {
            throw new AssertionError("Insufficient concurrent traffic: events=" + netFramesSeen.get()
                    + ", chunks=" + chunkFramesSeen.get());
        }
        if (p99 >= 15.0) {
            throw new AssertionError(String.format("Ping P99 %.2f ms >= 15.0 ms SLO", p99));
        }
    }

    public static void main(String[] args) throws Exception {
        java.lang.management.ThreadMXBean rawBean = ManagementFactory.getThreadMXBean();
        if (!(rawBean instanceof ThreadMXBean)) {
            throw new AssertionError("com.sun.management.ThreadMXBean not available on this JVM");
        }
        ThreadMXBean mxBean = (ThreadMXBean) rawBean;
        if (!mxBean.isThreadAllocatedMemorySupported()) {
            throw new AssertionError("Thread allocated memory measurement unsupported");
        }
        mxBean.setThreadAllocatedMemoryEnabled(true);

        byte[] ascii2m = build2MiBAsciiJson();
        byte[] cjk2m = build2MiBCjkJson();

        measureStreamingTeeAndBinaryFrame(mxBean, "2 MiB ASCII JSON", ascii2m);
        measureStreamingTeeAndBinaryFrame(mxBean, "2 MiB CJK JSON", cjk2m);
        bench50MiBUnknownLengthUpload(mxBean);
        benchDisconnectZeroAllocPassthrough(mxBean);
        bench100ReqPerSecThrottledPingP99();
        System.out.println("NetworkPerfBench PASSED");
    }
}
