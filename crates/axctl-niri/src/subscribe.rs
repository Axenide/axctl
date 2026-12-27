use std::io::BufReader;
use std::sync::mpsc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use axctl_ipc::{Event, EventSource, EventType, Result};
use axctl_protocol::{LimitedReader, MAX_REQUEST_BYTES};
use serde::Deserialize;
use serde_json::Value;

use super::Niri;
use crate::transport::{read_reply_value, reply_ok};
use crate::types::{NiriWindow, NiriWindowLayout};

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl EventSource for Niri {
    fn subscribe(&self) -> Result<mpsc::Receiver<Event>> {
        let mut conn = self.dial()?;
        self.write_request(&mut conn, &Value::String("EventStream".into()))?;
        let mut reader = LimitedReader::new(BufReader::new(conn), MAX_REQUEST_BYTES);
        let reply = read_reply_value(&mut reader)?;
        reply_ok(&reply)?;

        let (sender, receiver) = mpsc::sync_channel::<Event>(64);
        let this = self.clone();
        thread::spawn(move || {
            loop {
                reader.reset(MAX_REQUEST_BYTES);
                let Ok(Some(message)) = axctl_protocol::read_value(&mut reader) else {
                    return;
                };
                let Some(map) = message.as_object() else {
                    continue;
                };
                if map.is_empty() {
                    continue;
                }
                let mut event = Event {
                    timestamp: now_unix(),
                    ..Default::default()
                };
                let mut typed = false;
                for (name, data) in map {
                    this.handle_event(name, data, &mut event, &mut typed);
                }
                if typed && sender.send(event).is_err() {
                    return;
                }
            }
        });
        Ok(receiver)
    }
}

#[derive(Default, Deserialize)]
struct UrgencyChanged {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    urgent: bool,
}

#[derive(Default, Deserialize)]
struct WorkspaceActivated {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    focused: bool,
}

#[derive(Default, Deserialize)]
struct WorkspaceActiveWindowChanged {
    #[serde(default)]
    workspace_id: u64,
    #[serde(default)]
    active_window_id: Option<u64>,
}

#[derive(Default, Deserialize)]
struct WindowsChanged {
    #[serde(default)]
    windows: Vec<NiriWindow>,
}

#[derive(Default, Deserialize)]
struct WindowOpened {
    #[serde(default)]
    window: NiriWindow,
}

#[derive(Default, Deserialize)]
struct LayoutsChanged {
    #[serde(default)]
    changes: Vec<[Value; 2]>,
}

#[derive(Default, Deserialize)]
struct OverviewOpenedOrClosed {
    #[serde(default)]
    is_open: bool,
}

#[derive(Default, Deserialize)]
struct ConfigLoaded {
    #[serde(default)]
    failed: bool,
}

impl Niri {
    fn handle_event(&self, name: &str, data: &Value, event: &mut Event, typed: &mut bool) {
        match name {
            "WorkspacesChanged" => {
                event.event_type = EventType::WorkspaceChanged;
                *typed = true;
            }
            "WorkspaceUrgencyChanged" => {
                let d: UrgencyChanged = serde_json::from_value(data.clone()).unwrap_or_default();
                event.workspace_id = d.id.to_string();
                event.urgent = Some(d.urgent);
            }
            "WorkspaceActivated" => {
                event.event_type = EventType::WorkspaceChanged;
                *typed = true;
                let d: WorkspaceActivated =
                    serde_json::from_value(data.clone()).unwrap_or_default();
                event.workspace_id = d.id.to_string();
                event.focused = Some(d.focused);
            }
            "WorkspaceActiveWindowChanged" => {
                let d: WorkspaceActiveWindowChanged =
                    serde_json::from_value(data.clone()).unwrap_or_default();
                event.workspace_id = d.workspace_id.to_string();
                if let Some(active) = d.active_window_id {
                    event.active_window_id = active.to_string();
                }
            }
            "WindowsChanged" => {
                event.event_type = EventType::WorkspaceChanged;
                *typed = true;
                let d: WindowsChanged = serde_json::from_value(data.clone()).unwrap_or_default();
                self.remember_window_sizes(&d.windows);
            }
            "WindowOpenedOrChanged" => {
                if data
                    .get("window")
                    .and_then(|window| window.get("id"))
                    .and_then(|id| serde_json::from_value::<u64>(id.clone()).ok())
                    .is_none()
                {
                    return;
                }
                let Ok(d) = serde_json::from_value::<WindowOpened>(data.clone()) else {
                    return;
                };
                self.remember_window_sizes(std::slice::from_ref(&d.window));
                let ws_output = self.event_workspace_output_map();
                let window = crate::windows::to_ipc_window(
                    &d.window,
                    &ws_output,
                    &self.event_output_sizes(),
                );
                event.window_id = window.id.clone();
                event.title = window.title.clone();
                event.app_id = window.app_id.clone();
                event.workspace_id = window.workspace_id.clone();
                event.monitor_id = window.monitor_id.clone();
                event.event_type = if d.window.is_focused {
                    EventType::WindowFocused
                } else {
                    EventType::WindowTitleChanged
                };
                *typed = true;
                event.window = Some(window);
            }
            "WindowClosed" => {
                let Some(id) = data
                    .get("id")
                    .and_then(|id| serde_json::from_value::<u64>(id.clone()).ok())
                else {
                    return;
                };
                event.event_type = EventType::WindowClosed;
                *typed = true;
                self.forget_window_size(id);
                event.window_id = id.to_string();
            }
            "WindowFocusChanged" => {
                let Some(id_value) = data.get("id") else {
                    return;
                };
                if id_value.is_null() {
                    // Explicit null means no window is focused; Go emits
                    // the event with an empty window id in that case.
                    event.event_type = EventType::WindowFocused;
                    *typed = true;
                } else if let Ok(id) = serde_json::from_value::<u64>(id_value.clone()) {
                    event.event_type = EventType::WindowFocused;
                    *typed = true;
                    event.window_id = id.to_string();
                } else {
                    return;
                }
            }
            "WindowLayoutsChanged" => {
                let d: LayoutsChanged = serde_json::from_value(data.clone()).unwrap_or_default();
                let mut valid_layout = false;
                for change in &d.changes {
                    let Ok(id) = serde_json::from_value::<u64>(change[0].clone()) else {
                        continue;
                    };
                    let Ok(layout) = serde_json::from_value::<NiriWindowLayout>(change[1].clone())
                    else {
                        continue;
                    };
                    let Some(size) = layout.window_size else {
                        continue;
                    };
                    valid_layout = true;
                    if self.detect_fullscreen_transition(id, size) {
                        event.event_type = EventType::FullscreenChanged;
                        event.window_id = id.to_string();
                        event.fullscreen = Some(true);
                        *typed = true;
                    }
                }
                if !*typed && valid_layout {
                    event.event_type = EventType::CacheRefreshed;
                    *typed = true;
                }
            }
            "KeyboardLayoutsChanged" | "KeyboardLayoutSwitched" => {
                event.event_type = EventType::ConfigReloaded;
                *typed = true;
            }
            "OverviewOpenedOrClosed" => {
                event.event_type = EventType::OverviewChanged;
                *typed = true;
                let d: OverviewOpenedOrClosed =
                    serde_json::from_value(data.clone()).unwrap_or_default();
                event.overview_open = Some(d.is_open);
            }
            "ConfigLoaded" => {
                event.event_type = EventType::ConfigReloaded;
                *typed = true;
                let d: ConfigLoaded = serde_json::from_value(data.clone()).unwrap_or_default();
                event.failed = Some(d.failed);
            }
            _ => {}
        }
    }
}
