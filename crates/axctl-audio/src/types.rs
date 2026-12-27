//! Domain types mirroring Go `pkg/audio/types.go`.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

pub const ERR_UNSUPPORTED: &str = "operation not supported by the available audio backends";
pub const ERR_UNAVAILABLE: &str = "audio backend unavailable";
pub const ERR_PERMISSION: &str = "permission denied for audio operation";
pub const ERR_NOT_FOUND: &str = "audio resource not found";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeviceKind {
    Sink,
    Source,
}

impl DeviceKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeviceKind::Sink => "sink",
            DeviceKind::Source => "source",
        }
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "sink" => Ok(DeviceKind::Sink),
            "source" => Ok(DeviceKind::Source),
            _ => Err("kind must be \"sink\" or \"source\"".to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StreamKind {
    Playback,
    Record,
}

impl StreamKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            StreamKind::Playback => "playback",
            StreamKind::Record => "record",
        }
    }
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "playback" => Ok(StreamKind::Playback),
            "record" => Ok(StreamKind::Record),
            _ => Err("kind must be \"playback\" or \"record\"".to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ChannelVolume {
    pub channel: String,
    pub value: u32,
    #[serde(serialize_with = "ser_go_f64")]
    pub percent: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_go_f64"
    )]
    pub db: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Port {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub priority: u32,
    pub available: bool,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

fn ser_go_f64<S: serde::Serializer>(v: &f64, ser: S) -> Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() <= 9.0e15 {
        ser.serialize_i64(*v as i64)
    } else {
        ser.serialize_f64(*v)
    }
}

fn ser_opt_go_f64<S: serde::Serializer>(v: &Option<f64>, ser: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize;
    match v {
        Some(x) => ser_go_f64(x, ser),
        None => None::<f64>.serialize(ser),
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: String,
    pub index: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(serialize_with = "ser_kind")]
    pub kind: DeviceKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    pub default: bool,
    pub muted: bool,
    #[serde(serialize_with = "ser_go_f64")]
    pub volume: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<ChannelVolume>,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub channels: i32,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub sample_rate: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub driver: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub monitor: bool,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub card_index: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active_port: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<Port>,
    #[serde(
        default,
        skip_serializing_if = "is_zero_f64",
        serialize_with = "ser_go_f64"
    )]
    pub base_volume: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, String>>,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn ser_kind<S: serde::Serializer>(kind: &DeviceKind, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_str(kind.as_str())
}

#[derive(Debug, Clone, Serialize)]
pub struct Stream {
    pub index: u32,
    #[serde(serialize_with = "ser_stream_kind")]
    pub kind: StreamKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub application: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub binary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_name: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub client_index: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub device_index: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device_name: String,
    pub muted: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub corked: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub has_volume: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub volume_writable: bool,
    #[serde(serialize_with = "ser_go_f64")]
    pub volume: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<ChannelVolume>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, String>>,
}

fn ser_stream_kind<S: serde::Serializer>(kind: &StreamKind, ser: S) -> Result<S::Ok, S::Error> {
    ser.serialize_str(kind.as_str())
}

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub sinks: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub sources: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub priority: u32,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardPort {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub direction: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub priority: u32,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Card {
    pub index: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub driver: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub active_profile: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<CardPort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ServerInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub protocol: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub host: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_sink: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_source: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_pipewire: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub server: ServerInfo,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sinks: Vec<Device>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Device>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub streams: Vec<Stream>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendStatus {
    pub name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub observer: bool,
    pub watch: bool,
    #[serde(rename = "device_control")]
    pub device_control: bool,
    #[serde(rename = "stream_control")]
    pub stream_control: bool,
    #[serde(rename = "card_control")]
    pub card_control: bool,
    #[serde(rename = "suspend_control")]
    pub suspend_control: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: String,
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerInfo>,
    pub backends: Vec<BackendStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Capabilities {
    pub backends: Vec<BackendStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub facility: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub index: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
}

impl Default for Device {
    fn default() -> Self {
        Self {
            id: String::new(),
            index: 0,
            name: String::new(),
            description: String::new(),
            kind: DeviceKind::Sink,
            backend: String::new(),
            default: false,
            muted: false,
            volume: 0.0,
            volumes: Vec::new(),
            channels: 0,
            sample_rate: 0,
            state: String::new(),
            driver: String::new(),
            monitor: false,
            card_index: 0,
            active_port: String::new(),
            ports: Vec::new(),
            base_volume: 0.0,
            properties: None,
        }
    }
}

impl Default for Stream {
    fn default() -> Self {
        Self {
            index: 0,
            kind: StreamKind::Playback,
            backend: String::new(),
            name: String::new(),
            application: String::new(),
            binary: String::new(),
            icon: String::new(),
            media_name: String::new(),
            client_index: 0,
            device_index: 0,
            device_name: String::new(),
            muted: false,
            corked: false,
            has_volume: false,
            volume_writable: false,
            volume: 0.0,
            volumes: Vec::new(),
            driver: String::new(),
            properties: None,
        }
    }
}
