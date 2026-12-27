use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::thread;

use axctl_ipc::{Monitor, StateCache, Window, Workspace};
use axctl_protocol::{Notification, to_line};
use serde::Serialize;
use serde_json::Value;

pub const EVENT_CLIENT_QUEUE_SIZE: usize = 256;

/// Snapshot attached to state broadcasts. Field order matches the Go
/// struct encoding; empty lists serialize as `[]`, never `null`.
#[derive(Debug, Clone, Serialize)]
pub struct StateDump {
    pub windows: Vec<Window>,
    pub workspaces: Vec<Workspace>,
    pub monitors: Vec<Monitor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview_open: Option<bool>,
}

struct EventClient {
    stream: UnixStream,
    out: mpsc::SyncSender<Vec<u8>>,
}

struct HubInner {
    clients: Mutex<HashMap<u64, EventClient>>,
    cache: Arc<StateCache>,
    overview_open: Arc<RwLock<Option<bool>>>,
}

/// Owns subscribed client connections and serialized broadcasts. Each
/// client has its own outbound queue drained by a dedicated writer
/// thread, so notifications reach the client in broadcast order; writing
/// directly from ephemeral threads let concurrent broadcasts race and
/// deliver stale state dumps after fresh ones.
#[derive(Clone)]
pub struct EventHub {
    inner: Arc<HubInner>,
}

impl EventHub {
    pub fn new(cache: Arc<StateCache>, overview_open: Arc<RwLock<Option<bool>>>) -> Self {
        Self {
            inner: Arc::new(HubInner {
                clients: Mutex::new(HashMap::new()),
                cache,
                overview_open,
            }),
        }
    }

    pub fn snapshot(&self) -> StateDump {
        StateDump {
            windows: self.inner.cache.get_windows(),
            workspaces: self.inner.cache.get_workspaces(),
            monitors: self.inner.cache.get_monitors(),
            overview_open: *self.inner.overview_open.read().unwrap(),
        }
    }

    /// Snapshot for the initial `State.Dump` a subscriber receives. The
    /// Go implementation always omits `overview_open` here, even when it
    /// is already known; later broadcasts include it.
    fn snapshot_for_register(&self) -> StateDump {
        StateDump {
            overview_open: None,
            ..self.snapshot()
        }
    }

    fn lock_clients(&self) -> std::sync::MutexGuard<'_, HashMap<u64, EventClient>> {
        self.inner
            .clients
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Registers a subscribed connection and queues its initial
    /// `State.Dump` snapshot taken at registration time.
    pub fn register(&self, id: u64, stream: UnixStream) {
        let cloned = match stream.try_clone() {
            Ok(cloned) => cloned,
            Err(_) => {
                let _ = stream.shutdown(std::net::Shutdown::Both);
                return;
            }
        };
        let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(EVENT_CLIENT_QUEUE_SIZE);
        let snapshot = self.snapshot_for_register();
        let dump = Notification::from_serializable("State.Dump", None::<&Value>, Some(&snapshot));
        if let Ok(line) = to_line(&dump) {
            let _ = sender.send(line);
        }
        {
            let mut clients = self.lock_clients();
            if let Some(previous) = clients.remove(&id) {
                let _ = previous.stream.shutdown(std::net::Shutdown::Both);
            }
            clients.insert(
                id,
                EventClient {
                    stream: cloned,
                    out: sender,
                },
            );
        }
        let hub = self.clone();
        thread::spawn(move || {
            let mut writer = stream;
            while let Ok(data) = receiver.recv() {
                if writer.write_all(&data).is_err() {
                    break;
                }
            }
            hub.unregister(id);
        });
    }

    pub fn unregister(&self, id: u64) {
        self.lock_clients().remove(&id);
    }

    pub fn client_count(&self) -> usize {
        self.lock_clients().len()
    }

    fn has_clients(&self) -> bool {
        !self.lock_clients().is_empty()
    }

    fn fanout(&self, data: Vec<u8>) {
        let clients = self.lock_clients();
        for client in clients.values() {
            if client.out.try_send(data.clone()).is_err() {
                // Queue full (or writer gone): drop the client, like Go.
                let _ = client.stream.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    /// Broadcasts with a fresh state snapshot attached.
    pub fn broadcast(&self, method: &str, params: Option<Value>) {
        if !self.has_clients() {
            return;
        }
        let snapshot = self.snapshot();
        let notif = Notification::from_serializable(method, params.as_ref(), Some(&snapshot));
        if let Ok(line) = to_line(&notif) {
            self.fanout(line);
        }
    }

    /// Broadcasts with a fresh state snapshot, params as pre-encoded
    /// raw JSON (preserves Go struct field order for window payloads).
    pub fn broadcast_raw_params(&self, method: &str, params: Option<&serde_json::value::RawValue>) {
        if !self.has_clients() {
            return;
        }
        let snapshot = self.snapshot();
        let notif = Notification::from_serializable(method, params, Some(&snapshot));
        if let Ok(line) = to_line(&notif) {
            self.fanout(line);
        }
    }

    /// Broadcasts without a state snapshot, params as pre-encoded raw
    /// JSON (preserves Go struct field order for event payloads).
    pub fn broadcast_standalone_raw(&self, method: &str, params: &serde_json::value::RawValue) {
        if !self.has_clients() {
            return;
        }
        if let Ok(line) = to_line(&Notification::from_serializable(
            method,
            Some(params),
            None::<&serde_json::Value>,
        )) {
            self.fanout(line);
        }
    }

    /// Broadcasts without a state snapshot (service-owned events).
    pub fn broadcast_standalone(&self, method: &str, params: Value) {
        if !self.has_clients() {
            return;
        }
        if let Ok(line) = to_line(&Notification::standalone(method, params)) {
            self.fanout(line);
        }
    }
}
