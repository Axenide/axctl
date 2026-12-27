//! Wire types for the Mango mmsg JSON replies, mirroring Go
//! `pkg/ipc/mango/types.go`.

use serde::{Deserialize, Deserializer};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MangoBool(pub bool);

impl MangoBool {
    pub fn value(self) -> bool {
        self.0
    }
}

impl<'de> Deserialize<'de> for MangoBool {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let v = Option::<serde_json::Value>::deserialize(deserializer)?;
        match v {
            None | Some(serde_json::Value::Null) | Some(serde_json::Value::Bool(false)) => {
                Ok(MangoBool(false))
            }
            Some(serde_json::Value::Bool(true)) => Ok(MangoBool(true)),
            Some(serde_json::Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    Ok(MangoBool(i != 0))
                } else if let Some(u) = n.as_u64() {
                    Ok(MangoBool(u != 0))
                } else {
                    Err(serde::de::Error::custom(format!(
                        "invalid Mango boolean {n}"
                    )))
                }
            }
            Some(other) => Err(serde::de::Error::custom(format!(
                "invalid Mango boolean {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoClient {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub pid: i32,
    #[serde(default, rename = "foreign_toplevel_id")]
    pub foreign_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "appid")]
    pub app_id: String,
    #[serde(default)]
    pub tags: Vec<i32>,
    #[serde(default, rename = "is_floating")]
    pub floating: MangoBool,
    #[serde(default, rename = "is_fullscreen")]
    pub fullscreen: MangoBool,
    #[serde(default, rename = "is_maximized")]
    pub maximized: MangoBool,
    #[serde(default, rename = "is_global")]
    pub global: MangoBool,
    #[serde(default, rename = "is_overlay")]
    pub overlay: MangoBool,
    #[serde(default, rename = "is_fakefullscreen")]
    pub fake_fullscreen: MangoBool,
    #[serde(default, rename = "is_minimized")]
    pub minimized: MangoBool,
    #[serde(default, rename = "is_urgent")]
    pub urgent: MangoBool,
    #[serde(default, rename = "is_visible")]
    pub visible: MangoBool,
    #[serde(default, rename = "is_focused")]
    pub focused: MangoBool,
    #[serde(default, rename = "is_group")]
    pub is_group: MangoBool,
    #[serde(default, rename = "is_group_focus")]
    pub group_focus: MangoBool,
    #[serde(default, rename = "is_scratchpad")]
    pub scratchpad: MangoBool,
    #[serde(default, rename = "is_namedscratchpad")]
    pub named_scratchpad: MangoBool,
    #[serde(default, rename = "is_xwayland")]
    pub xwayland: MangoBool,
    #[serde(default)]
    pub monitor: String,
    #[serde(default)]
    pub x: i64,
    #[serde(default)]
    pub y: i64,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default, rename = "scroller_proportion")]
    pub scroller_ratio: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoMonitor {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub active: MangoBool,
    #[serde(default)]
    pub index: i32,
    #[serde(default)]
    pub x: i64,
    #[serde(default)]
    pub y: i64,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
    #[serde(default)]
    pub scale: f64,
    #[serde(default)]
    pub tags: Vec<MangoTag>,
    #[serde(default, rename = "active_tags")]
    pub active_tags: Vec<i32>,
    #[serde(default, rename = "layout_index")]
    pub layout_index: i32,
    #[serde(default, rename = "layout_symbol")]
    pub layout_symbol: String,
    #[serde(default, rename = "is_hdr")]
    pub is_hdr: MangoBool,
    #[serde(default, rename = "is_vrr")]
    pub is_vrr: MangoBool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoTag {
    #[serde(default)]
    pub index: i32,
    #[serde(default, rename = "is_active")]
    pub active: MangoBool,
    #[serde(default, rename = "is_urgent")]
    pub urgent: MangoBool,
    #[serde(default)]
    pub layout: String,
    #[serde(default, rename = "client_count")]
    pub client_count: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoLayout {
    #[serde(default)]
    pub symbol: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoLayouts {
    #[serde(default)]
    pub layouts: Vec<MangoLayout>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoTagsForMonitor {
    #[serde(default)]
    pub monitor: String,
    #[serde(default)]
    pub tags: Vec<MangoTag>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoAllTags {
    #[serde(default, rename = "all_tags")]
    pub monitors: Vec<MangoTagsForMonitor>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoClients {
    #[serde(default)]
    pub clients: Vec<MangoClient>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoMonitors {
    #[serde(default)]
    pub monitors: Vec<MangoMonitor>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MangoCursorPos {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}
