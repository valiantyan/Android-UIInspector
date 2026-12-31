use crate::WakeCallback;
use crate::adb_client;
use std::collections::HashSet;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const DEFAULT_ADB_TIMEOUT: Duration = Duration::from_secs(12);

static CUSTOM_ADB_PATH: RwLock<Option<PathBuf>> = RwLock::new(None);
static CACHED_ADB_PATH: RwLock<Option<PathBuf>> = RwLock::new(None);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub serial: String,
    pub model: String,
    pub state: String,
    pub abi: String,
    pub sdk_int: u32,
}

impl DeviceInfo {
    pub fn is_online(&self) -> bool {
        self.state == "device"
    }

    pub fn display_label(&self) -> String {
        if !self.is_online() {
            let status = match self.state.as_str() {
                "unauthorized" => "未授权 USB 调试",
                "offline" => "设备离线",
                other => other,
            };
            return format!("{} ({status})", self.serial);
        }
        let suffix = match (self.abi.is_empty(), self.sdk_int > 0) {
            (false, true) => format!("{} · API {}", self.abi, self.sdk_int),
            (false, false) => self.abi.clone(),
            (true, true) => format!("API {}", self.sdk_int),
            (true, false) => String::new(),
        };
        let base = if self.model.is_empty() {
            self.serial.clone()
        } else {
            format!("{} · {}", self.model, self.serial)
        };
        if suffix.is_empty() {
            base
        } else {
            format!("{base} ({suffix})")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub package_name: String,
    pub debuggable: bool,
    pub user_id: u32,
}

impl ProcessInfo {
    pub fn display_label(&self) -> String {
        if self.debuggable {
            format!("{} (PID {} · Debug)", self.package_name, self.pid)
        } else {
            format!("{} (PID {} · 只读)", self.package_name, self.pid)
        }
    }
}

/// Sets an explicit user-configured `adb` executable path (invalidating cached discovery).
pub fn set_custom_adb_path(path: Option<PathBuf>) {
    if let Ok(mut g) = CUSTOM_ADB_PATH.write() {
        *g = path;
    }
    if let Ok(mut g) = CACHED_ADB_PATH.write() {
        *g = None;
    }
}

/// Resolves the `adb` binary even when launched from macOS Finder/Dock where shell PATH is minimal.
/// Only caches paths that exist on disk so installing `adb` takes effect without restarting the app.
pub fn adb_binary() -> PathBuf {
    if let Ok(g) = CUSTOM_ADB_PATH.read()
        && let Some(custom) = g.as_ref()
        && custom.is_file()
    {
        return custom.clone();
    }
    if let Ok(g) = CACHED_ADB_PATH.read()
        && let Some(cached) = g.as_ref()
        && cached.is_file()
    {
        return cached.clone();
    }
    let resolved = resolve_adb_binary();
    if resolved.is_file()
        && let Ok(mut g) = CACHED_ADB_PATH.write()
    {
        *g = Some(resolved.clone());
    }
    resolved
}

fn adb_exe_name() -> &'static str {
    if cfg!(windows) { "adb.exe" } else { "adb" }
}

pub(crate) fn configure_no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbHealthReport {
    pub binary_path: Option<PathBuf>,
    pub binary_ok: bool,
    pub version_text: Option<String>,
    pub server_ok: bool,
    pub searched_paths: Vec<PathBuf>,
    pub error: Option<String>,
}

impl AdbHealthReport {
    pub fn is_ready(&self) -> bool {
        self.binary_ok && self.server_ok
    }
}

fn push_unique_path(list: &mut Vec<PathBuf>, path: PathBuf) {
    if !list.contains(&path) {
        list.push(path);
    }
}

fn adb_search_candidates() -> Vec<PathBuf> {
    let exe = adb_exe_name();
    let mut candidates = Vec::new();
    if let Ok(g) = CUSTOM_ADB_PATH.read()
        && let Some(custom) = g.as_ref()
    {
        push_unique_path(&mut candidates, custom.clone());
    }
    if let Some(path_env) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_env) {
            push_unique_path(&mut candidates, dir.join(exe));
        }
    }
    for env_key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(sdk) = std::env::var_os(env_key) {
            push_unique_path(
                &mut candidates,
                PathBuf::from(sdk).join("platform-tools").join(exe),
            );
        }
    }
    #[cfg(windows)]
    if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
        push_unique_path(
            &mut candidates,
            PathBuf::from(local_app_data)
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join(exe),
        );
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        push_unique_path(
            &mut candidates,
            home.join("Library/Android/sdk/platform-tools").join(exe),
        );
        push_unique_path(
            &mut candidates,
            home.join("Android/Sdk/platform-tools").join(exe),
        );
    }
    push_unique_path(&mut candidates, PathBuf::from("/opt/homebrew/bin/adb"));
    push_unique_path(&mut candidates, PathBuf::from("/usr/local/bin/adb"));
    candidates
}

fn parse_adb_version_line(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn resolve_adb_binary() -> PathBuf {
    for c in adb_search_candidates() {
        if c.is_file() {
            return c;
        }
    }
    PathBuf::from(adb_exe_name())
}

/// Verifies that `adb` is runnable (`adb version`) and its daemon responds (`adb devices`).
pub fn check_adb_health() -> AdbHealthReport {
    let searched_paths = adb_search_candidates();
    let bin = adb_binary();
    let binary_path = if bin.is_file() {
        Some(bin.clone())
    } else {
        None
    };

    let version_out = match run_adb_text_timeout(&["version"], Duration::from_secs(5)) {
        Ok(out) => out,
        Err(err) => {
            return AdbHealthReport {
                binary_path,
                binary_ok: false,
                version_text: None,
                server_ok: false,
                searched_paths,
                error: Some(err.to_string()),
            };
        }
    };
    let version_text = parse_adb_version_line(&version_out);

    match adb_client::host_version(Duration::from_secs(5))
        .or_else(|_| run_adb_text_timeout(&["devices"], Duration::from_secs(8)).map(|_| 0))
    {
        Ok(_) => AdbHealthReport {
            binary_path: binary_path.or(Some(bin)),
            binary_ok: true,
            version_text,
            server_ok: true,
            searched_paths,
            error: None,
        },
        Err(err) => AdbHealthReport {
            binary_path: binary_path.or(Some(bin)),
            binary_ok: true,
            version_text,
            server_ok: false,
            searched_paths,
            error: Some(err.to_string()),
        },
    }
}

struct PipeCollector {
    buf: Arc<Mutex<Vec<u8>>>,
    last_rx: Arc<Mutex<Option<Instant>>>,
    done: Arc<AtomicBool>,
}

impl PipeCollector {
    fn spawn<R: Read + Send + 'static>(pipe: Option<R>) -> Self {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let last_rx = Arc::new(Mutex::new(None));
        let done = Arc::new(AtomicBool::new(pipe.is_none()));
        if let Some(mut reader) = pipe {
            let buf_bg = buf.clone();
            let last_rx_bg = last_rx.clone();
            let done_bg = done.clone();
            thread::spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n) = reader.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut b) = buf_bg.lock() {
                        b.extend_from_slice(&chunk[..n]);
                    }
                    if let Ok(mut ts) = last_rx_bg.lock() {
                        *ts = Some(Instant::now());
                    }
                }
                done_bg.store(true, Ordering::Release);
            });
        }
        Self { buf, last_rx, done }
    }

    /// Waits for EOF or sliding idle window after last received byte (capped at 2s) so large
    /// PNG/XML outputs never truncate under load while inherited FDs cannot deadlock.
    fn take_bounded(&self, drain_wait: Duration) -> Vec<u8> {
        let start = Instant::now();
        let hard_cap = drain_wait.max(Duration::from_secs(2));
        let quiet_window = Duration::from_millis(60);
        while !self.done.load(Ordering::Acquire) {
            let elapsed = start.elapsed();
            if elapsed >= hard_cap {
                break;
            }
            let recent_rx = self
                .last_rx
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_some_and(|ts| ts.elapsed() < quiet_window);
            if elapsed >= drain_wait && !recent_rx {
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        self.buf.lock().map(|b| b.clone()).unwrap_or_default()
    }
}

pub fn run_adb_timeout(args: &[&str], timeout: Duration) -> io::Result<Vec<u8>> {
    let bin = adb_binary();
    let mut cmd = Command::new(&bin);
    configure_no_window(&mut cmd);
    let mut child = cmd
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "无法执行 adb ({}): {e}（请确认已安装 Android Platform-Tools 并配置 ANDROID_HOME 或 PATH）",
                    bin.display()
                ),
            )
        })?;

    let stdout_pipe = PipeCollector::spawn(child.stdout.take());
    let stderr_pipe = PipeCollector::spawn(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!(
                            "adb {} 超时 ({:.1}s)",
                            args.join(" "),
                            timeout.as_secs_f32()
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(15));
            }
        }
    };

    let stdout = stdout_pipe.take_bounded(Duration::from_millis(150));
    let stderr = stderr_pipe.take_bounded(Duration::from_millis(150));
    if status.success() {
        Ok(stdout)
    } else {
        let stderr_str = String::from_utf8_lossy(&stderr).trim().to_string();
        let stdout_str = String::from_utf8_lossy(&stdout).trim().to_string();
        let detail = if !stderr_str.is_empty() {
            stderr_str
        } else {
            stdout_str
        };
        Err(io::Error::other(format!(
            "adb {} failed: {detail}",
            args.join(" ")
        )))
    }
}

pub fn run_adb(args: &[&str]) -> io::Result<Vec<u8>> {
    run_adb_timeout(args, DEFAULT_ADB_TIMEOUT)
}

pub fn run_adb_text_timeout(args: &[&str], timeout: Duration) -> io::Result<String> {
    let bytes = run_adb_timeout(args, timeout)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Validates a wireless ADB `host:port` (or bare host) endpoint before passing it to `adb connect`.
pub fn validate_wireless_endpoint(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入无线调试地址，例如 192.168.1.100:5555".into());
    }
    if trimmed.starts_with('-')
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, ';' | '&' | '|' | '$'))
    {
        return Err("地址格式无效，请仅输入 host:port（不含空格或特殊字符）".into());
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':') {
        if host.is_empty() {
            return Err("缺少主机地址，例如 192.168.1.100:5555".into());
        }
        let port = port_str
            .parse::<u16>()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| format!("无效端口号: {port_str}（范围 1–65535）"))?;
        return Ok(format!("{host}:{port}"));
    }
    Ok(trimmed.to_string())
}

/// Connects to a wireless ADB endpoint (`adb connect <host:port>`).
pub fn connect_wireless_device(endpoint: &str) -> io::Result<String> {
    let clean = validate_wireless_endpoint(endpoint)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;
    let out = run_adb_text_timeout(&["connect", &clean], Duration::from_secs(10))?;
    let trimmed = out.trim().to_string();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("failed to connect")
        || lower.contains("unable to connect")
        || lower.contains("cannot connect")
        || lower.contains("cannot resolve")
    {
        return Err(io::Error::other(trimmed));
    }
    Ok(if trimmed.is_empty() {
        format!("connected to {clean}")
    } else {
        trimmed
    })
}

/// Restarts the local ADB daemon (`adb kill-server` followed by `adb start-server`).
pub fn restart_adb_server() -> io::Result<String> {
    let _ = run_adb_text_timeout(&["kill-server"], Duration::from_secs(5));
    let out = run_adb_text_timeout(&["start-server"], Duration::from_secs(10))?;
    Ok(out.trim().to_string())
}

pub fn list_devices() -> io::Result<Vec<DeviceInfo>> {
    let output = adb_client::host_devices_l(Duration::from_secs(6))
        .or_else(|_| run_adb_text_timeout(&["devices", "-l"], Duration::from_secs(6)))?;
    let mut devices = parse_devices_output(&output);

    // Fetch ABI & SDK level in parallel over direct ADB TCP sockets with short per-device timeouts
    // so one hung wireless device cannot stall scanning the others.
    let handles: Vec<_> = devices
        .iter()
        .enumerate()
        .filter(|(_, d)| d.is_online())
        .map(|(idx, dev)| {
            let serial = dev.serial.clone();
            thread::spawn(move || {
                let props = adb_client::device_shell_text(
                    &serial,
                    "getprop ro.product.cpu.abi; getprop ro.build.version.sdk",
                    Duration::from_secs(4),
                )
                .unwrap_or_default();
                let mut lines = props.lines().map(str::trim);
                let abi = lines.next().unwrap_or_default().to_string();
                let sdk_int = lines
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0);
                (idx, abi, sdk_int)
            })
        })
        .collect();

    for h in handles {
        if let Ok((idx, abi, sdk_int)) = h.join()
            && let Some(dev) = devices.get_mut(idx)
        {
            dev.abi = abi;
            dev.sdk_int = sdk_int;
        }
    }
    Ok(devices)
}

pub fn parse_devices_output(output: &str) -> Vec<DeviceInfo> {
    let mut result = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with("List of ") {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        if !matches!(state, "device" | "unauthorized" | "offline") {
            continue;
        }
        let mut model = String::new();
        for token in parts {
            if let Some(m) = token.strip_prefix("model:") {
                model = m.replace('_', " ");
            }
        }
        result.push(DeviceInfo {
            serial: serial.to_string(),
            model,
            state: state.to_string(),
            abi: String::new(),
            sdk_int: 0,
        });
    }
    // Online devices first so default selection always lands on a usable device
    result.sort_by_key(|d| !d.is_online());
    result
}

/// Lists running app processes and marks which ones are active JDWP (`debuggable=true`) processes.
pub fn list_processes(serial: &str) -> io::Result<Vec<ProcessInfo>> {
    let serial_for_jdwp = serial.to_string();
    let jdwp_handle = thread::spawn(move || {
        adb_client::device_track_jdwp_once(&serial_for_jdwp, Duration::from_secs(2))
            .unwrap_or_else(|_| list_jdwp_pids(&serial_for_jdwp, Duration::from_millis(1200)))
    });

    let ps_out = adb_client::device_shell_text(
        serial,
        "ps -A -o USER,PID,NAME 2>/dev/null || ps -A 2>/dev/null || ps",
        Duration::from_secs(6),
    )
    .or_else(|_| {
        run_adb_text_timeout(
            &["-s", serial, "shell", "ps", "-A", "-o", "USER,PID,NAME"],
            Duration::from_secs(6),
        )
    })?;

    let jdwp_pids = jdwp_handle.join().unwrap_or_default();
    Ok(parse_processes_output(&ps_out, &jdwp_pids))
}

/// `adb jdwp` prints active debuggable PIDs then streams forever.
/// Uses adaptive idle cutoff: exits 80ms after the last received PID burst (fast on USB)
/// while allowing up to `max_timeout` on slow wireless ADB or emulators.
fn list_jdwp_pids(serial: &str, max_timeout: Duration) -> HashSet<u32> {
    let mut pids = HashSet::new();
    let mut cmd = Command::new(adb_binary());
    configure_no_window(&mut cmd);
    let Ok(mut child) = cmd
        .args(["-s", serial, "jdwp"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return pids;
    };

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return pids;
    };

    let collector = PipeCollector::spawn(Some(stdout));

    let start = Instant::now();
    let idle_cutoff = Duration::from_millis(80);
    let min_no_data_wait = Duration::from_millis(450);
    while start.elapsed() < max_timeout && !collector.done.load(Ordering::Acquire) {
        if let Ok(guard) = collector.last_rx.lock()
            && let Some(ts) = *guard
            && ts.elapsed() >= idle_cutoff
        {
            break;
        }
        if start.elapsed() >= min_no_data_wait
            && collector.last_rx.lock().ok().and_then(|g| *g).is_none()
            && child.try_wait().ok().flatten().is_some()
        {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();

    let bytes = collector.take_bounded(Duration::from_millis(50));
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        if let Ok(pid) = line.trim().parse::<u32>() {
            pids.insert(pid);
        }
    }
    pids
}

/// Watches `host:track-devices` directly over TCP in a background thread and emits `()` whenever
/// the attached device list or authorization state changes.
pub fn watch_device_changes(stop: Arc<AtomicBool>) -> mpsc::Receiver<()> {
    watch_device_changes_with_wake(stop, None)
}

fn pump_track_devices_stream<R: Read>(
    stream: &mut R,
    stop: &AtomicBool,
    tx: &mpsc::Sender<()>,
    wake: Option<&WakeCallback>,
) {
    let mut last_payload = String::new();
    let mut len_buf = [0u8; 4];
    let mut first = true;
    while !stop.load(Ordering::Acquire) {
        match stream.read_exact(&mut len_buf) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => break,
        }
        let Ok(len_str) = std::str::from_utf8(&len_buf) else {
            break;
        };
        let Ok(len) = usize::from_str_radix(len_str, 16) else {
            break;
        };
        if len > 256 * 1024 {
            break;
        }
        let mut payload = vec![0u8; len];
        if len > 0 && stream.read_exact(&mut payload).is_err() {
            break;
        }
        let text = String::from_utf8_lossy(&payload).into_owned();
        if first {
            first = false;
            last_payload = text;
            continue;
        }
        if text != last_payload {
            last_payload = text;
            if tx.send(()).is_err() {
                break;
            }
            if let Some(cb) = wake {
                cb();
            }
        }
    }
}

/// Like [`watch_device_changes`], invoking `wake` directly on the watcher thread whenever a
/// device change is enqueued so callers need no extra forwarding OS thread.
pub fn watch_device_changes_with_wake(
    stop: Arc<AtomicBool>,
    wake: Option<WakeCallback>,
) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        while !stop.load(Ordering::Acquire) {
            let Ok(mut stream) = adb_client::host_track_devices_stream() else {
                thread::sleep(Duration::from_secs(3));
                continue;
            };
            pump_track_devices_stream(&mut stream, &stop, &tx, wake.as_ref());
            if stop.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_secs(2));
        }
    });
    rx
}

fn parse_android_user_id(user: &str) -> u32 {
    if let Some(rest) = user.strip_prefix('u')
        && let Some((uid_str, _)) = rest.split_once('_')
        && let Ok(uid) = uid_str.parse::<u32>()
    {
        return uid;
    }
    0
}

pub fn parse_processes_output(ps_out: &str, jdwp_pids: &HashSet<u32>) -> Vec<ProcessInfo> {
    let mut procs = Vec::new();
    for line in ps_out.lines().skip(1) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        // Supports `USER PID NAME` (3 cols), `PID NAME` (2 cols), or full `ps -A` (9 cols)
        let (user, pid_str, name) = if parts.len() == 2 {
            ("", parts[0], parts[1])
        } else {
            (parts[0], parts[1], *parts.last().unwrap())
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let is_debug = jdwp_pids.contains(&pid);
        // Filter out native HAL services and non-app daemons
        if !name.contains('.')
            || name.starts_with('/')
            || name.starts_with('[')
            || name.contains('@')
            || name.starts_with("android.hardware.")
            || name.starts_with("vendor.")
        {
            continue;
        }
        let is_app_uid = user.is_empty() || (user.starts_with('u') && user.contains("_a"));
        if !is_debug && !is_app_uid {
            continue;
        }
        // Hide noisy OS/OEM background processes unless debuggable
        if !is_debug
            && (name.starts_with("com.android.")
                || name.starts_with("android.")
                || name.starts_with("com.google.android.")
                || name.starts_with("com.oplus.")
                || name.starts_with("com.coloros.")
                || name.starts_with("com.heytap.")
                || name.starts_with("com.mediatek.")
                || name.starts_with("se.dirac."))
        {
            continue;
        }
        let base_pkg = name.split(':').next().unwrap_or(name);
        if base_pkg.is_empty() || base_pkg.contains('/') {
            continue;
        }
        procs.push(ProcessInfo {
            pid,
            package_name: name.to_string(),
            debuggable: is_debug,
            user_id: parse_android_user_id(user),
        });
    }

    procs.sort_by(|a, b| {
        b.debuggable
            .cmp(&a.debuggable)
            .then_with(|| a.package_name.cmp(&b.package_name))
    });
    procs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_adb_devices_and_processes() {
        let dev_out = "* daemon not running; starting now at tcp:5037\n* daemon started successfully\nList of devices attached\noffline-dev offline\nemulator-5554 device product:sdk_gphone64 model:Pixel_8_Pro transport_id:1\nunauth-dev unauthorized usb:1-1\n";
        let devs = parse_devices_output(dev_out);
        assert_eq!(devs.len(), 3);
        // Online device sorted first
        assert_eq!(devs[0].serial, "emulator-5554");
        assert_eq!(devs[0].model, "Pixel 8 Pro");
        assert!(devs[0].is_online());
        assert!(!devs[1].is_online());
        assert!(!devs[2].is_online());

        let ps_out = "USER PID NAME\nroot 1001 init\nsystem 763 android.hardware.audio.service.mediatek\nu10_a1087 4210 com.demo.shop\nu0_a1034 4300 com.ss.android.lark\nu0_a91 4400 com.android.systemui\n";
        let mut jdwp = HashSet::new();
        jdwp.insert(4210);
        let procs = parse_processes_output(ps_out, &jdwp);
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].package_name, "com.demo.shop");
        assert!(procs[0].debuggable);
        assert_eq!(procs[0].user_id, 10);
        assert_eq!(procs[1].package_name, "com.ss.android.lark");
        assert!(!procs[1].debuggable);
        assert_eq!(procs[1].user_id, 0);
    }

    #[cfg(unix)]
    #[test]
    fn pipe_collector_returns_without_deadlock_when_grandchild_holds_stdout() {
        let mut child = Command::new("/bin/sh")
            .args(["-c", "echo 12345; (sleep 3) &"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn sh");
        let collector = PipeCollector::spawn(child.stdout.take());
        let status = child.wait().expect("wait sh");
        assert!(status.success());

        let start = Instant::now();
        let bytes = collector.take_bounded(Duration::from_millis(80));
        assert!(
            start.elapsed() < Duration::from_millis(600),
            "take_bounded blocked on inherited pipe FD for {:?}",
            start.elapsed()
        );
        assert_eq!(String::from_utf8_lossy(&bytes).trim(), "12345");
    }

    #[test]
    fn adb_health_report_and_version_parsing() {
        let sample = "Android Debug Bridge version 1.0.41\nVersion 35.0.2-12147458\n";
        assert_eq!(
            parse_adb_version_line(sample).as_deref(),
            Some("Android Debug Bridge version 1.0.41")
        );
        assert_eq!(parse_adb_version_line("  \n\t\n"), None);

        let candidates = adb_search_candidates();
        assert!(!candidates.is_empty());
        let unique: HashSet<&PathBuf> = candidates.iter().collect();
        assert_eq!(unique.len(), candidates.len());

        let ready = AdbHealthReport {
            binary_path: Some(PathBuf::from("/opt/homebrew/bin/adb")),
            binary_ok: true,
            version_text: Some("1.0.41".into()),
            server_ok: true,
            searched_paths: vec![],
            error: None,
        };
        assert!(ready.is_ready());

        let missing_bin = AdbHealthReport {
            binary_ok: false,
            server_ok: true,
            ..ready.clone()
        };
        assert!(!missing_bin.is_ready());

        let dead_server = AdbHealthReport {
            binary_ok: true,
            server_ok: false,
            ..ready
        };
        assert!(!dead_server.is_ready());
    }

    #[test]
    fn validates_wireless_adb_endpoints_and_rejects_malformed_or_flag_inputs() {
        assert_eq!(
            validate_wireless_endpoint(" 192.168.1.25:5555 ").unwrap(),
            "192.168.1.25:5555"
        );
        assert_eq!(
            validate_wireless_endpoint("pixel.local").unwrap(),
            "pixel.local"
        );
        assert!(validate_wireless_endpoint("").is_err());
        assert!(validate_wireless_endpoint("   ").is_err());
        assert!(validate_wireless_endpoint("-s 127.0.0.1:5555").is_err());
        assert!(validate_wireless_endpoint("192.168.1.25:0").is_err());
        assert!(validate_wireless_endpoint("192.168.1.25:99999").is_err());
        assert!(validate_wireless_endpoint("192.168.1.25:abc").is_err());
        assert!(validate_wireless_endpoint(":5555").is_err());
        assert!(validate_wireless_endpoint("192.168.1.25:5555;id").is_err());
    }

    #[test]
    fn track_devices_pump_fires_wake_callback_only_on_changes_without_extra_thread() {
        use std::io::Cursor;
        use std::sync::atomic::AtomicUsize;

        let p1 = b"emulator-5554\tdevice\n";
        let p2 = b"emulator-5554\tdevice\ndev2\tdevice\n";
        let mut wire = Vec::new();
        // Initial frame (baseline -> no event)
        wire.extend_from_slice(format!("{:04x}", p1.len()).as_bytes());
        wire.extend_from_slice(p1);
        // Duplicate frame -> no event
        wire.extend_from_slice(format!("{:04x}", p1.len()).as_bytes());
        wire.extend_from_slice(p1);
        // Changed frame -> 1 event + 1 wake
        wire.extend_from_slice(format!("{:04x}", p2.len()).as_bytes());
        wire.extend_from_slice(p2);

        let (tx, rx) = mpsc::channel();
        let stop = AtomicBool::new(false);
        let wakes = Arc::new(AtomicUsize::new(0));
        let wakes_cb = wakes.clone();
        let cb: WakeCallback = Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::SeqCst);
        });

        pump_track_devices_stream(&mut Cursor::new(wire), &stop, &tx, Some(&cb));
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
    }
}
