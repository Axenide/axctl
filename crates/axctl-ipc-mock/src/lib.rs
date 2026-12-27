//! In-memory compositor double with call tracking, error injection and
//! event emission, mirroring `pkg/ipc/mock`. Depends only on
//! `axctl-ipc`, like the Go original.

use std::sync::{Arc, Mutex, mpsc};

use axctl_ipc::{
    BackendDescriptor, Bundle, Capabilities, ConfigManager, Event, EventSource, IpcError, Layout,
    LayoutManager, LayoutSource, Layouts, Monitor, MonitorManager, Result, SystemManager, Window,
    WindowManager, Workspace, WorkspaceManager,
};
use serde_json::Value;

#[derive(Default)]
struct Calls {
    list_windows: usize,
    focus_window: Vec<String>,
    close_window: Vec<String>,
    list_workspaces: usize,
    switch_workspace: Vec<String>,
    subscribe: usize,
    reload_config: usize,
    load_config: Vec<String>,
    list_layouts: usize,
    toggle_overview: usize,
}

#[derive(Default)]
struct Inner {
    windows: Vec<Window>,
    workspaces: Vec<Workspace>,
    monitors: Vec<Monitor>,
    layouts: Option<Vec<Layout>>,
    list_windows_err: Option<IpcError>,
    focus_window_err: Option<IpcError>,
    close_window_err: Option<IpcError>,
    list_workspaces_err: Option<IpcError>,
    switch_workspace_err: Option<IpcError>,
    subscribe_err: Option<IpcError>,
    reload_config_err: Option<IpcError>,
    load_config_err: Option<IpcError>,
    list_layouts_err: Option<IpcError>,
    calls: Calls,
    event_sender: Option<mpsc::Sender<Event>>,
    name: String,
}

/// Mock compositor. Cloneable handle sharing one inner state.
#[derive(Clone)]
pub struct MockCompositor {
    inner: Arc<Mutex<Inner>>,
}

impl MockCompositor {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    pub fn bundle(&self) -> Bundle {
        let windows: Arc<dyn WindowManager> = Arc::new(self.clone());
        let workspaces: Arc<dyn WorkspaceManager> = Arc::new(self.clone());
        let monitors: Arc<dyn MonitorManager> = Arc::new(self.clone());
        let layouts: Arc<dyn LayoutManager> = Arc::new(self.clone());
        let configs: Arc<dyn ConfigManager> = Arc::new(self.clone());
        let system: Arc<dyn SystemManager> = Arc::new(self.clone());
        let events: Arc<dyn EventSource> = Arc::new(self.clone());
        let capabilities: Arc<dyn axctl_ipc::CapabilityProvider> = Arc::new(self.clone());
        let descriptor: Arc<dyn BackendDescriptor> = Arc::new(self.clone());
        Bundle::builder()
            .windows(windows)
            .workspaces(workspaces)
            .monitors(monitors)
            .layouts(layouts)
            .configs(configs)
            .system(system)
            .events(events)
            .capabilities(capabilities)
            .descriptor(descriptor)
            .build()
    }

    pub fn set_backend_name(&self, name: impl Into<String>) {
        self.inner.lock().unwrap().name = name.into();
    }

    pub fn add_window(&self, window: Window) {
        self.inner.lock().unwrap().windows.push(window);
    }

    pub fn add_workspace(&self, workspace: Workspace) {
        self.inner.lock().unwrap().workspaces.push(workspace);
    }

    pub fn add_monitor(&self, monitor: Monitor) {
        self.inner.lock().unwrap().monitors.push(monitor);
    }

    pub fn set_layouts(&self, layouts: Option<Vec<Layout>>) {
        self.inner.lock().unwrap().layouts = layouts;
    }

    pub fn set_list_windows_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().list_windows_err = err;
    }
    pub fn set_focus_window_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().focus_window_err = err;
    }
    pub fn set_close_window_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().close_window_err = err;
    }
    pub fn set_list_workspaces_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().list_workspaces_err = err;
    }
    pub fn set_switch_workspace_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().switch_workspace_err = err;
    }
    pub fn set_subscribe_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().subscribe_err = err;
    }
    pub fn set_reload_config_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().reload_config_err = err;
    }
    pub fn set_load_config_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().load_config_err = err;
    }
    pub fn set_list_layouts_error(&self, err: Option<IpcError>) {
        self.inner.lock().unwrap().list_layouts_err = err;
    }

    pub fn emit_event(&self, event: Event) {
        let sender = self.inner.lock().unwrap().event_sender.clone();
        if let Some(sender) = sender {
            let _ = sender.send(event);
        }
    }

    pub fn list_windows_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.list_windows
    }
    pub fn focus_window_calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.focus_window.clone()
    }
    pub fn close_window_calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.close_window.clone()
    }
    pub fn list_workspaces_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.list_workspaces
    }
    pub fn switch_workspace_calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.switch_workspace.clone()
    }
    pub fn subscribe_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.subscribe
    }
    pub fn toggle_overview_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.toggle_overview
    }
    pub fn reload_config_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.reload_config
    }
    pub fn load_config_calls(&self) -> Vec<String> {
        self.inner.lock().unwrap().calls.load_config.clone()
    }
    pub fn list_layouts_calls(&self) -> usize {
        self.inner.lock().unwrap().calls.list_layouts
    }

    pub fn load_config(&self, path: &str) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.load_config.push(path.to_string());
        match &inner.load_config_err {
            Some(err) => Err(err.clone()),
            None => Ok(()),
        }
    }

    pub fn reset(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.windows.clear();
        inner.workspaces.clear();
        inner.monitors.clear();
        inner.list_windows_err = None;
        inner.focus_window_err = None;
        inner.close_window_err = None;
        inner.list_workspaces_err = None;
        inner.switch_workspace_err = None;
        inner.subscribe_err = None;
        inner.reload_config_err = None;
        inner.load_config_err = None;
        inner.calls = Calls::default();
    }
}

impl Default for MockCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl BackendDescriptor for MockCompositor {
    fn backend_name(&self) -> String {
        self.inner.lock().unwrap().name.clone()
    }
}

impl WindowManager for MockCompositor {
    fn list_windows(&self) -> Result<Vec<Window>> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.list_windows += 1;
        if let Some(err) = &inner.list_windows_err {
            return Err(err.clone());
        }
        Ok(inner.windows.clone())
    }

    fn active_window(&self) -> Result<String> {
        let inner = self.inner.lock().unwrap();
        Ok(inner
            .windows
            .first()
            .map(|w| w.id.clone())
            .unwrap_or_default())
    }

    fn focus_window(&self, id: &str) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.focus_window.push(id.to_string());
        if let Some(err) = &inner.focus_window_err {
            return Err(err.clone());
        }
        if inner.windows.iter().any(|w| w.id == id) {
            Ok(())
        } else {
            Err(IpcError::window_not_found())
        }
    }

    fn focus_dir(&self, _direction: &str) -> Result<()> {
        Ok(())
    }

    fn close_window(&self, id: &str) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.close_window.push(id.to_string());
        if let Some(err) = &inner.close_window_err {
            return Err(err.clone());
        }
        if let Some(pos) = inner.windows.iter().position(|w| w.id == id) {
            inner.windows.remove(pos);
            Ok(())
        } else {
            Err(IpcError::window_not_found())
        }
    }

    fn move_window(&self, _id: &str, _direction: &str) -> Result<()> {
        Ok(())
    }
    fn resize_window(&self, _id: &str, _w: i64, _h: i64) -> Result<()> {
        Ok(())
    }
    fn toggle_floating(&self, _id: &str) -> Result<()> {
        Ok(())
    }
    fn set_fullscreen(&self, _id: &str, _state: bool) -> Result<()> {
        Ok(())
    }
    fn set_maximized(&self, _id: &str, _state: bool) -> Result<()> {
        Ok(())
    }
    fn set_fake_fullscreen(&self, _id: &str, _state: bool) -> Result<()> {
        Ok(())
    }
    fn pin_window(&self, _id: &str, _state: bool) -> Result<()> {
        Ok(())
    }
    fn toggle_group(&self, _id: &str) -> Result<()> {
        Ok(())
    }
    fn group_nav(&self, _direction: &str) -> Result<()> {
        Ok(())
    }
    fn set_layout_property(&self, _id: &str, _k: &str, _v: &str) -> Result<()> {
        Ok(())
    }
    fn move_window_pixel(&self, _id: &str, _x: i64, _y: i64) -> Result<()> {
        Ok(())
    }
}

impl WorkspaceManager for MockCompositor {
    fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.list_workspaces += 1;
        if let Some(err) = &inner.list_workspaces_err {
            return Err(err.clone());
        }
        Ok(inner.workspaces.clone())
    }

    fn active_workspace(&self) -> Result<Option<Workspace>> {
        let inner = self.inner.lock().unwrap();
        if let Some(ws) = inner.workspaces.iter().find(|w| w.is_active) {
            return Ok(Some(ws.clone()));
        }
        if let Some(first) = inner.workspaces.first() {
            return Ok(Some(first.clone()));
        }
        Err(IpcError::workspace_not_found())
    }

    fn switch_workspace(&self, id: &str) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.switch_workspace.push(id.to_string());
        if let Some(err) = &inner.switch_workspace_err {
            return Err(err.clone());
        }
        if inner.workspaces.iter().any(|w| w.id == id) {
            Ok(())
        } else {
            Err(IpcError::workspace_not_found())
        }
    }

    fn move_to_workspace(&self, _w: &str, _ws: &str) -> Result<()> {
        Ok(())
    }
    fn move_to_workspace_silent(&self, _w: &str, _ws: &str) -> Result<()> {
        Ok(())
    }
    fn toggle_special_workspace(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn toggle_overview(&self) -> Result<()> {
        self.inner.lock().unwrap().calls.toggle_overview += 1;
        Ok(())
    }
}

impl MonitorManager for MockCompositor {
    fn list_monitors(&self) -> Result<Vec<Monitor>> {
        Ok(self.inner.lock().unwrap().monitors.clone())
    }
    fn focus_monitor(&self, _id: &str) -> Result<()> {
        Ok(())
    }
    fn move_to_monitor(&self, _w: &str, _m: &str) -> Result<()> {
        Ok(())
    }
    fn set_dpms(&self, _m: &str, _on: bool) -> Result<()> {
        Ok(())
    }
}

impl LayoutManager for MockCompositor {
    fn set_layout(&self, _name: &str) -> Result<()> {
        Ok(())
    }
    fn list_layouts(&self) -> Result<Layouts> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.list_layouts += 1;
        if let Some(err) = &inner.list_layouts_err {
            return Err(err.clone());
        }
        Ok(Layouts {
            items: inner.layouts.clone(),
            active: String::new(),
            compositor: "mock".to_string(),
            source: LayoutSource::Dynamic,
        })
    }
}

impl ConfigManager for MockCompositor {
    fn get_config(&self, _key: &str) -> Result<Value> {
        Ok(Value::Null)
    }
    fn set_config(&self, _key: &str, _value: &Value) -> Result<()> {
        Ok(())
    }
    fn batch_config(&self, _configs: &Value) -> Result<()> {
        Ok(())
    }
    fn batch_keybinds(&self, _payload: &str) -> Result<()> {
        Ok(())
    }
    fn raw_batch(&self, _command: &str) -> Result<()> {
        Ok(())
    }
    fn reload_config(&self) -> Result<()> {
        let mut inner = self.inner.lock().unwrap();
        inner.calls.reload_config += 1;
        match &inner.reload_config_err {
            Some(err) => Err(err.clone()),
            None => Ok(()),
        }
    }
    fn get_animations(&self) -> Result<Value> {
        Ok(Value::Null)
    }
    fn bind_key(&self, _m: &str, _k: &str, _c: &str) -> Result<()> {
        Ok(())
    }
    fn unbind_key(&self, _m: &str, _k: &str) -> Result<()> {
        Ok(())
    }
}

impl SystemManager for MockCompositor {
    fn execute(&self, _command: &str) -> Result<()> {
        Ok(())
    }
    fn exit(&self) -> Result<()> {
        Ok(())
    }
    fn get_cursor_position(&self) -> Result<(i64, i64)> {
        Ok((0, 0))
    }
    fn switch_keyboard_layout(&self, _action: &str) -> Result<()> {
        Ok(())
    }
    fn set_keyboard_layouts(&self, _l: &str, _v: &str) -> Result<()> {
        Ok(())
    }
}

impl EventSource for MockCompositor {
    fn subscribe(&self) -> Result<mpsc::Receiver<Event>> {
        let (sender, receiver) = mpsc::channel::<Event>();
        let mut inner = self.inner.lock().unwrap();
        inner.calls.subscribe += 1;
        if let Some(err) = &inner.subscribe_err {
            return Err(err.clone());
        }
        if inner.event_sender.is_none() {
            inner.event_sender = Some(sender);
            Ok(receiver)
        } else {
            // Subsequent subscriptions get a fresh channel that never
            // receives events, mirroring the Go double.
            Ok(receiver)
        }
    }
}

impl axctl_ipc::CapabilityProvider for MockCompositor {
    fn get_capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            blur: true,
            shadows: true,
            animations: true,
            rounded_corners: true,
            workspaces_supported: true,
            windows_supported: true,
            layout_introspection: true,
            layout_set_supported: true,
            blind_state_toggles: false,
            live_config_get: true,
        })
    }
}

pub fn window_to_json(window: &Window) -> Vec<u8> {
    serde_json::to_vec(window).unwrap()
}

pub fn window_from_json(data: &[u8]) -> Result<Window> {
    serde_json::from_slice(data).map_err(|e| IpcError::Message(e.to_string()))
}

pub fn workspace_to_json(workspace: &Workspace) -> Vec<u8> {
    serde_json::to_vec(workspace).unwrap()
}

pub fn workspace_from_json(data: &[u8]) -> Result<Workspace> {
    serde_json::from_slice(data).map_err(|e| IpcError::Message(e.to_string()))
}

pub fn event_to_text(event: &Event) -> String {
    use axctl_ipc::EventType::*;
    match event.event_type {
        WindowCreated => event
            .window
            .as_ref()
            .map(|w| format!("WINDOW_CREATED: {} ({})", w.id, w.title))
            .unwrap_or_else(|| "WINDOW_CREATED".into()),
        WindowClosed => event
            .window
            .as_ref()
            .map(|w| format!("WINDOW_CLOSED: {}", w.id))
            .unwrap_or_else(|| "WINDOW_CLOSED".into()),
        WindowFocused => event
            .window
            .as_ref()
            .map(|w| format!("WINDOW_FOCUSED: {} ({})", w.id, w.title))
            .unwrap_or_else(|| "WINDOW_FOCUSED".into()),
        WindowTitleChanged => event
            .window
            .as_ref()
            .map(|w| format!("WINDOW_TITLE_CHANGED: {} -> {}", w.id, w.title))
            .unwrap_or_else(|| "WINDOW_TITLE_CHANGED".into()),
        WorkspaceChanged => event
            .workspace
            .as_ref()
            .map(|w| format!("WORKSPACE_CHANGED: {} ({})", w.id, w.name))
            .unwrap_or_else(|| "WORKSPACE_CHANGED".into()),
        MonitorChanged => "MONITOR_CHANGED".into(),
        ConfigReloaded => "CONFIG_RELOADED".into(),
        FullscreenChanged => "FULLSCREEN_CHANGED".into(),
        FocusedMonitorChanged => "FOCUSED_MONITOR_CHANGED".into(),
        WindowGeometryChanged => event
            .window
            .as_ref()
            .map(|w| format!("WINDOW_GEOMETRY_CHANGED: {}", w.id))
            .unwrap_or_else(|| "WINDOW_GEOMETRY_CHANGED".into()),
        CacheRefreshed => "CACHE_REFRESHED".into(),
        _ => "UNKNOWN_EVENT".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{EventType, WindowManager};

    fn window(id: &str) -> Window {
        Window {
            id: id.to_string(),
            title: format!("title-{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn tracks_calls_and_errors() {
        let mock = MockCompositor::new();
        mock.add_window(window("1"));
        mock.add_window(window("2"));
        assert_eq!(mock.list_windows().unwrap().len(), 2);
        assert_eq!(mock.list_windows_calls(), 1);
        mock.focus_window("2").unwrap();
        assert_eq!(mock.focus_window_calls(), vec!["2"]);
        assert!(mock.focus_window("nope").is_err());
        mock.close_window("1").unwrap();
        assert_eq!(mock.list_windows().unwrap().len(), 1);
        mock.set_list_windows_error(Some(IpcError::operation_failed()));
        assert!(mock.list_windows().is_err());
        mock.reset();
        assert_eq!(mock.list_windows().unwrap().len(), 0);
    }

    #[test]
    fn active_window_is_first() {
        let mock = MockCompositor::new();
        assert_eq!(mock.active_window().unwrap(), "");
        mock.add_window(window("first"));
        mock.add_window(window("second"));
        assert_eq!(mock.active_window().unwrap(), "first");
    }

    #[test]
    fn events_flow_after_subscribe() {
        let mock = MockCompositor::new();
        let receiver = mock.subscribe().unwrap();
        mock.emit_event(Event::new(EventType::WindowCreated));
        let event = receiver
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        assert_eq!(event.event_type, EventType::WindowCreated);
        assert_eq!(mock.subscribe_calls(), 1);
    }

    #[test]
    fn bundle_is_not_zero_and_name_unknown() {
        let mock = MockCompositor::new();
        let bundle = mock.bundle();
        assert!(!bundle.is_zero());
        assert_eq!(bundle.backend_name(), "unknown");
    }

    #[test]
    fn event_to_text_cases() {
        let mut event = Event::new(EventType::WindowCreated);
        event.window = Some(window("0x1"));
        assert_eq!(event_to_text(&event), "WINDOW_CREATED: 0x1 (title-0x1)");
        assert_eq!(
            event_to_text(&Event::new(EventType::MonitorChanged)),
            "MONITOR_CHANGED"
        );
    }
}
