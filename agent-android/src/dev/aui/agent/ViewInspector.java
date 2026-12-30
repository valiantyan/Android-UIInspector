package dev.aui.agent;

import android.content.res.ColorStateList;
import android.content.res.Resources;
import android.graphics.Typeface;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.DrawableWrapper;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.util.DisplayMetrics;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

public final class ViewInspector {
    private static final int MAX_RES_CACHE = 4096;
    private static final int MAX_CLASS_META_CACHE = 2048;
    private static final String COMPOSE_VIEW_CLASS = "androidx.compose.ui.platform.AndroidComposeView";
    private static final char[] HEX_DIGITS = "0123456789ABCDEF".toCharArray();
    private static final ConcurrentHashMap<Class<?>, List<CustomPropPair>> CUSTOM_PROP_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Integer, String> RES_ENTRY_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Integer, String> LAYOUT_RES_CACHE = new ConcurrentHashMap<>();
    private static final ConcurrentHashMap<Class<?>, ClassMeta> CLASS_META_CACHE = new ConcurrentHashMap<>();

    public static final class ClassMeta {
        public final String className;
        public final String simpleName;
        public final boolean isCustom;
        public final boolean isComposeHost;

        ClassMeta(String className, String simpleName, boolean isCustom, boolean isComposeHost) {
            this.className = className;
            this.simpleName = simpleName;
            this.isCustom = isCustom;
            this.isComposeHost = isComposeHost;
        }
    }

    private static final class CustomPropPair {
        final String propName;
        final Method getter;
        final Class<?> retType;
        final boolean looksLikeColor;

        CustomPropPair(String propName, Method getter, Class<?> retType, boolean looksLikeColor) {
            this.propName = propName;
            this.getter = getter;
            this.retType = retType;
            this.looksLikeColor = looksLikeColor;
        }
    }

    private ViewInspector() {}

    /** Isolated API 29+ helper so Android 8.x ART never eagerly verifies getSourceLayoutResId(). */
    private static final class Api29Helper {
        static int getSourceLayoutResId(View view) {
            return view.getSourceLayoutResId();
        }
    }

    /** Isolated API 34+ helper for non-linear font scaling sp conversion. */
    private static final class Api34Helper {
        static float pxToSp(float px, DisplayMetrics dm) {
            return TypedValue.deriveDimension(TypedValue.COMPLEX_UNIT_SP, px, dm);
        }
    }

    public static boolean isFrameworkClassName(String name) {
        if (name == null) return true;
        return name.startsWith("android.")
                || name.startsWith("androidx.")
                || name.startsWith("com.android.")
                || name.startsWith("com.google.android.material.")
                || name.startsWith("java.")
                || name.startsWith("kotlin.")
                || name.startsWith("kotlinx.")
                || name.startsWith("com.airbnb.lottie.")
                || name.startsWith("com.bumptech.glide.")
                || name.startsWith("com.squareup.")
                || name.startsWith("coil.");
    }

    public static ClassMeta classMeta(Class<?> cls) {
        ClassMeta cached = CLASS_META_CACHE.get(cls);
        if (cached != null) return cached;
        String name = cls.getName();
        String simple = cls.getSimpleName();
        boolean custom = !isFrameworkClassName(name);
        boolean compose = false;
        Class<?> c = cls;
        while (c != null) {
            if (COMPOSE_VIEW_CLASS.equals(c.getName())) {
                compose = true;
                break;
            }
            c = c.getSuperclass();
        }
        ClassMeta meta = new ClassMeta(name, simple, custom, compose);
        if (CLASS_META_CACHE.size() >= MAX_CLASS_META_CACHE) {
            CLASS_META_CACHE.clear();
        }
        CLASS_META_CACHE.put(cls, meta);
        return meta;
    }

    public static boolean isFrameworkClass(Class<?> cls) {
        if (cls == null) return true;
        return !classMeta(cls).isCustom;
    }

    public static boolean isCustomView(View view) {
        return classMeta(view.getClass()).isCustom;
    }

    public static long mix(long h, long v) {
        h ^= v;
        return h * 1099511628211L;
    }

    public static String getResourceEntryName(View view) {
        int id = view.getId();
        if (id == View.NO_ID || id == 0) return null;
        String cached = RES_ENTRY_CACHE.get(id);
        if (cached != null) return cached.isEmpty() ? null : cached;
        String resolved;
        try {
            String entry = view.getResources().getResourceEntryName(id);
            String pkg = view.getResources().getResourcePackageName(id);
            resolved = "android".equals(pkg) ? ("android:" + entry) : entry;
        } catch (Resources.NotFoundException ignored) {
            resolved = String.format(Locale.US, "0x%08x", id);
        }
        if (RES_ENTRY_CACHE.size() >= MAX_RES_CACHE) {
            RES_ENTRY_CACHE.clear();
        }
        RES_ENTRY_CACHE.put(id, resolved);
        return resolved;
    }

    public static String getSourceLayoutResName(View view) {
        if (Build.VERSION.SDK_INT < 29) return null;
        try {
            int resId = Api29Helper.getSourceLayoutResId(view);
            if (resId == 0) return null;
            String cached = LAYOUT_RES_CACHE.get(resId);
            if (cached != null) return cached.isEmpty() ? null : cached;
            String resolved;
            try {
                String entry = view.getResources().getResourceEntryName(resId);
                String pkg = view.getResources().getResourcePackageName(resId);
                resolved = "android".equals(pkg) ? ("android:" + entry) : entry;
            } catch (Throwable ignored) {
                // Cache misses as empty string so missing resource IDs never re-throw each snapshot
                resolved = "";
            }
            if (LAYOUT_RES_CACHE.size() >= MAX_RES_CACHE) {
                LAYOUT_RES_CACHE.clear();
            }
            LAYOUT_RES_CACHE.put(resId, resolved);
            return resolved.isEmpty() ? null : resolved;
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static String formatColor(int color) {
        char[] chars = new char[9];
        chars[0] = '#';
        for (int i = 0; i < 8; i++) {
            chars[8 - i] = HEX_DIGITS[(color >>> (i * 4)) & 0x0F];
        }
        return new String(chars);
    }

    public static boolean isTransparentBackground(View view) {
        if (view.getBackground() == null) return true;
        Integer bg = extractBackgroundColor(view);
        return bg != null && ((bg >>> 24) == 0);
    }

    public static JSONArray collectPropertiesForObject(Object target) throws JSONException {
        if (target instanceof View) {
            return collectProperties((View) target);
        }
        return ComposeInspector.collectPropertiesForNode(target);
    }

    // Unused android.util.JsonWriter helpers removed; FastJsonWriter handles JSONArray/JSONObject directly.

    public static Integer parseColor(String hex) {
        if (hex == null) return null;
        String s = hex.trim();
        if (s.startsWith("#")) s = s.substring(1);
        try {
            if (s.length() == 6) {
                return (int) (0xFF000000L | Long.parseLong(s, 16));
            } else if (s.length() == 8) {
                return (int) Long.parseLong(s, 16);
            }
        } catch (NumberFormatException ignored) {
            return null;
        }
        return null;
    }

    public static Integer extractBackgroundColor(View view) {
        Drawable bg = view.getBackground();
        int guard = 0;
        while (bg != null && guard++ < 4) {
            Drawable current = bg.getCurrent();
            if (current != null && current != bg) {
                bg = current;
                continue;
            }
            if (bg instanceof ColorDrawable) {
                return ((ColorDrawable) bg).getColor();
            }
            if (bg instanceof GradientDrawable && Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                ColorStateList csl = ((GradientDrawable) bg).getColor();
                if (csl != null) return csl.getDefaultColor();
            }
            if (bg instanceof DrawableWrapper) {
                Drawable inner = ((DrawableWrapper) bg).getDrawable();
                if (inner != null && inner != bg) {
                    bg = inner;
                    continue;
                }
            }
            // Handle MaterialShapeDrawable / custom drawables exposing getFillColor() via cached reflection
            Object res = ComposeInspector.invokeZeroArg(bg, "getFillColor");
            if (res instanceof ColorStateList) {
                return ((ColorStateList) res).getDefaultColor();
            }
            if (res instanceof Integer) {
                return (Integer) res;
            }
            break;
        }
        return null;
    }

    @SuppressWarnings("deprecation")
    public static float pxToSp(View view, float px) {
        DisplayMetrics dm = view.getResources().getDisplayMetrics();
        if (Build.VERSION.SDK_INT >= 34) {
            try {
                return Api34Helper.pxToSp(px, dm);
            } catch (Throwable ignored) {}
        }
        return dm.scaledDensity > 0 ? px / dm.scaledDensity : px;
    }

    public static JSONObject prop(String key, String label, String group, String valType, Object val,
                                  boolean editable, String readonlyReason) throws JSONException {
        JSONObject item = new JSONObject();
        item.put("key", key);
        item.put("label", label);
        item.put("group", group);
        JSONObject pv = new JSONObject();
        pv.put("type", valType);
        pv.put("val", val);
        item.put("value", pv);
        item.put("editable", editable);
        if (readonlyReason != null) {
            item.put("readonly_reason", readonlyReason);
        }
        return item;
    }

    static String layoutModeEnum(int lpDim) {
        if (lpDim == ViewGroup.LayoutParams.MATCH_PARENT) return "MATCH_PARENT";
        if (lpDim == ViewGroup.LayoutParams.WRAP_CONTENT) return "WRAP_CONTENT";
        return "FIXED";
    }

    static String formatGravity(int g) {
        if (g == -1) return "NONE (-1)";
        if (g == Gravity.NO_GRAVITY) return "NO_GRAVITY";
        StringBuilder sb = new StringBuilder();
        int h = g & Gravity.RELATIVE_HORIZONTAL_GRAVITY_MASK;
        int v = g & Gravity.VERTICAL_GRAVITY_MASK;
        if (h == Gravity.START) sb.append("start");
        else if (h == Gravity.END) sb.append("end");
        else if (h == Gravity.LEFT) sb.append("left");
        else if (h == Gravity.RIGHT) sb.append("right");
        else if (h == Gravity.CENTER_HORIZONTAL) sb.append("center_horizontal");
        if (v == Gravity.TOP) {
            if (sb.length() > 0) sb.append('|');
            sb.append("top");
        } else if (v == Gravity.BOTTOM) {
            if (sb.length() > 0) sb.append('|');
            sb.append("bottom");
        } else if (v == Gravity.CENTER_VERTICAL) {
            if (sb.length() > 0) sb.append('|');
            sb.append("center_vertical");
        }
        return sb.length() > 0 ? sb.toString() : ("0x" + Integer.toHexString(g));
    }

    static void cacheResourceEntryNameForTest(int id, String entryName) {
        if (entryName == null) {
            RES_ENTRY_CACHE.remove(id);
        } else {
            RES_ENTRY_CACHE.put(id, entryName);
        }
    }

    static String resolveConstraintTargetId(int id, Resources res) {
        String cached = RES_ENTRY_CACHE.get(id);
        if (cached != null && !cached.isEmpty()) {
            return cached.startsWith("0x") ? cached : ("@id/" + cached);
        }
        if (res != null) {
            try {
                String entry = res.getResourceEntryName(id);
                String pkg = res.getResourcePackageName(id);
                String resolved = "android".equals(pkg) ? ("android:" + entry) : entry;
                if (RES_ENTRY_CACHE.size() >= MAX_RES_CACHE) {
                    RES_ENTRY_CACHE.clear();
                }
                RES_ENTRY_CACHE.put(id, resolved);
                return "@id/" + resolved;
            } catch (Throwable ignored) {}
        }
        return "0x" + Integer.toHexString(id);
    }

    private static String extractConstraintSummary(View view, ViewGroup.LayoutParams lp) {
        Resources res = null;
        try {
            res = view.getResources();
        } catch (Throwable ignored) {}
        return extractConstraintSummaryFromObject(lp, res);
    }

    static String extractConstraintSummaryFromObject(Object lp) {
        return extractConstraintSummaryFromObject(lp, null);
    }

    static String extractConstraintSummaryFromObject(Object lp, Resources res) {
        String[] fields = new String[]{
                "leftToLeft", "leftToRight", "rightToLeft", "rightToRight",
                "startToStart", "startToEnd", "endToStart", "endToEnd",
                "topToTop", "topToBottom", "bottomToTop", "bottomToBottom",
                "baselineToBaseline"
        };
        StringBuilder sb = new StringBuilder();
        for (String f : fields) {
            Object val = ComposeInspector.readField(lp, f);
            if (val instanceof Integer) {
                int id = (Integer) val;
                if (id == 0) {
                    if (sb.length() > 0) sb.append(", ");
                    sb.append(f).append("=parent");
                } else if (id > 0) {
                    if (sb.length() > 0) sb.append(", ");
                    sb.append(f).append('=').append(resolveConstraintTargetId(id, res));
                }
            }
        }
        return sb.length() > 0 ? sb.toString() : null;
    }

    private static String extractOnClickListenerClass(View view) {
        try {
            Object info = ComposeInspector.readField(view, "mListenerInfo");
            if (info == null) return null;
            Object listener = ComposeInspector.readField(info, "mOnClickListener");
            if (listener != null) {
                return listener.getClass().getName();
            }
        } catch (Throwable ignored) {}
        return null;
    }

    public static JSONArray collectProperties(View view) throws JSONException {
        JSONArray props = new JSONArray();

        // Identity diagnostics: interaction flags, contentDescription, click listener
        StringBuilder state = new StringBuilder();
        if (view.isClickable()) state.append("clickable ");
        if (view.isLongClickable()) state.append("longClick ");
        if (!view.isEnabled()) state.append("disabled ");
        if (view.isSelected()) state.append("selected ");
        if (view.isFocusable()) state.append("focusable ");
        if (state.length() > 0) {
            props.put(prop("interaction_state", "State", "Identity", "String",
                    state.toString().trim(), false, null));
        }
        CharSequence desc = view.getContentDescription();
        if (desc != null && desc.length() > 0) {
            props.put(prop("content_desc", "ContentDesc", "Identity", "String",
                    desc.toString(), false, null));
        }
        String onClickCls = extractOnClickListenerClass(view);
        if (onClickCls != null) {
            props.put(prop("on_click_listener", "OnClick", "Identity", "String",
                    onClickCls, false, "点击可跳转监听类"));
        }

        // Layout
        ViewGroup.LayoutParams lp = view.getLayoutParams();
        boolean canEditSize = lp != null && !(lp instanceof WindowManager.LayoutParams);
        String sizeRoReason = canEditSize ? null : "顶层窗口根视图尺寸不可直接修改";
        int widthVal = (lp != null && lp.width >= 0) ? lp.width : view.getWidth();
        int heightVal = (lp != null && lp.height >= 0) ? lp.height : view.getHeight();
        props.put(prop("width", "Width", "Layout", "Int", widthVal, canEditSize, sizeRoReason));
        props.put(prop("height", "Height", "Layout", "Int", heightVal, canEditSize, sizeRoReason));
        if (canEditSize) {
            props.put(prop("width_mode", "Width Mode", "Layout", "String",
                    layoutModeEnum(lp.width), true, null));
            props.put(prop("height_mode", "Height Mode", "Layout", "String",
                    layoutModeEnum(lp.height), true, null));
            if (lp instanceof LinearLayout.LayoutParams) {
                LinearLayout.LayoutParams llp = (LinearLayout.LayoutParams) lp;
                if (llp.weight != 0f) {
                    props.put(prop("layout_weight", "Weight", "Layout", "Float",
                            round2(llp.weight), false, null));
                }
                if (llp.gravity != Gravity.NO_GRAVITY) {
                    props.put(prop("layout_gravity", "LayoutGravity", "Layout", "String",
                            formatGravity(llp.gravity), false, null));
                }
            } else if (lp instanceof FrameLayout.LayoutParams) {
                FrameLayout.LayoutParams flp = (FrameLayout.LayoutParams) lp;
                if (flp.gravity != Gravity.NO_GRAVITY) {
                    props.put(prop("layout_gravity", "LayoutGravity", "Layout", "String",
                            formatGravity(flp.gravity), false, null));
                }
            } else if (lp.getClass().getName().contains("ConstraintLayout$LayoutParams")) {
                String summary = extractConstraintSummary(view, lp);
                if (summary != null) {
                    props.put(prop("layout_constraints", "Constraints", "Layout", "String",
                            summary, false, null));
                }
            }
        }
        props.put(prop("visibility", "Visibility", "Layout", "String", visibilityName(view.getVisibility()), true, null));
        if (view instanceof LinearLayout) {
            LinearLayout ll = (LinearLayout) view;
            props.put(prop("ll_orientation", "Orientation", "Layout", "String",
                    ll.getOrientation() == LinearLayout.HORIZONTAL ? "HORIZONTAL" : "VERTICAL", false, null));
        }
        if (view instanceof ViewGroup) {
            ViewGroup vg = (ViewGroup) view;
            props.put(prop("clip_children", "Clip Children", "Layout", "Bool", vg.getClipChildren(), true, null));
            props.put(prop("clip_to_padding", "Clip To Padding", "Layout", "Bool", vg.getClipToPadding(), true, null));
        }

        // Spacing: Padding & Margin
        props.put(prop("padding_left", "Padding Left", "Spacing", "Int", view.getPaddingLeft(), true, null));
        props.put(prop("padding_top", "Padding Top", "Spacing", "Int", view.getPaddingTop(), true, null));
        props.put(prop("padding_right", "Padding Right", "Spacing", "Int", view.getPaddingRight(), true, null));
        props.put(prop("padding_bottom", "Padding Bottom", "Spacing", "Int", view.getPaddingBottom(), true, null));

        if (lp instanceof ViewGroup.MarginLayoutParams) {
            ViewGroup.MarginLayoutParams mlp = (ViewGroup.MarginLayoutParams) lp;
            props.put(prop("margin_left", "Margin Left", "Spacing", "Int", mlp.leftMargin, true, null));
            props.put(prop("margin_top", "Margin Top", "Spacing", "Int", mlp.topMargin, true, null));
            props.put(prop("margin_right", "Margin Right", "Spacing", "Int", mlp.rightMargin, true, null));
            props.put(prop("margin_bottom", "Margin Bottom", "Spacing", "Int", mlp.bottomMargin, true, null));
        }

        // Appearance
        Drawable rawBg = view.getBackground();
        Integer bg = extractBackgroundColor(view);
        if (rawBg != null && !(rawBg instanceof ColorDrawable)) {
            props.put(prop("bg_drawable", "Bg Drawable", "Appearance", "String",
                    rawBg.getClass().getSimpleName() + (bg != null ? (" (" + formatColor(bg) + ")") : ""),
                    false, "非纯色背景（热改 Bg Color 将替换为纯色）"));
        }
        props.put(prop("bg_color", "Background", "Appearance", "Color",
                bg != null ? formatColor(bg) : "#00000000", true, null));
        props.put(prop("alpha", "Alpha", "Appearance", "Float", round2(view.getAlpha()), true, null));
        props.put(prop("elevation", "Elevation (px)", "Appearance", "Float", round2(view.getElevation()), true, null));
        props.put(prop("z_order", "Z", "Appearance", "Float", round2(view.getZ()), false, null));

        // ImageView diagnostics
        if (view instanceof ImageView) {
            ImageView iv = (ImageView) view;
            props.put(prop("scale_type", "ScaleType", "Appearance", "String",
                    iv.getScaleType().name(), true, null));
            Drawable d = iv.getDrawable();
            if (d != null) {
                int iw = d.getIntrinsicWidth();
                int ih = d.getIntrinsicHeight();
                String info = d.getClass().getSimpleName() + " (" + iw + "×" + ih + ")";
                if (iw > 0 && view.getWidth() > 0 && iw > view.getWidth() * 2) {
                    info += " ⚠大图";
                }
                props.put(prop("drawable_info", "Drawable", "Appearance", "String", info, false, null));
            }
            ColorStateList tint = iv.getImageTintList();
            if (tint != null) {
                props.put(prop("image_tint", "Image Tint", "Appearance", "Color",
                        formatColor(tint.getDefaultColor()), false, null));
            }
        }

        // Typography
        if (view instanceof TextView) {
            TextView tv = (TextView) view;
            CharSequence text = tv.getText();
            props.put(prop("text", "Text", "Typography", "String", text != null ? text.toString() : "", true, null));
            props.put(prop("text_color", "Text Color", "Typography", "Color", formatColor(tv.getCurrentTextColor()), true, null));
            float sp = pxToSp(view, tv.getTextSize());
            props.put(prop("text_size_sp", "Text Size (sp)", "Typography", "Float", round2(sp), true, null));
            props.put(prop("tv_gravity", "Gravity", "Typography", "String", formatGravity(tv.getGravity()), false, null));
            props.put(prop("max_lines", "MaxLines", "Typography", "Int", tv.getMaxLines(), true, null));
            props.put(prop("line_count", "LineCount", "Typography", "Int", tv.getLineCount(), false, null));
            if (tv.getEllipsize() != null) {
                props.put(prop("ellipsize", "Ellipsize", "Typography", "String", tv.getEllipsize().name(), false, null));
            }
            props.put(prop("line_spacing_extra", "LineSpacing", "Typography", "Float", round2(tv.getLineSpacingExtra()), false, null));
            props.put(prop("include_font_padding", "FontPadding", "Typography", "Bool", tv.getIncludeFontPadding(), true, null));
            Typeface tf = tv.getTypeface();
            if (tf != null) {
                String style = tf.isBold() && tf.isItalic() ? "BOLD_ITALIC"
                        : tf.isBold() ? "BOLD"
                        : tf.isItalic() ? "ITALIC" : "NORMAL";
                props.put(prop("typeface_style", "Typeface", "Typography", "String", style, false, null));
            }
        }

        // Transform
        props.put(prop("scale_x", "Scale X", "Transform", "Float", round2(view.getScaleX()), true, null));
        props.put(prop("scale_y", "Scale Y", "Transform", "Float", round2(view.getScaleY()), true, null));
        props.put(prop("rotation", "Rotation (°)", "Transform", "Float", round2(view.getRotation()), true, null));
        props.put(prop("rotation_x", "Rotation X", "Transform", "Float", round2(view.getRotationX()), true, null));
        props.put(prop("rotation_y", "Rotation Y", "Transform", "Float", round2(view.getRotationY()), true, null));
        props.put(prop("translation_x", "Translation X", "Transform", "Float", round2(view.getTranslationX()), true, null));
        props.put(prop("translation_y", "Translation Y", "Transform", "Float", round2(view.getTranslationY()), true, null));

        // RecyclerView / WebView专项诊断（纯反射，零第三方编译依赖）
        String clsName = view.getClass().getName();
        if (clsName.contains("RecyclerView")) {
            Object adapter = ComposeInspector.invokeZeroArg(view, "getAdapter");
            if (adapter != null) {
                props.put(prop("rv_adapter", "RV Adapter", "Identity", "String",
                        adapter.getClass().getName(), false, null));
                Object itemCount = ComposeInspector.invokeZeroArg(adapter, "getItemCount");
                if (itemCount instanceof Integer) {
                    props.put(prop("rv_item_count", "ItemCount", "Identity", "Int", itemCount, false, null));
                }
            }
            Object lm = ComposeInspector.invokeZeroArg(view, "getLayoutManager");
            if (lm != null) {
                props.put(prop("rv_layout_manager", "LayoutManager", "Identity", "String",
                        lm.getClass().getSimpleName(), false, null));
            }
        }
        Object parent = view.getParent();
        if (parent instanceof View && parent.getClass().getName().contains("RecyclerView")) {
            try {
                Method getVh = parent.getClass().getMethod("getChildViewHolder", View.class);
                Object vh = getVh.invoke(parent, view);
                if (vh != null) {
                    props.put(prop("rv_view_holder", "ViewHolder", "Identity", "String",
                            vh.getClass().getName(), false, null));
                    Object pos = ComposeInspector.invokeZeroArg(vh, "getBindingAdapterPosition");
                    if (pos == null) pos = ComposeInspector.invokeZeroArg(vh, "getAdapterPosition");
                    if (pos instanceof Integer) {
                        props.put(prop("rv_position", "AdapterPos", "Identity", "Int", pos, false, null));
                    }
                }
            } catch (Throwable ignored) {}
        }
        if (view instanceof android.webkit.WebView) {
            android.webkit.WebView wv = (android.webkit.WebView) view;
            String url = wv.getUrl();
            if (url != null && !url.isEmpty()) {
                props.put(prop("web_url", "WebView URL", "Identity", "String", url, false, null));
            }
            String title = wv.getTitle();
            if (title != null && !title.isEmpty()) {
                props.put(prop("web_title", "WebView Title", "Identity", "String", title, false, null));
            }
            props.put(prop("web_progress", "Progress", "Identity", "Int", wv.getProgress(), false, null));
        }

        // Custom View reflected getter/setter properties (skip GONE views to reduce main-thread overhead)
        if (isCustomView(view) && view.getVisibility() != View.GONE) {
            collectCustomProperties(view, props);
        }

        return props;
    }

    private static List<CustomPropPair> resolveCustomPropPairs(Class<?> rootCls) {
        List<CustomPropPair> cached = CUSTOM_PROP_CACHE.get(rootCls);
        if (cached != null) return cached;

        Map<String, Method> setters = new HashMap<>();
        Class<?> cls = rootCls;
        while (cls != null && !isFrameworkClass(cls)) {
            for (Method m : cls.getDeclaredMethods()) {
                int mods = m.getModifiers();
                if (!Modifier.isPublic(mods) || Modifier.isStatic(mods)) continue;
                if (m.getName().startsWith("set") && m.getName().length() > 3 && m.getParameterTypes().length == 1) {
                    String propName = m.getName().substring(3);
                    if (!setters.containsKey(propName)) {
                        setters.put(propName, m);
                    }
                }
            }
            cls = cls.getSuperclass();
        }

        List<CustomPropPair> pairs = new ArrayList<>();
        cls = rootCls;
        while (cls != null && !isFrameworkClass(cls)) {
            for (Method m : cls.getDeclaredMethods()) {
                int mods = m.getModifiers();
                if (!Modifier.isPublic(mods) || Modifier.isStatic(mods)) continue;
                if (m.getParameterTypes().length != 0) continue;
                String name = m.getName();
                String propName = null;
                if (name.startsWith("get") && name.length() > 3) {
                    propName = name.substring(3);
                } else if (name.startsWith("is") && name.length() > 2) {
                    propName = name.substring(2);
                }
                if (propName == null) continue;
                Method setter = setters.get(propName);
                if (setter == null) continue;
                Class<?> ret = m.getReturnType();
                Class<?> param = setter.getParameterTypes()[0];
                if (!ret.equals(param)) continue;
                if (ret != int.class && ret != Integer.class
                        && ret != float.class && ret != Float.class
                        && ret != boolean.class && ret != Boolean.class
                        && ret != String.class) {
                    continue;
                }
                try {
                    m.setAccessible(true);
                } catch (Throwable ignored) {}
                boolean looksLikeColor = propName.toLowerCase(Locale.US).contains("color");
                pairs.add(new CustomPropPair(propName, m, ret, looksLikeColor));
            }
            cls = cls.getSuperclass();
        }
        pairs.sort(Comparator.comparing(p -> p.propName));
        if (pairs.size() > 16) {
            pairs = new ArrayList<>(pairs.subList(0, 16));
        }
        if (CUSTOM_PROP_CACHE.size() >= MAX_CLASS_META_CACHE) {
            CUSTOM_PROP_CACHE.clear();
        }
        CUSTOM_PROP_CACHE.put(rootCls, pairs);
        return pairs;
    }

    private static void collectCustomProperties(View view, JSONArray props) {
        collectCustomPropertiesFromObject(view, props);
    }

    static void collectCustomPropertiesFromObject(Object target, JSONArray props) {
        for (CustomPropPair pair : resolveCustomPropPairs(target.getClass())) {
            try {
                Object val = pair.getter.invoke(target);
                if (val == null) continue;
                String key = "custom:" + pair.propName;
                if ((pair.retType == int.class || pair.retType == Integer.class) && pair.looksLikeColor) {
                    props.put(prop(key, pair.propName, "Custom", "Color", formatColor((Integer) val), true, null));
                } else if (pair.retType == int.class || pair.retType == Integer.class) {
                    props.put(prop(key, pair.propName, "Custom", "Int", val, true, null));
                } else if (pair.retType == float.class || pair.retType == Float.class) {
                    props.put(prop(key, pair.propName, "Custom", "Float", round2(((Number) val).floatValue()), true, null));
                } else if (pair.retType == boolean.class || pair.retType == Boolean.class) {
                    props.put(prop(key, pair.propName, "Custom", "Bool", val, true, null));
                } else if (pair.retType == String.class) {
                    props.put(prop(key, pair.propName, "Custom", "String", val, true, null));
                }
            } catch (Throwable ignored) {}
        }
    }

    public static String visibilityName(int vis) {
        if (vis == View.VISIBLE) return "VISIBLE";
        if (vis == View.INVISIBLE) return "INVISIBLE";
        return "GONE";
    }

    public static int parseVisibility(String name) {
        if ("INVISIBLE".equalsIgnoreCase(name)) return View.INVISIBLE;
        if ("GONE".equalsIgnoreCase(name)) return View.GONE;
        return View.VISIBLE;
    }

    public static double round2(float v) {
        return Math.round(v * 100.0) / 100.0;
    }
}
