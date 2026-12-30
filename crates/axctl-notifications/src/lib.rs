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
pub const MAX_ACTIVE_NOTIFICATIONS: usize = 1000;

#[derive(Debug)]
pub enum NotificationError {
    NotFound(u32),
    NotActive(u32),
    UnknownAction(String),
    Closed,
    Persistence(String),
    TooManyActive,
    EmptyActionId,
    DuplicateActionId(String),
}

impl std::fmt::Display for NotificationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "notification not found: {id}"),
            Self::NotActive(id) => write!(f, "notification {id} is not active"),
            Self::UnknownAction(action) => write!(f, "unknown action \"{action}\""),
            Self::Closed => write!(f, "notification service is closed"),
            Self::Persistence(error) => write!(f, "{error}"),
            Self::TooManyActive => write!(f, "too many active notifications"),
            Self::EmptyActionId => write!(f, "empty action identifier"),
            Self::DuplicateActionId(id) => write!(f, "duplicate action \"{id}\""),
        }
    }
}

impl std::error::Error for NotificationError {}

impl From<String> for NotificationError {
    fn from(error: String) -> Self {
        Self::Persistence(error)
    }
}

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

pub trait HistoryKeyProvider: Send + Sync {
    fn history_key(&self, allow_create: bool) -> Result<Vec<u8>, String>;
}

struct SecretServiceKeyProvider;

impl HistoryKeyProvider for SecretServiceKeyProvider {
    fn history_key(&self, allow_create: bool) -> Result<Vec<u8>, String> {
        axctl_secrets::secret_key("notification-history-key-v1", allow_create)
            .map_err(|e| e.to_string())
    }
}

pub(crate) enum KeyState {
    Unknown,
    Available(Vec<u8>),
    Unavailable { at: Instant, msg: String },
}

pub(crate) struct KeyCacheState {
    pub(crate) state: KeyState,
    pub(crate) pending_ciphertext: bool,
    pub(crate) persistence_blocked: bool,
    pub(crate) state_lock_blocked: bool,
}

pub(crate) struct Core {
    pub(crate) state: Mutex<State>,
    pub(crate) listeners: Mutex<Vec<ListenerSlot>>,
    pub(crate) next_listener: AtomicU64,
    pub(crate) state_path: PathBuf,
    pub(crate) image_dir: PathBuf,
    pub(crate) image_serve_dir: PathBuf,
    pub(crate) emit_tx: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Emit>>>,
    pub(crate) persist_lock: Mutex<PersistLockState>,
    pub(crate) mutation_lock: Mutex<()>,
    pub(crate) scheduler: store::Scheduler,
    pub(crate) key_provider: Arc<dyn HistoryKeyProvider>,
    pub(crate) key_cache: Mutex<KeyCacheState>,
    pub(crate) _state_lock: Option<std::fs::File>,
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
        Self::with_paths_and_key_provider(state_path, image_dir, Arc::new(SecretServiceKeyProvider))
    }

    pub fn with_paths_and_key_provider(
        state_path: PathBuf,
        image_dir: PathBuf,
        key_provider: Arc<dyn HistoryKeyProvider>,
    ) -> Result<Self, String> {
        let serve_dir = default_serve_dir(&image_dir);
        Self::with_paths_and_key_provider_and_serve_dir(
            state_path,
            image_dir,
            serve_dir,
            key_provider,
        )
    }

    pub fn with_paths_and_key_provider_and_serve_dir(
        state_path: PathBuf,
        image_dir: PathBuf,
        image_serve_dir: PathBuf,
        key_provider: Arc<dyn HistoryKeyProvider>,
    ) -> Result<Self, String> {
        let (state_lock_file, state_lock_blocked) = store::open_state_lock(&state_path);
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
                image_serve_dir,
                emit_tx: Mutex::new(None),
                persist_lock: Mutex::new(PersistLockState {
                    last_written_seq: 0,
                }),
                mutation_lock: Mutex::new(()),
                scheduler: store::Scheduler::new(),
                key_provider,
                key_cache: Mutex::new(KeyCacheState {
                    state: KeyState::Unknown,
                    pending_ciphertext: false,
                    persistence_blocked: false,
                    state_lock_blocked,
                }),
                _state_lock: state_lock_file,
            }),
            server: Mutex::new(None),
        };
        service.load();
        Ok(service)
    }

    fn load(&self) {
        store::load(&self.core);
        store::sweep_serve_dir(&self.core);
        store::migrate_legacy_images(&self.core);
        store::gc_unreferenced_images(&self.core);
    }

    pub fn status(&self) -> String {
        self.core.state.lock().unwrap().status.clone()
    }

    pub fn persistence_status(&self) -> (String, String) {
        let cache = self.core.key_cache.lock().unwrap();
        if cache.pending_ciphertext {
            return (
                "degraded".to_string(),
                "persisted history is locked; unlock the keyring and restart the daemon"
                    .to_string(),
            );
        }
        if cache.state_lock_blocked {
            return (
                "degraded".to_string(),
                "another axctl daemon owns the notification history".to_string(),
            );
        }
        if cache.persistence_blocked {
            return (
                "degraded".to_string(),
                "persisted history path is not a private regular file or directory".to_string(),
            );
        }
        match &cache.state {
            KeyState::Available(_) => ("encrypted".to_string(), String::new()),
            KeyState::Unavailable { msg, .. } => ("degraded".to_string(), msg.clone()),
            KeyState::Unknown => (
                "degraded".to_string(),
                "encryption key not acquired yet".to_string(),
            ),
        }
    }

    pub fn snapshot(&self) -> Vec<Notification> {
        let mut result = self.core.state.lock().unwrap().history.clone();
        for notification in &mut result {
            store::resolve_image_for_serve(&self.core, notification);
        }
        result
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
        for notification in &mut result {
            store::resolve_image_for_serve(&self.core, notification);
        }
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
            let _guard = self.core.mutation_lock.lock().unwrap();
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

    pub fn notify_internal(&self, input: Notification) -> Result<u32, NotificationError> {
        store::notify_internal(&self.core, input)
    }

    pub fn dismiss(&self, id: u32) -> Result<(), NotificationError> {
        if store::close_notification(&self.core, id, 2)? {
            Ok(())
        } else {
            Err(NotificationError::NotFound(id))
        }
    }

    pub fn close_user(&self, id: u32) -> Result<(), NotificationError> {
        self.dismiss(id)
    }

    pub fn pause(&self, id: u32) -> Result<(), NotificationError> {
        store::pause(&self.core, id)
    }

    pub fn resume(&self, id: u32) -> Result<(), NotificationError> {
        store::resume(&self.core, id)
    }

    pub fn delete(&self, id: u32) -> Result<(), NotificationError> {
        store::delete(&self.core, id)
    }

    pub fn clear_all(&self) -> Result<(), NotificationError> {
        store::clear_all(&self.core)
    }

    pub fn clear_history(&self) -> Result<(), NotificationError> {
        store::clear_history(&self.core)
    }

    pub fn set_do_not_disturb(&self, enabled: bool) -> Result<(), NotificationError> {
        store::set_do_not_disturb(&self.core, enabled)
    }

    pub fn do_not_disturb(&self) -> bool {
        self.core.state.lock().unwrap().dnd
    }

    pub fn invoke_action(&self, id: u32, action_id: &str) -> Result<(), NotificationError> {
        store::invoke_action(&self.core, id, action_id)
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

fn default_serve_dir(image_dir: &std::path::Path) -> PathBuf {
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime_dir.is_empty() {
            return PathBuf::from(runtime_dir)
                .join("axctl-notifications")
                .join("images");
        }
    }
    match image_dir.parent() {
        Some(parent) => parent.join("serve-images"),
        None => PathBuf::from("serve-images"),
    }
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

    const FIXED_HISTORY_KEY: [u8; 32] = [7; 32];

    struct FixedKeyProvider(Vec<u8>);

    impl HistoryKeyProvider for FixedKeyProvider {
        fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
            Ok(self.0.clone())
        }
    }

    struct FailingKeyProvider(String);

    impl HistoryKeyProvider for FailingKeyProvider {
        fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
            Err(self.0.clone())
        }
    }

    struct MutableKeyProvider(Arc<Mutex<Option<Vec<u8>>>>);

    impl HistoryKeyProvider for MutableKeyProvider {
        fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
            match &*self.0.lock().unwrap() {
                Some(key) => Ok(key.clone()),
                None => Err("desktop keyring locked".to_string()),
            }
        }
    }

    fn fixed_provider() -> Arc<FixedKeyProvider> {
        Arc::new(FixedKeyProvider(FIXED_HISTORY_KEY.to_vec()))
    }

    fn service_at(dir: &std::path::Path, provider: Arc<dyn HistoryKeyProvider>) -> Service {
        Service::with_paths_and_key_provider_and_serve_dir(
            dir.join("notifications.json"),
            dir.join("images"),
            dir.join("serve-images"),
            provider,
        )
        .unwrap()
    }

    fn decrypted_state_text(dir: &std::path::Path) -> String {
        let bytes = std::fs::read(dir.join("notifications.json")).unwrap();
        let plain = store::decrypt_state(&FIXED_HISTORY_KEY, &bytes).unwrap();
        String::from_utf8(plain).unwrap()
    }

    fn test_service() -> (Service, std::path::PathBuf) {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "axctl-notifications-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let service = service_at(&dir, fixed_provider());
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

    fn assert_no_event(receiver: &mpsc::Receiver<Event>) {
        assert!(matches!(
            receiver.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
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
        service.pause(id).unwrap();
        service.resume(id).unwrap();
        assert_eq!(service.active().len(), 1);
        service.dismiss(id).unwrap();
        assert!(service.active().is_empty());
        assert_eq!(service.snapshot().len(), 1);
        service.delete(id).unwrap();
        assert!(service.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn popup_timer_closes_actionable_notification() {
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
        let closed = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 1);
        assert_eq!(closed.notification.id, id);
        assert!(service.active().is_empty());
        assert_eq!(service.snapshot().len(), 1);
        assert!(!service.snapshot()[0].popup);
        assert!(service.invoke_action(id, "open").is_err());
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
    fn pause_holds_actionable_notification_open() {
        let (service, dir) = test_service();
        let mut with_action = input("held");
        with_action.timeout = 60_000;
        with_action.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let id = service.notify_internal(with_action).unwrap();
        service.pause(id).unwrap();
        assert_eq!(service.active().len(), 1);
        assert!(service.active()[0].popup);
        service.invoke_action(id, "open").unwrap();
        assert!(service.active().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dnd_suppresses_popup_and_persists() {
        let (service, dir) = test_service();
        service.set_do_not_disturb(true).unwrap();
        let id = service.notify_internal(input("quiet")).unwrap();
        let active = service.active();
        assert_eq!(active[0].id, id);
        assert!(!active[0].popup);
        // Reload from disk retains history + DND but clears popup flags.
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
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

    #[test]
    fn invoke_action_orders_events_and_resident_stays_active() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut resident = input("resident");
        resident.resident = true;
        resident.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let resident_id = service.notify_internal(resident).unwrap();
        receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        service.invoke_action(resident_id, "open").unwrap();
        let event = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(event.event_type, "action-invoked");
        assert_eq!(event.notification.id, resident_id);
        assert_eq!(service.active().len(), 1);
        service.dismiss(resident_id).unwrap();
        receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        let mut plain = input("plain");
        plain.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let plain_id = service.notify_internal(plain).unwrap();
        receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        service.invoke_action(plain_id, "open").unwrap();
        let action = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(action.event_type, "action-invoked");
        let closed = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 2);
        assert_eq!(closed.notification.id, plain_id);
        assert!(service.active().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_ids_return_not_found_and_emit_no_event() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        for result in [
            service.dismiss(999),
            service.close_user(999),
            service.pause(999),
            service.resume(999),
            service.delete(999),
        ] {
            assert_eq!(
                result.unwrap_err().to_string(),
                "notification not found: 999"
            );
        }
        assert_no_event(&receiver);
        assert!(service.active().is_empty());
        assert!(service.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_resume_without_deadline_are_noops() {
        let (service, dir) = test_service();
        let id = service.notify_internal(input("no-timer")).unwrap();
        service.pause(id).unwrap();
        service.resume(id).unwrap();
        assert_eq!(service.active().len(), 1);
        service.pause(id).unwrap();
        service.resume(id).unwrap();
        assert_eq!(service.active().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_active_emits_closed_then_deleted() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let id = service.notify_internal(input("delete-me")).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(received.event_type, "received");
        service.delete(id).unwrap();
        let closed = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 2);
        assert_eq!(closed.notification.id, id);
        let deleted = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(deleted.event_type, "deleted");
        assert_eq!(deleted.notification.id, id);
        assert!(service.active().is_empty());
        assert!(service.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_notification_is_active_but_not_persisted() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut transient = input("transient");
        transient.timeout = 30;
        transient.transient = true;
        let id = service.notify_internal(transient).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(received.event_type, "received");
        assert!(received.notification.transient);
        assert_eq!(service.active().len(), 1);
        assert!(service.snapshot().is_empty());
        let reloaded = service_at(&dir, fixed_provider());
        assert!(reloaded.snapshot().is_empty());
        drop(reloaded);
        let closed = receiver.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 1);
        assert_eq!(closed.notification.id, id);
        assert!(service.active().is_empty());
        assert!(service.snapshot().is_empty());
        let reloaded = service_at(&dir, fixed_provider());
        assert!(reloaded.snapshot().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn transient_replacement_removes_history_slot() {
        let (service, dir) = test_service();
        let mut normal = input("normal");
        normal.replace_key = "k".into();
        let id = service.notify_internal(normal).unwrap();
        assert_eq!(service.snapshot().len(), 1);
        let mut transient = input("transient-v2");
        transient.replace_key = "k".into();
        transient.transient = true;
        assert_eq!(service.notify_internal(transient).unwrap(), id);
        assert_eq!(service.active().len(), 1);
        assert!(service.active()[0].transient);
        assert!(service.snapshot().is_empty());
        let mut back = input("normal-v3");
        back.replace_key = "k".into();
        assert_eq!(service.notify_internal(back).unwrap(), id);
        assert_eq!(service.snapshot().len(), 1);
        assert_eq!(service.snapshot()[0].summary, "normal-v3");
        service.dismiss(id).unwrap();
        assert_eq!(service.snapshot().len(), 1);
        service.delete(id).unwrap();
        assert!(service.snapshot().is_empty());
        let mut transient_only = input("transient-only");
        transient_only.transient = true;
        let transient_id = service.notify_internal(transient_only).unwrap();
        service.dismiss(transient_id).unwrap();
        assert_eq!(
            service.delete(transient_id).unwrap_err().to_string(),
            format!("notification not found: {transient_id}")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_replace_key_notifications_collapse_to_one() {
        let (service, dir) = test_service();
        let mut first = input("first");
        first.replace_key = "k".into();
        let mut second = input("second");
        second.replace_key = "k".into();
        let ids: Vec<u32> = std::thread::scope(|scope| {
            let first_handle = scope.spawn(|| service.notify_internal(first));
            let second_handle = scope.spawn(|| service.notify_internal(second));
            vec![
                first_handle.join().unwrap().unwrap(),
                second_handle.join().unwrap().unwrap(),
            ]
        });
        assert_eq!(ids[0], ids[1]);
        assert_eq!(service.active().len(), 1);
        assert_eq!(service.snapshot().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_state_file_is_quarantined_and_service_starts_empty() {
        let (service, dir) = test_service();
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("notifications.json");
        std::fs::write(&state_path, b"not json {{{").unwrap();
        let service = service_at(&dir, fixed_provider());
        assert!(service.snapshot().is_empty());
        assert!(!service.do_not_disturb());
        assert_eq!(
            std::fs::read(dir.join("notifications.json.corrupt")).unwrap(),
            b"not json {{{"
        );
        assert!(!state_path.exists());
        let id = service.notify_internal(input("fresh")).unwrap();
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        assert_eq!(reloaded.snapshot().len(), 1);
        assert_eq!(reloaded.snapshot()[0].id, id);
        drop(reloaded);
        std::fs::write(&state_path, b"garbage again").unwrap();
        let service = service_at(&dir, fixed_provider());
        assert!(service.snapshot().is_empty());
        assert_eq!(
            std::fs::read(dir.join("notifications.json.corrupt")).unwrap(),
            b"not json {{{"
        );
        assert_eq!(
            std::fs::read(dir.join("notifications.json.corrupt-1")).unwrap(),
            b"garbage again"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversize_state_file_is_quarantined() {
        let (service, dir) = test_service();
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_path = dir.join("notifications.json");
        std::fs::File::create(&state_path)
            .unwrap()
            .set_len(64 * 1024 * 1024 + 1)
            .unwrap();
        let service = service_at(&dir, fixed_provider());
        assert!(service.snapshot().is_empty());
        assert!(!service.do_not_disturb());
        assert_eq!(
            std::fs::metadata(dir.join("notifications.json.corrupt"))
                .unwrap()
                .len(),
            64 * 1024 * 1024 + 1
        );
        assert!(!state_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persistence_failure_rolls_back_without_events() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut initial = input("initial");
        initial.actions = vec![Action {
            id: "open".into(),
            label: "Open".into(),
        }];
        let id = service.notify_internal(initial).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(received.event_type, "received");
        assert!(dir.join("notifications.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, b"blocked").unwrap();
        assert!(service.notify_internal(input("failed")).is_err());
        assert_no_event(&receiver);
        assert_eq!(service.active().len(), 1);
        assert_eq!(service.active()[0].id, id);
        assert_eq!(service.snapshot().len(), 1);
        assert!(service.invoke_action(id, "open").is_err());
        assert_no_event(&receiver);
        assert_eq!(service.active().len(), 1);
        assert!(service.set_do_not_disturb(true).is_err());
        assert!(!service.do_not_disturb());
        assert_no_event(&receiver);
        assert!(service.dismiss(id).is_err());
        assert_eq!(service.active().len(), 1);
        assert_no_event(&receiver);
        assert!(service.delete(id).is_err());
        assert_eq!(service.snapshot().len(), 1);
        assert_no_event(&receiver);
        assert!(service.clear_history().is_err());
        assert_eq!(service.snapshot().len(), 1);
        assert_no_event(&receiver);
        assert!(service.clear_all().is_err());
        assert_eq!(service.active().len(), 1);
        assert_eq!(service.snapshot().len(), 1);
        assert_no_event(&receiver);
        std::fs::remove_file(&dir).unwrap();
        let id2 = service.notify_internal(input("after")).unwrap();
        assert_eq!(id2, id + 1);
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(received.event_type, "received");
        assert_eq!(received.notification.id, id2);
        service.dismiss(id).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_image_path_is_cached_and_resolved_on_serve() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\npayload";
        let source = dir.join("source.png");
        let source_str = source.to_string_lossy().into_owned();
        std::fs::write(&source, bytes).unwrap();
        let (receiver, _unsub) = service.subscribe();
        let mut input = input("pic");
        input.image = source_str.clone();
        let id = service.notify_internal(input).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        let resolved = std::path::Path::new(&received.notification.image);
        assert_eq!(resolved.parent(), Some(dir.join("serve-images").as_path()));
        assert!(resolved.is_file());
        assert_eq!(std::fs::read(resolved).unwrap(), bytes);
        let bare = resolved.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(service.active()[0].image, received.notification.image);
        assert_eq!(service.snapshot()[0].image, received.notification.image);
        assert_eq!(service.core.state.lock().unwrap().history[0].image, bare);
        let json = decrypted_state_text(&dir);
        assert!(json.contains(&bare), "{json}");
        assert!(!json.contains(&source_str), "{json}");
        std::fs::remove_file(&source).unwrap();
        assert!(resolved.exists());
        assert!(std::path::Path::new(&service.snapshot()[0].image).exists());
        service.dismiss(id).unwrap();
        let closed = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(closed.notification.image, received.notification.image);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bare_image_name_without_cache_file_stays_raw_on_serve() {
        let (service, dir) = test_service();
        let mut input = input("bare-icon");
        input.image = "some-icon-name.png".to_string();
        service.notify_internal(input).unwrap();
        assert_eq!(service.snapshot()[0].image, "some-icon-name.png");
        assert_eq!(service.active()[0].image, "some-icon-name.png");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_migration_reduces_already_cached_absolute_path() {
        let (service, dir) = test_service();
        let mut input = input("legacy");
        input.image = "legacy.png".into();
        service.notify_internal(input).unwrap();
        drop(service);
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("legacy.png"), b"\x89PNG\r\n\x1a\npayload").unwrap();
        let absolute = images.join("legacy.png").to_string_lossy().into_owned();
        let state_path = dir.join("notifications.json");
        let json = decrypted_state_text(&dir);
        std::fs::write(
            &state_path,
            json.replace("\"legacy.png\"", &format!("\"{absolute}\"")),
        )
        .unwrap();
        let service = service_at(&dir, fixed_provider());
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        assert_ne!(bare, "legacy.png");
        assert!(bare.ends_with(".png"), "{bare}");
        assert!(!bare.contains('/'), "{bare}");
        assert!(!images.join("legacy.png").exists());
        assert!(
            std::fs::read(images.join(&bare))
                .unwrap()
                .starts_with(b"AXI1")
        );
        let resolved = service.snapshot()[0].image.clone();
        assert_eq!(
            resolved,
            dir.join("serve-images").join(&bare).to_string_lossy()
        );
        assert_eq!(
            std::fs::read(&resolved).unwrap(),
            b"\x89PNG\r\n\x1a\npayload"
        );
        let migrated = decrypted_state_text(&dir);
        assert!(migrated.contains(&bare), "{migrated}");
        assert!(!migrated.contains("\"legacy.png\""), "{migrated}");
        assert!(!migrated.contains(&absolute), "{migrated}");
        service.set_do_not_disturb(true).unwrap();
        assert!(!decrypted_state_text(&dir).contains(&absolute));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_migration_caches_external_legacy_image() {
        let (service, dir) = test_service();
        let mut input = input("legacy-external");
        input.image = "placeholder.png".into();
        service.notify_internal(input).unwrap();
        drop(service);
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\nexternal";
        let external = dir.join("external.png");
        let external_str = external.to_string_lossy().into_owned();
        std::fs::write(&external, bytes).unwrap();
        let state_path = dir.join("notifications.json");
        let json = decrypted_state_text(&dir);
        std::fs::write(
            &state_path,
            json.replace("\"placeholder.png\"", &format!("\"{external_str}\"")),
        )
        .unwrap();
        let service = service_at(&dir, fixed_provider());
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        assert!(bare.ends_with(".png"), "{bare}");
        assert!(!bare.contains('/'), "{bare}");
        let migrated = decrypted_state_text(&dir);
        assert!(migrated.contains(&bare), "{migrated}");
        assert!(!migrated.contains(&external_str), "{migrated}");
        let resolved = service.snapshot()[0].image.clone();
        assert_eq!(std::fs::read(&resolved).unwrap(), bytes);
        std::fs::remove_file(&external).unwrap();
        assert!(std::path::Path::new(&resolved).exists());
        assert!(std::path::Path::new(&service.snapshot()[0].image).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gc_removes_sole_reference_and_keeps_shared_image() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("shared.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\nshared").unwrap();
        let mut first = input("one");
        first.image = source.to_string_lossy().into_owned();
        let mut second = input("two");
        second.image = source.to_string_lossy().into_owned();
        let id1 = service.notify_internal(first).unwrap();
        let id2 = service.notify_internal(second).unwrap();
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        assert_eq!(service.core.state.lock().unwrap().history[1].image, bare);
        let cached = dir.join("images").join(&bare);
        assert!(cached.is_file());
        let _ = service.snapshot();
        let serve = dir.join("serve-images").join(&bare);
        assert!(serve.is_file());
        service.delete(id1).unwrap();
        store::gc_unreferenced_images_at(
            &service.core,
            std::time::SystemTime::now() + Duration::from_secs(3600),
        );
        assert!(cached.exists());
        assert!(serve.exists());
        service.delete(id2).unwrap();
        assert!(cached.exists());
        assert!(!serve.exists());
        store::gc_unreferenced_images_at(
            &service.core,
            std::time::SystemTime::now() + Duration::from_secs(3600),
        );
        assert!(!cached.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn encrypted_roundtrip_and_wrong_key_quarantines() {
        let (service, dir) = test_service();
        service.notify_internal(input("secret")).unwrap();
        let state_path = dir.join("notifications.json");
        let bytes = std::fs::read(&state_path).unwrap();
        assert!(bytes.starts_with(b"AXN1"), "{bytes:?}");
        assert_eq!(bytes[4], 1);
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes).is_err());
        assert!(decrypted_state_text(&dir).contains("\"version\": 1"));
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        assert_eq!(reloaded.snapshot().len(), 1);
        assert_eq!(reloaded.snapshot()[0].summary, "secret");
        drop(reloaded);
        let wrong = service_at(&dir, Arc::new(FixedKeyProvider(vec![9u8; 32])));
        assert!(wrong.snapshot().is_empty());
        assert!(dir.join("notifications.json.corrupt").exists());
        wrong.notify_internal(input("fresh")).unwrap();
        assert!(std::fs::read(&state_path).unwrap().starts_with(b"AXN1"));
        assert_eq!(wrong.snapshot().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_plaintext_first_save_encrypts() {
        let (service, dir) = test_service();
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = serde_json::json!({
            "history": [{
                "id": 41, "appName": "test", "summary": "old", "body": "b",
                "urgency": 1, "time": 123, "timeout": 0, "popup": true
            }],
            "dnd": true
        });
        let state_path = dir.join("notifications.json");
        std::fs::write(&state_path, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();
        let service = service_at(&dir, fixed_provider());
        assert_eq!(service.snapshot().len(), 1);
        assert_eq!(service.snapshot()[0].summary, "old");
        assert!(service.do_not_disturb());
        service.notify_internal(input("new")).unwrap();
        assert!(std::fs::read(&state_path).unwrap().starts_with(b"AXN1"));
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        let snapshot = reloaded.snapshot();
        let summaries: Vec<&str> = snapshot.iter().map(|n| n.summary.as_str()).collect();
        assert!(summaries.contains(&"old"), "{summaries:?}");
        assert!(summaries.contains(&"new"), "{summaries:?}");
        assert!(reloaded.do_not_disturb());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tampered_ciphertext_is_quarantined() {
        let (service, dir) = test_service();
        service.notify_internal(input("keep")).unwrap();
        let state_path = dir.join("notifications.json");
        let mut tampered = std::fs::read(&state_path).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        std::fs::write(&state_path, &tampered).unwrap();
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        assert!(reloaded.snapshot().is_empty());
        assert_eq!(
            std::fs::read(dir.join("notifications.json.corrupt")).unwrap(),
            tampered
        );
        reloaded.notify_internal(input("fresh")).unwrap();
        assert!(std::fs::read(&state_path).unwrap().starts_with(b"AXN1"));
        drop(reloaded);
        let reloaded = service_at(&dir, fixed_provider());
        assert_eq!(reloaded.snapshot().len(), 1);
        assert_eq!(reloaded.snapshot()[0].summary, "fresh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn degraded_no_key_persists_nothing_then_recovers() {
        let (_seed, dir) = test_service();
        drop(_seed);
        let key_slot = Arc::new(Mutex::new(None));
        let provider: Arc<dyn HistoryKeyProvider> = Arc::new(MutableKeyProvider(key_slot.clone()));
        let service = service_at(&dir, provider);
        let (receiver, _unsub) = service.subscribe();
        service.notify_internal(input("first")).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(received.event_type, "received");
        assert!(!dir.join("notifications.json").exists());
        assert_eq!(
            service.persistence_status(),
            ("degraded".to_string(), "desktop keyring locked".to_string())
        );
        assert_eq!(service.active().len(), 1);
        assert_eq!(service.snapshot().len(), 1);
        *key_slot.lock().unwrap() = Some(FIXED_HISTORY_KEY.to_vec());
        {
            let mut cache = service.core.key_cache.lock().unwrap();
            if let KeyState::Unavailable { at, .. } = &mut cache.state {
                *at = Instant::now() - Duration::from_secs(31);
            }
        }
        service.notify_internal(input("second")).unwrap();
        assert!(
            std::fs::read(dir.join("notifications.json"))
                .unwrap()
                .starts_with(b"AXN1")
        );
        assert_eq!(
            service.persistence_status(),
            ("encrypted".to_string(), String::new())
        );
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        let snapshot = reloaded.snapshot();
        let summaries: Vec<&str> = snapshot.iter().map(|n| n.summary.as_str()).collect();
        assert!(summaries.contains(&"first"), "{summaries:?}");
        assert!(summaries.contains(&"second"), "{summaries:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_ciphertext_locked_at_load_is_never_overwritten() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let mut original_input = input("original");
        original_input.image = source.to_string_lossy().into_owned();
        service.notify_internal(original_input).unwrap();
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        let cached = dir.join("images").join(&bare);
        assert!(cached.is_file());
        drop(service);
        let state_path = dir.join("notifications.json");
        let ciphertext = std::fs::read(&state_path).unwrap();
        assert!(ciphertext.starts_with(b"AXN1"));
        let pending = service_at(
            &dir,
            Arc::new(FailingKeyProvider("desktop keyring locked".to_string())),
        );
        assert!(pending.snapshot().is_empty());
        assert_eq!(std::fs::read(&state_path).unwrap(), ciphertext);
        assert!(!dir.join("notifications.json.corrupt").exists());
        assert_eq!(
            pending.persistence_status(),
            (
                "degraded".to_string(),
                "persisted history is locked; unlock the keyring and restart the daemon"
                    .to_string()
            )
        );
        pending.notify_internal(input("memory-only")).unwrap();
        assert_eq!(std::fs::read(&state_path).unwrap(), ciphertext);
        store::gc_unreferenced_images_at(
            &pending.core,
            std::time::SystemTime::now() + Duration::from_secs(3600),
        );
        assert!(cached.exists());
        drop(pending);
        let restored = service_at(&dir, fixed_provider());
        assert_eq!(restored.snapshot().len(), 1);
        assert_eq!(restored.snapshot()[0].summary, "original");
        assert_eq!(
            restored.snapshot()[0].image,
            dir.join("serve-images").join(&bare).to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_state_file_repair_and_symlink_quarantine() {
        use std::os::unix::fs::PermissionsExt;
        let (_seed, dir) = test_service();
        drop(_seed);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let legacy = serde_json::json!({
            "history": [{
                "id": 41, "appName": "test", "summary": "old", "body": "b",
                "urgency": 1, "time": 123, "timeout": 0, "popup": true
            }],
            "dnd": false
        });
        let legacy_bytes = serde_json::to_string_pretty(&legacy).unwrap().into_bytes();
        let state_path = dir.join("notifications.json");
        std::fs::write(&state_path, &legacy_bytes).unwrap();
        std::fs::set_permissions(&state_path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let service = service_at(&dir, fixed_provider());
        assert_eq!(service.snapshot().len(), 1);
        assert_eq!(
            std::fs::metadata(&state_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(service);
        std::fs::remove_file(&state_path).unwrap();
        let target = dir.join("real.json");
        std::fs::write(&target, &legacy_bytes).unwrap();
        std::os::unix::fs::symlink(&target, &state_path).unwrap();
        let service = service_at(&dir, fixed_provider());
        assert!(service.snapshot().is_empty());
        let corrupt = dir.join("notifications.json.corrupt");
        assert!(
            std::fs::symlink_metadata(&corrupt)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(&target).unwrap(), legacy_bytes);
        service.notify_internal(input("fresh")).unwrap();
        assert!(
            std::fs::symlink_metadata(&state_path)
                .unwrap()
                .file_type()
                .is_file()
        );
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        assert_eq!(reloaded.snapshot().len(), 1);
        assert_eq!(reloaded.snapshot()[0].summary, "fresh");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_file_mode_repair_at_startup() {
        use std::os::unix::fs::PermissionsExt;
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let mut input = input("pic");
        input.image = source.to_string_lossy().into_owned();
        service.notify_internal(input).unwrap();
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        let cached = dir.join("images").join(&bare);
        assert_eq!(
            std::fs::metadata(&cached).unwrap().permissions().mode() & 0o777,
            0o600
        );
        std::fs::set_permissions(&cached, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(service);
        let reloaded = service_at(&dir, fixed_provider());
        assert_eq!(
            std::fs::metadata(&cached).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            reloaded.snapshot()[0].image,
            dir.join("serve-images").join(&bare).to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn degraded_key_leaves_external_image_path_raw() {
        let (_seed, dir) = test_service();
        drop(_seed);
        let service = service_at(
            &dir,
            Arc::new(FailingKeyProvider("desktop keyring locked".to_string())),
        );
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        let source_str = source.to_string_lossy().into_owned();
        std::fs::write(&source, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let mut input = input("pic");
        input.image = source_str.clone();
        service.notify_internal(input).unwrap();
        assert_eq!(
            service.core.state.lock().unwrap().history[0].image,
            source_str
        );
        assert_eq!(service.snapshot()[0].image, source_str);
        assert!(!dir.join("images").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_key_serve_falls_back_to_encrypted_cache_path() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("source.png");
        std::fs::write(&source, b"\x89PNG\r\n\x1a\npayload").unwrap();
        let mut input = input("pic");
        input.image = source.to_string_lossy().into_owned();
        service.notify_internal(input).unwrap();
        let bare = service.core.state.lock().unwrap().history[0].image.clone();
        let cached = dir.join("images").join(&bare);
        drop(service);
        let wrong = service_at(&dir, Arc::new(FixedKeyProvider(vec![9u8; 32])));
        let mut probe = Notification {
            image: bare.clone(),
            ..Default::default()
        };
        store::resolve_image_for_serve(&wrong.core, &mut probe);
        assert_eq!(probe.image, cached.to_string_lossy());
        assert!(!dir.join("serve-images").join(&bare).exists());
        drop(wrong);
        let failing = service_at(
            &dir,
            Arc::new(FailingKeyProvider("desktop keyring locked".to_string())),
        );
        let mut probe = Notification {
            image: bare.clone(),
            ..Default::default()
        };
        store::resolve_image_for_serve(&failing.core, &mut probe);
        assert_eq!(probe.image, cached.to_string_lossy());
        assert!(!dir.join("serve-images").join(&bare).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn serve_dir_is_swept_at_startup() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\npayload";
        let source = dir.join("source.png");
        std::fs::write(&source, bytes).unwrap();
        let mut input = input("pic");
        input.image = source.to_string_lossy().into_owned();
        service.notify_internal(input).unwrap();
        let served = service.snapshot()[0].image.clone();
        assert!(std::path::Path::new(&served).is_file());
        drop(service);
        std::fs::write(dir.join("serve-images").join("stale.txt"), b"stale").unwrap();
        let reloaded = service_at(&dir, fixed_provider());
        assert!(!std::path::Path::new(&served).exists());
        assert!(!dir.join("serve-images").join("stale.txt").exists());
        let resolved = reloaded.snapshot()[0].image.clone();
        assert_eq!(resolved, served);
        assert_eq!(std::fs::read(&resolved).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_plaintext_bare_cache_file_migrates_to_encrypted() {
        let (service, dir) = test_service();
        let mut input = input("legacy");
        input.image = "legacy.png".into();
        service.notify_internal(input).unwrap();
        drop(service);
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\npayload";
        std::fs::write(images.join("legacy.png"), bytes).unwrap();
        let reloaded = service_at(&dir, fixed_provider());
        let bare = reloaded.core.state.lock().unwrap().history[0].image.clone();
        assert_ne!(bare, "legacy.png");
        assert!(bare.ends_with(".png"), "{bare}");
        assert!(!images.join("legacy.png").exists());
        assert!(
            std::fs::read(images.join(&bare))
                .unwrap()
                .starts_with(b"AXI1")
        );
        let resolved = reloaded.snapshot()[0].image.clone();
        assert_eq!(
            resolved,
            dir.join("serve-images").join(&bare).to_string_lossy()
        );
        assert_eq!(std::fs::read(&resolved).unwrap(), bytes);
        let migrated = decrypted_state_text(&dir);
        assert!(migrated.contains(&bare), "{migrated}");
        assert!(!migrated.contains("\"legacy.png\""), "{migrated}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn active_cap_rejects_new_but_allows_replace() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        {
            let mut state = service.core.state.lock().unwrap();
            for i in 1..=MAX_ACTIVE_NOTIFICATIONS as u32 {
                state.active.insert(
                    i,
                    Notification {
                        id: i,
                        replace_key: if i == 1 {
                            "k".to_string()
                        } else {
                            String::new()
                        },
                        ..Default::default()
                    },
                );
            }
        }
        let err = service.notify_internal(input("overflow")).unwrap_err();
        assert!(matches!(err, NotificationError::TooManyActive));
        assert_eq!(err.to_string(), "too many active notifications");
        assert_eq!(service.active().len(), MAX_ACTIVE_NOTIFICATIONS);
        assert_no_event(&receiver);
        let mut replacement = input("replaced");
        replacement.replace_key = "k".into();
        assert_eq!(service.notify_internal(replacement).unwrap(), 1);
        assert_eq!(service.active().len(), MAX_ACTIVE_NOTIFICATIONS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expiry_persistence_failure_requeues_timer() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut timed = input("timed");
        timed.timeout = 60_000;
        let id = service.notify_internal(timed).unwrap();
        let received = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(received.event_type, "received");
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, b"blocked").unwrap();
        let (generation, deadline) = {
            let state = service.core.state.lock().unwrap();
            (state.generations[&id], state.deadlines[&id])
        };
        assert!(store::expire_notification(&service.core, id, generation, deadline).is_err());
        assert!(service.active().iter().any(|n| n.id == id));
        assert_no_event(&receiver);
        let (retry_generation, retry_deadline) = {
            let state = service.core.state.lock().unwrap();
            (state.generations[&id], state.deadlines[&id])
        };
        assert_eq!(retry_generation, generation);
        assert_ne!(retry_deadline, deadline);
        assert!(retry_deadline > Instant::now());
        assert!(retry_deadline <= Instant::now() + Duration::from_secs(2));
        std::fs::remove_file(&dir).unwrap();
        assert!(
            store::expire_notification(&service.core, id, retry_generation, retry_deadline)
                .unwrap()
        );
        assert!(service.active().is_empty());
        let closed = receiver.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(closed.event_type, "closed");
        assert_eq!(closed.reason, 1);
        assert_eq!(closed.notification.id, id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_action_ids_are_rejected() {
        let (service, dir) = test_service();
        let (receiver, _unsub) = service.subscribe();
        let mut dup = input("dup");
        dup.actions = vec![
            Action {
                id: "open".into(),
                label: "Open".into(),
            },
            Action {
                id: "open".into(),
                label: "Again".into(),
            },
        ];
        let err = service.notify_internal(dup).unwrap_err();
        assert!(matches!(err, NotificationError::DuplicateActionId(ref id) if id == "open"));
        assert_eq!(err.to_string(), "duplicate action \"open\"");
        let mut empty = input("empty");
        empty.actions = vec![Action {
            id: "".into(),
            label: "Open".into(),
        }];
        let err = service.notify_internal(empty).unwrap_err();
        assert!(matches!(err, NotificationError::EmptyActionId));
        assert_eq!(err.to_string(), "empty action identifier");
        assert!(service.active().is_empty());
        assert!(service.snapshot().is_empty());
        assert_no_event(&receiver);
        let mut ok = input("ok");
        ok.actions = vec![Action {
            id: "open".into(),
            label: "".into(),
        }];
        service.notify_internal(ok).unwrap();
        assert_eq!(service.active().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_app_icon_is_cached_and_served() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\nicon";
        let source = dir.join("icon.png");
        std::fs::write(&source, bytes).unwrap();
        let mut pic_input = input("pic");
        pic_input.app_icon = source.to_string_lossy().into_owned();
        service.notify_internal(pic_input).unwrap();
        let bare = service.core.state.lock().unwrap().history[0]
            .app_icon
            .clone();
        assert!(bare.ends_with(".png"), "{bare}");
        assert!(!bare.contains('/'), "{bare}");
        let resolved = service.snapshot()[0].app_icon.clone();
        assert_eq!(
            resolved,
            dir.join("serve-images").join(&bare).to_string_lossy()
        );
        assert_eq!(std::fs::read(&resolved).unwrap(), bytes);
        std::fs::remove_file(&source).unwrap();
        assert!(
            std::path::Path::new(
                &service
                    .snapshot()
                    .iter()
                    .find(|n| n.summary == "pic")
                    .unwrap()
                    .app_icon
            )
            .exists()
        );
        let mut named = input("icon-name");
        named.app_icon = "firefox".into();
        service.notify_internal(named).unwrap();
        assert_eq!(
            service
                .snapshot()
                .iter()
                .find(|n| n.summary == "icon-name")
                .unwrap()
                .app_icon,
            "firefox"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn state_lock_blocks_second_service_on_same_dir() {
        let (service, dir) = test_service();
        service.notify_internal(input("first")).unwrap();
        let state_path = dir.join("notifications.json");
        let persisted = std::fs::read(&state_path).unwrap();
        let second = service_at(&dir, fixed_provider());
        assert_eq!(
            second.persistence_status(),
            (
                "degraded".to_string(),
                "another axctl daemon owns the notification history".to_string()
            )
        );
        assert_eq!(second.snapshot().len(), 1);
        assert_eq!(second.snapshot()[0].summary, "first");
        second.notify_internal(input("second-memory")).unwrap();
        assert_eq!(std::fs::read(&state_path).unwrap(), persisted);
        drop(second);
        drop(service);
        let third = service_at(&dir, fixed_provider());
        assert_eq!(third.snapshot().len(), 1);
        assert_eq!(third.snapshot()[0].summary, "first");
        assert_eq!(third.persistence_status().0, "encrypted");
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
