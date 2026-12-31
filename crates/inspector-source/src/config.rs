use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static SAVE_LOCK: Mutex<()> = Mutex::new(());
static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

fn parse_config_path_override<'a>(
    args: impl IntoIterator<Item = &'a OsStr>,
    env_val: Option<&OsStr>,
) -> Option<PathBuf> {
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        if arg == OsStr::new("--config-path") {
            if let Some(val) = it.next()
                && !val.is_empty()
            {
                return Some(PathBuf::from(val));
            }
        } else if let Some(s) = arg.to_str()
            && let Some(val) = s.strip_prefix("--config-path=")
            && !val.is_empty()
        {
            return Some(PathBuf::from(val));
        }
    }
    env_val.filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdbFavoriteCommand {
    pub id: String,
    pub title: String,
    /// Raw adb arguments (without leading `adb` or `-s <serial>`), e.g. `shell dumpsys activity top`.
    pub raw_args: String,
    #[serde(default = "default_true")]
    pub device_scoped: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceConfig {
    /// User-selected IDE `.app` bundle or CLI executable path.
    #[serde(default)]
    pub ide_path: Option<PathBuf>,
    #[serde(default)]
    pub package_roots: HashMap<String, PathBuf>,
    #[serde(default)]
    pub recent_roots: Vec<PathBuf>,
    #[serde(default)]
    pub custom_adb_path: Option<PathBuf>,
    #[serde(default)]
    pub last_device_serial: Option<String>,
    #[serde(default)]
    pub last_package_name: Option<String>,
    #[serde(default = "default_true")]
    pub auto_refresh: bool,
    #[serde(default = "default_true")]
    pub compact_system_tree: bool,
    #[serde(default)]
    pub hide_invisible_nodes: bool,
    #[serde(default)]
    pub show_all_bounds: bool,
    #[serde(default = "default_true")]
    pub use_dp_unit: bool,
    /// Enable `< 1 ms` local DevTools-style optimistic property preview overlay (1-click fallback to sync).
    #[serde(default = "default_true")]
    pub optimistic_rendering: bool,
    /// Optional explicit UI theme override ("dark" or "light"); `None` follows OS appearance.
    #[serde(default)]
    pub theme_mode: Option<String>,
    /// Reserved for future window-geometry persistence (currently unused; main window defaults to 1380×860).
    #[serde(default)]
    pub window_width: Option<f32>,
    /// Reserved for future window-geometry persistence (currently unused; main window defaults to 1380×860).
    #[serde(default)]
    pub window_height: Option<f32>,
    #[serde(default)]
    pub adb_favorites: Vec<AdbFavoriteCommand>,
    /// Starred built-in ADB catalog command IDs (e.g. `"dumpsys"`, `"pm_clear"`).
    #[serde(default)]
    pub adb_favorite_cmd_ids: Vec<String>,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            ide_path: None,
            package_roots: HashMap::new(),
            recent_roots: Vec::new(),
            custom_adb_path: None,
            last_device_serial: None,
            last_package_name: None,
            auto_refresh: true,
            compact_system_tree: true,
            hide_invisible_nodes: false,
            show_all_bounds: false,
            use_dp_unit: true,
            optimistic_rendering: true,
            theme_mode: None,
            window_width: None,
            window_height: None,
            adb_favorites: Vec::new(),
            adb_favorite_cmd_ids: Vec::new(),
        }
    }
}

impl SourceConfig {
    pub fn ide_display_name(&self) -> String {
        match &self.ide_path {
            Some(p) => p
                .file_stem()
                .or_else(|| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string()),
            None => "未选择 IDE".to_string(),
        }
    }

    pub fn push_recent_root(&mut self, root: PathBuf) {
        self.recent_roots.retain(|p| p != &root);
        self.recent_roots.insert(0, root);
        self.recent_roots.truncate(8);
    }

    /// Returns an exact package root, or a suggested root sharing >= 3 package segments (multi-flavor apps).
    pub fn root_for_package(&self, pkg: &str) -> Option<&PathBuf> {
        if let Some(exact) = self.package_roots.get(pkg) {
            return Some(exact);
        }
        let base_pkg = pkg.split(':').next().unwrap_or(pkg);
        if let Some(exact) = self.package_roots.get(base_pkg) {
            return Some(exact);
        }
        let mut best: Option<(usize, &PathBuf)> = None;
        for (k, v) in &self.package_roots {
            let common = k
                .split('.')
                .zip(base_pkg.split('.'))
                .take_while(|(a, b)| a == b)
                .count();
            if common >= 3 && best.is_none_or(|(c, _)| common > c) {
                best = Some((common, v));
            }
        }
        best.map(|(_, v)| v)
    }

    pub fn default_config_path() -> Option<PathBuf> {
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let env_val = std::env::var_os("AUI_CONFIG_PATH");
        if let Some(override_path) =
            parse_config_path_override(args.iter().map(OsString::as_os_str), env_val.as_deref())
        {
            return Some(override_path);
        }

        #[cfg(target_os = "macos")]
        {
            let home = std::env::var_os("HOME")?;
            Some(
                PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("Android-UIInspector")
                    .join("config.json"),
            )
        }
        #[cfg(target_os = "windows")]
        {
            let appdata = std::env::var_os("APPDATA")?;
            Some(
                PathBuf::from(appdata)
                    .join("Android-UIInspector")
                    .join("config.json"),
            )
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let base = std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
            Some(base.join("Android-UIInspector").join("config.json"))
        }
    }

    pub fn load_from(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Writes config atomically via a unique sibling temp file + rename serialized by a process
    /// lock so concurrent saves cannot race on the same temp path or corrupt `config.json`.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        let _guard = SAVE_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let seq = SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json");
        let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
        if let Err(e) = fs::write(&tmp, data) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

/// Rejects missing, broad/sensitive, or non-project directories so users never accidentally index
/// their home directory, OS folders, or unrelated personal files.
pub fn validate_source_root(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("所选路径不是有效文件夹：{}", dir.display()));
    }
    let canonical = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if canonical.parent().is_none() {
        return Err("已拦截：不允许将磁盘根目录设为源码目录".into());
    }

    let mut blocked: Vec<PathBuf> = [
        "/System",
        "/Applications",
        "/Library",
        "/Users",
        "/usr",
        "/etc",
        "/var",
        "/tmp",
        "/private/tmp",
        "/bin",
        "/sbin",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();

    for env_key in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(env_key) {
            let h = PathBuf::from(home);
            blocked.push(h.clone());
            for sub in [
                "Desktop",
                "Documents",
                "Downloads",
                "Pictures",
                "Movies",
                "Music",
                "Library",
            ] {
                blocked.push(h.join(sub));
            }
        }
    }

    for b in &blocked {
        let b_canon = fs::canonicalize(b).unwrap_or_else(|_| b.clone());
        if canonical == b_canon {
            return Err(format!(
                "已拦截敏感/系统目录：{}（请选择具体的 Android 项目根目录）",
                dir.display()
            ));
        }
    }

    const MARKERS: &[&str] = &[
        "settings.gradle",
        "settings.gradle.kts",
        "build.gradle",
        "build.gradle.kts",
        "AndroidManifest.xml",
        "WORKSPACE",
        "MODULE.bazel",
        "BUCK",
        "Android.bp",
        "Android.mk",
        ".git",
        "src",
        "app",
    ];
    if !has_project_marker(&canonical, MARKERS, 2) {
        return Err(
            "所选目录未检测到常见 Android 项目结构（如 settings.gradle、build.gradle、AndroidManifest.xml、app 或 src），已拦截防误扫".into(),
        );
    }
    Ok(())
}

fn has_project_marker(dir: &Path, markers: &[&str], remaining_depth: usize) -> bool {
    if markers.iter().any(|m| dir.join(m).exists()) {
        return true;
    }
    if remaining_depth == 0 {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.filter_map(Result::ok).take(64) {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.') || name_str == "build" || name_str == "node_modules" {
            continue;
        }
        if has_project_marker(&p, markers, remaining_depth - 1) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_config_without_adb_favorites_deserializes_with_default() {
        let legacy_json = r#"{"auto_refresh":false,"use_dp_unit":false}"#;
        let cfg: SourceConfig = serde_json::from_str(legacy_json).unwrap();
        assert!(!cfg.auto_refresh);
        assert!(!cfg.use_dp_unit);
        assert!(cfg.adb_favorites.is_empty());
        assert!(cfg.adb_favorite_cmd_ids.is_empty());
    }

    #[test]
    fn adb_favorites_roundtrip_and_default_device_scoped_true() {
        let json = r#"{
            "adb_favorites": [
                { "id": "f1", "title": "Top Activity", "raw_args": "shell dumpsys activity top" }
            ],
            "adb_favorite_cmd_ids": ["dumpsys", "pm_clear"]
        }"#;
        let cfg: SourceConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.adb_favorites.len(), 1);
        assert!(cfg.adb_favorites[0].device_scoped);
        assert_eq!(cfg.adb_favorite_cmd_ids, vec!["dumpsys", "pm_clear"]);

        let serialized = serde_json::to_string(&cfg).unwrap();
        let reparsed: SourceConfig = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reparsed.adb_favorites, cfg.adb_favorites);
        assert_eq!(reparsed.adb_favorite_cmd_ids, cfg.adb_favorite_cmd_ids);
    }

    #[test]
    fn config_path_override_prefers_cli_flag_then_env_and_ignores_empty() {
        let flag_args = [
            OsStr::new("-ApplePersistenceIgnoreState"),
            OsStr::new("YES"),
            OsStr::new("--config-path"),
            OsStr::new("/tmp/cli-config.json"),
        ];
        assert_eq!(
            parse_config_path_override(flag_args, Some(OsStr::new("/tmp/env-config.json"))),
            Some(PathBuf::from("/tmp/cli-config.json"))
        );

        let eq_args = [OsStr::new("--config-path=/tmp/eq-config.json")];
        assert_eq!(
            parse_config_path_override(eq_args, Some(OsStr::new("/tmp/env-config.json"))),
            Some(PathBuf::from("/tmp/eq-config.json"))
        );

        let empty_args: [&OsStr; 0] = [];
        assert_eq!(
            parse_config_path_override(empty_args, Some(OsStr::new("/tmp/env-config.json"))),
            Some(PathBuf::from("/tmp/env-config.json"))
        );

        assert_eq!(
            parse_config_path_override([OsStr::new("--config-path=")], Some(OsStr::new(""))),
            None
        );
    }

    #[test]
    fn concurrent_save_to_across_20_threads_has_zero_enoent_or_corruption() {
        use std::sync::Arc;
        use std::thread;
        use std::time::{SystemTime, UNIX_EPOCH};

        let dir = std::env::temp_dir().join(format!(
            "aui_cfg_race_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = Arc::new(dir.join("config.json"));

        let mut handles = Vec::new();
        for tid in 0..20usize {
            let p = path.clone();
            handles.push(thread::spawn(move || {
                for iter in 0..5usize {
                    let cfg = SourceConfig {
                        last_package_name: Some(format!("com.demo.t{tid}.i{iter}")),
                        auto_refresh: (tid + iter) % 2 == 0,
                        ..Default::default()
                    };
                    cfg.save_to(&p)
                        .unwrap_or_else(|e| panic!("thread {tid} iter {iter} save_to failed: {e}"));
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let raw = fs::read_to_string(&*path).unwrap();
        let parsed: SourceConfig = serde_json::from_str(&raw)
            .expect("config.json must remain valid JSON after concurrent writes");
        assert!(parsed.last_package_name.is_some());

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_json_object_deserializes_to_exact_defaults_and_recent_roots_cap_at_8() {
        let cfg: SourceConfig = serde_json::from_str("{}").unwrap();
        let def = SourceConfig::default();
        assert_eq!(cfg.ide_path, def.ide_path);
        assert!(cfg.package_roots.is_empty());
        assert!(cfg.recent_roots.is_empty());
        assert_eq!(cfg.custom_adb_path, None);
        assert_eq!(cfg.last_device_serial, None);
        assert_eq!(cfg.last_package_name, None);
        assert!(cfg.auto_refresh);
        assert!(cfg.compact_system_tree);
        assert!(!cfg.hide_invisible_nodes);
        assert!(!cfg.show_all_bounds);
        assert!(cfg.use_dp_unit);
        assert_eq!(cfg.theme_mode, None);
        assert_eq!(cfg.window_width, None);
        assert_eq!(cfg.window_height, None);
        assert!(cfg.adb_favorites.is_empty());
        assert!(cfg.adb_favorite_cmd_ids.is_empty());

        // ide_display_name
        assert_eq!(cfg.ide_display_name(), "未选择 IDE");
        let mut with_ide = cfg;
        with_ide.ide_path = Some(PathBuf::from("/Applications/Android Studio.app"));
        assert_eq!(with_ide.ide_display_name(), "Android Studio");

        // push_recent_root deduplicates and caps at 8 entries
        for i in 0..12 {
            with_ide.push_recent_root(PathBuf::from(format!("/repo/proj_{i}")));
        }
        assert_eq!(with_ide.recent_roots.len(), 8);
        assert_eq!(with_ide.recent_roots[0], PathBuf::from("/repo/proj_11"));
        with_ide.push_recent_root(PathBuf::from("/repo/proj_6"));
        assert_eq!(with_ide.recent_roots.len(), 8);
        assert_eq!(with_ide.recent_roots[0], PathBuf::from("/repo/proj_6"));

        // load_from missing or corrupted JSON safely falls back to defaults
        let dir = std::env::temp_dir().join(format!("aui_cfg_corrupt_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bad_path = dir.join("bad.json");
        fs::write(&bad_path, "{broken json").unwrap();
        let loaded_bad = SourceConfig::load_from(&bad_path);
        assert!(
            loaded_bad.auto_refresh && loaded_bad.compact_system_tree && loaded_bad.use_dp_unit
        );
        let loaded_missing = SourceConfig::load_from(&dir.join("missing.json"));
        assert!(loaded_missing.auto_refresh && loaded_missing.use_dp_unit);
        let _ = fs::remove_dir_all(&dir);
    }
}
