use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axctl_ipc::{Event, EventSource, IpcError, Result, Window, WindowManager};

use super::Hyprland;

const GEOMETRY_POLL_INTERVAL: Duration = Duration::from_millis(500);

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl EventSource for Hyprland {
    fn subscribe(&self) -> Result<mpsc::Receiver<Event>> {
        let conn = UnixStream::connect(self.socket_path(".socket2.sock"))
            .map_err(|e| IpcError::Message(e.to_string()))?;
        let (sender, receiver) = mpsc::sync_channel::<Event>(64);
        let done = Arc::new(AtomicBool::new(false));
        let lookup = Hyprland {
            signature: self.signature.clone(),
            dispatch_lock: std::sync::Mutex::new(()),
            version: std::sync::Mutex::new(crate::VersionCache::default()),
        };

        let reader_sender = sender.clone();
        let reader_done = done.clone();
        thread::spawn(move || {
            let reader = BufReader::new(conn);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                let active = if line.starts_with("fullscreen>>") {
                    lookup.active_window().ok().filter(|a| !a.is_empty())
                } else {
                    None
                };
                let Some(event) = parse_socket2_line(&line, active) else {
                    continue;
                };
                if reader_sender.send(event).is_err() {
                    break;
                }
            }
            reader_done.store(true, Ordering::SeqCst);
        });

        let poll_sender = sender;
        let poll_done = done.clone();
        let signature = self.signature.clone();
        thread::spawn(move || {
            let poller = Hyprland {
                signature,
                dispatch_lock: std::sync::Mutex::new(()),
                version: std::sync::Mutex::new(crate::VersionCache::default()),
            };
            let mut prev: Vec<Window> = Vec::new();
            let mut seeded = false;
            while !poll_done.load(Ordering::SeqCst) {
                thread::sleep(GEOMETRY_POLL_INTERVAL);
                if poll_done.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(curr) = poller.list_windows() else {
                    continue;
                };
                if seeded {
                    for event in geometry_diff_events(&prev, &curr) {
                        if poll_sender.send(event).is_err() {
                            return;
                        }
                    }
                }
                prev = curr;
                seeded = true;
            }
        });

        Ok(receiver)
    }
}

fn parse_socket2_line(line: &str, active_address: Option<String>) -> Option<Event> {
    let mut event = Event::new(axctl_ipc::EventType::CacheRefreshed);
    event.timestamp = now_unix();
    let (name, payload) = line.split_once(">>")?;
    let mut typed: Option<axctl_ipc::EventType> = None;

    match name {
        "openwindow" => {
            typed = Some(axctl_ipc::EventType::WindowCreated);
            let data: Vec<&str> = payload.splitn(4, ',').collect();
            if data.len() >= 4 {
                event.window_id = format!("0x{}", data[0]);
                event.title = data[3].to_string();
                event.app_id = data[2].to_string();
                event.workspace_id = data[1].to_string();
                event.window = Some(Window {
                    id: format!("0x{}", data[0]),
                    workspace_id: data[1].to_string(),
                    app_id: data[2].to_string(),
                    title: data[3].to_string(),
                    ..Default::default()
                });
            }
        }
        "closewindow" | "kill" => {
            typed = Some(axctl_ipc::EventType::WindowClosed);
            event.window_id = format!("0x{payload}");
        }
        "activewindow" => {
            typed = Some(axctl_ipc::EventType::WindowFocused);
            let data: Vec<&str> = payload.splitn(2, ',').collect();
            if data.len() >= 2 {
                event.app_id = data[0].to_string();
                event.title = data[1].to_string();
            }
        }
        "activewindowv2" => {
            typed = Some(axctl_ipc::EventType::WindowFocused);
            let addr = payload.trim();
            if !addr.is_empty() {
                event.window_id = format!("0x{addr}");
            }
        }
        "workspace" => {
            typed = Some(axctl_ipc::EventType::WorkspaceChanged);
            event.workspace_name = payload.to_string();
        }
        "workspacev2" => {
            typed = Some(axctl_ipc::EventType::WorkspaceChanged);
            let data: Vec<&str> = payload.split(',').collect();
            event.workspace_name = if data.len() >= 2 {
                data[1].to_string()
            } else {
                data[0].to_string()
            };
        }
        "movewindow" | "movewindowv2" => {
            let data: Vec<&str> = payload.splitn(2, ',').collect();
            if data.len() >= 2 {
                typed = Some(axctl_ipc::EventType::WindowMoved);
                event.window_id = format!("0x{}", data[0]);
                event.workspace_id = data[1].to_string();
            }
        }
        "changefloatingmode" | "floating" => {
            let data: Vec<&str> = payload.splitn(2, ',').collect();
            if data.len() >= 2 {
                typed = Some(axctl_ipc::EventType::FloatingChanged);
                event.window_id = format!("0x{}", data[0]);
                event.floating = Some(data[1] == "1");
            }
        }
        "activespecial" => {
            typed = Some(axctl_ipc::EventType::WorkspaceChanged);
            event.workspace_name = payload.to_string();
        }
        "activespecialv2" => {
            typed = Some(axctl_ipc::EventType::WorkspaceChanged);
            event.workspace_name = payload.splitn(2, ',').next().unwrap_or("").to_string();
        }
        "fullscreen" => {
            typed = Some(axctl_ipc::EventType::FullscreenChanged);
            event.fullscreen = Some(payload == "2");
            if let Some(addr) = active_address {
                if !addr.is_empty() {
                    event.window_id = addr;
                }
            }
        }
        "monitoradded" => {
            typed = Some(axctl_ipc::EventType::MonitorChanged);
            event.monitor_id = payload.to_string();
            event.action = "added".into();
        }
        "monitorremoved" => {
            typed = Some(axctl_ipc::EventType::MonitorChanged);
            event.monitor_id = payload.to_string();
            event.action = "removed".into();
        }
        "monitoraddedv2" | "monitorremovedv2" => {
            typed = Some(axctl_ipc::EventType::MonitorChanged);
            event.action = if name.starts_with("monitoradded") {
                "added".into()
            } else {
                "removed".into()
            };
            let data: Vec<&str> = payload.split(',').collect();
            if data.len() >= 2 {
                event.monitor_id = data[1].to_string();
            }
        }
        "configreloaded" => {
            typed = Some(axctl_ipc::EventType::ConfigReloaded);
        }
        "focusedmon" | "focusedmonv2" => {
            typed = Some(axctl_ipc::EventType::FocusedMonitorChanged);
            let data: Vec<&str> = payload.splitn(2, ',').collect();
            if data.len() >= 2 {
                event.monitor_id = data[0].to_string();
                event.workspace_name = data[1].to_string();
            }
        }
        "windowtitle" => {
            typed = Some(axctl_ipc::EventType::WindowTitleChanged);
            event.window_id = format!("0x{payload}");
        }
        "windowtitlev2" => {
            typed = Some(axctl_ipc::EventType::WindowTitleChanged);
            let data: Vec<&str> = payload.splitn(2, ',').collect();
            if !data.is_empty() {
                event.window_id = format!("0x{}", data[0]);
            }
            if data.len() >= 2 {
                event.title = data[1].to_string();
            }
        }
        "pin" | "minimized" | "togglegroup" | "moveintogroup" | "moveoutofgroup" | "openlayer"
        | "closelayer" | "createworkspace" | "createworkspacev2" | "destroyworkspace"
        | "destroyworkspacev2" | "moveworkspace" | "moveworkspacev2" | "renameworkspace" => {
            typed = Some(axctl_ipc::EventType::CacheRefreshed);
        }
        _ => {}
    }
    let event_type = typed?;
    event.event_type = event_type;
    Some(event)
}

pub(crate) fn geometry_diff_events(prev: &[Window], curr: &[Window]) -> Vec<Event> {
    let prev_by_id: HashMap<String, &Window> = prev.iter().map(|w| (w.id.clone(), w)).collect();
    let mut events = Vec::new();
    for window in curr {
        let unchanged = prev_by_id.get(&window.id).is_some_and(|p| {
            p.x == window.x
                && p.y == window.y
                && p.width == window.width
                && p.height == window.height
                && p.workspace_id == window.workspace_id
        });
        if unchanged {
            continue;
        }
        events.push(Event {
            event_type: axctl_ipc::EventType::WindowGeometryChanged,
            timestamp: now_unix(),
            window_id: window.id.clone(),
            window: Some(window.clone()),
            ..Default::default()
        });
    }
    events
}
