use axctl_ipc::{Capabilities, IpcError, Result, SystemManager};
use serde_json::Value;

use super::Niri;
use crate::transport::scan_u64;

impl SystemManager for Niri {
    fn execute(&self, command: &str) -> Result<()> {
        self.request_action(serde_json::json!({
            "Spawn": {"command": ["sh", "-c", command]},
        }))
    }

    fn exit(&self) -> Result<()> {
        self.request_action(serde_json::json!({
            "Quit": {"skip_confirmation": true},
        }))
    }

    fn get_cursor_position(&self) -> Result<(i64, i64)> {
        Err(IpcError::NotSupported)
    }

    fn switch_keyboard_layout(&self, action: &str) -> Result<()> {
        let target: Value = match action {
            "next" => Value::String("Next".into()),
            "prev" => Value::String("Prev".into()),
            other => {
                // Port of fmt.Sscanf("%d") into int.
                let trimmed = other.trim_start();
                let bytes = trimmed.as_bytes();
                let mut i = 0;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    i += 1;
                }
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i == start {
                    return Err(IpcError::Message(format!(
                        "invalid layout action {other:?}: must be next, prev or an index"
                    )));
                }
                let idx: i64 = trimmed[..i].parse().map_err(|_| {
                    IpcError::Message(format!(
                        "invalid layout action {other:?}: must be next, prev or an index"
                    ))
                })?;
                if !(0..=255).contains(&idx) {
                    return Err(IpcError::Message(format!(
                        "layout index out of range: {idx}"
                    )));
                }
                Value::from(idx)
            }
        };
        let _ = scan_u64;
        self.request_action(serde_json::json!({"SwitchLayout": target}))
    }

    fn set_keyboard_layouts(&self, _layouts: &str, _variants: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
}

impl axctl_ipc::CapabilityProvider for Niri {
    fn get_capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            blur: true,
            shadows: true,
            animations: true,
            rounded_corners: true,
            workspaces_supported: true,
            windows_supported: true,
            layout_introspection: false,
            layout_set_supported: false,
            blind_state_toggles: true,
            live_config_get: false,
        })
    }
}
