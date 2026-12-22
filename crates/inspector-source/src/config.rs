use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn default_true() -> bool {
    true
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
    #[serde(default)]
    pub window_width: Option<f32>,
    #[serde(default)]
    pub window_height: Option<f32>,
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
            window_width: None,
            window_height: None,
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
        let mut cfg: Self = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if cfg.ide_path.is_none() {
            cfg.ide_path = crate::ide::detect_default_ide();
        }
        cfg
    }

    /// Writes config atomically via sibling temp file + rename so crashes cannot corrupt `config.json`.
    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
        fs::write(&tmp, data)?;
        fs::rename(&tmp, path)
    }
}
