use std::sync::Arc;

use axctl_bluetooth::{AdapterSetRequest, DeviceSetRequest, DiscoveryFilter, ReplyRequest};
use axctl_protocol::raw_value;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::server::{CategoryHandler, HandlerCtx};

fn decode<T: serde::de::DeserializeOwned>(params: Option<&RawValue>) -> Result<T, String>
where
    T: Default,
{
    match params {
        None => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}")),
    }
}

#[derive(Default, Deserialize)]
struct AdapterParams {
    #[serde(default)]
    adapter: String,
}

#[derive(Default, Deserialize)]
struct DeviceParams {
    #[serde(default)]
    adapter: String,
    #[serde(default)]
    device: String,
}

#[derive(Default, Deserialize)]
struct DiscoveryStartParams {
    #[serde(default)]
    adapter: String,
    #[serde(default)]
    filter: Option<DiscoveryFilter>,
}

#[derive(Default, Deserialize)]
struct ScanParams {
    #[serde(default)]
    adapter: String,
    #[serde(default, rename = "duration_ms")]
    duration_ms: i64,
    #[serde(default)]
    filter: Option<DiscoveryFilter>,
}

#[derive(Default, Deserialize)]
struct ProfileParams {
    #[serde(default)]
    adapter: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    uuid: String,
}

#[derive(Default, Deserialize)]
struct PairingCancelParams {
    #[serde(default)]
    id: String,
}

/// Handler for the `Bluetooth.*` category, mirroring Go
/// `handleBluetooth`.
pub struct BluetoothHandler {
    service: Arc<axctl_bluetooth::Service>,
}

impl BluetoothHandler {
    pub fn new(service: Arc<axctl_bluetooth::Service>) -> Self {
        Self { service }
    }
}

impl CategoryHandler for BluetoothHandler {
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
            "Adapters" => Ok(Some(raw_value(&svc.adapters()?))),
            "AdapterSet" => {
                let p: AdapterSetRequest = decode(params)?;
                svc.adapter_set(&p)?;
                Ok(None)
            }
            "DiscoveryFilters" => {
                let p: AdapterParams = decode(params)?;
                Ok(Some(raw_value(&svc.discovery_filters(&p.adapter)?)))
            }
            "DiscoveryStart" => {
                let p: DiscoveryStartParams = decode(params)?;
                svc.discovery_start(&p.adapter, &p.filter.clone().unwrap_or_default())?;
                Ok(None)
            }
            "DiscoveryStop" => {
                let p: AdapterParams = decode(params)?;
                svc.discovery_stop(&p.adapter)?;
                Ok(None)
            }
            "Scan" => {
                let p: ScanParams = decode(params)?;
                Ok(Some(raw_value(&svc.scan(
                    &p.adapter,
                    p.duration_ms,
                    &p.filter.clone().unwrap_or_default(),
                )?)))
            }
            "Devices" => {
                let p: AdapterParams = decode(params)?;
                Ok(Some(raw_value(&svc.devices(&p.adapter)?)))
            }
            "DeviceGet" => {
                let p: DeviceParams = decode(params)?;
                Ok(Some(raw_value(&svc.device_get(&p.adapter, &p.device)?)))
            }
            "Pair" => {
                let p: DeviceParams = decode(params)?;
                svc.pair(&p.adapter, &p.device)?;
                Ok(None)
            }
            "CancelPairing" => {
                let p: DeviceParams = decode(params)?;
                svc.cancel_pairing(&p.adapter, &p.device)?;
                Ok(None)
            }
            "Connect" => {
                let p: DeviceParams = decode(params)?;
                svc.connect(&p.adapter, &p.device)?;
                Ok(None)
            }
            "Disconnect" => {
                let p: DeviceParams = decode(params)?;
                svc.disconnect(&p.adapter, &p.device)?;
                Ok(None)
            }
            "ConnectProfile" => {
                let p: ProfileParams = decode(params)?;
                svc.connect_profile(&p.adapter, &p.device, &p.uuid)?;
                Ok(None)
            }
            "DisconnectProfile" => {
                let p: ProfileParams = decode(params)?;
                svc.disconnect_profile(&p.adapter, &p.device, &p.uuid)?;
                Ok(None)
            }
            "RemoveDevice" => {
                let p: DeviceParams = decode(params)?;
                svc.remove_device(&p.adapter, &p.device)?;
                Ok(None)
            }
            "DeviceSet" => {
                let p: DeviceSetRequest = decode(params)?;
                svc.device_set(&p)?;
                Ok(None)
            }
            "PairingPending" => Ok(Some(raw_value(&svc.pairing_pending()?))),
            "PairingReply" => {
                let p: ReplyRequest = decode(params)?;
                svc.pairing_reply(&p)?;
                Ok(None)
            }
            "PairingCancel" => {
                let p: PairingCancelParams = decode(params)?;
                svc.pairing_cancel(&p.id)?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}
