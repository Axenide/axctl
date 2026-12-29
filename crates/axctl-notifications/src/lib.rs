//! Notification daemon service: owns the `org.freedesktop.Notifications`
//! D-Bus name, active/history state, expiry timers, image caching, and
//! event listeners. The D-Bus server runs on a dedicated tokio thread;
//! the sync core API is used by the axctl server handlers.

pub(crate) mod dbus;
pub mod store;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const SERVICE_NAME: &str = "org.freedesktop.Notifications";
pub const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
pub const INTERFACE_ID: &str = "org.freedesktop.Notifications";
pub const MAX_IMAGE_SIZE: usize = 32 * 1024 * 1024;
pub const MAX_HISTORY: usize = 1000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    #[serde(rename = "identifier")]
    pub id: String,
    #[serde(rename = "text")]
    pub label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub id: u32,
    #[serde(rename = "appName")]
    pub app_name: String,
    #[serde(rename = "appIcon", default, skip_serializing_if = "String::is_empty")]
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub image: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    pub urgency: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(
        rename = "desktopEntry",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub desktop_entry: String,
    #[serde(
        rename = "replaceKey",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub replace_key: String,
    #[serde(
        rename = "ownerToken",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub owner_token: String,
    #[serde(
        rename = "historyPriority",
        default,
        skip_serializing_if = "is_zero_i64"
    )]
    pub history_priority: i64,
    pub time: i64,
    pub timeout: i32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub resident: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub transient: bool,
    pub popup: bool,
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    pub notification: Notification,
    #[serde(rename = "actionId", default, skip_serializing_if = "String::is_empty")]
    pub action_id: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub reason: u32,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

pub(crate) enum Emit {
    NotificationClosed { id: u32, reason: u32 },
    ActionInvoked { id: u32, action: String },
}

pub(crate) struct ListenerSlot {
    id: u64,
    sender: mpsc::SyncSender<Event>,
}

pub(crate) struct State {
    pub(crate) active: BTreeMap<u32, Notification>,
    pub(crate) history: Vec<Notification>,
    pub(crate) deadlines: HashMap<u32, Instant>,
    pub(crate) generations: HashMap<u32, u64>,
    pub(crate) remaining: HashMap<u32, Duration>,
    pub(crate) next_id: u32,
    pub(crate) persist_seq: u64,
    pub(crate) dnd: bool,
    pub(crate) closed: bool,
    pub(crate) status: String,
}

pub(crate) struct PersistLockState {
    pub(crate) last_written_seq: u64,
}

pub(crate) struct Core {
    pub(crate) state: Mutex<State>,
    pub(crate) listeners: Mutex<Vec<ListenerSlot>>,
    pub(crate) next_listener: AtomicU64,
    pub(crate) state_path: PathBuf,
    pub(crate) image_dir: PathBuf,
    pub(crate) emit_tx: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Emit>>>,
    pub(crate) persist_lock: Mutex<PersistLockState>,
    pub(crate) scheduler: store::Scheduler,
}

pub struct Service {
    pub(crate) core: Arc<Core>,
    server: Mutex<Option<dbus::ServerHandle>>,
}

impl Service {
    pub fn new() -> Result<Self, String> {
        Self::with_paths(default_state_path()?, default_image_dir()?)
    }

    pub fn with_paths(state_path: PathBuf, image_dir: PathBuf) -> Result<Self, String> {
        let service = Self {
            core: Arc::new(Core {
                state: Mutex::new(State {
                    active: BTreeMap::new(),
                    history: Vec::new(),
                    deadlines: HashMap::new(),
                    generations: HashMap::new(),
                    remaining: HashMap::new(),
                    next_id: 1,
                    persist_seq: 0,
                    dnd: false,
                    closed: false,
                    status: "stopped".to_string(),
                }),
                listeners: Mutex::new(Vec::new()),
                next_listener: AtomicU64::new(1),
                state_path,
                image_dir,
                emit_tx: Mutex::new(None),
                persist_lock: Mutex::new(PersistLockState {
                    last_written_seq: 0,
                }),
                scheduler: store::Scheduler::new(),
            }),
            server: Mutex::new(None),
        };
        service.load()?;
        Ok(service)
    }

    fn load(&self) -> Result<(), String> {
        store::load(&self.core)
    }

    pub fn status(&self) -> String {
        self.core.state.lock().unwrap().status.clone()
    }

    pub fn snapshot(&self) -> Vec<Notification> {
        self.core.state.lock().unwrap().history.clone()
    }

    pub fn active(&self) -> Vec<Notification> {
        let mut result: Vec<Notification> = self
            .core
            .state
            .lock()
            .unwrap()
            .active
            .values()
            .cloned()
            .collect();
        result.sort_by_key(|n| n.time);
        result
    }

    pub fn subscribe(&self) -> (mpsc::Receiver<Event>, Arc<dyn Fn() + Send + Sync>) {
        let (sender, receiver) = mpsc::sync_channel::<Event>(128);
        let id = self
            .core
            .next_listener
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        {
            let state = self.core.state.lock().unwrap();
            if state.closed {
                drop(state);
                drop(sender);
                return (receiver, Arc::new(|| {}));
            }
            self.core
                .listeners
                .lock()
                .unwrap()
                .push(ListenerSlot { id, sender });
        }
        let core = self.core.clone();
        let unsubscribe: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            core.listeners.lock().unwrap().retain(|slot| slot.id != id);
        });
        (receiver, unsubscribe)
    }

    pub fn start(&self) -> Result<(), String> {
        if std::env::var("AXCTL_NOTIFICATIONS").ok().as_deref() == Some("0") {
            self.core.state.lock().unwrap().status = "disabled".to_string();
            return Ok(());
        }
        let handle = dbus::start_server(self.core.clone())?;
        *self.server.lock().unwrap() = Some(handle);
        self.core.state.lock().unwrap().status = "available".to_string();
        Ok(())
    }

    pub fn close(&self) -> Result<(), String> {
        {
            let mut state = self.core.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.closed = true;
            state.deadlines.clear();
            state.generations.clear();
        }
        self.core.listeners.lock().unwrap().clear();
        if let Some(mut handle) = self.server.lock().unwrap().take() {
            handle.shutdown();
        }
        self.core.scheduler.shutdown();
        Ok(())
    }

    // --- operations delegated to store.rs ---

    pub fn notify_internal(&self, input: Notification) -> Result<u32, String> {
        store::notify_internal(&self.core, input)
    }

    pub fn dismiss(&self, id: u32) {
        store::close_notification(&self.core, id, 2);
    }

    pub fn close_user(&self, id: u32) {
        store::close_notification(&self.core, id, 2);
    }

    pub fn hide(&self, id: u32) {
        store::hide_notification(&self.core, id);
    }

    pub fn pause(&self, id: u32) {
        store::pause(&self.core, id);
    }

    pub fn resume(&self, id: u32) {
        store::resume(&self.core, id);
    }

    pub fn delete(&self, id: u32) {
        store::delete(&self.core, id);
    }

    pub fn clear_all(&self) -> Result<(), String> {
        for notification in self.active() {
            store::close_notification(&self.core, notification.id, 2);
        }
        self.clear_history()
    }

    pub fn clear_history(&self) -> Result<(), String> {
        store::clear_history(&self.core)
    }

    pub fn set_do_not_disturb(&self, enabled: bool) {
        store::set_do_not_disturb(&self.core, enabled);
    }

    pub fn do_not_disturb(&self) -> bool {
        self.core.state.lock().unwrap().dnd
    }

    pub fn invoke_action(&self, id: u32, action_id: &str) -> Result<(), String> {
        let notification = {
            let state = self.core.state.lock().unwrap();
            match state.active.get(&id) {
                Some(notification) => notification.clone(),
                None => {
                    return Err(format!("notification {id} is not active"));
                }
            }
        };
        if !notification.actions.iter().any(|a| a.id == action_id) {
            return Err(format!("unknown action \"{action_id}\""));
        }
        self.core.emit(Emit::ActionInvoked {
            id,
            action: action_id.to_string(),
        });
        store::publish(
            &self.core,
            Event {
                event_type: "action-invoked".to_string(),
                notification: notification.clone(),
                action_id: action_id.to_string(),
                reason: 0,
            },
        );
        if !notification.resident {
            store::close_notification(&self.core, id, 2);
        }
        Ok(())
    }
}

fn default_state_path() -> Result<PathBuf, String> {
    let state_home = match std::env::var("XDG_STATE_HOME") {
        Ok(value) if !value.is_empty() => value,
        _ => {
            let home = std::env::var("HOME").map_err(|_| "home directory not set".to_string())?;
            format!("{home}/.local/state")
        }
    };
    Ok(PathBuf::from(state_home)
        .join("axctl")
        .join("notifications.json"))
}

fn default_image_dir() -> Result<PathBuf, String> {
    let cache_home = match std::env::var("XDG_CACHE_HOME") {
        Ok(value) if !value.is_empty() => value,
        _ => {
            let home = std::env::var("HOME").map_err(|_| "home directory not set".to_string())?;
            format!("{home}/.cache")
        }
    };
    Ok(PathBuf::from(cache_home).join("axctl/notifications/images"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn test_service() -> (Service, std::path::PathBuf) {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "axctl-notifications-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let service =
            Service::with_paths(dir.join("notifications.json"), dir.join("images")).unwrap();
        (service, dir)
    }

    fn input(summary: &str) -> Notification {
        Notification {
            app_name: "test".into(),
            summary: summary.into(),
            body: "body".into(),
            urgency: 1,
            timeout: 0,
            popup: true,
            ..Default::default()
        }
    }

    #[test]
    fn insert_replace_and_history_cap() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let id1 = service.notify_internal(input("one")).unwrap();
        let event = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(event.event_type, "received");
        assert_eq!(event.notification.id, id1);

        let id2 = service.notify_internal(input("two")).unwrap();
        assert_ne!(id1, id2);
        assert_eq!(service.active().len(), 2);
        assert_eq!(service.snapshot().len(), 2);

        // Replace via explicit internal insert with same id semantics:
        // NotifyInternal with same ReplaceKey replaces.
        let mut replacement = input("one-v2");
        replacement.replace_key = "k".into();
        let id3 = service.notify_internal(replacement.clone()).unwrap();
        let mut replacement2 = input("one-v3");
        replacement2.replace_key = "k".into();
        let id4 = service.notify_internal(replacement2).unwrap();
        assert_eq!(id3, id4);
        assert_eq!(service.snapshot().len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dismiss_pause_resume_delete() {
        let (service, dir) = test_service();
        let id = service
            .notify_internal(Notification {
                timeout: 60_000,
                ..input("timed")
            })
            .unwrap();
        service.pause(id);
        service.resume(id);
        assert_eq!(service.active().len(), 1);
        service.dismiss(id);
        assert!(service.active().is_empty());
        assert_eq!(service.snapshot().len(), 1);
        service.delete(id);
        assert!(service.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_timer_hides_actionable_notification_without_closing() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut with_action = input("wait");
        with_action.timeout = 30;
        with_action.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let id = service.notify_internal(with_action).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received.event_type, "received");
        let hidden = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(hidden.event_type, "popup-hidden");
        assert_eq!(hidden.notification.id, id);
        assert!(!hidden.notification.popup);
        assert_eq!(service.active().len(), 1);
        assert!(!service.active()[0].popup);
        assert_eq!(service.snapshot().len(), 1);
        assert!(!service.snapshot()[0].popup);
        service.invoke_action(id, "open").unwrap();
        assert!(service.active().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_timer_closes_plain_notification() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let id = service
            .notify_internal(Notification {
                timeout: 30,
                ..input("plain")
            })
            .unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received.event_type, "received");
        let closed = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 1);
        assert_eq!(closed.notification.id, id);
        assert!(service.active().is_empty());
        assert_eq!(service.snapshot().len(), 1);
        assert!(!service.snapshot()[0].popup);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hide_keeps_session_actionable() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut with_action = input("hide");
        with_action.timeout = 60_000;
        with_action.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let id = service.notify_internal(with_action).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received.event_type, "received");
        service.hide(id);
        let hidden = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(hidden.event_type, "popup-hidden");
        assert_eq!(service.active().len(), 1);
        assert!(!service.active()[0].popup);
        service.invoke_action(id, "open").unwrap();
        assert!(service.active().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dnd_suppresses_popup_and_persists() {
        let (service, dir) = test_service();
        service.set_do_not_disturb(true);
        let id = service.notify_internal(input("quiet")).unwrap();
        let active = service.active();
        assert_eq!(active[0].id, id);
        assert!(!active[0].popup);
        // Reload from disk retains history + DND but clears popup flags.
        let reloaded =
            Service::with_paths(dir.join("notifications.json"), dir.join("images")).unwrap();
        assert!(reloaded.do_not_disturb());
        assert_eq!(reloaded.snapshot().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invoke_action_checks_and_closes() {
        let (service, dir) = test_service();
        let mut with_action = input("act");
        with_action.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let id = service.notify_internal(with_action).unwrap();
        assert!(service.invoke_action(id, "missing").is_err());
        service.invoke_action(id, "open").unwrap();
        assert!(service.active().is_empty());
        assert!(service.invoke_action(id, "open").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

impl Core {
    pub(crate) fn emit(&self, emit: Emit) {
        if let Some(sender) = self.emit_tx.lock().unwrap().as_ref() {
            let _ = sender.send(emit);
        }
    }
}
