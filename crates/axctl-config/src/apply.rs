use std::collections::HashMap;
use std::sync::Arc;

use axctl_ipc::{BackendDescriptor, Bundle, ConfigGenerator, ConfigUniversal};

use crate::handler::{ConfigHandler, ensure_dir, write_file_0644};
use crate::paths::{paths_for_compositor_with_target, resolve_target_path};
use crate::types::{KeyboardConfig, TomlConfig};

/// Maps backend names to descriptors for the headless rendering pass.
/// The composition root builds it from adapter instances; this crate
/// never imports a concrete adapter.
pub type RendererRegistry = HashMap<String, Arc<dyn BackendDescriptor>>;

/// Generates the static configuration files for every compositor whose
/// `[target]` is declared. The active compositor is written through its
/// live handler so it can reload; inactive ones render headlessly.
pub fn apply_config(cfg: &TomlConfig, bundle: &Bundle, config_dir: &str) -> Result<(), String> {
    apply_config_with_renderers(cfg, bundle, config_dir, &RendererRegistry::new())
}

pub fn apply_config_with_renderers(
    cfg: &TomlConfig,
    bundle: &Bundle,
    config_dir: &str,
    renderers: &RendererRegistry,
) -> Result<(), String> {
    println!("[axctl-config] Generating static config file");
    let ipc_cfg = cfg.to_ipc_config();

    let (hyprland_target, niri_target, mango_target) = match &cfg.target {
        Some(target) => (
            target.hyprland.clone(),
            target.niri.clone(),
            target.mango.clone(),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let backend_name = bundle.backend_name();
    let paths = paths_for_compositor_with_target(
        &backend_name,
        &hyprland_target,
        &niri_target,
        &mango_target,
        config_dir,
    );
    let handler = ConfigHandler::new_with_output(bundle, paths.primary(), paths.alt());
    handler
        .apply_config(&ipc_cfg)
        .map_err(|e| format!("failed to apply config: {e}"))?;

    if let Some(input) = &cfg.input {
        apply_keyboard_config(bundle, input.keyboard.as_ref())
            .map_err(|e| format!("failed to apply keyboard config: {e}"))?;
    }

    let active_name = backend_name.clone();
    if active_name != "hyprland" && !hyprland_target.is_empty() {
        let desc = renderers
            .get("hyprland")
            .ok_or_else(|| "no renderer registered for hyprland".to_string())?;
        let resolved = resolve_target_path(&hyprland_target, config_dir);
        let split = crate::paths::split_hyprland_path(&resolved);
        let (primary, alt) = (split.primary().to_string(), split.alt().to_string());
        let (generator, lua_gen) = desc.config_generators();
        let generator =
            generator.ok_or_else(|| "no renderer registered for hyprland".to_string())?;
        write_config(&generator, &primary, &ipc_cfg)?;
        if let Some(lua_gen) = lua_gen {
            let mut lua = String::new();
            let lua_startup = lua_gen.generate_startup_lua(
                ipc_cfg.exec.as_deref().unwrap_or(&[]),
                ipc_cfg.exec_once.as_deref().unwrap_or(&[]),
            );
            if !lua_startup.is_empty() {
                lua.push_str(&lua_startup);
                lua.push('\n');
            }
            lua.push_str(&lua_gen.generate_appearance_lua(&ipc_cfg.appearance));
            lua.push('\n');
            lua.push_str(&lua_gen.generate_keybinds_lua(&ipc_cfg.keybinds));
            lua.push('\n');
            lua.push_str(&lua_gen.generate_window_rules_lua(&ipc_cfg.window_rules));
            lua.push('\n');
            lua.push_str(&lua_gen.generate_layer_rules_lua(&ipc_cfg.layer_rules));
            write_file_0644(&alt, &lua)
                .map_err(|e| format!("failed to write Lua config to {alt}: {e}"))?;
            println!("Lua config written to: {alt}");
        }
    }
    for (name, target) in [("niri", &niri_target), ("mango", &mango_target)] {
        if active_name == name || target.is_empty() {
            continue;
        }
        let desc = renderers
            .get(name)
            .ok_or_else(|| format!("no renderer registered for {name}"))?;
        let (generator, _) = desc.config_generators();
        let generator = generator.ok_or_else(|| format!("no renderer registered for {name}"))?;
        let path = resolve_target_path(target, config_dir);
        write_config(&generator, &path, &ipc_cfg)?;
    }
    Ok(())
}

fn apply_keyboard_config(bundle: &Bundle, keyboard: Option<&KeyboardConfig>) -> Result<(), String> {
    let Some(keyboard) = keyboard else {
        return Ok(());
    };
    let Some(system) = &bundle.system else {
        return Ok(());
    };
    let layouts = keyboard.layouts.trim();
    if layouts.is_empty() {
        return Ok(());
    }
    system
        .set_keyboard_layouts(layouts, keyboard.variants.trim())
        .map_err(|e| e.to_string())
}

/// Renders with the given generator and writes to `path` without
/// reloading (the inactive compositors are not running).
fn write_config(
    generator: &Arc<dyn ConfigGenerator>,
    path: &str,
    payload: &ConfigUniversal,
) -> Result<(), String> {
    ensure_dir(path)?;
    let mut out = String::new();
    let exec = payload.exec.clone().unwrap_or_default();
    let exec_once = payload.exec_once.clone().unwrap_or_default();
    let startup = generator.generate_startup(&exec, &exec_once);
    if !startup.is_empty() {
        out.push_str(&startup);
        out.push('\n');
    }
    out.push_str(&generator.generate_appearance(&payload.appearance));
    out.push('\n');
    out.push_str(&generator.generate_keybinds(&payload.keybinds));
    out.push('\n');
    out.push_str(&generator.generate_window_rules(&payload.window_rules));
    out.push('\n');
    out.push_str(&generator.generate_layer_rules(&payload.layer_rules));
    write_file_0644(path, &out).map_err(|e| format!("failed to write config to {path}: {e}"))?;
    println!("Config written to: {path}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{ConfigAppearance, ConfigKeybinds, LayerRule, LuaConfigGenerator, WindowRule};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeGen(&'static str);
    impl ConfigGenerator for FakeGen {
        fn generate_appearance(&self, _c: &ConfigAppearance) -> String {
            format!("{}-APP", self.0)
        }
        fn generate_keybinds(&self, _c: &ConfigKeybinds) -> String {
            "K".into()
        }
        fn generate_window_rules(&self, _r: &[WindowRule]) -> String {
            "R".into()
        }
        fn generate_layer_rules(&self, _r: &[LayerRule]) -> String {
            "L".into()
        }
        fn generate_startup(&self, _e: &[String], _o: &[String]) -> String {
            String::new()
        }
    }
    impl LuaConfigGenerator for FakeGen {
        fn generate_appearance_lua(&self, _c: &ConfigAppearance) -> String {
            "LA".into()
        }
        fn generate_keybinds_lua(&self, _c: &ConfigKeybinds) -> String {
            "LK".into()
        }
        fn generate_window_rules_lua(&self, _r: &[WindowRule]) -> String {
            "LR".into()
        }
        fn generate_layer_rules_lua(&self, _r: &[LayerRule]) -> String {
            "LL".into()
        }
        fn generate_startup_lua(&self, _e: &[String], _o: &[String]) -> String {
            String::new()
        }
    }

    struct Desc(&'static str, &'static str);
    impl BackendDescriptor for Desc {
        fn backend_name(&self) -> String {
            self.0.into()
        }
        fn config_generators(
            &self,
        ) -> (
            Option<Arc<dyn ConfigGenerator>>,
            Option<Arc<dyn LuaConfigGenerator>>,
        ) {
            let generator: Arc<dyn ConfigGenerator> = Arc::new(FakeGen(self.1));
            let lua: Arc<dyn LuaConfigGenerator> = Arc::new(FakeGen(self.1));
            (Some(generator), Some(lua))
        }
    }

    struct FakeConfigs {
        reloads: Arc<AtomicUsize>,
    }
    impl axctl_ipc::ConfigManager for FakeConfigs {
        fn get_config(&self, _k: &str) -> axctl_ipc::Result<serde_json::Value> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn set_config(&self, _k: &str, _v: &serde_json::Value) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn batch_config(&self, _c: &serde_json::Value) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn batch_keybinds(&self, _p: &str) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn raw_batch(&self, _c: &str) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn reload_config(&self) -> axctl_ipc::Result<()> {
            self.reloads.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn get_animations(&self) -> axctl_ipc::Result<serde_json::Value> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn bind_key(&self, _m: &str, _k: &str, _c: &str) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
        fn unbind_key(&self, _m: &str, _k: &str) -> axctl_ipc::Result<()> {
            Err(axctl_ipc::IpcError::NotSupported)
        }
    }

    #[test]
    fn headless_render_for_inactive_hyprland() {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "axctl-apply-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let reloads = Arc::new(AtomicUsize::new(0));
        let bundle = Bundle::builder()
            .descriptor(Arc::new(Desc("niri", "N")))
            .configs(Arc::new(FakeConfigs {
                reloads: reloads.clone(),
            }))
            .build();
        let mut renderers = RendererRegistry::new();
        renderers.insert("hyprland".into(), Arc::new(Desc("hyprland", "H")));

        let mut cfg = TomlConfig::default();
        cfg.target = Some(crate::types::TargetConfig {
            hyprland: dir.join("hypr.lua").to_string_lossy().into_owned(),
            niri: dir.join("active.kdl").to_string_lossy().into_owned(),
            ..Default::default()
        });
        let config_dir = dir.to_string_lossy().into_owned();
        apply_config_with_renderers(&cfg, &bundle, &config_dir, &renderers).unwrap();
        assert!(dir.join("active.kdl").exists());
        let conf = std::fs::read_to_string(dir.join("hypr.conf")).unwrap();
        assert!(conf.contains("H-APP"), "{conf}");
        let lua = std::fs::read_to_string(dir.join("hypr.lua")).unwrap();
        assert!(lua.contains("LA"), "{lua}");
        assert_eq!(reloads.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_renderer_errors() {
        let bundle = Bundle::builder()
            .descriptor(Arc::new(Desc("niri", "N")))
            .build();
        let dir = std::env::temp_dir().join(format!("axctl-apply-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut cfg = TomlConfig::default();
        cfg.target = Some(crate::types::TargetConfig {
            mango: dir.join("mango.conf").to_string_lossy().into_owned(),
            niri: dir.join("active.kdl").to_string_lossy().into_owned(),
            ..Default::default()
        });
        let err = apply_config_with_renderers(
            &cfg,
            &bundle,
            &dir.to_string_lossy(),
            &RendererRegistry::new(),
        )
        .unwrap_err();
        assert!(!dir.join("mango.conf").exists());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(err.contains("no renderer registered for mango"), "{err}");
    }
}
