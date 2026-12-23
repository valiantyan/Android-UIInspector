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

fn adb_server_addr() -> SocketAddr {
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

/// Connects to the local ADB server, spawning `adb start-server` once if the daemon is down.
pub fn connect_server(timeout: Duration) -> io::Result<TcpStream> {
    let addr = adb_server_addr();
    match connect_raw(addr, timeout) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => {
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

pub fn host_query(cmd: &str, timeout: Duration) -> io::Result<String> {
    let mut stream = connect_server(timeout)?;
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

pub fn host_version(timeout: Duration) -> io::Result<u32> {
    let hex = host_query("host:version", timeout)?;
    u32::from_str_radix(hex.trim(), 16).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid host:version reply: '{hex}'"),
        )
    })
}

pub fn host_devices_l(timeout: Duration) -> io::Result<String> {
    host_query("host:devices-l", timeout)
}

pub fn host_track_devices_stream() -> io::Result<TcpStream> {
    let mut stream = connect_server(Duration::from_secs(5))?;
    write_adb_cmd(&mut stream, "host:track-devices")?;
    // Allow periodic stop-flag checks while reading frames
    let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
    Ok(stream)
}

/// Opens a direct tunnel to a device service (`shell:...`, `exec-out:...`, `localabstract:...`,
/// `track-jdwp`, `sync:`) without spawning any `adb` child process or reserving a forwarded port.
pub fn device_stream(serial: &str, service: &str, timeout: Duration) -> io::Result<TcpStream> {
    let mut stream = connect_server(timeout)?;
    let transport_cmd = format!("host:transport:{serial}");
    write_adb_cmd(&mut stream, &transport_cmd)?;
    write_adb_cmd(&mut stream, service)?;
    Ok(stream)
}

pub fn device_shell(serial: &str, cmd: &str, timeout: Duration) -> io::Result<Vec<u8>> {
    let mut stream = device_stream(serial, &format!("shell:{cmd}"), timeout)?;
    let mut out = Vec::new();
    stream.read_to_end(&mut out)?;
    Ok(out)
}

pub fn device_shell_text(serial: &str, cmd: &str, timeout: Duration) -> io::Result<String> {
    let bytes = device_shell(serial, cmd, timeout)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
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

/// Queries the current set of active JDWP (debuggable) PIDs from `track-jdwp` in a single frame
/// (~2–3ms) instead of spawning `adb jdwp` with an idle cutoff sleep.
pub fn device_track_jdwp_once(serial: &str, timeout: Duration) -> io::Result<HashSet<u32>> {
    let mut stream = device_stream(serial, "track-jdwp", timeout)?;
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

/// Pushes bytes directly from memory to the device via ADB `sync:SEND` (zero host temp files).
pub fn device_sync_push(
    serial: &str,
    remote_path: &str,
    bytes: &[u8],
    timeout: Duration,
) -> io::Result<()> {
    let mut stream = device_stream(serial, "sync:", timeout)?;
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
    fn mock_adb_host_version_devices_track_jdwp_shell_and_fail() {
        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:version");
                write_hex_reply(&mut sock, "0029");
            },
            |addr| {
                let mut s = connect_raw(addr, Duration::from_secs(2)).unwrap();
                write_adb_cmd(&mut s, "host:version").unwrap();
                let len = read_hex_len(&mut s).unwrap();
                let mut buf = vec![0u8; len];
                s.read_exact(&mut buf).unwrap();
                assert_eq!(String::from_utf8(buf).unwrap(), "0029");
            },
        );

        run_on_mock_addr(
            |mut sock| {
                assert_eq!(read_cmd(&mut sock), "host:transport:emu-1");
                sock.write_all(b"OKAY").unwrap();
                assert_eq!(read_cmd(&mut sock), "track-jdwp");
                write_hex_reply(&mut sock, "1234\n5678\n");
            },
            |addr| {
                let mut s = connect_raw(addr, Duration::from_secs(2)).unwrap();
                write_adb_cmd(&mut s, "host:transport:emu-1").unwrap();
                write_adb_cmd(&mut s, "track-jdwp").unwrap();
                let len = read_hex_len(&mut s).unwrap();
                let mut buf = vec![0u8; len];
                s.read_exact(&mut buf).unwrap();
                assert_eq!(String::from_utf8(buf).unwrap(), "1234\n5678\n");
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
                let mut s = connect_raw(addr, Duration::from_secs(2)).unwrap();
                let err = write_adb_cmd(&mut s, "host:bad").unwrap_err();
                assert!(err.to_string().contains("unknown host service"));
            },
        );
    }

    #[test]
    fn mock_adb_sync_send_streams_bytes_without_temp_files() {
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
                loop {
                    sock.read_exact(&mut tag).unwrap();
                    sock.read_exact(&mut len4).unwrap();
                    let n = u32::from_le_bytes(len4) as usize;
                    if &tag == b"DONE" {
                        break;
                    }
                    assert_eq!(&tag, b"DATA");
                    let mut chunk = vec![0u8; n];
                    sock.read_exact(&mut chunk).unwrap();
                    received.extend_from_slice(&chunk);
                }
                assert_eq!(received, payload_expected);
                sock.write_all(b"OKAY\x00\x00\x00\x00").unwrap();
            },
            move |addr| {
                let mut s = connect_raw(addr, Duration::from_secs(2)).unwrap();
                write_adb_cmd(&mut s, "host:transport:emu-1").unwrap();
                write_adb_cmd(&mut s, "sync:").unwrap();
                let spec = format!("/data/local/tmp/test.bin,{REGULAR_FILE_MODE}");
                s.write_all(b"SEND").unwrap();
                s.write_all(&(spec.len() as u32).to_le_bytes()).unwrap();
                s.write_all(spec.as_bytes()).unwrap();
                for chunk in payload.chunks(SYNC_CHUNK_SIZE) {
                    s.write_all(b"DATA").unwrap();
                    s.write_all(&(chunk.len() as u32).to_le_bytes()).unwrap();
                    s.write_all(chunk).unwrap();
                }
                s.write_all(b"DONE\x00\x00\x00\x00").unwrap();
                s.flush().unwrap();
                let mut reply = [0u8; 8];
                s.read_exact(&mut reply).unwrap();
                assert_eq!(&reply[0..4], b"OKAY");
            },
        );
    }
}
