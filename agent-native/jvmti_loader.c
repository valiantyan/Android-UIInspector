#include <jni.h>
#include <stddef.h>

/*
 * Zero-PLT JVMTI bootstrap loader (Android 8.0+ / API 26+, 16KB page aligned):
 * Uses only stack buffers + inline loops + JNI vtable calls so Agent_OnAttach
 * makes ZERO libc/liblog PLT calls (immune to in-app PLT hookers and linker RELRO quirks).
 */

static int g_started = 0;
static jclass g_entry_cls = NULL;
static jmethodID g_start_mid = NULL;

static int check_and_clear_exception(JNIEnv *env) {
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
        return 1;
    }
    return 0;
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

    JNIEnv *env = NULL;
    int attached = 0;
    jint env_res = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6);
    if (env_res == JNI_EDETACHED) {
        if ((*vm)->AttachCurrentThread(vm, &env, NULL) != JNI_OK || env == NULL) {
            return -1;
        }
        attached = 1;
    } else if (env_res != JNI_OK || env == NULL) {
        return -1;
    }

    int status = -1;
    if ((*env)->PushLocalFrame(env, 32) != JNI_OK) {
        check_and_clear_exception(env);
        goto detach;
    }

    // Reuse cached AgentEntry class if Agent_OnAttach is triggered more than once in the same process
    if (__atomic_load_n(&g_started, __ATOMIC_ACQUIRE) && g_entry_cls != NULL && g_start_mid != NULL) {
        jstring j_sock = (*env)->NewStringUTF(env, socket_name);
        if (j_sock != NULL && !check_and_clear_exception(env)) {
            (*env)->CallStaticVoidMethod(env, g_entry_cls, g_start_mid, j_sock);
            if (!check_and_clear_exception(env)) {
                status = 0;
            }
        }
        goto pop_frame;
    }

    // PathClassLoader works identically on Android 8+ (API 26+) without needing an opt_dir
    jobject parent_cl = get_app_class_loader(env);
    jclass pcl_cls = (*env)->FindClass(env, "dalvik/system/PathClassLoader");
    if (pcl_cls == NULL) {
        check_and_clear_exception(env);
        goto pop_frame;
    }

    jmethodID pcl_ctor = (*env)->GetMethodID(
        env, pcl_cls, "<init>",
        "(Ljava/lang/String;Ljava/lang/ClassLoader;)V");
    if (pcl_ctor == NULL) {
        check_and_clear_exception(env);
        goto pop_frame;
    }

    jstring j_dex = (*env)->NewStringUTF(env, dex_path);
    if (j_dex == NULL || check_and_clear_exception(env)) {
        goto pop_frame;
    }
    jobject loader = (*env)->NewObject(env, pcl_cls, pcl_ctor, j_dex, parent_cl);
    if (check_and_clear_exception(env) || loader == NULL) {
        goto pop_frame;
    }

    jmethodID load_cls = (*env)->GetMethodID(
        env, pcl_cls, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;");
    if (load_cls == NULL) {
        check_and_clear_exception(env);
        goto pop_frame;
    }

    jstring j_entry_name = (*env)->NewStringUTF(env, "dev.aui.agent.AgentEntry");
    if (j_entry_name == NULL || check_and_clear_exception(env)) {
        goto pop_frame;
    }
    jclass entry_cls = (jclass)(*env)->CallObjectMethod(env, loader, load_cls, j_entry_name);
    if (check_and_clear_exception(env) || entry_cls == NULL) {
        goto pop_frame;
    }

    jmethodID start_mid = (*env)->GetStaticMethodID(
        env, entry_cls, "start", "(Ljava/lang/String;)V");
    if (start_mid == NULL) {
        check_and_clear_exception(env);
        goto pop_frame;
    }

    jstring j_sock = (*env)->NewStringUTF(env, socket_name);
    if (j_sock == NULL || check_and_clear_exception(env)) {
        goto pop_frame;
    }
    (*env)->CallStaticVoidMethod(env, entry_cls, start_mid, j_sock);
    if (!check_and_clear_exception(env)) {
        jclass global_cls = (jclass)(*env)->NewGlobalRef(env, entry_cls);
        if (global_cls != NULL && !check_and_clear_exception(env)) {
            g_entry_cls = global_cls;
            g_start_mid = start_mid;
            __atomic_store_n(&g_started, 1, __ATOMIC_RELEASE);
        }
        status = 0;
    }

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
