use std::sync::Arc;

use axctl_protocol::raw_value;
use serde::Deserialize;
use serde_json::{Map, Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

fn decode<T: serde::de::DeserializeOwned + Default>(
    params: Option<&RawValue>,
) -> Result<T, String> {
    match params {
        None => Err("unexpected end of JSON input".to_string()),
        Some(raw) if raw.get().trim() == "null" => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| e.to_string()),
    }
}

#[derive(Default, Deserialize)]
struct ActivateParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
}

#[derive(Default, Deserialize)]
struct ScrollParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    delta: i32,
    #[serde(default)]
    orientation: String,
}

#[derive(Default, Deserialize)]
struct MenuParams {
    #[serde(default)]
    id: String,
}

#[derive(Default, Deserialize)]
struct MenuEventParams {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "menuId")]
    menu_id: i32,
    #[serde(default)]
    event: String,
}

/// Handler for the `Tray.*` category.
pub struct TrayHandler {
    service: Option<Arc<axctl_tray::Service>>,
}

impl TrayHandler {
    pub fn new(service: Option<Arc<axctl_tray::Service>>) -> Self {
        Self { service }
    }

    fn service(&self) -> Result<&Arc<axctl_tray::Service>, String> {
        self.service
            .as_ref()
            .ok_or_else(|| "tray service is unavailable".to_string())
    }
}

impl CategoryHandler for TrayHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "List" => Ok(Some(raw_value(&self.service()?.list()))),
            "Rescan" => {
                let registered = self.service()?.rescan()?;
                let mut map = Map::new();
                map.insert("registered".into(), Value::from(registered));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Status" => {
                let status = match &self.service {
                    Some(service) => service.status(),
                    None => "unavailable".to_string(),
                };
                let mut map = Map::new();
                map.insert("status".into(), Value::String(status));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Activate" | "SecondaryActivate" | "ContextMenu" => {
                let p: ActivateParams = decode(params)?;
                let service = self.service()?;
                match action {
                    "Activate" => service.activate(&p.id, p.x, p.y)?,
                    "SecondaryActivate" => service.secondary_activate(&p.id, p.x, p.y)?,
                    _ => service.context_menu(&p.id, p.x, p.y)?,
                }
                Ok(None)
            }
            "Scroll" => {
                let p: ScrollParams = decode(params)?;
                self.service()?.scroll(&p.id, p.delta, &p.orientation)?;
                Ok(None)
            }
            "Menu" => {
                let p: MenuParams = decode(params)?;
                Ok(Some(self.service()?.menu_raw(&p.id)?))
            }
            "MenuEvent" => {
                let mut p: MenuEventParams = decode(params)?;
                if p.event.is_empty() {
                    p.event = "clicked".to_string();
                }
                self.service()?.menu_event(&p.id, p.menu_id, &p.event)?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> HandlerCtx {
        let cache = Arc::new(axctl_ipc::StateCache::new());
        HandlerCtx {
            bundle: axctl_ipc::Bundle::default(),
            cache: cache.clone(),
            hub: crate::hub::EventHub::new(cache, Arc::new(std::sync::RwLock::new(None))),
            overview_open: Arc::new(std::sync::RwLock::new(None)),
            keymon_status: None,
            cfg_state: Arc::new(axctl_config::ConfigState::new()),
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_string()).unwrap()
    }

    #[test]
    fn unavailable_shapes() {
        let handler = TrayHandler::new(None);
        let ctx = ctx();
        let status = handler
            .handle(&ctx, "Status", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(status.get(), r#"{"status":"unavailable"}"#);
        assert_eq!(
            handler.handle(&ctx, "List", Some(&raw("{}"))).unwrap_err(),
            "tray service is unavailable"
        );
    }

    #[test]
    fn stopped_service_shapes() {
        let dir =
            std::env::temp_dir().join(format!("axctl-tray-handler-test-{}", std::process::id()));
        let service = Arc::new(
            axctl_tray::Service::with_paths(dir.join("cache"), dir.join("tray-items.json"))
                .unwrap(),
        );
        let handler = TrayHandler::new(Some(service));
        let ctx = ctx();
        let status = handler
            .handle(&ctx, "Status", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(status.get(), r#"{"status":"stopped"}"#);
        let list = handler
            .handle(&ctx, "List", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(list.get(), "[]");
        assert_eq!(
            handler
                .handle(&ctx, "Activate", Some(&raw(r#"{"id":"x"}"#)))
                .unwrap_err(),
            "tray watcher is not connected"
        );
    }
}
