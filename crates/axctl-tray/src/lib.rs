//! StatusNotifier tray service: owns (or tracks) the
//! `org.kde.StatusNotifierWatcher` name, registers as a host, tracks
//! items and their menus, and persists registrations across restarts.
//! The D-Bus connection lives on a dedicated tokio thread; the sync
//! API is used by the axctl server handlers.

pub mod conversions;
pub(crate) mod dbus;
pub mod persist;
pub mod rescan;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

pub const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const WATCHER_INTERFACE: &str = "org.kde.StatusNotifierWatcher";
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
pub const MENU_INTERFACE: &str = "com.canonical.dbusmenu";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub service: String,
    #[serde(rename = "objectPath")]
    pub object_path: String,
    pub category: String,
    pub title: String,
    pub status: String,
    #[serde(rename = "iconName", default, skip_serializing_if = "String::is_empty")]
    pub icon_name: String,
    #[serde(rename = "iconPath", default, skip_serializing_if = "String::is_empty")]
    pub icon_path: String,
    #[serde(
        rename = "overlayIcon",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub overlay_icon: String,
    #[serde(
        rename = "toolTipTitle",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub tooltip_title: String,
    #[serde(rename = "toolTip", default, skip_serializing_if = "String::is_empty")]
    pub tooltip: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub menu: String,
    #[serde(rename = "itemIsMenu")]
    pub item_is_menu: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemRef {
    pub service: String,
    pub owner: String,
    #[serde(rename = "path")]
    pub path: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MenuItem {
    pub id: i32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    #[serde(rename = "iconName", default, skip_serializing_if = "String::is_empty")]
    pub icon_name: String,
    #[serde(rename = "iconData", default, skip_serializing_if = "String::is_empty")]
    pub icon_data: String,
    #[serde(rename = "type", default, skip_serializing_if = "String::is_empty")]
    pub menu_type: String,
    #[serde(
        rename = "toggleType",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub toggle_type: String,
    #[serde(rename = "toggleState", default, skip_serializing_if = "is_zero_i32")]
    pub toggle_state: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<MenuItem>,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

/// Commands sent to the D-Bus runtime thread.
#[derive(Debug, Clone)]
pub(crate) enum CallBody {
    TwoI32(i32, i32),
    Scroll(i32, String),
}

/// Reply channel that works from both std threads (sync API) and
/// async interface methods (never block the runtime executor).
pub(crate) enum Reply<T> {
    Std(std::sync::mpsc::Sender<Result<T, String>>),
    Tokio(tokio::sync::oneshot::Sender<Result<T, String>>),
}

impl<T> Reply<T> {
    pub(crate) fn send(self, value: Result<T, String>) {
        match self {
            Reply::Std(sender) => {
                let _ = sender.send(value);
            }
            Reply::Tokio(sender) => {
                let _ = sender.send(value);
            }
        }
    }
}

pub(crate) enum Command {
    RegisterItem {
        sender: String,
        service: String,
        reply: Reply<()>,
    },
    RegisterHost {
        sender: String,
        service: String,
        reply: Reply<()>,
    },
    CallItem {
        id: String,
        method: String,
        body: CallBody,
        reply: Reply<()>,
    },
    Menu {
        id: String,
        reply: Reply<(u32, Vec<MenuItem>)>,
    },
    MenuEvent {
        id: String,
        menu_id: i32,
        event: String,
        reply: Reply<()>,
    },
    Rescan {
        reply: Reply<i32>,
    },
}

pub(crate) struct ListenerSlot {
    id: u64,
    sender: mpsc::SyncSender<Event>,
}

pub(crate) struct State {
    pub(crate) status: String,
    pub(crate) items: BTreeMap<String, Item>,
    pub(crate) refs: BTreeMap<String, ItemRef>,
    pub(crate) hosts: HashSet<String>,
    pub(crate) owns_watcher: bool,
    pub(crate) watcher_owner: String,
    pub(crate) closed: bool,
}

pub(crate) struct Core {
    pub(crate) state: Mutex<State>,
    pub(crate) listeners: Mutex<Vec<ListenerSlot>>,
    pub(crate) next_listener: AtomicU64,
    pub(crate) cache_dir: PathBuf,
    pub(crate) state_path: PathBuf,
    pub(crate) commands: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Command>>>,
}

pub struct Service {
    pub(crate) core: Arc<Core>,
    server: Mutex<Option<dbus::ServerHandle>>,
}

impl Service {
    pub fn new() -> Result<Self, String> {
        Self::with_paths(default_cache_dir()?, default_state_path()?)
    }

    pub fn with_paths(cache_dir: PathBuf, state_path: PathBuf) -> Result<Self, String> {
        Ok(Self {
            core: Arc::new(Core {
                state: Mutex::new(State {
                    status: "stopped".to_string(),
                    items: BTreeMap::new(),
                    refs: BTreeMap::new(),
                    hosts: HashSet::new(),
                    owns_watcher: false,
                    watcher_owner: String::new(),
                    closed: false,
                }),
                listeners: Mutex::new(Vec::new()),
                next_listener: AtomicU64::new(1),
                cache_dir,
                state_path,
                commands: Mutex::new(None),
            }),
            server: Mutex::new(None),
        })
    }

    pub fn status(&self) -> String {
        self.core.state.lock().unwrap().status.clone()
    }

    fn set_status(&self, status: &str) {
        self.core.state.lock().unwrap().status = status.to_string();
    }

    pub fn list(&self) -> Vec<Item> {
        let state = self.core.state.lock().unwrap();
        let mut result: Vec<Item> = state.items.values().cloned().collect();
        result.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.id.cmp(&b.id)));
        result
    }

    pub fn subscribe(&self) -> (mpsc::Receiver<Event>, Arc<dyn Fn() + Send + Sync>) {
        let (sender, receiver) = mpsc::sync_channel::<Event>(64);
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

    fn send_command(&self, command: Command, timeout: Duration) -> Result<(), String> {
        let sender = self
            .core
            .commands
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| "tray watcher is not connected".to_string())?;
        sender
            .send(command)
            .map_err(|_| "tray watcher is not connected".to_string())?;
        let _ = timeout;
        Ok(())
    }

    fn call<T>(
        &self,
        build: impl FnOnce(Reply<T>) -> Command,
        timeout: Duration,
    ) -> Result<T, String> {
        let (reply_sender, reply_receiver) = mpsc::channel();
        self.send_command(build(Reply::Std(reply_sender)), timeout)?;
        reply_receiver
            .recv_timeout(timeout)
            .map_err(|_| "context deadline exceeded".to_string())?
    }

    pub fn start(&self) -> Result<(), String> {
        if std::env::var("AXCTL_TRAY").ok().as_deref() == Some("0") {
            self.set_status("disabled");
            return Ok(());
        }
        match dbus::start_server(self.core.clone()) {
            Ok(handle) => {
                *self.server.lock().unwrap() = Some(handle);
                self.set_status("available");
                Ok(())
            }
            Err(err) => {
                self.set_status(&format!("unavailable: {err}"));
                Err(err)
            }
        }
    }

    pub fn close(&self) -> Result<(), String> {
        {
            let mut state = self.core.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.closed = true;
        }
        self.core.listeners.lock().unwrap().clear();
        if let Err(err) = persist::persist_refs(&self.core) {
            eprintln!("[tray] persist registrations: {err}");
        }
        if let Some(mut handle) = self.server.lock().unwrap().take() {
            handle.shutdown();
        }
        Ok(())
    }

    pub fn rescan(&self) -> Result<i32, String> {
        if self.core.state.lock().unwrap().closed {
            return Err("tray watcher is not connected".to_string());
        }
        self.call(|reply| Command::Rescan { reply }, Duration::from_secs(15))
    }

    pub fn activate(&self, id: &str, x: i32, y: i32) -> Result<(), String> {
        self.call_item(id, "Activate", CallBody::TwoI32(x, y))
    }

    pub fn secondary_activate(&self, id: &str, x: i32, y: i32) -> Result<(), String> {
        self.call_item(id, "SecondaryActivate", CallBody::TwoI32(x, y))
    }

    pub fn context_menu(&self, id: &str, x: i32, y: i32) -> Result<(), String> {
        self.call_item(id, "ContextMenu", CallBody::TwoI32(x, y))
    }

    pub fn scroll(&self, id: &str, delta: i32, orientation: &str) -> Result<(), String> {
        let orientation = if orientation == "horizontal" {
            "horizontal"
        } else {
            "vertical"
        };
        self.call_item(
            id,
            "Scroll",
            CallBody::Scroll(delta, orientation.to_string()),
        )
    }

    fn call_item(&self, id: &str, method: &str, body: CallBody) -> Result<(), String> {
        self.call(
            |reply| Command::CallItem {
                id: id.to_string(),
                method: method.to_string(),
                body,
                reply,
            },
            Duration::from_secs(4),
        )
    }

    pub fn menu(&self, id: &str) -> Result<(u32, Vec<MenuItem>), String> {
        self.call(
            |reply| Command::Menu {
                id: id.to_string(),
                reply,
            },
            Duration::from_secs(4),
        )
    }

    pub fn menu_event(&self, id: &str, menu_id: i32, event: &str) -> Result<(), String> {
        self.call(
            |reply| Command::MenuEvent {
                id: id.to_string(),
                menu_id,
                event: event.to_string(),
                reply,
            },
            Duration::from_secs(4),
        )
    }

    /// Raw menu result for the RPC handler (revision + items).
    pub fn menu_raw(&self, id: &str) -> Result<Box<RawValue>, String> {
        let (revision, items) = self.menu(id)?;
        #[derive(serde::Serialize)]
        struct MenuResult {
            items: Vec<MenuItem>,
            revision: u32,
        }
        Ok(axctl_protocol::raw_value(&MenuResult { items, revision }))
    }
}

pub(crate) fn item_id(reference: &ItemRef) -> String {
    format!("{}{}", reference.service, reference.path)
}

pub(crate) fn item_address(reference: &ItemRef) -> String {
    format!("{}{}", reference.service, reference.path)
}

pub(crate) fn dbus_name_valid(name: &str) -> bool {
    let name = name.strip_prefix(':').unwrap_or(name);
    let parts: Vec<&str> = name.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

fn default_cache_dir() -> Result<PathBuf, String> {
    let cache_home = match std::env::var("XDG_CACHE_HOME") {
        Ok(value) if !value.is_empty() => value,
        _ => {
            let home = std::env::var("HOME").map_err(|_| "home directory not set".to_string())?;
            format!("{home}/.cache")
        }
    };
    Ok(PathBuf::from(cache_home).join("axctl/tray"))
}

fn default_state_path() -> Result<PathBuf, String> {
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            return Ok(PathBuf::from(runtime).join("axctl/tray-items.json"));
        }
    }
    Ok(default_cache_dir()?.join("registrations.json"))
}

pub(crate) fn publish_listeners(core: &Core, event: Event) {
    let mut listeners = core.listeners.lock().unwrap();
    listeners.retain(|slot| slot.sender.try_send(event.clone()).is_ok());
}
