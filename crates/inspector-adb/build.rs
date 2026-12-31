use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

fn collect_java_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            println!("cargo:rerun-if-changed={}", path.display());
            collect_java_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "java") {
            println!("cargo:rerun-if-changed={}", path.display());
            out.push(path);
        }
    }
}

fn modified_time(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn main() {
    let required = [
        "../../assets/agent/aui_agent.dex",
        "../../assets/agent/libaui_loader_arm64-v8a.so",
        "../../assets/agent/libaui_loader_armeabi-v7a.so",
        "../../assets/agent/libaui_loader_x86_64.so",
    ];
    for rel in required {
        println!("cargo:rerun-if-changed={rel}");
    }

    let mut probe_sources = vec![
        PathBuf::from("../../agent-native/jvmti_loader.c"),
        PathBuf::from("../../scripts/build-agent.sh"),
    ];
    for src in &probe_sources {
        println!("cargo:rerun-if-changed={}", src.display());
    }
    let java_root = Path::new("../../agent-android/src");
    println!("cargo:rerun-if-changed={}", java_root.display());
    collect_java_sources(java_root, &mut probe_sources);

    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|rel| !Path::new(rel).is_file())
        .collect();
    if !missing.is_empty() {
        panic!(
            "Missing prebuilt Android agent assets ({}). Run `./scripts/build-agent.sh` first.",
            missing.join(", ")
        );
    }

    let oldest_asset = required
        .iter()
        .filter_map(|rel| modified_time(Path::new(rel)))
        .min();
    let newest_source = probe_sources
        .iter()
        .filter_map(|path| modified_time(path).map(|ts| (ts, path)))
        .max_by_key(|(ts, _)| *ts);

    if let (Some(asset_ts), Some((src_ts, src_path))) = (oldest_asset, newest_source)
        && src_ts > asset_ts
    {
        let display = src_path
            .strip_prefix("../..")
            .unwrap_or(src_path.as_path())
            .display();
        println!(
            "cargo:warning=Android agent probe source `{display}` is newer than embedded assets in `assets/agent/`. Run `./scripts/build-agent.sh --if-needed` to refresh embedded probes."
        );
    }
}
