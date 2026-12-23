package com.example.inspectordemo;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.Color;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public class MainActivity extends Activity {
    private int presetIndex = 0;
    private static final String[] PRESETS = {
        "Apply Grid Preset",
        "Compact 4dp Active",
        "Relaxed 8dp Active"
    };

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        getWindow().setStatusBarColor(Color.parseColor("#0B1220"));
        getWindow().setNavigationBarColor(Color.parseColor("#0B1220"));
        setContentView(R.layout.activity_main);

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
            }
        });

        View dialogBtn = findViewById(R.id.btn_open_dialog);
        dialogBtn.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                new AlertDialog.Builder(MainActivity.this)
                    .setTitle("Multi-Window Preview")
                    .setMessage("This dialog demonstrates multi-window Z-order inspection.")
                    .setPositiveButton("Close", null)
                    .show();
            }
        });
    }
}
