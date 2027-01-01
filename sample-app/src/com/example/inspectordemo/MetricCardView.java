package com.example.inspectordemo;

import android.content.Context;
import android.graphics.Color;
import android.graphics.Typeface;
import android.util.AttributeSet;
import android.util.TypedValue;
import android.widget.LinearLayout;
import android.widget.TextView;

/** Custom card view so hierarchy inspection showcases Custom View filtering, mutation & source jump. */
public class MetricCardView extends LinearLayout {
    private final TextView labelView;
    private final TextView valueView;
    private final TextView hintView;
    private String metricTag = "default";

    public MetricCardView(Context context) {
        this(context, null);
    }

    public MetricCardView(Context context, AttributeSet attrs) {
        super(context, attrs);
        setOrientation(VERTICAL);
        setBackgroundResource(R.drawable.bg_card);
        int pad = dp(14);
        setPadding(pad, pad, pad, pad);

        labelView = new TextView(context);
        labelView.setTextColor(Color.parseColor("#94A3B8"));
        labelView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        addView(labelView);

        valueView = new TextView(context);
        valueView.setTextColor(Color.parseColor("#F8FAFC"));
        valueView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 22);
        valueView.setTypeface(Typeface.DEFAULT_BOLD);
        LayoutParams vp = new LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        vp.topMargin = dp(4);
        addView(valueView, vp);

        hintView = new TextView(context);
        hintView.setTextColor(Color.parseColor("#38BDF8"));
        hintView.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        LayoutParams hp = new LayoutParams(LayoutParams.WRAP_CONTENT, LayoutParams.WRAP_CONTENT);
        hp.topMargin = dp(2);
        addView(hintView, hp);
    }

    public void bind(String label, String value, String hint) {
        labelView.setText(label);
        valueView.setText(value);
        hintView.setText(hint);
        metricTag = label + "=" + value;
        setContentDescription("MetricCard(" + metricTag + ")");
    }

    public String getMetricTag() {
        return metricTag;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }
}
