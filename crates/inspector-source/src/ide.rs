use crate::resolve::SourceLocation;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdeLaunchSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub wait_for_exit: bool,
}

pub fn detect_default_ide() -> Option<PathBuf> {
    detect_installed_ides().into_iter().next()
}

const MACOS_IDE_PREFIXES: &[&str] = &[
    "Android Studio",
    "IntelliJ IDEA",
    "Visual Studio Code",
    "Cursor",
    "Windsurf",
    "Trae",
    "Antigravity",
    "Zed",
];

pub(crate) fn discover_macos_ides_in_dirs(app_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut matches: Vec<(usize, PathBuf)> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for dir in app_dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut dir_paths: Vec<PathBuf> =
            entries.filter_map(Result::ok).map(|e| e.path()).collect();
        dir_paths.sort();
        for p in dir_paths {
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with(".app") {
                continue;
            }
            if let Some(priority) = MACOS_IDE_PREFIXES
                .iter()
                .position(|prefix| name.starts_with(prefix))
                && !seen.contains(&p)
            {
                seen.push(p.clone());
                matches.push((priority, p));
            }
        }
    }
    matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    matches.into_iter().map(|(_, p)| p).collect()
}

pub fn detect_installed_ides() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut app_dirs = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            let user_apps = PathBuf::from(home).join("Applications");
            app_dirs.push(user_apps.clone());
            app_dirs.push(user_apps.join("JetBrains Toolbox"));
        }
        discover_macos_ides_in_dirs(&app_dirs)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut found = Vec::new();
        let names: &[&str] = if cfg!(windows) {
            &[
                "studio64.exe",
                "idea64.exe",
                "code.cmd",
                "cursor.cmd",
                "windsurf.cmd",
                "trae.cmd",
                "antigravity.cmd",
            ]
        } else {
            &[
                "studio",
                "android-studio",
                "idea",
                "code",
                "cursor",
                "windsurf",
                "trae",
                "antigravity",
                "zed",
            ]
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
        found
    }
}

/// Constructs the pure OS process invocation for opening `loc` in `ide_path` without spawning.
pub(crate) fn build_ide_launch_spec(
    ide_path: &Path,
    loc: &SourceLocation,
) -> io::Result<IdeLaunchSpec> {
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
            return Ok(IdeLaunchSpec {
                program: jb_bin,
                args: vec![
                    OsString::from("--line"),
                    OsString::from(line_str),
                    loc.path.as_os_str().to_os_string(),
                ],
                wait_for_exit: false,
            });
        }

        // 2. VS Code / Cursor / Windsurf / Trae / Antigravity CLI inside Resources/app/bin/
        if let Some(vsc_cli) = find_vscode_family_cli(ide_path) {
            return Ok(IdeLaunchSpec {
                program: vsc_cli,
                args: vec![OsString::from("-g"), OsString::from(file_with_line)],
                wait_for_exit: false,
            });
        }

        // 3. Zed (`Contents/MacOS/cli`)
        let zed_cli = ide_path.join("Contents/MacOS/cli");
        if lower_name.contains("zed") && zed_cli.is_file() {
            return Ok(IdeLaunchSpec {
                program: zed_cli,
                args: vec![OsString::from(file_with_line)],
                wait_for_exit: false,
            });
        }

        // 4. Sublime Text (`Contents/SharedSupport/bin/subl`)
        let subl = ide_path.join("Contents/SharedSupport/bin/subl");
        if subl.is_file() {
            return Ok(IdeLaunchSpec {
                program: subl,
                args: vec![OsString::from(file_with_line)],
                wait_for_exit: false,
            });
        }

        // 5. Generic macOS `.app` fallback via `open -a`
        return Ok(IdeLaunchSpec {
            program: PathBuf::from("open"),
            args: vec![
                OsString::from("-a"),
                ide_path.as_os_str().to_os_string(),
                loc.path.as_os_str().to_os_string(),
            ],
            wait_for_exit: true,
        });
    }

    // Direct CLI executable chosen by user: dispatch flag conventions by basename
    let bin_name = ide_path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let args = if matches!(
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
        vec![
            OsString::from("--line"),
            OsString::from(line_str),
            loc.path.as_os_str().to_os_string(),
        ]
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
        vec![OsString::from("-g"), OsString::from(file_with_line)]
    } else {
        vec![OsString::from(file_with_line)]
    };

    Ok(IdeLaunchSpec {
        program: ide_path.to_path_buf(),
        args,
        wait_for_exit: false,
    })
}

/// Launches the configured IDE at `loc`, validating existence and reaping child handles to avoid zombies.
pub fn open_in_ide(ide_path: &Path, loc: &SourceLocation) -> io::Result<()> {
    let spec = build_ide_launch_spec(ide_path, loc)?;
    if spec.wait_for_exit {
        let output = Command::new(&spec.program).args(&spec.args).output()?;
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
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args);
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

    #[test]
    fn builds_pure_launch_commands_across_ide_families_and_paths_with_spaces() {
        let dir = std::env::temp_dir().join(format!(
            "aui_ide_cmd_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();

        let target_file = dir.join("My Android App/Main Activity 中文.kt");
        let loc = SourceLocation {
            path: target_file.clone(),
            line: 42,
            reason: "Class".into(),
        };
        let expected_file_with_line = format!("{}:42", target_file.display());

        // Missing IDE path -> NotFound
        let err = build_ide_launch_spec(&dir.join("Missing.app"), &loc).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);

        // 1. JetBrains .app bundle (Android Studio)
        let as_app = dir.join("Android Studio.app");
        let as_bin = as_app.join("Contents/MacOS/studio");
        fs::create_dir_all(as_bin.parent().unwrap()).unwrap();
        fs::write(&as_bin, "").unwrap();
        let jb_spec = build_ide_launch_spec(&as_app, &loc).unwrap();
        assert_eq!(jb_spec.program, as_bin);
        assert_eq!(
            jb_spec.args,
            vec![
                OsString::from("--line"),
                OsString::from("42"),
                target_file.as_os_str().to_os_string(),
            ]
        );
        assert!(!jb_spec.wait_for_exit);

        // 2. VS Code family .app bundle (Cursor)
        let cursor_app = dir.join("Cursor.app");
        let cursor_bin = cursor_app.join("Contents/Resources/app/bin/cursor");
        fs::create_dir_all(cursor_bin.parent().unwrap()).unwrap();
        fs::write(&cursor_bin, "").unwrap();
        let vsc_spec = build_ide_launch_spec(&cursor_app, &loc).unwrap();
        assert_eq!(vsc_spec.program, cursor_bin);
        assert_eq!(
            vsc_spec.args,
            vec![
                OsString::from("-g"),
                OsString::from(&expected_file_with_line)
            ]
        );

        // 3. Zed .app bundle
        let zed_app = dir.join("Zed.app");
        let zed_bin = zed_app.join("Contents/MacOS/cli");
        fs::create_dir_all(zed_bin.parent().unwrap()).unwrap();
        fs::write(&zed_bin, "").unwrap();
        let zed_spec = build_ide_launch_spec(&zed_app, &loc).unwrap();
        assert_eq!(zed_spec.program, zed_bin);
        assert_eq!(
            zed_spec.args,
            vec![OsString::from(&expected_file_with_line)]
        );

        // 4. Sublime Text .app bundle
        let subl_app = dir.join("Sublime Text.app");
        let subl_bin = subl_app.join("Contents/SharedSupport/bin/subl");
        fs::create_dir_all(subl_bin.parent().unwrap()).unwrap();
        fs::write(&subl_bin, "").unwrap();
        let subl_spec = build_ide_launch_spec(&subl_app, &loc).unwrap();
        assert_eq!(subl_spec.program, subl_bin);
        assert_eq!(
            subl_spec.args,
            vec![OsString::from(&expected_file_with_line)]
        );

        // 5. Generic .app bundle fallback -> `open -a <app> <file>`
        let generic_app = dir.join("My Custom Editor.app");
        fs::create_dir_all(&generic_app).unwrap();
        let gen_spec = build_ide_launch_spec(&generic_app, &loc).unwrap();
        assert_eq!(gen_spec.program, PathBuf::from("open"));
        assert_eq!(
            gen_spec.args,
            vec![
                OsString::from("-a"),
                generic_app.as_os_str().to_os_string(),
                target_file.as_os_str().to_os_string(),
            ]
        );
        assert!(gen_spec.wait_for_exit);

        // 6. Direct CLI binaries (JetBrains, VSCode family, generic)
        let idea_cli = dir.join("idea64.exe");
        fs::write(&idea_cli, "").unwrap();
        let idea_spec = build_ide_launch_spec(&idea_cli, &loc).unwrap();
        assert_eq!(
            idea_spec.args,
            vec![
                OsString::from("--line"),
                OsString::from("42"),
                target_file.as_os_str().to_os_string(),
            ]
        );

        let windsurf_cli = dir.join("windsurf");
        fs::write(&windsurf_cli, "").unwrap();
        let ws_spec = build_ide_launch_spec(&windsurf_cli, &loc).unwrap();
        assert_eq!(
            ws_spec.args,
            vec![
                OsString::from("-g"),
                OsString::from(&expected_file_with_line)
            ]
        );

        let custom_cli = dir.join("nvim");
        fs::write(&custom_cli, "").unwrap();
        let nv_spec = build_ide_launch_spec(&custom_cli, &loc).unwrap();
        assert_eq!(nv_spec.args, vec![OsString::from(&expected_file_with_line)]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovers_intellij_windsurf_trae_and_antigravity_in_priority_order() {
        let dir = std::env::temp_dir().join(format!(
            "aui_ide_discover_test_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let sys_apps = dir.join("Applications");
        let toolbox = dir.join("Toolbox");
        fs::create_dir_all(&sys_apps).unwrap();
        fs::create_dir_all(&toolbox).unwrap();

        for name in [
            "Notes.app",
            "Trae.app",
            "Antigravity.app",
            "Windsurf.app",
            "IntelliJ IDEA CE.app",
            "Android Studio.app",
        ] {
            fs::create_dir_all(sys_apps.join(name)).unwrap();
        }
        fs::create_dir_all(toolbox.join("IntelliJ IDEA Ultimate.app")).unwrap();

        let found = discover_macos_ides_in_dirs(&[sys_apps.clone(), toolbox.clone()]);
        let names: Vec<String> = found
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(
            names,
            vec![
                "Android Studio.app",
                "IntelliJ IDEA CE.app",
                "IntelliJ IDEA Ultimate.app",
                "Windsurf.app",
                "Trae.app",
                "Antigravity.app",
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
