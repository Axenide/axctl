//! D-Bus variant helpers and NM naming, mirroring Go `dbusutil.go`.

use std::collections::HashMap;

use zbus::wire::{OwnedVariant, Variant};

use crate::types::DeviceKind;

pub type Props = HashMap<String, OwnedVariant>;

pub fn prop_string(props: &Props, key: &str) -> String {
    match props.get(key).map(|v| &**v) {
        Some(Variant::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

pub fn prop_bool(props: &Props, key: &str) -> bool {
    matches!(props.get(key).map(|v| &**v), Some(Variant::Bool(true)))
}

pub fn prop_uint32(props: &Props, key: &str) -> u32 {
    match props.get(key).map(|v| &**v) {
        Some(Variant::U32(v)) => *v,
        Some(Variant::U16(v)) => *v as u32,
        Some(Variant::U8(v)) => *v as u32,
        Some(Variant::U64(v)) => *v as u32,
        Some(Variant::I32(v)) => *v as u32,
        Some(Variant::I64(v)) => *v as u32,
        Some(Variant::I16(v)) => *v as u32,
        _ => 0,
    }
}

pub fn prop_uint8(props: &Props, key: &str) -> u8 {
    match props.get(key).map(|v| &**v) {
        Some(Variant::U8(v)) => *v,
        Some(Variant::U16(v)) => *v as u8,
        Some(Variant::U32(v)) => *v as u8,
        Some(Variant::I32(v)) => *v as u8,
        Some(Variant::I16(v)) => *v as u8,
        _ => 0,
    }
}

pub fn prop_path(props: &Props, key: &str) -> String {
    match props.get(key).map(|v| &**v) {
        Some(Variant::ObjectPath(p)) => {
            let s = p.to_string();
            if s.is_empty() { "/".to_string() } else { s }
        }
        Some(Variant::Str(s)) => {
            let s = s.to_string();
            if s.is_empty() { "/".to_string() } else { s }
        }
        _ => "/".to_string(),
    }
}

pub fn prop_paths(props: &Props, key: &str) -> Vec<String> {
    match props.get(key).map(|v| &**v) {
        Some(Variant::Array(array)) => array
            .inner()
            .iter()
            .filter_map(|item| match item {
                Variant::ObjectPath(p) => Some(p.to_string()),
                Variant::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn prop_bytes(props: &Props, key: &str) -> Vec<u8> {
    match props.get(key).map(|v| &**v) {
        Some(Variant::Array(array)) => array
            .inner()
            .iter()
            .filter_map(|item| match item {
                Variant::U8(b) => Some(*b),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub fn uint32_ipv4(v: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (v >> 24) as u8,
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8
    )
}

pub fn nm_device_state_name(state: u32) -> &'static str {
    match state {
        10 => "unmanaged",
        20 => "unavailable",
        30 => "disconnected",
        40 => "prepare",
        50 => "config",
        60 => "need-auth",
        70 => "ip-config",
        80 => "ip-check",
        90 => "secondaries",
        100 => "connected",
        110 => "disconnecting",
        120 => "failed",
        _ => "unknown",
    }
}

pub fn nm_device_kind(t: u32) -> DeviceKind {
    match t {
        1 => DeviceKind::Ethernet,
        2 => DeviceKind::Wifi,
        4 => DeviceKind::Bluetooth,
        6 => DeviceKind::Bond,
        7 => DeviceKind::Ethernet,
        9 => DeviceKind::Bridge,
        23 => DeviceKind::Tunnel,
        26 => DeviceKind::Loopback,
        12 | 13 | 15 | 16 | 17 => DeviceKind::Tunnel,
        _ => DeviceKind::Other,
    }
}

pub fn variant<T>(value: T) -> OwnedVariant
where
    T: Into<Variant<'static>> + zbus::DynamicType,
{
    OwnedVariant::try_from(Variant::new(value)).expect("variant encodes")
}
