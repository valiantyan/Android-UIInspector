package org.json;

/** Host-JVM test-only shim for Android's org.json.JSONException (never packaged in aui_agent.dex). */
public class JSONException extends Exception {
    public JSONException(String message) {
        super(message);
    }

    public JSONException(Throwable cause) {
        super(cause);
    }
}
