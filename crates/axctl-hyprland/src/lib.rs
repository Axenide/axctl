//! Hyprland adapter: `.socket.sock` command dispatch, `.socket2.sock`
//! event stream with geometry polling, and hyprlang/Lua config
//! generators. Depends only on `axctl-ipc` plus generated-protocol-free
//! plain Unix sockets.

use std::sync::Mutex;

use axctl_ipc::{BackendDescriptor, Bundle, ConfigGenerator, IpcError, LuaConfigGenerator};

pub mod config;
pub mod generator;
pub mod generator_lua;
pub mod monitors;
pub mod subscribe;
pub mod system;
pub mod transport;
pub mod windows;
pub mod workspaces;

#[derive(Default)]
pub(crate) struct VersionCache {
    known: bool,
    use_lua_dispatch: bool,
    address_workspaces: bool,
}

pub struct Hyprland {
    pub(crate) signature: String,
    pub(crate) dispatch_lock: Mutex<()>,
    pub(crate) version: Mutex<VersionCache>,
}

impl Hyprland {
    /// Stateless instance used only for config generation (headless
    /// rendering of the inactive compositor's files).
    pub fn headless() -> Self {
        Self {
            signature: String::new(),
            dispatch_lock: Mutex::new(()),
            version: Mutex::new(VersionCache::default()),
        }
    }

    pub fn new() -> Result<Self, IpcError> {
        let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();
        if signature.is_empty() {
            return Err(IpcError::Message(
                "HYPRLAND_INSTANCE_SIGNATURE not set".to_string(),
            ));
        }
        Ok(Self {
            signature,
            dispatch_lock: Mutex::new(()),
            version: Mutex::new(VersionCache::default()),
        })
    }

    /// Assembles the capability bundle for this adapter instance.
    pub fn bundle(self: &std::sync::Arc<Self>) -> Bundle {
        use axctl_ipc::{
            CapabilityProvider, ConfigManager, EventSource, LayoutManager, MonitorManager,
            SystemManager, WindowManager, WorkspaceManager,
        };
        Bundle::builder()
            .windows(self.clone() as std::sync::Arc<dyn WindowManager>)
            .workspaces(self.clone() as std::sync::Arc<dyn WorkspaceManager>)
            .monitors(self.clone() as std::sync::Arc<dyn MonitorManager>)
            .layouts(self.clone() as std::sync::Arc<dyn LayoutManager>)
            .configs(self.clone() as std::sync::Arc<dyn ConfigManager>)
            .system(self.clone() as std::sync::Arc<dyn SystemManager>)
            .events(self.clone() as std::sync::Arc<dyn EventSource>)
            .capabilities(self.clone() as std::sync::Arc<dyn CapabilityProvider>)
            .descriptor(self.clone() as std::sync::Arc<dyn BackendDescriptor>)
            .build()
    }
}

impl BackendDescriptor for Hyprland {
    fn backend_name(&self) -> String {
        "hyprland".to_string()
    }

    fn config_generators(
        &self,
    ) -> (
        Option<std::sync::Arc<dyn ConfigGenerator>>,
        Option<std::sync::Arc<dyn LuaConfigGenerator>>,
    ) {
        (
            Some(std::sync::Arc::new(generator::Generator)),
            Some(std::sync::Arc::new(generator_lua::LuaGenerator)),
        )
    }
}
