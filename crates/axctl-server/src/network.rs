use std::sync::Arc;

use axctl_network::{ConnectRequest, HotspotRequest};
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
struct DeviceParams {
    #[serde(default)]
    device: String,
}

#[derive(Default, Deserialize)]
struct IdParams {
    #[serde(default)]
    id: String,
}

#[derive(Default, Deserialize)]
struct RadioSetParams {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    powered: bool,
}

#[derive(Default, Deserialize)]
struct ForgetParams {
    #[serde(default)]
    device: String,
    #[serde(default)]
    ssid: String,
}

/// Handler for the `Network.*` category, mirroring Go `handleNetwork`.
pub struct NetworkHandler {
    service: Arc<axctl_network::Service>,
}

impl NetworkHandler {
    pub fn new(service: Arc<axctl_network::Service>) -> Self {
        Self { service }
    }
}

impl CategoryHandler for NetworkHandler {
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
            "Devices" => Ok(Some(raw_value(&svc.devices()?))),
            "Routes" => Ok(Some(raw_value(&svc.routes()?))),
            "WifiNetworks" => {
                let p: DeviceParams = decode(params)?;
                Ok(Some(raw_value(&svc.access_points(&p.device, false)?)))
            }
            "WifiScan" => {
                let p: DeviceParams = decode(params)?;
                Ok(Some(raw_value(&svc.access_points(&p.device, true)?)))
            }
            "WifiConnect" => {
                let p: ConnectRequest = decode(params)?;
                if p.ssid.is_empty() && p.bssid.is_empty() {
                    return Err("ssid or bssid is required".to_string());
                }
                svc.connect_wifi(&p)?;
                Ok(None)
            }
            "WifiDisconnect" => {
                let p: DeviceParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                svc.disconnect_device(&p.device)?;
                Ok(None)
            }
            "WifiForget" => {
                let p: ForgetParams = decode(params)?;
                if p.ssid.is_empty() {
                    return Err("ssid is required".to_string());
                }
                svc.forget_wifi(&p.device, &p.ssid)?;
                Ok(None)
            }
            "Profiles" => Ok(Some(raw_value(&svc.profiles()?))),
            "Activate" => {
                let p: IdParams = decode(params)?;
                if p.id.is_empty() {
                    return Err("id is required".to_string());
                }
                svc.activate_profile(&p.id)?;
                Ok(None)
            }
            "Deactivate" => {
                let p: IdParams = decode(params)?;
                if p.id.is_empty() {
                    return Err("id is required".to_string());
                }
                svc.deactivate_profile(&p.id)?;
                Ok(None)
            }
            "Radios" => Ok(Some(raw_value(&svc.radios()?))),
            "RadioSet" => {
                let p: RadioSetParams = decode(params)?;
                svc.set_radio_power(&p.kind, &p.device, p.powered)?;
                Ok(None)
            }
            "HotspotStart" => {
                let p: HotspotRequest = decode(params)?;
                if p.ssid.is_empty() {
                    return Err("ssid is required".to_string());
                }
                svc.start_hotspot(&p)?;
                Ok(None)
            }
            "HotspotStop" => {
                let p: DeviceParams = decode(params)?;
                if p.device.is_empty() {
                    return Err("device is required".to_string());
                }
                svc.stop_hotspot(&p.device)?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}
