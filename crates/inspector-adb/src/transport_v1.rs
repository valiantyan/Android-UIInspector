//! Legacy Wire v1 single-stream RPC client retained solely for backward compatibility with
//! older already-attached probes (`protocol_version <= 1`).

use crate::WakeCallback;
use crate::session::SessionEvent;
use inspector_protocol::{
    AgentMessage, AgentRequest, FRAME_JSON, FRAME_JSON_ZLIB, FRAME_PNG, decode_json_payload,
    read_frame, write_json_frame,
};
use std::io::{self, BufReader, BufWriter};
use std::net::{Shutdown, TcpStream};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Duration;

enum ResponseItem {
    Message {
        msg: Box<AgentMessage>,
        png: Option<Vec<u8>>,
    },
    Error(String),
}

struct RpcChannel {
    writer: BufWriter<TcpStream>,
    resp_rx: mpsc::Receiver<ResponseItem>,
}

pub(crate) struct LegacyV1Client {
    rpc: Mutex<RpcChannel>,
    /// Separate clone solely to invoke `shutdown(Shutdown::Both)` without contending with `rpc`.
    shutdown_handle: TcpStream,
}

impl LegacyV1Client {
    pub(crate) fn from_connected_stream(
        stream: TcpStream,
        wake: Option<WakeCallback>,
    ) -> io::Result<(Self, mpsc::Receiver<SessionEvent>)> {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
        let reader_sock = stream.try_clone()?;
        let shutdown_handle = stream.try_clone()?;

        let (resp_tx, resp_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();

        let emit_event = move |ev: SessionEvent| {
            if event_tx.send(ev).is_ok()
                && let Some(cb) = &wake
            {
                cb();
            }
        };

        thread::spawn(move || {
            let mut reader = BufReader::with_capacity(64 * 1024, reader_sock);
            loop {
                match read_frame(&mut reader) {
                    Ok((kind @ (FRAME_JSON | FRAME_JSON_ZLIB), payload)) => {
                        match decode_json_payload::<AgentMessage>(kind, &payload) {
                            Ok(AgentMessage::PageChanged { reason }) => {
                                emit_event(SessionEvent::PageChanged { reason });
                            }
                            Ok(AgentMessage::NetworkEvent { record }) => {
                                emit_event(SessionEvent::NetworkEvent(Box::new(record)));
                            }
                            Ok(msg) => {
                                let needs_png = matches!(
                                    &msg,
                                    AgentMessage::Snapshot {
                                        has_screenshot_frame: true,
                                        ..
                                    }
                                );
                                let png = if needs_png {
                                    match read_frame(&mut reader) {
                                        Ok((FRAME_PNG, bytes)) => Some(bytes),
                                        Ok((other, _)) => {
                                            let reason = format!(
                                                "Expected screenshot frame, got kind {other}"
                                            );
                                            emit_event(SessionEvent::Disconnected {
                                                reason: reason.clone(),
                                            });
                                            let _ = resp_tx.send(ResponseItem::Error(reason));
                                            break;
                                        }
                                        Err(e) => {
                                            emit_event(SessionEvent::Disconnected {
                                                reason: e.to_string(),
                                            });
                                            let _ =
                                                resp_tx.send(ResponseItem::Error(e.to_string()));
                                            break;
                                        }
                                    }
                                } else {
                                    None
                                };
                                let _ = resp_tx.send(ResponseItem::Message {
                                    msg: Box::new(msg),
                                    png,
                                });
                            }
                            Err(e) => {
                                let reason = format!("Decode error: {e}");
                                emit_event(SessionEvent::Disconnected {
                                    reason: reason.clone(),
                                });
                                let _ = resp_tx.send(ResponseItem::Error(reason));
                                break;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        emit_event(SessionEvent::Disconnected {
                            reason: e.to_string(),
                        });
                        let _ = resp_tx.send(ResponseItem::Error(e.to_string()));
                        break;
                    }
                }
            }
        });

        let client = Self {
            rpc: Mutex::new(RpcChannel {
                writer: BufWriter::with_capacity(16 * 1024, stream),
                resp_rx,
            }),
            shutdown_handle,
        };
        Ok((client, event_rx))
    }

    pub(crate) fn request_with_timeout(
        &self,
        req: &AgentRequest,
        timeout: Duration,
    ) -> io::Result<(AgentMessage, Option<Vec<u8>>)> {
        let mut ch = self
            .rpc
            .lock()
            .map_err(|_| io::Error::other("rpc channel poisoned"))?;
        if let Err(e) = write_json_frame(&mut ch.writer, req) {
            let _ = self.shutdown_handle.shutdown(Shutdown::Both);
            return Err(e);
        }
        match ch.resp_rx.recv_timeout(timeout) {
            Ok(ResponseItem::Message { msg, png }) => Ok((*msg, png)),
            Ok(ResponseItem::Error(err)) => Err(io::Error::other(err)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Legacy v1 single-stream fallback must close on timeout to avoid frame desync
                let _ = self.shutdown_handle.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Agent response timed out",
                ))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = self.shutdown_handle.shutdown(Shutdown::Both);
                Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    "Agent connection closed",
                ))
            }
        }
    }

    pub(crate) fn close_sync(&self) {
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
    }

    #[cfg(test)]
    pub(crate) fn with_closed_response_channel(stream: TcpStream) -> io::Result<Self> {
        let shutdown_handle = stream.try_clone()?;
        let (resp_tx, resp_rx) = mpsc::channel();
        drop(resp_tx);
        Ok(Self {
            rpc: Mutex::new(RpcChannel {
                writer: BufWriter::new(stream),
                resp_rx,
            }),
            shutdown_handle,
        })
    }
}

impl Drop for LegacyV1Client {
    fn drop(&mut self) {
        let _ = self.shutdown_handle.shutdown(Shutdown::Both);
    }
}
