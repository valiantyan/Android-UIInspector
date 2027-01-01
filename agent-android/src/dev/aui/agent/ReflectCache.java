package dev.aui.agent;

import java.lang.ref.SoftReference;
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.WeakHashMap;
import java.util.concurrent.ConcurrentHashMap;

/**
 * Shared weak-identity reflection cache keyed strictly by {@link Class} identity.
 * Isolates same-named classes across distinct ClassLoaders (no string-keyed cross-ClassLoader
 * collision), avoids pinning unloaded ClassLoaders via SoftReference values, and enforces a hard
 * entry bound with O(1) bulk clearing on OOM or circuit-breaker trip.
 */
public final class ReflectCache {
    private static final int MAX_CLASSES = 1024;
    private static final Object MISSING = new Object();

    private static final Object MAP_LOCK = new Object();
    private static final WeakHashMap<Class<?>, SoftReference<ClassEntry>> CLASSES = new WeakHashMap<>();

    private static final class ClassEntry {
        final ConcurrentHashMap<String, Object> fields = new ConcurrentHashMap<>();
        final ConcurrentHashMap<String, Object> zeroArgMethods = new ConcurrentHashMap<>();
        final ConcurrentHashMap<String, Object> oneArgMethods = new ConcurrentHashMap<>();
        final ConcurrentHashMap<String, Object> exactMethods = new ConcurrentHashMap<>();
    }

    private ReflectCache() {}

    private static ClassEntry entryFor(Class<?> cls) {
        synchronized (MAP_LOCK) {
            SoftReference<ClassEntry> ref = CLASSES.get(cls);
            ClassEntry entry = ref != null ? ref.get() : null;
            if (entry != null) {
                return entry;
            }
            if (CLASSES.size() >= MAX_CLASSES) {
                CLASSES.clear();
            }
            entry = new ClassEntry();
            CLASSES.put(cls, new SoftReference<>(entry));
            return entry;
        }
    }

    public static Field findField(Class<?> cls, String fieldName) {
        if (cls == null || fieldName == null) return null;
        ClassEntry entry = entryFor(cls);
        Object cached = entry.fields.get(fieldName);
        if (cached != null) {
            return cached == MISSING ? null : (Field) cached;
        }
        Field found = null;
        Class<?> cur = cls;
        while (cur != null) {
            try {
                Field f = cur.getDeclaredField(fieldName);
                f.setAccessible(true);
                found = f;
                break;
            } catch (NoSuchFieldException ignored) {
                cur = cur.getSuperclass();
            } catch (Throwable ignored) {
                break;
            }
        }
        entry.fields.put(fieldName, found != null ? found : MISSING);
        return found;
    }

    public static Method findZeroArgMethod(Class<?> cls, String methodName) {
        if (cls == null || methodName == null) return null;
        ClassEntry entry = entryFor(cls);
        Object cached = entry.zeroArgMethods.get(methodName);
        if (cached != null) {
            return cached == MISSING ? null : (Method) cached;
        }
        Method found = null;
        Class<?> cur = cls;
        while (cur != null) {
            try {
                Method m = cur.getDeclaredMethod(methodName);
                m.setAccessible(true);
                found = m;
                break;
            } catch (NoSuchMethodException ignored) {
                cur = cur.getSuperclass();
            } catch (Throwable ignored) {
                break;
            }
        }
        if (found == null) {
            try {
                Method m = cls.getMethod(methodName);
                m.setAccessible(true);
                found = m;
            } catch (Throwable ignored) {}
        }
        entry.zeroArgMethods.put(methodName, found != null ? found : MISSING);
        return found;
    }

    public static Method findOneArgMethod(Class<?> cls, String methodName) {
        if (cls == null || methodName == null) return null;
        ClassEntry entry = entryFor(cls);
        Object cached = entry.oneArgMethods.get(methodName);
        if (cached != null) {
            return cached == MISSING ? null : (Method) cached;
        }
        Method found = null;
        try {
            for (Method m : cls.getMethods()) {
                if (methodName.equals(m.getName()) && m.getParameterTypes().length == 1) {
                    m.setAccessible(true);
                    found = m;
                    break;
                }
            }
        } catch (Throwable ignored) {}
        if (found == null) {
            Class<?> cur = cls;
            while (cur != null && found == null) {
                try {
                    for (Method m : cur.getDeclaredMethods()) {
                        if (methodName.equals(m.getName()) && m.getParameterTypes().length == 1) {
                            m.setAccessible(true);
                            found = m;
                            break;
                        }
                    }
                } catch (Throwable ignored) {
                    break;
                }
                cur = cur.getSuperclass();
            }
        }
        entry.oneArgMethods.put(methodName, found != null ? found : MISSING);
        return found;
    }

    public static Method findMethod(Class<?> cls, String methodName, Class<?>... paramTypes) {
        if (cls == null || methodName == null) return null;
        if (paramTypes == null || paramTypes.length == 0) {
            return findZeroArgMethod(cls, methodName);
        }
        ClassEntry entry = entryFor(cls);
        String key = buildSignatureKey(methodName, paramTypes);
        Object cached = entry.exactMethods.get(key);
        if (cached != null) {
            return cached == MISSING ? null : (Method) cached;
        }
        Method found = null;
        try {
            Method m = cls.getMethod(methodName, paramTypes);
            m.setAccessible(true);
            found = m;
        } catch (Throwable ignored) {
            Class<?> cur = cls;
            while (cur != null) {
                try {
                    Method m = cur.getDeclaredMethod(methodName, paramTypes);
                    m.setAccessible(true);
                    found = m;
                    break;
                } catch (NoSuchMethodException ignored2) {
                    cur = cur.getSuperclass();
                } catch (Throwable ignored2) {
                    break;
                }
            }
        }
        entry.exactMethods.put(key, found != null ? found : MISSING);
        return found;
    }

    private static String buildSignatureKey(String name, Class<?>[] params) {
        StringBuilder sb = new StringBuilder(name.length() + params.length * 20 + 2);
        sb.append(name).append('(');
        for (int i = 0; i < params.length; i++) {
            if (i > 0) sb.append(',');
            Class<?> p = params[i];
            sb.append(p != null ? p.getName() : "null");
            if (p != null) {
                sb.append('@').append(System.identityHashCode(p));
            }
        }
        sb.append(')');
        return sb.toString();
    }

    public static Object invokeZeroArg(Object target, String methodName) {
        if (target == null) return null;
        Method m = findZeroArgMethod(target.getClass(), methodName);
        if (m == null) return null;
        try {
            return m.invoke(target);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static Object readField(Object target, String fieldName) {
        if (target == null) return null;
        Field f = findField(target.getClass(), fieldName);
        if (f == null) return null;
        try {
            return f.get(target);
        } catch (Throwable ignored) {
            return null;
        }
    }

    public static void clear() {
        synchronized (MAP_LOCK) {
            CLASSES.clear();
        }
    }

    public static int cachedClassCount() {
        synchronized (MAP_LOCK) {
            return CLASSES.size();
        }
    }
}
