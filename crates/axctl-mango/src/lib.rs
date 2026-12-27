//! Mango compositor adapter over the mmsg socket, ported from Go
//! `pkg/ipc/mango`. (The Go `dwlipc` bindings are unused by the
//! adapter and are not ported.)

pub mod client;
pub mod colors;
pub mod generator;
pub mod ops;
pub mod socket;
pub mod types;
pub mod watches;

pub use client::Mango;
pub use generator::{Generator, new_generator};
pub use socket::{ERR_NO_SIGNATURE, session_detected};

use std::sync::Arc;

use axctl_ipc::bundle::{
    BackendDescriptor, CapabilityProvider, ConfigManager, EventSource, LayoutManager,
    MonitorManager, SystemManager, WindowManager, WorkspaceManager,
};
use axctl_ipc::config::{ConfigGenerator, LuaConfigGenerator};
use axctl_ipc::error::{IpcError, Result};
use axctl_ipc::types::{Capabilities, Event as IpcEvent, Layouts, Monitor, Window, Workspace};
use serde_json::Value;

impl WindowManager for Mango {
    fn list_windows(&self) -> Result<Vec<Window>> {
        self.list_windows()
    }
    fn active_window(&self) -> Result<String> {
        self.active_window()
    }
    fn focus_window(&self, id: &str) -> Result<()> {
        self.focus_window(id)
    }
    fn focus_dir(&self, direction: &str) -> Result<()> {
        self.focus_dir(direction)
    }
    fn close_window(&self, id: &str) -> Result<()> {
        self.close_window(id)
    }
    fn move_window(&self, id: &str, direction: &str) -> Result<()> {
        self.move_window(id, direction)
    }
    fn resize_window(&self, id: &str, width: i64, height: i64) -> Result<()> {
        self.resize_window(id, width, height)
    }
    fn toggle_floating(&self, id: &str) -> Result<()> {
        self.toggle_floating(id)
    }
    fn set_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        self.set_fullscreen(id, state)
    }
    fn set_maximized(&self, id: &str, state: bool) -> Result<()> {
        self.set_maximized(id, state)
    }
    fn set_fake_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        self.set_fake_fullscreen(id, state)
    }
    fn pin_window(&self, id: &str, state: bool) -> Result<()> {
        self.pin_window(id, state)
    }
    fn toggle_group(&self, _id: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
    fn group_nav(&self, direction: &str) -> Result<()> {
        self.group_nav(direction)
    }
    fn set_layout_property(&self, id: &str, key: &str, value: &str) -> Result<()> {
        self.set_layout_property(id, key, value)
    }
    fn move_window_pixel(&self, id: &str, x: i64, y: i64) -> Result<()> {
        self.move_window_pixel(id, x, y)
    }
}

impl WorkspaceManager for Mango {
    fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        self.list_workspaces()
    }
    fn active_workspace(&self) -> Result<Option<Workspace>> {
        self.active_workspace()
    }
    fn switch_workspace(&self, id: &str) -> Result<()> {
        self.switch_workspace(id)
    }
    fn move_to_workspace(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.move_to_workspace(window_id, workspace_id)
    }
    fn move_to_workspace_silent(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.move_to_workspace_silent(window_id, workspace_id)
    }
    fn toggle_special_workspace(&self, name: &str) -> Result<()> {
        self.toggle_special_workspace(name)
    }
    fn toggle_overview(&self) -> Result<()> {
        self.toggle_overview()
    }
}

impl MonitorManager for Mango {
    fn list_monitors(&self) -> Result<Vec<Monitor>> {
        self.list_monitors()
    }
    fn focus_monitor(&self, id: &str) -> Result<()> {
        self.focus_monitor(id)
    }
    fn move_to_monitor(&self, window_id: &str, monitor_id: &str) -> Result<()> {
        self.move_to_monitor(window_id, monitor_id)
    }
    fn set_dpms(&self, monitor_id: &str, on: bool) -> Result<()> {
        self.set_dpms(monitor_id, on)
    }
}

impl LayoutManager for Mango {
    fn set_layout(&self, name: &str) -> Result<()> {
        self.set_layout(name)
    }
    fn list_layouts(&self) -> Result<Layouts> {
        self.list_layouts()
    }
}

impl ConfigManager for Mango {
    fn get_config(&self, _key: &str) -> Result<Value> {
        Err(IpcError::NotSupported)
    }
    fn set_config(&self, key: &str, value: &Value) -> Result<()> {
        self.set_config(key, value)
    }
    fn batch_config(&self, configs: &Value) -> Result<()> {
        let Some(obj) = configs.as_object() else {
            return Err(IpcError::Message("invalid config batch".to_string()));
        };
        for (k, v) in obj {
            self.set_config(k, v)?;
        }
        Ok(())
    }
    fn batch_keybinds(&self, _json_payload: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
    fn raw_batch(&self, _command: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
    fn reload_config(&self) -> Result<()> {
        self.reload_config()
    }
    fn get_animations(&self) -> Result<Value> {
        Err(IpcError::NotSupported)
    }
    fn bind_key(&self, _mods: &str, _key: &str, _command: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
    fn unbind_key(&self, _mods: &str, _key: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }
}

impl SystemManager for Mango {
    fn execute(&self, command: &str) -> Result<()> {
        self.execute(command)
    }
    fn exit(&self) -> Result<()> {
        self.exit()
    }
    fn get_cursor_position(&self) -> Result<(i64, i64)> {
        self.get_cursor_position()
    }
    fn switch_keyboard_layout(&self, action: &str) -> Result<()> {
        self.switch_keyboard_layout(action)
    }
    fn set_keyboard_layouts(&self, layouts: &str, variants: &str) -> Result<()> {
        self.set_keyboard_layouts(layouts, variants)
    }
}

impl EventSource for Mango {
    fn subscribe(&self) -> Result<std::sync::mpsc::Receiver<IpcEvent>> {
        self.subscribe().map_err(|e| {
            if e.contains("connection closed") {
                IpcError::Message(e)
            } else {
                IpcError::Message(format!("subscribe: {e}"))
            }
        })
    }
}

impl CapabilityProvider for Mango {
    fn get_capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            blur: true,
            shadows: true,
            animations: true,
            rounded_corners: true,
            windows_supported: true,
            workspaces_supported: true,
            layout_introspection: true,
            layout_set_supported: true,
            blind_state_toggles: false,
            live_config_get: false,
        })
    }
}

impl BackendDescriptor for Mango {
    fn backend_name(&self) -> String {
        "mango".to_string()
    }
    fn config_generators(
        &self,
    ) -> (
        Option<Arc<dyn ConfigGenerator>>,
        Option<Arc<dyn LuaConfigGenerator>>,
    ) {
        (Some(Arc::new(Generator {})), None)
    }
}

impl Mango {
    pub fn bundle(self: Arc<Self>) -> axctl_ipc::Bundle {
        axctl_ipc::BundleBuilder::default()
            .windows(self.clone())
            .workspaces(self.clone())
            .monitors(self.clone())
            .layouts(self.clone())
            .configs(self.clone())
            .system(self.clone())
            .events(self.clone())
            .capabilities(self.clone())
            .descriptor(self.clone())
            .build()
    }

    pub fn headless() -> Self {
        Self::headless_with_socket(String::new())
    }

    pub fn headless_with_socket(socket_path: String) -> Self {
        Self {
            socket_path,
            state: Arc::new(std::sync::Mutex::new(crate::client::MangoState {
                closed: false,
                subscribed: false,
                watch: None,
            })),
        }
    }
}

impl Default for Mango {
    fn default() -> Self {
        Self::headless()
    }
}
