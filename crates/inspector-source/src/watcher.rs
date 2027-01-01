use crate::cache::fnv1a_64;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Result of inspecting `.git/HEAD` + `.git/index` metadata for fast freshness verification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GitFingerprint {
    pub present: bool,
    pub hash: u64,
}

/// Computes a fast, zero-subprocess fingerprint of `.git/HEAD` (plus resolved symbolic ref if any)
/// and `.git/index` (size + nanosecond mtime). Returns `present = false` outside Git repos.
pub(crate) fn compute_git_fingerprint(root: &Path) -> GitFingerprint {
    let git_entry = root.join(".git");
    let git_dir = if git_entry.is_dir() {
        git_entry
    } else if git_entry.is_file() {
        // Git worktree / submodule `.git` file containing `gitdir: <path>`
        let Ok(txt) = fs::read_to_string(&git_entry) else {
            return GitFingerprint {
                present: false,
                hash: 0,
            };
        };
        let Some(raw) = txt.trim().strip_prefix("gitdir:") else {
            return GitFingerprint {
                present: false,
                hash: 0,
            };
        };
        let p = PathBuf::from(raw.trim());
        if p.is_absolute() { p } else { root.join(p) }
    } else {
        return GitFingerprint {
            present: false,
            hash: 0,
        };
    };

    let head_path = git_dir.join("HEAD");
    let Ok(head_bytes) = fs::read(&head_path) else {
        return GitFingerprint {
            present: false,
            hash: 0,
        };
    };

    let mut acc = Vec::with_capacity(256);
    acc.extend_from_slice(&head_bytes);
    if let Ok(head_str) = std::str::from_utf8(&head_bytes)
        && let Some(ref_rel) = head_str.trim().strip_prefix("ref:")
    {
        let ref_rel = ref_rel.trim();
        let ref_path = git_dir.join(ref_rel);
        if let Ok(ref_bytes) = fs::read(&ref_path) {
            acc.extend_from_slice(&ref_bytes);
        } else if let Ok(packed) = fs::metadata(git_dir.join("packed-refs")) {
            let (s, ns) = metadata_mtime(&packed);
            acc.extend_from_slice(&packed.len().to_le_bytes());
            acc.extend_from_slice(&s.to_le_bytes());
            acc.extend_from_slice(&ns.to_le_bytes());
        }
    }

    if let Ok(index_meta) = fs::metadata(git_dir.join("index")) {
        let (s, ns) = metadata_mtime(&index_meta);
        acc.extend_from_slice(&index_meta.len().to_le_bytes());
        acc.extend_from_slice(&s.to_le_bytes());
        acc.extend_from_slice(&ns.to_le_bytes());
    }

    GitFingerprint {
        present: true,
        hash: fnv1a_64(&acc),
    }
}

pub(crate) fn metadata_mtime(meta: &fs::Metadata) -> (i64, u32) {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
            Err(_) => (0, 0),
        },
        Err(_) => (0, 0),
    }
}

pub(crate) fn dir_mtime(path: &Path) -> Option<(i64, u32)> {
    fs::metadata(path).ok().map(|m| metadata_mtime(&m))
}

/// Event batch delivered by the OS filesystem watcher.
#[derive(Debug)]
pub(crate) struct WatchEventBatch {
    pub changed_paths: Vec<PathBuf>,
    pub rescan_dirs: Vec<PathBuf>,
}

type WatchCallback = Arc<dyn Fn(WatchEventBatch) + Send + Sync + 'static>;

/// Native OS filesystem watcher handle.
/// - macOS: uses CoreServices `FSEventStreamCreate` + `FSEventStreamSetDispatchQueue` (zero idle
///   OS threads, synchronous `dispatch_sync_f` teardown barrier on `Drop` for zero UAF/FD leaks).
/// - Other platforms: safe no-op degradation (relying on Git + parallel dir `mtime` verification).
pub(crate) struct FsWatcher {
    #[cfg(target_os = "macos")]
    inner: Option<macos_fsevents::MacFsWatcher>,
    #[cfg(not(target_os = "macos"))]
    _marker: (),
}

impl std::fmt::Debug for FsWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsWatcher")
            .field("active", &self.is_active())
            .finish()
    }
}

impl FsWatcher {
    pub(crate) fn start(root: &Path, callback: WatchCallback) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            macos_fsevents::MacFsWatcher::start(root, callback).map(|w| Self { inner: Some(w) })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (root, callback);
            None
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.inner.is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    pub(crate) fn stop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if let Some(mut w) = self.inner.take() {
                w.stop();
            }
        }
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "macos")]
mod macos_fsevents {
    use super::*;
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::ptr;

    type CFAllocatorRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFTypeRef = *const c_void;
    type FSEventStreamRef = *mut c_void;
    type ConstFSEventStreamRef = *const c_void;
    type DispatchQueueT = *mut c_void;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_FS_EVENT_STREAM_EVENT_ID_SINCE_NOW: u64 = u64::MAX;
    const K_FS_EVENT_STREAM_CREATE_FLAG_NO_DEFER: u32 = 0x0000_0002;
    const K_FS_EVENT_STREAM_CREATE_FLAG_FILE_EVENTS: u32 = 0x0000_0010;
    const K_FS_EVENT_STREAM_EVENT_FLAG_MUST_SCAN_SUBDIRS: u32 = 0x0000_0001;
    const K_FS_EVENT_STREAM_EVENT_FLAG_USER_DROPPED: u32 = 0x0000_0002;
    const K_FS_EVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED: u32 = 0x0000_0004;

    #[repr(C)]
    struct FSEventStreamContext {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    type FSEventStreamCallback = extern "C" fn(
        stream_ref: ConstFSEventStreamRef,
        client_callback_info: *mut c_void,
        num_events: usize,
        event_paths: *mut c_void,
        event_flags: *const u32,
        event_ids: *const u64,
    );

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFStringCreateWithBytes(
            alloc: CFAllocatorRef,
            bytes: *const u8,
            num_bytes: isize,
            encoding: u32,
            is_external_representation: u8,
        ) -> CFStringRef;
        fn CFArrayCreate(
            allocator: CFAllocatorRef,
            values: *const *const c_void,
            num_values: isize,
            callbacks: *const c_void,
        ) -> CFArrayRef;
        fn CFRelease(cf: CFTypeRef);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn FSEventStreamCreate(
            allocator: CFAllocatorRef,
            callback: FSEventStreamCallback,
            context: *mut FSEventStreamContext,
            paths_to_watch: CFArrayRef,
            since_when: u64,
            latency: f64,
            flags: u32,
        ) -> FSEventStreamRef;
        fn FSEventStreamSetDispatchQueue(stream_ref: FSEventStreamRef, queue: DispatchQueueT);
        fn FSEventStreamStart(stream_ref: FSEventStreamRef) -> u8;
        fn FSEventStreamStop(stream_ref: FSEventStreamRef);
        fn FSEventStreamInvalidate(stream_ref: FSEventStreamRef);
        fn FSEventStreamRelease(stream_ref: FSEventStreamRef);
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> DispatchQueueT;
        fn dispatch_release(object: DispatchQueueT);
        fn dispatch_sync_f(
            queue: DispatchQueueT,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    struct CallbackContext {
        stopped: AtomicBool,
        callback: WatchCallback,
    }

    extern "C" fn noop_barrier(_ctx: *mut c_void) {}

    extern "C" fn fsevents_callback(
        _stream: ConstFSEventStreamRef,
        client_info: *mut c_void,
        num_events: usize,
        event_paths: *mut c_void,
        event_flags: *const u32,
        _event_ids: *const u64,
    ) {
        if client_info.is_null() || event_paths.is_null() || num_events == 0 {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: `client_info` stays valid until `dispatch_sync_f` completes in `stop()`.
            let ctx = unsafe { &*(client_info as *const CallbackContext) };
            if ctx.stopped.load(Ordering::Acquire) {
                return;
            }
            let c_paths = event_paths as *const *const c_char;
            let mut changed_paths = Vec::with_capacity(num_events);
            let mut rescan_dirs = Vec::new();
            for i in 0..num_events {
                // SAFETY: `event_paths` contains `num_events` C string pointers when UseCFTypes is unset.
                let ptr = unsafe { *c_paths.add(i) };
                if ptr.is_null() {
                    continue;
                }
                let bytes = unsafe { CStr::from_ptr(ptr).to_bytes() };
                let flags = if event_flags.is_null() {
                    0
                } else {
                    unsafe { *event_flags.add(i) }
                };
                if let Ok(s) = std::str::from_utf8(bytes) {
                    let path = PathBuf::from(s);
                    if flags
                        & (K_FS_EVENT_STREAM_EVENT_FLAG_MUST_SCAN_SUBDIRS
                            | K_FS_EVENT_STREAM_EVENT_FLAG_USER_DROPPED
                            | K_FS_EVENT_STREAM_EVENT_FLAG_KERNEL_DROPPED)
                        != 0
                    {
                        rescan_dirs.push(path);
                    } else {
                        changed_paths.push(path);
                    }
                }
            }
            if !changed_paths.is_empty() || !rescan_dirs.is_empty() {
                (ctx.callback)(WatchEventBatch {
                    changed_paths,
                    rescan_dirs,
                });
            }
        }));
    }

    pub(super) struct MacFsWatcher {
        stream: FSEventStreamRef,
        queue: DispatchQueueT,
        ctx_ptr: *mut CallbackContext,
    }

    unsafe impl Send for MacFsWatcher {}
    unsafe impl Sync for MacFsWatcher {}

    impl MacFsWatcher {
        pub(super) fn start(root: &Path, callback: WatchCallback) -> Option<Self> {
            let root_str = root.to_str()?;
            let root_bytes = root_str.as_bytes();
            let label = CString::new("dev.aui.source.fsevents").ok()?;

            let ctx_ptr = Box::into_raw(Box::new(CallbackContext {
                stopped: AtomicBool::new(false),
                callback,
            }));

            // SAFETY: CoreFoundation & FSEvents C API calls with validated pointers and explicit cleanup.
            unsafe {
                let cf_str = CFStringCreateWithBytes(
                    ptr::null(),
                    root_bytes.as_ptr(),
                    root_bytes.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                    0,
                );
                if cf_str.is_null() {
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }
                let values = [cf_str];
                let cf_arr = CFArrayCreate(
                    ptr::null(),
                    values.as_ptr(),
                    1,
                    &kCFTypeArrayCallBacks as *const c_void,
                );
                CFRelease(cf_str);
                if cf_arr.is_null() {
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }

                let mut stream_ctx = FSEventStreamContext {
                    version: 0,
                    info: ctx_ptr as *mut c_void,
                    retain: ptr::null(),
                    release: ptr::null(),
                    copy_description: ptr::null(),
                };
                let stream = FSEventStreamCreate(
                    ptr::null(),
                    fsevents_callback,
                    &mut stream_ctx,
                    cf_arr,
                    K_FS_EVENT_STREAM_EVENT_ID_SINCE_NOW,
                    0.05,
                    K_FS_EVENT_STREAM_CREATE_FLAG_NO_DEFER
                        | K_FS_EVENT_STREAM_CREATE_FLAG_FILE_EVENTS,
                );
                CFRelease(cf_arr);
                if stream.is_null() {
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }

                let queue = dispatch_queue_create(label.as_ptr(), ptr::null());
                if queue.is_null() {
                    FSEventStreamRelease(stream);
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }
                FSEventStreamSetDispatchQueue(stream, queue);
                if FSEventStreamStart(stream) == 0 {
                    FSEventStreamInvalidate(stream);
                    dispatch_sync_f(queue, ptr::null_mut(), noop_barrier);
                    FSEventStreamRelease(stream);
                    dispatch_release(queue);
                    drop(Box::from_raw(ctx_ptr));
                    return None;
                }

                Some(Self {
                    stream,
                    queue,
                    ctx_ptr,
                })
            }
        }

        pub(super) fn stop(&mut self) {
            if self.stream.is_null() {
                return;
            }
            // SAFETY: Exact Apple teardown sequence: Stop -> Invalidate -> serial queue barrier -> Release.
            unsafe {
                (*self.ctx_ptr).stopped.store(true, Ordering::Release);
                FSEventStreamStop(self.stream);
                FSEventStreamInvalidate(self.stream);
                dispatch_sync_f(self.queue, ptr::null_mut(), noop_barrier);
                FSEventStreamRelease(self.stream);
                dispatch_release(self.queue);
                drop(Box::from_raw(self.ctx_ptr));
            }
            self.stream = ptr::null_mut();
            self.queue = ptr::null_mut();
            self.ctx_ptr = ptr::null_mut();
        }
    }

    impl Drop for MacFsWatcher {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

/// Process-wide single background debounced persister (zero thread-per-repo leaks).
type PersistJob = Box<dyn FnOnce() + Send + 'static>;

struct PersistEntry {
    key: PathBuf,
    due_at: Instant,
    job: PersistJob,
}

struct DebouncedPersister {
    state: Mutex<Vec<PersistEntry>>,
    cv: Condvar,
}

impl DebouncedPersister {
    fn global() -> &'static Arc<Self> {
        static INSTANCE: OnceLock<Arc<DebouncedPersister>> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            let p = Arc::new(DebouncedPersister {
                state: Mutex::new(Vec::new()),
                cv: Condvar::new(),
            });
            let worker = Arc::clone(&p);
            let _ = std::thread::Builder::new()
                .name("aui-source-persist".into())
                .spawn(move || worker.run_loop());
            p
        })
    }

    fn schedule(&self, key: PathBuf, delay: Duration, job: PersistJob) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let due_at = Instant::now() + delay;
        if let Some(existing) = guard.iter_mut().find(|e| e.key == key) {
            existing.due_at = due_at;
            existing.job = job;
        } else {
            guard.push(PersistEntry { key, due_at, job });
        }
        self.cv.notify_one();
    }

    fn run_loop(&self) {
        loop {
            let ready_jobs: Vec<PersistJob> = {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                while guard.is_empty() {
                    guard = self.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                let now = Instant::now();
                let next_due = guard.iter().map(|e| e.due_at).min().unwrap_or(now);
                if next_due > now {
                    let wait = next_due.saturating_duration_since(now);
                    let (g, _) = self
                        .cv
                        .wait_timeout(guard, wait)
                        .unwrap_or_else(|e| e.into_inner());
                    guard = g;
                }
                let now = Instant::now();
                let mut jobs = Vec::new();
                let mut remaining = Vec::new();
                for entry in guard.drain(..) {
                    if entry.due_at <= now {
                        jobs.push(entry.job);
                    } else {
                        remaining.push(entry);
                    }
                }
                *guard = remaining;
                jobs
            };
            for job in ready_jobs {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        }
    }
}

pub(crate) fn schedule_debounced_persist(key: PathBuf, delay: Duration, job: PersistJob) {
    DebouncedPersister::global().schedule(key, delay, job);
}
