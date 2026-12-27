//! BlueZ backend runtime: one system-bus connection on a dedicated
//! tokio-current-thread thread, the pairing agent object, signal
//! watching, and the command bridge used by the synchronous Service
//! facade. Ported from Go `backend_bluez.go`/`agent.go`/`bluezutil.go`.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use zbus::fdo::RequestNameFlags;
use zbus::message::Type;
use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedObjectPath, OwnedVariant};
use zbus::{Connection, MatchRule, MessageStream, Proxy, interface};

use crate::{
    Adapter, AdapterSetRequest, Device, DeviceSetRequest, DiscoveryFilter, ERR_CANCELED,
    ERR_IN_PROGRESS, ERR_INVALID_ARGUMENT, ERR_NOT_FOUND, ERR_PERMISSION, ERR_UNAVAILABLE,
    ERR_UNSUPPORTED, Event, PromptError, Service, ServiceInner, Snapshot, adapter_id_from_path,
    address_from_path, composite_device_id,
};

const BLUEZ_DEST: &str = "org.bluez";
const ADAPTER_IFACE: &str = "org.bluez.Adapter1";
const DEVICE_IFACE: &str = "org.bluez.Device1";
const BATTERY_IFACE: &str = "org.bluez.Battery1";
const OBJ_MGR_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const AGENT_MGR_PATH: &str = "/org/bluez";
const AGENT_MGR_IFACE: &str = "org.bluez.AgentManager1";
const AGENT_PATH: &str = "/org/axctl/bluetooth/agent";

// ---------------------------------------------------------------------
// Command bridge (sync facade -> runtime thread).

#[allow(dead_code)]
pub(crate) enum Reply<T> {
    Std(std::sync::mpsc::Sender<Result<T, String>>),
    Tokio(oneshot::Sender<Result<T, String>>),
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
    Snapshot {
        reply: Reply<Snapshot>,
    },
    SetAdapter {
        adapter_id: String,
        req: AdapterSetRequest,
        reply: Reply<()>,
    },
    StartDiscovery {
        adapter_id: String,
        filter: DiscoveryFilter,
        reply: Reply<()>,
    },
    StopDiscovery {
        adapter_id: String,
        reply: Reply<()>,
    },
    DiscoveryFilters {
        adapter_id: String,
        reply: Reply<Vec<String>>,
    },
    RemoveDevice {
        adapter_id: String,
        address: String,
        reply: Reply<()>,
    },
    Pair {
        adapter_id: String,
        address: String,
        reply: Reply<()>,
    },
    CancelPairing {
        adapter_id: String,
        address: String,
        reply: Reply<()>,
    },
    Connect {
        adapter_id: String,
        address: String,
        reply: Reply<()>,
    },
    Disconnect {
        adapter_id: String,
        address: String,
        reply: Reply<()>,
    },
    ConnectProfile {
        adapter_id: String,
        address: String,
        uuid: String,
        reply: Reply<()>,
    },
    DisconnectProfile {
        adapter_id: String,
        address: String,
        uuid: String,
        reply: Reply<()>,
    },
    SetDevice {
        adapter_id: String,
        address: String,
        req: DeviceSetRequest,
        reply: Reply<()>,
    },
    RegisterAgent {
        reply: Reply<()>,
    },
    UnregisterAgent {
        reply: Reply<()>,
    },
    SetCapability {
        capability: String,
        reply: Reply<()>,
    },
    StartWatch {
        reply: Reply<()>,
    },
    Shutdown {
        reply: Reply<()>,
    },
}

pub(crate) fn call<R>(
    service: &Service,
    build: impl FnOnce(Reply<R>) -> Command,
) -> Result<R, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let command = build(Reply::Std(tx));
    let sender = service
        .inner
        .backend_tx
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| format!("{ERR_UNAVAILABLE}: bluez backend closed"))?;
    sender
        .send(command)
        .map_err(|_| format!("{ERR_UNAVAILABLE}: bluez backend closed"))?;
    match rx.recv_timeout(Duration::from_secs(180)) {
        Ok(result) => result,
        Err(_) => Err(format!("{ERR_CANCELED}: bluetooth operation timed out")),
    }
}

#[allow(dead_code)]
pub(crate) async fn snapshot(inner: &ServiceInner) -> Result<Snapshot, String> {
    let (tx, rx) = oneshot::channel();
    let sender = inner
        .backend_tx
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| format!("{ERR_UNAVAILABLE}: bluez backend closed"))?;
    sender
        .send(Command::Snapshot {
            reply: Reply::Tokio(tx),
        })
        .map_err(|_| format!("{ERR_UNAVAILABLE}: bluez backend closed"))?;
    rx.await
        .map_err(|_| format!("{ERR_UNAVAILABLE}: bluez backend closed"))?
}

// ---------------------------------------------------------------------
// Agent error type with custom D-Bus error names.

struct AgentError {
    name: &'static str,
    msg: String,
}

impl zbus::DBusError for AgentError {
    fn create_reply(&self, call: &zbus::message::Header<'_>) -> zbus::Result<zbus::Message> {
        zbus::Message::error(call, self.name).build(&(self.msg.as_str(),))
    }
    fn name(&self) -> zbus::names::ErrorName<'_> {
        zbus::names::ErrorName::from_static_str_unchecked(self.name)
    }
    fn description(&self) -> Option<&str> {
        Some(&self.msg)
    }
}

fn agent_error(err: PromptError) -> AgentError {
    let msg = err.text();
    let name = if msg.contains("timed out") {
        "org.bluez.Error.AuthenticationTimeout"
    } else if msg.contains(ERR_CANCELED) {
        "org.bluez.Error.Canceled"
    } else {
        "org.bluez.Error.Rejected"
    };
    AgentError { name, msg }
}

type AgentConn = Arc<Mutex<Option<Connection>>>;

struct AgentIface {
    inner: Arc<ServiceInner>,
    conn: AgentConn,
}

impl AgentIface {
    async fn prime_device_name_cache(&self, device_path: &str) {
        if !self.inner.lookup_device_name(device_path).is_empty() {
            return;
        }
        let conn = { self.conn.lock().unwrap().clone() };
        let Some(conn) = conn else {
            return;
        };
        let Ok(proxy) = Proxy::new(&conn, BLUEZ_DEST, device_path.to_string(), DEVICE_IFACE).await
        else {
            return;
        };
        let name = tokio::time::timeout(Duration::from_secs(2), async {
            if let Ok(name) = proxy.get_property::<String>("Name").await {
                if !name.is_empty() {
                    return Some(name);
                }
            }
            if let Ok(alias) = proxy.get_property::<String>("Alias").await {
                if !alias.is_empty() {
                    return Some(alias);
                }
            }
            None
        })
        .await;
        if let Ok(Some(name)) = name {
            self.inner
                .cache_device_name(&address_from_path(device_path), &name);
        }
    }
}

#[interface(name = "org.bluez.Agent1")]
impl AgentIface {
    async fn release(&self) {
        self.inner.agent_released();
    }

    async fn request_pin_code(&self, device: zbus::ObjectPath<'_>) -> Result<String, AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        match self
            .inner
            .ask_prompt("pin-code-request", device.as_str(), None)
            .await
        {
            Ok(r) => Ok(r.pincode),
            Err(e) => Err(agent_error(e)),
        }
    }

    async fn display_pin_code(
        &self,
        device: zbus::ObjectPath<'_>,
        pincode: String,
    ) -> Result<(), AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        self.inner
            .display_prompt(
                "pin-code-display",
                device.as_str(),
                Some(crate::PromptFill::Pincode(pincode)),
            )
            .await
            .map_err(agent_error)
    }

    async fn request_passkey(&self, device: zbus::ObjectPath<'_>) -> Result<u32, AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        match self
            .inner
            .ask_prompt("passkey-request", device.as_str(), None)
            .await
        {
            Ok(r) => Ok(r.passkey),
            Err(e) => Err(agent_error(e)),
        }
    }

    async fn display_passkey(
        &self,
        device: zbus::ObjectPath<'_>,
        passkey: u32,
        entered: u16,
    ) -> Result<(), AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        self.inner
            .display_prompt(
                "passkey-display",
                device.as_str(),
                Some(crate::PromptFill::Passkey { passkey, entered }),
            )
            .await
            .map_err(agent_error)
    }

    async fn request_confirmation(
        &self,
        device: zbus::ObjectPath<'_>,
        passkey: u32,
    ) -> Result<(), AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        match self
            .inner
            .ask_prompt(
                "confirm-passkey",
                device.as_str(),
                Some(crate::PromptFill::Confirm(passkey)),
            )
            .await
        {
            Ok(r) => {
                if r.accept {
                    Ok(())
                } else {
                    Err(agent_error(PromptError::Message(format!(
                        "{ERR_PERMISSION}: user rejected pairing confirmation"
                    ))))
                }
            }
            Err(e) => Err(agent_error(e)),
        }
    }

    async fn request_authorization(&self, device: zbus::ObjectPath<'_>) -> Result<(), AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        match self
            .inner
            .ask_prompt("authorize", device.as_str(), None)
            .await
        {
            Ok(r) => {
                if r.accept {
                    Ok(())
                } else {
                    Err(agent_error(PromptError::Message(format!(
                        "{ERR_PERMISSION}: user rejected authorization"
                    ))))
                }
            }
            Err(e) => Err(agent_error(e)),
        }
    }

    async fn authorize_service(
        &self,
        device: zbus::ObjectPath<'_>,
        uuid: String,
    ) -> Result<(), AgentError> {
        self.prime_device_name_cache(device.as_str()).await;
        match self
            .inner
            .ask_prompt(
                "authorize-service",
                device.as_str(),
                Some(crate::PromptFill::ServiceUuid(uuid)),
            )
            .await
        {
            Ok(r) => {
                if r.accept {
                    Ok(())
                } else {
                    Err(agent_error(PromptError::Message(format!(
                        "{ERR_PERMISSION}: user rejected service authorization"
                    ))))
                }
            }
            Err(e) => Err(agent_error(e)),
        }
    }

    async fn cancel(&self) {
        self.inner.agent_canceled();
    }
}

// ---------------------------------------------------------------------
// Runtime.

struct RuntimeState {
    inner: Arc<ServiceInner>,
    conn: Option<Connection>,
    agent_conn: AgentConn,
    watch_started: bool,
}

async fn build_agent_connection(
    inner: &Arc<ServiceInner>,
    conn_holder: &AgentConn,
) -> Result<Connection, String> {
    let iface = AgentIface {
        inner: inner.clone(),
        conn: conn_holder.clone(),
    };
    let conn = zbus::connection::Builder::system()
        .serve_at(AGENT_PATH, iface)
        .build()
        .await
        .map_err(|e| format!("{ERR_UNAVAILABLE}: connecting to system bus: {e}"))?;
    *conn_holder.lock().unwrap() = Some(conn.clone());
    Ok(conn)
}

async fn managed_objects_conn(
    conn: &Connection,
) -> Result<HashMap<String, HashMap<String, HashMap<String, OwnedVariant>>>, String> {
    probe_conn(conn).await?;
    let proxy = Proxy::new(conn, BLUEZ_DEST, "/", OBJ_MGR_IFACE)
        .await
        .map_err(|e| map_bluez_error(&e))?;
    let result: Option<HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>> =
        proxy
            .call_with_flags("GetManagedObjects", MethodFlags::NO_AUTO_START, &())
            .await
            .map_err(|e| map_bluez_error(&e))?;
    let objects =
        result.ok_or_else(|| "bluez: parsing managed objects: missing reply".to_string())?;
    Ok(objects
        .into_iter()
        .map(|(path, ifaces)| (path.to_string(), ifaces))
        .collect())
}

async fn snapshot_conn(conn: &Connection) -> Result<Snapshot, String> {
    let objects = managed_objects_conn(conn).await?;
    Ok(parse_managed_objects(objects))
}

async fn resolve_device_path_conn(
    inner: &Arc<ServiceInner>,
    conn: &Connection,
    adapter_id: &str,
    address: &str,
) -> Result<String, String> {
    let snap = snapshot_conn(conn).await?;
    inner.update_device_names(&snap);
    for d in &snap.devices {
        if d.adapter.eq_ignore_ascii_case(adapter_id) && d.address.eq_ignore_ascii_case(address) {
            return Ok(d.path.clone());
        }
    }
    Err(format!(
        "{ERR_NOT_FOUND}: bluetooth device {address:?} on adapter {adapter_id:?}"
    ))
}

async fn call_method_conn(
    conn: &Connection,
    path: &str,
    iface: &str,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<(), String> {
    let proxy = Proxy::new(conn, BLUEZ_DEST, path.to_string(), iface)
        .await
        .map_err(|e| map_bluez_error(&e))?;
    let _: Option<()> = proxy
        .call_with_flags(method, MethodFlags::NO_AUTO_START, body)
        .await
        .map_err(|e| map_bluez_error(&e))?;
    Ok(())
}

async fn device_call_conn(
    inner: &Arc<ServiceInner>,
    conn: &Connection,
    adapter_id: &str,
    address: &str,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<(), String> {
    let path = resolve_device_path_conn(inner, conn, adapter_id, address).await?;
    call_method_conn(conn, &path, DEVICE_IFACE, method, body).await
}

impl RuntimeState {
    async fn ensure_conn(&mut self) -> Result<Connection, String> {
        if let Some(conn) = &self.conn {
            return Ok(conn.clone());
        }
        let conn = build_agent_connection(&self.inner, &self.agent_conn).await?;
        self.conn = Some(conn.clone());
        Ok(conn)
    }

    async fn probe(&mut self) -> Result<Connection, String> {
        let conn = self.ensure_conn().await?;
        probe_conn(&conn).await?;
        Ok(conn)
    }

    async fn managed_objects(
        &mut self,
    ) -> Result<HashMap<String, HashMap<String, HashMap<String, OwnedVariant>>>, String> {
        let conn = self.ensure_conn().await?;
        managed_objects_conn(&conn).await
    }

    async fn snapshot(&mut self) -> Result<Snapshot, String> {
        let objects = self.managed_objects().await?;
        let snap = parse_managed_objects(objects);
        self.inner.update_device_names(&snap);
        Ok(snap)
    }

    async fn resolve_adapter_path(&mut self, adapter_id: &str) -> Result<String, String> {
        let snap = self.snapshot().await?;
        for a in &snap.adapters {
            if a.id.eq_ignore_ascii_case(adapter_id) {
                return Ok(a.path.clone());
            }
        }
        Err(format!("{ERR_NOT_FOUND}: bluetooth adapter {adapter_id:?}"))
    }

    async fn resolve_device_path(
        &mut self,
        adapter_id: &str,
        address: &str,
    ) -> Result<String, String> {
        let conn = self.ensure_conn().await?;
        resolve_device_path_conn(&self.inner, &conn, adapter_id, address).await
    }

    async fn call_method(
        &mut self,
        path: &str,
        iface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::DynamicType),
    ) -> Result<(), String> {
        let conn = self.ensure_conn().await?;
        call_method_conn(&conn, path, iface, method, body).await
    }

    async fn set_property(
        &mut self,
        path: &str,
        iface: &str,
        prop: &str,
        value: OwnedVariant,
    ) -> Result<(), String> {
        self.call_method(path, PROPS_IFACE, "Set", &(iface, prop, value))
            .await
    }

    async fn register_agent(&mut self) -> Result<(), String> {
        let conn = self.probe().await?;
        if self.inner.agent_registered.load(Ordering::SeqCst) {
            return Ok(());
        }
        let capability = self.inner.state.lock().unwrap().agent_capability.clone();
        let capability = if capability.is_empty() {
            crate::CAP_KEYBOARD_DISPLAY.to_string()
        } else {
            capability
        };
        let proxy = Proxy::new(&conn, BLUEZ_DEST, AGENT_MGR_PATH, AGENT_MGR_IFACE)
            .await
            .map_err(|e| map_bluez_error(&e))?;
        let result: Result<Option<()>, zbus::Error> = proxy
            .call_with_flags(
                "RegisterAgent",
                MethodFlags::NO_AUTO_START,
                &(
                    zbus::ObjectPath::from_static_str_unchecked(AGENT_PATH),
                    capability.as_str(),
                ),
            )
            .await;
        match result {
            Ok(_) => {}
            Err(e) => {
                let (name, _, _) = error_parts(&e);
                if name != "org.bluez.Error.AlreadyExists" {
                    return Err(map_bluez_error(&e));
                }
            }
        }
        self.inner.agent_registered.store(true, Ordering::SeqCst);
        self.inner.emit(Event {
            event_type: "agent-changed".to_string(),
            action: "changed".to_string(),
            reason: "registered".to_string(),
            ..Default::default()
        });
        Ok(())
    }

    async fn unregister_agent(&mut self) -> Result<(), String> {
        if !self.inner.agent_registered.load(Ordering::SeqCst) {
            return Ok(());
        }
        let result = self
            .call_method(
                AGENT_MGR_PATH,
                AGENT_MGR_IFACE,
                "UnregisterAgent",
                &(AGENT_PATH,),
            )
            .await;
        self.inner.agent_registered.store(false, Ordering::SeqCst);
        result
    }
}

pub(crate) fn run_runtime(
    inner: Arc<ServiceInner>,
    mut rx: tokio_mpsc::UnboundedReceiver<Command>,
) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => return,
    };
    runtime.block_on(async move {
        let mut state = RuntimeState {
            inner: inner.clone(),
            conn: None,
            agent_conn: Arc::new(Mutex::new(None)),
            watch_started: false,
        };
        while let Some(command) = rx.recv().await {
            match command {
                Command::Snapshot { reply } => {
                    reply.send(state.snapshot().await);
                }
                Command::SetAdapter {
                    adapter_id,
                    req,
                    reply,
                } => {
                    reply.send(state.op_set_adapter(&adapter_id, &req).await);
                }
                Command::StartDiscovery {
                    adapter_id,
                    filter,
                    reply,
                } => {
                    reply.send(state.op_start_discovery(&adapter_id, &filter).await);
                }
                Command::StopDiscovery { adapter_id, reply } => {
                    reply.send(
                        (async {
                            let path = state.resolve_adapter_path(&adapter_id).await?;
                            state
                                .call_method(&path, ADAPTER_IFACE, "StopDiscovery", &())
                                .await
                        })
                        .await,
                    );
                }
                Command::DiscoveryFilters { adapter_id, reply } => {
                    reply.send(state.op_discovery_filters(&adapter_id).await);
                }
                Command::RemoveDevice {
                    adapter_id,
                    address,
                    reply,
                } => {
                    let result = async {
                        let adapter_path = state.resolve_adapter_path(&adapter_id).await?;
                        let device_path = state.resolve_device_path(&adapter_id, &address).await?;
                        state
                            .call_method(
                                &adapter_path,
                                ADAPTER_IFACE,
                                "RemoveDevice",
                                &(device_path.as_str(),),
                            )
                            .await
                    }
                    .await;
                    reply.send(result);
                }
                Command::Pair {
                    adapter_id,
                    address,
                    reply,
                } => match state.ensure_conn().await {
                    Ok(conn) => {
                        let inner = state.inner.clone();
                        tokio::spawn(async move {
                            let result =
                                device_call_conn(&inner, &conn, &adapter_id, &address, "Pair", &())
                                    .await;
                            if result.is_ok() {
                                if let Ok(snap) = snapshot_conn(&conn).await {
                                    inner.update_device_names(&snap);
                                }
                            }
                            reply.send(result);
                        });
                    }
                    Err(e) => reply.send(Err(e)),
                },
                Command::CancelPairing {
                    adapter_id,
                    address,
                    reply,
                } => {
                    reply.send(
                        state
                            .op_device_call(&adapter_id, &address, "CancelPairing", ())
                            .await,
                    );
                }
                Command::Connect {
                    adapter_id,
                    address,
                    reply,
                } => match state.ensure_conn().await {
                    Ok(conn) => {
                        let inner = state.inner.clone();
                        tokio::spawn(async move {
                            let result = device_call_conn(
                                &inner,
                                &conn,
                                &adapter_id,
                                &address,
                                "Connect",
                                &(),
                            )
                            .await;
                            if result.is_ok() {
                                if let Ok(snap) = snapshot_conn(&conn).await {
                                    inner.update_device_names(&snap);
                                }
                            }
                            reply.send(result);
                        });
                    }
                    Err(e) => reply.send(Err(e)),
                },
                Command::Disconnect {
                    adapter_id,
                    address,
                    reply,
                } => {
                    reply.send(
                        state
                            .op_device_call(&adapter_id, &address, "Disconnect", ())
                            .await,
                    );
                }
                Command::ConnectProfile {
                    adapter_id,
                    address,
                    uuid,
                    reply,
                } => match state.ensure_conn().await {
                    Ok(conn) => {
                        let inner = state.inner.clone();
                        tokio::spawn(async move {
                            let body = (uuid.as_str(),);
                            let result = device_call_conn(
                                &inner,
                                &conn,
                                &adapter_id,
                                &address,
                                "ConnectProfile",
                                &body,
                            )
                            .await;
                            if result.is_ok() {
                                if let Ok(snap) = snapshot_conn(&conn).await {
                                    inner.update_device_names(&snap);
                                }
                            }
                            reply.send(result);
                        });
                    }
                    Err(e) => reply.send(Err(e)),
                },
                Command::DisconnectProfile {
                    adapter_id,
                    address,
                    uuid,
                    reply,
                } => {
                    reply.send(
                        state
                            .op_device_call(
                                &adapter_id,
                                &address,
                                "DisconnectProfile",
                                (uuid.as_str(),),
                            )
                            .await,
                    );
                }
                Command::SetDevice {
                    adapter_id,
                    address,
                    req,
                    reply,
                } => {
                    reply.send(state.op_set_device(&adapter_id, &address, &req).await);
                }
                Command::RegisterAgent { reply } => {
                    reply.send(state.register_agent().await);
                }
                Command::UnregisterAgent { reply } => {
                    reply.send(state.unregister_agent().await);
                }
                Command::SetCapability { capability, reply } => {
                    let result = async {
                        if state.inner.agent_registered.load(Ordering::SeqCst) {
                            state.unregister_agent().await?;
                            state.register_agent().await?;
                        }
                        Ok::<(), String>(())
                    }
                    .await;
                    let _ = capability;
                    reply.send(result);
                }
                Command::StartWatch { reply } => {
                    if !state.watch_started {
                        state.watch_started = true;
                        let inner_clone = state.inner.clone();
                        let holder = state.agent_conn.clone();
                        let existing = state.conn.clone();
                        tokio::spawn(async move {
                            watch_supervisor(inner_clone, existing, holder).await;
                        });
                    }
                    reply.send(Ok(()));
                }
                Command::Shutdown { reply } => {
                    reply.send(Ok(()));
                    break;
                }
            }
        }
    });
}

async fn watch_supervisor(
    inner: Arc<ServiceInner>,
    existing: Option<Connection>,
    holder: AgentConn,
) {
    let conn = if let Some(conn) = existing {
        conn
    } else {
        let mut backoff = Duration::from_secs(1);
        loop {
            if inner.shutdown.load(Ordering::SeqCst) {
                return;
            }
            match build_agent_connection(&inner, &holder).await {
                Ok(conn) => break conn,
                Err(_) => {
                    if inner.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    tokio::time::sleep(backoff).await;
                    if inner.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    };
    watch_loop(inner, conn).await;
}

impl RuntimeState {
    async fn op_set_adapter(
        &mut self,
        adapter_id: &str,
        req: &AdapterSetRequest,
    ) -> Result<(), String> {
        let path = self.resolve_adapter_path(adapter_id).await?;
        if let Some(v) = &req.alias {
            self.set_property(&path, ADAPTER_IFACE, "Alias", var(v.as_str()))
                .await?;
        }
        if let Some(v) = req.powered {
            self.set_property(&path, ADAPTER_IFACE, "Powered", OwnedVariant::from(v))
                .await?;
        }
        if let Some(v) = req.discoverable {
            self.set_property(&path, ADAPTER_IFACE, "Discoverable", OwnedVariant::from(v))
                .await?;
        }
        if let Some(v) = req.discoverable_timeout {
            self.set_property(
                &path,
                ADAPTER_IFACE,
                "DiscoverableTimeout",
                OwnedVariant::from(v),
            )
            .await?;
        }
        if let Some(v) = req.pairable {
            self.set_property(&path, ADAPTER_IFACE, "Pairable", OwnedVariant::from(v))
                .await?;
        }
        if let Some(v) = req.pairable_timeout {
            self.set_property(
                &path,
                ADAPTER_IFACE,
                "PairableTimeout",
                OwnedVariant::from(v),
            )
            .await?;
        }
        if let Some(v) = req.connectable {
            self.set_property(&path, ADAPTER_IFACE, "Connectable", OwnedVariant::from(v))
                .await?;
        }
        Ok(())
    }

    async fn op_start_discovery(
        &mut self,
        adapter_id: &str,
        filter: &DiscoveryFilter,
    ) -> Result<(), String> {
        let path = self.resolve_adapter_path(adapter_id).await?;
        let mut dict: HashMap<String, OwnedVariant> = HashMap::new();
        if !filter.transport.is_empty() {
            dict.insert("Transport".to_string(), var(filter.transport.as_str()));
        }
        if !filter.uuids.is_empty() {
            dict.insert("UUIDs".to_string(), var(filter.uuids.clone()));
        }
        if let Some(v) = filter.rssi {
            dict.insert("RSSI".to_string(), OwnedVariant::from(v));
        }
        if let Some(v) = filter.pathloss {
            dict.insert("Pathloss".to_string(), OwnedVariant::from(v));
        }
        if let Some(v) = filter.duplicate_data {
            dict.insert("DuplicateData".to_string(), OwnedVariant::from(v));
        }
        if let Some(v) = filter.discoverable {
            dict.insert("Discoverable".to_string(), OwnedVariant::from(v));
        }
        if !filter.pattern.is_empty() {
            dict.insert("Pattern".to_string(), var(filter.pattern.as_str()));
        }
        if !dict.is_empty() {
            self.call_method(&path, ADAPTER_IFACE, "SetDiscoveryFilter", &(dict,))
                .await?;
        }
        self.call_method(&path, ADAPTER_IFACE, "StartDiscovery", &())
            .await
    }

    async fn op_discovery_filters(&mut self, adapter_id: &str) -> Result<Vec<String>, String> {
        let path = self.resolve_adapter_path(adapter_id).await?;
        let conn = self.ensure_conn().await?;
        let proxy = Proxy::new(&conn, BLUEZ_DEST, path.clone(), ADAPTER_IFACE)
            .await
            .map_err(|e| map_bluez_error(&e))?;
        let result: Option<Vec<String>> = proxy
            .call_with_flags("GetDiscoveryFilters", MethodFlags::NO_AUTO_START, &())
            .await
            .map_err(|e| map_bluez_error(&e))?;
        Ok(result.unwrap_or_default())
    }

    async fn op_device_call(
        &mut self,
        adapter_id: &str,
        address: &str,
        method: &str,
        body: impl serde::Serialize + zbus::DynamicType,
    ) -> Result<(), String> {
        let path = self.resolve_device_path(adapter_id, address).await?;
        self.call_method(&path, DEVICE_IFACE, method, &body).await
    }

    async fn op_set_device(
        &mut self,
        adapter_id: &str,
        address: &str,
        req: &DeviceSetRequest,
    ) -> Result<(), String> {
        let path = self.resolve_device_path(adapter_id, address).await?;
        if let Some(v) = &req.alias {
            self.set_property(&path, DEVICE_IFACE, "Alias", var(v.as_str()))
                .await?;
        }
        if let Some(v) = req.trusted {
            self.set_property(&path, DEVICE_IFACE, "Trusted", OwnedVariant::from(v))
                .await?;
        }
        if let Some(v) = req.blocked {
            self.set_property(&path, DEVICE_IFACE, "Blocked", OwnedVariant::from(v))
                .await?;
        }
        if let Some(v) = req.wake_allowed {
            self.set_property(&path, DEVICE_IFACE, "WakeAllowed", OwnedVariant::from(v))
                .await?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------
// Probing and error mapping.

async fn probe_conn(conn: &Connection) -> Result<(), String> {
    let proxy = Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await
    .map_err(|e| format!("{ERR_UNAVAILABLE}: bluez unavailable: {e}"))?;
    let result: Result<Option<String>, zbus::Error> = proxy
        .call_with_flags("GetNameOwner", MethodFlags::NO_AUTO_START, &(BLUEZ_DEST,))
        .await;
    match result {
        Ok(Some(owner)) if !owner.is_empty() => Ok(()),
        Ok(_) => Err(format!(
            "{ERR_UNAVAILABLE}: org.bluez not owned; bluetoothd is not running"
        )),
        Err(e) => {
            let (name, _, _) = error_parts(&e);
            if name == "org.freedesktop.DBus.Error.NameHasNoOwner" {
                Err(format!(
                    "{ERR_UNAVAILABLE}: org.bluez not owned; bluetoothd is not running"
                ))
            } else {
                Err(format!("{ERR_UNAVAILABLE}: bluez unavailable: {e}"))
            }
        }
    }
}

pub(crate) fn error_parts(err: &zbus::Error) -> (String, String, bool) {
    match err {
        zbus::Error::MethodError(name, detail, _) => (
            name.as_str().to_string(),
            detail.clone().unwrap_or_default(),
            true,
        ),
        zbus::Error::FDO(f) => {
            let name = fdo_name(f);
            (name.to_string(), String::new(), true)
        }
        _ => (String::new(), String::new(), false),
    }
}

fn fdo_name(e: &zbus::fdo::Error) -> &'static str {
    use zbus::fdo::Error as F;
    match e {
        F::ServiceUnknown(_) => "org.freedesktop.DBus.Error.ServiceUnknown",
        F::NameHasNoOwner(_) => "org.freedesktop.DBus.Error.NameHasNoOwner",
        F::UnknownObject(_) => "org.freedesktop.DBus.Error.UnknownObject",
        F::UnknownMethod(_) => "org.freedesktop.DBus.Error.UnknownMethod",
        F::UnknownInterface(_) => "org.freedesktop.DBus.Error.UnknownInterface",
        F::InvalidArgs(_) => "org.freedesktop.DBus.Error.InvalidArgs",
        F::Failed(_) => "org.freedesktop.DBus.Error.Failed",
        F::AccessDenied(_) => "org.freedesktop.DBus.Error.AccessDenied",
        F::Timeout(_) => "org.freedesktop.DBus.Error.Timeout",
        F::NoReply(_) => "org.freedesktop.DBus.Error.NoReply",
        F::IOError(_) => "org.freedesktop.DBus.Error.IOError",
        _ => "org.freedesktop.DBus.Error.Failed",
    }
}

fn var<'a, T>(value: T) -> OwnedVariant
where
    T: Into<zbus::wire::Variant<'a>> + zbus::DynamicType,
{
    OwnedVariant::try_from(zbus::wire::Variant::new(value)).expect("variant encodes")
}

fn wrap_bluez(sentinel: &str, name: &str, msg: &str) -> String {
    if msg.is_empty() {
        format!("{sentinel}: {name}")
    } else {
        format!("{sentinel}: {name}: {msg}")
    }
}

pub(crate) fn map_bluez_error(err: &zbus::Error) -> String {
    let (name, msg, ok) = error_parts(err);
    if !ok {
        return format!("bluez: {err}");
    }
    match name.as_str() {
        "org.bluez.Error.NotReady"
        | "org.bluez.Error.Failed"
        | "org.bluez.Error.ConnectionAttemptFailed"
        | "org.bluez.Error.BREDR.ProfileUnavailable" => wrap_bluez(ERR_UNAVAILABLE, &name, &msg),
        "org.bluez.Error.InProgress" => wrap_bluez(ERR_IN_PROGRESS, &name, &msg),
        "org.bluez.Error.DoesNotExist"
        | "org.freedesktop.DBus.Error.UnknownObject"
        | "org.bluez.Error.NotConnected" => wrap_bluez(ERR_NOT_FOUND, &name, &msg),
        "org.bluez.Error.NotSupported" => wrap_bluez(ERR_UNSUPPORTED, &name, &msg),
        "org.bluez.Error.AccessDenied"
        | "org.bluez.Error.NotAuthorized"
        | "org.bluez.Error.AuthenticationRejected"
        | "org.bluez.Error.AuthenticationFailed"
        | "org.bluez.Error.Rejected" => wrap_bluez(ERR_PERMISSION, &name, &msg),
        "org.bluez.Error.AuthenticationCanceled" | "org.bluez.Error.Canceled" => {
            wrap_bluez(ERR_CANCELED, &name, &msg)
        }
        "org.bluez.Error.InvalidArguments" => wrap_bluez(ERR_INVALID_ARGUMENT, &name, &msg),
        "org.bluez.Error.AuthenticationTimeout" => {
            if msg.is_empty() {
                format!("{ERR_CANCELED}: authentication timed out: {name}")
            } else {
                format!("{ERR_CANCELED}: authentication timed out: {name}: {msg}")
            }
        }
        _ => {
            if msg.is_empty() {
                format!("bluez: {name}")
            } else {
                format!("bluez: {name}: {msg}")
            }
        }
    }
}

// ---------------------------------------------------------------------
// Managed objects parsing.

type IfaceMap = HashMap<String, HashMap<String, OwnedVariant>>;

pub(crate) fn parse_managed_objects(objs: HashMap<String, IfaceMap>) -> Snapshot {
    let mut adapters: Vec<Adapter> = Vec::new();
    let mut adapter_ids: HashMap<String, String> = HashMap::new();
    for (path, ifaces) in &objs {
        if let Some(props) = ifaces.get(ADAPTER_IFACE) {
            let id = adapter_id_from_path(path);
            if id.is_empty() {
                continue;
            }
            adapter_ids.insert(path.clone(), id.clone());
            adapters.push(Adapter {
                id,
                path: path.clone(),
                address: prop_string(props, "Address").to_uppercase(),
                address_type: prop_string(props, "AddressType"),
                name: prop_string(props, "Name"),
                alias: prop_string(props, "Alias"),
                class: prop_uint32(props, "Class"),
                powered: prop_bool(props, "Powered"),
                discoverable: prop_bool(props, "Discoverable"),
                pairable: prop_bool(props, "Pairable"),
                discoverable_timeout: prop_uint32(props, "DiscoverableTimeout"),
                pairable_timeout: prop_uint32(props, "PairableTimeout"),
                connectable: prop_bool(props, "Connectable"),
                discovering: prop_bool(props, "Discovering"),
                power_state: prop_string(props, "PowerState"),
                manufacturer: prop_string(props, "Manufacturer"),
                version: prop_string(props, "Version"),
                uuids: present_or_empty(prop_string_slice(props, "UUIDs")),
            });
        }
    }
    let mut devices: Vec<Device> = Vec::new();
    for (path, ifaces) in &objs {
        let Some(props) = ifaces.get(DEVICE_IFACE) else {
            continue;
        };
        let mut address = prop_string(props, "Address").to_uppercase();
        if address.is_empty() {
            address = address_from_path(path);
        }
        let adapter_path = prop_path_string(props, "Adapter");
        let mut adapter_id = String::new();
        if !adapter_path.is_empty() && adapter_path != "/" {
            adapter_id = adapter_ids
                .get(&adapter_path)
                .cloned()
                .unwrap_or_else(|| adapter_id_from_path(&adapter_path));
        }
        if adapter_id.is_empty() {
            adapter_id = adapter_id_from_path(path);
        }
        if address.is_empty() || adapter_id.is_empty() {
            continue;
        }
        let mut dev = Device {
            id: composite_device_id(&adapter_id, &address),
            address,
            adapter: adapter_id,
            path: path.clone(),
            address_type: prop_string(props, "AddressType"),
            name: prop_string(props, "Name"),
            alias: prop_string(props, "Alias"),
            icon: prop_string(props, "Icon"),
            class: prop_uint32(props, "Class"),
            appearance: prop_uint32(props, "Appearance"),
            paired: prop_bool(props, "Paired"),
            bonded: prop_bool(props, "Bonded"),
            connected: prop_bool(props, "Connected"),
            trusted: prop_bool(props, "Trusted"),
            blocked: prop_bool(props, "Blocked"),
            wake_allowed: prop_bool(props, "WakeAllowed"),
            legacy_pairing: prop_bool(props, "LegacyPairing"),
            services_resolved: prop_bool(props, "ServicesResolved"),
            connectable: prop_bool(props, "Connectable"),
            uuids: present_or_empty(prop_string_slice(props, "UUIDs")),
            rssi: prop_int16_ptr(props, "RSSI"),
            tx_power: prop_int16_ptr(props, "TxPower"),
            ..Default::default()
        };
        if let Some(bprops) = ifaces.get(BATTERY_IFACE) {
            dev.battery_percentage = Some(prop_uint8(bprops, "Percentage") as i32);
            dev.battery_source = prop_string(bprops, "Source");
        }
        devices.push(dev);
    }
    adapters.sort_by(|a, b| a.id.cmp(&b.id));
    devices.sort_by(|a, b| a.id.cmp(&b.id));
    Snapshot { adapters, devices }
}

fn present_or_empty(v: Vec<String>) -> Vec<String> {
    v
}

fn prop_string(props: &HashMap<String, OwnedVariant>, key: &str) -> String {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn prop_bool(props: &HashMap<String, OwnedVariant>, key: &str) -> bool {
    matches!(
        props.get(key).map(|v| &**v),
        Some(zbus::wire::Variant::Bool(true))
    )
}

fn prop_uint32(props: &HashMap<String, OwnedVariant>, key: &str) -> u32 {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::U32(v)) => *v,
        Some(zbus::wire::Variant::U16(v)) => *v as u32,
        Some(zbus::wire::Variant::U8(v)) => *v as u32,
        Some(zbus::wire::Variant::U64(v)) => *v as u32,
        Some(zbus::wire::Variant::I32(v)) => *v as u32,
        Some(zbus::wire::Variant::I16(v)) => *v as u32,
        Some(zbus::wire::Variant::I64(v)) => *v as u32,
        _ => 0,
    }
}

fn prop_uint8(props: &HashMap<String, OwnedVariant>, key: &str) -> u8 {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::U8(v)) => *v,
        Some(zbus::wire::Variant::U16(v)) => *v as u8,
        Some(zbus::wire::Variant::U32(v)) => *v as u8,
        Some(zbus::wire::Variant::I32(v)) => *v as u8,
        Some(zbus::wire::Variant::I16(v)) => *v as u8,
        _ => 0,
    }
}

fn prop_int16_ptr(props: &HashMap<String, OwnedVariant>, key: &str) -> Option<i16> {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::I16(v)) => Some(*v),
        Some(zbus::wire::Variant::I32(v)) => Some(*v as i16),
        Some(zbus::wire::Variant::U16(v)) => Some(*v as i16),
        _ => None,
    }
}

fn prop_string_slice(props: &HashMap<String, OwnedVariant>, key: &str) -> Vec<String> {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::Array(array)) => array
            .inner()
            .iter()
            .filter_map(|item| match item {
                zbus::wire::Variant::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn prop_path_string(props: &HashMap<String, OwnedVariant>, key: &str) -> String {
    match props.get(key).map(|v| &**v) {
        Some(zbus::wire::Variant::ObjectPath(p)) => p.to_string(),
        Some(zbus::wire::Variant::Str(s)) => s.to_string(),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------
// Watch loop.

#[derive(PartialEq)]
enum SignalAction {
    Continue,
    Exit,
}

pub(crate) async fn watch_loop(inner: Arc<ServiceInner>, conn: Connection) {
    let mut backoff = Duration::from_secs(1);
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let started = Instant::now();
        watch_once(&inner, &conn).await;
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() > Duration::from_secs(30) {
            backoff = Duration::from_secs(1);
        }
        inner.emit(Event {
            event_type: "service-changed".to_string(),
            reason: "watch-ended".to_string(),
            ..Default::default()
        });
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

async fn make_stream(conn: &Connection, rule: MatchRule<'_>) -> Option<MessageStream> {
    MessageStream::for_match_rule(rule, conn, None).await.ok()
}

async fn watch_once(inner: &Arc<ServiceInner>, conn: &Connection) {
    let om_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BLUEZ_DEST)
        .interface(OBJ_MGR_IFACE)
        .build()
        .ok();
    let props_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BLUEZ_DEST)
        .interface(PROPS_IFACE)
        .path_namespace("/org/bluez")
        .build()
        .ok();
    let owner_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, BLUEZ_DEST)
        .build()
        .ok();
    let (Some(om_rule), Some(props_rule), Some(owner_rule)) = (om_rule, props_rule, owner_rule)
    else {
        return;
    };
    let Some(mut om_stream) = make_stream(conn, om_rule).await else {
        return;
    };
    let Some(mut props_stream) = make_stream(conn, props_rule).await else {
        return;
    };
    let Some(mut owner_stream) = make_stream(conn, owner_rule).await else {
        return;
    };

    // Probe until bluetoothd appears.
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if probe_conn(conn).await.is_ok() {
            break;
        }
        if !wait_owner(inner, &mut owner_stream).await {
            return;
        }
    }

    let _ = ensure_agent_watch(inner, conn).await;

    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if inner.shutdown.load(Ordering::SeqCst) { return; }
            }
            message = om_stream.next() => {
                match message {
                    Some(Ok(msg)) => {
                        if handle_om_signal(inner, &msg) == SignalAction::Exit { return; }
                    }
                    _ => return,
                }
            }
            message = props_stream.next() => {
                match message {
                    Some(Ok(msg)) => {
                        handle_props_signal(inner, &msg);
                    }
                    _ => return,
                }
            }
            message = owner_stream.next() => {
                match message {
                    Some(Ok(msg)) => {
                        match handle_owner_signal(inner, conn, &mut owner_stream, &msg).await {
                            SignalAction::Exit => return,
                            SignalAction::Continue => {}
                        }
                    }
                    _ => return,
                }
            }
        }
    }
}

async fn wait_owner(inner: &Arc<ServiceInner>, stream: &mut MessageStream) -> bool {
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return false;
        }
        match stream.next().await {
            Some(Ok(msg)) => {
                if let Some((name, _, new_owner)) = parse_name_owner(&msg) {
                    if name == BLUEZ_DEST && !new_owner.is_empty() {
                        return true;
                    }
                }
            }
            _ => return false,
        }
    }
}

fn parse_name_owner(msg: &zbus::Message) -> Option<(String, String, String)> {
    msg.body().deserialize::<(String, String, String)>().ok()
}

async fn ensure_agent_watch(inner: &Arc<ServiceInner>, conn: &Connection) -> Result<(), String> {
    if inner.agent_registered.load(Ordering::SeqCst) {
        return Ok(());
    }
    let capability = inner.state.lock().unwrap().agent_capability.clone();
    let capability = if capability.is_empty() {
        crate::CAP_KEYBOARD_DISPLAY.to_string()
    } else {
        capability
    };
    let proxy = Proxy::new(conn, BLUEZ_DEST, AGENT_MGR_PATH, AGENT_MGR_IFACE)
        .await
        .map_err(|e| map_bluez_error(&e))?;
    let result: Result<Option<()>, zbus::Error> = proxy
        .call_with_flags(
            "RegisterAgent",
            MethodFlags::NO_AUTO_START,
            &(
                zbus::ObjectPath::from_static_str_unchecked(AGENT_PATH),
                capability.as_str(),
            ),
        )
        .await;
    match result {
        Ok(_) => {}
        Err(e) => {
            let (name, _, _) = error_parts(&e);
            if name != "org.bluez.Error.AlreadyExists" {
                return Err(map_bluez_error(&e));
            }
        }
    }
    inner.agent_registered.store(true, Ordering::SeqCst);
    inner.emit(Event {
        event_type: "agent-changed".to_string(),
        action: "changed".to_string(),
        reason: "registered".to_string(),
        ..Default::default()
    });
    Ok(())
}

fn handle_om_signal(inner: &Arc<ServiceInner>, msg: &zbus::Message) -> SignalAction {
    let Some(member) = msg.header().member().map(|m| m.as_str().to_string()) else {
        return SignalAction::Continue;
    };
    let Some(path) = msg.header().path().map(|p| p.to_string()) else {
        return SignalAction::Continue;
    };
    match member.as_str() {
        "InterfacesAdded" => {
            if let Ok((obj_path, ifaces)) = msg.body().deserialize::<(
                OwnedObjectPath,
                HashMap<String, HashMap<String, OwnedVariant>>,
            )>() {
                let _ = obj_path;
                if ifaces.contains_key(ADAPTER_IFACE) {
                    inner.emit(Event {
                        event_type: "adapter-changed".to_string(),
                        action: "added".to_string(),
                        adapter: adapter_id_from_path(&path),
                        ..Default::default()
                    });
                }
                if ifaces.contains_key(DEVICE_IFACE) {
                    let adapter = adapter_id_from_path(&path);
                    inner.emit(Event {
                        event_type: "device-changed".to_string(),
                        action: "added".to_string(),
                        device: composite_device_id(&adapter, &address_from_path(&path)),
                        adapter,
                        ..Default::default()
                    });
                    if let Some(props) = ifaces.get(DEVICE_IFACE) {
                        let mut address = prop_string(props, "Address").to_uppercase();
                        if address.is_empty() {
                            address = address_from_path(&path);
                        }
                        let mut name = prop_string(props, "Name");
                        if name.is_empty() {
                            name = prop_string(props, "Alias");
                        }
                        inner.cache_device_name(&address, &name);
                    }
                }
            }
        }
        "InterfacesRemoved" => {
            if let Ok((_, names)) = msg.body().deserialize::<(OwnedObjectPath, Vec<String>)>() {
                let removed: std::collections::HashSet<&str> =
                    names.iter().map(|s| s.as_str()).collect();
                if removed.contains(ADAPTER_IFACE) {
                    inner.emit(Event {
                        event_type: "adapter-changed".to_string(),
                        action: "removed".to_string(),
                        adapter: adapter_id_from_path(&path),
                        ..Default::default()
                    });
                }
                if removed.contains(DEVICE_IFACE) {
                    let adapter = adapter_id_from_path(&path);
                    inner.emit(Event {
                        event_type: "device-changed".to_string(),
                        action: "removed".to_string(),
                        device: composite_device_id(&adapter, &address_from_path(&path)),
                        adapter,
                        ..Default::default()
                    });
                    inner.remove_device_name(&address_from_path(&path));
                }
            }
        }
        _ => {}
    }
    SignalAction::Continue
}

fn handle_props_signal(inner: &Arc<ServiceInner>, msg: &zbus::Message) {
    let Ok((iface, changed_props, _)) =
        msg.body()
            .deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
    else {
        return;
    };
    let Some(path) = msg.header().path().map(|p| p.to_string()) else {
        return;
    };
    match iface.as_str() {
        ADAPTER_IFACE => {
            inner.emit(Event {
                event_type: "adapter-changed".to_string(),
                action: "changed".to_string(),
                adapter: adapter_id_from_path(&path),
                ..Default::default()
            });
        }
        DEVICE_IFACE | BATTERY_IFACE => {
            let adapter = adapter_id_from_path(&path);
            inner.emit(Event {
                event_type: "device-changed".to_string(),
                action: "changed".to_string(),
                device: composite_device_id(&adapter, &address_from_path(&path)),
                adapter,
                ..Default::default()
            });
            if iface == DEVICE_IFACE {
                let mut name = prop_string(&changed_props, "Name");
                if name.is_empty() {
                    name = prop_string(&changed_props, "Alias");
                }
                inner.cache_device_name(&address_from_path(&path), &name);
            }
        }
        _ => {}
    }
}

async fn handle_owner_signal(
    inner: &Arc<ServiceInner>,
    conn: &Connection,
    owner_stream: &mut MessageStream,
    msg: &zbus::Message,
) -> SignalAction {
    let Some((name, _, new_owner)) = parse_name_owner(msg) else {
        return SignalAction::Continue;
    };
    if name != BLUEZ_DEST {
        return SignalAction::Continue;
    }
    if new_owner.is_empty() {
        let was_registered = inner.agent_registered.swap(false, Ordering::SeqCst);
        if was_registered {
            inner.agent_canceled();
        }
        inner.emit(Event {
            event_type: "service-changed".to_string(),
            reason: "bluez-unavailable".to_string(),
            ..Default::default()
        });
        loop {
            if inner.shutdown.load(Ordering::SeqCst) {
                return SignalAction::Exit;
            }
            match owner_stream.next().await {
                Some(Ok(next)) => {
                    if let Some((n, _, new_owner)) = parse_name_owner(&next) {
                        if n == BLUEZ_DEST && !new_owner.is_empty() {
                            let _ = ensure_agent_watch(inner, conn).await;
                            return SignalAction::Continue;
                        }
                    }
                }
                _ => return SignalAction::Exit,
            }
        }
    }
    let _ = ensure_agent_watch(inner, conn).await;
    SignalAction::Continue
}

#[allow(dead_code)]
fn _unused(_: RequestNameFlags) {}
