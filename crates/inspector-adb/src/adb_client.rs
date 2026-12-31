//! Zero-dependency ADB daemon smart-socket client (`127.0.0.1:5037`).
//! Eliminates per-command `adb` CLI subprocess spawning, `adb forward`, and host `$TMPDIR` staging.

use crate::discovery::run_adb_timeout;
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_ADB_PORT: u16 = 5037;
const SYNC_CHUNK_SIZE: usize = 65_536;
const REGULAR_FILE_MODE: u32 = 0o100_644;

pub(crate) fn adb_server_addr() -> SocketAddr {
    let port = std::env::var("ANDROID_ADB_SERVER_PORT")
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(DEFAULT_ADB_PORT);
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

fn connect_raw(addr: SocketAddr, timeout: Duration) -> io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, timeout)?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    Ok(stream)
}

fn connect_at(
    addr: SocketAddr,
    timeout: Duration,
    auto_start_server: bool,
) -> io::Result<TcpStream> {
    match connect_raw(addr, timeout) {
        Ok(s) => Ok(s),
        Err(e) if auto_start_server && e.kind() == io::ErrorKind::ConnectionRefused => {
            let _ = run_adb_timeout(&["start-server"], Duration::from_secs(8));
            connect_raw(addr, timeout)
        }
        Err(e) => Err(e),
    }
}

fn read_hex_len(stream: &mut TcpStream) -> io::Result<usize> {
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf)?;
    let len_str = std::str::from_utf8(&len_buf)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "non-UTF8 ADB length header"))?;
    usize::from_str_radix(len_str, 16).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid ADB hex length: '{len_str}'"),
        )
    })
}

fn read_fail_message(stream: &mut TcpStream) -> String {
    let Ok(len) = read_hex_len(stream) else {
        return "unknown ADB error".into();
    };
    let bounded = len.min(8192);
    let mut buf = vec![0u8; bounded];
    if bounded > 0 && stream.read_exact(&mut buf).is_err() {
        return "truncated ADB error message".into();
    }
    String::from_utf8_lossy(&buf).trim().to_string()
}

pub fn write_adb_cmd(stream: &mut TcpStream, cmd: &str) -> io::Result<()> {
    if cmd.len() > 0xFFFF {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "ADB command exceeds 65535-byte protocol limit: {} bytes",
                cmd.len()
            ),
        ));
    }
    let header = format!("{:04x}{cmd}", cmd.len());
    stream.write_all(header.as_bytes())?;
    stream.flush()?;
    let mut status = [0u8; 4];
    stream.read_exact(&mut status)?;
    match &status {
        b"OKAY" => Ok(()),
        b"FAIL" => {
            let msg = read_fail_message(stream);
            Err(io::Error::other(format!("ADB '{cmd}' failed: {msg}")))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unexpected ADB status for '{cmd}': {:?}",
                String::from_utf8_lossy(other)
            ),
        )),
    }
}

pub(crate) fn host_query_at(
    addr: SocketAddr,
    cmd: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<String> {
    let mut stream = connect_at(addr, timeout, auto_start)?;
    write_adb_cmd(&mut stream, cmd)?;
    let len = read_hex_len(&mut stream)?;
    if len > 16 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("ADB host reply too large: {len}"),
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut buf)?;
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub(crate) fn host_version_at(
    addr: SocketAddr,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<u32> {
    let hex = host_query_at(addr, "host:version", timeout, auto_start)?;
    u32::from_str_radix(hex.trim(), 16).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid host:version reply: '{hex}'"),
        )
    })
}

pub fn host_version(timeout: Duration) -> io::Result<u32> {
    host_version_at(adb_server_addr(), timeout, true)
}

pub(crate) fn host_devices_l_at(
    addr: SocketAddr,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<String> {
    host_query_at(addr, "host:devices-l", timeout, auto_start)
}

pub fn host_devices_l(timeout: Duration) -> io::Result<String> {
    host_devices_l_at(adb_server_addr(), timeout, true)
}

pub fn host_track_devices_stream() -> io::Result<TcpStream> {
    host_track_devices_stream_at(adb_server_addr(), false, true)
}

pub(crate) fn host_track_devices_stream_at(
    addr: SocketAddr,
    long_format: bool,
    auto_start: bool,
) -> io::Result<TcpStream> {
    let mut stream = connect_at(addr, Duration::from_secs(5), auto_start)?;
    let cmd = if long_format {
        "host:track-devices-l"
    } else {
        "host:track-devices"
    };
    write_adb_cmd(&mut stream, cmd)?;
    // Allow periodic stop-flag checks while reading frames
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    Ok(stream)
}

pub(crate) fn device_stream_at(
    addr: SocketAddr,
    serial: &str,
    service: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<TcpStream> {
    let mut stream = connect_at(addr, timeout, auto_start)?;
    let transport_cmd = format!("host:transport:{serial}");
    write_adb_cmd(&mut stream, &transport_cmd)?;
    write_adb_cmd(&mut stream, service)?;
    Ok(stream)
}

/// Opens a direct tunnel to a device service (`shell:...`, `exec-out:...`, `localabstract:...`,
/// `track-jdwp`, `sync:`) without spawning any `adb` child process or reserving a forwarded port.
pub fn device_stream(serial: &str, service: &str, timeout: Duration) -> io::Result<TcpStream> {
    device_stream_at(adb_server_addr(), serial, service, timeout, true)
}

pub(crate) fn device_shell_at(
    addr: SocketAddr,
    serial: &str,
    cmd: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<Vec<u8>> {
    let mut stream = device_stream_at(addr, serial, &format!("shell:{cmd}"), timeout, auto_start)?;
    let mut out = Vec::new();
    stream.read_to_end(&mut out)?;
    Ok(out)
}

pub fn device_shell(serial: &str, cmd: &str, timeout: Duration) -> io::Result<Vec<u8>> {
    device_shell_at(adb_server_addr(), serial, cmd, timeout, true)
}

pub(crate) fn device_shell_text_at(
    addr: SocketAddr,
    serial: &str,
    cmd: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<String> {
    let bytes = device_shell_at(addr, serial, cmd, timeout, auto_start)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn device_shell_text(serial: &str, cmd: &str, timeout: Duration) -> io::Result<String> {
    device_shell_text_at(adb_server_addr(), serial, cmd, timeout, true)
}

/// Runs raw binary command via `exec-out:` (no PTY CRLF translation), falling back to `shell:`
/// only if the device rejects `exec-out:`.
pub fn device_exec_out(serial: &str, cmd: &str, timeout: Duration) -> io::Result<Vec<u8>> {
    match device_stream(serial, &format!("exec-out:{cmd}"), timeout) {
        Ok(mut stream) => {
            let mut out = Vec::new();
            stream.read_to_end(&mut out)?;
            Ok(out)
        }
        Err(_) => device_shell(serial, cmd, timeout),
    }
}

pub(crate) fn device_track_jdwp_stream_at(
    addr: SocketAddr,
    serial: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<TcpStream> {
    let stream = device_stream_at(addr, serial, "track-jdwp", timeout, auto_start)?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    Ok(stream)
}

pub(crate) fn device_track_jdwp_once_at(
    addr: SocketAddr,
    serial: &str,
    timeout: Duration,
    auto_start: bool,
) -> io::Result<HashSet<u32>> {
    let mut stream = device_stream_at(addr, serial, "track-jdwp", timeout, auto_start)?;
    let len = read_hex_len(&mut stream)?;
    if len > 256 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("track-jdwp payload too large: {len}"),
        ));
    }
    let mut buf = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut buf)?;
    }
    let text = String::from_utf8_lossy(&buf);
    let mut pids = HashSet::new();
    for line in text.lines() {
        if let Ok(pid) = line.trim().parse::<u32>() {
            pids.insert(pid);
        }
    }
    Ok(pids)
}

/// Queries the current set of active JDWP (debuggable) PIDs from `track-jdwp` in a single frame
/// (~2–3ms) instead of spawning `adb jdwp` with an idle cutoff sleep.
pub fn device_track_jdwp_once(serial: &str, timeout: Duration) -> io::Result<HashSet<u32>> {
    device_track_jdwp_once_at(adb_server_addr(), serial, timeout, true)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncBatchStats {
    pub pushed: usize,
    pub skipped: usize,
}

fn sync_stat_on_stream(stream: &mut TcpStream, remote_path: &str) -> io::Result<Option<usize>> {
    let path_bytes = remote_path.as_bytes();
    stream.write_all(b"STAT")?;
    stream.write_all(&(path_bytes.len() as u32).to_le_bytes())?;
    stream.write_all(path_bytes)?;
    stream.flush()?;

    let mut rsp = [0u8; 16];
    stream.read_exact(&mut rsp)?;
    if &rsp[0..4] != b"STAT" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unexpected ADB sync STAT reply: {:?}",
                String::from_utf8_lossy(&rsp[0..4])
            ),
        ));
    }
    let mode = u32::from_le_bytes([rsp[4], rsp[5], rsp[6], rsp[7]]);
    let size = u32::from_le_bytes([rsp[8], rsp[9], rsp[10], rsp[11]]) as usize;
    if mode == 0 { Ok(None) } else { Ok(Some(size)) }
}

fn sync_send_on_stream(stream: &mut TcpStream, remote_path: &str, bytes: &[u8]) -> io::Result<()> {
    let spec = format!("{remote_path},{REGULAR_FILE_MODE}");
    let spec_bytes = spec.as_bytes();
    stream.write_all(b"SEND")?;
    stream.write_all(&(spec_bytes.len() as u32).to_le_bytes())?;
    stream.write_all(spec_bytes)?;

    for chunk in bytes.chunks(SYNC_CHUNK_SIZE) {
        stream.write_all(b"DATA")?;
        stream.write_all(&(chunk.len() as u32).to_le_bytes())?;
        stream.write_all(chunk)?;
    }

    let mtime = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0);
    stream.write_all(b"DONE")?;
    stream.write_all(&mtime.to_le_bytes())?;
    stream.flush()?;

    let mut reply_hdr = [0u8; 8];
    stream.read_exact(&mut reply_hdr)?;
    let status = &reply_hdr[0..4];
    let msg_len =
        u32::from_le_bytes([reply_hdr[4], reply_hdr[5], reply_hdr[6], reply_hdr[7]]) as usize;
    match status {
        b"OKAY" => Ok(()),
        b"FAIL" => {
            let bounded = msg_len.min(8192);
            let mut msg_buf = vec![0u8; bounded];
            if bounded > 0 {
                stream.read_exact(&mut msg_buf)?;
            }
            Err(io::Error::other(format!(
                "ADB sync SEND '{remote_path}' failed: {}",
                String::from_utf8_lossy(&msg_buf).trim()
            )))
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "unexpected ADB sync reply: {:?}",
                String::from_utf8_lossy(other)
            ),
        )),
    }
}

/// Pushes multiple files over a single ADB `sync:` stream, using `STAT` to skip files already
/// present on the device with the exact expected byte size (zero shell forks).
pub(crate) fn device_sync_push_if_missing_batch_at(
    addr: SocketAddr,
    serial: &str,
    files: &[(&str, &[u8])],
    timeout: Duration,
    auto_start: bool,
) -> io::Result<SyncBatchStats> {
    if files.is_empty() {
        return Ok(SyncBatchStats::default());
    }
    let mut stream = device_stream_at(addr, serial, "sync:", timeout, auto_start)?;
    let mut stats = SyncBatchStats::default();
    for &(remote_path, bytes) in files {
        if sync_stat_on_stream(&mut stream, remote_path)? == Some(bytes.len()) {
            stats.skipped += 1;
            continue;
        }
        sync_send_on_stream(&mut stream, remote_path, bytes)?;
        stats.pushed += 1;
    }
    let _ = stream.write_all(b"QUIT\x00\x00\x00\x00");
    let _ = stream.flush();
    Ok(stats)
}

pub(crate) fn device_sync_push_if_missing_batch(
    serial: &str,
    files: &[(&str, &[u8])],
    timeout: Duration,
) -> io::Result<SyncBatchStats> {
    device_sync_push_if_missing_batch_at(adb_server_addr(), serial, files, timeout, true)
}

#[cfg(test)]
fn device_sync_push_at(
    addr: SocketAddr,
    serial: &str,
    remote_path: &str,
    bytes: &[u8],
    timeout: Duration,
    auto_start: bool,
) -> io::Result<()> {
    let mut stream = device_stream_at(addr, serial, "sync:", timeout, auto_start)?;
    sync_send_on_stream(&mut stream, remote_path, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn read_cmd(sock: &mut TcpStream) -> String {
        let mut len_buf = [0u8; 4];
        sock.read_exact(&mut len_buf).unwrap();
        let len = usize::from_str_radix(std::str::from_utf8(&len_buf).unwrap(), 16).unwrap();
        let mut buf = vec![0u8; len];
        sock.read_exact(&mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    fn write_hex_reply(sock: &mut TcpStream, body: &str) {
        sock.write_all(b"OKAY").unwrap();
        sock.write_all(format!("{:04x}{body}", body.len()).as_bytes())
            .unwrap();
    }

    fn run_on_mock_addr<F: FnOnce(SocketAddr) + Send + 'static>(
        handler: impl FnOnce(TcpStream) + Send + 'static,
        f: F,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            handler(sock);
        });
        f(addr);
        server.join().unwrap();
    }

    #[test]
    fn host_version_and_query_call_production_wire_logic_including_fail_and_invalid_replies() {
        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:version");
                write_hex_reply(&mut sock, "0029");
            },
            |addr| {
                let ver = host_version_at(addr, Duration::from_secs(2), false).unwrap();
                assert_eq!(ver, 0x29);
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:version");
                write_hex_reply(&mut sock, "zzzz");
            },
            |addr| {
                let err = host_version_at(addr, Duration::from_secs(2), false).unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::InvalidData);
                assert!(err.to_string().contains("invalid host:version reply"));
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:bad");
                let msg = "unknown host service";
                sock.write_all(b"FAIL").unwrap();
                sock.write_all(format!("{:04x}{msg}", msg.len()).as_bytes())
                    .unwrap();
            },
            |addr| {
                let err =
                    host_query_at(addr, "host:bad", Duration::from_secs(2), false).unwrap_err();
                assert!(err.to_string().contains("unknown host service"));
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:corrupt-len");
                sock.write_all(b"OKAYzzzz").unwrap();
            },
            |addr| {
                let err = host_query_at(addr, "host:corrupt-len", Duration::from_secs(2), false)
                    .unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::InvalidData);
                assert!(err.to_string().contains("invalid ADB hex length"));
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:weird");
                sock.write_all(b"NOPE").unwrap();
            },
            |addr| {
                let err =
                    host_query_at(addr, "host:weird", Duration::from_secs(2), false).unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::InvalidData);
                assert!(err.to_string().contains("unexpected ADB status"));
            },
        );
    }

    #[test]
    fn device_track_jdwp_once_and_shell_call_production_functions() {
        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "track-jdwp");
                write_hex_reply(&mut sock, "1234\nnot-a-pid\n5678\n");
            },
            |addr| {
                let pids = device_track_jdwp_once_at(addr, "emu-1", Duration::from_secs(2), false)
                    .unwrap();
                assert_eq!(pids, HashSet::from([1234, 5678]));
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-offline");
                let msg = "device 'emu-offline' not found";
                sock.write_all(b"FAIL").unwrap();
                sock.write_all(format!("{:04x}{msg}", msg.len()).as_bytes())
                    .unwrap();
            },
            |addr| {
                let err =
                    device_track_jdwp_once_at(addr, "emu-offline", Duration::from_secs(2), false)
                        .unwrap_err();
                assert!(err.to_string().contains("not found"));
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "shell:echo hi");
                sock.write_all(b"OKAYhi\n").unwrap();
            },
            |addr| {
                let out = device_shell_at(addr, "emu-1", "echo hi", Duration::from_secs(2), false)
                    .unwrap();
                assert_eq!(out, b"hi\n");
            },
        );
    }

    #[test]
    fn device_sync_push_streams_production_wire_format_and_handles_fail_and_oversize_errors() {
        let payload = vec![0xABu8; SYNC_CHUNK_SIZE + 123];
        let payload_expected = payload.clone();

        run_on_mock_addr(
            move |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "sync:");
                sock.write_all(b"OKAY").unwrap();

                let mut tag = [0u8; 4];
                let mut len4 = [0u8; 4];
                sock.read_exact(&mut tag).unwrap();
                assert_eq!(&tag, b"SEND");
                sock.read_exact(&mut len4).unwrap();
                let spec_len = u32::from_le_bytes(len4) as usize;
                let mut spec = vec![0u8; spec_len];
                sock.read_exact(&mut spec).unwrap();
                assert_eq!(
                    String::from_utf8(spec).unwrap(),
                    format!("/data/local/tmp/test.bin,{REGULAR_FILE_MODE}")
                );

                let mut received = Vec::new();
                let mut chunk_sizes = Vec::new();
                loop {
                    sock.read_exact(&mut tag).unwrap();
                    sock.read_exact(&mut len4).unwrap();
                    if &tag == b"DONE" {
                        // mtime should be a plausible non-zero unix timestamp
                        assert!(u32::from_le_bytes(len4) > 1_000_000_000);
                        break;
                    }
                    assert_eq!(&tag, b"DATA");
                    let n = u32::from_le_bytes(len4) as usize;
                    assert!(n <= SYNC_CHUNK_SIZE);
                    chunk_sizes.push(n);
                    let mut chunk = vec![0u8; n];
                    sock.read_exact(&mut chunk).unwrap();
                    received.extend_from_slice(&chunk);
                }
                assert_eq!(chunk_sizes, vec![SYNC_CHUNK_SIZE, 123]);
                assert_eq!(received, payload_expected);
                sock.write_all(b"OKAY\x00\x00\x00\x00").unwrap();
            },
            move |addr| {
                device_sync_push_at(
                    addr,
                    "emu-1",
                    "/data/local/tmp/test.bin",
                    &payload,
                    Duration::from_secs(2),
                    false,
                )
                .unwrap();
            },
        );

        // Negative: sync FAIL reply with oversized declared length is safely bounded and surfaces error
        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "sync:");
                sock.write_all(b"OKAY").unwrap();

                let mut hdr = [0u8; 8];
                loop {
                    sock.read_exact(&mut hdr).unwrap();
                    if &hdr[0..4] == b"DONE" {
                        break;
                    }
                    let n = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
                    let mut skip = vec![0u8; n];
                    sock.read_exact(&mut skip).unwrap();
                }
                // Declare 20 KB FAIL message; production clamps read to 8192 bytes
                let huge_err = vec![b'E'; 8192];
                sock.write_all(b"FAIL").unwrap();
                sock.write_all(&(20_000u32).to_le_bytes()).unwrap();
                sock.write_all(&huge_err).unwrap();
            },
            |addr| {
                let err = device_sync_push_at(
                    addr,
                    "emu-1",
                    "/data/local/tmp/denied.bin",
                    b"hello",
                    Duration::from_secs(2),
                    false,
                )
                .unwrap_err();
                assert!(err.to_string().contains("ADB sync SEND"));
                assert!(err.to_string().contains("EEEE"));
            },
        );

        // Negative: unexpected sync reply status
        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "sync:");
                sock.write_all(b"OKAY").unwrap();
                let mut hdr = [0u8; 8];
                loop {
                    sock.read_exact(&mut hdr).unwrap();
                    if &hdr[0..4] == b"DONE" {
                        break;
                    }
                    let n = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
                    let mut skip = vec![0u8; n];
                    sock.read_exact(&mut skip).unwrap();
                }
                sock.write_all(b"WAT?\x00\x00\x00\x00").unwrap();
            },
            |addr| {
                let err = device_sync_push_at(
                    addr,
                    "emu-1",
                    "/data/local/tmp/bad.bin",
                    b"x",
                    Duration::from_secs(2),
                    false,
                )
                .unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::InvalidData);
                assert!(err.to_string().contains("unexpected ADB sync reply"));
            },
        );
    }

    #[test]
    fn write_adb_cmd_rejects_oversized_payload_and_distinguishes_disconnect_from_timeout() {
        let oversized = "x".repeat(0x10000);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (_s1, _) = listener.accept().unwrap();
            // Accept second connection and close immediately (disconnect -> UnexpectedEof)
            let (s2, _) = listener.accept().unwrap();
            drop(s2);
            // Accept third connection and hold open silently (timeout -> TimedOut/WouldBlock)
            let (_s3, _) = listener.accept().unwrap();
            thread::sleep(Duration::from_millis(250));
        });

        let mut s1 = connect_raw(addr, Duration::from_secs(2)).unwrap();
        let err = write_adb_cmd(&mut s1, &oversized).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert!(err.to_string().contains("65535"));
        drop(s1);

        let mut s2 = connect_raw(addr, Duration::from_secs(2)).unwrap();
        let disc_err = write_adb_cmd(&mut s2, "host:version").unwrap_err();
        assert!(
            matches!(
                disc_err.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::BrokenPipe
            ),
            "expected disconnect error kind, got {:?}",
            disc_err.kind()
        );
        drop(s2);

        let mut s3 = connect_raw(addr, Duration::from_millis(60)).unwrap();
        let timeout_err = write_adb_cmd(&mut s3, "host:version").unwrap_err();
        assert!(
            matches!(
                timeout_err.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
            ),
            "expected TimedOut/WouldBlock, got {:?}",
            timeout_err.kind()
        );
        drop(s3);
        server.join().unwrap();
    }
}
