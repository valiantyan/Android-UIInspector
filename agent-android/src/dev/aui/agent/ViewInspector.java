package dev.aui.agent;

import android.content.res.ColorStateList;
import android.content.res.Resources;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.DrawableWrapper;
import android.graphics.drawable.GradientDrawable;
import android.os.Build;
import android.util.DisplayMetrics;
import android.util.TypedValue;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;

public final class ViewInspector {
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

    public static boolean isFrameworkClass(Class<?> cls) {
        if (cls == null) return true;
        String name = cls.getName();
        return name.startsWith("android.")
                || name.startsWith("androidx.")
                || name.startsWith("com.android.")
                || name.startsWith("com.google.android.material.")
                || name.startsWith("java.");
    }

    public static boolean isCustomView(View view) {
        return !isFrameworkClass(view.getClass());
    }

    public static long mix(long h, long v) {
        h ^= v;
        return h * 1099511628211L;
    }

    public static String getResourceEntryName(View view) {
        int id = view.getId();
        if (id == View.NO_ID || id == 0) return null;
        try {
            String entry = view.getResources().getResourceEntryName(id);
            String pkg = view.getResources().getResourcePackageName(id);
            return "android".equals(pkg) ? ("android:" + entry) : entry;
        } catch (Resources.NotFoundException ignored) {
            return String.format(Locale.US, "0x%08x", id);
        }
    }

    public static String getSourceLayoutResName(View view) {
        if (Build.VERSION.SDK_INT < 29) return null;
        try {
            int resId = Api29Helper.getSourceLayoutResId(view);
            if (resId == 0) return null;
            return view.getResources().getResourceEntryName(resId);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static String formatColor(int color) {
        return String.format(Locale.US, "#%08X", color);
    }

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
            // Handle MaterialShapeDrawable / custom drawables exposing getFillColor()
            try {
                Method m = bg.getClass().getMethod("getFillColor");
                Object res = m.invoke(bg);
                if (res instanceof ColorStateList) {
                    return ((ColorStateList) res).getDefaultColor();
                }
                if (res instanceof Integer) {
                    return (Integer) res;
                }
            } catch (Throwable ignored) {}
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

    private static String layoutModeName(int lpDim) {
        if (lpDim == ViewGroup.LayoutParams.MATCH_PARENT) return "MATCH_PARENT";
        if (lpDim == ViewGroup.LayoutParams.WRAP_CONTENT) return "WRAP_CONTENT";
        return lpDim + " px";
    }

    public static JSONArray collectProperties(View view) throws JSONException {
        JSONArray props = new JSONArray();

        // Layout
        ViewGroup.LayoutParams lp = view.getLayoutParams();
        boolean canEditSize = lp != null && !(lp instanceof WindowManager.LayoutParams);
        String sizeRoReason = canEditSize ? null : "顶层窗口根视图尺寸不可直接修改";
        int widthVal = (lp != null && lp.width >= 0) ? lp.width : view.getWidth();
        int heightVal = (lp != null && lp.height >= 0) ? lp.height : view.getHeight();
        props.put(prop("width", "Width (px)", "Layout", "Int", widthVal, canEditSize, sizeRoReason));
        props.put(prop("height", "Height (px)", "Layout", "Int", heightVal, canEditSize, sizeRoReason));
        if (canEditSize) {
            props.put(prop("layout_mode", "LayoutParams", "Layout", "String",
                    layoutModeName(lp.width) + " × " + layoutModeName(lp.height), false, "布局约束模式"));
        }
        props.put(prop("visibility", "Visibility", "Layout", "String", visibilityName(view.getVisibility()), true, null));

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
        Integer bg = extractBackgroundColor(view);
        props.put(prop("bg_color", "Background", "Appearance", "Color",
                bg != null ? formatColor(bg) : "#00000000", true, null));
        props.put(prop("alpha", "Alpha", "Appearance", "Float", round2(view.getAlpha()), true, null));

        // Typography
        if (view instanceof TextView) {
            TextView tv = (TextView) view;
            CharSequence text = tv.getText();
            props.put(prop("text", "Text", "Typography", "String", text != null ? text.toString() : "", true, null));
            props.put(prop("text_color", "Text Color", "Typography", "Color", formatColor(tv.getCurrentTextColor()), true, null));
            float sp = pxToSp(view, tv.getTextSize());
            props.put(prop("text_size_sp", "Text Size (sp)", "Typography", "Float", round2(sp), true, null));
        }

        // Transform
        props.put(prop("scale_x", "Scale X", "Transform", "Float", round2(view.getScaleX()), true, null));
        props.put(prop("scale_y", "Scale Y", "Transform", "Float", round2(view.getScaleY()), true, null));
        props.put(prop("rotation", "Rotation (°)", "Transform", "Float", round2(view.getRotation()), true, null));
        props.put(prop("rotation_x", "Rotation X", "Transform", "Float", round2(view.getRotationX()), true, null));
        props.put(prop("rotation_y", "Rotation Y", "Transform", "Float", round2(view.getRotationY()), true, null));
        props.put(prop("translation_x", "Translation X", "Transform", "Float", round2(view.getTranslationX()), true, null));
        props.put(prop("translation_y", "Translation Y", "Transform", "Float", round2(view.getTranslationY()), true, null));

        // Custom View reflected getter/setter properties
        if (isCustomView(view)) {
            collectCustomProperties(view, props);
        }

        return props;
    }

    private static void collectCustomProperties(View view, JSONArray props) {
        Map<String, Method> setters = new HashMap<>();
        Class<?> cls = view.getClass();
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

        cls = view.getClass();
        int count = 0;
        while (cls != null && !isFrameworkClass(cls) && count < 16) {
            for (Method m : cls.getDeclaredMethods()) {
                if (count >= 16) break;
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

                try {
                    m.setAccessible(true);
                    Object val = m.invoke(view);
                    if (val == null) continue;
                    String key = "custom:" + propName;
                    boolean looksLikeColor = propName.toLowerCase(Locale.US).contains("color");

                    if ((ret == int.class || ret == Integer.class) && looksLikeColor) {
                        props.put(prop(key, propName, "Custom", "Color", formatColor((Integer) val), true, null));
                        count++;
                    } else if (ret == int.class || ret == Integer.class) {
                        props.put(prop(key, propName, "Custom", "Int", val, true, null));
                        count++;
                    } else if (ret == float.class || ret == Float.class) {
                        props.put(prop(key, propName, "Custom", "Float", round2(((Number) val).floatValue()), true, null));
                        count++;
                    } else if (ret == boolean.class || ret == Boolean.class) {
                        props.put(prop(key, propName, "Custom", "Bool", val, true, null));
                        count++;
                    } else if (ret == String.class) {
                        props.put(prop(key, propName, "Custom", "String", val, true, null));
                        count++;
                    }
                } catch (Throwable ignored) {}
            }
            cls = cls.getSuperclass();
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
