use crate::index::{SourceIndex, canonicalize_root};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

pub const DEFAULT_INDEX_LRU_CAPACITY: usize = 4;

struct InFlightSlot {
    result: Mutex<Option<Arc<SourceIndex>>>,
    cv: Condvar,
}

#[derive(Default)]
struct PoolState {
    lru: VecDeque<(PathBuf, Arc<SourceIndex>)>,
    in_flight: HashMap<PathBuf, Arc<InFlightSlot>>,
}

/// Thread-safe bounded `LruCache(capacity)` + `in_flight` build deduplication pool for
/// `SourceIndex` instances. Concurrent `prewarm` and jump requests targeting the same root
/// coalesce into a single build/load task; evicted entries cleanly stop their OS watchers.
pub struct SourceIndexPool {
    capacity: usize,
    state: Mutex<PoolState>,
}

struct InFlightCleanupGuard<'a> {
    pool: &'a SourceIndexPool,
    key: PathBuf,
    slot: Arc<InFlightSlot>,
    completed: bool,
}

impl Drop for InFlightCleanupGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        // Unblock any waiters cleanly if the builder panicked.
        let mut g = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        g.in_flight.remove(&self.key);
        drop(g);
        let _lock = self.slot.result.lock().unwrap_or_else(|e| e.into_inner());
        self.slot.cv.notify_all();
    }
}

impl SourceIndexPool {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            state: Mutex::new(PoolState::default()),
        }
    }

    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<SourceIndexPool> = OnceLock::new();
        GLOBAL.get_or_init(|| Self::new(DEFAULT_INDEX_LRU_CAPACITY))
    }

    /// Returns a cached `Arc<SourceIndex>` or loads/builds it once across all concurrent callers
    /// for the same `project_root`, attaching macOS FSEvents and spawning background freshness
    /// verification on warm disk cache hits.
    pub fn get_or_load(&self, project_root: &Path) -> Arc<SourceIndex> {
        self.get_or_load_with(project_root, |root| {
            let (idx, loaded_from_cache) = SourceIndex::open_or_build_with_origin(root);
            if loaded_from_cache {
                idx.spawn_background_freshness_check();
            }
            let _ = idx.start_watching();
            Arc::new(idx)
        })
    }

    /// Generalized `LruCache` + `in_flight` deduplication entry point (also enables deterministic
    /// concurrency & eviction unit tests with custom loaders).
    pub fn get_or_load_with<F>(&self, project_root: &Path, loader: F) -> Arc<SourceIndex>
    where
        F: FnOnce(&Path) -> Arc<SourceIndex>,
    {
        let key = canonicalize_root(project_root);
        let mut loader = Some(loader);

        loop {
            let maybe_wait = {
                let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(pos) = g.lru.iter().position(|(k, _)| k == &key) {
                    let entry = g.lru.remove(pos).expect("index in bounds");
                    let idx = Arc::clone(&entry.1);
                    g.lru.push_front(entry);
                    return idx;
                }
                if let Some(slot) = g.in_flight.get(&key) {
                    Some(Arc::clone(slot))
                } else {
                    let slot = Arc::new(InFlightSlot {
                        result: Mutex::new(None),
                        cv: Condvar::new(),
                    });
                    g.in_flight.insert(key.clone(), Arc::clone(&slot));
                    None
                }
            };

            if let Some(slot) = maybe_wait {
                let mut res_guard = slot.result.lock().unwrap_or_else(|e| e.into_inner());
                while res_guard.is_none() {
                    let still_in_flight = {
                        let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                        g.in_flight.get(&key).is_some_and(|s| Arc::ptr_eq(s, &slot))
                    };
                    if !still_in_flight {
                        break;
                    }
                    res_guard = slot.cv.wait(res_guard).unwrap_or_else(|e| e.into_inner());
                }
                if let Some(idx) = res_guard.as_ref() {
                    return Arc::clone(idx);
                }
                // Leader panicked before publishing; retry loop to elect a new leader.
                continue;
            }

            // We are the elected leader for `key`.
            let slot = {
                let g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                Arc::clone(g.in_flight.get(&key).expect("just inserted in_flight slot"))
            };
            let mut guard = InFlightCleanupGuard {
                pool: self,
                key: key.clone(),
                slot: Arc::clone(&slot),
                completed: false,
            };

            let built = (loader.take().expect("leader runs loader once"))(project_root);

            let evicted = {
                let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                g.in_flight.remove(&key);
                if let Some(pos) = g.lru.iter().position(|(k, _)| k == &key) {
                    g.lru.remove(pos);
                }
                g.lru.push_front((key.clone(), Arc::clone(&built)));
                let mut evicted = Vec::new();
                while g.lru.len() > self.capacity {
                    if let Some((_, old)) = g.lru.pop_back() {
                        evicted.push(old);
                    }
                }
                evicted
            };

            {
                let mut res_guard = slot.result.lock().unwrap_or_else(|e| e.into_inner());
                *res_guard = Some(Arc::clone(&built));
                slot.cv.notify_all();
            }
            guard.completed = true;

            // Stop watchers and drop evicted entries outside the pool mutex.
            for old in evicted {
                old.stop_watching();
            }
            return built;
        }
    }

    /// Evicts any cached entry for `project_root`, deletes stale disk cache, rebuilds fresh,
    /// atomically persists `idx-<hash>-v1.bin`, and restarts watching.
    pub fn rebuild(&self, project_root: &Path) -> Arc<SourceIndex> {
        self.evict(project_root);
        let key = canonicalize_root(project_root);
        let built = Arc::new({
            let idx = SourceIndex::build_and_persist(project_root);
            let _ = idx.start_watching();
            idx
        });
        let evicted = {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = g.lru.iter().position(|(k, _)| k == &key) {
                g.lru.remove(pos);
            }
            g.lru.push_front((key, Arc::clone(&built)));
            let mut evicted = Vec::new();
            while g.lru.len() > self.capacity {
                if let Some((_, old)) = g.lru.pop_back() {
                    evicted.push(old);
                }
            }
            evicted
        };
        for old in evicted {
            old.stop_watching();
        }
        built
    }

    /// Removes `project_root` from the LRU cache and stops its OS file watcher cleanly.
    pub fn evict(&self, project_root: &Path) {
        let key = canonicalize_root(project_root);
        let removed = {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.lru
                .iter()
                .position(|(k, _)| k == &key)
                .and_then(|pos| g.lru.remove(pos))
                .map(|(_, idx)| idx)
        };
        if let Some(old) = removed {
            old.stop_watching();
        }
    }

    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .lru
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, project_root: &Path) -> bool {
        let key = canonicalize_root(project_root);
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .lru
            .iter()
            .any(|(k, _)| k == &key)
    }

    pub fn clear(&self) {
        let drained: Vec<Arc<SourceIndex>> = {
            let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
            g.lru.drain(..).map(|(_, idx)| idx).collect()
        };
        for idx in drained {
            idx.stop_watching();
        }
    }
}

/// Process-global `LruCache(4)` + `in_flight` deduplicated source index loader.
pub fn get_or_load_source_index(project_root: &Path) -> Arc<SourceIndex> {
    SourceIndexPool::global().get_or_load(project_root)
}

/// Process-global forced rebuild (clears LRU + disk cache and rebuilds fresh).
pub fn rebuild_source_index(project_root: &Path) -> Arc<SourceIndex> {
    SourceIndexPool::global().rebuild(project_root)
}

/// Process-global cache eviction (stops OS watcher for `project_root`).
pub fn evict_source_index(project_root: &Path) {
    SourceIndexPool::global().evict(project_root);
}
