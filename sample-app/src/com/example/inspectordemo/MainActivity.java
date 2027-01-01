package com.example.inspectordemo;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.graphics.Color;
import android.os.Bundle;
import android.util.TypedValue;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;
import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.atomic.AtomicInteger;

public class MainActivity extends Activity {
    private int presetIndex = 0;
    private final AtomicInteger batchCounter = new AtomicInteger(0);
    private static final String[] PRESETS = {
        "Apply Grid Preset",
        "Compact 4dp Active",
        "Relaxed 8dp Active"
    };

    private volatile ServerSocket demoServer;
    private volatile int demoPort = -1;
    private AlertDialog activeDialog;
    private TextView badgeLive;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setStatusBarColor(Color.parseColor("#0B1220"));
        getWindow().setNavigationBarColor(Color.parseColor("#0B1220"));
        setContentView(R.layout.activity_main);

        badgeLive = findViewById(R.id.badge_live);
        startDemoServerAndSeedTraffic();

        MetricCardView componentsCard = findViewById(R.id.metric_components);
        componentsCard.bind("UI Components", "24", "All aligned to 4dp");

        MetricCardView coverageCard = findViewById(R.id.metric_coverage);
        coverageCard.bind("Token Coverage", "98%", "+4% this sprint");

        final TextView primaryBtn = findViewById(R.id.btn_primary_action);
        primaryBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                presetIndex = (presetIndex + 1) % PRESETS.length;
                primaryBtn.setText(PRESETS[presetIndex]);
                fireDemoNetworkBatch(PRESETS[presetIndex]);
            }
        });

        View fireNetBtn = findViewById(R.id.btn_fire_network);
        fireNetBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                fireDemoNetworkBatch(PRESETS[presetIndex]);
            }
        });

        View dialogBtn = findViewById(R.id.btn_open_dialog);
        dialogBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                showPreviewDialog();
            }
        });

        populateScrollableTokenFeed();
        handleTriggerIntent(getIntent());
    }

    private void populateScrollableTokenFeed() {
        LinearLayout feed = findViewById(R.id.token_feed_container);
        if (feed == null) return;
        float density = getResources().getDisplayMetrics().density;
        int padH = Math.round(14 * density);
        int padV = Math.round(12 * density);
        int gap = Math.round(8 * density);
        for (int i = 1; i <= 28; i++) {
            TextView row = new TextView(this);
            row.setBackgroundResource(R.drawable.bg_card);
            row.setPadding(padH, padV, padH, padV);
            row.setTextColor(Color.parseColor("#E2E8F0"));
            row.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f);
            row.setText("Token Spec #" + i + " · spacing=" + (i * 4) + "dp · radius=12dp");
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT
            );
            lp.topMargin = gap;
            feed.addView(row, lp);
        }
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handleTriggerIntent(intent);
    }

    private void handleTriggerIntent(Intent intent) {
        if (intent == null) {
            return;
        }
        if (intent.getBooleanExtra("fire_network", false)) {
            fireDemoNetworkBatch(PRESETS[presetIndex]);
        }
        if (intent.getBooleanExtra("open_dialog", false)) {
            showPreviewDialog();
        }
    }

    private void showPreviewDialog() {
        if (activeDialog != null && activeDialog.isShowing()) {
            activeDialog.dismiss();
        }
        activeDialog = new AlertDialog.Builder(MainActivity.this)
            .setTitle("Multi-Window Preview")
            .setMessage("This dialog demonstrates multi-window Z-order inspection.")
            .setPositiveButton("Close", null)
            .show();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        if (activeDialog != null && activeDialog.isShowing()) {
            activeDialog.dismiss();
        }
        activeDialog = null;
        ServerSocket srv = demoServer;
        demoServer = null;
        if (srv != null) {
            try {
                srv.close();
            } catch (IOException ignored) {
            }
        }
    }

    private void startDemoServerAndSeedTraffic() {
        Thread serverThread = new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    ServerSocket srv = new ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"));
                    demoServer = srv;
                    demoPort = srv.getLocalPort();
                    fireDemoNetworkBatch(PRESETS[0]);
                    while (!srv.isClosed()) {
                        final Socket client = srv.accept();
                        handleDemoHttp(client);
                    }
                } catch (IOException ignored) {
                }
            }
        }, "DemoHttpServer");
        serverThread.setDaemon(true);
        serverThread.start();
    }

    private void handleDemoHttp(Socket client) {
        try (Socket sock = client) {
            sock.setSoTimeout(3000);
            BufferedReader reader = new BufferedReader(
                new InputStreamReader(sock.getInputStream(), StandardCharsets.UTF_8)
            );
            String requestLine = reader.readLine();
            if (requestLine == null) {
                return;
            }
            int contentLength = 0;
            String header;
            while ((header = reader.readLine()) != null && !header.isEmpty()) {
                if (header.regionMatches(true, 0, "Content-Length:", 0, 15)) {
                    try {
                        contentLength = Integer.parseInt(header.substring(15).trim());
                    } catch (NumberFormatException ignored) {
                    }
                }
            }
            if (contentLength > 0) {
                char[] buf = new char[Math.min(contentLength, 4096)];
                int remaining = Math.min(contentLength, 4096);
                while (remaining > 0) {
                    int n = reader.read(buf, 0, remaining);
                    if (n <= 0) break;
                    remaining -= n;
                }
            }

            String statusLine = "HTTP/1.1 200 OK\r\n";
            String jsonBody;
            if (requestLine.contains("/diagnostics/error")) {
                statusLine = "HTTP/1.1 500 Internal Server Error\r\n";
                jsonBody = "{\"code\":\"5000\",\"error\":\"simulated diagnostics failure\",\"retryable\":true}";
            } else if (requestLine.contains("/presets/apply")) {
                jsonBody = "{\"code\":\"0000\",\"message\":\"ok\",\"data\":{\"applied\":true,\"gridStepDp\":4,\"tokensUpdated\":24,\"theme\":\"dark-liquid-glass\",\"snapshotId\":\"snap_2026_14\"}}";
            } else if (requestLine.contains("/workspace/tokens")) {
                jsonBody = "{\"code\":\"0000\",\"message\":\"ok\",\"data\":{\"workspace\":\"Aurora Studio\",\"sprint\":\"#14\",\"coveragePercent\":98,\"spacing\":{\"xs\":4,\"sm\":8,\"md\":16,\"lg\":24,\"xl\":32},\"typography\":{\"titleSp\":24,\"headingSp\":20,\"bodySp\":13,\"badgeSp\":11},\"components\":[{\"id\":\"hero_card\",\"type\":\"LinearLayout\",\"elevationDp\":6,\"status\":\"aligned\"},{\"id\":\"metric_components\",\"type\":\"MetricCardView\",\"count\":24,\"status\":\"aligned\"},{\"id\":\"metric_coverage\",\"type\":\"MetricCardView\",\"coverage\":\"98%\",\"status\":\"aligned\"}]}}";
            } else {
                jsonBody = "{\"code\":\"0000\",\"status\":\"healthy\",\"service\":\"aurora-demo-api\",\"version\":\"1.0.0\"}";
            }

            byte[] payload = jsonBody.getBytes(StandardCharsets.UTF_8);
            String respHeaders =
                statusLine
                + "Content-Type: application/json; charset=utf-8\r\n"
                + "X-Demo-Service: aurora-studio\r\n"
                + "X-Trace-Id: demo-trace-0014\r\n"
                + "Content-Length: " + payload.length + "\r\n"
                + "Connection: close\r\n\r\n";
            OutputStream out = sock.getOutputStream();
            out.write(respHeaders.getBytes(StandardCharsets.UTF_8));
            out.write(payload);
            out.flush();
        } catch (IOException ignored) {
        }
    }

    private void fireDemoNetworkBatch(final String presetLabel) {
        Thread clientThread = new Thread(new Runnable() {
            @Override
            public void run() {
                int port = demoPort;
                for (int i = 0; i < 40 && port <= 0; i++) {
                    try {
                        Thread.sleep(25);
                    } catch (InterruptedException ignored) {
                        return;
                    }
                    port = demoPort;
                }
                if (port <= 0) {
                    return;
                }
                final int seq = batchCounter.incrementAndGet();
                sendDemoRequest("GET", "http://127.0.0.1:" + port + "/api/v2/health/status?seq=" + seq, null);
                sendDemoRequest(
                    "POST",
                    "http://127.0.0.1:" + port + "/api/v2/presets/apply",
                    "{\"preset\":\"" + presetLabel + "\",\"gridStepDp\":4,\"livePreview\":true,\"seq\":" + seq + "}"
                );
                sendDemoRequest(
                    "GET",
                    "http://127.0.0.1:" + port + "/api/v2/workspace/tokens?theme=dark&sprint=14&seq=" + seq,
                    null
                );
                sendDemoRequest(
                    "GET",
                    "http://127.0.0.1:" + port + "/api/v2/diagnostics/error?seq=" + seq,
                    null
                );
                runOnUiThread(new Runnable() {
                    @Override
                    public void run() {
                        if (badgeLive != null) {
                            badgeLive.setText("● LIVE · #" + seq);
                        }
                    }
                });
            }
        }, "DemoHttpClient");
        clientThread.setDaemon(true);
        clientThread.start();
    }

    private void sendDemoRequest(String method, String urlStr, String jsonBody) {
        HttpURLConnection conn = null;
        try {
            conn = (HttpURLConnection) new URL(urlStr).openConnection();
            conn.setRequestMethod(method);
            conn.setConnectTimeout(2000);
            conn.setReadTimeout(2000);
            conn.setRequestProperty("Accept", "application/json");
            conn.setRequestProperty("X-Demo-App", "AuroraStudio/1.0.0");
            conn.setRequestProperty("X-Platform", "Android");
            if (jsonBody != null) {
                conn.setDoOutput(true);
                conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
                byte[] bodyBytes = jsonBody.getBytes(StandardCharsets.UTF_8);
                try (OutputStream os = conn.getOutputStream()) {
                    os.write(bodyBytes);
                }
            }
            InputStream is = conn.getResponseCode() >= 400 ? conn.getErrorStream() : conn.getInputStream();
            if (is != null) {
                byte[] buf = new byte[1024];
                while (is.read(buf) != -1) {
                    // Drain response so the probe observes full body completion.
                }
                is.close();
            }
        } catch (IOException ignored) {
        } finally {
            if (conn != null) {
                conn.disconnect();
            }
        }
    }
}
