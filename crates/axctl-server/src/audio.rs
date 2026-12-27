use std::sync::Arc;

use axctl_protocol::raw_value;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::server::{CategoryHandler, HandlerCtx};

fn decode<T: serde::de::DeserializeOwned + Default>(
    params: Option<&RawValue>,
) -> Result<T, String> {
    match params {
        None => Err("invalid params: unexpected end of JSON input".to_string()),
        Some(raw) if raw.get().trim() == "null" => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}")),
    }
}

#[derive(Default, Deserialize)]
struct KindParams {
    #[serde(default)]
    kind: String,
}

#[derive(Default, Deserialize)]
struct DeviceVolumeParams {
    #[serde(default)]
    device: String,
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    delta: Option<f64>,
}

#[derive(Default, Deserialize)]
struct DeviceMuteParams {
    #[serde(default)]
    device: String,
    #[serde(default)]
    muted: Option<bool>,
}

#[derive(Default, Deserialize)]
struct DeviceParams {
    #[serde(default)]
    device: String,
}

#[derive(Default, Deserialize)]
struct DevicePortParams {
    #[serde(default)]
    device: String,
    #[serde(default)]
    port: String,
}

#[derive(Default, Deserialize)]
struct DeviceSuspendParams {
    #[serde(default)]
    device: String,
    #[serde(default)]
    suspended: Option<bool>,
}

#[derive(Default, Deserialize)]
struct StreamVolumeParams {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    delta: Option<f64>,
}

#[derive(Default, Deserialize)]
struct StreamMuteParams {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    muted: Option<bool>,
}

#[derive(Default, Deserialize)]
struct StreamMoveParams {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    device: String,
}

#[derive(Default, Deserialize)]
struct StreamIndexParams {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    index: Option<u32>,
}

#[derive(Default, Deserialize)]
struct CardProfileParams {
    #[serde(default)]
    card: String,
    #[serde(default)]
    profile: String,
}

/// Handler for the `Audio.*` category, mirroring Go `handleAudio`.
pub struct AudioHandler {
    service: Arc<axctl_audio::Service>,
}

impl AudioHandler {
    pub fn new(service: Arc<axctl_audio::Service>) -> Self {
        Self { service }
    }
}

impl CategoryHandler for AudioHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        let svc = &self.service;
        match action {
            "Status" => Ok(Some(raw_value(&svc.status()?))),
            "Capabilities" => Ok(Some(raw_value(&svc.capabilities()?))),
            "Devices" => {
                let p: KindParams = decode(params)?;
                Ok(Some(raw_value(&svc.devices(&p.kind)?)))
            }
            "Streams" => {
                let p: KindParams = decode(params)?;
                Ok(Some(raw_value(&svc.streams(&p.kind)?)))
            }
            "Cards" => Ok(Some(raw_value(&svc.cards()?))),
            "SinkVolume" | "SourceVolume" => {
                let kind = if action == "SourceVolume" {
                    "source"
                } else {
                    "sink"
                };
                let p: DeviceVolumeParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                if let Some(v) = p.volume {
                    svc.set_device_volume(kind, &p.device, v)?;
                } else if let Some(d) = p.delta {
                    svc.adjust_device_volume(kind, &p.device, d)?;
                } else {
                    return Err("volume or delta is required".to_string());
                }
                Ok(None)
            }
            "SinkMute" | "SourceMute" => {
                let kind = if action == "SourceMute" {
                    "source"
                } else {
                    "sink"
                };
                let p: DeviceMuteParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                let Some(muted) = p.muted else {
                    return Err("muted is required".to_string());
                };
                svc.set_device_mute(kind, &p.device, muted)?;
                Ok(None)
            }
            "DefaultSink" | "DefaultSource" => {
                let kind = if action == "DefaultSource" {
                    "source"
                } else {
                    "sink"
                };
                let p: DeviceParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                svc.set_default_device(kind, &p.device)?;
                Ok(None)
            }
            "SinkPort" | "SourcePort" => {
                let kind = if action == "SourcePort" {
                    "source"
                } else {
                    "sink"
                };
                let p: DevicePortParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                if p.port.is_empty() {
                    return Err("port is required".to_string());
                }
                svc.set_device_port(kind, &p.device, &p.port)?;
                Ok(None)
            }
            "SuspendSink" | "SuspendSource" => {
                let kind = if action == "SuspendSource" {
                    "source"
                } else {
                    "sink"
                };
                let p: DeviceSuspendParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                let Some(suspended) = p.suspended else {
                    return Err("suspended is required".to_string());
                };
                svc.suspend_device(kind, &p.device, suspended)?;
                Ok(None)
            }
            "StreamVolume" => {
                let p: StreamVolumeParams = decode(params)?;
                let Some(index) = p.index else {
                    return Err("index is required".to_string());
                };
                if let Some(v) = p.volume {
                    svc.set_stream_volume(&p.kind, index, v)?;
                } else if let Some(d) = p.delta {
                    svc.adjust_stream_volume(&p.kind, index, d)?;
                } else {
                    return Err("volume or delta is required".to_string());
                }
                Ok(None)
            }
            "StreamMute" => {
                let p: StreamMuteParams = decode(params)?;
                let Some(index) = p.index else {
                    return Err("index is required".to_string());
                };
                let Some(muted) = p.muted else {
                    return Err("muted is required".to_string());
                };
                svc.set_stream_mute(&p.kind, index, muted)?;
                Ok(None)
            }
            "StreamMove" => {
                let p: StreamMoveParams = decode(params)?;
                let Some(index) = p.index else {
                    return Err("index is required".to_string());
                };
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                svc.move_stream(&p.kind, index, &p.device)?;
                Ok(None)
            }
            "StreamKill" => {
                let p: StreamIndexParams = decode(params)?;
                let Some(index) = p.index else {
                    return Err("index is required".to_string());
                };
                svc.kill_stream(&p.kind, index)?;
                Ok(None)
            }
            "CardProfile" => {
                let p: CardProfileParams = decode(params)?;
                if p.card.is_empty() {
                    return Err("card is required".to_string());
                }
                if p.profile.is_empty() {
                    return Err("profile is required".to_string());
                }
                svc.set_card_profile(&p.card, &p.profile)?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}
