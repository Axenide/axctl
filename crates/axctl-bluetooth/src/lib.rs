//! Bluetooth context: BlueZ over the system bus (single backend),
//! pairing agent prompts, discovery tracking. Ported from Go
//! `pkg/bluetooth`. The D-Bus runtime thread lives in `bluez.rs`.

pub mod bluez;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

pub const ERR_UNAVAILABLE: &str = "bluetooth backend unavailable";
pub const ERR_UNSUPPORTED: &str = "operation not supported by the available bluetooth backends";
pub const ERR_PERMISSION: &str = "permission denied for bluetooth operation";
pub const ERR_NOT_FOUND: &str = "bluetooth resource not found";
pub const ERR_INVALID_ARGUMENT: &str = "invalid bluetooth argument";
pub const ERR_IN_PROGRESS: &str = "bluetooth operation already in progress";
pub const ERR_CANCELED: &str = "bluetooth operation canceled";

pub(crate) const PAIRING_TIMEOUT: Duration = Duration::from_secs(180);
const BACKEND_NAME: &str = "bluez";
pub const CAP_KEYBOARD_DISPLAY: &str = "KeyboardDisplay";

const AGENT_CAPABILITIES: [&str; 5] = [
    "DisplayOnly",
    "DisplayYesNo",
    "KeyboardOnly",
    "NoInputNoOutput",
    "KeyboardDisplay",
];

pub fn sanitize_capability(capability: &str) -> Result<String, String> {
    let capability = capability.trim();
    if capability.is_empty() {
        return Ok(CAP_KEYBOARD_DISPLAY.to_string());
    }
    for c in AGENT_CAPABILITIES {
        if c.eq_ignore_ascii_case(capability) {
            return Ok(c.to_string());
        }
    }
    Err(format!(
        "{ERR_INVALID_ARGUMENT}: invalid agent capability {capability:?} (valid: {})",
        AGENT_CAPABILITIES.join(", ")
    ))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Adapter {
    pub id: String,
    pub path: String,
    pub address: String,
    #[serde(rename = "address_type")]
    pub address_type: String,
    pub name: String,
    pub alias: String,
    pub class: u32,
    pub powered: bool,
    pub discoverable: bool,
    pub pairable: bool,
    #[serde(rename = "discoverable_timeout")]
    pub discoverable_timeout: u32,
    #[serde(rename = "pairable_timeout")]
    pub pairable_timeout: u32,
    pub connectable: bool,
    pub discovering: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub power_state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manufacturer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uuids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub address: String,
    pub adapter: String,
    pub path: String,
    #[serde(rename = "address_type")]
    pub address_type: String,
    pub name: String,
    pub alias: String,
    pub icon: String,
    pub class: u32,
    pub appearance: u32,
    pub paired: bool,
    pub bonded: bool,
    pub connected: bool,
    pub trusted: bool,
    pub blocked: bool,
    #[serde(rename = "wake_allowed")]
    pub wake_allowed: bool,
    #[serde(rename = "legacy_pairing")]
    pub legacy_pairing: bool,
    #[serde(rename = "services_resolved")]
    pub services_resolved: bool,
    pub connectable: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uuids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rssi: Option<i16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_power: Option<i16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery_percentage: Option<i32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub battery_source: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdapterSetRequest {
    #[serde(default)]
    pub adapter: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub powered: Option<bool>,
    #[serde(default)]
    pub discoverable: Option<bool>,
    #[serde(default, rename = "discoverable_timeout")]
    pub discoverable_timeout: Option<u32>,
    #[serde(default)]
    pub pairable: Option<bool>,
    #[serde(default, rename = "pairable_timeout")]
    pub pairable_timeout: Option<u32>,
    #[serde(default)]
    pub connectable: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DeviceSetRequest {
    #[serde(default)]
    pub adapter: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub trusted: Option<bool>,
    #[serde(default)]
    pub blocked: Option<bool>,
    #[serde(default, rename = "wake_allowed")]
    pub wake_allowed: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiscoveryFilter {
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub uuids: Vec<String>,
    #[serde(default)]
    pub rssi: Option<i16>,
    #[serde(default)]
    pub pathloss: Option<i16>,
    #[serde(default, rename = "duplicate_data")]
    pub duplicate_data: Option<bool>,
    #[serde(default)]
    pub discoverable: Option<bool>,
    #[serde(default)]
    pub pattern: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairingPrompt {
    pub id: String,
    pub kind: String,
    pub adapter: String,
    pub device: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pincode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passkey: Option<u32>,
    pub entered: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub uuid: String,
    #[serde(rename = "expires_at")]
    pub expires_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReplyRequest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub accept: Option<bool>,
    #[serde(default)]
    pub pincode: String,
    #[serde(default)]
    pub passkey: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BackendStatus {
    pub name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub state: String,
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(rename = "agent_registered")]
    pub agent_registered: bool,
    #[serde(
        default,
        rename = "agent_capability",
        skip_serializing_if = "String::is_empty"
    )]
    pub agent_capability: String,
    pub adapters: Vec<Adapter>,
    pub backends: Vec<BackendStatus>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Capabilities {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
    pub backends: Vec<BackendStatus>,
    #[serde(
        default,
        rename = "agent_capability",
        skip_serializing_if = "String::is_empty"
    )]
    pub agent_capability: String,
    #[serde(rename = "multi_adapter")]
    pub multi_adapter: bool,
    pub discovery: bool,
    #[serde(rename = "pairing_agent")]
    pub pairing_agent: bool,
    pub connect: bool,
    pub profiles: bool,
    pub battery: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub adapter: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing: Option<PairingPrompt>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backend: String,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub adapters: Vec<Adapter>,
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    pub disabled: bool,
    pub agent_capability: String,
}

// ---------------------------------------------------------------------
// Path helpers (Go bluezutil).

pub fn address_from_path(path: &str) -> String {
    let seg = last_segment(path);
    if let Some(rest) = seg.strip_prefix("dev_") {
        return rest.replace('_', ":").to_uppercase();
    }
    if seg.contains(':') {
        return seg.to_uppercase();
    }
    String::new()
}

pub fn adapter_id_from_path(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = trimmed.split('/').collect();
    let last = parts[parts.len() - 1];
    if last.starts_with("dev_") && parts.len() >= 2 {
        return parts[parts.len() - 2].to_string();
    }
    last.to_string()
}

fn last_segment(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.rsplit('/').next().unwrap_or("").to_string()
}

pub fn composite_device_id(adapter_id: &str, address: &str) -> String {
    format!("{adapter_id}/{}", address.to_uppercase())
}

// ---------------------------------------------------------------------
// Reply / prompt machinery.

#[derive(Debug, Clone)]
pub(crate) enum PromptError {
    Message(String),
}

impl PromptError {
    pub fn canceled(detail: &str) -> Self {
        PromptError::Message(format!("{ERR_CANCELED}: {detail}"))
    }
    pub fn text(&self) -> String {
        match self {
            PromptError::Message(m) => m.clone(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ReplyResult {
    pub pincode: String,
    pub passkey: u32,
    pub accept: bool,
}

pub(crate) struct PendingPrompt {
    pub prompt: PairingPrompt,
    pub reply: Option<oneshot::Sender<Result<ReplyResult, PromptError>>>,
    pub seq: u64,
    pub display: bool,
    pub key: String,
    pub generation: u64,
}

#[derive(Default)]
pub(crate) struct PromptState {
    pub pending: HashMap<String, PendingPrompt>,
    pub display: HashMap<String, String>,
    pub next_prompt: u64,
    pub closed: bool,
}

pub(crate) type EventCallback = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Default)]
pub(crate) struct State {
    pub disabled: bool,
    pub on_event: Option<EventCallback>,
    pub agent_capability: String,
    pub started: bool,
    pub closed: bool,
}

pub(crate) struct ServiceInner {
    pub state: Mutex<State>,
    pub prompts: Mutex<PromptState>,
    pub discoveries: Mutex<HashSet<String>>,
    pub device_names: Arc<Mutex<HashMap<String, String>>>,
    pub agent_registered: AtomicBool,
    pub backend_tx: Mutex<Option<tokio_mpsc::UnboundedSender<bluez::Command>>>,
    pub shutdown: AtomicBool,
}

impl ServiceInner {
    pub fn emit(&self, mut ev: Event) {
        if ev.backend.is_empty() {
            ev.backend = BACKEND_NAME.to_string();
        }
        let callback = self.state.lock().unwrap().on_event.clone();
        if let Some(callback) = callback {
            callback(ev);
        }
    }

    pub(crate) fn cache_device_name(&self, address: &str, name: &str) {
        let address = address.trim().to_uppercase();
        if address.is_empty() || name.is_empty() {
            return;
        }
        self.device_names
            .lock()
            .unwrap()
            .insert(address, name.to_string());
    }

    pub(crate) fn remove_device_name(&self, address: &str) {
        let address = address.trim().to_uppercase();
        if address.is_empty() {
            return;
        }
        self.device_names.lock().unwrap().remove(&address);
    }

    pub(crate) fn update_device_names(&self, snap: &Snapshot) {
        for device in &snap.devices {
            let name = if !device.name.is_empty() {
                &device.name
            } else if !device.alias.is_empty() {
                &device.alias
            } else {
                continue;
            };
            self.cache_device_name(&device.address, name);
        }
    }

    fn fail_all_pending(&self, reason: &str, err: PromptError) {
        let mut entries: Vec<(String, PendingPrompt)> = {
            let mut prompts = self.prompts.lock().unwrap();
            let entries: Vec<(String, PendingPrompt)> =
                prompts.pending.drain().map(|(k, v)| (k, v)).collect();
            prompts.display.clear();
            entries
        };
        entries.sort_by_key(|(_, e)| e.seq);
        for (_, mut entry) in entries {
            if !entry.display {
                if let Some(tx) = entry.reply.take() {
                    let _ = tx.send(Err(err.clone()));
                }
            }
            let cp = entry.prompt.clone();
            self.emit(Event {
                event_type: "pairing-canceled".to_string(),
                adapter: cp.adapter.clone(),
                device: cp.device.clone(),
                pairing: Some(cp),
                reason: reason.to_string(),
                ..Default::default()
            });
        }
    }

    pub fn agent_canceled(&self) {
        self.fail_all_pending("canceled", PromptError::canceled("pairing canceled"));
    }

    pub fn agent_released(&self) {
        self.fail_all_pending("canceled", PromptError::canceled("pairing agent released"));
        self.emit(Event {
            event_type: "agent-changed".to_string(),
            reason: "released".to_string(),
            ..Default::default()
        });
    }

    fn take_pending(&self, id: &str) -> Option<PendingPrompt> {
        let mut prompts = self.prompts.lock().unwrap();
        let Some(entry) = prompts.pending.remove(id) else {
            return None;
        };
        if !entry.key.is_empty() && prompts.display.get(&entry.key).map(|s| s.as_str()) == Some(id)
        {
            prompts.display.remove(&entry.key);
        }
        Some(entry)
    }

    fn resolve_pending(&self, id: &str, result: Result<ReplyResult, PromptError>) -> bool {
        let Some(entry) = self.take_pending(id) else {
            return false;
        };
        if let Some(tx) = entry.reply {
            let _ = tx.send(result);
        }
        true
    }

    pub async fn ask_prompt(
        self: &Arc<Self>,
        kind: &str,
        device_path: &str,
        fill: Option<PromptFill>,
    ) -> Result<ReplyResult, PromptError> {
        let name = self.lookup_device_name(device_path);
        let (id, prompt) = {
            let mut prompts = self.prompts.lock().unwrap();
            if prompts.closed {
                return Err(PromptError::canceled("bluetooth service is closed"));
            }
            prompts.next_prompt += 1;
            let seq = prompts.next_prompt;
            let id = format!("pairing-{seq}");
            let mut prompt = PairingPrompt {
                id: id.clone(),
                kind: kind.to_string(),
                adapter: adapter_id_from_path(device_path),
                device: address_from_path(device_path),
                name,
                expires_at: expires_at_ms(),
                ..Default::default()
            };
            if let Some(fill) = &fill {
                fill.apply(&mut prompt);
            }
            prompts.pending.insert(
                id.clone(),
                PendingPrompt {
                    prompt: prompt.clone(),
                    reply: None,
                    seq,
                    display: false,
                    key: String::new(),
                    generation: 0,
                },
            );
            (id, prompt)
        };
        // Attach the reply channel now that the entry exists; the
        // entry was inserted above without one to keep the lock
        // pattern simple, then wired before emitting the prompt.
        let (tx, mut rx) = oneshot::channel();
        {
            let mut prompts = self.prompts.lock().unwrap();
            if let Some(entry) = prompts.pending.get_mut(&id) {
                entry.reply = Some(tx);
            }
        }
        self.emit(Event {
            event_type: "pairing-prompt".to_string(),
            adapter: prompt.adapter.clone(),
            device: prompt.device.clone(),
            pairing: Some(prompt.clone()),
            ..Default::default()
        });
        tokio::select! {
            result = &mut rx => match result {
                Ok(result) => result,
                Err(_) => Err(PromptError::canceled("pairing canceled")),
            },
            _ = tokio::time::sleep(PAIRING_TIMEOUT) => {
                if self.take_pending(&id).is_some() {
                    self.emit(Event {
                        event_type: "pairing-canceled".to_string(),
                        adapter: prompt.adapter.clone(),
                        device: prompt.device.clone(),
                        pairing: Some(prompt.clone()),
                        reason: "timeout".to_string(),
                        ..Default::default()
                    });
                    Err(PromptError::canceled("pairing timed out after 3m0s"))
                } else {
                    match rx.await {
                        Ok(result) => result,
                        Err(_) => Err(PromptError::canceled("pairing canceled")),
                    }
                }
            }
        }
    }

    pub async fn display_prompt(
        self: &Arc<Self>,
        kind: &str,
        device_path: &str,
        fill: Option<PromptFill>,
    ) -> Result<(), PromptError> {
        let key = format!("{device_path}|{kind}");
        // Fast-path refresh of an existing display prompt.
        {
            let mut prompts = self.prompts.lock().unwrap();
            if prompts.closed {
                return Err(PromptError::canceled("bluetooth service is closed"));
            }
            if let Some(id) = prompts.display.get(&key).cloned() {
                if let Some(entry) = prompts.pending.get_mut(&id) {
                    if let Some(fill) = &fill {
                        fill.apply(&mut entry.prompt);
                    }
                    entry.prompt.expires_at = expires_at_ms();
                    entry.generation += 1;
                    let cp = entry.prompt.clone();
                    let generation = entry.generation;
                    drop(prompts);
                    self.emit(Event {
                        event_type: "pairing-prompt".to_string(),
                        adapter: cp.adapter.clone(),
                        device: cp.device.clone(),
                        pairing: Some(cp),
                        ..Default::default()
                    });
                    self.spawn_display_expiry(id, generation);
                    return Ok(());
                }
                prompts.display.remove(&key);
            }
        }
        let name = self.lookup_device_name(device_path);
        let (id, prompt, generation) = {
            let mut prompts = self.prompts.lock().unwrap();
            if prompts.closed {
                return Err(PromptError::canceled("bluetooth service is closed"));
            }
            if let Some(existing) = prompts.display.get(&key).cloned() {
                if let Some(entry) = prompts.pending.get_mut(&existing) {
                    if let Some(fill) = &fill {
                        fill.apply(&mut entry.prompt);
                    }
                    entry.prompt.expires_at = expires_at_ms();
                    entry.generation += 1;
                    let cp = entry.prompt.clone();
                    let generation = entry.generation;
                    drop(prompts);
                    self.emit(Event {
                        event_type: "pairing-prompt".to_string(),
                        adapter: cp.adapter.clone(),
                        device: cp.device.clone(),
                        pairing: Some(cp),
                        ..Default::default()
                    });
                    self.spawn_display_expiry(existing, generation);
                    return Ok(());
                }
                prompts.display.remove(&key);
            }
            prompts.next_prompt += 1;
            let seq = prompts.next_prompt;
            let id = format!("pairing-{seq}");
            let mut prompt = PairingPrompt {
                id: id.clone(),
                kind: kind.to_string(),
                adapter: adapter_id_from_path(device_path),
                device: address_from_path(device_path),
                name,
                expires_at: expires_at_ms(),
                ..Default::default()
            };
            if let Some(fill) = &fill {
                fill.apply(&mut prompt);
            }
            prompts.pending.insert(
                id.clone(),
                PendingPrompt {
                    prompt: prompt.clone(),
                    reply: None,
                    seq,
                    display: true,
                    key: key.clone(),
                    generation: 0,
                },
            );
            prompts.display.insert(key.clone(), id.clone());
            (id, prompt, 0)
        };
        self.emit(Event {
            event_type: "pairing-prompt".to_string(),
            adapter: prompt.adapter.clone(),
            device: prompt.device.clone(),
            pairing: Some(prompt),
            ..Default::default()
        });
        self.spawn_display_expiry(id, generation);
        Ok(())
    }

    fn spawn_display_expiry(self: &Arc<Self>, id: String, generation: u64) {
        let inner = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(PAIRING_TIMEOUT).await;
            let expired = {
                let mut prompts = inner.prompts.lock().unwrap();
                match prompts.pending.get(&id) {
                    Some(entry) if entry.display && entry.generation == generation => {
                        let entry = prompts.pending.remove(&id).unwrap();
                        if !entry.key.is_empty()
                            && prompts.display.get(&entry.key).map(|s| s.as_str())
                                == Some(id.as_str())
                        {
                            prompts.display.remove(&entry.key);
                        }
                        Some(entry.prompt)
                    }
                    _ => None,
                }
            };
            if let Some(cp) = expired {
                inner.emit(Event {
                    event_type: "pairing-canceled".to_string(),
                    adapter: cp.adapter.clone(),
                    device: cp.device.clone(),
                    pairing: Some(cp),
                    reason: "timeout".to_string(),
                    ..Default::default()
                });
            }
        });
    }

    pub(crate) fn lookup_device_name(&self, device_path: &str) -> String {
        let address = address_from_path(device_path).to_uppercase();
        if address.is_empty() {
            return String::new();
        }
        self.device_names
            .lock()
            .unwrap()
            .get(&address)
            .cloned()
            .unwrap_or_default()
    }

    #[allow(dead_code)]
    pub(crate) async fn snapshot(&self) -> Result<Snapshot, String> {
        let snap = bluez::snapshot(self).await?;
        self.update_device_names(&snap);
        Ok(snap)
    }
}

#[derive(Clone)]
pub(crate) enum PromptFill {
    Pincode(String),
    Passkey { passkey: u32, entered: u16 },
    Confirm(u32),
    ServiceUuid(String),
}

impl PromptFill {
    pub fn apply(&self, prompt: &mut PairingPrompt) {
        match self {
            PromptFill::Pincode(pin) => prompt.pincode = pin.clone(),
            PromptFill::Passkey { passkey, entered } => {
                prompt.passkey = Some(*passkey);
                prompt.entered = *entered;
            }
            PromptFill::Confirm(passkey) => prompt.passkey = Some(*passkey),
            PromptFill::ServiceUuid(uuid) => prompt.uuid = uuid.clone(),
        }
    }
}

pub(crate) fn expires_at_ms() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    (now.as_millis() as i64) + PAIRING_TIMEOUT.as_millis() as i64
}

// ---------------------------------------------------------------------
// Service facade.

pub struct Service {
    inner: Arc<ServiceInner>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Service {
    pub fn new(opts: Options) -> Arc<Self> {
        let capability = sanitize_capability(&opts.agent_capability)
            .unwrap_or_else(|_| CAP_KEYBOARD_DISPLAY.to_string());
        let disabled = opts.disabled || env_disabled();
        let inner = Arc::new(ServiceInner {
            state: Mutex::new(State {
                disabled,
                on_event: None,
                agent_capability: capability,
                started: false,
                closed: false,
            }),
            prompts: Mutex::new(PromptState::default()),
            discoveries: Mutex::new(HashSet::new()),
            device_names: Arc::new(Mutex::new(HashMap::new())),
            agent_registered: AtomicBool::new(false),
            backend_tx: Mutex::new(None),
            shutdown: AtomicBool::new(false),
        });
        let service = Arc::new(Self {
            inner: inner.clone(),
            thread: Mutex::new(None),
        });
        if !disabled {
            let (tx, rx) = tokio_mpsc::unbounded_channel::<bluez::Command>();
            *inner.backend_tx.lock().unwrap() = Some(tx);
            let thread_inner = inner.clone();
            let handle = std::thread::spawn(move || {
                bluez::run_runtime(thread_inner, rx);
            });
            *service.thread.lock().unwrap() = Some(handle);
        }
        service
    }

    pub fn disabled(&self) -> bool {
        self.inner.state.lock().unwrap().disabled
    }

    pub fn set_on_event(&self, callback: EventCallback) {
        self.inner.state.lock().unwrap().on_event = Some(callback);
    }

    pub fn start(&self) {
        if self.disabled() {
            return;
        }
        {
            let mut state = self.inner.state.lock().unwrap();
            if state.started || state.closed {
                return;
            }
            state.started = true;
        }
        let _ = self.send_command(|reply| bluez::Command::StartWatch { reply });
    }

    pub fn close(&self) -> Result<(), String> {
        if self.disabled() {
            return Ok(());
        }
        {
            let mut state = self.inner.state.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.closed = true;
        }
        self.inner.shutdown.store(true, Ordering::SeqCst);
        {
            let mut prompts = self.inner.prompts.lock().unwrap();
            prompts.closed = true;
        }
        self.inner.fail_all_pending(
            "service-closed",
            PromptError::canceled("bluetooth service closed"),
        );
        let mut first_err: Option<String> = None;
        let tracked: Vec<String> = {
            let mut set = self.inner.discoveries.lock().unwrap();
            let mut ids: Vec<String> = set.drain().collect();
            ids.sort();
            ids
        };
        for id in &tracked {
            if let Err(e) = self.send_command(|reply| bluez::Command::StopDiscovery {
                adapter_id: id.clone(),
                reply,
            }) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        let _ = self.send_command(|reply| bluez::Command::UnregisterAgent { reply });
        let _ = self.send_command(|reply| bluez::Command::Shutdown { reply });
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
        *self.inner.backend_tx.lock().unwrap() = None;
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Marks the service disabled (config-driven), closing the backend
    /// first, mirroring Go's DisableBluetoothService replacement.
    pub fn disable(&self) {
        let _ = self.close();
        self.inner.state.lock().unwrap().disabled = true;
    }

    fn require_enabled(&self) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: bluetooth service disabled"));
        }
        Ok(())
    }

    fn send_command<R>(
        &self,
        build: impl FnOnce(bluez::Reply<R>) -> bluez::Command,
    ) -> Result<R, String> {
        bluez::call(self, build)
    }

    pub fn set_agent_capability(&self, capability: &str) -> Result<(), String> {
        self.require_enabled()?;
        let normalized = sanitize_capability(capability)?;
        self.inner.state.lock().unwrap().agent_capability = normalized.clone();
        self.send_command(|reply| bluez::Command::SetCapability {
            capability: normalized,
            reply,
        })
    }

    pub fn agent_capability(&self) -> String {
        self.inner.state.lock().unwrap().agent_capability.clone()
    }

    pub fn fetch_snapshot(&self) -> Result<Snapshot, String> {
        let snap = self.send_command(|reply| bluez::Command::Snapshot { reply })?;
        self.inner.update_device_names(&snap);
        Ok(snap)
    }

    pub fn status(&self) -> Result<Status, String> {
        let name = BACKEND_NAME.to_string();
        let mut st = Status {
            backend: name.clone(),
            agent_capability: self.agent_capability(),
            adapters: Vec::new(),
            backends: vec![BackendStatus {
                name: name.clone(),
                available: false,
                detail: String::new(),
            }],
            ..Default::default()
        };
        if self.disabled() {
            st.state = "disabled".to_string();
            st.disabled = true;
            st.backends[0].detail = "bluetooth service disabled".to_string();
            return Ok(st);
        }
        st.agent_registered = self.inner.agent_registered.load(Ordering::SeqCst);
        match self.fetch_snapshot() {
            Err(err) => {
                st.state = "unavailable".to_string();
                st.detail = err.clone();
                st.backends[0].detail = err;
                Ok(st)
            }
            Ok(snap) => {
                st.state = "available".to_string();
                st.backends[0].available = true;
                st.adapters = snap.adapters;
                Ok(st)
            }
        }
    }

    pub fn capabilities(&self) -> Result<Capabilities, String> {
        let name = BACKEND_NAME.to_string();
        let mut caps = Capabilities {
            backend: name.clone(),
            agent_capability: self.agent_capability(),
            backends: vec![BackendStatus {
                name,
                available: false,
                detail: String::new(),
            }],
            ..Default::default()
        };
        if self.disabled() {
            caps.backends[0].detail = "bluetooth service disabled".to_string();
            return Ok(caps);
        }
        match self.fetch_snapshot() {
            Err(err) => {
                caps.backends[0].detail = err;
                Ok(caps)
            }
            Ok(_) => {
                caps.backends[0].available = true;
                caps.multi_adapter = true;
                caps.discovery = true;
                caps.pairing_agent = true;
                caps.connect = true;
                caps.profiles = true;
                caps.battery = true;
                Ok(caps)
            }
        }
    }

    pub fn adapters(&self) -> Result<Vec<Adapter>, String> {
        self.require_enabled()?;
        Ok(self.fetch_snapshot()?.adapters)
    }

    pub fn adapter_set(&self, req: &AdapterSetRequest) -> Result<(), String> {
        self.require_enabled()?;
        if req.alias.is_none()
            && req.powered.is_none()
            && req.discoverable.is_none()
            && req.pairable.is_none()
            && req.connectable.is_none()
            && req.discoverable_timeout.is_none()
            && req.pairable_timeout.is_none()
        {
            return Err(format!("{ERR_INVALID_ARGUMENT}: no adapter fields to set"));
        }
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, &req.adapter)?;
        self.send_command(|reply| bluez::Command::SetAdapter {
            adapter_id: ad.id.clone(),
            req: req.clone(),
            reply,
        })
    }

    pub fn discovery_filters(&self, adapter: &str) -> Result<Vec<String>, String> {
        self.require_enabled()?;
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, adapter)?;
        self.send_command(|reply| bluez::Command::DiscoveryFilters {
            adapter_id: ad.id.clone(),
            reply,
        })
    }

    pub fn discovery_start(&self, adapter: &str, filter: &DiscoveryFilter) -> Result<(), String> {
        self.require_enabled()?;
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, adapter)?;
        self.start_discovery(&ad.id, filter)
    }

    pub fn discovery_stop(&self, adapter: &str) -> Result<(), String> {
        self.require_enabled()?;
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, adapter)?;
        self.stop_discovery(&ad.id)
    }

    fn start_discovery(&self, adapter_id: &str, filter: &DiscoveryFilter) -> Result<(), String> {
        {
            let discoveries = self.inner.discoveries.lock().unwrap();
            if discoveries.contains(adapter_id) {
                return Err(format!(
                    "{ERR_IN_PROGRESS}: discovery already in progress on adapter {adapter_id}"
                ));
            }
        }
        self.send_command(|reply| bluez::Command::StartDiscovery {
            adapter_id: adapter_id.to_string(),
            filter: filter.clone(),
            reply,
        })?;
        self.inner
            .discoveries
            .lock()
            .unwrap()
            .insert(adapter_id.to_string());
        Ok(())
    }

    fn stop_discovery(&self, adapter_id: &str) -> Result<(), String> {
        {
            let mut discoveries = self.inner.discoveries.lock().unwrap();
            if !discoveries.remove(adapter_id) {
                return Err(format!(
                    "{ERR_INVALID_ARGUMENT}: discovery not started by axctl on adapter {adapter_id}"
                ));
            }
        }
        self.send_command(|reply| bluez::Command::StopDiscovery {
            adapter_id: adapter_id.to_string(),
            reply,
        })
    }

    pub fn scan(
        &self,
        adapter: &str,
        duration_ms: i64,
        filter: &DiscoveryFilter,
    ) -> Result<Vec<Device>, String> {
        self.require_enabled()?;
        let mut duration = Duration::from_millis(duration_ms.max(0) as u64);
        if duration_ms <= 0 {
            duration = Duration::from_secs(10);
        }
        if duration > Duration::from_secs(60) {
            duration = Duration::from_secs(60);
        }
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, adapter)?;
        self.start_discovery(&ad.id, filter)?;
        std::thread::sleep(duration);
        let _ = self.stop_discovery(&ad.id);
        self.devices(&ad.id)
    }

    pub fn devices(&self, adapter: &str) -> Result<Vec<Device>, String> {
        self.require_enabled()?;
        let snap = self.fetch_snapshot()?;
        let ad = resolve_adapter(&snap, adapter)?;
        Ok(snap
            .devices
            .into_iter()
            .filter(|d| d.adapter == ad.id)
            .collect())
    }

    pub fn device_get(&self, adapter: &str, device: &str) -> Result<Device, String> {
        self.require_enabled()?;
        let snap = self.fetch_snapshot()?;
        let (_, dev) = resolve_device(&snap, adapter, device)?;
        Ok(dev)
    }

    fn resolve_device_op(&self, adapter: &str, device: &str) -> Result<(Adapter, Device), String> {
        let snap = self.fetch_snapshot()?;
        resolve_device(&snap, adapter, device)
    }

    fn ensure_agent(&self) -> Result<(), String> {
        self.send_command(|reply| bluez::Command::RegisterAgent { reply })
            .map_err(|e| format!("{ERR_UNAVAILABLE}: registering pairing agent: {e}"))
    }

    pub fn pair(&self, adapter: &str, device: &str) -> Result<(), String> {
        self.require_enabled()?;
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.ensure_agent()?;
        self.send_command(|reply| bluez::Command::Pair {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            reply,
        })
    }

    pub fn cancel_pairing(&self, adapter: &str, device: &str) -> Result<(), String> {
        self.require_enabled()?;
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::CancelPairing {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            reply,
        })
    }

    pub fn connect(&self, adapter: &str, device: &str) -> Result<(), String> {
        self.require_enabled()?;
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::Connect {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            reply,
        })
    }

    pub fn disconnect(&self, adapter: &str, device: &str) -> Result<(), String> {
        self.require_enabled()?;
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::Disconnect {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            reply,
        })
    }

    pub fn connect_profile(&self, adapter: &str, device: &str, uuid: &str) -> Result<(), String> {
        self.require_enabled()?;
        if uuid.trim().is_empty() {
            return Err(format!("{ERR_INVALID_ARGUMENT}: uuid is required"));
        }
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::ConnectProfile {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            uuid: uuid.to_string(),
            reply,
        })
    }

    pub fn disconnect_profile(
        &self,
        adapter: &str,
        device: &str,
        uuid: &str,
    ) -> Result<(), String> {
        self.require_enabled()?;
        if uuid.trim().is_empty() {
            return Err(format!("{ERR_INVALID_ARGUMENT}: uuid is required"));
        }
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::DisconnectProfile {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            uuid: uuid.to_string(),
            reply,
        })
    }

    pub fn remove_device(&self, adapter: &str, device: &str) -> Result<(), String> {
        self.require_enabled()?;
        let (ad, dev) = self.resolve_device_op(adapter, device)?;
        self.send_command(|reply| bluez::Command::RemoveDevice {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            reply,
        })
    }

    pub fn device_set(&self, req: &DeviceSetRequest) -> Result<(), String> {
        self.require_enabled()?;
        if req.alias.is_none()
            && req.trusted.is_none()
            && req.blocked.is_none()
            && req.wake_allowed.is_none()
        {
            return Err(format!("{ERR_INVALID_ARGUMENT}: no device fields to set"));
        }
        let (ad, dev) = self.resolve_device_op(&req.adapter, &req.device)?;
        self.send_command(|reply| bluez::Command::SetDevice {
            adapter_id: ad.id.clone(),
            address: dev.address.clone(),
            req: req.clone(),
            reply,
        })
    }

    pub fn pairing_pending(&self) -> Result<Vec<PairingPrompt>, String> {
        self.require_enabled()?;
        let prompts = self.inner.prompts.lock().unwrap();
        let mut entries: Vec<(u64, PairingPrompt)> = prompts
            .pending
            .values()
            .map(|e| (e.seq, e.prompt.clone()))
            .collect();
        entries.sort_by_key(|(seq, _)| *seq);
        Ok(entries.into_iter().map(|(_, p)| p).collect())
    }

    pub fn pairing_reply(&self, req: &ReplyRequest) -> Result<(), String> {
        self.require_enabled()?;
        let prompt = {
            let prompts = self.inner.prompts.lock().unwrap();
            let Some(entry) = prompts.pending.get(&req.id) else {
                return Err(format!("{ERR_NOT_FOUND}: pairing prompt {:?}", req.id));
            };
            entry.prompt.clone()
        };
        validate_reply(&prompt, req)?;
        let result = match prompt.kind.as_str() {
            "pin-code-request" => ReplyResult {
                pincode: req.pincode.clone(),
                ..Default::default()
            },
            "passkey-request" => ReplyResult {
                passkey: req.passkey.unwrap_or(0),
                ..Default::default()
            },
            _ => ReplyResult {
                accept: req.accept.unwrap_or(false),
                ..Default::default()
            },
        };
        if !self.inner.resolve_pending(&req.id, Ok(result)) {
            return Err(format!("{ERR_NOT_FOUND}: pairing prompt {:?}", req.id));
        }
        Ok(())
    }

    pub fn pairing_cancel(&self, id: &str) -> Result<(), String> {
        self.require_enabled()?;
        let Some(entry) = self.inner.take_pending(id) else {
            return Err(format!("{ERR_NOT_FOUND}: pairing prompt {id:?}"));
        };
        if !entry.display {
            if let Some(tx) = entry.reply {
                let _ = tx.send(Err(PromptError::canceled("pairing canceled by user")));
            }
        }
        let cp = entry.prompt.clone();
        self.inner.emit(Event {
            event_type: "pairing-canceled".to_string(),
            adapter: cp.adapter.clone(),
            device: cp.device.clone(),
            pairing: Some(cp),
            reason: "canceled".to_string(),
            ..Default::default()
        });
        Ok(())
    }
}

fn env_disabled() -> bool {
    match std::env::var("AXCTL_BLUETOOTH") {
        Ok(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        ),
        Err(_) => false,
    }
}

pub fn resolve_adapter(snap: &Snapshot, param: &str) -> Result<Adapter, String> {
    if snap.adapters.is_empty() {
        return Err(format!(
            "{ERR_UNAVAILABLE}: no bluetooth adapters available"
        ));
    }
    let param = param.trim();
    if param.is_empty() {
        if snap.adapters.len() == 1 {
            return Ok(snap.adapters[0].clone());
        }
        let ids: Vec<&str> = snap.adapters.iter().map(|a| a.id.as_str()).collect();
        return Err(format!(
            "{ERR_INVALID_ARGUMENT}: multiple bluetooth adapters ({}); specify adapter",
            ids.join(", ")
        ));
    }
    for a in &snap.adapters {
        if a.id.eq_ignore_ascii_case(param)
            || a.path.eq_ignore_ascii_case(param)
            || (!a.address.is_empty() && a.address.eq_ignore_ascii_case(param))
            || a.id.eq_ignore_ascii_case(&adapter_id_from_path(param))
        {
            return Ok(a.clone());
        }
    }
    Err(format!("{ERR_NOT_FOUND}: bluetooth adapter {param:?}"))
}

pub fn resolve_device(
    snap: &Snapshot,
    adapter_param: &str,
    device_param: &str,
) -> Result<(Adapter, Device), String> {
    let device_param = device_param.trim();
    if device_param.is_empty() {
        return Err(format!("{ERR_INVALID_ARGUMENT}: device is required"));
    }
    let adapter_param = adapter_param.trim();
    let (address, path_adapter) = if let Some(stripped) = device_param.strip_prefix('/') {
        let _ = stripped;
        (
            address_from_path(device_param),
            adapter_id_from_path(device_param),
        )
    } else if let Some(idx) = device_param.find('/') {
        (
            device_param[idx + 1..].trim().to_string(),
            device_param[..idx].trim().to_string(),
        )
    } else {
        (device_param.to_string(), String::new())
    };
    if address.is_empty() {
        return Err(format!(
            "{ERR_INVALID_ARGUMENT}: invalid device {device_param:?}"
        ));
    }
    let mut constraint = String::new();
    if !adapter_param.is_empty() && !path_adapter.is_empty() {
        let a1 = resolve_adapter(snap, adapter_param)?;
        let a2 = resolve_adapter(snap, &path_adapter)?;
        if a1.id != a2.id {
            return Err(format!(
                "{ERR_INVALID_ARGUMENT}: device {device_param:?} is on adapter {}, not {}",
                a2.id, a1.id
            ));
        }
        constraint = a1.id.clone();
    } else if !adapter_param.is_empty() {
        constraint = resolve_adapter(snap, adapter_param)?.id;
    } else if !path_adapter.is_empty() {
        constraint = resolve_adapter(snap, &path_adapter)?.id;
    }
    let mut matches: Vec<Device> = Vec::new();
    for d in &snap.devices {
        if !d.address.eq_ignore_ascii_case(&address) {
            continue;
        }
        if !constraint.is_empty() && d.adapter != constraint {
            continue;
        }
        matches.push(d.clone());
    }
    if matches.is_empty() {
        for d in &snap.devices {
            if !constraint.is_empty() && d.adapter != constraint {
                continue;
            }
            if d.id == device_param || d.path == device_param {
                matches.push(d.clone());
            }
        }
    }
    if matches.is_empty() {
        return Err(format!(
            "{ERR_NOT_FOUND}: bluetooth device {device_param:?}"
        ));
    }
    if matches.len() > 1 {
        let ids: Vec<&str> = matches.iter().map(|d| d.adapter.as_str()).collect();
        return Err(format!(
            "{ERR_INVALID_ARGUMENT}: device {} found on multiple adapters ({}); specify adapter",
            address.to_uppercase(),
            ids.join(", ")
        ));
    }
    let dev = matches[0].clone();
    match resolve_adapter(snap, &dev.adapter) {
        Ok(ad) => Ok((ad, dev)),
        Err(e) => {
            if e.starts_with(ERR_NOT_FOUND) {
                Ok((
                    Adapter {
                        id: dev.adapter.clone(),
                        ..Default::default()
                    },
                    dev,
                ))
            } else {
                Err(e)
            }
        }
    }
}

fn is_alphanumeric(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase() || c.is_ascii_lowercase())
}

pub fn validate_reply(prompt: &PairingPrompt, req: &ReplyRequest) -> Result<(), String> {
    match prompt.kind.as_str() {
        "pin-code-request" => {
            if req.accept.is_some()
                || req.passkey.is_some()
                || req.pincode.is_empty()
                || req.pincode.len() > 16
                || !is_alphanumeric(&req.pincode)
            {
                return Err(format!(
                    "{ERR_INVALID_ARGUMENT}: pin-code-request requires a pincode of 1-16 alphanumeric characters"
                ));
            }
        }
        "passkey-request" => {
            if req.accept.is_some()
                || !req.pincode.is_empty()
                || req.passkey.is_none()
                || req.passkey.unwrap_or(0) > 999_999
            {
                return Err(format!(
                    "{ERR_INVALID_ARGUMENT}: passkey-request requires a passkey between 0 and 999999"
                ));
            }
        }
        "confirm-passkey" | "authorize" | "authorize-service" => {
            if req.accept.is_none() || !req.pincode.is_empty() || req.passkey.is_some() {
                return Err(format!(
                    "{ERR_INVALID_ARGUMENT}: {} requires an accept reply",
                    prompt.kind
                ));
            }
        }
        "pin-code-display" | "passkey-display" => {
            return Err(format!(
                "{ERR_INVALID_ARGUMENT}: {} prompts are display-only and do not accept replies",
                prompt.kind
            ));
        }
        other => {
            return Err(format!(
                "{ERR_INVALID_ARGUMENT}: unknown pairing prompt kind {other:?}"
            ));
        }
    }
    Ok(())
}
