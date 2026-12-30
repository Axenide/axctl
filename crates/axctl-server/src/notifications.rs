use std::sync::Arc;

use axctl_notifications::{Action, Notification};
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
struct SendParams {
    #[serde(default, rename = "appName")]
    app_name: String,
    #[serde(default, rename = "appIcon")]
    app_icon: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    image: String,
    #[serde(default)]
    urgency: String,
    #[serde(default, rename = "expireTimeout")]
    timeout: i32,
    #[serde(default, rename = "historyPriority")]
    history_priority: i64,
    #[serde(default, rename = "replaceKey")]
    replace_key: String,
    #[serde(default, rename = "ownerToken")]
    owner_token: String,
    #[serde(default)]
    popup: Option<bool>,
    #[serde(default)]
    transient: bool,
    #[serde(default)]
    actions: Vec<ActionParams>,
}

#[derive(Default, Deserialize)]
struct ActionParams {
    #[serde(default, rename = "identifier")]
    id: String,
    #[serde(default, rename = "text")]
    label: String,
}

#[derive(Default, Deserialize)]
struct IdParams {
    #[serde(default)]
    id: u32,
}

#[derive(Default, Deserialize)]
struct ActionInvokeParams {
    #[serde(default)]
    id: u32,
    #[serde(default, rename = "actionId")]
    action_id: String,
}

#[derive(Default, Deserialize)]
struct EnabledParams {
    #[serde(default)]
    enabled: bool,
}

/// Handler for the `Notification.*` category.
pub struct NotificationHandler {
    service: Option<Arc<axctl_notifications::Service>>,
}

impl NotificationHandler {
    pub fn new(service: Option<Arc<axctl_notifications::Service>>) -> Self {
        Self { service }
    }

    fn service(&self) -> Result<&Arc<axctl_notifications::Service>, String> {
        self.service
            .as_ref()
            .ok_or_else(|| "notification service is unavailable".to_string())
    }
}

impl CategoryHandler for NotificationHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "List" | "History" => Ok(Some(raw_value(&self.service()?.snapshot()))),
            "Active" => Ok(Some(raw_value(&self.service()?.active()))),
            "Status" => {
                let mut map = Map::new();
                match &self.service {
                    Some(service) => {
                        map.insert("status".into(), Value::String(service.status()));
                        let (mode, detail) = service.persistence_status();
                        map.insert("persistence".into(), Value::String(mode));
                        if !detail.is_empty() {
                            map.insert("persistenceDetail".into(), Value::String(detail));
                        }
                    }
                    None => {
                        map.insert("status".into(), Value::String("unavailable".to_string()));
                    }
                }
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Send" => {
                let p: SendParams = decode(params)?;
                let urgency = match p.urgency.to_lowercase().as_str() {
                    "low" | "0" => 0,
                    "critical" | "2" => 2,
                    _ => 1,
                };
                let id = self
                    .service()?
                    .notify_internal(Notification {
                        app_name: p.app_name,
                        app_icon: p.app_icon,
                        summary: p.summary,
                        body: p.body,
                        image: p.image,
                        urgency,
                        timeout: p.timeout,
                        history_priority: p.history_priority,
                        replace_key: p.replace_key,
                        owner_token: p.owner_token,
                        actions: p
                            .actions
                            .into_iter()
                            .map(|a| Action {
                                id: a.id,
                                label: a.label,
                            })
                            .collect(),
                        popup: p.popup.unwrap_or(true),
                        transient: p.transient,
                        ..Default::default()
                    })
                    .map_err(|e| e.to_string())?;
                let mut map = Map::new();
                map.insert("id".into(), Value::from(id));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Close" | "Dismiss" | "Delete" => {
                let p: IdParams = decode(params)?;
                let service = self.service()?;
                let result = match action {
                    "Dismiss" => service.dismiss(p.id),
                    "Delete" => service.delete(p.id),
                    _ => service.close_user(p.id),
                };
                result.map_err(|e| e.to_string())?;
                Ok(None)
            }
            "Action" => {
                let p: ActionInvokeParams = decode(params)?;
                self.service()?
                    .invoke_action(p.id, &p.action_id)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "Pause" | "Resume" => {
                let p: IdParams = decode(params)?;
                let service = self.service()?;
                let result = if action == "Pause" {
                    service.pause(p.id)
                } else {
                    service.resume(p.id)
                };
                result.map_err(|e| e.to_string())?;
                Ok(None)
            }
            "ClearHistory" => {
                self.service()?.clear_history().map_err(|e| e.to_string())?;
                Ok(None)
            }
            "Clear" => {
                self.service()?.clear_all().map_err(|e| e.to_string())?;
                Ok(None)
            }
            "SetDND" | "SetDnd" => {
                let p: EnabledParams = decode(params)?;
                self.service()?
                    .set_do_not_disturb(p.enabled)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "DND" | "Dnd" => {
                let enabled = self
                    .service
                    .as_ref()
                    .map(|service| service.do_not_disturb())
                    .unwrap_or(false);
                let mut map = Map::new();
                map.insert("enabled".into(), Value::Bool(enabled));
                Ok(Some(raw_value(&Value::Object(map))))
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

    struct FixedKeyProvider;

    impl axctl_notifications::HistoryKeyProvider for FixedKeyProvider {
        fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
            Ok(vec![7u8; 32])
        }
    }

    fn test_handler() -> (NotificationHandler, std::path::PathBuf) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "axctl-notif-handler-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let service = Arc::new(
            axctl_notifications::Service::with_paths_and_key_provider_and_serve_dir(
                dir.join("notifications.json"),
                dir.join("images"),
                dir.join("serve-images"),
                Arc::new(FixedKeyProvider),
            )
            .unwrap(),
        );
        (NotificationHandler::new(Some(service)), dir)
    }

    #[test]
    fn unavailable_service_shapes() {
        let handler = NotificationHandler::new(None);
        let ctx = ctx();
        let status = handler
            .handle(&ctx, "Status", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(status.get(), r#"{"status":"unavailable"}"#);
        let dnd = handler
            .handle(&ctx, "DND", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(dnd.get(), r#"{"enabled":false}"#);
        let dnd_alias = handler
            .handle(&ctx, "Dnd", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(dnd_alias.get(), r#"{"enabled":false}"#);
        assert_eq!(
            handler.handle(&ctx, "List", Some(&raw("{}"))).unwrap_err(),
            "notification service is unavailable"
        );
    }

    #[test]
    fn send_and_query_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("axctl-notif-handler-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let service = Arc::new(
            axctl_notifications::Service::with_paths_and_key_provider_and_serve_dir(
                dir.join("notifications.json"),
                dir.join("images"),
                dir.join("serve-images"),
                Arc::new(FixedKeyProvider),
            )
            .unwrap(),
        );
        let handler = NotificationHandler::new(Some(service));
        let ctx = ctx();
        let sent = handler
            .handle(
                &ctx,
                "Send",
                Some(&raw(
                    r#"{"appName":"test","summary":"Hi","body":"Body","urgency":"critical"}"#,
                )),
            )
            .unwrap()
            .unwrap();
        assert_eq!(sent.get(), r#"{"id":1}"#);
        let active = handler
            .handle(&ctx, "Active", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(
            active.get().contains("\"summary\":\"Hi\""),
            "{}",
            active.get()
        );
        assert!(active.get().contains("\"urgency\":2"), "{}", active.get());
        let status = handler
            .handle(&ctx, "Status", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(
            status.get().contains("\"persistence\":\"encrypted\""),
            "{}",
            status.get()
        );
        assert!(
            !status.get().contains("persistenceDetail"),
            "{}",
            status.get()
        );
        handler
            .handle(&ctx, "Dismiss", Some(&raw(r#"{"id":1}"#)))
            .unwrap();
        let active = handler
            .handle(&ctx, "Active", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(active.get(), "[]");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dismiss_unknown_id_errors() {
        let (handler, dir) = test_handler();
        let ctx = ctx();
        assert_eq!(
            handler
                .handle(&ctx, "Dismiss", Some(&raw(r#"{"id":999}"#)))
                .unwrap_err(),
            "notification not found: 999"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_unknown_id_errors() {
        let (handler, dir) = test_handler();
        let ctx = ctx();
        assert_eq!(
            handler
                .handle(&ctx, "Pause", Some(&raw(r#"{"id":999}"#)))
                .unwrap_err(),
            "notification not found: 999"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_unknown_id_errors() {
        let (handler, dir) = test_handler();
        let ctx = ctx();
        assert_eq!(
            handler
                .handle(&ctx, "Delete", Some(&raw(r#"{"id":999}"#)))
                .unwrap_err(),
            "notification not found: 999"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normal_send_appears_in_active_and_history() {
        let (handler, dir) = test_handler();
        let ctx = ctx();
        handler
            .handle(
                &ctx,
                "Send",
                Some(&raw(r#"{"appName":"test","summary":"Normal"}"#)),
            )
            .unwrap()
            .unwrap();
        for action in ["Active", "List", "History"] {
            let result = handler
                .handle(&ctx, action, Some(&raw("{}")))
                .unwrap()
                .unwrap();
            assert!(
                result.get().contains("\"summary\":\"Normal\""),
                "{action}: {}",
                result.get()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_send_appears_in_active_but_not_history() {
        let (handler, dir) = test_handler();
        let ctx = ctx();
        handler
            .handle(
                &ctx,
                "Send",
                Some(&raw(
                    r#"{"appName":"test","summary":"Transient","transient":true}"#,
                )),
            )
            .unwrap()
            .unwrap();
        let active = handler
            .handle(&ctx, "Active", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(
            active.get().contains("\"summary\":\"Transient\""),
            "{}",
            active.get()
        );
        assert!(
            active.get().contains("\"transient\":true"),
            "{}",
            active.get()
        );
        for action in ["List", "History"] {
            let result = handler
                .handle(&ctx, action, Some(&raw("{}")))
                .unwrap()
                .unwrap();
            assert_eq!(result.get(), "[]", "{action}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
