//! Persistent `DeviceRegistry` backed by `host:track-devices-l`, cached static `getprop`
//! metadata (0 IPC on hot reads), per-device persistent `track-jdwp` incremental process tables
//! (with graceful shutdown & offline cleanup), and background single-`sync:` probe pre-push.

use crate::WakeCallback;
use crate::adb_client;
use crate::discovery::{
    DeviceInfo, ProcessInfo, parse_devices_output, parse_processes_output, run_adb_text_timeout,
};
use crate::probe_deploy::prepush_probe_for_device_at;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRegistryEvent {
    DevicesChanged,
    ProcessesChanged { serial: String },
}

#[derive(Debug, Clone, Copy)]
pub struct DeviceRegistryConfig {
    pub enable_prepush: bool,
    pub auto_start_adb: bool,
}

impl Default for DeviceRegistryConfig {
    fn default() -> Self {
        Self {
            enable_prepush: true,
            auto_start_adb: true,
        }
    }
}

#[derive(Debug, Clone)]
struct StaticDeviceProps {
    model: String,
    abi: String,
    sdk_int: u32,
}

#[derive(Default)]
struct RegistryState {
    has_initial_devices: bool,
    devices: Vec<DeviceInfo>,
    static_props: HashMap<String, StaticDeviceProps>,
    jdwp_pids: HashMap<String, HashSet<u32>>,
    processes: HashMap<String, Vec<ProcessInfo>>,
    prepushed_abis: HashMap<String, String>,
    active_jdwp_workers: usize,
}

struct DeviceWorkerHandle {
    stop: Arc<AtomicBool>,
    shutdown_stream: Arc<Mutex<Option<TcpStream>>>,
    join: Option<JoinHandle<()>>,
}

impl DeviceWorkerHandle {
    fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(guard) = self.shutdown_stream.lock()
            && let Some(stream) = guard.as_ref()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

struct RegistryShared {
    addr: SocketAddr,
    is_default_addr: bool,
    config: DeviceRegistryConfig,
    stop: AtomicBool,
    state: RwLock<RegistryState>,
    ready_signal: (Mutex<u64>, Condvar),
    retry_wake: (Mutex<bool>, Condvar),
    tracker_stream: Mutex<Option<TcpStream>>,
    event_tx: mpsc::Sender<DeviceRegistryEvent>,
    wake: Option<WakeCallback>,
}

impl RegistryShared {
    fn emit(&self, ev: DeviceRegistryEvent) {
        if self.event_tx.send(ev).is_ok()
            && let Some(cb) = &self.wake
        {
            cb();
        }
    }

    fn bump_ready_signal(&self) {
        let (lock, cv) = &self.ready_signal;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cv.notify_all();
        }
    }

    fn sleep_interruptible(&self, dur: Duration) {
        let (lock, cv) = &self.retry_wake;
        let deadline = Instant::now() + dur;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        while !self.stop.load(Ordering::Acquire) {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let (g, _) = cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(|p| p.into_inner());
            guard = g;
        }
    }

    fn apply_static_props_to_devices(&self, devs: &mut [DeviceInfo]) {
        if let Ok(state) = self.state.read() {
            for dev in devs.iter_mut() {
                if let Some(props) = state.static_props.get(&dev.serial) {
                    if dev.model.is_empty() && !props.model.is_empty() {
                        dev.model = props.model.clone();
                    }
                    dev.abi = props.abi.clone();
                    dev.sdk_int = props.sdk_int;
                }
            }
        }
    }

    fn fetch_and_cache_static_props(&self, serial: &str) -> Option<StaticDeviceProps> {
        if let Ok(state) = self.state.read()
            && let Some(existing) = state.static_props.get(serial)
        {
            return Some(existing.clone());
        }
        let raw = adb_client::device_shell_text_at(
            self.addr,
            serial,
            "getprop ro.product.model; getprop ro.product.cpu.abi; getprop ro.build.version.sdk",
            Duration::from_secs(4),
            self.config.auto_start_adb,
        )
        .ok()?;
        let props = parse_static_props_output(&raw);
        if props.abi.is_empty() && props.sdk_int == 0 && props.model.is_empty() {
            return None;
        }
        if let Ok(mut state) = self.state.write() {
            state.static_props.insert(serial.to_string(), props.clone());
            for dev in &mut state.devices {
                if dev.serial == serial {
                    if dev.model.is_empty() && !props.model.is_empty() {
                        dev.model = props.model.clone();
                    }
                    dev.abi = props.abi.clone();
                    dev.sdk_int = props.sdk_int;
                }
            }
        }
        self.bump_ready_signal();
        self.emit(DeviceRegistryEvent::DevicesChanged);
        Some(props)
    }

    fn maybe_prepush_probe(&self, serial: &str, props: &StaticDeviceProps) {
        if !self.config.enable_prepush || props.abi.is_empty() {
            return;
        }
        if props.sdk_int > 0 && props.sdk_int < 26 {
            return;
        }
        if let Ok(state) = self.state.read()
            && state.prepushed_abis.get(serial).map(String::as_str) == Some(props.abi.as_str())
        {
            return;
        }
        if prepush_probe_for_device_at(
            self.addr,
            serial,
            &props.abi,
            Duration::from_secs(15),
            self.config.auto_start_adb,
        )
        .is_ok()
            && let Ok(mut state) = self.state.write()
        {
            state
                .prepushed_abis
                .insert(serial.to_string(), props.abi.clone());
        }
    }
}

/// Persistent in-memory registry of online Android devices, cached static `getprop` metadata, and
/// live per-device `track-jdwp` debuggable process tables.
pub struct DeviceRegistry {
    shared: Arc<RegistryShared>,
    tracker_join: Mutex<Option<JoinHandle<()>>>,
}

impl DeviceRegistry {
    /// Starts the persistent registry connected to the local ADB Smart Socket (`127.0.0.1:5037`).
    pub fn start(wake: Option<WakeCallback>) -> (Arc<Self>, mpsc::Receiver<DeviceRegistryEvent>) {
        Self::start_at(
            adb_client::adb_server_addr(),
            DeviceRegistryConfig::default(),
            wake,
        )
    }

    /// Starts the persistent registry against a specific socket address (used by loopback tests).
    pub fn start_at(
        addr: SocketAddr,
        config: DeviceRegistryConfig,
        wake: Option<WakeCallback>,
    ) -> (Arc<Self>, mpsc::Receiver<DeviceRegistryEvent>) {
        let (event_tx, event_rx) = mpsc::channel();
        let is_default_addr = addr == adb_client::adb_server_addr();
        let shared = Arc::new(RegistryShared {
            addr,
            is_default_addr,
            config,
            stop: AtomicBool::new(false),
            state: RwLock::new(RegistryState::default()),
            ready_signal: (Mutex::new(0), Condvar::new()),
            retry_wake: (Mutex::new(false), Condvar::new()),
            tracker_stream: Mutex::new(None),
            event_tx,
            wake,
        });

        let bg = shared.clone();
        let join = thread::Builder::new()
            .name("adb-device-registry".into())
            .spawn(move || run_device_tracker_loop(bg))
            .ok();

        let registry = Arc::new(Self {
            shared,
            tracker_join: Mutex::new(join),
        });
        (registry, event_rx)
    }

    /// Hot in-memory read of the current device list (`< 0.2 ms`, 0 IPC).
    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.shared
            .state
            .read()
            .map(|s| s.devices.clone())
            .unwrap_or_default()
    }

    pub fn device(&self, serial: &str) -> Option<DeviceInfo> {
        self.shared
            .state
            .read()
            .ok()
            .and_then(|s| s.devices.iter().find(|d| d.serial == serial).cloned())
    }

    pub fn is_device_online(&self, serial: &str) -> bool {
        self.shared.state.read().ok().is_some_and(|s| {
            s.devices
                .iter()
                .any(|d| d.serial == serial && d.is_online())
        })
    }

    pub fn has_device_snapshot(&self) -> bool {
        self.shared
            .state
            .read()
            .is_ok_and(|s| s.has_initial_devices)
    }

    /// Hot in-memory read of a device's live process list (`< 0.2 ms`, 0 IPC).
    pub fn processes(&self, serial: &str) -> Vec<ProcessInfo> {
        self.shared
            .state
            .read()
            .ok()
            .and_then(|s| s.processes.get(serial).cloned())
            .unwrap_or_default()
    }

    pub fn has_process_snapshot(&self, serial: &str) -> bool {
        self.shared
            .state
            .read()
            .is_ok_and(|s| s.processes.contains_key(serial))
    }

    /// Hot in-memory read of a device's active JDWP PIDs (`< 0.2 ms`, 0 IPC).
    pub fn jdwp_pids(&self, serial: &str) -> HashSet<u32> {
        self.shared
            .state
            .read()
            .ok()
            .and_then(|s| s.jdwp_pids.get(serial).cloned())
            .unwrap_or_default()
    }

    pub fn is_probe_prepushed(&self, serial: &str) -> bool {
        self.shared
            .state
            .read()
            .is_ok_and(|s| s.prepushed_abis.contains_key(serial))
    }

    pub fn active_jdwp_worker_count(&self) -> usize {
        self.shared
            .state
            .read()
            .map(|s| s.active_jdwp_workers)
            .unwrap_or(0)
    }

    /// Waits until the initial `host:track-devices-l` frame has landed and all online devices
    /// have populated static `getprop` metadata (or `timeout` elapses).
    pub fn wait_until_devices_ready(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cv) = &self.shared.ready_signal;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            let ready = self.shared.state.read().is_ok_and(|s| {
                s.has_initial_devices
                    && s.devices
                        .iter()
                        .filter(|d| d.is_online())
                        .all(|d| !d.abi.is_empty() || d.sdk_int > 0)
            });
            if ready {
                return true;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return self.has_device_snapshot();
            };
            let (g, _) = cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(|p| p.into_inner());
            guard = g;
        }
    }

    /// Waits until the given online device has populated its initial process snapshot.
    pub fn wait_until_processes_ready(&self, serial: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, cv) = &self.shared.ready_signal;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if self.has_process_snapshot(serial) {
                return true;
            }
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (g, _) = cv
                .wait_timeout(guard, rem)
                .unwrap_or_else(|p| p.into_inner());
            guard = g;
        }
    }

    /// Forces an on-demand device list refresh while reusing cached static `getprop` entries
    /// (zero redundant `getprop` shells for already-seen devices).
    pub fn refresh_devices_now(&self) -> io::Result<Vec<DeviceInfo>> {
        let raw = adb_client::host_devices_l_at(
            self.shared.addr,
            Duration::from_secs(6),
            self.shared.config.auto_start_adb,
        )
        .or_else(|err| {
            if self.shared.is_default_addr {
                run_adb_text_timeout(&["devices", "-l"], Duration::from_secs(6))
            } else {
                Err(err)
            }
        })?;
        let mut devices = parse_devices_output(&raw);
        self.shared.apply_static_props_to_devices(&mut devices);

        let missing: Vec<String> = devices
            .iter()
            .filter(|d| d.is_online() && d.abi.is_empty() && d.sdk_int == 0)
            .map(|d| d.serial.clone())
            .collect();
        if !missing.is_empty() {
            let handles: Vec<_> = missing
                .into_iter()
                .map(|serial| {
                    let shared = self.shared.clone();
                    thread::spawn(move || {
                        let _ = shared.fetch_and_cache_static_props(&serial);
                    })
                })
                .collect();
            for h in handles {
                let _ = h.join();
            }
            self.shared.apply_static_props_to_devices(&mut devices);
        }

        if let Ok(mut state) = self.shared.state.write() {
            state.has_initial_devices = true;
            state.devices = devices.clone();
        }
        self.shared.bump_ready_signal();
        Ok(devices)
    }

    /// Refreshes the full process list (`ps`) for `serial`, reusing the live cached `track-jdwp`
    /// PID set whenever available (zero redundant `track-jdwp` roundtrip).
    pub fn refresh_processes_now(&self, serial: &str) -> io::Result<Vec<ProcessInfo>> {
        let cached_jdwp = self.shared.state.read().ok().and_then(|s| {
            s.jdwp_pids
                .get(serial)
                .filter(|_| s.active_jdwp_workers > 0)
                .cloned()
        });
        let jdwp_pids = match cached_jdwp {
            Some(pids) => pids,
            None => adb_client::device_track_jdwp_once_at(
                self.shared.addr,
                serial,
                Duration::from_secs(2),
                self.shared.config.auto_start_adb,
            )
            .unwrap_or_default(),
        };
        let ps_out = adb_client::device_shell_text_at(
            self.shared.addr,
            serial,
            "ps -A -o USER,PID,NAME 2>/dev/null || ps -A 2>/dev/null || ps",
            Duration::from_secs(6),
            self.shared.config.auto_start_adb,
        )
        .or_else(|err| {
            if self.shared.is_default_addr {
                run_adb_text_timeout(
                    &["-s", serial, "shell", "ps", "-A", "-o", "USER,PID,NAME"],
                    Duration::from_secs(6),
                )
            } else {
                Err(err)
            }
        })?;
        let procs = parse_processes_output(&ps_out, &jdwp_pids);
        if let Ok(mut state) = self.shared.state.write() {
            state.jdwp_pids.insert(serial.to_string(), jdwp_pids);
            state.processes.insert(serial.to_string(), procs.clone());
        }
        self.shared.bump_ready_signal();
        Ok(procs)
    }

    /// Gracefully stops the tracker and every per-device `track-jdwp` worker, joining all threads.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
        {
            let (lock, cv) = &self.shared.retry_wake;
            if let Ok(mut woken) = lock.lock() {
                *woken = true;
                cv.notify_all();
            }
        }
        if let Ok(guard) = self.shared.tracker_stream.lock()
            && let Some(stream) = guard.as_ref()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
        if let Ok(mut join_slot) = self.tracker_join.lock()
            && let Some(handle) = join_slot.take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for DeviceRegistry {
    fn drop(&mut self) {
        self.stop();
    }
}

fn parse_static_props_output(raw: &str) -> StaticDeviceProps {
    let mut lines = raw.lines().map(str::trim);
    let model = lines.next().unwrap_or_default().replace('_', " ");
    let abi = lines.next().unwrap_or_default().to_string();
    let sdk_int = lines
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    StaticDeviceProps {
        model,
        abi,
        sdk_int,
    }
}

fn read_adb_framed_payload<R: Read>(
    stream: &mut R,
    stop: &AtomicBool,
    max_len: usize,
) -> Option<String> {
    let mut len_buf = [0u8; 4];
    loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        match stream.read_exact(&mut len_buf) {
            Ok(()) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return None,
        }
    }
    let len_str = std::str::from_utf8(&len_buf).ok()?;
    let len = usize::from_str_radix(len_str, 16).ok()?;
    if len > max_len {
        return None;
    }
    let mut payload = vec![0u8; len];
    if len > 0 {
        let mut offset = 0usize;
        while offset < len {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            match stream.read(&mut payload[offset..]) {
                Ok(0) => return None,
                Ok(n) => offset += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(_) => return None,
            }
        }
    }
    Some(String::from_utf8_lossy(&payload).into_owned())
}

fn run_device_tracker_loop(shared: Arc<RegistryShared>) {
    let mut workers: HashMap<String, DeviceWorkerHandle> = HashMap::new();

    while !shared.stop.load(Ordering::Acquire) {
        let connect_res = adb_client::host_track_devices_stream_at(
            shared.addr,
            true,
            shared.config.auto_start_adb,
        )
        .map(|s| (s, true))
        .or_else(|_| {
            adb_client::host_track_devices_stream_at(
                shared.addr,
                false,
                shared.config.auto_start_adb,
            )
            .map(|s| (s, false))
        });

        let (mut stream, is_long_format) = match connect_res {
            Ok(pair) => pair,
            Err(_) => {
                shared.sleep_interruptible(Duration::from_millis(500));
                continue;
            }
        };

        if let Ok(clone) = stream.try_clone()
            && let Ok(mut slot) = shared.tracker_stream.lock()
        {
            *slot = Some(clone);
        }

        let mut last_raw = String::new();
        let mut first_frame = true;
        while let Some(payload) = read_adb_framed_payload(&mut stream, &shared.stop, 256 * 1024) {
            if !first_frame && payload == last_raw {
                continue;
            }
            last_raw = payload.clone();
            let text_to_parse = if is_long_format {
                payload
            } else {
                adb_client::host_devices_l_at(
                    shared.addr,
                    Duration::from_secs(4),
                    shared.config.auto_start_adb,
                )
                .unwrap_or(payload)
            };

            let mut parsed = parse_devices_output(&text_to_parse);
            shared.apply_static_props_to_devices(&mut parsed);

            let online_serials: HashSet<String> = parsed
                .iter()
                .filter(|d| d.is_online())
                .map(|d| d.serial.clone())
                .collect();

            // Stop & clean up per-device track-jdwp workers for any device that went offline
            let stale_serials: Vec<String> = workers
                .keys()
                .filter(|serial| !online_serials.contains(*serial))
                .cloned()
                .collect();
            for serial in stale_serials {
                if let Some(mut worker) = workers.remove(&serial) {
                    worker.stop_and_join();
                }
                if let Ok(mut state) = shared.state.write() {
                    state.processes.remove(&serial);
                    state.jdwp_pids.remove(&serial);
                    state.prepushed_abis.remove(&serial);
                }
            }

            // Spawn persistent track-jdwp worker for every newly online device
            for serial in &online_serials {
                if !workers.contains_key(serial) {
                    let worker = spawn_device_worker(shared.clone(), serial.clone());
                    workers.insert(serial.clone(), worker);
                }
            }

            let changed = if let Ok(mut state) = shared.state.write() {
                let prev = state.devices.clone();
                state.has_initial_devices = true;
                state.devices = parsed;
                state.active_jdwp_workers = workers.len();
                first_frame || prev != state.devices
            } else {
                false
            };

            first_frame = false;
            shared.bump_ready_signal();
            if changed {
                shared.emit(DeviceRegistryEvent::DevicesChanged);
            }
        }

        if let Ok(mut slot) = shared.tracker_stream.lock() {
            *slot = None;
        }
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        shared.sleep_interruptible(Duration::from_millis(500));
    }

    // Cleanup all per-device workers deterministically on shutdown
    for (_, mut worker) in workers {
        worker.stop_and_join();
    }
    if let Ok(mut state) = shared.state.write() {
        state.active_jdwp_workers = 0;
    }
}

fn spawn_device_worker(shared: Arc<RegistryShared>, serial: String) -> DeviceWorkerHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let shutdown_stream = Arc::new(Mutex::new(None));
    let stop_bg = stop.clone();
    let shutdown_bg = shutdown_stream.clone();
    let serial_bg = serial.clone();

    let join = thread::Builder::new()
        .name(format!("adb-jdwp-{serial}"))
        .spawn(move || {
            run_device_jdwp_worker(shared, serial_bg, stop_bg, shutdown_bg);
        })
        .ok();

    DeviceWorkerHandle {
        stop,
        shutdown_stream,
        join,
    }
}

fn parse_jdwp_pids(payload: &str) -> HashSet<u32> {
    let mut pids = HashSet::new();
    for line in payload.lines() {
        if let Ok(pid) = line.trim().parse::<u32>() {
            pids.insert(pid);
        }
    }
    pids
}

fn run_device_jdwp_worker(
    shared: Arc<RegistryShared>,
    serial: String,
    worker_stop: Arc<AtomicBool>,
    shutdown_stream: Arc<Mutex<Option<TcpStream>>>,
) {
    let props = shared.fetch_and_cache_static_props(&serial);
    let mut prepush_spawned = false;

    while !worker_stop.load(Ordering::Acquire) && !shared.stop.load(Ordering::Acquire) {
        let Ok(mut stream) = adb_client::device_track_jdwp_stream_at(
            shared.addr,
            &serial,
            Duration::from_secs(4),
            shared.config.auto_start_adb,
        ) else {
            if worker_stop.load(Ordering::Acquire) || shared.stop.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(120));
            continue;
        };

        if let Ok(clone) = stream.try_clone()
            && let Ok(mut slot) = shutdown_stream.lock()
        {
            *slot = Some(clone);
        }

        let mut prev_pids: Option<HashSet<u32>> = None;
        while !worker_stop.load(Ordering::Acquire) && !shared.stop.load(Ordering::Acquire) {
            let Some(payload) = read_adb_framed_payload(&mut stream, &worker_stop, 256 * 1024)
            else {
                break;
            };
            let next_pids = parse_jdwp_pids(&payload);
            let already_has_procs = shared
                .state
                .read()
                .is_ok_and(|s| s.processes.contains_key(&serial));

            if prev_pids.as_ref() == Some(&next_pids) && already_has_procs {
                continue;
            }

            let only_removed = prev_pids
                .as_ref()
                .is_some_and(|prev| next_pids.is_subset(prev))
                && already_has_procs;

            if only_removed {
                // Pure in-memory incremental removal (0 IPC) when debuggable processes exit
                if let Ok(mut state) = shared.state.write() {
                    if let Some(procs) = state.processes.get_mut(&serial) {
                        procs.retain(|p| !p.debuggable || next_pids.contains(&p.pid));
                    }
                    state.jdwp_pids.insert(serial.clone(), next_pids.clone());
                }
                prev_pids = Some(next_pids);
                shared.bump_ready_signal();
                shared.emit(DeviceRegistryEvent::ProcessesChanged {
                    serial: serial.clone(),
                });
            } else {
                let ps_res = adb_client::device_shell_text_at(
                    shared.addr,
                    &serial,
                    "ps -A -o USER,PID,NAME 2>/dev/null || ps -A 2>/dev/null || ps",
                    Duration::from_secs(6),
                    shared.config.auto_start_adb,
                );
                if let Ok(ps_out) = ps_res {
                    let procs = parse_processes_output(&ps_out, &next_pids);
                    if let Ok(mut state) = shared.state.write() {
                        state.jdwp_pids.insert(serial.clone(), next_pids.clone());
                        state.processes.insert(serial.clone(), procs);
                    }
                    prev_pids = Some(next_pids);
                    shared.bump_ready_signal();
                    shared.emit(DeviceRegistryEvent::ProcessesChanged {
                        serial: serial.clone(),
                    });
                }
            }

            // Kick off background single-sync pre-push once after initial process sync completes
            if !prepush_spawned && let Some(ref p) = props {
                prepush_spawned = true;
                let shared_bg = shared.clone();
                let serial_bg = serial.clone();
                let props_bg = p.clone();
                let _ = thread::Builder::new()
                    .name(format!("adb-prepush-{serial}"))
                    .spawn(move || {
                        if !shared_bg.stop.load(Ordering::Acquire) {
                            shared_bg.maybe_prepush_probe(&serial_bg, &props_bg);
                        }
                    });
            }
        }

        if let Ok(mut slot) = shutdown_stream.lock() {
            *slot = None;
        }
        if worker_stop.load(Ordering::Acquire) || shared.stop.load(Ordering::Acquire) {
            break;
        }
        thread::sleep(Duration::from_millis(120));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    fn read_cmd(sock: &mut TcpStream) -> String {
        let mut len_buf = [0u8; 4];
        sock.read_exact(&mut len_buf).unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&len_buf).unwrap(), 16).unwrap();
        let mut buf = vec![0u8; len];
        sock.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    fn write_frame(sock: &mut TcpStream, body: &str) -> io::Result<()> {
        sock.write_all(format!("{:04x}{body}", body.len()).as_bytes())?;
        sock.flush()
    }

    #[test]
    fn registry_tracks_devices_l_caches_static_getprop_streams_jdwp_and_cleans_up_offline_device() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let getprop_calls = Arc::new(AtomicUsize::new(0));
        let ps_calls = Arc::new(AtomicUsize::new(0));
        let jdwp_push_tx_slot: Arc<Mutex<Option<mpsc::Sender<String>>>> =
            Arc::new(Mutex::new(None));
        let dev_push_tx_slot: Arc<Mutex<Option<mpsc::Sender<String>>>> = Arc::new(Mutex::new(None));
        let (dev_push_tx, dev_push_rx) = mpsc::channel::<String>();
        let (jdwp_push_tx, jdwp_push_rx) = mpsc::channel::<String>();
        *dev_push_tx_slot.lock().unwrap() = Some(dev_push_tx.clone());
        *jdwp_push_tx_slot.lock().unwrap() = Some(jdwp_push_tx.clone());

        let server_stop = Arc::new(AtomicBool::new(false));
        let server_stop_bg = server_stop.clone();
        let getprop_bg = getprop_calls.clone();
        let ps_bg = ps_calls.clone();
        let dev_rx_arc = Arc::new(Mutex::new(Some(dev_push_rx)));
        let jdwp_rx_arc = Arc::new(Mutex::new(Some(jdwp_push_rx)));
        let ps_phase = Arc::new(AtomicUsize::new(0));

        let server = thread::spawn(move || {
            let _ = listener.set_nonblocking(true);
            while !server_stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        let _ = sock.set_nonblocking(false);
                        let getprop_c = getprop_bg.clone();
                        let ps_c = ps_bg.clone();
                        let ps_p = ps_phase.clone();
                        let dev_rx_a = dev_rx_arc.clone();
                        let jdwp_rx_a = jdwp_rx_arc.clone();
                        thread::spawn(move || {
                            let cmd = read_cmd(&mut sock);
                            if cmd == "host:track-devices-l" {
                                sock.write_all(b"OKAY").unwrap();
                                // Initial online device
                                let _ = write_frame(
                                    &mut sock,
                                    "dev-1 device product:PFGM00 model:PFGM00 transport_id:1\n",
                                );
                                if let Some(rx) = dev_rx_a.lock().unwrap().take() {
                                    for frame in rx {
                                        if write_frame(&mut sock, &frame).is_err() {
                                            break;
                                        }
                                    }
                                }
                            } else if cmd == "host:devices-l" {
                                let body =
                                    "dev-1 device product:PFGM00 model:PFGM00 transport_id:1\n";
                                sock.write_all(b"OKAY").unwrap();
                                let _ = write_frame(&mut sock, body);
                            } else if cmd == "host:transport:dev-1" {
                                sock.write_all(b"OKAY").unwrap();
                                let svc = read_cmd(&mut sock);
                                if svc.starts_with("shell:getprop") {
                                    getprop_c.fetch_add(1, Ordering::SeqCst);
                                    sock.write_all(b"OKAYPFGM00\narm64-v8a\n31\n").unwrap();
                                } else if svc == "track-jdwp" {
                                    sock.write_all(b"OKAY").unwrap();
                                    let _ = write_frame(&mut sock, "1001\n");
                                    if let Some(rx) = jdwp_rx_a.lock().unwrap().take() {
                                        for frame in rx {
                                            if write_frame(&mut sock, &frame).is_err() {
                                                break;
                                            }
                                        }
                                    }
                                } else if svc.starts_with("shell:ps") {
                                    ps_c.fetch_add(1, Ordering::SeqCst);
                                    let phase = ps_p.fetch_add(1, Ordering::SeqCst);
                                    let out = if phase == 0 {
                                        "USER PID NAME\nu0_a10 1001 com.example.inspectordemo\n"
                                    } else {
                                        "USER PID NAME\nu0_a10 1001 com.example.inspectordemo\nu0_a11 2002 com.example.second\n"
                                    };
                                    sock.write_all(b"OKAY").unwrap();
                                    sock.write_all(out.as_bytes()).unwrap();
                                }
                            }
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let wake_hits = Arc::new(AtomicUsize::new(0));
        let wake_cb_hits = wake_hits.clone();
        let wake: WakeCallback = Arc::new(move || {
            wake_cb_hits.fetch_add(1, Ordering::SeqCst);
        });

        let (registry, event_rx) = DeviceRegistry::start_at(
            addr,
            DeviceRegistryConfig {
                enable_prepush: false,
                auto_start_adb: false,
            },
            Some(wake),
        );

        assert!(registry.wait_until_devices_ready(Duration::from_secs(3)));
        assert!(registry.wait_until_processes_ready("dev-1", Duration::from_secs(3)));

        // Hot read latency must be strictly < 0.2 ms (pure memory RwLock read)
        let t0 = Instant::now();
        let devs = registry.devices();
        let procs = registry.processes("dev-1");
        let hot_us = t0.elapsed().as_micros();
        assert!(
            hot_us < 200,
            "DeviceRegistry hot read exceeded 0.2ms budget: {hot_us}us"
        );
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "dev-1");
        assert_eq!(devs[0].abi, "arm64-v8a");
        assert_eq!(devs[0].sdk_int, 31);
        assert_eq!(procs.len(), 1);
        assert_eq!(procs[0].pid, 1001);
        assert!(procs[0].debuggable);
        assert_eq!(registry.active_jdwp_worker_count(), 1);
        assert_eq!(getprop_calls.load(Ordering::SeqCst), 1);

        // Subsequent refresh reuses cached static getprop with 0 additional getprop IPC!
        let _ = registry.refresh_devices_now().unwrap();
        assert_eq!(getprop_calls.load(Ordering::SeqCst), 1);

        // Incremental JDWP addition triggers 1 ps fetch and updates table
        let ps_before_add = ps_calls.load(Ordering::SeqCst);
        jdwp_push_tx.send("1001\n2002\n".into()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while registry.processes("dev-1").len() != 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(registry.processes("dev-1").len(), 2);
        assert_eq!(ps_calls.load(Ordering::SeqCst), ps_before_add + 1);

        // Incremental JDWP removal updates memory in-place with 0 ps IPC!
        let ps_before_rem = ps_calls.load(Ordering::SeqCst);
        jdwp_push_tx.send("2002\n".into()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while registry.processes("dev-1").len() != 1 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        let after_rem = registry.processes("dev-1");
        assert_eq!(after_rem.len(), 1);
        assert_eq!(after_rem[0].pid, 2002);
        assert_eq!(ps_calls.load(Ordering::SeqCst), ps_before_rem);

        // Device goes offline -> track-jdwp worker shuts down cleanly & state is purged (0 leaks)
        dev_push_tx.send(String::new()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while (registry.active_jdwp_worker_count() != 0 || !registry.devices().is_empty())
            && Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(registry.active_jdwp_worker_count(), 0);
        assert!(registry.devices().is_empty());
        assert!(registry.processes("dev-1").is_empty());
        assert!(wake_hits.load(Ordering::SeqCst) >= 3);
        assert!(event_rx.try_recv().is_ok());

        registry.stop();
        server_stop.store(true, Ordering::Release);
        drop(dev_push_tx);
        drop(jdwp_push_tx);
        server.join().unwrap();
    }
}
