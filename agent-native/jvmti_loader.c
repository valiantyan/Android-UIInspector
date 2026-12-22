#include <jni.h>
#include <stddef.h>

/*
 * Zero-PLT JVMTI bootstrap loader:
 * Uses only stack buffers + inline loops + JNI vtable calls so Agent_OnAttach
 * makes ZERO libc/liblog PLT calls (immune to in-app PLT hookers and linker RELRO quirks).
 */

static void clear_if_exception(JNIEnv *env) {
    if ((*env)->ExceptionCheck(env)) {
        (*env)->ExceptionClear(env);
    }
}

static jobject get_app_class_loader(JNIEnv *env) {
    jclass at_cls = (*env)->FindClass(env, "android/app/ActivityThread");
    if (at_cls != NULL) {
        jmethodID cur_app = (*env)->GetStaticMethodID(
            env, at_cls, "currentApplication", "()Landroid/app/Application;");
        if (cur_app != NULL) {
            jobject app = (*env)->CallStaticObjectMethod(env, at_cls, cur_app);
            clear_if_exception(env);
            if (app != NULL) {
                jclass ctx_cls = (*env)->GetObjectClass(env, app);
                jmethodID get_cl = (*env)->GetMethodID(
                    env, ctx_cls, "getClassLoader", "()Ljava/lang/ClassLoader;");
                if (get_cl != NULL) {
                    jobject cl = (*env)->CallObjectMethod(env, app, get_cl);
                    clear_if_exception(env);
                    if (cl != NULL) {
                        return cl;
                    }
                }
            }
        }
    }
    clear_if_exception(env);

    jclass cl_cls = (*env)->FindClass(env, "java/lang/ClassLoader");
    if (cl_cls == NULL) {
        clear_if_exception(env);
        return NULL;
    }
    jmethodID sys_cl = (*env)->GetStaticMethodID(
        env, cl_cls, "getSystemClassLoader", "()Ljava/lang/ClassLoader;");
    if (sys_cl == NULL) {
        clear_if_exception(env);
        return NULL;
    }
    jobject sys = (*env)->CallStaticObjectMethod(env, cl_cls, sys_cl);
    clear_if_exception(env);
    return sys;
}

static int load_and_start(JavaVM *vm, const char *options) {
    if (vm == NULL || options == NULL || options[0] == '\0') {
        return -1;
    }

    char dex_path[512];
    char opt_dir[512];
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

    // Derive opt_dir from parent folder of dex_path
    size_t last_slash = 0;
    for (size_t i = 0; i < sep_idx; i++) {
        opt_dir[i] = dex_path[i];
        if (dex_path[i] == '/') {
            last_slash = i;
        }
    }
    opt_dir[last_slash > 0 ? last_slash : sep_idx] = '\0';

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

    jobject parent_cl = get_app_class_loader(env);
    jclass dcl_cls = (*env)->FindClass(env, "dalvik/system/DexClassLoader");
    if (dcl_cls == NULL) {
        clear_if_exception(env);
        goto cleanup;
    }

    jmethodID dcl_ctor = (*env)->GetMethodID(
        env, dcl_cls, "<init>",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/ClassLoader;)V");
    if (dcl_ctor == NULL) {
        clear_if_exception(env);
        goto cleanup;
    }

    jstring j_dex = (*env)->NewStringUTF(env, dex_path);
    jstring j_opt = (*env)->NewStringUTF(env, opt_dir);
    jobject loader = (*env)->NewObject(env, dcl_cls, dcl_ctor, j_dex, j_opt, NULL, parent_cl);
    clear_if_exception(env);
    if (loader == NULL) goto cleanup;

    jmethodID load_cls = (*env)->GetMethodID(
        env, dcl_cls, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;");
    if (load_cls == NULL) {
        clear_if_exception(env);
        goto cleanup;
    }

    jstring j_entry_name = (*env)->NewStringUTF(env, "dev.aui.agent.AgentEntry");
    jclass entry_cls = (jclass)(*env)->CallObjectMethod(env, loader, load_cls, j_entry_name);
    clear_if_exception(env);
    if (entry_cls == NULL) goto cleanup;

    jmethodID start_mid = (*env)->GetStaticMethodID(
        env, entry_cls, "start", "(Ljava/lang/String;)V");
    if (start_mid == NULL) {
        clear_if_exception(env);
        goto cleanup;
    }

    jstring j_sock = (*env)->NewStringUTF(env, socket_name);
    (*env)->CallStaticVoidMethod(env, entry_cls, start_mid, j_sock);
    clear_if_exception(env);

cleanup:
    if (attached) {
        (*vm)->DetachCurrentThread(vm);
    }
    return 0;
}

__attribute__((visibility("default")))
JNIEXPORT jint JNICALL Agent_OnAttach(JavaVM *vm, char *options, void *reserved) {
    (void)reserved;
    load_and_start(vm, options);
    return JNI_OK;
}

__attribute__((visibility("default")))
JNIEXPORT jint JNICALL Agent_OnLoad(JavaVM *vm, char *options, void *reserved) {
    (void)reserved;
    load_and_start(vm, options);
    return JNI_OK;
}
