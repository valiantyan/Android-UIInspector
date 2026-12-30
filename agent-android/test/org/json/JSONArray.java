package org.json;

import java.util.ArrayList;
import java.util.List;

/** Host-JVM test-only shim for Android's org.json.JSONArray (never packaged in aui_agent.dex). */
public class JSONArray {
    private final List<Object> items = new ArrayList<>();

    public JSONArray() {}

    public JSONArray put(boolean value) {
        items.add(Boolean.valueOf(value));
        return this;
    }

    public JSONArray put(int value) {
        items.add(Integer.valueOf(value));
        return this;
    }

    public JSONArray put(long value) {
        items.add(Long.valueOf(value));
        return this;
    }

    public JSONArray put(double value) throws JSONException {
        if (Double.isNaN(value) || Double.isInfinite(value)) {
            throw new JSONException("Forbidden numeric value: " + value);
        }
        items.add(Double.valueOf(value));
        return this;
    }

    public JSONArray put(Object value) {
        items.add(value == null ? JSONObject.NULL : value);
        return this;
    }

    public int length() {
        return items.size();
    }

    public Object opt(int index) {
        if (index < 0 || index >= items.size()) {
            return null;
        }
        return items.get(index);
    }

    public JSONObject optJSONObject(int index) {
        Object v = opt(index);
        return (v instanceof JSONObject) ? (JSONObject) v : null;
    }

    @Override
    public String toString() {
        StringBuilder sb = new StringBuilder();
        writeTo(sb);
        return sb.toString();
    }

    void writeTo(StringBuilder sb) {
        sb.append('[');
        for (int i = 0; i < items.size(); i++) {
            if (i > 0) {
                sb.append(',');
            }
            JSONObject.appendValue(sb, items.get(i));
        }
        sb.append(']');
    }
}
