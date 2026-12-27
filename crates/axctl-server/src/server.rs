use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;

use axctl_config::ConfigState;
use axctl_ipc::{Bundle, ConfigUniversal, StateCache};
use axctl_protocol::{
    ERR_NO_COMPOSITOR, ERR_NOT_SUPPORTED, LimitedReader, MAX_REQUEST_BYTES, RESULT_SUBSCRIBED,
    Request, Response, read_value, write_value,
};
use axctl_transport::verify_peer_uid;
use serde::Serialize;
use serde_json::Value;
use serde_json::value::RawValue;

use crate::dispatch::{Category, is_idle_action, method_requires_compositor, route_for_method};
use crate::hub::EventHub;

/// Context handed to category handlers: the narrow ports a handler may
/// use, without reaching into server internals.
#[derive(Clone)]
pub struct HandlerCtx {
    pub bundle: Bundle,
    pub cache: Arc<StateCache>,
    pub hub: EventHub,
    pub overview_open: Arc<RwLock<Option<bool>>>,
    pub keymon_status: Option<Arc<dyn KeymonStatusProbe>>,
    pub cfg_state: Arc<axctl_config::ConfigState>,
    pub app_revision: Arc<std::sync::atomic::AtomicU64>,
    pub apply_mu: Arc<std::sync::Mutex<()>>,
}

/// Narrow port for the keymon context, supplied through the
/// composition root: status reporting plus modifier-alone bind sync.
pub trait KeymonStatusProbe: Send + Sync {
    fn status_json(&self) -> Box<RawValue>;
    fn set_binds(&self, _binds: &std::collections::HashMap<String, String>) {}
}

/// One service category (for example `Window.`): the server routes by
/// prefix, the handler owns the action semantics and error texts.
pub trait CategoryHandler: Send + Sync {
    fn handle(
        &self,
        ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String>;
}

/// Live availability flags for `Service.Status`, supplied by the
/// composition root from each service's own status. The compositor name
/// and API version are filled in by the server.
#[derive(Debug, Clone, Copy, Default)]
pub struct ServiceStatusFlags {
    pub applications: bool,
    pub icons: bool,
    pub media: bool,
    pub notifications: bool,
    pub tray: bool,
    pub network: bool,
    pub audio: bool,
    pub bluetooth: bool,
    pub screenshot: bool,
}

pub trait ServiceStatusProbe: Send + Sync {
    fn flags(&self) -> ServiceStatusFlags;
}

#[derive(Debug, Clone, Default)]
pub struct StaticServiceStatusProbe(pub ServiceStatusFlags);

impl ServiceStatusProbe for StaticServiceStatusProbe {
    fn flags(&self) -> ServiceStatusFlags {
        self.0
    }
}

/// Wire shape of `Service.Status`. Field declaration order is
/// alphabetical because Go marshals the result map with sorted keys.
#[derive(Debug, Serialize)]
struct ServiceStatusWire {
    #[serde(rename = "apiVersion")]
    api_version: u32,
    applications: bool,
    audio: bool,
    bluetooth: bool,
    compositor: String,
    icons: bool,
    media: bool,
    network: bool,
    notifications: bool,
    screenshot: bool,
    tray: bool,
}

#[derive(Default)]
pub struct ServerOptions {
    pub handlers: HashMap<Category, Arc<dyn CategoryHandler>>,
    pub idle_handler: Option<Arc<dyn CategoryHandler>>,
    pub status_probe: Option<Arc<dyn ServiceStatusProbe>>,
    pub keymon_status: Option<Arc<dyn KeymonStatusProbe>>,
    pub max_request_bytes: Option<usize>,
}

pub struct Server {
    bundle: Bundle,
    cfg_state: Arc<ConfigState>,
    app_revision: Arc<std::sync::atomic::AtomicU64>,
    /// Serializes config mutations (plan -> write/compositor -> commit).
    pub apply_mu: Arc<std::sync::Mutex<()>>,
    socket_path: PathBuf,
    cache: Arc<StateCache>,
    overview_open: Arc<RwLock<Option<bool>>>,
    hub: EventHub,
    handlers: HashMap<Category, Arc<dyn CategoryHandler>>,
    idle_handler: Option<Arc<dyn CategoryHandler>>,
    status_probe: Arc<dyn ServiceStatusProbe>,
    keymon_status: Option<Arc<dyn KeymonStatusProbe>>,
    max_request_bytes: usize,
    next_client_id: AtomicU64,
    active_connections: AtomicUsize,
    watch_started: AtomicBool,
}

const MAX_SIMULTANEOUS_CONNECTIONS: usize = 256;

/// Seeds the state cache from the live bundle (errors ignored, as in
/// Go's `initCache`).
fn init_cache(bundle: &Bundle, cache: &StateCache) {
    if let Some(windows) = &bundle.windows {
        if let Ok(list) = windows.list_windows() {
            cache.set_windows(list);
        }
        if let Ok(active_id) = windows.active_window() {
            if !active_id.is_empty() {
                cache.mark_window_focused(&active_id);
            }
        }
    }
    if let Some(workspaces) = &bundle.workspaces {
        if let Ok(list) = workspaces.list_workspaces() {
            cache.set_workspaces(list);
        }
    }
    if let Some(monitors) = &bundle.monitors {
        if let Ok(list) = monitors.list_monitors() {
            cache.set_monitors(list);
        }
    }
}

enum DispatchOutcome {
    Respond(Response),
    Subscribed(Response),
}

impl Server {
    pub fn new(bundle: Bundle, socket_path: PathBuf) -> Self {
        Self::with_options(bundle, socket_path, ServerOptions::default())
    }

    pub fn with_options(bundle: Bundle, socket_path: PathBuf, options: ServerOptions) -> Self {
        let cache = Arc::new(StateCache::new());
        let overview_open = Arc::new(RwLock::new(None));
        let hub = EventHub::new(cache.clone(), overview_open.clone());
        if !bundle.is_zero() {
            init_cache(&bundle, &cache);
        }
        Self {
            bundle,
            cfg_state: Arc::new(ConfigState::new()),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            socket_path,
            cache,
            overview_open,
            hub,
            handlers: options.handlers,
            idle_handler: options.idle_handler,
            status_probe: options
                .status_probe
                .unwrap_or_else(|| Arc::new(StaticServiceStatusProbe::default())),
            keymon_status: options.keymon_status,
            max_request_bytes: options.max_request_bytes.unwrap_or(MAX_REQUEST_BYTES),
            next_client_id: AtomicU64::new(1),
            active_connections: AtomicUsize::new(0),
            watch_started: AtomicBool::new(false),
        }
    }

    pub fn hub(&self) -> EventHub {
        self.hub.clone()
    }

    pub fn cache(&self) -> Arc<StateCache> {
        self.cache.clone()
    }

    pub fn app_revision(&self) -> Arc<std::sync::atomic::AtomicU64> {
        self.app_revision.clone()
    }

    pub fn cfg_state(&self) -> Arc<ConfigState> {
        self.cfg_state.clone()
    }

    pub fn apply_lock(&self) -> Arc<std::sync::Mutex<()>> {
        self.apply_mu.clone()
    }

    /// Seeds the cached config payload (called after a successful
    /// startup/reload apply).
    pub fn seed_config_state(&self, payload: ConfigUniversal) {
        self.cfg_state.seed(payload);
        self.sync_key_monitor();
    }

    pub fn socket_path(&self) -> &PathBuf {
        &self.socket_path
    }

    fn ctx(&self) -> HandlerCtx {
        HandlerCtx {
            bundle: self.bundle.clone(),
            cache: self.cache.clone(),
            hub: self.hub.clone(),
            overview_open: self.overview_open.clone(),
            keymon_status: self.keymon_status.clone(),
            cfg_state: self.cfg_state.clone(),
            app_revision: self.app_revision.clone(),
            apply_mu: self.apply_mu.clone(),
        }
    }

    /// Re-registers modifier-alone binds with keymon (niri only, where
    /// the compositor cannot express released-alone semantics).
    pub fn sync_key_monitor(&self) {
        let Some(probe) = &self.keymon_status else {
            return;
        };
        if self.bundle.backend_name() != "niri" {
            probe.set_binds(&std::collections::HashMap::new());
            return;
        }
        let binds = match self.cfg_state.current() {
            Some(payload) => axctl_config::keymon_binds_from_payload(&payload),
            None => std::collections::HashMap::new(),
        };
        probe.set_binds(&binds);
    }

    fn service_status(&self) -> Box<RawValue> {
        let flags = self.status_probe.flags();
        axctl_protocol::raw_value(&ServiceStatusWire {
            api_version: 1,
            applications: flags.applications,
            audio: flags.audio,
            bluetooth: flags.bluetooth,
            compositor: self.bundle.backend_name().to_string(),
            icons: flags.icons,
            media: flags.media,
            network: flags.network,
            notifications: flags.notifications,
            screenshot: flags.screenshot,
            tray: flags.tray,
        })
    }

    fn dispatch(&self, req: &Request) -> DispatchOutcome {
        let id = req.id.clone();
        let method = req.method.as_str();

        if method == "Overview.Toggle" {
            let outcome = match &self.bundle.workspaces {
                Some(workspaces) => workspaces
                    .toggle_overview()
                    .map(|_| None)
                    .map_err(|e| e.to_string()),
                None => Err(ERR_NOT_SUPPORTED.to_string()),
            };
            return DispatchOutcome::Respond(match outcome {
                Ok(result) => Response::from_outcome(id, true, result, None),
                Err(error) => Response::from_outcome(id, true, None, Some(error)),
            });
        }
        if method == "Service.Status" {
            return DispatchOutcome::Respond(Response::result_raw(id, self.service_status()));
        }

        let Some((category, action)) = route_for_method(method) else {
            return DispatchOutcome::Respond(Response::from_outcome(id, false, None, None));
        };

        if category == Category::System && action == "Subscribe" {
            return DispatchOutcome::Subscribed(Response::result(
                id,
                Value::String(RESULT_SUBSCRIBED.to_string()),
            ));
        }

        let handler = if category == Category::System && is_idle_action(action) {
            self.idle_handler.as_ref()
        } else {
            self.handlers.get(&category)
        };
        let null_raw = RawValue::from_string("null".to_string()).unwrap();
        let params_arg: Option<&RawValue> = match &req.params {
            None => None,
            Some(None) => {
                if matches!(
                    category,
                    Category::Clipboard | Category::Bluetooth | Category::Darkmode
                ) {
                    None
                } else {
                    Some(&*null_raw)
                }
            }
            Some(Some(raw)) => Some(raw.as_ref()),
        };
        let outcome = match handler {
            Some(handler) => handler.handle(&self.ctx(), action, params_arg),
            None => {
                if category == Category::System && is_idle_action(action) {
                    Err("Idle management not supported on this session".to_string())
                } else {
                    Err(ERR_NOT_SUPPORTED.to_string())
                }
            }
        };
        DispatchOutcome::Respond(match outcome {
            Ok(result) => Response::from_outcome(id, true, result, None),
            Err(error) => Response::from_outcome(id, true, None, Some(error)),
        })
    }

    /// Blocking accept loop. Removes any stale socket file first, like
    /// the Go server.
    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let _ = std::fs::remove_file(&self.socket_path);
        let listener = UnixListener::bind(&self.socket_path)?;
        self.serve(listener)
    }

    /// Blocking accept loop on an already-bound listener (tests).
    pub fn serve(self: &Arc<Self>, listener: UnixListener) -> std::io::Result<()> {
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let active = self.active_connections.fetch_add(1, Ordering::SeqCst) + 1;
                    if active > MAX_SIMULTANEOUS_CONNECTIONS {
                        self.active_connections.fetch_sub(1, Ordering::SeqCst);
                        eprintln!("[axctl] rejected connection: too many simultaneous connections");
                        drop(stream);
                        continue;
                    }
                    let server = self.clone();
                    thread::spawn(move || {
                        server.handle_connection(stream);
                        server.active_connections.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(_) => continue,
            }
        }
        Ok(())
    }

    fn handle_connection(&self, stream: UnixStream) {
        if let Err(error) = verify_peer_uid(&stream) {
            println!("[axctl] rejected connection: {error}");
            return;
        }
        let client_id = self.next_client_id.fetch_add(1, Ordering::Relaxed);
        let mut writer = match stream.try_clone() {
            Ok(writer) => writer,
            Err(_) => return,
        };
        let mut reader = LimitedReader::new(BufReader::new(stream), self.max_request_bytes);

        loop {
            reader.reset(self.max_request_bytes);
            let value = match read_value(&mut reader) {
                Ok(Some(value)) => value,
                Ok(None) => break,
                Err(_) => break,
            };
            let req: Request = match serde_json::from_value(value) {
                Ok(req) => req,
                Err(_) => break,
            };

            if self.bundle.is_zero() && method_requires_compositor(&req.method) {
                if write_value(
                    &mut writer,
                    &Response::error(req.id.clone(), ERR_NO_COMPOSITOR),
                )
                .is_err()
                {
                    break;
                }
                continue;
            }

            match self.dispatch(&req) {
                DispatchOutcome::Respond(response) => {
                    if write_value(&mut writer, &response).is_err() {
                        break;
                    }
                }
                DispatchOutcome::Subscribed(response) => {
                    if write_value(&mut writer, &response).is_err() {
                        break;
                    }
                    match writer.try_clone() {
                        Ok(hub_stream) => self.hub.register(client_id, hub_stream),
                        Err(_) => break,
                    }
                    // The connection now belongs to the hub; drain and
                    // ignore whatever the client sends next.
                    loop {
                        reader.reset(self.max_request_bytes);
                        match read_value(&mut reader) {
                            Ok(Some(_)) => continue,
                            _ => break,
                        }
                    }
                    break;
                }
            }
        }
        self.hub.unregister(client_id);
        let _ = writer.flush();
    }

    /// Test/support helper: whether the overview flag is set.
    pub fn overview_open(&self) -> Option<bool> {
        *self.overview_open.read().unwrap()
    }

    pub fn set_overview_open(&self, open: Option<bool>) {
        *self.overview_open.write().unwrap() = open;
    }

    pub(crate) fn init_cache(&self) {
        init_cache(&self.bundle, &self.cache);
    }

    /// Subscribes to compositor events and starts the watch loop that
    /// maintains the cache and broadcasts `Event.*` notifications.
    /// Returns false when there is no event source or watching was
    /// already started.
    pub fn start_event_watching(self: &Arc<Self>) -> bool {
        let Some(events) = &self.bundle.events else {
            return false;
        };
        if self.watch_started.swap(true, Ordering::SeqCst) {
            return false;
        }
        let receiver = match events.subscribe() {
            Ok(receiver) => receiver,
            Err(err) => {
                println!("[Server] Error subscribing to events: {err}");
                self.watch_started.store(false, Ordering::SeqCst);
                return false;
            }
        };
        let events = events.clone();
        let server = self.clone();
        thread::spawn(move || {
            let mut receiver = receiver;
            let mut backoff = std::time::Duration::from_millis(500);
            loop {
                for event in &receiver {
                    server.handle_compositor_event(event);
                }
                server.watch_started.store(false, Ordering::SeqCst);
                loop {
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(std::time::Duration::from_secs(5));
                    if server.bundle.events.is_none() {
                        return;
                    }
                    if server.watch_started.swap(true, Ordering::SeqCst) {
                        return;
                    }
                    match events.subscribe() {
                        Ok(new_receiver) => {
                            receiver = new_receiver;
                            backoff = std::time::Duration::from_millis(500);
                            break;
                        }
                        Err(err) => {
                            println!("[Server] Error subscribing to events: {err}");
                            server.watch_started.store(false, Ordering::SeqCst);
                        }
                    }
                }
            }
        });
        true
    }
}
