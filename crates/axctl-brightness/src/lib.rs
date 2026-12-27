//! Brightness bounded context: native sysfs backlight and DDC/CI
//! external-display backends, optional external-tool fallback *after*
//! native failure only, enumeration/value caching, and per-device
//! write coalescing. Works with an empty `PATH`.

use std::time::Duration;

use serde::Serialize;

pub mod backlight;
pub mod ddc;
pub mod fallback;
pub mod service;

pub use backlight::BacklightBackend;
pub use ddc::DdcBackend;
pub use fallback::SystemToolRunner;
pub use service::{Options, Service};

pub const KIND_BACKLIGHT: &str = "backlight";
pub const KIND_DDC: &str = "ddc";

fn ser_opt_go_f64<S>(v: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match v {
        Some(f) => {
            if f.fract() == 0.0 && f.abs() <= 9.0e15 {
                serializer.serialize_i64(*f as i64)
            } else {
                serializer.serialize_f64(*f)
            }
        }
        None => serializer.serialize_none(),
    }
}

/// A brightness-controllable output.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Device {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bus: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "ser_opt_go_f64"
    )]
    pub brightness: Option<f64>,
}

/// Canonical monitor identifier for events: `"backlight"` for any
/// internal panel, `"ddc-<bus>"` for external DDC displays.
pub fn monitor_key(device: &Device) -> String {
    if !device.key.is_empty() {
        return device.key.clone();
    }
    if device.kind == KIND_DDC {
        return format!("ddc-{}", device.bus);
    }
    "backlight".to_string()
}

/// The narrow capability a brightness technology must provide.
pub trait Backend: Send + Sync {
    fn kind(&self) -> &'static str;
    fn enumerate(&self) -> Result<Vec<Device>, String>;
    fn read(&self, device: &Device) -> Result<f64, String>;
    fn apply(&self, device: &Device, value: f64) -> Result<(), String>;
}

pub(crate) fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        return lo;
    }
    if v > hi {
        return hi;
    }
    v
}

pub(crate) fn clamp01(v: f64) -> f64 {
    clamp(v, 0.0, 1.0)
}

pub(crate) const DEFAULT_ENUMERATION_TTL: Duration = Duration::from_secs(5);
pub(crate) const DEFAULT_DDC_CACHE_TTL: Duration = Duration::from_secs(2);
pub(crate) const BACKLIGHT_INTERVAL: Duration = Duration::from_millis(25);
pub(crate) const DDC_INTERVAL: Duration = Duration::from_millis(60);
