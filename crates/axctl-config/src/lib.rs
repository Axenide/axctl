//! TOML config loading/merging, output paths, generated-config
//! rendering orchestration, and the Plan→Commit cached config state.
//! Depends only on `axctl-ipc` from the workspace; concrete compositor
//! adapters are injected through `Bundle` and the renderer registry.

pub mod apply;
pub mod handler;
pub mod loader;
pub mod paths;
pub mod state;
pub mod types;
pub mod watcher;

pub use apply::{RendererRegistry, apply_config, apply_config_with_renderers};
pub use handler::ConfigHandler;
pub use loader::{default_config_path, load_config, resolve_include_paths};
pub use paths::{
    ConfigPaths, default_output_path, paths_for_compositor, paths_for_compositor_with_target,
    resolve_target_path,
};
pub use state::{ConfigState, keymon_binds_from_payload};
pub use types::{
    AudioConfig, BluetoothConfig, ClipboardConfig, ExecList, GeneralConfig, InputConfig,
    KeyboardConfig, NetworkConfig, StartupConfig, TargetConfig, TomlConfig,
};
pub use watcher::{ConfigCallback, ConfigWatcher};
