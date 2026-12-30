#include <jni.h>
/* Prevent JDK's desktop jni.h (included by jvmti.h) from shadowing Android NDK's jni.h */
#ifndef _JAVASOFT_JNI_H_
#define _JAVASOFT_JNI_H_
#endif
#include <jvmti.h>
#include <stddef.h>
#include <stdint.h>

/*
 * Zero-PLT JVMTI bootstrap loader (Android 8.0+ / API 26+, 16KB page aligned):
 * Uses only stack buffers + inline loops + JNI/JVMTI vtable calls so Agent_OnAttach
 * and registered native helpers make ZERO libc/liblog PLT calls.
 */

static int g_started = 0;
static int g_start_takes_dex = 0;
static jclass g_entry_cls = NULL;
static jmethodID g_start_mid = NULL;
static jvmtiEnv *g_jvmti = NULL;
static int g_can_tag = 0;
static jlong g_tag_seq = 1000;
static volatile int g_init_lock = 0;
static volatile int g_heap_lock = 0;

static void spin_lock(volatile int *lock) {
    while (__atomic_exchange_n(lock, 1, __ATOMIC_ACQUIRE) != 0) {
        while (__atomic_load_n(lock, __ATOMIC_RELAXED) != 0) {
#if defined(__aarch64__) || defined(__arm__)
            __asm__ __volatile__("yield" ::: "memory");
#elif defined(__x86_64__) || defined(__i386__)
            __asm__ __volatile__("pause" ::: "memory");
#endif
        }
    }
}

static void spin_unlock(volatile int *lock) {
    __atomic_store_n(lock, 0, __ATOMIC_RELEASE);
}

static void zero_bytes(void *ptr, size_t len) {
    unsigned char *p = (unsigned char *)ptr;
    for (size_t i = 0; i < len; i++) {
        p[i] = 0;
    }
}

static int check_and_clear_exception(JNIEnv *env) {
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        return 1;
    }
    return 0;
}

static void init_jvmti(JavaVM *vm) {
    if (__atomic_load_n(&g_can_tag, __ATOMIC_ACQUIRE) && g_jvmti != NULL) {
        return;
    }
    spin_lock(&g_init_lock);
    if (__atomic_load_n(&g_can_tag, __ATOMIC_ACQUIRE) && g_jvmti != NULL) {
        spin_unlock(&g_init_lock);
        return;
    }
    jvmtiEnv *jvmti = NULL;
    if ((*vm)->GetEnv(vm, (void **)&jvmti, JVMTI_VERSION_1_2) == JNI_OK && jvmti != NULL) {
        jvmtiCapabilities caps;
        zero_bytes(&caps, sizeof(caps));
        caps.can_tag_objects = 1;
        if ((*jvmti)->AddCapabilities(jvmti, &caps) == JVMTI_ERROR_NONE) {
            g_jvmti = jvmti;
            __atomic_store_n(&g_can_tag, 1, __ATOMIC_RELEASE);
        } else {
            (*jvmti)->DisposeEnvironment(jvmti);
        }
    }
    spin_unlock(&g_init_lock);
}

typedef struct {
    jlong tag;
    jint count;
    jint max_count;
} TagCollectCtx;

static jint JNICALL tag_instance_callback(
    jlong class_tag,
    jlong size,
    jlong *tag_ptr,
    jint length,
    void *user_data
) {
    (void)class_tag;
    (void)size;
    (void)length;
    TagCollectCtx *ctx = (TagCollectCtx *)user_data;
    if (ctx == NULL || ctx->count >= ctx->max_count) {
        return JVMTI_VISIT_ABORT;
    }
    if (*tag_ptr == 0) {
        *tag_ptr = ctx->tag;
        ctx->count++;
        if (ctx->count >= ctx->max_count) {
            return JVMTI_VISIT_ABORT;
        }
    }
    return JVMTI_VISIT_OBJECTS;
}

static jobject JNICALL native_get_static_object_field(
    JNIEnv *env,
    jclass bridge_cls,
    jclass target_cls,
    jstring j_name,
    jstring j_sig
) {
    (void)bridge_cls;
    if (target_cls == NULL || j_name == NULL || j_sig == NULL) {
        return NULL;
    }
    const char *name = (*env)->GetStringUTFChars(env, j_name, NULL);
    if (name == NULL || check_and_clear_exception(env)) {
        return NULL;
    }
    const char *sig = (*env)->GetStringUTFChars(env, j_sig, NULL);
    if (sig == NULL || check_and_clear_exception(env)) {
        (*env)->ReleaseStringUTFChars(env, j_name, name);
        return NULL;
    }

    jobject result = NULL;
    jfieldID fid = (*env)->GetStaticFieldID(env, target_cls, name, sig);
    if (!check_and_clear_exception(env) && fid != NULL) {
        result = (*env)->GetStaticObjectField(env, target_cls, fid);
        if (check_and_clear_exception(env)) {
            result = NULL;
        }
    }

    (*env)->ReleaseStringUTFChars(env, j_sig, sig);
    (*env)->ReleaseStringUTFChars(env, j_name, name);
    return result;
}

static jobjectArray JNICALL native_find_instances_of_class(
    JNIEnv *env,
    jclass bridge_cls,
    jclass target_cls,
    jint max_count
) {
    (void)bridge_cls;
    if (target_cls == NULL || !__atomic_load_n(&g_can_tag, __ATOMIC_ACQUIRE) || g_jvmti == NULL) {
        return NULL;
    }
    if (max_count <= 0) {
        max_count = 1;
    } else if (max_count > 128) {
        max_count = 128;
    }

    spin_lock(&g_heap_lock);

    jlong tag = __atomic_fetch_add(&g_tag_seq, 1, __ATOMIC_RELAXED);
    TagCollectCtx ctx;
    ctx.tag = tag;
    ctx.count = 0;
    ctx.max_count = max_count;

    jvmtiHeapCallbacks cbs;
    zero_bytes(&cbs, sizeof(cbs));
    cbs.heap_iteration_callback = tag_instance_callback;

    jvmtiError iter_err = (*g_jvmti)->IterateThroughHeap(
        g_jvmti,
        JVMTI_HEAP_FILTER_TAGGED,
        target_cls,
        &cbs,
        &ctx
    );
    if (ctx.count == 0) {
        spin_unlock(&g_heap_lock);
        return NULL;
    }

    jint found = 0;
    jobject *objs = NULL;
    jvmtiError get_err = (*g_jvmti)->GetObjectsWithTags(g_jvmti, 1, &tag, &found, &objs, NULL);
    if (get_err != JVMTI_ERROR_NONE || objs == NULL || found <= 0) {
        if (objs != NULL) {
            (*g_jvmti)->Deallocate(g_jvmti, (unsigned char *)objs);
        }
        spin_unlock(&g_heap_lock);
        return NULL;
    }

    jobjectArray arr = NULL;
    if (iter_err == JVMTI_ERROR_NONE) {
        jclass obj_cls = (*env)->FindClass(env, "java/lang/Object");
        if (obj_cls != NULL && !check_and_clear_exception(env)) {
            arr = (*env)->NewObjectArray(env, found, obj_cls, NULL);
            if (check_and_clear_exception(env)) {
                arr = NULL;
            }
        }
    }

    for (jint i = 0; i < found; i++) {
        if (arr != NULL) {
            (*env)->SetObjectArrayElement(env, arr, i, objs[i]);
            check_and_clear_exception(env);
        }
        (*g_jvmti)->SetTag(g_jvmti, objs[i], 0);
        (*env)->DeleteLocalRef(env, objs[i]);
    }

    (*g_jvmti)->Deallocate(g_jvmti, (unsigned char *)objs);
    spin_unlock(&g_heap_lock);
    return arr;
}

static void register_native_bridge(JNIEnv *env, jobject loader, jmethodID load_cls) {
    jstring j_bridge_name = (*env)->NewStringUTF(env, "dev.aui.agent.NativeBridge");
    if (j_bridge_name == NULL || check_and_clear_exception(env)) {
        return;
    }
    jclass bridge_cls = (jclass)(*env)->CallObjectMethod(env, loader, load_cls, j_bridge_name);
    if (check_and_clear_exception(env) || bridge_cls == NULL) {
        return;
    }
    JNINativeMethod methods[2];
    methods[0].name = "nativeGetStaticObjectField";
    methods[0].signature = "(Ljava/lang/Class;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/Object;";
    methods[0].fnPtr = (void *)native_get_static_object_field;
    methods[1].name = "nativeFindInstancesOfClass";
    methods[1].signature = "(Ljava/lang/Class;I)[Ljava/lang/Object;";
    methods[1].fnPtr = (void *)native_find_instances_of_class;

    (*env)->RegisterNatives(env, bridge_cls, methods, 2);
    check_and_clear_exception(env);
}

static jobject get_app_class_loader(JNIEnv *env) {
    jclass at_cls = (*env)->FindClass(env, "android/app/ActivityThread");
    if (at_cls != NULL) {
        jmethodID cur_app = (*env)->GetStaticMethodID(
            env, at_cls, "currentApplication", "()Landroid/app/Application;");
        if (cur_app != NULL) {
            jobject app = (*env)->CallStaticObjectMethod(env, at_cls, cur_app);
            if (!check_and_clear_exception(env) && app != NULL) {
                jclass ctx_cls = (*env)->GetObjectClass(env, app);
                if (ctx_cls != NULL) {
                    jmethodID get_cl = (*env)->GetMethodID(
                        env, ctx_cls, "getClassLoader", "()Ljava/lang/ClassLoader;");
                    if (get_cl != NULL) {
                        jobject cl = (*env)->CallObjectMethod(env, app, get_cl);
                        if (!check_and_clear_exception(env) && cl != NULL) {
                            return cl;
                        }
                    }
                }
            }
        }
    }
    check_and_clear_exception(env);

    jclass cl_cls = (*env)->FindClass(env, "java/lang/ClassLoader");
    if (cl_cls == NULL) {
        check_and_clear_exception(env);
        return NULL;
    }
    jmethodID sys_cl = (*env)->GetStaticMethodID(
        env, cl_cls, "getSystemClassLoader", "()Ljava/lang/ClassLoader;");
    if (sys_cl == NULL) {
        check_and_clear_exception(env);
        return NULL;
    }
    jobject sys = (*env)->CallStaticObjectMethod(env, cl_cls, sys_cl);
    if (check_and_clear_exception(env)) {
        return NULL;
    }
    return sys;
}

static int load_and_start(JavaVM *vm, const char *options) {
    if (vm == NULL || options == NULL || options[0] == '\0') {
        return -1;
    }

    char dex_path[512];
    char socket_name[128];

    // Parse "<dex_path>:<socket_name>" without calling libc strchr/memcpy/malloc
    size_t sep_idx = 0;
    while (options[sep_idx] != '\0' && options[sep_idx] != ':') {
        if (sep_idx + 1 >= sizeof(dex_path)) return -1;
        dex_path[sep_idx] = options[sep_idx];
        sep_idx++;
    }
    if (sep_idx == 0 || options[sep_idx] != ':' || options[sep_idx + 1] == '\0') {
        return -1;
    }
    dex_path[sep_idx] = '\0';

    size_t sock_idx = 0;
    const char *sock_src = options + sep_idx + 1;
    while (sock_src[sock_idx] != '\0') {
        if (sock_idx + 1 >= sizeof(socket_name)) return -1;
        socket_name[sock_idx] = sock_src[sock_idx];
        sock_idx++;
    }
    socket_name[sock_idx] = '\0';

    init_jvmti(vm);

    JNIEnv *env = NULL;
    int attached = 0;
    jint env_res = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6);
    if (env_res == JNI_EDETACHED) {
#ifdef __ANDROID__
        if ((*vm)->AttachCurrentThread(vm, &env, NULL) != JNI_OK || env == NULL) {
            return -1;
        }
#else
        void *attached_env = NULL;
        if ((*vm)->AttachCurrentThread(vm, &attached_env, NULL) != JNI_OK || attached_env == NULL) {
            return -1;
        }
        env = (JNIEnv *)attached_env;
#endif
        attached = 1;
    } else if (env_res != JNI_OK || env == NULL) {
        return -1;
    }

    int status = -1;
    if ((*env)->PushLocalFrame(env, 32) != JNI_OK) {
        check_and_clear_exception(env);
        goto detach;
    }

    spin_lock(&g_init_lock);

    // Reuse cached AgentEntry class if Agent_OnAttach is triggered more than once in the same process
    if (__atomic_load_n(&g_started, __ATOMIC_ACQUIRE) && g_entry_cls != NULL && g_start_mid != NULL) {
        jclass cached_cls = g_entry_cls;
        jmethodID cached_mid = g_start_mid;
        int takes_dex = g_start_takes_dex;
        spin_unlock(&g_init_lock);
        jstring j_sock = (*env)->NewStringUTF(env, socket_name);
        if (j_sock != NULL && !check_and_clear_exception(env)) {
            if (takes_dex) {
                jstring j_dex = (*env)->NewStringUTF(env, dex_path);
                if (j_dex != NULL && !check_and_clear_exception(env)) {
                    (*env)->CallStaticVoidMethod(env, cached_cls, cached_mid, j_sock, j_dex);
                    if (!check_and_clear_exception(env)) {
                        status = 0;
                    }
                }
            } else {
                (*env)->CallStaticVoidMethod(env, cached_cls, cached_mid, j_sock);
                if (!check_and_clear_exception(env)) {
                    status = 0;
                }
            }
        }
        goto pop_frame;
    }

    // PathClassLoader works identically on Android 8+ (API 26+) without needing an opt_dir
    jobject parent_cl = get_app_class_loader(env);
    jclass pcl_cls = (*env)->FindClass(env, "dalvik/system/PathClassLoader");
    if (pcl_cls == NULL) {
        check_and_clear_exception(env);
        goto unlock_and_pop;
    }

    jmethodID pcl_ctor = (*env)->GetMethodID(
        env, pcl_cls, "<init>",
        "(Ljava/lang/String;Ljava/lang/ClassLoader;)V");
    if (pcl_ctor == NULL) {
        check_and_clear_exception(env);
        goto unlock_and_pop;
    }

    jstring j_dex = (*env)->NewStringUTF(env, dex_path);
    if (j_dex == NULL || check_and_clear_exception(env)) {
        goto unlock_and_pop;
    }
    jobject loader = (*env)->NewObject(env, pcl_cls, pcl_ctor, j_dex, parent_cl);
    if (check_and_clear_exception(env) || loader == NULL) {
        goto unlock_and_pop;
    }

    jmethodID load_cls = (*env)->GetMethodID(
        env, pcl_cls, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;");
    if (load_cls == NULL) {
        check_and_clear_exception(env);
        goto unlock_and_pop;
    }

    register_native_bridge(env, loader, load_cls);

    jstring j_entry_name = (*env)->NewStringUTF(env, "dev.aui.agent.AgentEntry");
    if (j_entry_name == NULL || check_and_clear_exception(env)) {
        goto unlock_and_pop;
    }
    jclass entry_cls = (jclass)(*env)->CallObjectMethod(env, loader, load_cls, j_entry_name);
    if (check_and_clear_exception(env) || entry_cls == NULL) {
        goto unlock_and_pop;
    }

    int takes_dex = 1;
    jmethodID start_mid = (*env)->GetStaticMethodID(
        env, entry_cls, "start", "(Ljava/lang/String;Ljava/lang/String;)V");
    if (check_and_clear_exception(env) || start_mid == NULL) {
        takes_dex = 0;
        start_mid = (*env)->GetStaticMethodID(
            env, entry_cls, "start", "(Ljava/lang/String;)V");
        if (check_and_clear_exception(env) || start_mid == NULL) {
            goto unlock_and_pop;
        }
    }

    jstring j_sock = (*env)->NewStringUTF(env, socket_name);
    if (j_sock == NULL || check_and_clear_exception(env)) {
        goto unlock_and_pop;
    }
    if (takes_dex) {
        (*env)->CallStaticVoidMethod(env, entry_cls, start_mid, j_sock, j_dex);
    } else {
        (*env)->CallStaticVoidMethod(env, entry_cls, start_mid, j_sock);
    }
    if (!check_and_clear_exception(env)) {
        jclass global_cls = (jclass)(*env)->NewGlobalRef(env, entry_cls);
        if (global_cls != NULL && !check_and_clear_exception(env)) {
            g_entry_cls = global_cls;
            g_start_mid = start_mid;
            g_start_takes_dex = takes_dex;
            __atomic_store_n(&g_started, 1, __ATOMIC_RELEASE);
        }
        status = 0;
    }

unlock_and_pop:
    spin_unlock(&g_init_lock);
pop_frame:
    (*env)->PopLocalFrame(env, NULL);
detach:
    if (attached) {
        (*vm)->DetachCurrentThread(vm);
    }
    return status;
}

__attribute__((visibility("default")))
JNIEXPORT jint JNICALL Agent_OnAttach(JavaVM *vm, char *options, void *reserved) {
    (void)reserved;
    return load_and_start(vm, options) == 0 ? JNI_OK : JNI_ERR;
}
