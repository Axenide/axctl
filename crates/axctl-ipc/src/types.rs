use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

fn zero_i64(v: &i64) -> bool {
    *v == 0
}

fn zero_i32(v: &i32) -> bool {
    *v == 0
}

fn zero_bool(v: &bool) -> bool {
    !*v
}

fn zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// Serializes a float the way Go's `encoding/json` does: integral values
/// print without a decimal point (`60`, not `60.0`).
fn ser_go_f64<S>(v: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if v.fract() == 0.0 && v.abs() <= 9.0e15 {
        serializer.serialize_i64(*v as i64)
    } else {
        serializer.serialize_f64(*v)
    }
}

fn empty_metadata(v: &Option<Map<String, Value>>) -> bool {
    v.as_ref().is_none_or(|m| m.is_empty())
}

/// Canonical window record. Zero-valued optional fields are omitted from
/// JSON, matching Go's `omitempty` tags field for field.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub monitor_id: String,
    #[serde(default, skip_serializing_if = "zero_i32")]
    pub pid: i32,
    #[serde(default, skip_serializing_if = "zero_bool")]
    pub is_urgent: bool,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub x: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub y: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub width: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub height: i64,
    pub is_focused: bool,
    pub is_floating: bool,
    pub is_fullscreen: bool,
    pub is_hidden: bool,
    /// Backend-specific extension data with no universal field. Universal
    /// fields are canonical and are not duplicated here.
    #[serde(default, skip_serializing_if = "empty_metadata")]
    pub metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub monitor_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active_window_id: String,
    pub is_active: bool,
    pub is_empty: bool,
    #[serde(default, skip_serializing_if = "empty_metadata")]
    pub metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Monitor {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub width: i64,
    pub height: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub logical_width: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub logical_height: i64,
    #[serde(
        default,
        skip_serializing_if = "zero_f64",
        serialize_with = "ser_go_f64"
    )]
    pub refresh_rate: f64,
    #[serde(
        default,
        skip_serializing_if = "zero_f64",
        serialize_with = "ser_go_f64"
    )]
    pub scale: f64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub x: i64,
    #[serde(default, skip_serializing_if = "zero_i64")]
    pub y: i64,
    #[serde(
        rename = "active_workspace",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub active_workspace_id: String,
    pub is_focused: bool,
    #[serde(default, skip_serializing_if = "empty_metadata")]
    pub metadata: Option<Map<String, Value>>,
}

/// Derives logical dimensions from physical mode size and output scale.
pub fn logical_size_from_physical(width: i64, height: i64, scale: f64) -> (i64, i64) {
    if scale <= 0.0 {
        return (width, height);
    }
    (
        (width as f64 / scale).round() as i64,
        (height as f64 / scale).round() as i64,
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Capabilities {
    pub blur: bool,
    pub shadows: bool,
    pub animations: bool,
    pub rounded_corners: bool,
    pub workspaces_supported: bool,
    pub windows_supported: bool,
    pub layout_introspection: bool,
    pub layout_set_supported: bool,
    pub blind_state_toggles: bool,
    pub live_config_get: bool,
}

/// How a layout list was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LayoutSource {
    Dynamic,
    Static,
}

impl Default for LayoutSource {
    fn default() -> Self {
        Self::Static
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "zero_bool")]
    pub current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<LayoutSource>,
}

/// Response payload for layout listing. `items` stays optional so a nil
/// Go slice still serializes as `null`, not `[]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layouts {
    #[serde(default)]
    pub items: Option<Vec<Layout>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active: String,
    #[serde(default)]
    pub compositor: String,
    #[serde(default)]
    pub source: LayoutSource,
}

impl Layouts {
    pub fn new(
        items: Vec<Layout>,
        active: String,
        compositor: String,
        source: LayoutSource,
    ) -> Self {
        Self {
            items: Some(items),
            active,
            compositor,
            source,
        }
    }
}

/// Compositor event kinds. The last two are internal: the server turns
/// them into cache refreshes and never broadcasts them verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    WindowCreated,
    WindowClosed,
    WindowFocused,
    WindowTitleChanged,
    WindowMoved,
    WorkspaceChanged,
    MonitorChanged,
    ConfigReloaded,
    FullscreenChanged,
    FocusedMonitorChanged,
    OverviewChanged,
    FloatingChanged,
    WindowGeometryChanged,
    CacheRefreshed,
}

/// Normalized compositor event. Adapters fill typed fields directly; the
/// server builds canonical wire params from them. There is no raw payload
/// bag.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Event {
    pub event_type: EventType,
    pub timestamp: i64,
    pub window: Option<Window>,
    pub workspace: Option<Workspace>,
    pub window_id: String,
    pub title: String,
    pub app_id: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub monitor_id: String,
    pub active_window_id: String,
    pub floating: Option<bool>,
    pub fullscreen: Option<bool>,
    pub overview_open: Option<bool>,
    pub urgent: Option<bool>,
    pub focused: Option<bool>,
    pub failed: Option<bool>,
    pub action: String,
    pub monitors: Vec<String>,
    pub active_monitor: String,
    pub workspaces: Vec<Workspace>,
    pub windows: Vec<Window>,
}

impl Default for EventType {
    fn default() -> Self {
        Self::CacheRefreshed
    }
}

impl Event {
    pub fn new(event_type: EventType) -> Self {
        Self {
            event_type,
            ..Default::default()
        }
    }

    pub fn resolved_window_id(&self) -> &str {
        if !self.window_id.is_empty() {
            return &self.window_id;
        }
        self.window.as_ref().map(|w| w.id.as_str()).unwrap_or("")
    }

    pub fn resolved_title(&self) -> &str {
        if !self.title.is_empty() {
            return &self.title;
        }
        self.window.as_ref().map(|w| w.title.as_str()).unwrap_or("")
    }

    pub fn resolved_app_id(&self) -> &str {
        if !self.app_id.is_empty() {
            return &self.app_id;
        }
        self.window
            .as_ref()
            .map(|w| w.app_id.as_str())
            .unwrap_or("")
    }

    pub fn resolved_workspace_id(&self) -> &str {
        if !self.workspace_id.is_empty() {
            return &self.workspace_id;
        }
        self.window
            .as_ref()
            .map(|w| w.workspace_id.as_str())
            .unwrap_or("")
    }

    pub fn resolved_monitor_id(&self) -> &str {
        if !self.monitor_id.is_empty() {
            return &self.monitor_id;
        }
        self.window
            .as_ref()
            .map(|w| w.monitor_id.as_str())
            .unwrap_or("")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> String {
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn logical_size_cases_match_go() {
        assert_eq!(logical_size_from_physical(2880, 1800, 2.0), (1440, 900));
        assert_eq!(logical_size_from_physical(1920, 1080, 1.25), (1536, 864));
        assert_eq!(logical_size_from_physical(1920, 1080, 1.0), (1920, 1080));
        assert_eq!(logical_size_from_physical(1920, 1080, 0.0), (1920, 1080));
        assert_eq!(logical_size_from_physical(1920, 1080, -1.0), (1920, 1080));
    }

    #[test]
    fn window_typed_fields_json() {
        let mut metadata = Map::new();
        metadata.insert("pinned".to_string(), Value::Bool(true));
        let w = Window {
            id: "1".to_string(),
            monitor_id: "DP-1".to_string(),
            pid: 42,
            is_urgent: true,
            x: 10,
            y: 20,
            width: 800,
            height: 600,
            metadata: Some(metadata),
            ..Default::default()
        };
        let s = text(&serde_json::to_vec(&w).unwrap());
        for want in [
            "\"monitor_id\":\"DP-1\"",
            "\"pid\":42",
            "\"is_urgent\":true",
            "\"width\":800",
            "\"metadata\":{\"pinned\":true}",
        ] {
            assert!(s.contains(want), "missing {want} in {s}");
        }
        let empty = text(
            &serde_json::to_vec(&Window {
                id: "2".to_string(),
                ..Default::default()
            })
            .unwrap(),
        );
        assert!(!empty.contains("\"pid\""), "{empty}");
        assert!(!empty.contains("\"monitor_id\""), "{empty}");
    }

    #[test]
    fn event_typed_accessors() {
        let e = Event {
            window_id: "0x1".to_string(),
            title: "T".to_string(),
            floating: Some(true),
            overview_open: Some(true),
            ..Default::default()
        };
        assert_eq!(e.resolved_window_id(), "0x1");
        assert_eq!(e.resolved_title(), "T");
        assert_eq!(e.floating, Some(true));
        assert_eq!(e.overview_open, Some(true));
    }

    #[test]
    fn event_resolved_from_window() {
        let e = Event {
            window: Some(Window {
                id: "w1".to_string(),
                title: "Win".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(e.resolved_window_id(), "w1");
        assert_eq!(e.resolved_title(), "Win");
        assert_eq!(Event::default().resolved_window_id(), "");
    }

    #[test]
    fn monitor_floats_serialize_like_go() {
        let m = Monitor {
            id: "0".to_string(),
            name: "HDMI-A-1".to_string(),
            width: 1920,
            height: 1080,
            logical_width: 1920,
            logical_height: 1080,
            refresh_rate: 60.0,
            scale: 1.0,
            active_workspace_id: "4".to_string(),
            is_focused: true,
            ..Default::default()
        };
        let s = text(&serde_json::to_vec(&m).unwrap());
        assert!(s.contains("\"refresh_rate\":60"), "{s}");
        assert!(s.contains("\"scale\":1"), "{s}");
        assert!(s.contains("\"active_workspace\":\"4\""), "{s}");
        assert!(!s.contains("60.0"), "{s}");
    }

    #[test]
    fn layouts_nil_items_serialize_as_null() {
        let layouts = Layouts {
            compositor: "niri".to_string(),
            source: LayoutSource::Static,
            ..Default::default()
        };
        let s = text(&serde_json::to_vec(&layouts).unwrap());
        assert!(s.contains("\"items\":null"), "{s}");
    }
}
