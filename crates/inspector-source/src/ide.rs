use crate::resolve::SourceLocation;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

pub fn detect_default_ide() -> Option<PathBuf> {
    detect_installed_ides().into_iter().next()
}

pub fn detect_installed_ides() -> Vec<PathBuf> {
    let mut found = Vec::new();
    #[cfg(target_os = "macos")]
    {
        for candidate in [
            "/Applications/Android Studio.app",
            "/Applications/Visual Studio Code.app",
            "/Applications/Cursor.app",
            "/Applications/Zed.app",
        ] {
            let p = PathBuf::from(candidate);
            if p.exists() {
                found.push(p);
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            let user_apps = PathBuf::from(home).join("Applications");
            for dir in [user_apps.clone(), user_apps.join("JetBrains Toolbox")] {
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.filter_map(Result::ok) {
                        let p = entry.path();
                        if let Some(name) = p.file_name().and_then(|s| s.to_str())
                            && (name.starts_with("Android Studio")
                                || name.starts_with("IntelliJ IDEA")
                                || name.starts_with("Cursor")
                                || name.starts_with("Visual Studio Code"))
                            && name.ends_with(".app")
                            && !found.contains(&p)
                        {
                            found.push(p);
                        }
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let names: &[&str] = if cfg!(windows) {
            &["studio64.exe", "idea64.exe", "code.cmd", "cursor.cmd"]
        } else {
            &["studio", "android-studio", "idea", "code", "cursor", "zed"]
        };
        if let Some(path_env) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_env) {
                for n in names {
                    let c = dir.join(n);
                    if c.is_file() && !found.contains(&c) {
                        found.push(c);
                    }
                }
            }
        }
    }
    found
}

/// Launches the configured IDE at `loc`, validating existence and reaping child handles to avoid zombies.
pub fn open_in_ide(ide_path: &Path, loc: &SourceLocation) -> io::Result<()> {
    if !ide_path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("IDE 路径不存在：{}，请重新选择 IDE", ide_path.display()),
        ));
    }

    let file_str = loc.path.to_string_lossy();
    let line_str = loc.line.to_string();
    let file_with_line = format!("{}:{}", file_str, loc.line);

    let is_app_bundle = ide_path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));

    if is_app_bundle {
        let lower_name = ide_path
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        // 1. JetBrains IDEs (Android Studio, IntelliJ IDEA, Fleet, RustRover, etc.)
        if let Some(jb_bin) = find_jetbrains_launcher(ide_path) {
            return run_cli_reaped(Command::new(jb_bin).args([
                "--line",
                &line_str,
                file_str.as_ref(),
            ]));
        }

        // 2. VS Code / Cursor / Windsurf / Trae / Antigravity CLI inside Resources/app/bin/
        if let Some(vsc_cli) = find_vscode_family_cli(ide_path) {
            return run_cli_reaped(Command::new(vsc_cli).args(["-g", &file_with_line]));
        }

        // 3. Zed (`Contents/MacOS/cli`)
        let zed_cli = ide_path.join("Contents/MacOS/cli");
        if lower_name.contains("zed") && zed_cli.is_file() {
            return run_cli_reaped(Command::new(zed_cli).arg(&file_with_line));
        }

        // 4. Sublime Text (`Contents/SharedSupport/bin/subl`)
        let subl = ide_path.join("Contents/SharedSupport/bin/subl");
        if subl.is_file() {
            return run_cli_reaped(Command::new(subl).arg(&file_with_line));
        }

        // 5. Generic macOS `.app` fallback via `open -a`
        let output = Command::new("open")
            .arg("-a")
            .arg(ide_path)
            .arg(loc.path.as_os_str())
            .output()?;
        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(io::Error::other(if err.is_empty() {
                format!("open -a {} failed ({})", ide_path.display(), output.status)
            } else {
                err
            }));
        }
        return Ok(());
    }

    // Direct CLI executable chosen by user: dispatch flag conventions by basename
    let bin_name = ide_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let mut cmd = Command::new(ide_path);
    if matches!(
        bin_name.as_str(),
        "studio"
            | "studio64"
            | "android-studio"
            | "idea"
            | "idea64"
            | "pycharm"
            | "pycharm64"
            | "webstorm"
            | "goland"
            | "clion"
            | "rustrover"
            | "rider"
    ) {
        cmd.args(["--line", &line_str, file_str.as_ref()]);
    } else if matches!(
        bin_name.as_str(),
        "code"
            | "code-insiders"
            | "cursor"
            | "windsurf"
            | "trae"
            | "antigravity"
            | "codium"
            | "fleet"
    ) {
        cmd.args(["-g", &file_with_line]);
    } else {
        cmd.arg(&file_with_line);
    }
    run_cli_reaped(&mut cmd)
}

fn run_cli_reaped(cmd: &mut Command) -> io::Result<()> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    // Wait briefly in a background reaper so we neither block UI nor leak <defunct> zombies
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn find_jetbrains_launcher(app_bundle: &Path) -> Option<PathBuf> {
    let macos_dir = app_bundle.join("Contents/MacOS");
    for candidate in [
        "studio",
        "android-studio",
        "idea",
        "fleet",
        "webstorm",
        "pycharm",
        "goland",
        "clion",
        "rustrover",
        "rider",
    ] {
        let p = macos_dir.join(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub(crate) fn find_vscode_family_cli(app_bundle: &Path) -> Option<PathBuf> {
    let bin_dir = app_bundle.join("Contents/Resources/app/bin");
    for preferred in [
        "code",
        "cursor",
        "windsurf",
        "trae",
        "antigravity",
        "codium",
    ] {
        let p = bin_dir.join(preferred);
        if p.is_file() {
            return Some(p);
        }
    }
    let entries = fs::read_dir(bin_dir).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') || name.contains("tunnel") {
            continue;
        }
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    #[cfg(unix)]
    #[test]
    fn run_cli_reaped_does_not_deadlock_on_large_stderr_output() {
        let marker = std::env::temp_dir().join(format!(
            "aui_ide_stderr_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::remove_file(&marker);

        // Emit >128KB (>64KB pipe buffer) to stderr, then touch marker file after writes finish.
        let script = format!(
            "dd if=/dev/zero bs=1024 count=160 2>/dev/null | tr '\\0' 'x' >&2; echo done > '{}'",
            marker.display()
        );
        run_cli_reaped(Command::new("/bin/sh").args(["-c", &script])).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        while !marker.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let completed = marker.exists();
        let _ = fs::remove_file(&marker);
        assert!(
            completed,
            "child deadlocked writing >64KB to stderr (pipe must be Stdio::null())"
        );
    }
}
