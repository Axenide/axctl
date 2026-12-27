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
struct LimitParams {
    #[serde(default)]
    limit: i64,
}

#[derive(Default, Deserialize)]
struct IdParams {
    #[serde(default)]
    id: String,
}

#[derive(Default, Deserialize)]
struct IdentityParams {
    #[serde(default)]
    identity: String,
}

#[derive(Default, Deserialize)]
struct SearchParams {
    #[serde(default)]
    query: String,
    #[serde(default)]
    limit: i64,
}

#[derive(Default, Deserialize)]
struct LaunchParams {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "actionId")]
    action_id: String,
    #[serde(default)]
    uris: Vec<String>,
}

#[derive(Default, Deserialize)]
struct IconResolveParams {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    scale: i64,
}

#[derive(Default, Deserialize)]
struct IconResolveManyParams {
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    scale: i64,
}

/// Handler for the `Application.*` category.
pub struct ApplicationHandler {
    catalog: Option<Arc<axctl_applications::Catalog>>,
}

impl ApplicationHandler {
    pub fn new(catalog: Option<Arc<axctl_applications::Catalog>>) -> Self {
        Self { catalog }
    }

    fn catalog(&self) -> Result<&Arc<axctl_applications::Catalog>, String> {
        self.catalog
            .as_ref()
            .ok_or_else(|| "application catalog is unavailable".to_string())
    }
}

impl CategoryHandler for ApplicationHandler {
    fn handle(
        &self,
        ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "List" => Ok(Some(raw_value(&self.catalog()?.list()))),
            "Top" => {
                let p: LimitParams = decode(params)?;
                Ok(Some(raw_value(&self.catalog()?.top(p.limit))))
            }
            "Get" => {
                let p: IdParams = decode(params)?;
                match self.catalog()?.get(&p.id) {
                    Some(entry) => Ok(Some(raw_value(&entry))),
                    None => Err(format!("application \"{}\" not found", p.id)),
                }
            }
            "Resolve" => {
                let p: IdentityParams = decode(params)?;
                match self.catalog()?.resolve(&p.identity) {
                    Some(entry) => Ok(Some(raw_value(&entry))),
                    None => Err(format!("application \"{}\" not found", p.identity)),
                }
            }
            "Search" => {
                let p: SearchParams = decode(params)?;
                Ok(Some(raw_value(&self.catalog()?.search(&p.query, p.limit))))
            }
            "Launch" => {
                let p: LaunchParams = decode(params)?;
                self.catalog()?.launch(&p.id, &p.action_id, &p.uris)?;
                Ok(None)
            }
            "RecordUsage" => {
                let p: IdParams = decode(params)?;
                let catalog = self.catalog()?;
                if catalog.get(&p.id).is_none() {
                    return Err(format!("application \"{}\" not found", p.id));
                }
                catalog.record_usage(&p.id)?;
                Ok(None)
            }
            "Revision" => {
                let revision = ctx.app_revision.load(std::sync::atomic::Ordering::SeqCst);
                let mut map = Map::new();
                map.insert("revision".into(), Value::from(revision));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            _ => Err("method not found".to_string()),
        }
    }
}

/// Handler for the `Icon.*` category.
pub struct IconHandler {
    resolver: Arc<axctl_icons::Resolver>,
}

impl IconHandler {
    pub fn new(resolver: Arc<axctl_icons::Resolver>) -> Self {
        Self { resolver }
    }
}

impl CategoryHandler for IconHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "Resolve" => {
                let p: IconResolveParams = decode(params)?;
                let mut map = Map::new();
                map.insert(
                    "path".into(),
                    Value::String(self.resolver.resolve(&p.name, p.size, p.scale)),
                );
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "ResolveMany" => {
                let p: IconResolveManyParams = decode(params)?;
                let mut map = Map::new();
                for name in &p.names {
                    map.insert(
                        name.clone(),
                        Value::String(self.resolver.resolve(name, p.size, p.scale)),
                    );
                }
                Ok(Some(raw_value(&Value::Object(map))))
            }
            "Theme" => {
                let mut map = Map::new();
                map.insert("name".into(), Value::String(self.resolver.theme()));
                Ok(Some(raw_value(&Value::Object(map))))
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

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
            app_revision: Arc::new(AtomicU64::new(7)),
        }
    }

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_string()).unwrap()
    }

    #[test]
    fn unavailable_catalog_and_revision() {
        let handler = ApplicationHandler::new(None);
        let ctx = ctx();
        assert_eq!(
            handler.handle(&ctx, "List", Some(&raw("{}"))).unwrap_err(),
            "application catalog is unavailable"
        );
        let revision = handler
            .handle(&ctx, "Revision", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(revision.get(), r#"{"revision":7}"#);
    }

    #[test]
    fn icon_theme_handler() {
        let resolver = Arc::new(axctl_icons::Resolver::with_theme_and_dirs(
            "hicolor".into(),
            Vec::new(),
        ));
        let handler = IconHandler::new(resolver);
        let ctx = ctx();
        let theme = handler
            .handle(&ctx, "Theme", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(theme.get(), r#"{"name":"hicolor"}"#);
        let resolved = handler
            .handle(&ctx, "Resolve", Some(&raw(r#"{"name":"nope"}"#)))
            .unwrap()
            .unwrap();
        assert_eq!(resolved.get(), r#"{"path":""}"#);
    }
}
