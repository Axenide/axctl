use axctl_ipc::{BatchKeybindsPayload, ConfigManager, IpcError, Result, modifier_self_group};
use serde_json::Value;

use super::Hyprland;

const KEY_MAPPING: &[(&str, &str)] = &[
    ("gaps.inner", "general:gaps_in"),
    ("gaps.outer", "general:gaps_out"),
    ("border.width", "general:border_size"),
    ("border.active_color", "general:col.active_border"),
    ("border.inactive_color", "general:col.inactive_border"),
    ("opacity.active", "decoration:active_opacity"),
    ("opacity.inactive", "decoration:inactive_opacity"),
    ("blur.enabled", "decoration:blur:enabled"),
    ("blur.size", "decoration:blur:size"),
    ("blur.passes", "decoration:blur:passes"),
];

fn mapped_key(key: &str) -> String {
    KEY_MAPPING
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| key.to_string())
}

/// Go `%v` formatting for JSON-decoded config values.
fn go_value_format(value: &Value) -> String {
    match value {
        Value::Null => "<nil>".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() <= 9.0e15 {
                    format!("{}", f as i64)
                } else {
                    f.to_string()
                }
            } else {
                n.to_string()
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn parse_json_value(resp: &str) -> Result<Value> {
    serde_json::from_str(resp).map_err(|e| IpcError::Message(e.to_string()))
}

impl ConfigManager for Hyprland {
    fn get_config(&self, key: &str) -> Result<Value> {
        let resp = self.dispatch(&format!("j/getoption {key}"))?;
        parse_json_value(&resp)
    }

    fn set_config(&self, key: &str, value: &Value) -> Result<()> {
        self.dispatch(&format!(
            "keyword {} {}",
            mapped_key(key),
            go_value_format(value)
        ))?;
        Ok(())
    }

    fn batch_config(&self, configs: &Value) -> Result<()> {
        let Some(map) = configs.as_object() else {
            return Err(IpcError::Message(
                "batch config requires an object".to_string(),
            ));
        };
        let cmds: Vec<String> = map
            .iter()
            .map(|(k, v)| format!("keyword {} {}", mapped_key(k), go_value_format(v)))
            .collect();
        self.dispatch(&format!("[[BATCH]]{}", cmds.join(";")))?;
        Ok(())
    }

    fn batch_keybinds(&self, json_payload: &str) -> Result<()> {
        let payload: BatchKeybindsPayload = serde_json::from_str(json_payload)
            .map_err(|e| IpcError::Message(format!("invalid keybinds payload: {e}")))?;
        let mut cmds: Vec<String> = Vec::new();
        for unbind in &payload.unbinds {
            cmds.push(format!(
                "keyword unbind {},{}",
                unbind.modifiers.join(" "),
                unbind.key
            ));
        }
        for bind in &payload.binds {
            let mods = bind.modifiers.join(" ");
            let bind_keyword = if modifier_self_group(bind) != "" {
                "bindr".to_string()
            } else if !bind.flags.is_empty() {
                format!("bind{}", bind.flags)
            } else {
                "bind".to_string()
            };
            if bind.flags == "m" && bind.argument.is_empty() {
                cmds.push(format!(
                    "keyword {bind_keyword} {},{},{}",
                    mods, bind.key, bind.dispatcher
                ));
            } else {
                cmds.push(format!(
                    "keyword {bind_keyword} {},{},{},{}",
                    mods, bind.key, bind.dispatcher, bind.argument
                ));
            }
        }
        if cmds.is_empty() {
            return Ok(());
        }
        self.dispatch(&format!("[[BATCH]]{}", cmds.join(";")))?;
        Ok(())
    }

    fn raw_batch(&self, command: &str) -> Result<()> {
        self.dispatch(&format!("[[BATCH]]{command}"))?;
        Ok(())
    }

    fn reload_config(&self) -> Result<()> {
        self.dispatch("reload")?;
        Ok(())
    }

    fn get_animations(&self) -> Result<Value> {
        let resp = self.dispatch("j/animations")?;
        parse_json_value(&resp)
    }

    fn bind_key(&self, mods: &str, key: &str, command: &str) -> Result<()> {
        self.dispatch(&format!("keyword bind {mods},{key},{command}"))?;
        Ok(())
    }

    fn unbind_key(&self, mods: &str, key: &str) -> Result<()> {
        self.dispatch(&format!("keyword unbind {mods},{key}"))?;
        Ok(())
    }
}
