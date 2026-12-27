//! Domain types mirroring Go `pkg/network/types.go`.

use serde::{Deserialize, Serialize};

pub const ERR_UNSUPPORTED: &str = "operation not supported by the available network backends";
pub const ERR_UNAVAILABLE: &str = "network backend unavailable";
pub const ERR_PERMISSION: &str = "permission denied for network operation";
pub const ERR_NOT_FOUND: &str = "network resource not found";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeviceKind {
    Wifi,
    Ethernet,
    Bluetooth,
    Wwan,
    Bond,
    Bridge,
    Tunnel,
    Loopback,
    Other,
}

impl DeviceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeviceKind::Wifi => "wifi",
            DeviceKind::Ethernet => "ethernet",
            DeviceKind::Bluetooth => "bluetooth",
            DeviceKind::Wwan => "wwan",
            DeviceKind::Bond => "bond",
            DeviceKind::Bridge => "bridge",
            DeviceKind::Tunnel => "tunnel",
            DeviceKind::Loopback => "loopback",
            DeviceKind::Other => "other",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "wifi" => DeviceKind::Wifi,
            "ethernet" => DeviceKind::Ethernet,
            "bluetooth" => DeviceKind::Bluetooth,
            "wwan" => DeviceKind::Wwan,
            "bond" => DeviceKind::Bond,
            "bridge" => DeviceKind::Bridge,
            "tunnel" => DeviceKind::Tunnel,
            "loopback" => DeviceKind::Loopback,
            "other" => DeviceKind::Other,
            _ => return None,
        })
    }
}

fn ser_kind<S: serde::Serializer>(k: &DeviceKind, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_str(k.as_str())
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}
fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_empty_map(v: &Option<std::collections::BTreeMap<String, String>>) -> bool {
    v.as_ref().map_or(true, |m| m.is_empty())
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: String,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub index: i32,
    pub name: String,
    #[serde(serialize_with = "ser_kind")]
    pub kind: DeviceKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub link_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(skip)]
    pub backend_ref: String,
    pub managed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    pub connected: bool,
    pub up: bool,
    pub carrier: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mac: String,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub mtu: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addresses: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gateway: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dns: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ssid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bssid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    #[serde(default, rename = "frequency_mhz", skip_serializing_if = "is_zero_i32")]
    pub frequency: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub powered: Option<bool>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub driver: String,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            id: String::new(),
            index: 0,
            name: String::new(),
            kind: DeviceKind::Other,
            link_type: String::new(),
            backend: String::new(),
            backend_ref: String::new(),
            managed: false,
            state: String::new(),
            connected: false,
            up: false,
            carrier: false,
            mac: String::new(),
            mtu: 0,
            addresses: None,
            gateway: String::new(),
            dns: None,
            ssid: String::new(),
            bssid: String::new(),
            signal: None,
            frequency: 0,
            powered: None,
            driver: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Route {
    pub destination: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gateway: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub metric: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessPoint {
    pub device: String,
    pub ssid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bssid: String,
    pub signal: i32,
    #[serde(
        default,
        rename = "signal_dbm",
        skip_serializing_if = "Option::is_none"
    )]
    pub signal_dbm: Option<i32>,
    #[serde(default, rename = "frequency_mhz", skip_serializing_if = "is_zero_i32")]
    pub frequency: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub security: String,
    pub saved: bool,
    pub connected: bool,
    pub hidden: bool,
    #[serde(skip)]
    pub backend_ref: String,
}

impl Default for AccessPoint {
    fn default() -> Self {
        Self {
            device: String::new(),
            ssid: String::new(),
            bssid: String::new(),
            signal: 0,
            signal_dbm: None,
            frequency: 0,
            security: String::new(),
            saved: false,
            connected: false,
            hidden: false,
            backend_ref: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectionProfile {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uuid: String,
    pub name: String,
    #[serde(rename = "type")]
    pub profile_type: String,
    pub backend: String,
    #[serde(skip)]
    pub backend_ref: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Radio {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    pub powered: bool,
    #[serde(default, rename = "hard_blocked", skip_serializing_if = "is_false")]
    pub hard: bool,
    pub backend: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendStatus {
    pub name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub observer: bool,
    pub controller: bool,
    #[serde(rename = "wifi_control")]
    pub wifi_control: bool,
    #[serde(rename = "profile_control")]
    pub profile_control: bool,
    #[serde(rename = "radio_control")]
    pub radio_control: bool,
    pub hotspot: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: String,
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connectivity: String,
    pub backends: Vec<BackendStatus>,
    #[serde(default, skip_serializing_if = "is_empty_map")]
    pub effective: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub backends: Vec<BackendStatus>,
    #[serde(default, skip_serializing_if = "is_empty_map")]
    pub effective: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConnectRequest {
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub ssid: String,
    #[serde(default)]
    pub bssid: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HotspotRequest {
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub ssid: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiscoveryFilter {
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub uuids: Vec<String>,
    #[serde(default)]
    pub rssi: Option<i16>,
    #[serde(default)]
    pub pathloss: Option<i16>,
    #[serde(default, rename = "duplicate_data")]
    pub duplicate_data: Option<bool>,
    #[serde(default)]
    pub discoverable: Option<bool>,
    #[serde(default)]
    pub pattern: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
}
