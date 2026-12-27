//! Mango mmsg client core, mirroring Go `pkg/ipc/mango/client.go`
//! and `mmsg.go`. Each query/dispatch uses a fresh connection.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::socket;
use crate::watches::WatchSession;

#[derive(Debug, Deserialize)]
struct WireReply {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    data: Option<serde_json::Value>,
}

pub struct Mango {
    pub socket_path: String,
    pub(crate) state: Arc<Mutex<MangoState>>,
}

pub(crate) struct MangoState {
    pub closed: bool,
    pub subscribed: bool,
    pub watch: Option<Arc<WatchSession>>,
}

pub(crate) struct MmsgConn {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

pub(crate) fn dial_mango(socket_path: &str) -> Result<MmsgConn, String> {
    let stream =
        UnixStream::connect(socket_path).map_err(|e| format!("dial {socket_path}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let read_stream = stream
        .try_clone()
        .map_err(|e| format!("dial {socket_path}: {e}"))?;
    Ok(MmsgConn {
        stream,
        reader: BufReader::new(read_stream),
    })
}

pub(crate) const MAX_LINE_BYTES: usize = 1 << 20;

/// Reads one newline-terminated line, capped at [`MAX_LINE_BYTES`].
/// Returns `None` on EOF at a line boundary; a partial final line at
/// EOF is returned as-is.
pub(crate) fn read_capped_line<R: BufRead>(reader: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut buf = Vec::new();
    loop {
        let mut consume_len = 0usize;
        let mut found_newline = false;
        let mut eof = false;
        {
            let available = loop {
                match reader.fill_buf() {
                    Ok(available) => break available,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.to_string()),
                }
            };
            if available.is_empty() {
                eof = true;
            } else if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                found_newline = true;
                consume_len = pos + 1;
                if buf.len() + consume_len > MAX_LINE_BYTES {
                    return Err(format!("mango line exceeds {MAX_LINE_BYTES} bytes"));
                }
                buf.extend_from_slice(&available[..consume_len]);
            } else {
                consume_len = available.len();
                if buf.len() + consume_len > MAX_LINE_BYTES {
                    return Err(format!("mango line exceeds {MAX_LINE_BYTES} bytes"));
                }
                buf.extend_from_slice(available);
            }
        }
        if eof {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        reader.consume(consume_len);
        if found_newline {
            break;
        }
    }
    while buf.last() == Some(&b'\n') || buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(buf))
}

fn looks_like_reply(line: &[u8]) -> bool {
    if line.first() != Some(&b'{') {
        return false;
    }
    match serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(line) {
        Ok(map) => map.contains_key("success") || map.contains_key("error"),
        Err(_) => false,
    }
}

impl MmsgConn {
    pub fn query<T>(&mut self, request: &str) -> Result<T, String>
    where
        T: DeserializeOwned + Default,
    {
        self.stream
            .write_all(format!("{request}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        let line = self.read_line().map_err(|e| format!("{request}: {e}"))?;
        if looks_like_reply(&line) {
            let reply: WireReply = serde_json::from_slice(&line)
                .map_err(|e| format!("{request}: decode reply: {e}"))?;
            if !reply.success {
                if !reply.error.is_empty() {
                    return Err(format!("{request}: {}", reply.error));
                }
                return Err(format!("{request}: dispatch failed"));
            }
            return match reply.data {
                None | Some(serde_json::Value::Null) => Ok(T::default()),
                Some(data) => serde_json::from_value(data).map_err(|e| e.to_string()),
            };
        }
        if line.is_empty() {
            return Ok(T::default());
        }
        serde_json::from_slice(&line).map_err(|e| e.to_string())
    }

    pub fn query_unit(&mut self, request: &str) -> Result<(), String> {
        self.stream
            .write_all(format!("{request}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        let line = self.read_line().map_err(|e| format!("{request}: {e}"))?;
        if looks_like_reply(&line) {
            let reply: WireReply = serde_json::from_slice(&line)
                .map_err(|e| format!("{request}: decode reply: {e}"))?;
            if !reply.success {
                if !reply.error.is_empty() {
                    return Err(format!("{request}: {}", reply.error));
                }
                return Err(format!("{request}: dispatch failed"));
            }
        }
        Ok(())
    }

    pub fn dispatch(&mut self, payload: &str) -> Result<(), String> {
        self.stream
            .write_all(format!("dispatch {payload}\n").as_bytes())
            .map_err(|e| e.to_string())?;
        let line = self
            .read_line()
            .map_err(|e| format!("dispatch {payload:?}: {e}"))?;
        let reply: WireReply = serde_json::from_slice(&line).map_err(|e| {
            format!(
                "dispatch {payload:?}: decode reply {:?}: {e}",
                String::from_utf8_lossy(&line)
            )
        })?;
        if !reply.success {
            if !reply.error.is_empty() {
                return Err(format!("dispatch {payload:?}: {}", reply.error));
            }
            return Err(format!(
                "dispatch {payload:?}: failed: {}",
                String::from_utf8_lossy(&line)
            ));
        }
        Ok(())
    }

    fn read_line(&mut self) -> Result<Vec<u8>, String> {
        match read_capped_line(&mut self.reader)? {
            Some(line) => Ok(line),
            None => Err("unexpected EOF".to_string()),
        }
    }
}

impl Mango {
    pub fn new() -> Result<Self, String> {
        Self::new_with_socket("")
    }

    pub fn new_with_socket(socket_path: &str) -> Result<Self, String> {
        let socket_path = if socket_path.is_empty() {
            socket::resolve_socket_path().map_err(|e| format!("mango: {e}"))?
        } else {
            socket_path.to_string()
        };
        let mut conn = dial_mango(&socket_path).map_err(|e| format!("mango: {e}"))?;
        conn.query_unit("get cursorpos")
            .map_err(|e| format!("mango: validate connection: {e}"))?;
        Ok(Self {
            socket_path,
            state: Arc::new(Mutex::new(MangoState {
                closed: false,
                subscribed: false,
                watch: None,
            })),
        })
    }

    pub fn socket_path(&self) -> &str {
        &self.socket_path
    }

    pub fn close(&self) -> Result<(), String> {
        let watch = {
            let mut state = self.state.lock().unwrap();
            state.closed = true;
            state.watch.take()
        };
        if let Some(watch) = watch {
            watch.close();
        }
        Ok(())
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.state.lock().unwrap().closed
    }

    pub(crate) fn acquire(&self) -> Result<MmsgConn, String> {
        if self.is_closed() {
            return Err("mango: connection closed".to_string());
        }
        if self.socket_path.is_empty() {
            return Err("mango: socket path is empty".to_string());
        }
        dial_mango(&self.socket_path)
    }

    pub(crate) fn query<T>(&self, request: &str) -> Result<T, String>
    where
        T: DeserializeOwned + Default,
    {
        let mut conn = self.acquire()?;
        conn.query(request)
    }

    pub(crate) fn dispatch(
        &self,
        function: &str,
        args: &[&str],
        client_id: &str,
    ) -> Result<(), String> {
        let mut parts: Vec<&str> = Vec::with_capacity(args.len() + 1);
        parts.push(function);
        parts.extend_from_slice(args);
        let mut payload = parts.join(",");
        if !client_id.is_empty() {
            let target = client_target(client_id)?;
            payload = format!("{payload} {target}");
        }
        let mut conn = self.acquire()?;
        conn.dispatch(&payload)
    }
}

pub fn parse_client_id(id: &str) -> Result<u64, String> {
    if id.is_empty() {
        return Err("empty client id".to_string());
    }
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "invalid client id {id:?}: strconv.ParseUint: parsing {id:?}: invalid syntax"
        ));
    }
    id.parse::<u64>().map_err(|_| {
        format!("invalid client id {id:?}: strconv.ParseUint: parsing {id:?}: value out of range")
    })
}

pub fn client_target(id: &str) -> Result<String, String> {
    if id.is_empty() {
        return Err("client id required".to_string());
    }
    parse_client_id(id)?;
    Ok(format!("client,{id}"))
}
