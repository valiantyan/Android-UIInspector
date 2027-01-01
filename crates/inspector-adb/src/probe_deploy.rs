//! Content-addressed JVMTI probe staging, background single-`sync:` pre-push, single-`shell:`
//! cold deployment (Android 14+ Safer DCL `chmod 555`/`444`, zero `/data/local/tmp` `rm -f` for
//! cross-App reuse), and compact socket readiness polling.

use crate::adb_client::{self, SyncBatchStats};
use crate::agent_assets::{AGENT_DEX, LOADER_ARM64, LOADER_ARMV7, loader_for_abi, short_hash};
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

pub(crate) const MAX_PACKAGE_NAME_LEN: usize = 255;

/// Compact polling backoff schedule (ms) waiting for `localabstract:aui_<pid>` after `attach-agent`.
pub(crate) const AGENT_READY_POLL_BACKOFFS_MS: &[u64] = &[5, 5, 10, 15, 20, 30, 40, 50];

pub(crate) fn agent_poll_backoff_ms(attempt: usize) -> u64 {
    AGENT_READY_POLL_BACKOFFS_MS[attempt.min(AGENT_READY_POLL_BACKOFFS_MS.len() - 1)]
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrepushOutcome {
    pub pushed: usize,
    pub skipped: usize,
}

impl From<SyncBatchStats> for PrepushOutcome {
    fn from(s: SyncBatchStats) -> Self {
        Self {
            pushed: s.pushed,
            skipped: s.skipped,
        }
    }
}

pub(crate) fn validate_package_name(pkg: &str) -> io::Result<()> {
    if pkg.is_empty()
        || pkg.len() > MAX_PACKAGE_NAME_LEN
        || pkg.starts_with('.')
        || pkg.ends_with('.')
        || pkg.contains("..")
        || !pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Invalid Android package name: '{pkg}'"),
        ));
    }
    Ok(())
}

/// Validates full Android process name (package plus optional `:suffix` segments) against shell injection.
pub(crate) fn validate_process_name(proc_name: &str) -> io::Result<()> {
    if proc_name.len() > MAX_PACKAGE_NAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Android process name exceeds {MAX_PACKAGE_NAME_LEN} bytes"),
        ));
    }
    let mut parts = proc_name.split(':');
    let Some(base) = parts.next() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Empty Android process name",
        ));
    };
    validate_package_name(base)?;
    for suffix in parts {
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid Android process name: '{proc_name}'"),
            ));
        }
    }
    Ok(())
}

pub(crate) fn shell_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

pub(crate) fn build_run_as_prefix(base_pkg: &str, user_id: u32) -> io::Result<String> {
    validate_package_name(base_pkg)?;
    let quoted_base_pkg = shell_single_quote(base_pkg);
    if user_id > 0 {
        Ok(format!("run-as --user {user_id} {quoted_base_pkg}"))
    } else {
        Ok(format!("run-as {quoted_base_pkg}"))
    }
}

pub(crate) fn format_attach_agent_invocation(pid: u32, proc_name: &str) -> io::Result<String> {
    validate_process_name(proc_name)?;
    let quoted_proc = shell_single_quote(proc_name);
    Ok(format!(
        "(cmd activity attach-agent {pid} \"$ARG\" || am attach-agent {quoted_proc} \"$ARG\")"
    ))
}

pub(crate) fn loader_filename(abi_name: &str, loader_bytes: &[u8]) -> String {
    let so_hash = short_hash(loader_bytes);
    format!("libaui_loader_{abi_name}_{so_hash}.so")
}

pub(crate) fn dex_filename() -> String {
    let dex_hash = short_hash(AGENT_DEX);
    format!("aui_agent_{dex_hash}.dex")
}

pub(crate) fn prepush_artifacts_for_abi(device_abi: &str) -> Vec<(String, &'static [u8])> {
    let mut items: Vec<(String, &'static [u8])> = Vec::with_capacity(3);
    let normalized = device_abi.trim();
    if normalized.starts_with("arm64") {
        // Pre-push both 64-bit and tiny 9KB 32-bit loaders so 32-bit apps on arm64 devices also hit.
        items.push((
            format!(
                "/data/local/tmp/{}",
                loader_filename("arm64-v8a", LOADER_ARM64)
            ),
            LOADER_ARM64,
        ));
        items.push((
            format!(
                "/data/local/tmp/{}",
                loader_filename("armeabi-v7a", LOADER_ARMV7)
            ),
            LOADER_ARMV7,
        ));
    } else if let Some((abi_name, bytes)) = loader_for_abi(normalized) {
        items.push((
            format!("/data/local/tmp/{}", loader_filename(abi_name, bytes)),
            bytes,
        ));
    }
    items.push((format!("/data/local/tmp/{}", dex_filename()), AGENT_DEX));
    items
}

/// Pre-pushes content-addressed `.so` loader(s) and `.dex` to `/data/local/tmp/` over a single
/// ADB `sync:` stream, skipping any file already present with matching size.
pub fn prepush_probe_for_device(serial: &str, device_abi: &str) -> io::Result<PrepushOutcome> {
    prepush_probe_for_device_at(
        adb_client::adb_server_addr(),
        serial,
        device_abi,
        Duration::from_secs(15),
        true,
    )
}

pub(crate) fn prepush_probe_for_device_at(
    addr: SocketAddr,
    serial: &str,
    device_abi: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<PrepushOutcome> {
    let owned = prepush_artifacts_for_abi(device_abi);
    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(path, bytes)| (path.as_str(), *bytes))
        .collect();
    let stats =
        adb_client::device_sync_push_if_missing_batch_at(addr, serial, &refs, timeout, auto_start)?;
    Ok(stats.into())
}

/// On-demand single-`sync:` push for a single specific ABI + DEX when `/data/local/tmp` misses.
pub(crate) fn push_probe_pair_for_abi(
    serial: &str,
    abi_name: &str,
    loader_bytes: &[u8],
) -> io::Result<PrepushOutcome> {
    let tmp_so = format!(
        "/data/local/tmp/{}",
        loader_filename(abi_name, loader_bytes)
    );
    let tmp_dex = format!("/data/local/tmp/{}", dex_filename());
    let stats = adb_client::device_sync_push_if_missing_batch(
        serial,
        &[(&tmp_so, loader_bytes), (&tmp_dex, AGENT_DEX)],
        Duration::from_secs(15),
    )?;
    Ok(stats.into())
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum SingleShellAbiMode<'a> {
    AutoArm64OrArmv7 { so64: &'a str, so32: &'a str },
    Fixed { abi: &'a str, so_name: &'a str },
}

/// Builds a single `shell:` command that combines:
/// 1. Target process ABI detection (`readlink /proc/<pid>/exe`) on arm64 devices,
/// 2. `code_cache` creation and atomic copy-if-missing (`chmod 555` `.so`, `chmod 444` `.dex` for
///    Android 14+ Safer DCL, never overwriting already-mapped binaries),
/// 3. Keeping `/data/local/tmp/<hash>` intact (NO `rm -f`) for zero-`sync:` cross-App reuse,
/// 4. Immediate `attach-agent` invocation.
///
/// Emits `__AUI_NEED_PUSH__:<abi>` when `/data/local/tmp/` does not yet contain a required file so
/// callers can fall back to on-demand single-`sync:` push seamlessly.
pub(crate) fn build_single_shell_deploy_and_attach_cmd(
    pid: u32,
    run_as_prefix: &str,
    abi_mode: SingleShellAbiMode<'_>,
    dex_name: &str,
    socket_name: &str,
    attach_invocation: &str,
) -> String {
    let abi_preamble = match abi_mode {
        SingleShellAbiMode::AutoArm64OrArmv7 { so64, so32 } => format!(
            "EXE=$(readlink /proc/{pid}/exe 2>/dev/null || true); \
             case \"$EXE\" in *app_process32*) ABI=armeabi-v7a; SO={so32};; *) ABI=arm64-v8a; SO={so64};; esac;"
        ),
        SingleShellAbiMode::Fixed { abi, so_name } => format!("ABI={abi}; SO={so_name};"),
    };

    format!(
        "{abi_preamble} \
         DEX={dex_name}; \
         APP_DIR=$({run_as_prefix} sh -c \"mkdir -p code_cache && \
         if [ ! -f code_cache/$SO ]; then \
           if [ ! -f /data/local/tmp/$SO ]; then echo __AUI_NEED_PUSH__:$ABI; exit 2; fi; \
           cp /data/local/tmp/$SO code_cache/$SO.\\$\\$ && chmod 555 code_cache/$SO.\\$\\$ && mv code_cache/$SO.\\$\\$ code_cache/$SO; \
         fi && \
         if [ ! -f code_cache/$DEX ]; then \
           if [ ! -f /data/local/tmp/$DEX ]; then echo __AUI_NEED_PUSH__:$ABI; exit 2; fi; \
           cp /data/local/tmp/$DEX code_cache/$DEX.\\$\\$ && chmod 444 code_cache/$DEX.\\$\\$ && mv code_cache/$DEX.\\$\\$ code_cache/$DEX; \
         fi && pwd\"); \
         case \"$APP_DIR\" in *__AUI_NEED_PUSH__*) echo \"$APP_DIR\"; exit 2;; esac; \
         if [ -z \"$APP_DIR\" ]; then echo __AUI_DEPLOY_ERR__; exit 1; fi; \
         ARG=\"$APP_DIR/code_cache/$SO=$APP_DIR/code_cache/$DEX:{socket_name}\"; \
         {attach_invocation} && echo __AUI_ATTACHED__"
    )
}

pub(crate) fn parse_need_push_abi(output: &str) -> Option<&str> {
    let idx = output.find("__AUI_NEED_PUSH__:")?;
    let rest = &output[idx + "__AUI_NEED_PUSH__:".len()..];
    let abi = rest.split_whitespace().next()?.trim();
    (!abi.is_empty()).then_some(abi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    #[test]
    fn compact_poll_backoff_sequence_starts_with_5_5_10_15_20_and_clamps() {
        let seq: Vec<u64> = (0..10).map(agent_poll_backoff_ms).collect();
        assert_eq!(seq, vec![5, 5, 10, 15, 20, 30, 40, 50, 50, 50]);
    }

    #[test]
    fn single_shell_deploy_script_preserves_safer_dcl_no_rm_f_multiuser_and_abi_detect() {
        let run_as_primary = build_run_as_prefix("com.demo.app", 0).unwrap();
        assert_eq!(run_as_primary, "run-as 'com.demo.app'");
        let run_as_work = build_run_as_prefix("com.demo.app", 10).unwrap();
        assert_eq!(run_as_work, "run-as --user 10 'com.demo.app'");
        assert!(build_run_as_prefix("com.demo;id", 0).is_err());

        let attach = format_attach_agent_invocation(4321, "com.demo.app:push").unwrap();
        let cmd = build_single_shell_deploy_and_attach_cmd(
            4321,
            &run_as_work,
            SingleShellAbiMode::AutoArm64OrArmv7 {
                so64: "libaui_loader_arm64-v8a_11112222.so",
                so32: "libaui_loader_armeabi-v7a_33334444.so",
            },
            "aui_agent_cafebabe.dex",
            "aui_4321",
            &attach,
        );

        // Single-shell inline ABI detection
        assert!(cmd.contains("readlink /proc/4321/exe"));
        assert!(cmd.contains(
            "*app_process32*) ABI=armeabi-v7a; SO=libaui_loader_armeabi-v7a_33334444.so;;"
        ));
        assert!(cmd.contains("*) ABI=arm64-v8a; SO=libaui_loader_arm64-v8a_11112222.so;;"));

        // Multi-user run-as + Android 14+ Safer DCL atomic cp -> chmod 555/444 -> mv
        assert!(cmd.contains("run-as --user 10 'com.demo.app' sh -c \"mkdir -p code_cache"));
        assert!(cmd.contains(
            r"cp /data/local/tmp/$SO code_cache/$SO.\$\$ && chmod 555 code_cache/$SO.\$\$ && mv code_cache/$SO.\$\$ code_cache/$SO"
        ));
        assert!(cmd.contains(
            r"cp /data/local/tmp/$DEX code_cache/$DEX.\$\$ && chmod 444 code_cache/$DEX.\$\$ && mv code_cache/$DEX.\$\$ code_cache/$DEX"
        ));
        // Preserves /data/local/tmp staging files for cross-App reuse (NO rm -f!)
        assert!(
            !cmd.contains("rm -f"),
            "single-shell cold deploy must NOT remove /data/local/tmp staging files: {cmd}"
        );
        assert!(cmd.contains("__AUI_NEED_PUSH__:$ABI"));
        assert!(cmd.contains("__AUI_DEPLOY_ERR__"));
        assert!(cmd.contains(
            "(cmd activity attach-agent 4321 \"$ARG\" || am attach-agent 'com.demo.app:push' \"$ARG\") && echo __AUI_ATTACHED__"
        ));

        assert_eq!(
            parse_need_push_abi("noise\n__AUI_NEED_PUSH__:arm64-v8a\n"),
            Some("arm64-v8a")
        );
        assert_eq!(parse_need_push_abi("__AUI_ATTACHED__"), None);
    }

    #[test]
    fn rejects_invalid_and_overlong_package_and_process_names() {
        let max_valid = format!("com.{}", "a".repeat(MAX_PACKAGE_NAME_LEN - 4));
        assert_eq!(max_valid.len(), MAX_PACKAGE_NAME_LEN);
        assert!(validate_package_name(&max_valid).is_ok());

        let too_long = format!("com.{}", "a".repeat(MAX_PACKAGE_NAME_LEN - 3));
        assert!(validate_package_name(&too_long).is_err());

        for bad in [
            "",
            "..",
            ".leading",
            "trailing.",
            "com..double",
            "com/slash",
            "com.foo; rm -rf /",
            "com.app name",
            "com.app\nrm",
        ] {
            assert!(validate_package_name(bad).is_err(), "bad pkg: {bad:?}");
        }
        assert!(validate_process_name("com.example.app:remote").is_ok());
        assert!(validate_process_name("com.example.app:remote; id").is_err());
        assert!(validate_process_name("com.example.app:$(whoami)").is_err());
        assert!(validate_process_name("com.example.app:").is_err());
        assert!(validate_process_name(":remote").is_err());
    }

    #[test]
    fn prepush_uses_single_sync_stream_and_skips_matching_existing_files() {
        fn read_adb_cmd(sock: &mut TcpStream) -> String {
            let mut len_buf = [0u8; 4];
            sock.read_exact(&mut len_buf).unwrap();
            let len = usize::from_str_radix(std::str::from_utf8(&len_buf).unwrap(), 16).unwrap();
            let mut buf = vec![0u8; len];
            sock.read_exact(&mut buf).unwrap();
            String::from_utf8(buf).unwrap()
        }

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let expected_dex_path = format!("/data/local/tmp/{}", dex_filename());
        let expected_dex_len = AGENT_DEX.len() as u32;

        let server = thread::spawn(move || {
            // Exactly ONE TCP connection + ONE `sync:` session for all 3 artifacts on arm64-v8a
            let (mut sock, _) = listener.accept().unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "host:transport:emu-prepush");
            sock.write_all(b"OKAY").unwrap();
            assert_eq!(read_adb_cmd(&mut sock), "sync:");
            sock.write_all(b"OKAY").unwrap();

            let mut pushed_paths = Vec::new();
            let mut stat_paths = Vec::new();
            loop {
                let mut tag = [0u8; 4];
                let mut len4 = [0u8; 4];
                sock.read_exact(&mut tag).unwrap();
                sock.read_exact(&mut len4).unwrap();
                if &tag == b"QUIT" {
                    break;
                }
                let n = u32::from_le_bytes(len4) as usize;
                let mut body = vec![0u8; n];
                sock.read_exact(&mut body).unwrap();
                if &tag == b"STAT" {
                    let p = String::from_utf8(body).unwrap();
                    stat_paths.push(p.clone());
                    // Pretend DEX already exists with matching size; loaders are missing
                    if p == expected_dex_path {
                        let mut rsp = [0u8; 16];
                        rsp[0..4].copy_from_slice(b"STAT");
                        rsp[4..8].copy_from_slice(&0o100_644u32.to_le_bytes());
                        rsp[8..12].copy_from_slice(&expected_dex_len.to_le_bytes());
                        rsp[12..16].copy_from_slice(&1_700_000_000u32.to_le_bytes());
                        sock.write_all(&rsp).unwrap();
                    } else {
                        let mut rsp = [0u8; 16];
                        rsp[0..4].copy_from_slice(b"STAT");
                        sock.write_all(&rsp).unwrap();
                    }
                } else if &tag == b"SEND" {
                    let spec = String::from_utf8(body).unwrap();
                    let path = spec.split(',').next().unwrap().to_string();
                    pushed_paths.push(path);
                    loop {
                        let mut t = [0u8; 4];
                        let mut l = [0u8; 4];
                        sock.read_exact(&mut t).unwrap();
                        sock.read_exact(&mut l).unwrap();
                        if &t == b"DONE" {
                            break;
                        }
                        assert_eq!(&t, b"DATA");
                        let dn = u32::from_le_bytes(l) as usize;
                        let mut chunk = vec![0u8; dn];
                        sock.read_exact(&mut chunk).unwrap();
                    }
                    sock.write_all(b"OKAY\x00\x00\x00\x00").unwrap();
                } else {
                    panic!("unexpected sync tag: {:?}", String::from_utf8_lossy(&tag));
                }
            }
            (stat_paths, pushed_paths)
        });

        let outcome = prepush_probe_for_device_at(
            addr,
            "emu-prepush",
            "arm64-v8a",
            Duration::from_secs(3),
            false,
        )
        .unwrap();
        let (stat_paths, pushed_paths) = server.join().unwrap();
        assert_eq!(stat_paths.len(), 3);
        assert_eq!(
            outcome,
            PrepushOutcome {
                pushed: 2,
                skipped: 1
            }
        );
        assert_eq!(pushed_paths.len(), 2);
        assert!(pushed_paths.iter().all(|p| p.ends_with(".so")));
    }
}
