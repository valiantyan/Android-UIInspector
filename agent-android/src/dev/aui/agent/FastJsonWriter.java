package dev.aui.agent;

import org.json.JSONArray;
import org.json.JSONObject;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Iterator;

/**
 * Direct UTF-8 JSON writer backed by {@link WindowCollector.ExposedBaos}.
 * Eliminates OutputStreamWriter / CharsetEncoderICU / NativeConverter.encode JNI overhead
 * on Android's main thread during snapshot serialization.
 */
public final class FastJsonWriter {
    private static final int INITIAL_DEPTH = 128;
    private static final byte[] HEX = "0123456789abcdef".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] NULL_BYTES = "null".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] TRUE_BYTES = "true".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] FALSE_BYTES = "false".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] ZERO_BYTES = "0".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] LONG_MIN_BYTES = "-9223372036854775808".getBytes(StandardCharsets.US_ASCII);
    private static final byte[] ELLIPSIS_BYTES = "\u2026".getBytes(StandardCharsets.UTF_8);

    private final WindowCollector.ExposedBaos out;
    private boolean[] needsComma = new boolean[INITIAL_DEPTH];
    private int depth = 0;
    private boolean expectValue = false;
    private final char[] numChars = new char[32];

    public FastJsonWriter(WindowCollector.ExposedBaos out) {
        this.out = out;
    }

    public static byte[] keyBytes(String name) {
        return ("\"" + name + "\":").getBytes(StandardCharsets.UTF_8);
    }

    private void ensureDepthCapacity(int targetDepth) {
        if (targetDepth >= needsComma.length) {
            needsComma = Arrays.copyOf(needsComma, Math.max(needsComma.length * 2, targetDepth + 1));
        }
    }

    private void beforeElement() {
        if (expectValue) {
            expectValue = false;
            return;
        }
        if (depth > 0) {
            if (needsComma[depth - 1]) {
                out.write(',');
            } else {
                needsComma[depth - 1] = true;
            }
        }
    }

    private void beforeKey() {
        if (depth > 0) {
            if (needsComma[depth - 1]) {
                out.write(',');
            } else {
                needsComma[depth - 1] = true;
            }
        }
    }

    public FastJsonWriter beginObject() {
        beforeElement();
        out.write('{');
        ensureDepthCapacity(depth);
        needsComma[depth] = false;
        depth++;
        return this;
    }

    public FastJsonWriter endObject() {
        if (depth > 0) depth--;
        expectValue = false;
        out.write('}');
        return this;
    }

    public FastJsonWriter beginArray() {
        beforeElement();
        out.write('[');
        ensureDepthCapacity(depth);
        needsComma[depth] = false;
        depth++;
        return this;
    }

    public FastJsonWriter endArray() {
        if (depth > 0) depth--;
        expectValue = false;
        out.write(']');
        return this;
    }

    /** Writes a pre-encoded `"key":` ASCII/UTF-8 byte sequence. */
    public FastJsonWriter key(byte[] preEncodedKeyColon) {
        beforeKey();
        out.write(preEncodedKeyColon, 0, preEncodedKeyColon.length);
        expectValue = true;
        return this;
    }

    public FastJsonWriter key(String name) {
        beforeKey();
        writeCharSequenceRaw(name, name.length(), false);
        out.write(':');
        expectValue = true;
        return this;
    }

    public FastJsonWriter value(String s) {
        beforeElement();
        if (s == null) {
            out.write(NULL_BYTES, 0, NULL_BYTES.length);
        } else {
            writeCharSequenceRaw(s, s.length(), false);
        }
        return this;
    }

    /**
     * Streams up to {@code maxChars} characters directly from a {@link CharSequence} via {@code charAt}
     * without allocating intermediate {@code toString()}/{@code substring()} copies.
     */
    public FastJsonWriter valueTruncated(CharSequence s, int maxChars) {
        beforeElement();
        if (s == null) {
            out.write(NULL_BYTES, 0, NULL_BYTES.length);
            return this;
        }
        int total = s.length();
        boolean truncated = total > maxChars;
        int limit = truncated ? maxChars : total;
        // Avoid splitting a surrogate pair right on the truncation boundary
        if (truncated && limit > 0 && Character.isHighSurrogate(s.charAt(limit - 1))) {
            limit--;
        }
        writeCharSequenceRaw(s, limit, truncated);
        return this;
    }

    public FastJsonWriter value(boolean b) {
        beforeElement();
        byte[] src = b ? TRUE_BYTES : FALSE_BYTES;
        out.write(src, 0, src.length);
        return this;
    }

    public FastJsonWriter value(int v) {
        return value((long) v);
    }

    public FastJsonWriter value(long v) {
        beforeElement();
        writeLongRaw(v);
        return this;
    }

    public FastJsonWriter value(float v) {
        beforeElement();
        if (!Float.isFinite(v)) {
            out.write(ZERO_BYTES, 0, ZERO_BYTES.length);
            return this;
        }
        writeAsciiStringRaw(Float.toString(v));
        return this;
    }

    public FastJsonWriter value(double v) {
        beforeElement();
        if (!Double.isFinite(v)) {
            out.write(ZERO_BYTES, 0, ZERO_BYTES.length);
            return this;
        }
        writeAsciiStringRaw(Double.toString(v));
        return this;
    }

    public FastJsonWriter nullValue() {
        beforeElement();
        out.write(NULL_BYTES, 0, NULL_BYTES.length);
        return this;
    }

    public FastJsonWriter writeRawBytes(byte[] utf8, int off, int len) {
        beforeElement();
        if (len > 0) {
            out.write(utf8, off, len);
        }
        return this;
    }

    public FastJsonWriter writeJsonArray(JSONArray arr) {
        beginArray();
        if (arr != null) {
            int n = arr.length();
            for (int i = 0; i < n; i++) {
                writeJsonValue(arr.opt(i));
            }
        }
        endArray();
        return this;
    }

    public FastJsonWriter writeJsonObject(JSONObject obj) {
        beginObject();
        if (obj != null) {
            Iterator<String> keys = obj.keys();
            while (keys.hasNext()) {
                String k = keys.next();
                key(k);
                writeJsonValue(obj.opt(k));
            }
        }
        endObject();
        return this;
    }

    private void writeJsonValue(Object v) {
        if (v == null || v == JSONObject.NULL) {
            nullValue();
        } else if (v instanceof Boolean) {
            value((Boolean) v);
        } else if (v instanceof Integer || v instanceof Long || v instanceof Short || v instanceof Byte) {
            value(((Number) v).longValue());
        } else if (v instanceof Float) {
            value((Float) v);
        } else if (v instanceof Double) {
            value((Double) v);
        } else if (v instanceof Number) {
            value(((Number) v).doubleValue());
        } else if (v instanceof String) {
            value((String) v);
        } else if (v instanceof JSONObject) {
            writeJsonObject((JSONObject) v);
        } else if (v instanceof JSONArray) {
            writeJsonArray((JSONArray) v);
        } else {
            value(String.valueOf(v));
        }
    }

    private void writeAsciiStringRaw(String s) {
        int len = s.length();
        for (int i = 0; i < len; i++) {
            out.write(s.charAt(i));
        }
    }

    private void writeLongRaw(long v) {
        if (v == 0L) {
            out.write('0');
            return;
        }
        if (v == Long.MIN_VALUE) {
            out.write(LONG_MIN_BYTES, 0, LONG_MIN_BYTES.length);
            return;
        }
        boolean neg = v < 0L;
        if (neg) {
            out.write('-');
            v = -v;
        }
        int pos = numChars.length;
        while (v > 0L) {
            long q = v / 10L;
            numChars[--pos] = (char) ('0' + (v - q * 10L));
            v = q;
        }
        for (int i = pos; i < numChars.length; i++) {
            out.write(numChars[i]);
        }
    }

    private void writeCharSequenceRaw(CharSequence s, int len, boolean appendEllipsis) {
        out.write('"');
        for (int i = 0; i < len; i++) {
            char c = s.charAt(i);
            if (c >= 0x20 && c < 0x80) {
                if (c == '"' || c == '\\') {
                    out.write('\\');
                }
                out.write(c);
            } else if (c < 0x20) {
                switch (c) {
                    case '\b':
                        out.write('\\');
                        out.write('b');
                        break;
                    case '\f':
                        out.write('\\');
                        out.write('f');
                        break;
                    case '\n':
                        out.write('\\');
                        out.write('n');
                        break;
                    case '\r':
                        out.write('\\');
                        out.write('r');
                        break;
                    case '\t':
                        out.write('\\');
                        out.write('t');
                        break;
                    default:
                        out.write('\\');
                        out.write('u');
                        out.write('0');
                        out.write('0');
                        out.write(HEX[(c >>> 4) & 0xF]);
                        out.write(HEX[c & 0xF]);
                        break;
                }
            } else if (c < 0x800) {
                out.write(0xC0 | (c >>> 6));
                out.write(0x80 | (c & 0x3F));
            } else if (c >= 0xD800 && c <= 0xDBFF) {
                if (i + 1 < len) {
                    char low = s.charAt(i + 1);
                    if (low >= 0xDC00 && low <= 0xDFFF) {
                        i++;
                        int cp = 0x10000 + (((c - 0xD800) << 10) | (low - 0xDC00));
                        out.write(0xF0 | (cp >>> 18));
                        out.write(0x80 | ((cp >>> 12) & 0x3F));
                        out.write(0x80 | ((cp >>> 6) & 0x3F));
                        out.write(0x80 | (cp & 0x3F));
                        continue;
                    }
                }
                // Unpaired high surrogate -> U+FFFD
                out.write(0xEF);
                out.write(0xBF);
                out.write(0xBD);
            } else if (c >= 0xDC00 && c <= 0xDFFF) {
                // Unpaired low surrogate -> U+FFFD
                out.write(0xEF);
                out.write(0xBF);
                out.write(0xBD);
            } else {
                out.write(0xE0 | (c >>> 12));
                out.write(0x80 | ((c >>> 6) & 0x3F));
                out.write(0x80 | (c & 0x3F));
            }
        }
        if (appendEllipsis) {
            out.write(ELLIPSIS_BYTES, 0, ELLIPSIS_BYTES.length);
        }
        out.write('"');
    }
}
