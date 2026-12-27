use std::sync::Arc;

use axctl_protocol::{f64_value, raw_value};
use serde::Deserialize;
use serde_json::{Map, Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

#[derive(Default, Deserialize)]
struct MonitorParams {
    #[serde(default)]
    monitor: String,
}

#[derive(Default, Deserialize)]
struct ValueParams {
    #[serde(default)]
    monitor: String,
    #[serde(default)]
    value: f64,
}

#[derive(Default, Deserialize)]
struct DeltaParams {
    #[serde(default)]
    monitor: String,
    #[serde(default)]
    delta: f64,
}

fn decode<T: serde::de::DeserializeOwned + Default>(
    params: Option<&RawValue>,
) -> Result<T, String> {
    match params {
        None => Err("invalid params: unexpected end of JSON input".to_string()),
        Some(raw) if raw.get().trim() == "null" => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}")),
    }
}

/// Handler for the `Brightness.*` category.
pub struct BrightnessHandler {
    service: Arc<axctl_brightness::Service>,
}

impl BrightnessHandler {
    pub fn new(service: Arc<axctl_brightness::Service>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<axctl_brightness::Service> {
        &self.service
    }
}

impl CategoryHandler for BrightnessHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "List" => {
                let p: MonitorParams = decode(params)?;
                Ok(Some(raw_value(&self.service.list_filtered(&p.monitor)?)))
            }
            "Get" => {
                let p: MonitorParams = decode(params)?;
                if p.monitor.is_empty() {
                    return Err("monitor name is required".to_string());
                }
                let value = self.service.get(&p.monitor)?;
                let mut map = Map::new();
                map.insert("brightness".into(), f64_value(value));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Set" => {
                let p: ValueParams = decode(params)?;
                self.service.set(&p.monitor, p.value)?;
                Ok(None)
            }
            "Adjust" => {
                let p: DeltaParams = decode(params)?;
                self.service.adjust(&p.monitor, p.delta)?;
                Ok(None)
            }
            "Save" => {
                let p: MonitorParams = decode(params)?;
                self.service.save(&p.monitor)?;
                Ok(None)
            }
            "Restore" => {
                let p: MonitorParams = decode(params)?;
                self.service.restore(&p.monitor)?;
                Ok(None)
            }
            "Flush" => {
                let p: MonitorParams = decode(params)?;
                self.service.flush(&p.monitor)?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}
