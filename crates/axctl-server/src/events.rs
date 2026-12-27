use axctl_ipc::{Event, EventType};
use axctl_protocol::raw_value;
use serde_json::{Map, Value};

/// Builds canonical broadcast params for a compositor event from its
/// typed fields. Keys are stable across backends. Returns `None` when
/// no field applies (Go returns a nil map, omitted on the wire).
pub fn event_wire_params(event: &Event) -> Option<Map<String, Value>> {
    let mut params = Map::new();
    let window_id = event.resolved_window_id();
    if !window_id.is_empty() {
        params.insert("window_id".into(), Value::String(window_id.to_string()));
    }
    let title = event.resolved_title();
    if !title.is_empty() {
        params.insert("title".into(), Value::String(title.to_string()));
    }
    let app_id = event.resolved_app_id();
    if !app_id.is_empty() {
        params.insert("app_id".into(), Value::String(app_id.to_string()));
    }
    let workspace_id = event.resolved_workspace_id();
    if !workspace_id.is_empty() {
        params.insert(
            "workspace_id".into(),
            Value::String(workspace_id.to_string()),
        );
    }
    if !event.workspace_name.is_empty() {
        params.insert(
            "workspace_name".into(),
            Value::String(event.workspace_name.clone()),
        );
    }
    let monitor_id = event.resolved_monitor_id();
    if !monitor_id.is_empty() {
        params.insert("monitor_id".into(), Value::String(monitor_id.to_string()));
    }
    if let Some(floating) = event.floating {
        params.insert("floating".into(), Value::Bool(floating));
    }
    if let Some(fullscreen) = event.fullscreen {
        params.insert("fullscreen".into(), Value::Bool(fullscreen));
    }
    if let Some(urgent) = event.urgent {
        params.insert("urgent".into(), Value::Bool(urgent));
    }
    if let Some(focused) = event.focused {
        params.insert("focused".into(), Value::Bool(focused));
    }
    if let Some(failed) = event.failed {
        params.insert("failed".into(), Value::Bool(failed));
    }
    if !event.action.is_empty() {
        params.insert("action".into(), Value::String(event.action.clone()));
    }
    if !event.active_window_id.is_empty() {
        params.insert(
            "active_window_id".into(),
            Value::String(event.active_window_id.clone()),
        );
    }
    if let Some(open) = event.overview_open {
        params.insert("is_open".into(), Value::Bool(open));
    }
    if !event.monitors.is_empty() {
        params.insert("monitors".into(), Value::from(event.monitors.clone()));
    }
    if !event.active_monitor.is_empty() {
        params.insert("active".into(), Value::String(event.active_monitor.clone()));
    }
    if !event.workspaces.is_empty() {
        params.insert(
            "workspaces".into(),
            serde_json::to_value(&event.workspaces).ok()?,
        );
    }
    if params.is_empty() {
        None
    } else {
        Some(params)
    }
}

impl crate::server::Server {
    pub(crate) fn handle_compositor_event(&self, event: Event) {
        let wire = event_wire_params(&event);
        match event.event_type {
            EventType::WindowCreated => {
                self.init_cache();
                if let Some(window) = &event.window {
                    self.hub()
                        .broadcast_raw_params("Event.WindowCreated", Some(&raw_value(window)));
                }
            }
            EventType::WindowClosed => {
                let id = event.resolved_window_id().to_string();
                if !id.is_empty() {
                    self.cache().remove_window(&id);
                    self.hub()
                        .broadcast("Event.WindowClosed", wire.map(Value::Object));
                }
            }
            EventType::WindowFocused => {
                let id = event.resolved_window_id().to_string();
                if !id.is_empty() {
                    self.cache().mark_window_focused(&id);
                }
                if let Some(window) = &event.window {
                    if !window.id.is_empty()
                        && !self.cache().get_windows().iter().any(|w| w.id == window.id)
                    {
                        self.cache().add_window(window.clone());
                    }
                }
                self.hub()
                    .broadcast("Event.WindowFocused", wire.map(Value::Object));
            }
            EventType::WindowTitleChanged => {
                let id = event.resolved_window_id().to_string();
                let title = event.resolved_title().to_string();
                if !id.is_empty() && !title.is_empty() {
                    self.cache().update_window_title(&id, &title);
                }
                if let Some(window) = &event.window {
                    if !window.id.is_empty()
                        && !self.cache().get_windows().iter().any(|w| w.id == window.id)
                    {
                        self.cache().add_window(window.clone());
                    }
                }
                self.hub()
                    .broadcast("Event.WindowTitleChanged", wire.map(Value::Object));
            }
            EventType::WorkspaceChanged => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.WorkspaceChanged", wire.map(Value::Object));
            }
            EventType::WindowMoved => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.WindowMoved", wire.map(Value::Object));
            }
            EventType::MonitorChanged => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.MonitorChanged", wire.map(Value::Object));
            }
            EventType::ConfigReloaded => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.ConfigReloaded", wire.map(Value::Object));
            }
            EventType::FullscreenChanged => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.FullscreenChanged", wire.map(Value::Object));
            }
            EventType::FocusedMonitorChanged => {
                self.init_cache();
                self.hub()
                    .broadcast("Event.FocusedMonitorChanged", wire.map(Value::Object));
            }
            EventType::OverviewChanged => {
                if let Some(open) = event.overview_open {
                    self.set_overview_open(Some(open));
                }
                self.hub()
                    .broadcast("Event.OverviewChanged", wire.map(Value::Object));
            }
            EventType::FloatingChanged => {
                let id = event.resolved_window_id().to_string();
                if !id.is_empty() {
                    if let Some(floating) = event.floating {
                        self.cache().update_window_floating(&id, floating);
                        self.hub()
                            .broadcast("Event.FloatingChanged", wire.map(Value::Object));
                        return;
                    }
                }
                self.init_cache();
                self.hub().broadcast("Event.CacheRefreshed", None);
            }
            EventType::WindowGeometryChanged => {
                let id = event.resolved_window_id().to_string();
                if !id.is_empty() {
                    if let Some(window) = &event.window {
                        if self.cache().update_window_geometry(
                            &id,
                            window.x,
                            window.y,
                            window.width,
                            window.height,
                        ) {
                            self.hub().broadcast("Event.CacheRefreshed", None);
                            return;
                        }
                    }
                }
                self.init_cache();
                self.hub().broadcast("Event.CacheRefreshed", None);
            }
            EventType::CacheRefreshed => {
                self.init_cache();
                self.hub().broadcast("Event.CacheRefreshed", None);
            }
        }
    }
}
