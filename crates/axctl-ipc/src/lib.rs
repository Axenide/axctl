//! Compositor domain model (`types`), state cache (`cache`), error type
//! (`error`) and the narrow capability ports a backend implements
//! (`bundle`). Adapters for Hyprland, niri and Mango live in their own
//! crates and depend only on this crate.

pub mod bundle;
pub mod cache;
pub mod config;
pub mod error;
pub mod types;

pub use bundle::{
    BackendDescriptor, Bundle, BundleBuilder, CapabilityProvider, ConfigManager, EventSource,
    LayoutManager, MonitorManager, SystemManager, WindowManager, WorkspaceManager,
};
pub use cache::StateCache;
pub use config::{
    AmbxstKeybinds, Animations, BatchKeybindsPayload, Blur, Border, ConfigAppearance,
    ConfigGenerator, ConfigKeybinds, ConfigUniversal, Gaps, Keybind, KeybindTarget, LayerRule,
    LuaConfigGenerator, Opacity, Shadow, WindowRule, get_appearance_key, modifier_self_group,
    modifier_self_group_from_parts, set_appearance_key,
};
pub use error::{IpcError, Result};
pub use types::{
    Capabilities, Event, EventType, Layout, LayoutSource, Layouts, Monitor, Window, Workspace,
    logical_size_from_physical,
};
