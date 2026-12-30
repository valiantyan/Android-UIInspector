/*
 * Host-side ASan + UBSan unit tests for agent-native/jvmti_loader.c.
 * Compiles with desktop JDK <jni.h>/<jvmti.h> and mock JNI/JVMTI vtables so
 * zero Android runtime or NDK is required. Never linked into Android .so assets.
 */
#include <assert.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "jvmti_loader.c"

/* ---- Mock JNI / JVMTI object model ---- */

typedef enum {
    OBJ_CLASS = 1,
    OBJ_STRING = 2,
    OBJ_LOADER = 3,
    OBJ_HEAP_INST = 4,
    OBJ_ARRAY = 5,
    OBJ_APP = 6,
    OBJ_CL = 7
} MockObjKind;

typedef struct {
    MockObjKind kind;
    int id;
    jlong tag;
    int global_ref;
    int deleted_local;
    char text[600];
    int arr_len;
    jobject *arr_elems;
} MockObj;

typedef struct {
    int id;
    char name[64];
    char sig[128];
} MockMethod;

typedef struct {
    int id;
    char name[64];
    char sig[128];
} MockField;

#define MAX_MOCK_OBJS 4096
#define MAX_MOCK_HEAP 256

static pthread_mutex_t g_mock_mu = PTHREAD_MUTEX_INITIALIZER;
static MockObj *g_allocs[MAX_MOCK_OBJS];
static int g_alloc_count = 0;

/* Configurable mock behaviors */
static int g_mock_detached = 0;
static int g_mock_attach_count = 0;
static int g_mock_detach_count = 0;
static jvmtiError g_mock_add_caps_err = JVMTI_ERROR_NONE;
static int g_mock_dispose_count = 0;
static int g_mock_pcl_ctor_count = 0;
static int g_mock_register_natives_count = 0;
static int g_mock_start_calls = 0;
static int g_mock_supports_two_arg_start = 1;
static int g_mock_exception_pending = 0;
static int g_mock_fail_get_static_fid = 0;
static int g_mock_fail_get_static_obj = 0;
static int g_mock_utf_outstanding = 0;
static int g_mock_deallocate_outstanding = 0;
static int g_mock_local_refs_deleted = 0;
static char g_last_dex_for_pcl[600];
static char g_last_start_socket[600];
static char g_last_start_dex[600];
static int g_last_start_arity = 0;

/* Heap simulation */
static MockObj g_heap_objs[MAX_MOCK_HEAP];
static int g_heap_count = 0;
static jvmtiError g_mock_iter_err = JVMTI_ERROR_NONE;
static int g_mock_iter_partial_limit = -1;
static int g_mock_get_objects_calls = 0;
static volatile int g_active_heap_scanners = 0;
static volatile int g_concurrent_overlap_detected = 0;

static MockObj g_cls_activity_thread = {OBJ_CLASS, 1, 0, 1, 0, "android/app/ActivityThread", 0, NULL};
static MockObj g_cls_class_loader = {OBJ_CLASS, 2, 0, 1, 0, "java/lang/ClassLoader", 0, NULL};
static MockObj g_cls_pcl = {OBJ_CLASS, 3, 0, 1, 0, "dalvik/system/PathClassLoader", 0, NULL};
static MockObj g_cls_object = {OBJ_CLASS, 4, 0, 1, 0, "java/lang/Object", 0, NULL};
static MockObj g_cls_bridge = {OBJ_CLASS, 5, 0, 1, 0, "dev.aui.agent.NativeBridge", 0, NULL};
static MockObj g_cls_entry = {OBJ_CLASS, 6, 0, 1, 0, "dev.aui.agent.AgentEntry", 0, NULL};
static MockObj g_cls_target = {OBJ_CLASS, 7, 0, 1, 0, "com.demo.Target", 0, NULL};
static MockObj g_sys_cl = {OBJ_CL, 8, 0, 1, 0, "SystemClassLoader", 0, NULL};
static MockObj g_static_field_val = {OBJ_HEAP_INST, 9, 0, 1, 0, "StaticFieldValue", 0, NULL};

static MockMethod g_mid_sys_cl = {1, "getSystemClassLoader", "()Ljava/lang/ClassLoader;"};
static MockMethod g_mid_pcl_ctor = {2, "<init>", "(Ljava/lang/String;Ljava/lang/ClassLoader;)V"};
static MockMethod g_mid_load_cls = {3, "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;"};
static MockMethod g_mid_start2 = {4, "start", "(Ljava/lang/String;Ljava/lang/String;)V"};
static MockMethod g_mid_start1 = {5, "start", "(Ljava/lang/String;)V"};
static MockField g_fid_sample = {1, "sInstance", "Ljava/lang/Object;"};

static MockObj *alloc_mock_obj(MockObjKind kind) {
    pthread_mutex_lock(&g_mock_mu);
    assert(g_alloc_count < MAX_MOCK_OBJS);
    MockObj *o = (MockObj *)calloc(1, sizeof(MockObj));
    assert(o != NULL);
    o->kind = kind;
    o->id = 100 + g_alloc_count;
    g_allocs[g_alloc_count++] = o;
    pthread_mutex_unlock(&g_mock_mu);
    return o;
}

static void reset_all_state(void) {
    pthread_mutex_lock(&g_mock_mu);
    for (int i = 0; i < g_alloc_count; i++) {
        free(g_allocs[i]->arr_elems);
        free(g_allocs[i]);
    }
    g_alloc_count = 0;
    pthread_mutex_unlock(&g_mock_mu);

    g_started = 0;
    g_start_takes_dex = 0;
    g_entry_cls = NULL;
    g_start_mid = NULL;
    g_jvmti = NULL;
    g_can_tag = 0;
    g_tag_seq = 1000;
    g_init_lock = 0;
    g_heap_lock = 0;

    g_mock_detached = 0;
    g_mock_attach_count = 0;
    g_mock_detach_count = 0;
    g_mock_add_caps_err = JVMTI_ERROR_NONE;
    g_mock_dispose_count = 0;
    g_mock_pcl_ctor_count = 0;
    g_mock_register_natives_count = 0;
    g_mock_start_calls = 0;
    g_mock_supports_two_arg_start = 1;
    g_mock_exception_pending = 0;
    g_mock_fail_get_static_fid = 0;
    g_mock_fail_get_static_obj = 0;
    g_mock_utf_outstanding = 0;
    g_mock_deallocate_outstanding = 0;
    g_mock_local_refs_deleted = 0;
    g_last_dex_for_pcl[0] = '\0';
    g_last_start_socket[0] = '\0';
    g_last_start_dex[0] = '\0';
    g_last_start_arity = 0;

    g_heap_count = 0;
    g_mock_iter_err = JVMTI_ERROR_NONE;
    g_mock_iter_partial_limit = -1;
    g_mock_get_objects_calls = 0;
    g_active_heap_scanners = 0;
    g_concurrent_overlap_detected = 0;
}

static void setup_heap(int count) {
    assert(count >= 0 && count <= MAX_MOCK_HEAP);
    g_heap_count = count;
    for (int i = 0; i < count; i++) {
        memset(&g_heap_objs[i], 0, sizeof(MockObj));
        g_heap_objs[i].kind = OBJ_HEAP_INST;
        g_heap_objs[i].id = 1000 + i;
        g_heap_objs[i].tag = 0;
    }
}

/* ---- Mock JVMTI functions ---- */

static jvmtiError JNICALL mock_add_capabilities(jvmtiEnv *env, const jvmtiCapabilities *caps) {
    (void)env;
    assert(caps != NULL && caps->can_tag_objects == 1);
    return g_mock_add_caps_err;
}

static jvmtiError JNICALL mock_dispose_env(jvmtiEnv *env) {
    (void)env;
    pthread_mutex_lock(&g_mock_mu);
    g_mock_dispose_count++;
    pthread_mutex_unlock(&g_mock_mu);
    return JVMTI_ERROR_NONE;
}

static jvmtiError JNICALL mock_iterate_heap(
    jvmtiEnv *env,
    jint heap_filter,
    jclass klass,
    const jvmtiHeapCallbacks *callbacks,
    const void *user_data
) {
    (void)env;
    (void)klass;
    assert(heap_filter == JVMTI_HEAP_FILTER_TAGGED);
    assert(callbacks != NULL && callbacks->heap_iteration_callback != NULL);

    int prev = __atomic_fetch_add(&g_active_heap_scanners, 1, __ATOMIC_SEQ_CST);
    if (prev != 0) {
        __atomic_store_n(&g_concurrent_overlap_detected, 1, __ATOMIC_SEQ_CST);
    }

    int limit = (g_mock_iter_partial_limit >= 0 && g_mock_iter_partial_limit < g_heap_count)
                    ? g_mock_iter_partial_limit
                    : g_heap_count;
    for (int i = 0; i < limit; i++) {
        if (g_heap_objs[i].tag != 0) {
            continue; /* JVMTI_HEAP_FILTER_TAGGED skips already-tagged objects */
        }
        jint rc = callbacks->heap_iteration_callback(0, 64, &g_heap_objs[i].tag, -1, (void *)user_data);
        if (rc & JVMTI_VISIT_ABORT) {
            break;
        }
    }
    /* Keep g_active_heap_scanners == 1 until Deallocate or early return (checked if count==0). */
    TagCollectCtx *ctx = (TagCollectCtx *)user_data;
    if (ctx->count == 0) {
        __atomic_fetch_sub(&g_active_heap_scanners, 1, __ATOMIC_SEQ_CST);
    }
    return g_mock_iter_err;
}

static jvmtiError JNICALL mock_get_objects_with_tags(
    jvmtiEnv *env,
    jint tag_count,
    const jlong *tags,
    jint *count_ptr,
    jobject **object_result_ptr,
    jlong **tag_result_ptr
) {
    (void)env;
    (void)tag_result_ptr;
    assert(tag_count == 1 && tags != NULL);
    assert(__atomic_load_n(&g_active_heap_scanners, __ATOMIC_SEQ_CST) == 1);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_get_objects_calls++;
    pthread_mutex_unlock(&g_mock_mu);

    jlong want = tags[0];
    int found = 0;
    for (int i = 0; i < g_heap_count; i++) {
        if (g_heap_objs[i].tag == want) {
            found++;
        }
    }
    *count_ptr = found;
    if (found == 0) {
        *object_result_ptr = NULL;
        __atomic_fetch_sub(&g_active_heap_scanners, 1, __ATOMIC_SEQ_CST);
        return JVMTI_ERROR_NONE;
    }
    jobject *arr = (jobject *)malloc((size_t)found * sizeof(jobject));
    assert(arr != NULL);
    int idx = 0;
    for (int i = 0; i < g_heap_count; i++) {
        if (g_heap_objs[i].tag == want) {
            arr[idx++] = (jobject)&g_heap_objs[i];
        }
    }
    *object_result_ptr = arr;
    pthread_mutex_lock(&g_mock_mu);
    g_mock_deallocate_outstanding++;
    pthread_mutex_unlock(&g_mock_mu);
    return JVMTI_ERROR_NONE;
}

static jvmtiError JNICALL mock_set_tag(jvmtiEnv *env, jobject object, jlong tag) {
    (void)env;
    assert(__atomic_load_n(&g_active_heap_scanners, __ATOMIC_SEQ_CST) == 1);
    MockObj *o = (MockObj *)object;
    assert(o != NULL);
    o->tag = tag;
    return JVMTI_ERROR_NONE;
}

static jvmtiError JNICALL mock_deallocate(jvmtiEnv *env, unsigned char *mem) {
    (void)env;
    assert(mem != NULL);
    free(mem);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_deallocate_outstanding--;
    pthread_mutex_unlock(&g_mock_mu);
    __atomic_fetch_sub(&g_active_heap_scanners, 1, __ATOMIC_SEQ_CST);
    return JVMTI_ERROR_NONE;
}

/* ---- Mock JNIEnv functions ---- */

static jboolean JNICALL mock_exception_check(JNIEnv *env) {
    (void)env;
    return g_mock_exception_pending ? JNI_TRUE : JNI_FALSE;
}

static void JNICALL mock_exception_clear(JNIEnv *env) {
    (void)env;
    g_mock_exception_pending = 0;
}

static jint JNICALL mock_push_local_frame(JNIEnv *env, jint capacity) {
    (void)env;
    assert(capacity > 0);
    return JNI_OK;
}

static jobject JNICALL mock_pop_local_frame(JNIEnv *env, jobject result) {
    (void)env;
    return result;
}

static void JNICALL mock_delete_local_ref(JNIEnv *env, jobject obj) {
    (void)env;
    assert(obj != NULL);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_local_refs_deleted++;
    pthread_mutex_unlock(&g_mock_mu);
}

static jobject JNICALL mock_new_global_ref(JNIEnv *env, jobject obj) {
    (void)env;
    MockObj *src = (MockObj *)obj;
    assert(src != NULL);
    MockObj *g = alloc_mock_obj(src->kind);
    g->global_ref = 1;
    memcpy(g->text, src->text, sizeof(g->text));
    return (jobject)g;
}

static jclass JNICALL mock_find_class(JNIEnv *env, const char *name) {
    (void)env;
    if (strcmp(name, "android/app/ActivityThread") == 0) return (jclass)&g_cls_activity_thread;
    if (strcmp(name, "java/lang/ClassLoader") == 0) return (jclass)&g_cls_class_loader;
    if (strcmp(name, "dalvik/system/PathClassLoader") == 0) return (jclass)&g_cls_pcl;
    if (strcmp(name, "java/lang/Object") == 0) return (jclass)&g_cls_object;
    return NULL;
}

static jmethodID JNICALL mock_get_static_method_id(
    JNIEnv *env, jclass cls, const char *name, const char *sig
) {
    (void)env;
    MockObj *c = (MockObj *)cls;
    if (c == &g_cls_activity_thread && strcmp(name, "currentApplication") == 0) {
        return NULL; /* Force fallback to ClassLoader.getSystemClassLoader() */
    }
    if (c == &g_cls_class_loader && strcmp(name, "getSystemClassLoader") == 0) {
        return (jmethodID)&g_mid_sys_cl;
    }
    if (c == &g_cls_entry || (c != NULL && strcmp(c->text, "dev.aui.agent.AgentEntry") == 0)) {
        if (strcmp(name, "start") == 0 && strcmp(sig, "(Ljava/lang/String;Ljava/lang/String;)V") == 0) {
            if (!g_mock_supports_two_arg_start) {
                g_mock_exception_pending = 1;
                return NULL;
            }
            return (jmethodID)&g_mid_start2;
        }
        if (strcmp(name, "start") == 0 && strcmp(sig, "(Ljava/lang/String;)V") == 0) {
            return (jmethodID)&g_mid_start1;
        }
    }
    return NULL;
}

static jmethodID JNICALL mock_get_method_id(
    JNIEnv *env, jclass cls, const char *name, const char *sig
) {
    (void)env;
    MockObj *c = (MockObj *)cls;
    if (c == &g_cls_pcl && strcmp(name, "<init>") == 0 &&
        strcmp(sig, "(Ljava/lang/String;Ljava/lang/ClassLoader;)V") == 0) {
        return (jmethodID)&g_mid_pcl_ctor;
    }
    if (c == &g_cls_pcl && strcmp(name, "loadClass") == 0) {
        return (jmethodID)&g_mid_load_cls;
    }
    return NULL;
}

static jobject JNICALL mock_call_static_object_method(
    JNIEnv *env, jclass cls, jmethodID mid, ...
) {
    (void)env;
    (void)cls;
    if (mid == (jmethodID)&g_mid_sys_cl) {
        return (jobject)&g_sys_cl;
    }
    return NULL;
}

static jstring JNICALL mock_new_string_utf(JNIEnv *env, const char *utf) {
    (void)env;
    assert(utf != NULL);
    MockObj *s = alloc_mock_obj(OBJ_STRING);
    size_t len = strlen(utf);
    assert(len < sizeof(s->text));
    memcpy(s->text, utf, len + 1);
    return (jstring)s;
}

static const char *JNICALL mock_get_string_utf_chars(JNIEnv *env, jstring str, jboolean *isCopy) {
    (void)env;
    if (isCopy != NULL) *isCopy = JNI_TRUE;
    MockObj *s = (MockObj *)str;
    assert(s != NULL && s->kind == OBJ_STRING);
    size_t len = strlen(s->text);
    char *dup = (char *)malloc(len + 1);
    assert(dup != NULL);
    memcpy(dup, s->text, len + 1);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_utf_outstanding++;
    pthread_mutex_unlock(&g_mock_mu);
    return dup;
}

static void JNICALL mock_release_string_utf_chars(JNIEnv *env, jstring str, const char *chars) {
    (void)env;
    (void)str;
    assert(chars != NULL);
    free((void *)chars);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_utf_outstanding--;
    pthread_mutex_unlock(&g_mock_mu);
}

static jobject JNICALL mock_new_object(JNIEnv *env, jclass cls, jmethodID mid, ...) {
    (void)env;
    assert(cls == (jclass)&g_cls_pcl && mid == (jmethodID)&g_mid_pcl_ctor);
    va_list ap;
    va_start(ap, mid);
    MockObj *j_dex = (MockObj *)va_arg(ap, jobject);
    jobject parent_cl = va_arg(ap, jobject);
    va_end(ap);
    assert(j_dex != NULL && j_dex->kind == OBJ_STRING);
    assert(parent_cl == (jobject)&g_sys_cl);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_pcl_ctor_count++;
    snprintf(g_last_dex_for_pcl, sizeof(g_last_dex_for_pcl), "%s", j_dex->text);
    pthread_mutex_unlock(&g_mock_mu);
    return (jobject)alloc_mock_obj(OBJ_LOADER);
}

static jobject JNICALL mock_call_object_method(JNIEnv *env, jobject obj, jmethodID mid, ...) {
    (void)env;
    (void)obj;
    assert(mid == (jmethodID)&g_mid_load_cls);
    va_list ap;
    va_start(ap, mid);
    MockObj *cls_name = (MockObj *)va_arg(ap, jobject);
    va_end(ap);
    assert(cls_name != NULL && cls_name->kind == OBJ_STRING);
    if (strcmp(cls_name->text, "dev.aui.agent.NativeBridge") == 0) {
        return (jobject)&g_cls_bridge;
    }
    if (strcmp(cls_name->text, "dev.aui.agent.AgentEntry") == 0) {
        return (jobject)&g_cls_entry;
    }
    return NULL;
}

static void JNICALL mock_call_static_void_method(JNIEnv *env, jclass cls, jmethodID mid, ...) {
    (void)env;
    (void)cls;
    va_list ap;
    va_start(ap, mid);
    if (mid == (jmethodID)&g_mid_start2) {
        MockObj *sock = (MockObj *)va_arg(ap, jobject);
        MockObj *dex = (MockObj *)va_arg(ap, jobject);
        assert(sock != NULL && dex != NULL);
        pthread_mutex_lock(&g_mock_mu);
        g_mock_start_calls++;
        g_last_start_arity = 2;
        snprintf(g_last_start_socket, sizeof(g_last_start_socket), "%s", sock->text);
        snprintf(g_last_start_dex, sizeof(g_last_start_dex), "%s", dex->text);
        pthread_mutex_unlock(&g_mock_mu);
    } else if (mid == (jmethodID)&g_mid_start1) {
        MockObj *sock = (MockObj *)va_arg(ap, jobject);
        assert(sock != NULL);
        pthread_mutex_lock(&g_mock_mu);
        g_mock_start_calls++;
        g_last_start_arity = 1;
        snprintf(g_last_start_socket, sizeof(g_last_start_socket), "%s", sock->text);
        g_last_start_dex[0] = '\0';
        pthread_mutex_unlock(&g_mock_mu);
    } else {
        assert(0 && "unexpected CallStaticVoidMethod");
    }
    va_end(ap);
}

static jint JNICALL mock_register_natives(
    JNIEnv *env, jclass cls, const JNINativeMethod *methods, jint nMethods
) {
    (void)env;
    assert(cls == (jclass)&g_cls_bridge);
    assert(nMethods == 2 && methods != NULL);
    assert(methods[0].fnPtr == (void *)native_get_static_object_field);
    assert(methods[1].fnPtr == (void *)native_find_instances_of_class);
    pthread_mutex_lock(&g_mock_mu);
    g_mock_register_natives_count++;
    pthread_mutex_unlock(&g_mock_mu);
    return JNI_OK;
}

static jfieldID JNICALL mock_get_static_field_id(
    JNIEnv *env, jclass cls, const char *name, const char *sig
) {
    (void)env;
    (void)cls;
    if (g_mock_fail_get_static_fid) {
        g_mock_exception_pending = 1;
        return NULL;
    }
    if (strcmp(name, "sInstance") == 0 && strcmp(sig, "Ljava/lang/Object;") == 0) {
        return (jfieldID)&g_fid_sample;
    }
    return NULL;
}

static jobject JNICALL mock_get_static_object_field(JNIEnv *env, jclass cls, jfieldID fid) {
    (void)env;
    (void)cls;
    if (g_mock_fail_get_static_obj) {
        g_mock_exception_pending = 1;
        return NULL;
    }
    if (fid == (jfieldID)&g_fid_sample) {
        return (jobject)&g_static_field_val;
    }
    return NULL;
}

static jobjectArray JNICALL mock_new_object_array(
    JNIEnv *env, jsize length, jclass elemClass, jobject initElem
) {
    (void)env;
    (void)initElem;
    assert(elemClass == (jclass)&g_cls_object);
    assert(length >= 0);
    MockObj *a = alloc_mock_obj(OBJ_ARRAY);
    a->arr_len = length;
    a->arr_elems = (jobject *)calloc((size_t)length, sizeof(jobject));
    assert(a->arr_elems != NULL);
    return (jobjectArray)a;
}

static void JNICALL mock_set_object_array_element(
    JNIEnv *env, jobjectArray array, jsize index, jobject val
) {
    (void)env;
    MockObj *a = (MockObj *)array;
    assert(a != NULL && a->kind == OBJ_ARRAY);
    assert(index >= 0 && index < a->arr_len);
    a->arr_elems[index] = val;
}

/* ---- Mock JavaVM ---- */

static struct JNINativeInterface_ g_jni_vtable;
static JNIEnv g_jni_env = &g_jni_vtable;
static jvmtiInterface_1 g_jvmti_vtable;
static jvmtiEnv g_jvmti_env = &g_jvmti_vtable;
static struct JNIInvokeInterface_ g_vm_vtable;
static JavaVM g_vm = &g_vm_vtable;

static jint JNICALL mock_get_env(JavaVM *vm, void **penv, jint version) {
    (void)vm;
    if (version == JVMTI_VERSION_1_2) {
        *penv = (void *)&g_jvmti_env;
        return JNI_OK;
    }
    if (version == JNI_VERSION_1_6) {
        if (g_mock_detached) {
            *penv = NULL;
            return JNI_EDETACHED;
        }
        *penv = (void *)&g_jni_env;
        return JNI_OK;
    }
    return JNI_EVERSION;
}

static jint JNICALL mock_attach_current_thread(JavaVM *vm, void **penv, void *args) {
    (void)vm;
    (void)args;
    pthread_mutex_lock(&g_mock_mu);
    g_mock_attach_count++;
    pthread_mutex_unlock(&g_mock_mu);
    *penv = (void *)&g_jni_env;
    return JNI_OK;
}

static jint JNICALL mock_detach_current_thread(JavaVM *vm) {
    (void)vm;
    pthread_mutex_lock(&g_mock_mu);
    g_mock_detach_count++;
    pthread_mutex_unlock(&g_mock_mu);
    return JNI_OK;
}

static void init_mock_vtables(void) {
    memset(&g_jni_vtable, 0, sizeof(g_jni_vtable));
    g_jni_vtable.ExceptionCheck = mock_exception_check;
    g_jni_vtable.ExceptionClear = mock_exception_clear;
    g_jni_vtable.PushLocalFrame = mock_push_local_frame;
    g_jni_vtable.PopLocalFrame = mock_pop_local_frame;
    g_jni_vtable.DeleteLocalRef = mock_delete_local_ref;
    g_jni_vtable.NewGlobalRef = mock_new_global_ref;
    g_jni_vtable.FindClass = mock_find_class;
    g_jni_vtable.GetStaticMethodID = mock_get_static_method_id;
    g_jni_vtable.GetMethodID = mock_get_method_id;
    g_jni_vtable.CallStaticObjectMethod = mock_call_static_object_method;
    g_jni_vtable.CallStaticVoidMethod = mock_call_static_void_method;
    g_jni_vtable.CallObjectMethod = mock_call_object_method;
    g_jni_vtable.NewObject = mock_new_object;
    g_jni_vtable.NewStringUTF = mock_new_string_utf;
    g_jni_vtable.GetStringUTFChars = mock_get_string_utf_chars;
    g_jni_vtable.ReleaseStringUTFChars = mock_release_string_utf_chars;
    g_jni_vtable.RegisterNatives = mock_register_natives;
    g_jni_vtable.GetStaticFieldID = mock_get_static_field_id;
    g_jni_vtable.GetStaticObjectField = mock_get_static_object_field;
    g_jni_vtable.NewObjectArray = mock_new_object_array;
    g_jni_vtable.SetObjectArrayElement = mock_set_object_array_element;

    memset(&g_jvmti_vtable, 0, sizeof(g_jvmti_vtable));
    g_jvmti_vtable.AddCapabilities = mock_add_capabilities;
    g_jvmti_vtable.DisposeEnvironment = mock_dispose_env;
    g_jvmti_vtable.IterateThroughHeap = mock_iterate_heap;
    g_jvmti_vtable.GetObjectsWithTags = mock_get_objects_with_tags;
    g_jvmti_vtable.SetTag = mock_set_tag;
    g_jvmti_vtable.Deallocate = mock_deallocate;

    memset(&g_vm_vtable, 0, sizeof(g_vm_vtable));
    g_vm_vtable.GetEnv = mock_get_env;
    g_vm_vtable.AttachCurrentThread = mock_attach_current_thread;
    g_vm_vtable.DetachCurrentThread = mock_detach_current_thread;
}

/* ---- Test cases ---- */

static void test_options_parsing_boundaries(void) {
    reset_all_state();

    /* NULL / empty / missing separator / empty side */
    assert(Agent_OnAttach(NULL, (char *)"/a.dex:s", NULL) == JNI_ERR);
    assert(Agent_OnAttach(&g_vm, NULL, NULL) == JNI_ERR);
    assert(Agent_OnAttach(&g_vm, (char *)"", NULL) == JNI_ERR);
    assert(Agent_OnAttach(&g_vm, (char *)"/data/only_dex_no_colon", NULL) == JNI_ERR);
    assert(Agent_OnAttach(&g_vm, (char *)":only_socket", NULL) == JNI_ERR);
    assert(Agent_OnAttach(&g_vm, (char *)"/data/a.dex:", NULL) == JNI_ERR);
    assert(g_mock_pcl_ctor_count == 0);

    /* Over-length dex_path (512 chars >= sizeof(dex_path)) rejected without overflow */
    char over_dex[600];
    memset(over_dex, 'd', 512);
    strcpy(over_dex + 512, ":aui_1");
    assert(Agent_OnAttach(&g_vm, over_dex, NULL) == JNI_ERR);

    /* Over-length socket_name (128 chars >= sizeof(socket_name)) rejected without overflow */
    char over_sock[200];
    strcpy(over_sock, "/data/a.dex:");
    memset(over_sock + 12, 's', 128);
    over_sock[12 + 128] = '\0';
    assert(Agent_OnAttach(&g_vm, over_sock, NULL) == JNI_ERR);

    /* Exact maximum boundary: dex_path = 511 chars, socket_name = 127 chars -> JNI_OK */
    char exact_max[511 + 1 + 127 + 1];
    memset(exact_max, 'x', 511);
    exact_max[511] = ':';
    memset(exact_max + 512, 'y', 127);
    exact_max[511 + 1 + 127] = '\0';
    assert(Agent_OnAttach(&g_vm, exact_max, NULL) == JNI_OK);
    assert(strlen(g_last_dex_for_pcl) == 511);
    assert(strlen(g_last_start_socket) == 127);
    assert(strlen(g_last_start_dex) == 511);

    /* Extra colon separator: splits at first ':', preserves remainder cleanly without UB */
    reset_all_state();
    assert(Agent_OnAttach(&g_vm, (char *)"/data/a.dex:aui_42:extra", NULL) == JNI_OK);
    assert(strcmp(g_last_dex_for_pcl, "/data/a.dex") == 0);
    assert(strcmp(g_last_start_socket, "aui_42:extra") == 0);
    assert(strcmp(g_last_start_dex, "/data/a.dex") == 0);
}

static void test_add_capabilities_failure_disposes_env(void) {
    reset_all_state();
    g_mock_add_caps_err = JVMTI_ERROR_NOT_AVAILABLE;

    assert(Agent_OnAttach(&g_vm, (char *)"/data/aui.dex:aui_99", NULL) == JNI_OK);
    assert(g_mock_dispose_count == 1);
    assert(g_jvmti == NULL);
    assert(g_can_tag == 0);

    /* With JVMTI tagging unavailable, heap scan must safely return NULL */
    setup_heap(5);
    assert(native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 10) == NULL);
    assert(g_mock_get_objects_calls == 0);
}

static void *attach_worker(void *arg) {
    (void)arg;
    jint rc = Agent_OnAttach(&g_vm, (char *)"/data/aui_abc.dex:aui_mt", NULL);
    assert(rc == JNI_OK);
    return NULL;
}

static void test_idempotent_repeat_and_concurrent_attach(void) {
    /* 1. Detached thread attaches & detaches; repeat attach reuses cached entry class */
    reset_all_state();
    g_mock_detached = 1;
    assert(Agent_OnAttach(&g_vm, (char *)"/data/aui_v1.dex:aui_100", NULL) == JNI_OK);
    assert(g_mock_attach_count == 1);
    assert(g_mock_detach_count == 1);
    assert(g_mock_pcl_ctor_count == 1);
    assert(g_mock_register_natives_count == 1);
    assert(g_mock_start_calls == 1);
    assert(g_last_start_arity == 2);

    assert(Agent_OnAttach(&g_vm, (char *)"/data/aui_v1.dex:aui_200", NULL) == JNI_OK);
    assert(g_mock_attach_count == 2);
    assert(g_mock_detach_count == 2);
    assert(g_mock_pcl_ctor_count == 1); /* PathClassLoader NOT recreated */
    assert(g_mock_register_natives_count == 1); /* RegisterNatives NOT repeated */
    assert(g_mock_start_calls == 2);
    assert(strcmp(g_last_start_socket, "aui_200") == 0);

    /* 2. Legacy 1-arg AgentEntry.start(String) fallback + idempotent reuse */
    reset_all_state();
    g_mock_supports_two_arg_start = 0;
    assert(Agent_OnAttach(&g_vm, (char *)"/data/legacy.dex:aui_old1", NULL) == JNI_OK);
    assert(g_last_start_arity == 1);
    assert(strcmp(g_last_start_socket, "aui_old1") == 0);
    assert(Agent_OnAttach(&g_vm, (char *)"/data/legacy.dex:aui_old2", NULL) == JNI_OK);
    assert(g_mock_pcl_ctor_count == 1);
    assert(g_last_start_arity == 1);
    assert(strcmp(g_last_start_socket, "aui_old2") == 0);

    /* 3. Multi-threaded concurrent Agent_OnAttach initializes PathClassLoader exactly once */
    reset_all_state();
    pthread_t threads[4];
    for (int i = 0; i < 4; i++) {
        assert(pthread_create(&threads[i], NULL, attach_worker, NULL) == 0);
    }
    for (int i = 0; i < 4; i++) {
        assert(pthread_join(threads[i], NULL) == 0);
    }
    assert(g_mock_pcl_ctor_count == 1);
    assert(g_mock_register_natives_count == 1);
    assert(g_mock_start_calls == 4);
}

static void *heap_scan_worker(void *arg) {
    (void)arg;
    for (int i = 0; i < 25; i++) {
        jobjectArray arr = native_find_instances_of_class(
            &g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 16);
        assert(arr != NULL);
        MockObj *a = (MockObj *)arr;
        assert(a->arr_len == 16);
    }
    return NULL;
}

static void test_heap_scan_boundaries_and_spinlock_mutual_exclusion(void) {
    reset_all_state();
    assert(Agent_OnAttach(&g_vm, (char *)"/data/aui.dex:aui_heap", NULL) == JNI_OK);

    /* Null target class -> NULL */
    assert(native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, NULL, 10) == NULL);

    /* Empty heap -> NULL without calling GetObjectsWithTags */
    setup_heap(0);
    assert(native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 10) == NULL);
    assert(g_mock_get_objects_calls == 0);

    /* max_count <= 0 clamped to 1 */
    setup_heap(5);
    jobjectArray one = native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 0);
    assert(one != NULL && ((MockObj *)one)->arr_len == 1);
    jobjectArray neg = native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, -7);
    assert(neg != NULL && ((MockObj *)neg)->arr_len == 1);

    /* max_count > 128 clamped to 128 on 200-object heap, all tags cleared & buffer deallocated */
    setup_heap(200);
    jobjectArray capped = native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 500);
    assert(capped != NULL && ((MockObj *)capped)->arr_len == 128);
    assert(g_mock_deallocate_outstanding == 0);
    for (int i = 0; i < 200; i++) {
        assert(g_heap_objs[i].tag == 0);
    }

    /* Partial IterateThroughHeap error still untags all tagged objects and frees buffer */
    setup_heap(10);
    g_mock_iter_err = JVMTI_ERROR_INTERNAL;
    g_mock_iter_partial_limit = 4;
    int del_before = g_mock_local_refs_deleted;
    assert(native_find_instances_of_class(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, 10) == NULL);
    assert(g_mock_deallocate_outstanding == 0);
    assert(g_mock_local_refs_deleted == del_before + 4);
    for (int i = 0; i < 10; i++) {
        assert(g_heap_objs[i].tag == 0);
    }
    g_mock_iter_err = JVMTI_ERROR_NONE;
    g_mock_iter_partial_limit = -1;

    /* Concurrent spinlock mutual exclusion across 4 pthreads x 25 scans */
    setup_heap(32);
    pthread_t workers[4];
    for (int i = 0; i < 4; i++) {
        assert(pthread_create(&workers[i], NULL, heap_scan_worker, NULL) == 0);
    }
    for (int i = 0; i < 4; i++) {
        assert(pthread_join(workers[i], NULL) == 0);
    }
    assert(g_concurrent_overlap_detected == 0);
    assert(g_mock_deallocate_outstanding == 0);
    for (int i = 0; i < 32; i++) {
        assert(g_heap_objs[i].tag == 0);
    }
}

static void test_static_object_field_and_utf_cleanup(void) {
    reset_all_state();
    jstring j_name = mock_new_string_utf(&g_jni_env, "sInstance");
    jstring j_sig = mock_new_string_utf(&g_jni_env, "Ljava/lang/Object;");

    /* Null argument guards */
    assert(native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, NULL, j_name, j_sig) == NULL);
    assert(native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, NULL, j_sig) == NULL);
    assert(native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, j_name, NULL) == NULL);

    /* Happy path + zero UTF string leak */
    jobject val = native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, j_name, j_sig);
    assert(val == (jobject)&g_static_field_val);
    assert(g_mock_utf_outstanding == 0);

    /* Exception on GetStaticFieldID / GetStaticObjectField clears exception & releases UTF strings */
    g_mock_fail_get_static_fid = 1;
    assert(native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, j_name, j_sig) == NULL);
    assert(g_mock_exception_pending == 0);
    assert(g_mock_utf_outstanding == 0);

    g_mock_fail_get_static_fid = 0;
    g_mock_fail_get_static_obj = 1;
    assert(native_get_static_object_field(&g_jni_env, (jclass)&g_cls_bridge, (jclass)&g_cls_target, j_name, j_sig) == NULL);
    assert(g_mock_exception_pending == 0);
    assert(g_mock_utf_outstanding == 0);
}

int main(void) {
    init_mock_vtables();
    test_options_parsing_boundaries();
    test_add_capabilities_failure_disposes_env();
    test_idempotent_repeat_and_concurrent_attach();
    test_heap_scan_boundaries_and_spinlock_mutual_exclusion();
    test_static_object_field_and_utf_cleanup();
    reset_all_state();
#if defined(__SANITIZE_ADDRESS__)
    printf("test_jvmti_loader_host passed (5 test suites, ASan+UBSan)\n");
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
    printf("test_jvmti_loader_host passed (5 test suites, ASan+UBSan)\n");
#else
    printf("test_jvmti_loader_host passed (5 test suites, UBSan+GuardMalloc)\n");
#endif
#else
    printf("test_jvmti_loader_host passed (5 test suites, UBSan+GuardMalloc)\n");
#endif
    return 0;
}
