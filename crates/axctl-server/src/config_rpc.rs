use std::collections::BTreeMap;
use std::sync::Arc;

use axctl_config::ConfigHandler as GeneratedConfigHandler;
use axctl_ipc::{
    BatchKeybindsPayload, ConfigAppearance, ConfigUniversal, Keybind, KeybindTarget,
    get_appearance_key, modifier_self_group_from_parts,
};
use axctl_protocol::{ERR_NO_COMPOSITOR, raw_value};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

type HandlerResult = Result<Option<Box<RawValue>>, String>;

fn decode<T: serde::de::DeserializeOwned + Default>(
    params: Option<&RawValue>,
) -> Result<T, String> {
    match params {
        None => Err("invalid params: unexpected end of JSON input".to_string()),
        Some(raw) if raw.get().trim() == "null" => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}")),
    }
}

fn is_cached_appearance_key(key: &str) -> bool {
    get_appearance_key(&ConfigAppearance::default(), key).1
}

fn value_result(value: Value) -> Option<Box<RawValue>> {
    if value.is_null() {
        None
    } else {
        Some(raw_value(&value))
    }
}

/// Plan → generate/write/reload → Commit, serialized by `applyMu`.
/// A failed write leaves the cached state untouched.
fn apply_generated_config<F>(ctx: &HandlerCtx, plan: F) -> Result<(), String>
where
    F: FnOnce(&axctl_config::ConfigState) -> Result<ConfigUniversal, String>,
{
    let _guard = ctx.apply_mu.lock().unwrap();
    let payload = plan(&ctx.cfg_state)?;
    GeneratedConfigHandler::new(&ctx.bundle).apply_config(&payload)?;
    ctx.cfg_state.commit(payload);
    sync_key_monitor(ctx);
    Ok(())
}

fn sync_key_monitor(ctx: &HandlerCtx) {
    let Some(probe) = &ctx.keymon_status else {
        return;
    };
    if ctx.bundle.backend_name() != "niri" {
        probe.set_binds(&std::collections::HashMap::new());
        return;
    }
    let binds = match ctx.cfg_state.current() {
        Some(payload) => axctl_config::keymon_binds_from_payload(&payload),
        None => Default::default(),
    };
    probe.set_binds(&binds);
}

fn configs_manager(ctx: &HandlerCtx) -> Result<&Arc<dyn axctl_ipc::ConfigManager>, String> {
    ctx.bundle
        .configs
        .as_ref()
        .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())
}

#[derive(Default, Deserialize)]
struct KeyParams {
    #[serde(default)]
    key: String,
}

#[derive(Default, Deserialize)]
struct SetParams {
    #[serde(default)]
    key: String,
    #[serde(default)]
    value: Value,
}

#[derive(Default, Deserialize)]
struct PayloadParams {
    #[serde(default)]
    payload: String,
}

#[derive(Default, Deserialize)]
struct BatchParams {
    #[serde(default)]
    configs: BTreeMap<String, Value>,
}

#[derive(Default, Deserialize)]
struct CommandParams {
    #[serde(default)]
    command: String,
}

#[derive(Default, Deserialize)]
struct BindKeyParams {
    #[serde(default)]
    mods: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    command: String,
}

#[derive(Default, Deserialize)]
struct UnbindKeyParams {
    #[serde(default)]
    mods: String,
    #[serde(default)]
    key: String,
}

fn fields(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

fn apply_modifier_bind(ctx: &HandlerCtx, bind: Keybind) -> Result<(), String> {
    let _guard = ctx.apply_mu.lock().unwrap();
    let planned = ctx.cfg_state.plan_apply_keybinds(BatchKeybindsPayload {
        binds: vec![bind.clone()],
        unbinds: Vec::new(),
    });
    let mut err: Option<String> = None;
    if ctx.bundle.backend_name() != "niri" {
        let payload = BatchKeybindsPayload {
            binds: vec![bind],
            unbinds: Vec::new(),
        };
        match serde_json::to_string(&payload) {
            Ok(json) => {
                if let Err(e) = configs_manager(ctx)?.batch_keybinds(&json) {
                    err = Some(e.to_string());
                }
            }
            Err(e) => err = Some(e.to_string()),
        }
    }
    if let Some(err) = err {
        return Err(err);
    }
    let planned = planned?;
    ctx.cfg_state.commit(planned);
    sync_key_monitor(ctx);
    Ok(())
}

fn apply_modifier_unbind(ctx: &HandlerCtx, mods: &str, key: &str) -> Result<(), String> {
    let _guard = ctx.apply_mu.lock().unwrap();
    let planned = ctx.cfg_state.plan_apply_keybinds(BatchKeybindsPayload {
        binds: Vec::new(),
        unbinds: vec![KeybindTarget {
            modifiers: fields(mods),
            key: key.to_string(),
        }],
    });
    let mut err: Option<String> = None;
    if ctx.bundle.backend_name() != "niri" {
        if let Err(e) = configs_manager(ctx)?.unbind_key(mods, key) {
            err = Some(e.to_string());
        }
    }
    if let Some(err) = err {
        return Err(err);
    }
    let planned = planned?;
    ctx.cfg_state.commit(planned);
    sync_key_monitor(ctx);
    Ok(())
}

/// Handler for the `Config.*` category.
pub struct ConfigRpcHandler;

impl CategoryHandler for ConfigRpcHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        let backend = ctx.bundle.backend_name();
        let is_niri = backend == "niri";
        let is_mango = backend == "mango";
        match action {
            "Get" => {
                let p: KeyParams = decode(params)?;
                if is_niri || (is_mango && is_cached_appearance_key(&p.key)) {
                    return Ok(match ctx.cfg_state.get_key(&p.key)? {
                        Some(value) => Some(raw_value(&value)),
                        None => None,
                    });
                }
                let value = configs_manager(ctx)?
                    .get_config(&p.key)
                    .map_err(|e| e.to_string())?;
                Ok(value_result(value))
            }
            "Set" => {
                let p: SetParams = decode(params)?;
                if is_niri || (is_mango && is_cached_appearance_key(&p.key)) {
                    let key = p.key.clone();
                    let value = p.value.clone();
                    apply_generated_config(ctx, |state| state.plan_set_key(&key, &value))?;
                    return Ok(None);
                }
                configs_manager(ctx)?
                    .set_config(&p.key, &p.value)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "Apply" => {
                let p: PayloadParams = decode(params)?;
                let payload: ConfigUniversal = serde_json::from_str(&p.payload)
                    .map_err(|e| format!("invalid json payload: {e}"))?;
                let _guard = ctx.apply_mu.lock().unwrap();
                GeneratedConfigHandler::new(&ctx.bundle).apply_config(&payload)?;
                ctx.cfg_state.seed(payload);
                sync_key_monitor(ctx);
                Ok(None)
            }
            "Batch" => {
                let p: BatchParams = decode(params)?;
                if is_niri {
                    apply_generated_config(ctx, |state| state.plan_set_keys(&p.configs))?;
                    return Ok(None);
                }
                if is_mango {
                    let mut state_configs: BTreeMap<String, Value> = BTreeMap::new();
                    let mut runtime_configs: BTreeMap<String, Value> = BTreeMap::new();
                    for (key, value) in &p.configs {
                        if is_cached_appearance_key(key) {
                            state_configs.insert(key.clone(), value.clone());
                        } else {
                            runtime_configs.insert(key.clone(), value.clone());
                        }
                    }
                    if !state_configs.is_empty() {
                        apply_generated_config(ctx, |state| state.plan_set_keys(&state_configs))?;
                    }
                    if !runtime_configs.is_empty() {
                        configs_manager(ctx)?
                            .batch_config(&Value::Object(runtime_configs.into_iter().collect()))
                            .map_err(|e| e.to_string())?;
                    }
                    return Ok(None);
                }
                configs_manager(ctx)?
                    .batch_config(&Value::Object(p.configs.into_iter().collect()))
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "KeybindsBatch" => {
                let p: PayloadParams = decode(params)?;
                if is_niri || is_mango {
                    let payload: BatchKeybindsPayload = serde_json::from_str(&p.payload)
                        .map_err(|e| format!("invalid keybinds payload: {e}"))?;
                    apply_generated_config(ctx, |state| state.plan_apply_keybinds(payload))?;
                    return Ok(None);
                }
                let _guard = ctx.apply_mu.lock().unwrap();
                configs_manager(ctx)?
                    .batch_keybinds(&p.payload)
                    .map_err(|e| e.to_string())?;
                if let Ok(payload) = serde_json::from_str::<BatchKeybindsPayload>(&p.payload) {
                    ctx.cfg_state.apply_keybinds(payload)?;
                    sync_key_monitor(ctx);
                }
                Ok(None)
            }
            "RawBatch" => {
                let p: CommandParams = decode(params)?;
                configs_manager(ctx)?
                    .raw_batch(&p.command)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "Reload" => {
                configs_manager(ctx)?
                    .reload_config()
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "GetAnimations" => {
                let value = configs_manager(ctx)?
                    .get_animations()
                    .map_err(|e| e.to_string())?;
                Ok(value_result(value))
            }
            "BindKey" => {
                let p: BindKeyParams = decode(params)?;
                if is_mango {
                    let bind = Keybind {
                        enabled: true,
                        modifiers: fields(&p.mods),
                        key: p.key.clone(),
                        dispatcher: "exec".into(),
                        argument: p.command.clone(),
                        ..Default::default()
                    };
                    apply_generated_config(ctx, |state| {
                        state.plan_apply_keybinds(BatchKeybindsPayload {
                            binds: vec![bind],
                            unbinds: Vec::new(),
                        })
                    })?;
                    return Ok(None);
                }
                if modifier_self_group_from_parts(&fields(&p.mods), &p.key) != "" {
                    let bind = Keybind {
                        enabled: true,
                        modifiers: fields(&p.mods),
                        key: p.key.clone(),
                        dispatcher: "exec".into(),
                        argument: p.command.clone(),
                        ..Default::default()
                    };
                    apply_modifier_bind(ctx, bind)?;
                    return Ok(None);
                }
                configs_manager(ctx)?
                    .bind_key(&p.mods, &p.key, &p.command)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            "UnbindKey" => {
                let p: UnbindKeyParams = decode(params)?;
                if is_mango {
                    apply_generated_config(ctx, |state| {
                        state.plan_apply_keybinds(BatchKeybindsPayload {
                            binds: Vec::new(),
                            unbinds: vec![KeybindTarget {
                                modifiers: fields(&p.mods),
                                key: p.key.clone(),
                            }],
                        })
                    })?;
                    return Ok(None);
                }
                if modifier_self_group_from_parts(&fields(&p.mods), &p.key) != "" {
                    apply_modifier_unbind(ctx, &p.mods, &p.key)?;
                    return Ok(None);
                }
                configs_manager(ctx)?
                    .unbind_key(&p.mods, &p.key)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_config::ConfigState;
    use axctl_ipc::{ConfigAppearance, Gaps};
    use axctl_ipc_mock::MockCompositor;
    use std::sync::RwLock;

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_string()).unwrap()
    }

    fn ctx_for(mock: &MockCompositor) -> HandlerCtx {
        let cache = Arc::new(axctl_ipc::StateCache::new());
        let cfg_state = Arc::new(ConfigState::new());
        cfg_state.seed(ConfigUniversal {
            appearance: ConfigAppearance {
                gaps: Some(Gaps {
                    inner: Some(8),
                    outer: None,
                }),
                ..Default::default()
            },
            ..Default::default()
        });
        HandlerCtx {
            bundle: mock.bundle(),
            cache: cache.clone(),
            hub: crate::hub::EventHub::new(cache, Arc::new(RwLock::new(None))),
            overview_open: Arc::new(RwLock::new(None)),
            keymon_status: None,
            cfg_state,
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    #[test]
    fn hyprland_get_set_passthrough() {
        let mock = MockCompositor::new();
        mock.set_backend_name("hyprland");
        let ctx = ctx_for(&mock);
        let handler = ConfigRpcHandler;
        // Mock GetConfig returns null -> handler result is None ("ok").
        let result = handler
            .handle(&ctx, "Get", Some(&raw(r#"{"key":"general:gaps_in"}"#)))
            .unwrap();
        assert!(result.is_none());
        handler
            .handle(&ctx, "Set", Some(&raw(r#"{"key":"gaps.inner","value":4}"#)))
            .unwrap();
        // Cache untouched on the hyprland passthrough path.
        assert_eq!(
            ctx.cfg_state.get_key("gaps.inner").unwrap(),
            Some(serde_json::json!(8))
        );
        handler
            .handle(&ctx, "Batch", Some(&raw(r#"{"configs":{"gaps.inner":3}}"#)))
            .unwrap();
        handler.handle(&ctx, "Reload", Some(&raw("{}"))).unwrap();
        assert_eq!(mock.reload_config_calls(), 1);
    }

    #[test]
    fn niri_set_without_generator_leaves_cache_untouched() {
        let mock = MockCompositor::new();
        mock.set_backend_name("niri");
        let ctx = ctx_for(&mock);
        let handler = ConfigRpcHandler;
        let err = handler
            .handle(
                &ctx,
                "Set",
                Some(&raw(r#"{"key":"gaps.inner","value":99}"#)),
            )
            .unwrap_err();
        assert_eq!(err, "ConfigGenerator not supported for this compositor");
        assert_eq!(
            ctx.cfg_state.get_key("gaps.inner").unwrap(),
            Some(serde_json::json!(8))
        );
        // Get on niri reads the cached state.
        let value = handler
            .handle(&ctx, "Get", Some(&raw(r#"{"key":"gaps.inner"}"#)))
            .unwrap()
            .unwrap();
        assert_eq!(value.get(), "8");
    }

    #[test]
    fn mango_runtime_keys_passthrough_cached_keys_plan() {
        let mock = MockCompositor::new();
        mock.set_backend_name("mango");
        let ctx = ctx_for(&mock);
        let handler = ConfigRpcHandler;
        // Runtime (non-appearance) key goes straight to the backend.
        handler
            .handle(
                &ctx,
                "Set",
                Some(&raw(r#"{"key":"some.runtime","value":1}"#)),
            )
            .unwrap();
        // Cached appearance key goes through plan/apply; the mock has no
        // generator, so it must fail and leave the cache unchanged.
        let err = handler
            .handle(&ctx, "Set", Some(&raw(r#"{"key":"gaps.inner","value":3}"#)))
            .unwrap_err();
        assert!(err.contains("ConfigGenerator not supported"), "{err}");
        assert_eq!(
            ctx.cfg_state.get_key("gaps.inner").unwrap(),
            Some(serde_json::json!(8))
        );
    }

    #[test]
    fn modifier_self_bind_commits_on_hyprland() {
        let mock = MockCompositor::new();
        mock.set_backend_name("hyprland");
        let ctx = ctx_for(&mock);
        let handler = ConfigRpcHandler;
        handler
            .handle(
                &ctx,
                "BindKey",
                Some(&raw(
                    r#"{"mods":"SUPER","key":"Super_L","command":"launcher"}"#,
                )),
            )
            .unwrap();
        let cached = ctx.cfg_state.current().unwrap();
        let custom = cached.keybinds.custom.unwrap_or_default();
        assert!(
            custom
                .iter()
                .any(|kb| kb.key == "Super_L" && kb.argument == "launcher")
        );
    }

    #[test]
    fn apply_invalid_payload_errors() {
        let mock = MockCompositor::new();
        let ctx = ctx_for(&mock);
        let handler = ConfigRpcHandler;
        let err = handler
            .handle(&ctx, "Apply", Some(&raw(r#"{"payload":"{nope"}"#)))
            .unwrap_err();
        assert!(err.starts_with("invalid json payload:"), "{err}");
        assert_eq!(
            handler.handle(&ctx, "Bogus", Some(&raw("{}"))).unwrap_err(),
            "method not found"
        );
    }
}
