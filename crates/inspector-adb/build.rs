use std::path::Path;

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
}
