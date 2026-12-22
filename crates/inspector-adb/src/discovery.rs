use std::collections::HashSet;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub serial: String,
    pub model: String,
    pub state: String,
    pub abi: String,
}

impl DeviceInfo {
    pub fn display_label(&self) -> String {
        if self.model.is_empty() {
            format!("{} ({})", self.serial, self.abi)
        } else {
            format!("{} · {} ({})", self.model, self.serial, self.abi)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    pub package_name: String,
    pub debuggable: bool,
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

pub fn run_adb(args: &[&str]) -> io::Result<Vec<u8>> {
    let out = Command::new("adb").args(args).output()?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        Err(io::Error::other(format!(
            "adb {} failed: {detail}",
            args.join(" ")
        )))
    }
}

pub fn run_adb_text(args: &[&str]) -> io::Result<String> {
    let bytes = run_adb(args)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn list_devices() -> io::Result<Vec<DeviceInfo>> {
    let output = run_adb_text(&["devices", "-l"])?;
    let mut devices = parse_devices_output(&output);
    for dev in &mut devices {
        if dev.state == "device" {
            dev.abi = run_adb_text(&["-s", &dev.serial, "shell", "getprop", "ro.product.cpu.abi"])
                .unwrap_or_default()
                .trim()
                .to_string();
        }
    }
    Ok(devices)
}

pub fn parse_devices_output(output: &str) -> Vec<DeviceInfo> {
    let mut result = Vec::new();
    for line in output.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        if state != "device" {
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
        });
    }
    result
}

/// Lists running app processes and marks which ones are active JDWP (`debuggable=true`) processes.
pub fn list_processes(serial: &str) -> io::Result<Vec<ProcessInfo>> {
    let jdwp_pids = list_jdwp_pids(serial, Duration::from_millis(350));
    let ps_out = run_adb_text(&["-s", serial, "shell", "ps", "-A", "-o", "USER,PID,NAME"])
        .or_else(|_| run_adb_text(&["-s", serial, "shell", "ps", "-A"]))?;
    Ok(parse_processes_output(&ps_out, &jdwp_pids))
}

/// `adb jdwp` prints active debuggable PIDs then streams forever; read briefly and close.
fn list_jdwp_pids(serial: &str, timeout: Duration) -> HashSet<u32> {
    let mut pids = HashSet::new();
    let Ok(mut child) = Command::new("adb")
        .args(["-s", serial, "jdwp"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return pids;
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        return pids;
    };

    let reader_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        while let Ok(n) = stdout.read(&mut chunk) {
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        buf
    });

    let start = Instant::now();
    while start.elapsed() < timeout {
        thread::sleep(Duration::from_millis(30));
    }
    let _ = child.kill();
    let _ = child.wait();

    if let Ok(bytes) = reader_handle.join() {
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            if let Ok(pid) = line.trim().parse::<u32>() {
                pids.insert(pid);
            }
        }
    }
    pids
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
        let dev_out = "List of devices attached\nemulator-5554 device product:sdk_gphone64 model:Pixel_8_Pro transport_id:1\noffline-dev offline\n";
        let devs = parse_devices_output(dev_out);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].serial, "emulator-5554");
        assert_eq!(devs[0].model, "Pixel 8 Pro");

        let ps_out = "USER PID NAME\nroot 1001 init\nsystem 763 android.hardware.audio.service.mediatek\nu0_a1087 4210 com.demo.shop\nu0_a1034 4300 com.ss.android.lark\nu0_a91 4400 com.android.systemui\n";
        let mut jdwp = HashSet::new();
        jdwp.insert(4210);
        let procs = parse_processes_output(ps_out, &jdwp);
        assert_eq!(procs.len(), 2);
        assert_eq!(procs[0].package_name, "com.demo.shop");
        assert!(procs[0].debuggable);
        assert_eq!(procs[1].package_name, "com.ss.android.lark");
        assert!(!procs[1].debuggable);
    }
}
