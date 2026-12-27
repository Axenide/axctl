use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;

use axctl_ipc::IpcError;
use axctl_protocol::{LimitedReader, MAX_REQUEST_BYTES, read_value};
use serde_json::Value;

use super::Niri;

pub(crate) fn go_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Mirrors Go's `Sscanf(id, "%d", &uint64)`: leading unsigned digits,
/// trailing junk tolerated.
pub(crate) fn scan_u64(s: &str) -> Option<u64> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    s[..i].parse::<u64>().ok()
}

fn scan_i64(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    s[..i].parse().ok()
}

pub(crate) fn parse_uint64_id(id: &str) -> Result<u64, IpcError> {
    if id.is_empty() {
        return Err(IpcError::Message("empty id".to_string()));
    }
    scan_u64(id)
        .ok_or_else(|| IpcError::Message(format!("invalid id {}: expected integer", go_quote(id))))
}

/// Reads and decodes one `{Ok|Err}` reply value from a buffered reader.
pub(crate) fn read_reply_value<R: std::io::Read>(
    reader: &mut LimitedReader<R>,
) -> Result<Value, IpcError> {
    reader.reset(MAX_REQUEST_BYTES);
    let value = read_value(reader)
        .map_err(|e| IpcError::Message(e.to_string()))?
        .ok_or_else(|| IpcError::Message("EOF".to_string()))?;
    Ok(value)
}

/// Extracts the Ok payload (or errors with the niri error message).
pub(crate) fn reply_ok(reply: &Value) -> Result<Value, IpcError> {
    if let Some(err) = reply.get("Err") {
        if !err.is_null() {
            if let Some(msg) = err.as_str() {
                return Err(IpcError::Message(format!("niri error: {msg}")));
            }
            return Err(IpcError::Message(format!("niri error: {err}")));
        }
    }
    Ok(reply.get("Ok").cloned().unwrap_or(Value::Null))
}

impl Niri {
    pub(crate) fn dial(&self) -> Result<UnixStream, IpcError> {
        UnixStream::connect(&self.inner.socket_path).map_err(|e| IpcError::Message(e.to_string()))
    }

    pub(crate) fn write_request(&self, conn: &mut UnixStream, req: &Value) -> Result<(), IpcError> {
        let text = serde_json::to_string(req).map_err(|e| IpcError::Message(e.to_string()))?;
        conn.write_all(text.as_bytes())
            .map_err(|e| IpcError::Message(e.to_string()))?;
        conn.write_all(b"\n")
            .map_err(|e| IpcError::Message(e.to_string()))?;
        let _ = conn.shutdown(std::net::Shutdown::Write);
        Ok(())
    }

    /// One request/response round trip. Returns the Ok payload
    /// (`Value::Null` when absent).
    pub(crate) fn request_raw(&self, req: &Value) -> Result<Value, IpcError> {
        let _guard = self.inner.mu.lock().unwrap();
        let mut conn = self.dial()?;
        self.write_request(&mut conn, req)?;
        let mut reader = LimitedReader::new(BufReader::new(conn), MAX_REQUEST_BYTES);
        let reply = read_reply_value(&mut reader)?;
        reply_ok(&reply)
    }

    pub(crate) fn request(&self, req: &Value) -> Result<(), IpcError> {
        let ok = self.request_raw(req)?;
        let _ = ok;
        Ok(())
    }

    pub(crate) fn typed<T: serde::de::DeserializeOwned>(&self, req: &Value) -> Result<T, IpcError> {
        let ok = self.request_raw(req)?;
        if ok.is_null() {
            return Err(IpcError::Message(
                "unexpected end of JSON input".to_string(),
            ));
        }
        serde_json::from_value(ok).map_err(|e| IpcError::Message(e.to_string()))
    }

    pub(crate) fn request_action(&self, action: Value) -> Result<(), IpcError> {
        self.request(&serde_json::json!({"Action": action}))
    }

    pub(crate) fn window_id_field(&self, id: &str) -> Result<Option<u64>, IpcError> {
        if id.is_empty() {
            return Ok(None);
        }
        Ok(Some(parse_uint64_id(id)?))
    }

    pub(crate) fn workspace_reference(&self, workspace_id: &str) -> Result<Value, IpcError> {
        if workspace_id.is_empty() {
            return Err(IpcError::Message("workspace id required".to_string()));
        }
        if let Some(v) = scan_u64(workspace_id) {
            return Ok(serde_json::json!({"reference": {"Id": v}}));
        }
        if let Some(idx) = scan_i64(workspace_id) {
            if idx < 0 || idx > 255 {
                return Err(IpcError::Message(format!(
                    "workspace index out of range: {idx}"
                )));
            }
            return Ok(serde_json::json!({"reference": {"Index": idx}}));
        }
        Ok(serde_json::json!({"reference": {"Name": workspace_id}}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write as IoWrite};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    struct FakeNiri {
        path: String,
        requests: Arc<Mutex<Vec<Value>>>,
    }

    fn start_fake(replies: Vec<String>) -> FakeNiri {
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join(format!("axctl-niri-fake-{}-{n}.sock", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let requests: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        thread::spawn(move || {
            for reply in &replies {
                let Ok((mut conn, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok() {
                    if let Ok(value) = serde_json::from_str(line.trim()) {
                        recorded.lock().unwrap().push(value);
                    }
                }
                let _ = conn.write_all(reply.as_bytes());
                let _ = conn.write_all(b"\n");
                let _ = conn.shutdown(std::net::Shutdown::Both);
            }
        });
        FakeNiri { path, requests }
    }

    fn unique_path(tag: &str) -> String {
        std::env::temp_dir()
            .join(format!("axctl-niri-fake-{tag}-{}.sock", std::process::id()))
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn focus_window_sends_action_and_handled_reply() {
        let fake = start_fake(vec![r#"{"Ok":"Handled"}"#.to_string()]);
        let niri = Niri::with_socket_path(&fake.path);
        use axctl_ipc::WindowManager;
        niri.focus_window("7").unwrap();
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0],
            serde_json::json!({"Action": {"FocusWindow": {"id": 7}}})
        );
    }

    #[test]
    fn error_reply_becomes_niri_error() {
        let fake = start_fake(vec![r#"{"Err":"something went wrong"}"#.to_string()]);
        let niri = Niri::with_socket_path(&fake.path);
        use axctl_ipc::WindowManager;
        let err = niri.focus_window("7").unwrap_err();
        assert_eq!(err.to_string(), "niri error: something went wrong");
    }

    #[test]
    fn list_windows_maps_fields() {
        let windows_reply = r#"{"Ok":{"Windows":[{"id":7,"title":"Term","app_id":"foot","pid":42,"workspace_id":2,"is_focused":true,"is_floating":false,"is_urgent":false,"layout":{"window_size":[800,600]}}]}}"#;
        let workspaces_reply = r#"{"Ok":{"Workspaces":[{"id":2,"idx":1,"name":"1","output":"eDP-1","is_active":true,"is_focused":true,"active_window_id":7}]}}"#;
        let outputs_reply = r#"{"Ok":{"Outputs":{"eDP-1":{"name":"eDP-1","make":"M","model":"X","modes":[],"current_mode":0,"logical":{"x":0,"y":0,"width":1920,"height":1080,"scale":1.0,"transform":"Normal"}}}}}"#;
        let fake = start_fake(vec![
            windows_reply.to_string(),
            workspaces_reply.to_string(),
            outputs_reply.to_string(),
            // A second Workspaces request happens inside ListWindows? No:
            // rawWindows + rawWorkspaces + Outputs = 3 requests total.
        ]);
        let niri = Niri::with_socket_path(&fake.path);
        use axctl_ipc::WindowManager;
        let windows = niri.list_windows().unwrap();
        assert_eq!(windows.len(), 1);
        let w = &windows[0];
        assert_eq!(w.id, "7");
        assert_eq!(w.title, "Term");
        assert_eq!(w.app_id, "foot");
        assert_eq!(w.workspace_id, "2");
        assert_eq!(w.monitor_id, "eDP-1");
        assert_eq!(w.pid, 42);
        assert_eq!((w.width, w.height), (800, 600));
        assert!(w.is_focused);
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests[0], serde_json::json!("Windows"));
    }

    #[test]
    fn workspace_reference_forms() {
        let path = unique_path("ref");
        let niri = Niri::with_socket_path(&path);
        assert_eq!(
            niri.workspace_reference("3").unwrap(),
            serde_json::json!({"reference": {"Id": 3}})
        );
        assert_eq!(
            niri.workspace_reference("300").unwrap(),
            serde_json::json!({"reference": {"Id": 300}})
        );
        assert_eq!(
            niri.workspace_reference("+2").unwrap(),
            serde_json::json!({"reference": {"Index": 2}})
        );
        assert_eq!(
            niri.workspace_reference("work").unwrap(),
            serde_json::json!({"reference": {"Name": "work"}})
        );
        assert!(niri.workspace_reference("-1").is_err());
        assert!(niri.workspace_reference("").is_err());
    }

    #[test]
    fn subscribe_parses_window_closed() {
        let path = unique_path("sub");
        let listener = UnixListener::bind(&path).unwrap();
        thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(conn.try_clone().unwrap());
            let mut line = String::new();
            let _ = reader.read_line(&mut line);
            let _ = conn.write_all(b"{\"Ok\":null}\n");
            let _ = conn.write_all(b"{\"WindowClosed\":{\"id\":7}}\n");
            thread::sleep(Duration::from_secs(2));
        });
        let niri = Niri::with_socket_path(&path);
        use axctl_ipc::EventSource;
        let receiver = niri.subscribe().unwrap();
        let event = receiver
            .recv_timeout(Duration::from_secs(3))
            .expect("window closed event");
        assert_eq!(event.event_type, axctl_ipc::EventType::WindowClosed);
        assert_eq!(event.window_id, "7");
    }
}

/// Unwraps a `{Variant: payload}` success value produced by requests
/// like `requestRaw("Windows")` (already the Ok payload).
pub(crate) fn unwrap_variant(ok: &Value, variant: &str) -> Value {
    if ok.is_null() {
        return Value::Null;
    }
    match ok.get(variant) {
        Some(value) => value.clone(),
        None => Value::Null,
    }
}
