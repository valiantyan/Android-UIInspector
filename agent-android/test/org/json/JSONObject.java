package org.json;

import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.Map;

/** Host-JVM test-only shim for Android's org.json.JSONObject (never packaged in aui_agent.dex). */
public class JSONObject {
    public static final Object NULL = new Object() {
        @Override
        public String toString() {
            return "null";
        }
    };

    private final LinkedHashMap<String, Object> entries = new LinkedHashMap<>();

    public JSONObject() {}

    public JSONObject put(String name, boolean value) throws JSONException {
        return put(name, Boolean.valueOf(value));
    }

    public JSONObject put(String name, int value) throws JSONException {
        return put(name, Integer.valueOf(value));
    }

    public JSONObject put(String name, long value) throws JSONException {
        return put(name, Long.valueOf(value));
    }

    public JSONObject put(String name, double value) throws JSONException {
        if (Double.isNaN(value) || Double.isInfinite(value)) {
            throw new JSONException("Forbidden numeric value: " + value);
        }
        return put(name, Double.valueOf(value));
    }

    public JSONObject put(String name, Object value) throws JSONException {
        if (name == null) {
            throw new JSONException("Null key");
        }
        if (value == null) {
            entries.remove(name);
        } else {
            entries.put(name, value);
        }
        return this;
    }

    public Object opt(String name) {
        return name == null ? null : entries.get(name);
    }

    public boolean has(String name) {
        return name != null && entries.containsKey(name);
    }

    public JSONObject optJSONObject(String name) {
        Object v = opt(name);
        return (v instanceof JSONObject) ? (JSONObject) v : null;
    }

    public int optInt(String name) {
        Object v = opt(name);
        return (v instanceof Number) ? ((Number) v).intValue() : 0;
    }

    public double optDouble(String name) {
        Object v = opt(name);
        return (v instanceof Number) ? ((Number) v).doubleValue() : Double.NaN;
    }

    public String optString(String name) {
        return optString(name, "");
    }

    public String optString(String name, String fallback) {
        Object v = opt(name);
        if (v == null || v == NULL) {
            return fallback;
        }
        return String.valueOf(v);
    }

    public boolean optBoolean(String name) {
        return optBoolean(name, false);
    }

    public boolean optBoolean(String name, boolean fallback) {
        Object v = opt(name);
        if (v instanceof Boolean) {
            return (Boolean) v;
        }
        return fallback;
    }

    public Iterator<String> keys() {
        return entries.keySet().iterator();
    }

    public int length() {
        return entries.size();
    }

    @Override
    public String toString() {
        StringBuilder sb = new StringBuilder();
        writeTo(sb);
        return sb.toString();
    }

    void writeTo(StringBuilder sb) {
        sb.append('{');
        boolean first = true;
        for (Map.Entry<String, Object> e : entries.entrySet()) {
            if (!first) {
                sb.append(',');
            } else {
                first = false;
            }
            appendQuotedString(sb, e.getKey());
            sb.append(':');
            appendValue(sb, e.getValue());
        }
        sb.append('}');
    }

    static void appendValue(StringBuilder sb, Object value) {
        if (value == null || value == NULL) {
            sb.append("null");
        } else if (value instanceof JSONObject) {
            ((JSONObject) value).writeTo(sb);
        } else if (value instanceof JSONArray) {
            ((JSONArray) value).writeTo(sb);
        } else if (value instanceof Boolean || value instanceof Number) {
            sb.append(value);
        } else {
            appendQuotedString(sb, String.valueOf(value));
        }
    }

    static void appendQuotedString(StringBuilder sb, String s) {
        sb.append('"');
        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"':
                    sb.append("\\\"");
                    break;
                case '\\':
                    sb.append("\\\\");
                    break;
                case '\b':
                    sb.append("\\b");
                    break;
                case '\f':
                    sb.append("\\f");
                    break;
                case '\n':
                    sb.append("\\n");
                    break;
                case '\r':
                    sb.append("\\r");
                    break;
                case '\t':
                    sb.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        sb.append(String.format("\\u%04x", (int) c));
                    } else {
                        sb.append(c);
                    }
                    break;
            }
        }
        sb.append('"');
    }
}
