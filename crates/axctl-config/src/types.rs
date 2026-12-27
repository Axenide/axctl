use std::collections::BTreeMap;

use axctl_ipc::{
    BatchKeybindsPayload, ConfigAppearance, ConfigUniversal, Keybind, LayerRule, WindowRule,
};
use serde::{Deserialize, Deserializer};

/// TOML config field that accepts a single command or a list of them,
/// normalized to raw strings (empty strings filtered at append time,
/// mirroring Go's `appendExecCommands`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExecList(pub Vec<String>);

impl<'de> Deserialize<'de> for ExecList {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(ExecList(exec_strings(&value)))
    }
}

fn exec_strings(value: &serde_json::Value) -> Vec<String> {
    match value {
        serde_json::Value::String(s) => vec![s.clone()],
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn append_exec_commands(dst: &mut Vec<String>, raw: Option<&ExecList>) {
    if let Some(raw) = raw {
        for item in &raw.0 {
            if !item.is_empty() {
                dst.push(item.clone());
            }
        }
    }
}

/// Top-level TOML configuration.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TomlConfig {
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub target: Option<TargetConfig>,
    #[serde(default)]
    pub appearance: Option<ConfigAppearance>,
    #[serde(default)]
    pub general: Option<GeneralConfig>,
    #[serde(default)]
    pub input: Option<InputConfig>,
    #[serde(default)]
    pub clipboard: Option<ClipboardConfig>,
    #[serde(default)]
    pub network: Option<NetworkConfig>,
    #[serde(default)]
    pub audio: Option<AudioConfig>,
    #[serde(default)]
    pub bluetooth: Option<BluetoothConfig>,
    #[serde(default)]
    pub keybinds: Vec<Keybind>,
    #[serde(default)]
    pub window_rules: Vec<WindowRule>,
    #[serde(default)]
    pub layer_rules: Vec<LayerRule>,
    #[serde(default)]
    pub startup: Option<StartupConfig>,
    #[serde(default)]
    pub exec: Option<ExecList>,
    #[serde(default, rename = "exec-once")]
    pub exec_once: Option<ExecList>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ClipboardConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub history: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct AudioConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub backend: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BluetoothConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub agent_capability: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct NetworkConfig {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub wifi_backend: String,
    #[serde(default)]
    pub link_backend: String,
    #[serde(default)]
    pub vpn_backend: String,
    #[serde(default)]
    pub radio_backend: String,
}

/// Where generated compositor configuration files should be written.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct TargetConfig {
    #[serde(default)]
    pub hyprland: String,
    #[serde(default)]
    pub niri: String,
    #[serde(default)]
    pub mango: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct StartupConfig {
    #[serde(default)]
    pub exec: Option<ExecList>,
    #[serde(default, rename = "exec-once")]
    pub exec_once: Option<ExecList>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GeneralConfig {
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub workspace_layouts_enabled: bool,
    #[serde(default)]
    pub workspace_layouts: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct InputConfig {
    #[serde(default)]
    pub keyboard: Option<KeyboardConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct KeyboardConfig {
    #[serde(default)]
    pub layouts: String,
    #[serde(default)]
    pub variants: String,
}

impl TomlConfig {
    /// Converts the TOML configuration to the universal IPC model.
    pub fn to_ipc_config(&self) -> ConfigUniversal {
        let mut cfg = ConfigUniversal::default();
        if let Some(appearance) = &self.appearance {
            cfg.appearance = appearance.clone();
        }
        if let Some(general) = &self.general {
            if !general.layout.is_empty() {
                cfg.appearance.layout = Some(general.layout.clone());
            }
            if general.workspace_layouts_enabled || general.workspace_layouts.is_some() {
                cfg.appearance.workspace_layouts_enabled = true;
                let layouts: BTreeMap<String, String> =
                    general.workspace_layouts.clone().unwrap_or_default();
                if !layouts.is_empty() {
                    cfg.appearance.workspace_layouts = Some(layouts);
                }
            }
        }
        if !self.keybinds.is_empty() {
            cfg.keybinds.custom = Some(self.keybinds.clone());
        }
        cfg.window_rules = self.window_rules.clone();
        cfg.layer_rules = self.layer_rules.clone();
        let mut exec: Vec<String> = Vec::new();
        let mut exec_once: Vec<String> = Vec::new();
        if let Some(startup) = &self.startup {
            append_exec_commands(&mut exec, startup.exec.as_ref());
            append_exec_commands(&mut exec_once, startup.exec_once.as_ref());
        }
        append_exec_commands(&mut exec, self.exec.as_ref());
        append_exec_commands(&mut exec_once, self.exec_once.as_ref());
        if !exec.is_empty() {
            cfg.exec = Some(exec);
        }
        if !exec_once.is_empty() {
            cfg.exec_once = Some(exec_once);
        }
        cfg
    }

    pub fn to_batch_keybinds_payload(&self) -> BatchKeybindsPayload {
        BatchKeybindsPayload {
            binds: self.keybinds.clone(),
            unbinds: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(content: &str) -> TomlConfig {
        toml::from_str(content).expect("valid TOML")
    }

    #[test]
    fn unified_model_from_toml() {
        let cfg = load(
            r#"
[appearance.gaps]
inner = 12

[appearance.animations]
enabled = true
workspace_style = "slidefadevert"

[[keybinds]]
modifiers = ["SUPER"]
key = "Return"
dispatcher = "exec"
argument = "foot"
enabled = true

[[window_rules]]
match = "class:foot"
float = true

[[layer_rules]]
namespace = "waybar"
blur = true
"#,
        );
        let ipc = cfg.to_ipc_config();
        assert_eq!(ipc.appearance.gaps.as_ref().unwrap().inner, Some(12));
        assert_eq!(
            ipc.appearance
                .animations
                .as_ref()
                .unwrap()
                .workspace_style
                .as_deref(),
            Some("slidefadevert")
        );
        assert_eq!(ipc.keybinds.custom.as_ref().unwrap()[0].key, "Return");
        assert_eq!(ipc.window_rules[0].float, Some(true));
        assert_eq!(ipc.layer_rules[0].namespace, "waybar");
    }

    #[test]
    fn exec_forms_and_general_layout() {
        let cfg = load(
            r#"
exec = "foot -s"
exec-once = ["waybar", ""]

[general]
layout = "scrolling"
workspace_layouts_enabled = true
"#,
        );
        let ipc = cfg.to_ipc_config();
        assert_eq!(ipc.exec, Some(vec!["foot -s".to_string()]));
        assert_eq!(ipc.exec_once, Some(vec!["waybar".to_string()]));
        assert_eq!(ipc.appearance.layout.as_deref(), Some("scrolling"));
        assert!(ipc.appearance.workspace_layouts_enabled);
    }

    #[test]
    fn startup_merges_before_top_level() {
        let cfg = load(
            r#"
exec = "top"

[startup]
exec = ["boot"]
"#,
        );
        let ipc = cfg.to_ipc_config();
        assert_eq!(ipc.exec, Some(vec!["boot".to_string(), "top".to_string()]));
    }
}
