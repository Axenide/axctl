use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use axctl_ipc::{
    BatchKeybindsPayload, ConfigKeybinds, ConfigUniversal, Keybind, get_appearance_key,
    modifier_self_group, set_appearance_key,
};
use serde_json::Value;

pub const ERR_NO_CONFIG_STATE: &str = "no config applied yet; use Config.Apply first";

struct Inner {
    last: ConfigUniversal,
    applied: bool,
}

/// Caches the last applied `ConfigUniversal` so partial updates can
/// regenerate the generated config without the client resending full
/// state. Mutations go Plan* → write/reload → Commit: a rejected or
/// failed downstream write must not change the cached state.
pub struct ConfigState {
    inner: Mutex<Inner>,
}

impl Default for ConfigState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                last: ConfigUniversal::default(),
                applied: false,
            }),
        }
    }

    pub fn seed(&self, payload: ConfigUniversal) {
        let mut inner = self.inner.lock().unwrap();
        inner.last = payload;
        inner.applied = true;
    }

    pub fn has(&self) -> bool {
        self.inner.lock().unwrap().applied
    }

    /// A deep copy of the cached payload, if any.
    pub fn current(&self) -> Option<ConfigUniversal> {
        let inner = self.inner.lock().unwrap();
        if inner.applied {
            Some(inner.last.clone())
        } else {
            None
        }
    }

    pub fn commit(&self, payload: ConfigUniversal) {
        let mut inner = self.inner.lock().unwrap();
        inner.last = payload;
        inner.applied = true;
    }

    pub fn set_key(&self, key: &str, value: &Value) -> Result<ConfigUniversal, String> {
        self.set_keys(&BTreeMap::from([(key.to_string(), value.clone())]))
    }

    /// Plan variant of `set_key`: computes without committing.
    pub fn plan_set_key(&self, key: &str, value: &Value) -> Result<ConfigUniversal, String> {
        self.plan_set_keys(&BTreeMap::from([(key.to_string(), value.clone())]))
    }

    /// Applies several appearance keys atomically.
    pub fn set_keys(&self, configs: &BTreeMap<String, Value>) -> Result<ConfigUniversal, String> {
        let next = self.plan_set_keys(configs)?;
        self.commit(next.clone());
        Ok(next)
    }

    pub fn plan_set_keys(
        &self,
        configs: &BTreeMap<String, Value>,
    ) -> Result<ConfigUniversal, String> {
        let inner = self.inner.lock().unwrap();
        if !inner.applied {
            return Err(ERR_NO_CONFIG_STATE.to_string());
        }
        let mut next = inner.last.clone();
        let mut unknown: Vec<String> = Vec::new();
        for (key, value) in configs {
            if !set_appearance_key(&mut next.appearance, key, value) {
                unknown.push(key.clone());
            }
        }
        if !unknown.is_empty() {
            return Err(format!("unsupported config keys: {}", unknown.join(", ")));
        }
        Ok(next)
    }

    pub fn get_key(&self, key: &str) -> Result<Option<Value>, String> {
        let inner = self.inner.lock().unwrap();
        if !inner.applied {
            return Err(ERR_NO_CONFIG_STATE.to_string());
        }
        let (value, known) = get_appearance_key(&inner.last.appearance, key);
        if !known {
            return Err(format!("unsupported config key: {key}"));
        }
        Ok(value)
    }

    pub fn apply_keybinds(&self, payload: BatchKeybindsPayload) -> Result<ConfigUniversal, String> {
        let next = self.plan_apply_keybinds(payload)?;
        self.commit(next.clone());
        Ok(next)
    }

    pub fn plan_apply_keybinds(
        &self,
        payload: BatchKeybindsPayload,
    ) -> Result<ConfigUniversal, String> {
        let inner = self.inner.lock().unwrap();
        if !inner.applied {
            return Err(ERR_NO_CONFIG_STATE.to_string());
        }
        let mut next = inner.last.clone();
        apply_keybinds_payload(&mut next.keybinds, &payload);
        Ok(next)
    }
}

fn keybind_combo_matches(kb: &Keybind, mods: &str, key: &str) -> bool {
    kb.key == key && kb.modifiers.join(" ") == mods
}

fn apply_keybinds_payload(cfg: &mut ConfigKeybinds, payload: &BatchKeybindsPayload) {
    for unbind in &payload.unbinds {
        let mods = unbind.modifiers.join(" ");
        if let Some(ambxst) = &mut cfg.ambxst {
            if let Some(system) = &mut ambxst.system {
                system.retain(|_, kb| !keybind_combo_matches(kb, &mods, &unbind.key));
            }
            ambxst
                .binds
                .retain(|_, kb| !keybind_combo_matches(kb, &mods, &unbind.key));
        }
        if let Some(custom) = &mut cfg.custom {
            custom.retain(|kb| !keybind_combo_matches(kb, &mods, &unbind.key));
        }
    }
    for bind in &payload.binds {
        let mods = bind.modifiers.join(" ");
        let custom = cfg.custom.get_or_insert_with(Vec::new);
        let mut replaced = false;
        for existing in custom.iter_mut() {
            if keybind_combo_matches(existing, &mods, &bind.key) {
                *existing = bind.clone();
                replaced = true;
                break;
            }
        }
        if !replaced {
            custom.push(bind.clone());
        }
    }
}

/// Collects modifier-alone commands from a config payload. Only used on
/// niri, which cannot express "released alone" natively.
pub fn keymon_binds_from_payload(payload: &ConfigUniversal) -> HashMap<String, String> {
    let mut binds: HashMap<String, String> = HashMap::new();
    let mut add = |kb: &Keybind| {
        let group = modifier_self_group(kb);
        if !group.is_empty() {
            binds.insert(group.to_string(), kb.argument.clone());
        }
    };
    if let Some(ambxst) = &payload.keybinds.ambxst {
        if let Some(system) = &ambxst.system {
            for kb in system.values() {
                add(kb);
            }
        }
        for kb in ambxst.binds.values() {
            add(kb);
        }
    }
    if let Some(custom) = &payload.keybinds.custom {
        for kb in custom {
            add(kb);
        }
    }
    binds
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{AmbxstKeybinds, ConfigAppearance, Gaps, KeybindTarget};
    use std::collections::BTreeMap as Map;

    fn seeded() -> ConfigState {
        let state = ConfigState::new();
        let mut system = BTreeMap::new();
        system.insert(
            "terminal".to_string(),
            Keybind {
                modifiers: vec!["SUPER".into()],
                key: "Return".into(),
                dispatcher: "exec".into(),
                argument: "foot".into(),
                enabled: true,
                ..Default::default()
            },
        );
        state.seed(ConfigUniversal {
            appearance: ConfigAppearance {
                gaps: Some(Gaps {
                    inner: Some(8),
                    outer: None,
                }),
                ..Default::default()
            },
            keybinds: ConfigKeybinds {
                ambxst: Some(AmbxstKeybinds {
                    system: Some(system),
                    binds: BTreeMap::new(),
                }),
                custom: Some(vec![Keybind {
                    modifiers: vec!["SUPER".into()],
                    key: "T".into(),
                    dispatcher: "exec".into(),
                    argument: "foot".into(),
                    enabled: true,
                    ..Default::default()
                }]),
            },
            ..Default::default()
        });
        state
    }

    fn gaps_inner(state: &ConfigState) -> i64 {
        match state.get_key("gaps.inner").unwrap() {
            Some(Value::Number(n)) => n.as_i64().unwrap(),
            other => panic!("unexpected gaps.inner: {other:?}"),
        }
    }

    #[test]
    fn not_applied_errors() {
        let state = ConfigState::new();
        assert!(!state.has());
        assert!(state.set_key("gaps.inner", &serde_json::json!(4)).is_err());
        assert!(state.get_key("gaps.inner").is_err());
        assert!(
            state
                .apply_keybinds(BatchKeybindsPayload::default())
                .is_err()
        );
    }

    #[test]
    fn set_and_get_key() {
        let state = seeded();
        let payload = state
            .set_key("gaps.inner", &serde_json::json!(12.0))
            .unwrap();
        assert_eq!(payload.appearance.gaps.unwrap().inner, Some(12));
        assert_eq!(
            state.get_key("gaps.inner").unwrap(),
            Some(serde_json::json!(12))
        );
    }

    #[test]
    fn set_key_coercion() {
        let state = seeded();
        for (key, value) in [
            ("gaps.inner", serde_json::json!("16")),
            ("border.width", serde_json::json!(2)),
            ("border.active_color", serde_json::json!("rgb(87abf8)")),
            ("opacity.active", serde_json::json!(0.9)),
            ("blur.enabled", serde_json::json!(true)),
            ("blur.size", serde_json::json!(10)),
        ] {
            state
                .set_key(key, &value)
                .unwrap_or_else(|e| panic!("{key}: {e}"));
        }
        assert_eq!(
            state.get_key("border.active_color").unwrap(),
            Some(serde_json::json!("rgb(87abf8)"))
        );
        assert_eq!(
            state.get_key("blur.size").unwrap(),
            Some(serde_json::json!(10))
        );
    }

    #[test]
    fn set_keys_atomic() {
        let state = seeded();
        let mut configs = Map::new();
        configs.insert("gaps.inner".into(), serde_json::json!(20));
        configs.insert("made.up".into(), serde_json::json!(1));
        assert!(state.set_keys(&configs).is_err());
        assert_eq!(gaps_inner(&state), 8);
    }

    #[test]
    fn unknown_key_errors() {
        let state = seeded();
        assert!(state.set_key("nope", &serde_json::json!(1)).is_err());
        assert!(state.get_key("nope").is_err());
    }

    #[test]
    fn plan_does_not_commit_until_commit() {
        let state = seeded();
        let before = gaps_inner(&state);
        let planned = state
            .plan_set_key("gaps.inner", &serde_json::json!(99))
            .unwrap();
        assert_eq!(gaps_inner(&state), before);
        state.commit(planned);
        assert_eq!(gaps_inner(&state), 99);
    }

    #[test]
    fn apply_keybinds_upserts_and_unbinds() {
        let state = seeded();
        let payload = state
            .apply_keybinds(BatchKeybindsPayload {
                binds: vec![
                    Keybind {
                        modifiers: vec!["SUPER".into()],
                        key: "T".into(),
                        dispatcher: "exec".into(),
                        argument: "kitty".into(),
                        enabled: true,
                        ..Default::default()
                    },
                    Keybind {
                        modifiers: vec!["SUPER".into(), "SHIFT".into()],
                        key: "E".into(),
                        dispatcher: "exec".into(),
                        argument: "notify-send hi".into(),
                        enabled: true,
                        ..Default::default()
                    },
                ],
                unbinds: vec![KeybindTarget {
                    modifiers: vec!["SUPER".into()],
                    key: "Return".into(),
                }],
            })
            .unwrap();
        let ambxst = payload.keybinds.ambxst.unwrap();
        assert!(!ambxst.system.unwrap().contains_key("terminal"));
        let custom = payload.keybinds.custom.unwrap();
        let t = custom.iter().find(|kb| kb.key == "T").unwrap();
        assert_eq!(t.argument, "kitty");
        assert!(custom.iter().any(|kb| kb.key == "E"));
        // Cached state reflects the merge.
        let cached = state.current().unwrap();
        assert_eq!(cached.keybinds.custom.unwrap().len(), custom.len());
    }

    #[test]
    fn keymon_binds_cases() {
        let kb =
            |key: &str, mods: &[&str], dispatcher: &str, argument: &str, enabled: bool| Keybind {
                key: key.to_string(),
                modifiers: mods.iter().map(|s| s.to_string()).collect(),
                dispatcher: dispatcher.to_string(),
                argument: argument.to_string(),
                enabled,
                ..Default::default()
            };
        let mut system = BTreeMap::new();
        system.insert(
            "launcher".into(),
            kb("Super_L", &["SUPER"], "exec", "ambxst run launcher", true),
        );
        let payload = ConfigUniversal {
            keybinds: ConfigKeybinds {
                ambxst: Some(AmbxstKeybinds {
                    system: Some(system),
                    binds: BTreeMap::new(),
                }),
                custom: Some(vec![
                    kb("Super_R", &["SUPER"], "exec", "other", true),
                    kb("Super_L", &["SUPER", "SHIFT"], "exec", "combo", true),
                    kb("Alt_L", &["ALT"], "killactive", "x", true),
                    kb("Super_L", &["SUPER"], "exec", "disabled", false),
                    kb("T", &["SUPER"], "exec", "foot", true),
                ]),
            },
            ..Default::default()
        };
        let binds = keymon_binds_from_payload(&payload);
        assert_eq!(binds.get("SUPER"), Some(&"other".to_string()));
        assert!(!binds.contains_key("ALT"));
        assert_eq!(binds.len(), 1);
    }
}
