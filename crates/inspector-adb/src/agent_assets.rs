pub const AGENT_DEX: &[u8] = include_bytes!("../../../assets/agent/aui_agent.dex");
pub const LOADER_ARM64: &[u8] = include_bytes!("../../../assets/agent/libaui_loader_arm64-v8a.so");
pub const LOADER_ARMV7: &[u8] =
    include_bytes!("../../../assets/agent/libaui_loader_armeabi-v7a.so");
pub const LOADER_X86_64: &[u8] = include_bytes!("../../../assets/agent/libaui_loader_x86_64.so");

pub fn loader_for_abi(abi: &str) -> Option<(&'static str, &'static [u8])> {
    let normalized = abi.trim();
    if normalized.starts_with("arm64") {
        Some(("arm64-v8a", LOADER_ARM64))
    } else if normalized.starts_with("armeabi") {
        Some(("armeabi-v7a", LOADER_ARMV7))
    } else if normalized.starts_with("x86_64") {
        Some(("x86_64", LOADER_X86_64))
    } else {
        None
    }
}

/// Compact FNV-1a 64-bit hex fingerprint for content-addressed probe filenames on device.
pub fn short_hash(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:08x}", (h ^ (h >> 32)) as u32)
}
