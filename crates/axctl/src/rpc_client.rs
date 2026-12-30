use std::fmt;
use std::io::{self, BufReader, Write};
use std::os::unix::net::UnixStream;

use axctl_protocol::{Request, read_raw_value, write_value};
use serde::Deserialize;
use serde_json::Value;

use crate::json_text::indent_json;
use crate::rpc_params::build_rpc_params;

#[derive(Debug)]
pub enum RpcError {
    Dial(io::Error),
    Verify(String),
    Send(io::Error),
    Read(String),
}

impl RpcError {
    /// The bare inner error text, as `handleRPC` prints for dial failures.
    pub fn bare(&self) -> String {
        match self {
            Self::Dial(err) => err.to_string(),
            Self::Verify(msg) => msg.clone(),
            Self::Send(err) => err.to_string(),
            Self::Read(msg) => msg.clone(),
        }
    }

    pub fn is_dial(&self) -> bool {
        matches!(self, Self::Dial(_))
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dial(err) => write!(f, "connecting to daemon: {err}"),
            Self::Verify(msg) => write!(f, "verifying daemon identity: {msg}"),
            Self::Send(err) => write!(f, "sending request: {err}"),
            Self::Read(msg) => write!(f, "reading response: {msg}"),
        }
    }
}

impl std::error::Error for RpcError {}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DaemonResponse {
    #[serde(default)]
    pub result: Option<Box<serde_json::value::RawValue>>,
    #[serde(default)]
    pub error: String,
}

impl DaemonResponse {
    /// Raw `result` JSON text, if the daemon sent one.
    pub fn result_raw(&self) -> Option<&str> {
        self.result.as_ref().map(|r| r.get())
    }

    pub fn result_value(&self) -> Option<Value> {
        self.result_raw()
            .and_then(|raw| serde_json::from_str(raw).ok())
    }
}

/// Connects to the daemon at the conventional socket path, optionally
/// verifying the peer (only the clipboard and screenshot CLIs verify;
/// the others preserve their no-verify behavior).
pub fn dial_daemon(verify_peer: bool) -> Result<UnixStream, RpcError> {
    let stream = axctl_transport::dial_default().map_err(RpcError::Dial)?;
    if verify_peer {
        axctl_transport::verify_peer_uid(&stream)
            .map_err(RpcError::Verify)
            .inspect_err(|_| {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            })?;
    }
    Ok(stream)
}

/// One request/response round trip with the daemon. `id` is always 1,
/// matching the Go client.
pub fn rpc_call(
    method: &str,
    params: Value,
    verify_peer: bool,
) -> Result<DaemonResponse, RpcError> {
    let stream = dial_daemon(verify_peer)?;
    let mut writer = stream.try_clone().map_err(RpcError::Send)?;
    let request = Request::new(Value::from(1), method.to_string(), params);
    write_value(&mut writer, &request).map_err(RpcError::Send)?;

    let mut reader = BufReader::new(stream);
    let raw = read_raw_value(&mut reader)
        .map_err(|e| RpcError::Read(e.to_string()))?
        .ok_or_else(|| RpcError::Read("EOF".to_string()))?;
    serde_json::from_str(&raw).map_err(|e| RpcError::Read(e.to_string()))
}

/// Capitalizes a hyphenated CLI token the way the Go CLI does:
/// `focus-dir` -> `FocusDir`.
pub fn capitalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, part) in s.split('-').enumerate() {
        if i > 0 {
            // separator consumed
        }
        let mut first = true;
        for ch in part.chars() {
            if first && ch.is_ascii_lowercase() {
                out.push(ch.to_ascii_uppercase());
            } else {
                out.push(ch);
            }
            first = false;
        }
    }
    out
}

/// The generic `axctl <category> <action> [args]` path: translates args
/// to params, calls the daemon, and prints the result. All output goes
/// to stdout. Returns `false` when param validation abort, transport,
/// or the daemon reports an error so the caller can exit nonzero.
pub fn handle_rpc<W: Write>(category: &str, args: &[String], stdout: &mut W) -> bool {
    let method = format!("{}.{}", capitalize(category), capitalize(&args[0]));
    let Some(params) = build_rpc_params(&method, args, stdout) else {
        return false;
    };
    let resp = match rpc_call(&method, Value::Object(params), false) {
        Ok(resp) => resp,
        Err(err) => {
            if err.is_dial() {
                let _ = writeln!(stdout, "Error connecting to daemon: {}", err.bare());
            } else {
                let _ = writeln!(stdout, "Error: {err}");
            }
            return false;
        }
    };
    if !resp.error.is_empty() {
        let _ = writeln!(stdout, "Error: {}", resp.error);
        return false;
    }
    print_result(&resp, stdout);
    true
}

/// Prints a daemon result the way the Go generic CLI does: scalar
/// strings bare (`"ok"` becomes `Success`), everything else indented.
pub fn print_result<W: Write>(resp: &DaemonResponse, stdout: &mut W) {
    match resp.result_raw() {
        Some(raw) if raw.starts_with('"') => {
            if let Ok(s) = serde_json::from_str::<String>(raw) {
                if s == "ok" {
                    let _ = writeln!(stdout, "Success");
                } else {
                    let _ = writeln!(stdout, "{s}");
                }
                return;
            }
            let _ = writeln!(stdout, "{raw}");
        }
        Some(raw) => {
            if serde_json::from_str::<Value>(raw).is_ok() {
                let _ = writeln!(stdout, "{}", indent_json(raw));
            } else {
                let _ = writeln!(stdout, "{raw}");
            }
        }
        None => {
            let _ = writeln!(stdout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitalize_matches_go() {
        assert_eq!(capitalize("window"), "Window");
        assert_eq!(capitalize("focus-dir"), "FocusDir");
        assert_eq!(
            capitalize("move-to-workspace-silent"),
            "MoveToWorkspaceSilent"
        );
        assert_eq!(capitalize("set-dpms"), "SetDpms");
        assert_eq!(capitalize("get-cursor-position"), "GetCursorPosition");
        assert_eq!(capitalize(""), "");
        assert_eq!(capitalize("-x"), "X");
    }

    #[test]
    fn error_wrapping_matches_go() {
        assert_eq!(
            RpcError::Read("EOF".into()).to_string(),
            "reading response: EOF"
        );
    }
}
