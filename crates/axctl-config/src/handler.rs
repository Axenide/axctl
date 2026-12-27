use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use axctl_ipc::{Bundle, ConfigGenerator, ConfigManager, ConfigUniversal, LuaConfigGenerator};

use crate::paths::{ConfigPaths, default_output_path, paths_for_compositor};

pub const LUA_BANNER: &str = "-- \u{2584}    \u{2584}\u{2584}\u{2584}  \u{2584}\u{2584} \u{2584}\u{2584}  \u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}\u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}    \n--  \u{2580}\u{2584} \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2580}\u{2588}\u{2584}\u{2588}\u{2580} \u{2588}\u{2588}\u{2580}\u{2580}\u{2580}   \u{2588}\u{2588}   \u{2588}\u{2588}    \n-- \u{2584}\u{2580}  \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2588}\u{2588} \u{2588}\u{2588} \u{2580}\u{2588}\u{2588}\u{2588}\u{2588}   \u{2588}\u{2588}   \u{2588}\u{2588}\u{2584}\u{2584}\u{2584} \n";
pub const CONF_BANNER: &str = "# \u{2584}    \u{2584}\u{2584}\u{2584}  \u{2584}\u{2584} \u{2584}\u{2584}  \u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}\u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}    \n#  \u{2580}\u{2584} \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2580}\u{2588}\u{2584}\u{2588}\u{2580} \u{2588}\u{2588}\u{2580}\u{2580}\u{2580}   \u{2588}\u{2588}   \u{2588}\u{2588}    \n# \u{2584}\u{2580}  \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2588}\u{2588} \u{2588}\u{2588} \u{2580}\u{2588}\u{2588}\u{2588}\u{2588}   \u{2588}\u{2588}   \u{2588}\u{2588}\u{2584}\u{2584}\u{2584} \n";
pub const KDL_BANNER: &str = "// \u{2584}    \u{2584}\u{2584}\u{2584}  \u{2584}\u{2584} \u{2584}\u{2584}  \u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}\u{2584}\u{2584}\u{2584}\u{2584} \u{2584}\u{2584}    \n//  \u{2580}\u{2584} \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2580}\u{2588}\u{2584}\u{2588}\u{2580} \u{2588}\u{2588}\u{2580}\u{2580}\u{2580}   \u{2588}\u{2588}   \u{2588}\u{2588}    \n// \u{2584}\u{2580}  \u{2588}\u{2588}\u{2580}\u{2588}\u{2588} \u{2588}\u{2588} \u{2588}\u{2588} \u{2580}\u{2588}\u{2588}\u{2588}\u{2588}   \u{2588}\u{2588}   \u{2588}\u{2588}\u{2584}\u{2584}\u{2584} \n";

/// Banner in the comment syntax of the target config language.
fn banner_for(backend_name: &str) -> &'static str {
    if backend_name == "niri" {
        KDL_BANNER
    } else {
        CONF_BANNER
    }
}

pub(crate) fn write_file_0644(path: &str, content: &str) -> Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    let target = Path::new(path);
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp_name = format!(
        "{file_name}.tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    );
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    let tmp_path = parent.join(&tmp_name);

    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(&tmp_path)
            .map_err(|e| e.to_string())?;
        file.write_all(content.as_bytes())
            .map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp_path, target).map_err(|e| e.to_string())
    })();

    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }

    let dir_to_sync = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    if let Ok(dir) = std::fs::File::open(dir_to_sync) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub(crate) fn ensure_dir(path: &str) -> Result<(), String> {
    let dir = Path::new(path).parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create directory {}: {e}", dir.display()))
}

/// Writes generated compositor config files and reloads the live
/// compositor through its narrow `ConfigManager` port.
pub struct ConfigHandler {
    reloader: Option<Arc<dyn ConfigManager>>,
    generator: Option<Arc<dyn ConfigGenerator>>,
    lua_generator: Option<Arc<dyn LuaConfigGenerator>>,
    paths: ConfigPaths,
    backend_name: String,
}

impl ConfigHandler {
    pub fn new(bundle: &Bundle) -> Self {
        Self::new_with_output(bundle, "", "")
    }

    pub fn new_with_output(bundle: &Bundle, primary_path: &str, alt_path: &str) -> Self {
        let (generator, lua_generator) = bundle.config_generators();
        let backend = bundle.backend_name();
        let mut paths = paths_for_compositor(&backend);
        if !primary_path.is_empty() || !alt_path.is_empty() {
            paths = ConfigPaths::new(primary_path, alt_path);
        }
        Self {
            reloader: bundle.configs.clone(),
            generator,
            lua_generator,
            paths,
            backend_name: bundle.backend_name().to_string(),
        }
    }

    pub fn output_path(&self) -> &str {
        self.paths.primary()
    }

    pub fn apply_config(&self, payload: &ConfigUniversal) -> Result<(), String> {
        let Some(generator) = &self.generator else {
            return Err("ConfigGenerator not supported for this compositor".to_string());
        };
        let exec = payload.exec.clone().unwrap_or_default();
        let exec_once = payload.exec_once.clone().unwrap_or_default();
        let startup = generator.generate_startup(&exec, &exec_once);
        let appearance = generator.generate_appearance(&payload.appearance);
        let binds = generator.generate_keybinds(&payload.keybinds);
        let rules = generator.generate_window_rules(&payload.window_rules);
        let layers = generator.generate_layer_rules(&payload.layer_rules);

        let mut full = String::new();
        full.push_str(banner_for(&self.backend_name));
        full.push_str(&startup);
        if !startup.is_empty() {
            full.push('\n');
        }
        full.push_str(&appearance);
        full.push('\n');
        full.push_str(&binds);
        full.push('\n');
        full.push_str(&rules);
        full.push('\n');
        full.push_str(&layers);

        let config_path = if self.paths.primary().is_empty() {
            default_output_path()
        } else {
            self.paths.primary().to_string()
        };
        ensure_dir(&config_path)?;
        write_file_0644(&config_path, &full)
            .map_err(|e| format!("failed to write config to {config_path}: {e}"))?;
        println!("Config written to: {config_path}");

        if let (Some(lua_gen), alt) = (&self.lua_generator, self.paths.alt()) {
            if !alt.is_empty() {
                let lua_startup = lua_gen.generate_startup_lua(&exec, &exec_once);
                let lua_app = lua_gen.generate_appearance_lua(&payload.appearance);
                let lua_binds = lua_gen.generate_keybinds_lua(&payload.keybinds);
                let lua_rules = lua_gen.generate_window_rules_lua(&payload.window_rules);
                let lua_layers = lua_gen.generate_layer_rules_lua(&payload.layer_rules);

                let mut lua_config = String::new();
                lua_config.push_str(LUA_BANNER);
                if !lua_startup.is_empty() {
                    lua_config.push('\n');
                    lua_config.push_str(&lua_startup);
                }
                lua_config.push('\n');
                lua_config.push_str(&lua_app);
                lua_config.push('\n');
                lua_config.push_str(&lua_binds);
                lua_config.push('\n');
                lua_config.push_str(&lua_rules);
                lua_config.push('\n');
                lua_config.push_str(&lua_layers);

                write_file_0644(alt, &lua_config)
                    .map_err(|e| format!("failed to write Lua config to {alt}: {e}"))?;
                println!("Lua config written to: {alt}");
            }
        }

        println!("Generated Appearance:\n{appearance}");
        println!("Generated Keybinds:\n{binds}");
        println!("Generated Window Rules:\n{rules}");
        println!("Generated Layer Rules:\n{layers}");

        self.load_generated_config(&config_path)
    }

    fn load_generated_config(&self, _path: &str) -> Result<(), String> {
        // Always reload the compositor's current config root; switching
        // the root to the generated file would drop the user's config.
        match &self.reloader {
            None => Ok(()),
            Some(reloader) => reloader.reload_config().map_err(|e| e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{ConfigAppearance, ConfigKeybinds, LayerRule, WindowRule};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeGenerator;
    impl ConfigGenerator for FakeGenerator {
        fn generate_appearance(&self, _c: &ConfigAppearance) -> String {
            "APP".into()
        }
        fn generate_keybinds(&self, _c: &ConfigKeybinds) -> String {
            "BINDS".into()
        }
        fn generate_window_rules(&self, _r: &[WindowRule]) -> String {
            "RULES".into()
        }
        fn generate_layer_rules(&self, _r: &[LayerRule]) -> String {
            "LAYERS".into()
        }
        fn generate_startup(&self, _e: &[String], _o: &[String]) -> String {
            "START".into()
        }
    }
    struct FakeLua;
    impl LuaConfigGenerator for FakeLua {
        fn generate_appearance_lua(&self, _c: &ConfigAppearance) -> String {
            "LAPP".into()
        }
        fn generate_keybinds_lua(&self, _c: &ConfigKeybinds) -> String {
            "LBINDS".into()
        }
        fn generate_window_rules_lua(&self, _r: &[WindowRule]) -> String {
            "LRULES".into()
        }
        fn generate_layer_rules_lua(&self, _r: &[LayerRule]) -> String {
            "LLAYERS".into()
        }
        fn generate_startup_lua(&self, _e: &[String], _o: &[String]) -> String {
            "LSTART".into()
        }
    }

    struct FakeReloader {
        calls: Arc<AtomicUsize>,
    }
    impl ConfigManager for FakeReloader {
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
            self.calls.fetch_add(1, Ordering::SeqCst);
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

    fn temp_dir() -> std::path::PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "axctl-handler-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_conf_and_lua_and_reloads() {
        let dir = temp_dir();
        let primary = dir.join("out.conf").to_string_lossy().into_owned();
        let alt = dir.join("out.lua").to_string_lossy().into_owned();
        let calls = Arc::new(AtomicUsize::new(0));
        let handler = ConfigHandler {
            reloader: Some(Arc::new(FakeReloader {
                calls: calls.clone(),
            })),
            generator: Some(Arc::new(FakeGenerator)),
            lua_generator: Some(Arc::new(FakeLua)),
            paths: ConfigPaths::new(primary.clone(), alt.clone()),
            backend_name: "hyprland".into(),
        };
        handler.apply_config(&ConfigUniversal::default()).unwrap();
        let conf = std::fs::read_to_string(&primary).unwrap();
        assert_eq!(
            conf,
            format!("{CONF_BANNER}START\nAPP\nBINDS\nRULES\nLAYERS")
        );
        let lua = std::fs::read_to_string(&alt).unwrap();
        assert_eq!(
            lua,
            format!("{LUA_BANNER}\nLSTART\nLAPP\nLBINDS\nLRULES\nLLAYERS")
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_generator_errors() {
        let handler = ConfigHandler {
            reloader: None,
            generator: None,
            lua_generator: None,
            paths: ConfigPaths::new("/tmp/x.conf", ""),
            backend_name: "unknown".into(),
        };
        assert_eq!(
            handler
                .apply_config(&ConfigUniversal::default())
                .unwrap_err(),
            "ConfigGenerator not supported for this compositor"
        );
    }

    #[test]
    fn niri_banner_selected() {
        assert!(banner_for("niri").starts_with("// "));
        assert!(banner_for("hyprland").starts_with("# "));
    }

    #[test]
    fn write_file_0644_atomically_replaces_content() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir();
        let target = dir.join("out.conf");
        let path = target.to_string_lossy().into_owned();

        write_file_0644(&path, "first longer content").unwrap();
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "first longer content"
        );

        write_file_0644(&path, "second").unwrap();
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "second");

        let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);

        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.contains(".tmp"), "leftover temp file: {name}");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_via_bundle_descriptor() {
        struct Desc;
        impl axctl_ipc::BackendDescriptor for Desc {
            fn backend_name(&self) -> String {
                "hyprland".into()
            }
            fn config_generators(
                &self,
            ) -> (
                Option<Arc<dyn ConfigGenerator>>,
                Option<Arc<dyn LuaConfigGenerator>>,
            ) {
                (Some(Arc::new(FakeGenerator)), None)
            }
        }
        let dir = temp_dir();
        let primary = dir.join("gen.conf").to_string_lossy().into_owned();
        let bundle = Bundle::builder().descriptor(Arc::new(Desc)).build();
        let handler = ConfigHandler::new_with_output(&bundle, &primary, "");
        assert_eq!(handler.output_path(), primary);
        handler.apply_config(&ConfigUniversal::default()).unwrap();
        assert!(std::fs::read_to_string(&primary).unwrap().contains("APP"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
