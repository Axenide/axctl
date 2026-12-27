use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

fn none<T>(v: &Option<T>) -> bool {
    v.is_none()
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// Serializes an `f64` the way Go's `encoding/json` does (no `.0`).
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

fn opt_go_f64<S>(v: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match v {
        Some(f) => ser_go_f64(f, serializer),
        None => serializer.serialize_none(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gaps {
    #[serde(default, skip_serializing_if = "none")]
    pub inner: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub outer: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Border {
    #[serde(default, skip_serializing_if = "none")]
    pub width: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub active_color: Option<String>,
    #[serde(default, skip_serializing_if = "none")]
    pub inactive_color: Option<String>,
    #[serde(default, skip_serializing_if = "none")]
    pub rounding: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Opacity {
    #[serde(default, skip_serializing_if = "none", serialize_with = "opt_go_f64")]
    pub active: Option<f64>,
    #[serde(default, skip_serializing_if = "none", serialize_with = "opt_go_f64")]
    pub inactive: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Blur {
    #[serde(default, skip_serializing_if = "none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub size: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub passes: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    #[serde(default, skip_serializing_if = "none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub size: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Animations {
    #[serde(default, skip_serializing_if = "none")]
    pub enabled: Option<bool>,
    /// The shell's bar-oriented workspace slide style. Hyprland uses it
    /// directly; Mango maps slidefade/slidefadevert to its horizontal/
    /// vertical tag animation direction.
    #[serde(
        rename = "workspaceStyle",
        alias = "workspace_style",
        default,
        skip_serializing_if = "none"
    )]
    pub workspace_style: Option<String>,
}

/// Universal appearance configuration shared by every compositor.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ConfigAppearance {
    #[serde(default, skip_serializing_if = "none")]
    pub gaps: Option<Gaps>,
    #[serde(default, skip_serializing_if = "none")]
    pub border: Option<Border>,
    #[serde(default, skip_serializing_if = "none")]
    pub opacity: Option<Opacity>,
    #[serde(default, skip_serializing_if = "none")]
    pub blur: Option<Blur>,
    #[serde(default, skip_serializing_if = "none")]
    pub shadow: Option<Shadow>,
    #[serde(default, skip_serializing_if = "none")]
    pub animations: Option<Animations>,
    #[serde(default, skip_serializing_if = "none")]
    pub layout: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub workspace_layouts_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_layouts: Option<BTreeMap<String, String>>,
}

impl<'de> Deserialize<'de> for ConfigAppearance {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Shape {
            #[serde(default)]
            gaps: Option<Gaps>,
            #[serde(default)]
            border: Option<Border>,
            #[serde(default)]
            opacity: Option<Opacity>,
            #[serde(default)]
            blur: Option<Blur>,
            #[serde(default)]
            shadow: Option<Shadow>,
            #[serde(default)]
            animations: Option<Animations>,
            #[serde(default)]
            layout: Option<String>,
            #[serde(default)]
            workspace_layouts_enabled: bool,
            #[serde(default)]
            workspace_layouts: Option<BTreeMap<String, String>>,
        }
        let value = Value::deserialize(deserializer)?;
        let shape: Shape = serde_json::from_value(value.clone())
            .map_err(|e| serde::de::Error::custom(e.to_string()))?;
        let mut appearance = ConfigAppearance {
            gaps: shape.gaps,
            border: shape.border,
            opacity: shape.opacity,
            blur: shape.blur,
            shadow: shape.shadow,
            animations: shape.animations,
            layout: shape.layout,
            workspace_layouts_enabled: shape.workspace_layouts_enabled,
            workspace_layouts: shape.workspace_layouts,
        };
        if let Value::Object(flat) = value {
            appearance.apply_flat_keys(&flat);
        }
        Ok(appearance)
    }
}

/// Handles both nested and flat `"gaps.inner"` style JSON, applied after
/// standard nested decoding. The flat key set is a strict subset of
/// [`set_appearance_key`], matching the Go implementation.
impl ConfigAppearance {
    pub fn apply_flat_keys(&mut self, flat: &Map<String, Value>) {
        for (key, value) in flat {
            let float = value.as_f64();
            let int = float.map(|f| f as i64);
            let string = value.as_str();
            let boolean = value.as_bool();
            if let Some((group, field)) = key.split_once('.') {
                match group {
                    "gaps" => {
                        let gaps = self.gaps.get_or_insert_with(Default::default);
                        match field {
                            "inner" => {
                                if let Some(i) = int {
                                    gaps.inner = Some(i)
                                }
                            }
                            "outer" => {
                                if let Some(i) = int {
                                    gaps.outer = Some(i)
                                }
                            }
                            _ => {}
                        }
                    }
                    "border" => {
                        let border = self.border.get_or_insert_with(Default::default);
                        match field {
                            "width" => {
                                if let Some(i) = int {
                                    border.width = Some(i)
                                }
                            }
                            "active_color" => {
                                if let Some(s) = string {
                                    border.active_color = Some(s.to_string())
                                }
                            }
                            "inactive_color" => {
                                if let Some(s) = string {
                                    border.inactive_color = Some(s.to_string())
                                }
                            }
                            _ => {}
                        }
                    }
                    "opacity" => {
                        let opacity = self.opacity.get_or_insert_with(Default::default);
                        match field {
                            "active" => opacity.active = float,
                            "inactive" => opacity.inactive = float,
                            _ => {}
                        }
                    }
                    "blur" => {
                        let blur = self.blur.get_or_insert_with(Default::default);
                        match field {
                            "enabled" => {
                                if let Some(b) = boolean {
                                    blur.enabled = Some(b)
                                }
                            }
                            "size" => {
                                if let Some(i) = int {
                                    blur.size = Some(i)
                                }
                            }
                            "passes" => {
                                if let Some(i) = int {
                                    blur.passes = Some(i)
                                }
                            }
                            _ => {}
                        }
                    }
                    "shadow" => {
                        let shadow = self.shadow.get_or_insert_with(Default::default);
                        match field {
                            "enabled" => {
                                if let Some(b) = boolean {
                                    shadow.enabled = Some(b)
                                }
                            }
                            "size" => {
                                if let Some(i) = int {
                                    shadow.size = Some(i)
                                }
                            }
                            "color" => {
                                if let Some(s) = string {
                                    shadow.color = Some(s.to_string())
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            } else if key == "rounding" {
                let border = self.border.get_or_insert_with(Default::default);
                if let Some(i) = int {
                    border.rounding = Some(i);
                }
            }
        }
    }

    fn ensure_gaps(&mut self) -> &mut Gaps {
        self.gaps.get_or_insert_with(Default::default)
    }
    fn ensure_border(&mut self) -> &mut Border {
        self.border.get_or_insert_with(Default::default)
    }
    fn ensure_opacity(&mut self) -> &mut Opacity {
        self.opacity.get_or_insert_with(Default::default)
    }
    fn ensure_blur(&mut self) -> &mut Blur {
        self.blur.get_or_insert_with(Default::default)
    }
    fn ensure_shadow(&mut self) -> &mut Shadow {
        self.shadow.get_or_insert_with(Default::default)
    }
    fn ensure_animations(&mut self) -> &mut Animations {
        self.animations.get_or_insert_with(Default::default)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Keybind {
    #[serde(default)]
    pub modifiers: Vec<String>,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub dispatcher: String,
    #[serde(default)]
    pub argument: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub flags: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KeybindTarget {
    #[serde(default)]
    pub modifiers: Vec<String>,
    #[serde(default)]
    pub key: String,
}

/// Structured payload for batch keybind operations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BatchKeybindsPayload {
    #[serde(default)]
    pub binds: Vec<Keybind>,
    #[serde(default)]
    pub unbinds: Vec<KeybindTarget>,
}

/// System keybinds plus dynamically named binds. Custom deserialization:
/// the `system` key holds the system map, every other key is a named
/// bind. Marshaling emits only `system`, exactly like Go.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct AmbxstKeybinds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<BTreeMap<String, Keybind>>,
    #[serde(skip)]
    pub binds: BTreeMap<String, Keybind>,
}

impl<'de> Deserialize<'de> for AmbxstKeybinds {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = Map::<String, Value>::deserialize(deserializer)?;
        let mut out = AmbxstKeybinds::default();
        out.binds = BTreeMap::new();
        for (key, value) in raw {
            if key == "system" {
                out.system = Some(
                    serde_json::from_value(value)
                        .map_err(|e| serde::de::Error::custom(e.to_string()))?,
                );
            } else {
                let kb: Keybind = serde_json::from_value(value)
                    .map_err(|e| serde::de::Error::custom(e.to_string()))?;
                out.binds.insert(key, kb);
            }
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConfigKeybinds {
    #[serde(default, skip_serializing_if = "none")]
    pub ambxst: Option<AmbxstKeybinds>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<Vec<Keybind>>,
}

/// Generic window rule: legacy single-line fields plus block syntax.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowRule {
    #[serde(rename = "match", default)]
    pub match_: String,
    #[serde(default)]
    pub rule: String,
    #[serde(default)]
    pub action: String,
    #[serde(default, skip_serializing_if = "none")]
    pub float: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub no_blur: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub no_shadow: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub rounding: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub border_size: Option<i64>,
    #[serde(default, skip_serializing_if = "none")]
    pub pin: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub fullscreen: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub idle_inhibit: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub no_screen_share: Option<bool>,
    #[serde(rename = "move", default, skip_serializing_if = "none")]
    pub move_: Option<String>,
    #[serde(default, skip_serializing_if = "none")]
    pub size: Option<String>,
    #[serde(default, skip_serializing_if = "str::is_empty")]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayerRule {
    #[serde(default, skip_serializing_if = "none")]
    pub no_anim: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub blur: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub blur_popups: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub ignore_alpha: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub no_shadow: Option<bool>,
    #[serde(default, skip_serializing_if = "none")]
    pub ignore_zero_alpha: Option<bool>,
    #[serde(default, skip_serializing_if = "none", serialize_with = "opt_go_f64")]
    pub ignore_alpha_value: Option<f64>,
    /// Moves the layer surface into niri's overview backdrop (niri-only).
    #[serde(default, skip_serializing_if = "none")]
    pub place_within_backdrop: Option<bool>,
    #[serde(default)]
    pub namespace: String,
}

/// The entire universal configuration state exchanged with clients.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ConfigUniversal {
    #[serde(default)]
    pub appearance: ConfigAppearance,
    #[serde(default)]
    pub keybinds: ConfigKeybinds,
    #[serde(default)]
    pub window_rules: Vec<WindowRule>,
    #[serde(default)]
    pub layer_rules: Vec<LayerRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec_once: Option<Vec<String>>,
}

/// Transforms a universal configuration into compositor-specific syntax.
pub trait ConfigGenerator: Send + Sync {
    fn generate_appearance(&self, config: &ConfigAppearance) -> String;
    fn generate_keybinds(&self, config: &ConfigKeybinds) -> String;
    fn generate_window_rules(&self, rules: &[WindowRule]) -> String;
    fn generate_layer_rules(&self, rules: &[LayerRule]) -> String;
    fn generate_startup(&self, exec: &[String], exec_once: &[String]) -> String;
}

/// Transforms a universal configuration into Hyprland Lua syntax.
pub trait LuaConfigGenerator: Send + Sync {
    fn generate_appearance_lua(&self, config: &ConfigAppearance) -> String;
    fn generate_keybinds_lua(&self, config: &ConfigKeybinds) -> String;
    fn generate_window_rules_lua(&self, rules: &[WindowRule]) -> String;
    fn generate_layer_rules_lua(&self, rules: &[LayerRule]) -> String;
    fn generate_startup_lua(&self, exec: &[String], exec_once: &[String]) -> String;
}

fn scan_i64(s: &str) -> Option<i64> {
    let trimmed = s.trim_start();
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
        return None;
    }
    trimmed[..i].parse().ok()
}

fn scan_f64(s: &str) -> Option<f64> {
    let trimmed = s.trim_start();
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let mut saw = i > int_start;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        saw = saw || i > frac_start;
    }
    if !saw {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    trimmed[..i].parse().ok()
}

fn coerce_int(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_f64().map(|f| f as i64),
        Value::String(s) => scan_i64(s.trim()),
        _ => None,
    }
}

fn coerce_float(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => scan_f64(s.trim()),
        _ => None,
    }
}

fn coerce_bool(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn float_value(v: f64) -> Value {
    if v.fract() == 0.0 && v.abs() <= 9.0e15 {
        Value::from(v as i64)
    } else {
        Value::from(v)
    }
}

/// Sets one dot-notated appearance key (e.g. `"gaps.inner"`). Returns
/// false for unknown keys or wrongly typed values.
pub fn set_appearance_key(appearance: &mut ConfigAppearance, key: &str, value: &Value) -> bool {
    match key {
        "gaps.inner" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_gaps().inner = Some(v);
                return true;
            }
        }
        "gaps.outer" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_gaps().outer = Some(v);
                return true;
            }
        }
        "border.width" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_border().width = Some(v);
                return true;
            }
        }
        "border.rounding" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_border().rounding = Some(v);
                return true;
            }
        }
        "border.active_color" => {
            if let Value::String(s) = value {
                appearance.ensure_border().active_color = Some(s.clone());
                return true;
            }
        }
        "border.inactive_color" => {
            if let Value::String(s) = value {
                appearance.ensure_border().inactive_color = Some(s.clone());
                return true;
            }
        }
        "opacity.active" => {
            if let Some(v) = coerce_float(value) {
                appearance.ensure_opacity().active = Some(v);
                return true;
            }
        }
        "opacity.inactive" => {
            if let Some(v) = coerce_float(value) {
                appearance.ensure_opacity().inactive = Some(v);
                return true;
            }
        }
        "blur.enabled" => {
            if let Some(v) = coerce_bool(value) {
                appearance.ensure_blur().enabled = Some(v);
                return true;
            }
        }
        "blur.size" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_blur().size = Some(v);
                return true;
            }
        }
        "blur.passes" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_blur().passes = Some(v);
                return true;
            }
        }
        "shadow.enabled" => {
            if let Some(v) = coerce_bool(value) {
                appearance.ensure_shadow().enabled = Some(v);
                return true;
            }
        }
        "shadow.size" => {
            if let Some(v) = coerce_int(value) {
                appearance.ensure_shadow().size = Some(v);
                return true;
            }
        }
        "shadow.color" => {
            if let Value::String(s) = value {
                appearance.ensure_shadow().color = Some(s.clone());
                return true;
            }
        }
        "animations.enabled" => {
            if let Some(v) = coerce_bool(value) {
                appearance.ensure_animations().enabled = Some(v);
                return true;
            }
        }
        _ => {}
    }
    false
}

/// Reads one dot-notated appearance key. Unset values return
/// `(None, true)`; unknown keys return `(None, false)`.
pub fn get_appearance_key(appearance: &ConfigAppearance, key: &str) -> (Option<Value>, bool) {
    macro_rules! get_int {
        ($section:ident, $field:ident) => {
            match &appearance.$section {
                None => (None, true),
                Some(section) => (section.$field.map(Value::from), true),
            }
        };
    }
    macro_rules! get_float {
        ($section:ident, $field:ident) => {
            match &appearance.$section {
                None => (None, true),
                Some(section) => (section.$field.map(float_value), true),
            }
        };
    }
    macro_rules! get_bool {
        ($section:ident, $field:ident) => {
            match &appearance.$section {
                None => (None, true),
                Some(section) => (section.$field.map(Value::from), true),
            }
        };
    }
    macro_rules! get_string {
        ($section:ident, $field:ident) => {
            match &appearance.$section {
                None => (None, true),
                Some(section) => (section.$field.clone().map(Value::String), true),
            }
        };
    }
    match key {
        "gaps.inner" => get_int!(gaps, inner),
        "gaps.outer" => get_int!(gaps, outer),
        "border.width" => get_int!(border, width),
        "border.rounding" => get_int!(border, rounding),
        "border.active_color" => get_string!(border, active_color),
        "border.inactive_color" => get_string!(border, inactive_color),
        "opacity.active" => get_float!(opacity, active),
        "opacity.inactive" => get_float!(opacity, inactive),
        "blur.enabled" => get_bool!(blur, enabled),
        "blur.size" => get_int!(blur, size),
        "blur.passes" => get_int!(blur, passes),
        "shadow.enabled" => get_bool!(shadow, enabled),
        "shadow.size" => get_int!(shadow, size),
        "shadow.color" => get_string!(shadow, color),
        "animations.enabled" => get_bool!(animations, enabled),
        _ => (None, false),
    }
}

/// Reports whether a keybind is a "modifier key alone" bind: the trigger
/// key is a modifier and its only modifier is that same modifier. The
/// returned string is the keymon modifier group, or "" when not.
pub fn modifier_self_group(kb: &Keybind) -> &'static str {
    if !kb.enabled || !matches!(kb.dispatcher.as_str(), "exec" | "spawn" | "") {
        return "";
    }
    if kb.modifiers.len() != 1 {
        return "";
    }
    let (group, group_mod) = match kb.key.as_str() {
        "Super_L" | "Super_R" => ("SUPER", "super"),
        "Alt_L" | "Alt_R" => ("ALT", "alt"),
        "Control_L" | "Control_R" => ("CTRL", "ctrl"),
        "Shift_L" | "Shift_R" => ("SHIFT", "shift"),
        _ => return "",
    };
    if !kb.modifiers[0].eq_ignore_ascii_case(group_mod) {
        return "";
    }
    group
}

/// [`modifier_self_group`] for binds assembled from raw parts.
pub fn modifier_self_group_from_parts(modifiers: &[String], key: &str) -> &'static str {
    modifier_self_group(&Keybind {
        enabled: true,
        modifiers: modifiers.to_vec(),
        key: key.to_string(),
        dispatcher: "exec".to_string(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_key_round_trip() {
        let mut appearance = ConfigAppearance::default();
        for (key, value) in [
            ("border.rounding", serde_json::json!(8)),
            ("shadow.enabled", serde_json::json!(true)),
            ("shadow.size", serde_json::json!(12)),
            ("shadow.color", serde_json::json!("#000000aa")),
            ("animations.enabled", serde_json::json!(false)),
        ] {
            assert!(set_appearance_key(&mut appearance, key, &value), "{key}");
            let (got, ok) = get_appearance_key(&appearance, key);
            assert!(ok && got == Some(value), "{key} got {got:?}");
        }
        assert!(!set_appearance_key(
            &mut appearance,
            "bogus.key",
            &serde_json::json!(1)
        ));
        let (got, ok) = get_appearance_key(&appearance, "bogus.key");
        assert!(!ok && got.is_none());
        let (got, ok) = get_appearance_key(&appearance, "gaps.inner");
        assert!(ok && got.is_none());
    }

    #[test]
    fn appearance_coercions() {
        let mut appearance = ConfigAppearance::default();
        assert!(set_appearance_key(
            &mut appearance,
            "gaps.inner",
            &serde_json::json!("12px")
        ));
        assert_eq!(appearance.gaps.as_ref().unwrap().inner, Some(12));
        assert!(set_appearance_key(
            &mut appearance,
            "blur.enabled",
            &serde_json::json!("TRUE")
        ));
        assert_eq!(appearance.blur.as_ref().unwrap().enabled, Some(true));
        assert!(!set_appearance_key(
            &mut appearance,
            "blur.size",
            &serde_json::json!(true)
        ));
        assert!(set_appearance_key(
            &mut appearance,
            "opacity.active",
            &serde_json::json!(1)
        ));
        assert_eq!(appearance.opacity.as_ref().unwrap().active, Some(1.0));
    }

    #[test]
    fn flat_keys_unmarshal() {
        let appearance: ConfigAppearance =
            serde_json::from_str(r#"{"gaps.inner": 4, "rounding": 9, "blur.enabled": true}"#)
                .unwrap();
        assert_eq!(appearance.gaps.clone().unwrap().inner, Some(4));
        assert_eq!(appearance.border.clone().unwrap().rounding, Some(9));
        assert_eq!(appearance.blur.clone().unwrap().enabled, Some(true));
        // Nested form still wins for its own keys afterwards.
        let appearance: ConfigAppearance =
            serde_json::from_str(r#"{"gaps":{"inner":7},"gaps.outer":3}"#).unwrap();
        assert_eq!(appearance.gaps.clone().unwrap().inner, Some(7));
        assert_eq!(appearance.gaps.as_ref().unwrap().outer, Some(3));
    }

    #[test]
    fn ambxst_keybinds_dynamic_keys() {
        let parsed: AmbxstKeybinds = serde_json::from_str(
            r#"{"system":{"modQ":{"modifiers":["SUPER"],"key":"Q","dispatcher":"exec","argument":"x","enabled":true}},"custom1":{"modifiers":[],"key":"A","dispatcher":"exec","argument":"y","enabled":true}}"#,
        )
        .unwrap();
        assert!(parsed.system.is_some());
        assert!(parsed.binds.contains_key("custom1"));
        let marshaled = serde_json::to_string(&parsed).unwrap();
        assert!(marshaled.contains("\"system\""), "{marshaled}");
        assert!(!marshaled.contains("custom1"), "{marshaled}");
    }

    #[test]
    fn modifier_self_cases() {
        let kb = |key: &str, mods: &[&str], enabled: bool, dispatcher: &str| Keybind {
            key: key.to_string(),
            modifiers: mods.iter().map(|s| s.to_string()).collect(),
            enabled,
            dispatcher: dispatcher.to_string(),
            ..Default::default()
        };
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["SUPER"], true, "exec")),
            "SUPER"
        );
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["super"], true, "")),
            "SUPER"
        );
        assert_eq!(
            modifier_self_group(&kb("Alt_R", &["ALT"], true, "spawn")),
            "ALT"
        );
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["SUPER"], false, "exec")),
            ""
        );
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["SUPER", "SHIFT"], true, "exec")),
            ""
        );
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["CTRL"], true, "exec")),
            ""
        );
        assert_eq!(modifier_self_group(&kb("Q", &["SUPER"], true, "exec")), "");
        assert_eq!(
            modifier_self_group(&kb("Super_L", &["SUPER"], true, "workspace")),
            ""
        );
        assert_eq!(
            modifier_self_group_from_parts(&["ctrl".into()], "Control_L"),
            "CTRL"
        );
    }

    #[test]
    fn universal_config_json_shape() {
        let parsed: ConfigUniversal =
            serde_json::from_str(r#"{"appearance":{"gaps":{"inner":2}}}"#).unwrap();
        assert_eq!(parsed.appearance.gaps.as_ref().unwrap().inner, Some(2));
        let out = serde_json::to_string(&parsed).unwrap();
        assert!(out.contains("\"window_rules\":[]"), "{out}");
        assert!(!out.contains("exec_once"), "{out}");
    }
}
