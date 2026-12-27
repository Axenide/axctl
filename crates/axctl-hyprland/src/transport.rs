use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use axctl_ipc::IpcError;
use serde::Deserialize;

use super::Hyprland;

impl Hyprland {
    pub(crate) fn socket_path(&self, socket_name: &str) -> String {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        format!("{runtime_dir}/hypr/{}/{socket_name}", self.signature)
    }

    pub(crate) fn dispatch(&self, cmd: &str) -> Result<String, IpcError> {
        const MAX_RESPONSE_BYTES: u64 = 16 << 20;
        let _guard = self.dispatch_lock.lock().unwrap();
        let mut conn = UnixStream::connect(self.socket_path(".socket.sock"))
            .map_err(|e| IpcError::Message(e.to_string()))?;
        conn.set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| IpcError::Message(e.to_string()))?;
        conn.set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| IpcError::Message(e.to_string()))?;
        conn.write_all(cmd.as_bytes())
            .map_err(|e| IpcError::Message(e.to_string()))?;
        let mut response_bytes = Vec::new();
        Read::by_ref(&mut conn)
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut response_bytes)
            .map_err(|e| IpcError::Message(e.to_string()))?;
        if response_bytes.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(IpcError::Message("response too large".to_string()));
        }
        let response = String::from_utf8(response_bytes)
            .map_err(|_| IpcError::Message("stream did not contain valid UTF-8".to_string()))?;
        let trimmed = response.trim();
        if trimmed.starts_with("error:") || trimmed == "unknown request" {
            return Err(IpcError::Message(format!(
                "hyprland rejected request: {trimmed}"
            )));
        }
        Ok(response)
    }

    pub(crate) fn dispatch_json<T: serde::de::DeserializeOwned>(
        &self,
        cmd: &str,
    ) -> Result<T, IpcError> {
        let resp = self.dispatch(cmd)?;
        serde_json::from_str(&resp).map_err(|e| IpcError::Message(e.to_string()))
    }

    fn version_info(&self) -> (bool, bool) {
        {
            let cache = self.version.lock().unwrap();
            if cache.known {
                return (cache.use_lua_dispatch, cache.address_workspaces);
            }
        }
        let Ok(resp) = self.dispatch("j/version") else {
            return (false, false);
        };
        let Ok(version) = parse_hyprland_version(&resp) else {
            return (false, false);
        };
        let lua = is_version_at_least(&version, 0, 55);
        let address = is_version_at_least(&version, 0, 57);
        let mut cache = self.version.lock().unwrap();
        cache.use_lua_dispatch = lua;
        cache.address_workspaces = address;
        cache.known = true;
        (lua, address)
    }

    pub(crate) fn supports_lua_dispatchers(&self) -> bool {
        self.version_info().0
    }

    pub(crate) fn uses_address_workspaces(&self) -> bool {
        self.version_info().1
    }

    pub(crate) fn workspace_identity(&self, address: &str, id: i64) -> String {
        if self.uses_address_workspaces() && !address.is_empty() {
            return address.to_string();
        }
        format!("{id}")
    }

    pub(crate) fn dispatch_versioned(&self, legacy: &str, lua: &str) -> Result<String, IpcError> {
        if self.supports_lua_dispatchers() {
            self.dispatch(&format!("dispatch {lua}"))
        } else {
            self.dispatch(&format!("dispatch {legacy}"))
        }
    }
}

pub(crate) fn special_workspace_open(name: &str, address: &str, id: i64) -> bool {
    if name.is_empty() {
        return false;
    }
    !address.is_empty() || id != 0
}

#[derive(Deserialize)]
struct VersionPayload {
    #[serde(default)]
    version: String,
    #[serde(default)]
    tag: String,
}

pub(crate) fn parse_hyprland_version(resp: &str) -> Result<String, IpcError> {
    let trimmed = resp.trim();
    if trimmed.starts_with('{') {
        let data: VersionPayload =
            serde_json::from_str(trimmed).map_err(|e| IpcError::Message(e.to_string()))?;
        if !data.version.is_empty() {
            return Ok(data.version);
        }
        if !data.tag.is_empty() {
            return Ok(data.tag);
        }
        return Err(IpcError::Message(
            "hyprland version response did not include version".to_string(),
        ));
    }
    for field in trimmed.split_whitespace() {
        let field = field.strip_prefix('v').unwrap_or(field);
        if parse_version_number(field).is_ok() {
            return Ok(field.to_string());
        }
    }
    Err(IpcError::Message(format!(
        "could not parse hyprland version from {trimmed:?}"
    )))
}

#[derive(Debug, PartialEq)]
pub(crate) struct VersionNumber {
    major: i64,
    minor: i64,
}

pub(crate) fn parse_version_number(version: &str) -> Result<VersionNumber, IpcError> {
    let clean = version.trim().strip_prefix('v').unwrap_or(version.trim());
    let parts: Vec<&str> = clean.split('.').collect();
    if parts.len() < 2 {
        return Err(IpcError::Message(format!("invalid version {version:?}")));
    }
    let major: i64 = version_digits(parts[0])
        .parse()
        .map_err(|_| IpcError::Message(format!("invalid version {version:?}")))?;
    let minor: i64 = version_digits(parts[1])
        .parse()
        .map_err(|_| IpcError::Message(format!("invalid version {version:?}")))?;
    Ok(VersionNumber { major, minor })
}

fn version_digits(value: &str) -> &str {
    let end = value
        .char_indices()
        .find(|(_, c)| !c.is_ascii_digit())
        .map(|(i, _)| i)
        .unwrap_or(value.len());
    &value[..end]
}

pub(crate) fn is_version_at_least(version: &str, major: i64, minor: i64) -> bool {
    let Ok(parsed) = parse_version_number(version) else {
        return false;
    };
    if parsed.major != major {
        return parsed.major > major;
    }
    parsed.minor >= minor
}

pub(crate) fn hypr_target(id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!("address:{id}")
    }
}

/// Go `%q` quoting for the ASCII-heavy strings Hyprland dispatchers take.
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

pub(crate) fn lua_target_field(id: &str) -> String {
    if id.is_empty() {
        String::new()
    } else {
        format!(", window = {}", go_quote(&hypr_target(id)))
    }
}

pub(crate) fn lua_direction(direction: &str) -> &str {
    match direction {
        "l" => "left",
        "r" => "right",
        "u" => "up",
        "d" => "down",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing() {
        assert_eq!(
            parse_hyprland_version(r#"{"version":"0.55.0"}"#).unwrap(),
            "0.55.0"
        );
        assert_eq!(
            parse_hyprland_version(r#"{"tag":"v0.57.1"}"#).unwrap(),
            "v0.57.1"
        );
        assert_eq!(
            parse_hyprland_version("Hyprland v0.44.0 something").unwrap(),
            "0.44.0"
        );
        assert!(is_version_at_least("0.55.0", 0, 55));
        assert!(!is_version_at_least("0.44.0", 0, 55));
        assert!(is_version_at_least("1.0.0", 0, 57));
    }
}
