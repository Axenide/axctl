//! Watch connections and event mapping, mirroring Go
//! `pkg/ipc/mango/watches.go` and `subscribe.go`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use axctl_ipc::error::{IpcError, Result};
use axctl_ipc::types::{Event, EventType, Window};

use crate::client::Mango;
use crate::ops::{mango_overview_open, window_from_mango};
use crate::types::*;

pub(crate) enum InternalEvent {
    Clients(Vec<Window>),
    Ipc(Event),
}

pub struct WatchSession {
    conns: Vec<UnixStream>,
    done: Arc<AtomicBool>,
    updates: std::sync::Mutex<Option<mpsc::Receiver<InternalEvent>>>,
}

impl WatchSession {
    pub fn close(&self) {
        self.done.store(true, Ordering::SeqCst);
        for conn in &self.conns {
            let _ = conn.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn has_key(map: &serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
    map.contains_key(key)
}

fn map_line(line: &[u8], now: i64) -> Option<InternalEvent> {
    let trimmed: Vec<u8> = line
        .iter()
        .skip_while(|b| b.is_ascii_whitespace())
        .copied()
        .collect();
    let trimmed: &[u8] = {
        let mut end = trimmed.len();
        while end > 0 && trimmed[end - 1].is_ascii_whitespace() {
            end -= 1;
        }
        &trimmed[..end]
    };
    if trimmed.is_empty() {
        return None;
    }
    if trimmed[0] == b'[' {
        return map_array(trimmed, now);
    }
    if trimmed[0] != b'{' {
        return None;
    }
    let raw: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(trimmed).ok()?;
    if has_key(&raw, "clients") {
        let clients: MangoClients = serde_json::from_slice(trimmed).ok()?;
        return Some(InternalEvent::Clients(
            clients.clients.iter().map(window_from_mango).collect(),
        ));
    }
    if has_key(&raw, "monitors") {
        let monitors: MangoMonitors = serde_json::from_slice(trimmed).ok()?;
        return Some(InternalEvent::Ipc(monitors_list_event(
            &monitors.monitors,
            now,
        )));
    }
    if has_key(&raw, "all_tags") {
        let tags: MangoAllTags = serde_json::from_slice(trimmed).ok()?;
        return Some(InternalEvent::Ipc(tags_list_event(&tags.monitors, now)));
    }
    if has_key(&raw, "appid") || has_key(&raw, "title") {
        let client: MangoClient = serde_json::from_slice(trimmed).ok()?;
        return Some(InternalEvent::Ipc(focusing_client_event(&client, now)));
    }
    None
}

fn map_array(line: &[u8], now: i64) -> Option<InternalEvent> {
    let objects: Vec<serde_json::Map<String, serde_json::Value>> =
        serde_json::from_slice(line).ok()?;
    if objects.is_empty() {
        return Some(InternalEvent::Clients(Vec::new()));
    }
    let first = &objects[0];
    if has_key(first, "appid") || has_key(first, "title") {
        let clients: Vec<MangoClient> = serde_json::from_slice(line).ok()?;
        return Some(InternalEvent::Clients(
            clients.iter().map(window_from_mango).collect(),
        ));
    }
    if has_key(first, "name") && (has_key(first, "width") || has_key(first, "active")) {
        let monitors: Vec<MangoMonitor> = serde_json::from_slice(line).ok()?;
        return Some(InternalEvent::Ipc(monitors_list_event(&monitors, now)));
    }
    if has_key(first, "index") {
        let tags: Vec<MangoTag> = serde_json::from_slice(line).ok()?;
        let group = MangoTagsForMonitor {
            monitor: String::new(),
            tags,
        };
        return Some(InternalEvent::Ipc(tags_list_event(&[group], now)));
    }
    None
}

fn monitors_list_event(monitors: &[MangoMonitor], now: i64) -> Event {
    let names: Vec<String> = monitors.iter().map(|m| m.name.clone()).collect();
    let mut active = String::new();
    for m in monitors {
        if m.active.value() {
            active = m.name.clone();
        }
    }
    let mut ev = Event::new(EventType::MonitorChanged);
    ev.timestamp = now;
    ev.monitors = names;
    ev.active_monitor = active;
    ev
}

fn tags_list_event(groups: &[MangoTagsForMonitor], now: i64) -> Event {
    let mut tags = Vec::new();
    for group in groups {
        for tag in &group.tags {
            tags.push(axctl_ipc::types::Workspace {
                id: crate::ops::workspace_id(&group.monitor, tag.index),
                name: tag.index.to_string(),
                monitor_id: group.monitor.clone(),
                is_active: tag.active.value(),
                is_empty: tag.client_count == 0,
                metadata: Some({
                    let mut map = serde_json::Map::new();
                    map.insert("index".to_string(), serde_json::Value::from(tag.index));
                    map.insert(
                        "urgent".to_string(),
                        serde_json::Value::Bool(tag.urgent.value()),
                    );
                    map.insert(
                        "focused".to_string(),
                        serde_json::Value::Bool(tag.active.value()),
                    );
                    map.insert(
                        "layout".to_string(),
                        serde_json::Value::String(tag.layout.clone()),
                    );
                    map
                }),
                ..Default::default()
            });
        }
    }
    let mut ev = Event::new(EventType::WorkspaceChanged);
    ev.timestamp = now;
    ev.workspaces = tags;
    ev
}

fn focusing_client_event(client: &MangoClient, now: i64) -> Event {
    if client.id == 0 {
        let mut ev = Event::new(EventType::WorkspaceChanged);
        ev.timestamp = now;
        return ev;
    }
    let mut window = window_from_mango(client);
    window.is_focused = true;
    let mut ev = Event::new(EventType::WindowFocused);
    ev.timestamp = now;
    ev.title = window.title.clone();
    ev.app_id = client.app_id.clone();
    ev.monitor_id = client.monitor.clone();
    ev.window_id = window.id.clone();
    ev.window = Some(window);
    ev
}

fn snapshot_events(
    previous: &mut Option<HashMap<String, Window>>,
    windows: Vec<Window>,
    now: i64,
) -> Vec<Event> {
    let mut current: HashMap<String, Window> = HashMap::new();
    for w in windows {
        current.insert(w.id.clone(), w);
    }
    let Some(prev) = previous.take() else {
        let mut ev = Event::new(EventType::WorkspaceChanged);
        ev.timestamp = now;
        *previous = Some(current);
        return vec![ev];
    };
    let mut events = Vec::new();
    for (id, window) in &current {
        match prev.get(id) {
            None => {
                let mut ev = Event::new(EventType::WindowCreated);
                ev.timestamp = now;
                ev.window = Some(window.clone());
                ev.window_id = id.clone();
                ev.title = window.title.clone();
                events.push(ev);
            }
            Some(old) => {
                if old != window {
                    if old.title != window.title || old.app_id != window.app_id {
                        let mut ev = Event::new(EventType::WindowTitleChanged);
                        ev.timestamp = now;
                        ev.window = Some(window.clone());
                        ev.window_id = id.clone();
                        ev.title = window.title.clone();
                        events.push(ev);
                    }
                    if old.app_id != window.app_id {
                        let mut ev = Event::new(EventType::WorkspaceChanged);
                        ev.timestamp = now;
                        events.push(ev);
                    }
                    if old.workspace_id != window.workspace_id {
                        let mut ev = Event::new(EventType::WindowMoved);
                        ev.timestamp = now;
                        ev.window_id = id.clone();
                        ev.workspace_id = window.workspace_id.clone();
                        events.push(ev);
                    }
                    if old.is_fullscreen != window.is_fullscreen {
                        let mut ev = Event::new(EventType::FullscreenChanged);
                        ev.timestamp = now;
                        ev.window_id = id.clone();
                        ev.fullscreen = Some(window.is_fullscreen);
                        events.push(ev);
                    }
                    if old.is_focused != window.is_focused {
                        let mut ev = Event::new(EventType::WorkspaceChanged);
                        ev.timestamp = now;
                        events.push(ev);
                    }
                    if !same_window_after_known_changes(old, window) {
                        let mut ev = Event::new(EventType::WorkspaceChanged);
                        ev.timestamp = now;
                        events.push(ev);
                    }
                }
            }
        }
    }
    for id in prev.keys() {
        if !current.contains_key(id) {
            let mut ev = Event::new(EventType::WindowClosed);
            ev.timestamp = now;
            ev.window_id = id.clone();
            events.push(ev);
        }
    }
    *previous = Some(current);
    events
}

fn same_window_after_known_changes(old: &Window, current: &Window) -> bool {
    let mut o = old.clone();
    o.title = current.title.clone();
    o.app_id = current.app_id.clone();
    o.workspace_id = current.workspace_id.clone();
    o.is_focused = current.is_focused;
    o.is_fullscreen = current.is_fullscreen;
    o == *current
}

impl Mango {
    pub fn subscribe(&self) -> std::result::Result<std::sync::mpsc::Receiver<Event>, String> {
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return Err("mango: connection closed".to_string());
            }
            if state.subscribed {
                return Err("already subscribed".to_string());
            }
            state.subscribed = true;
        }
        let events = ["all-clients", "all-monitors", "all-tags", "focusing-client"];
        let (watch, updates_rx) = match open_watch_session(&self.socket_path, &events) {
            Ok(v) => v,
            Err(e) => {
                let mut state = self.state.lock().unwrap();
                state.subscribed = false;
                return Err(format!("subscribe: {e}"));
            }
        };
        {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                state.subscribed = false;
                drop(state);
                watch.close();
                return Err("mango: connection closed".to_string());
            }
            state.watch = Some(watch.clone_session());
        }
        let (out_tx, out_rx) = std::sync::mpsc::sync_channel::<Event>(64);
        let mango_state = self.state.clone();
        std::thread::spawn(move || {
            forward_watch_events(out_tx, updates_rx, mango_state);
        });
        Ok(out_rx)
    }
}

pub(crate) fn open_watch_session(
    socket_path: &str,
    events: &[&str],
) -> std::result::Result<(Arc<WatchSession>, mpsc::Receiver<InternalEvent>), String> {
    use std::io::Write;
    let done = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::sync_channel::<InternalEvent>(128);
    let mut conns: Vec<UnixStream> = Vec::new();
    for event in events {
        let mut conn =
            UnixStream::connect(socket_path).map_err(|e| format!("dial watch {event}: {e}"))?;
        let _ = conn.set_read_timeout(None);
        if let Err(e) = conn.write_all(format!("watch {event}\n").as_bytes()) {
            for c in &conns {
                let _ = c.shutdown(std::net::Shutdown::Both);
            }
            return Err(format!("send watch {event}: {e}"));
        }
        conns.push(conn);
    }
    let session = Arc::new(WatchSession {
        conns,
        done: done.clone(),
        updates: std::sync::Mutex::new(None),
    });
    let mut handles = Vec::new();
    for conn in &session.conns {
        let Ok(read_stream) = conn.try_clone() else {
            continue;
        };
        let tx = tx.clone();
        let done_clone = done.clone();
        handles.push(std::thread::spawn(move || {
            read_loop(read_stream, tx, done_clone);
        }));
    }
    drop(tx);
    std::thread::spawn(move || {
        for h in handles {
            let _ = h.join();
        }
    });
    Ok((session, rx))
}

fn read_loop(stream: UnixStream, tx: mpsc::SyncSender<InternalEvent>, done: Arc<AtomicBool>) {
    let mut reader = BufReader::new(stream);
    loop {
        if done.load(Ordering::SeqCst) {
            return;
        }
        let mut line = Vec::new();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => return,
            Ok(_) => {}
            Err(_) => return,
        }
        while line.last() == Some(&b'\n') || line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.is_empty() {
            continue;
        }
        let Some(ev) = map_line(&line, unix_now()) else {
            continue;
        };
        if tx.send(ev).is_err() || done.load(Ordering::SeqCst) {
            return;
        }
    }
}

fn forward_watch_events(
    out_tx: mpsc::SyncSender<Event>,
    updates_rx: mpsc::Receiver<InternalEvent>,
    mango_state: Arc<std::sync::Mutex<crate::client::MangoState>>,
) {
    let mut previous: Option<HashMap<String, Window>> = None;
    let mut previous_active_monitor = String::new();
    while let Ok(internal) = updates_rx.recv() {
        match internal {
            InternalEvent::Clients(windows) => {
                let now = unix_now();
                for ev in snapshot_events(&mut previous, windows, now) {
                    let _ = out_tx.try_send(ev);
                }
            }
            InternalEvent::Ipc(event) => {
                if event.event_type == EventType::MonitorChanged {
                    let active = event.active_monitor.clone();
                    if !previous_active_monitor.is_empty()
                        && !active.is_empty()
                        && active != previous_active_monitor
                    {
                        let mut ev = Event::new(EventType::FocusedMonitorChanged);
                        ev.timestamp = event.timestamp;
                        ev.monitor_id = active.clone();
                        let _ = out_tx.try_send(ev);
                    }
                    if !active.is_empty() {
                        previous_active_monitor = active;
                    }
                }
                let _ = out_tx.try_send(event);
            }
        }
    }
    let mut state = mango_state.lock().unwrap();
    state.subscribed = false;
    state.watch = None;
}

impl WatchSession {
    fn clone_session(self: &Arc<Self>) -> Arc<Self> {
        self.clone()
    }
}

#[allow(dead_code)]
fn _unused(_: &IpcError) {}

#[allow(dead_code)]
fn _overview(_: &[i32]) -> bool {
    mango_overview_open(&[])
}
