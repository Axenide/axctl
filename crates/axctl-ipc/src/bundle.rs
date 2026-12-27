use std::sync::Arc;
use std::sync::mpsc::Receiver;

use serde_json::Value;

use crate::error::Result;
use crate::types::{Capabilities, Event, Layouts, Monitor, Window, Workspace};

/// Window placement and state operations.
pub trait WindowManager: Send + Sync {
    fn list_windows(&self) -> Result<Vec<Window>>;
    fn active_window(&self) -> Result<String>;
    fn focus_window(&self, id: &str) -> Result<()>;
    fn focus_dir(&self, direction: &str) -> Result<()>;
    fn close_window(&self, id: &str) -> Result<()>;
    fn move_window(&self, id: &str, direction: &str) -> Result<()>;
    fn resize_window(&self, id: &str, width: i64, height: i64) -> Result<()>;
    fn toggle_floating(&self, id: &str) -> Result<()>;
    fn set_fullscreen(&self, id: &str, state: bool) -> Result<()>;
    fn set_maximized(&self, id: &str, state: bool) -> Result<()>;
    fn set_fake_fullscreen(&self, id: &str, state: bool) -> Result<()>;
    fn pin_window(&self, id: &str, state: bool) -> Result<()>;
    fn toggle_group(&self, id: &str) -> Result<()>;
    fn group_nav(&self, direction: &str) -> Result<()>;
    fn set_layout_property(&self, id: &str, key: &str, value: &str) -> Result<()>;
    fn move_window_pixel(&self, id: &str, x: i64, y: i64) -> Result<()>;
}

/// Workspace listing and navigation.
pub trait WorkspaceManager: Send + Sync {
    fn list_workspaces(&self) -> Result<Vec<Workspace>>;
    fn active_workspace(&self) -> Result<Option<Workspace>>;
    fn switch_workspace(&self, id: &str) -> Result<()>;
    fn move_to_workspace(&self, window_id: &str, workspace_id: &str) -> Result<()>;
    fn move_to_workspace_silent(&self, window_id: &str, workspace_id: &str) -> Result<()>;
    fn toggle_special_workspace(&self, name: &str) -> Result<()>;
    fn toggle_overview(&self) -> Result<()>;
}

/// Monitor listing and output control.
pub trait MonitorManager: Send + Sync {
    fn list_monitors(&self) -> Result<Vec<Monitor>>;
    fn focus_monitor(&self, id: &str) -> Result<()>;
    fn move_to_monitor(&self, window_id: &str, monitor_id: &str) -> Result<()>;
    fn set_dpms(&self, monitor_id: &str, on: bool) -> Result<()>;
}

/// Compositor layout enumeration and selection.
pub trait LayoutManager: Send + Sync {
    fn set_layout(&self, name: &str) -> Result<()>;
    fn list_layouts(&self) -> Result<Layouts>;
}

/// Live compositor configuration and keybinds. Values are untyped JSON,
/// mirroring Go's `interface{}`.
pub trait ConfigManager: Send + Sync {
    fn get_config(&self, key: &str) -> Result<Value>;
    fn set_config(&self, key: &str, value: &Value) -> Result<()>;
    fn batch_config(&self, configs: &Value) -> Result<()>;
    fn batch_keybinds(&self, json_payload: &str) -> Result<()>;
    fn raw_batch(&self, command: &str) -> Result<()>;
    fn reload_config(&self) -> Result<()>;
    fn get_animations(&self) -> Result<Value>;
    fn bind_key(&self, mods: &str, key: &str, command: &str) -> Result<()>;
    fn unbind_key(&self, mods: &str, key: &str) -> Result<()>;
}

/// Compositor-level actions outside window management.
pub trait SystemManager: Send + Sync {
    fn execute(&self, command: &str) -> Result<()>;
    fn exit(&self) -> Result<()>;
    fn get_cursor_position(&self) -> Result<(i64, i64)>;
    fn switch_keyboard_layout(&self, action: &str) -> Result<()>;
    fn set_keyboard_layouts(&self, layouts: &str, variants: &str) -> Result<()>;
}

/// The compositor event stream. Implementations hand over the receiving
/// end of a channel they feed from their native event loop.
pub trait EventSource: Send + Sync {
    fn subscribe(&self) -> Result<Receiver<Event>>;
}

/// Reports which optional features a compositor supports.
pub trait CapabilityProvider: Send + Sync {
    fn get_capabilities(&self) -> Result<Capabilities>;
}

/// Optional self-description for adapters, so application code never
/// type-switches on concrete backend types.
pub trait BackendDescriptor: Send + Sync {
    fn backend_name(&self) -> String;
    fn config_generators(
        &self,
    ) -> (
        Option<Arc<dyn crate::config::ConfigGenerator>>,
        Option<Arc<dyn crate::config::LuaConfigGenerator>>,
    ) {
        (None, None)
    }
}

/// Capability interfaces of one backend instance. There is deliberately
/// no single "Compositor" trait: consumers depend on the narrow
/// capability they use, and the composition root assembles a `Bundle`.
#[derive(Default, Clone)]
pub struct Bundle {
    pub windows: Option<Arc<dyn WindowManager>>,
    pub workspaces: Option<Arc<dyn WorkspaceManager>>,
    pub monitors: Option<Arc<dyn MonitorManager>>,
    pub layouts: Option<Arc<dyn LayoutManager>>,
    pub configs: Option<Arc<dyn ConfigManager>>,
    pub system: Option<Arc<dyn SystemManager>>,
    pub events: Option<Arc<dyn EventSource>>,
    pub capabilities: Option<Arc<dyn CapabilityProvider>>,
    pub descriptor: Option<Arc<dyn BackendDescriptor>>,
}

impl Bundle {
    /// Whether the bundle carries no capabilities at all. The descriptor
    /// does not count, mirroring the Go implementation.
    pub fn is_zero(&self) -> bool {
        self.windows.is_none()
            && self.workspaces.is_none()
            && self.monitors.is_none()
            && self.layouts.is_none()
            && self.configs.is_none()
            && self.system.is_none()
            && self.events.is_none()
            && self.capabilities.is_none()
    }

    pub fn backend_name(&self) -> String {
        match &self.descriptor {
            Some(descriptor) => {
                let name = descriptor.backend_name();
                if name.is_empty() {
                    "unknown".to_string()
                } else {
                    name
                }
            }
            None => "unknown".to_string(),
        }
    }

    pub fn config_generators(
        &self,
    ) -> (
        Option<Arc<dyn crate::config::ConfigGenerator>>,
        Option<Arc<dyn crate::config::LuaConfigGenerator>>,
    ) {
        match &self.descriptor {
            Some(descriptor) => descriptor.config_generators(),
            None => (None, None),
        }
    }

    pub fn builder() -> BundleBuilder {
        BundleBuilder::default()
    }
}

#[derive(Default)]
pub struct BundleBuilder {
    bundle: Bundle,
}

impl BundleBuilder {
    pub fn windows(mut self, windows: Arc<dyn WindowManager>) -> Self {
        self.bundle.windows = Some(windows);
        self
    }

    pub fn workspaces(mut self, workspaces: Arc<dyn WorkspaceManager>) -> Self {
        self.bundle.workspaces = Some(workspaces);
        self
    }

    pub fn monitors(mut self, monitors: Arc<dyn MonitorManager>) -> Self {
        self.bundle.monitors = Some(monitors);
        self
    }

    pub fn layouts(mut self, layouts: Arc<dyn LayoutManager>) -> Self {
        self.bundle.layouts = Some(layouts);
        self
    }

    pub fn configs(mut self, configs: Arc<dyn ConfigManager>) -> Self {
        self.bundle.configs = Some(configs);
        self
    }

    pub fn system(mut self, system: Arc<dyn SystemManager>) -> Self {
        self.bundle.system = Some(system);
        self
    }

    pub fn events(mut self, events: Arc<dyn EventSource>) -> Self {
        self.bundle.events = Some(events);
        self
    }

    pub fn capabilities(mut self, capabilities: Arc<dyn CapabilityProvider>) -> Self {
        self.bundle.capabilities = Some(capabilities);
        self
    }

    pub fn descriptor(mut self, descriptor: Arc<dyn BackendDescriptor>) -> Self {
        self.bundle.descriptor = Some(descriptor);
        self
    }

    pub fn build(self) -> Bundle {
        self.bundle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Named(&'static str);

    impl BackendDescriptor for Named {
        fn backend_name(&self) -> String {
            self.0.to_string()
        }
    }

    #[test]
    fn zero_bundle_reports_unknown_and_is_zero() {
        let bundle = Bundle::default();
        assert!(bundle.is_zero());
        assert_eq!(bundle.backend_name(), "unknown");
    }

    #[test]
    fn descriptor_alone_is_still_zero() {
        let bundle = Bundle::builder()
            .descriptor(Arc::new(Named("niri")))
            .build();
        assert!(bundle.is_zero());
        assert_eq!(bundle.backend_name(), "niri");
    }

    #[test]
    fn empty_descriptor_name_falls_back_to_unknown() {
        let bundle = Bundle::builder().descriptor(Arc::new(Named(""))).build();
        assert_eq!(bundle.backend_name(), "unknown");
    }
}
