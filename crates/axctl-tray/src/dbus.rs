use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_lite::StreamExt;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::message::Type;
use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedVariant, Variant};
use zbus::{Connection, MatchRule, Message, MessageStream, Proxy, interface};

use super::{
    CallBody, Command, Core, Event, ITEM_INTERFACE, Item, ItemRef, MENU_INTERFACE, MenuItem,
    WATCHER_INTERFACE, WATCHER_NAME, WATCHER_PATH, item_address, item_id, publish_listeners,
};
use crate::Reply;
use crate::conversions::{
    menu_children, resolve_theme_icon, save_pixmap, save_pixmap_variant, variant_bool,
    variant_object_path, variant_string,
};
use crate::persist;

pub(crate) const MENU_PATH_FALLBACK: &str = "/StatusNotifierItem";

pub(crate) const DBUS_CALL_TIMEOUT: Duration = Duration::from_secs(10);
const FWD_CHANNEL_CAPACITY: usize = 1024;

pub struct ServerHandle {
    shutdown: Option<tokio_mpsc::UnboundedSender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    pub fn shutdown(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

struct WatcherIface {
    core: Arc<Core>,
    commands: tokio_mpsc::UnboundedSender<Command>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl WatcherIface {
    async fn register_status_notifier_item(
        &self,
        service: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let (reply_sender, reply_receiver) = tokio::sync::oneshot::channel();
        self.commands
            .send(Command::RegisterItem {
                sender,
                service,
                reply: Reply::Tokio(reply_sender),
            })
            .map_err(|_| zbus::fdo::Error::Failed("tray watcher is not connected".into()))?;
        match reply_receiver.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(zbus::fdo::Error::Failed(err)),
            Err(_) => Err(zbus::fdo::Error::Failed(
                "tray watcher is not connected".into(),
            )),
        }
    }

    async fn register_status_notifier_host(
        &self,
        service: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let (reply_sender, reply_receiver) = tokio::sync::oneshot::channel();
        self.commands
            .send(Command::RegisterHost {
                sender,
                service,
                reply: Reply::Tokio(reply_sender),
            })
            .map_err(|_| zbus::fdo::Error::Failed("tray watcher is not connected".into()))?;
        match reply_receiver.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => Err(zbus::fdo::Error::Failed(err)),
            Err(_) => Err(zbus::fdo::Error::Failed(
                "tray watcher is not connected".into(),
            )),
        }
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        let state = self.core.state.lock().unwrap();
        registered_items_locked(&state)
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        service: String,
    ) -> Result<(), zbus::Error>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        service: String,
    ) -> Result<(), zbus::Error>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> Result<(), zbus::Error>;

    #[zbus(signal)]
    async fn status_notifier_host_unregistered(
        emitter: &zbus::object_server::SignalEmitter<'_>,
    ) -> Result<(), zbus::Error>;
}

fn registered_items_locked(state: &crate::State) -> Vec<String> {
    let mut items: Vec<String> = state.refs.values().map(item_address).collect();
    items.sort();
    items
}

pub(crate) async fn bus_proxy(conn: &Connection) -> Result<Proxy<'static>, String> {
    match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        Proxy::new(
            conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
        ),
    )
    .await
    {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(_) => Err("context deadline exceeded".to_string()),
    }
}

async fn new_proxy(
    conn: &Connection,
    destination: String,
    path: String,
    iface: &'static str,
) -> Result<Proxy<'static>, String> {
    match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        Proxy::new(conn, destination, path, iface),
    )
    .await
    {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(_) => Err("context deadline exceeded".to_string()),
    }
}

pub(crate) async fn call_no_autostart<R>(
    proxy: &Proxy<'_>,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<Option<R>, String>
where
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        proxy.call_with_flags(method, MethodFlags::NO_AUTO_START, body),
    )
    .await
    {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(_) => Err("context deadline exceeded".to_string()),
    }
}

pub(crate) async fn get_name_owner(conn: &Connection, name: &str) -> Result<String, String> {
    let proxy = bus_proxy(conn).await?;
    let owner: Option<String> = call_no_autostart(&proxy, "GetNameOwner", &(name,)).await?;
    Ok(owner.unwrap_or_default())
}

async fn call_with_timeout<R, Fut>(timeout: Duration, future: Fut) -> Result<R, String>
where
    Fut: std::future::Future<Output = Result<R, String>>,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => Err("context deadline exceeded".to_string()),
    }
}

pub fn start_server(core: Arc<Core>) -> Result<ServerHandle, String> {
    let (ready_sender, ready_receiver) =
        std::sync::mpsc::channel::<Result<(), (String, Option<String>)>>();
    let (command_tx, command_rx) = tokio_mpsc::unbounded_channel::<Command>();
    let (shutdown_tx, shutdown_rx) = tokio_mpsc::unbounded_channel::<()>();
    let startup_abort = Arc::new(AtomicBool::new(false));
    {
        let mut slot = core.commands.lock().unwrap();
        *slot = Some(command_tx.clone());
    }
    let thread_core = core.clone();
    let thread_abort = startup_abort.clone();
    let thread = std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(err) => {
                let _ = ready_sender.send(Err((err.to_string(), None)));
                return;
            }
        };
        runtime.block_on(async move {
            match prepare(
                thread_core.clone(),
                command_tx.clone(),
                thread_abort.clone(),
            )
            .await
            {
                Ok((conn, loop_state, owns, watcher_owner)) => {
                    let _ = ready_sender.send(Ok(()));
                    run_loop(
                        conn,
                        thread_core.clone(),
                        command_rx,
                        shutdown_rx,
                        loop_state,
                        owns,
                        watcher_owner,
                    )
                    .await;
                }
                Err((error, status)) => {
                    if let Some(status) = status {
                        thread_core.state.lock().unwrap().status = status;
                    }
                    let _ = ready_sender.send(Err((error, None)));
                }
            }
        });
    });
    match ready_receiver.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(())) => Ok(ServerHandle {
            shutdown: Some(shutdown_tx),
            thread: Some(thread),
        }),
        Ok(Err((error, _status))) => {
            let _ = thread.join();
            Err(error)
        }
        Err(_) => {
            startup_abort.store(true, Ordering::SeqCst);
            let _ = shutdown_tx.send(());
            let _ = thread.join();
            Err("starting tray service timed out".to_string())
        }
    }
}

async fn prepare(
    core: Arc<Core>,
    command_tx: tokio_mpsc::UnboundedSender<Command>,
    startup_abort: Arc<AtomicBool>,
) -> Result<(Connection, LoopState, bool, String), (String, Option<String>)> {
    let aborted = |flag: &Arc<AtomicBool>| -> Result<(), (String, Option<String>)> {
        if flag.load(Ordering::SeqCst) {
            Err(("tray startup aborted".to_string(), None))
        } else {
            Ok(())
        }
    };
    aborted(&startup_abort)?;
    let iface = WatcherIface {
        core: core.clone(),
        commands: command_tx.clone(),
    };
    let conn = match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        zbus::connection::Builder::session()
            .serve_at(WATCHER_PATH, iface)
            .build(),
    )
    .await
    {
        Ok(result) => result.map_err(|e| (e.to_string(), Some(format!("unavailable: {e}"))))?,
        Err(_) => {
            return Err((
                "context deadline exceeded".to_string(),
                Some("unavailable: context deadline exceeded".to_string()),
            ));
        }
    };
    aborted(&startup_abort)?;

    let mut loop_state = LoopState::new(conn.clone(), startup_abort.clone());

    // zbus surfaces a taken name as a MethodError rather than an
    // InQueue reply; fall through to the existing-watcher path when
    // the name turns out to be owned by someone else.
    aborted(&startup_abort)?;
    let reply = match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        conn.request_name_with_flags(WATCHER_NAME, RequestNameFlags::DO_NOT_QUEUE),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            return Err((
                "context deadline exceeded".to_string(),
                Some("unavailable: context deadline exceeded".to_string()),
            ));
        }
    };
    aborted(&startup_abort)?;
    let owns = match &reply {
        Ok(reply) => matches!(
            reply,
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner
        ),
        Err(_) => match get_name_owner(&conn, WATCHER_NAME).await {
            Ok(owner) if !owner.is_empty() => false,
            _ => {
                let e = reply.unwrap_err();
                return Err((e.to_string(), Some(format!("unavailable: {e}"))));
            }
        },
    };
    let watcher_owner = if owns {
        conn.unique_name()
            .map(|n| n.to_string())
            .unwrap_or_default()
    } else {
        match get_name_owner(&conn, WATCHER_NAME).await {
            Ok(owner) if !owner.is_empty() => owner,
            Ok(_) => {
                let error = format!("D-Bus name {WATCHER_NAME} has no owner");
                return Err((error.clone(), Some(format!("conflict: {error}"))));
            }
            Err(err) => {
                return Err((err.clone(), Some(format!("conflict: {err}"))));
            }
        }
    };
    aborted(&startup_abort)?;
    {
        let mut state = core.state.lock().unwrap();
        state.owns_watcher = owns;
        state.watcher_owner = watcher_owner.clone();
        state.status = "available".to_string();
    }
    if !owns {
        aborted(&startup_abort)?;
        loop_state.watch_existing_watcher(&watcher_owner).await;
    }
    aborted(&startup_abort)?;
    // registerAsHost + either restore or sync, mirroring Go Start order.
    let host_dest = if owns {
        WATCHER_NAME.to_string()
    } else {
        watcher_owner.clone()
    };
    register_as_host(&conn, &core, &host_dest).await;
    aborted(&startup_abort)?;

    if owns {
        restore_items(&conn, &core, &mut loop_state).await;
    } else {
        sync_watcher_items(&conn, &core, &mut loop_state, &watcher_owner).await;
    }
    aborted(&startup_abort)?;
    // Background rescan, mirroring Go's rescanInBackground.
    {
        let (reply_sender, _reply_receiver) = std::sync::mpsc::channel();
        let _ = command_tx.send(Command::Rescan {
            reply: Reply::Std(reply_sender),
        });
    }
    Ok((conn, loop_state, owns, watcher_owner))
}

pub(crate) struct LoopState {
    conn: Connection,
    watcher_stream: Option<MessageStream>,
    item_closers: HashMap<String, oneshot::Sender<()>>,
    last_items_prop: Vec<String>,
    fwd_tx: tokio_mpsc::Sender<ForwardMsg>,
    fwd_rx: Option<tokio_mpsc::Receiver<ForwardMsg>>,
    startup_abort: Arc<AtomicBool>,
}

enum ForwardMsg {
    Item(zbus::Message),
    RescanRefs {
        refs: Vec<ItemRef>,
        reply: Option<crate::Reply<i32>>,
    },
}

impl LoopState {
    fn new(conn: Connection, startup_abort: Arc<AtomicBool>) -> Self {
        let (fwd_tx, fwd_rx) = tokio_mpsc::channel(FWD_CHANNEL_CAPACITY);
        Self {
            conn,
            watcher_stream: None,
            item_closers: HashMap::new(),
            last_items_prop: Vec::new(),
            fwd_tx,
            fwd_rx: Some(fwd_rx),
            startup_abort,
        }
    }

    async fn watch_existing_watcher(&mut self, owner: &str) {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(owner.to_string())
            .path(WATCHER_PATH)
            .interface(WATCHER_INTERFACE)
            .build()
            .ok();
        let Some(rule) = rule else { return };
        match tokio::time::timeout(
            DBUS_CALL_TIMEOUT,
            MessageStream::for_match_rule(rule, &self.conn, None),
        )
        .await
        {
            Ok(Ok(stream)) => {
                self.watcher_stream = Some(stream);
            }
            Ok(Err(err)) => {
                eprintln!("[tray] watch existing watcher: {err}");
            }
            Err(_) => {
                eprintln!("[tray] watch existing watcher: context deadline exceeded");
            }
        }
    }
}

async fn run_loop(
    conn: Connection,
    core: Arc<Core>,
    mut command_rx: tokio_mpsc::UnboundedReceiver<Command>,
    mut shutdown_rx: tokio_mpsc::UnboundedReceiver<()>,
    mut state: LoopState,
    owns_watcher: bool,
    watcher_owner: String,
) {
    let _ = (owns_watcher, watcher_owner);
    if state.startup_abort.load(Ordering::SeqCst) {
        return;
    }
    let mut fwd_rx = state.fwd_rx.take().expect("fwd rx");
    let owner_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .build()
        .expect("owner rule");
    let mut owner_stream = match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        MessageStream::for_match_rule(owner_rule, &conn, None),
    )
    .await
    {
        Ok(Ok(stream)) => stream.boxed(),
        _ => futures_lite::stream::empty().boxed(),
    };
    loop {
        tokio::select! {
            _ = shutdown_rx.recv() => break,
            command = command_rx.recv() => {
                let Some(command) = command else { break };
                        handle_command(&conn, &core, &mut state, command).await;
            }
            message = owner_stream.next() => {
                match message {
                    Some(Ok(message)) => {
                        handle_owner_changed(&conn, &core, &mut state, &message).await;
                    }
                    Some(Err(_)) => {}
                    None => break,
                }
            }
            forwarded = fwd_rx.recv() => {
                match forwarded {
                    Some(ForwardMsg::Item(message)) => {
                        handle_item_signal(&conn, &core, &message).await;
                    }
                    Some(ForwardMsg::RescanRefs { refs, reply }) => {
                        let mut registered: i32 = 0;
                        for reference in refs {
                            if track_resolved_item_with_stream(&conn, &core, &mut state, reference).await {
                                registered += 1;
                            }
                        }
                        if let Some(reply) = reply {
                            reply.send(Ok(registered));
                        }
                    }
                    None => break,
                }
            }
            message = async {
                match &mut state.watcher_stream {
                    Some(stream) => stream.next().await,
                    None => std::future::pending().await,
                }
            } => {
                match message {
                    Some(Ok(message)) => {
                        handle_watcher_signal(&conn, &core, &mut state, &message).await;
                    }
                    Some(Err(_)) => {}
                    None => {}
                }
            }
        }
    }
}

async fn handle_command(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    command: Command,
) {
    match command {
        Command::RegisterItem {
            sender,
            service,
            reply,
        } => {
            let result = register_item(conn, core, state, &sender, &service).await;
            let _ = reply.send(result);
        }
        Command::RegisterHost {
            sender,
            service,
            reply,
        } => {
            let result = register_host(conn, core, state, &sender, &service).await;
            let _ = reply.send(result);
        }
        Command::CallItem {
            id,
            method,
            body,
            reply,
        } => {
            let result = call_item(conn, core, &id, &method, &body).await;
            let _ = reply.send(result);
        }
        Command::Menu { id, reply } => {
            let result = menu(conn, core, &id).await;
            let _ = reply.send(result);
        }
        Command::MenuEvent {
            id,
            menu_id,
            event,
            reply,
        } => {
            let result = menu_event(conn, core, &id, menu_id, &event).await;
            let _ = reply.send(result);
        }
        Command::Rescan { reply } => {
            let conn_clone = conn.clone();
            let watcher_owner = core.state.lock().unwrap().watcher_owner.clone();
            let fwd_tx = state.fwd_tx.clone();
            tokio::spawn(async move {
                let result = crate::rescan::collect_rescan_refs(&conn_clone, &watcher_owner).await;
                match result {
                    Ok(refs) => {
                        match fwd_tx.try_send(ForwardMsg::RescanRefs {
                            refs,
                            reply: Some(reply),
                        }) {
                            Ok(()) => {}
                            Err(tokio_mpsc::error::TrySendError::Full(msg))
                            | Err(tokio_mpsc::error::TrySendError::Closed(msg)) => {
                                eprintln!("[tray] forwarder channel full, dropping rescan result");
                                if let ForwardMsg::RescanRefs { reply, .. } = msg {
                                    if let Some(reply) = reply {
                                        reply.send(Err("tray watcher is busy".to_string()));
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        reply.send(Err(err));
                    }
                }
            });
        }
    }
}

async fn register_as_host(conn: &Connection, core: &Arc<Core>, destination: &str) {
    let unique = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    // Self-registration shortcut: when we own the watcher name, the
    // Go code calls RegisterStatusNotifierHost on itself over D-Bus.
    // Doing the RPC to ourselves deadlocks against the not-yet-started
    // command loop, so apply the host registration directly.
    let owns = core.state.lock().unwrap().owns_watcher;
    if owns && destination == WATCHER_NAME {
        let first = {
            let mut state = core.state.lock().unwrap();
            state.hosts.insert(unique.clone());
            state.hosts.len() == 1
        };
        if first {
            emit_watcher_signal(conn, "StatusNotifierHostRegistered", &()).await;
        }
        return;
    }
    let proxy = match call_with_timeout(Duration::from_secs(2), async {
        Proxy::new_owned(
            conn.clone(),
            destination.to_string(),
            WATCHER_PATH,
            WATCHER_INTERFACE,
        )
        .await
        .map_err(|e| e.to_string())
    })
    .await
    {
        Ok(proxy) => proxy,
        Err(err) => {
            eprintln!("[tray] register host with {destination}: {err}");
            return;
        }
    };
    let call = async {
        let result: Option<()> = proxy
            .call_with_flags(
                "RegisterStatusNotifierHost",
                MethodFlags::NO_AUTO_START,
                &(unique.as_str(),),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok::<Option<()>, String>(result)
    };
    if let Err(err) = call_with_timeout(Duration::from_secs(2), call).await {
        eprintln!("[tray] register host with {destination}: {err}");
    }
}

async fn register_item(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    sender: &str,
    service: &str,
) -> Result<(), String> {
    let (service_name, path) = parse_register_address(sender, service)?;
    let reference = ItemRef {
        service: service_name,
        owner: sender.to_string(),
        path,
    };
    let id = item_id(&reference);
    {
        let guard = core.state.lock().unwrap();
        if guard.refs.contains_key(&id) {
            return Ok(());
        }
    }
    // Insert ref first (Go inserts before watch).
    {
        let mut guard = core.state.lock().unwrap();
        if guard.refs.contains_key(&id) {
            return Ok(());
        }
        guard.refs.insert(id.clone(), reference.clone());
    }
    watch_item_stream(conn, core, state, &reference).await;
    emit_items_property(conn, core, state).await;
    emit_watcher_signal(
        conn,
        "StatusNotifierItemRegistered",
        &(item_address(&reference).as_str(),),
    )
    .await;
    if let Err(err) = persist::persist_refs_async(core.clone()).await {
        eprintln!("[tray] persist registrations: {err}");
    }
    spawn_refresh(conn.clone(), core.clone(), id);
    Ok(())
}

fn parse_register_address(sender: &str, service: &str) -> Result<(String, String), String> {
    let mut service_name = service.to_string();
    let mut path = "/StatusNotifierItem".to_string();
    if service.is_empty() {
        service_name = sender.to_string();
    } else if service.starts_with('/') {
        service_name = sender.to_string();
        path = service.to_string();
    } else if let Some(idx) = service.find('/') {
        service_name = service[..idx].to_string();
        path = format!("/{}", &service[idx + 1..]);
    }
    if !crate::rescan::object_path_valid(&path)
        || (!service_name.starts_with(':') && !crate::dbus_name_valid(&service_name))
    {
        return Err("invalid status notifier item address".to_string());
    }
    Ok((service_name, path))
}

async fn register_host(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    sender: &str,
    service: &str,
) -> Result<(), String> {
    let name = if service.is_empty() {
        sender.to_string()
    } else {
        service.to_string()
    };
    let first = {
        let mut guard = core.state.lock().unwrap();
        guard.hosts.insert(name);
        guard.hosts.len() == 1
    };
    emit_host_property(conn, core, state).await;
    if first {
        emit_watcher_signal(conn, "StatusNotifierHostRegistered", &()).await;
    }
    Ok(())
}

async fn emit_items_property(conn: &Connection, core: &Arc<Core>, state: &mut LoopState) {
    let items = registered_items_locked(&core.state.lock().unwrap());
    if items == state.last_items_prop {
        return;
    }
    state.last_items_prop = items.clone();
    emit_properties_changed(conn, "RegisteredStatusNotifierItems", items).await;
}

async fn emit_host_property(conn: &Connection, core: &Arc<Core>, _state: &mut LoopState) {
    let _ = core;
    emit_properties_changed(conn, "IsStatusNotifierHostRegistered", true).await;
}

async fn emit_properties_changed<T: Into<Variant<'static>>>(
    conn: &Connection,
    name: &str,
    value: T,
) {
    let Ok(owned) = OwnedVariant::try_from(value.into()) else {
        return;
    };
    let mut changed = std::collections::HashMap::new();
    changed.insert(name.to_string(), owned);
    let Ok(message) = zbus::Message::signal(
        WATCHER_PATH,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
    )
    .build(&(WATCHER_INTERFACE, changed, Vec::<String>::new())) else {
        return;
    };
    let _ = tokio::time::timeout(DBUS_CALL_TIMEOUT, conn.send(&message)).await;
}

async fn emit_watcher_signal(
    conn: &Connection,
    member: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) {
    let Ok(message) = zbus::Message::signal(WATCHER_PATH, WATCHER_INTERFACE, member).build(body)
    else {
        return;
    };
    let _ = tokio::time::timeout(DBUS_CALL_TIMEOUT, conn.send(&message)).await;
}

async fn watch_item_stream(
    conn: &Connection,
    _core: &Arc<Core>,
    state: &mut LoopState,
    reference: &ItemRef,
) {
    let id = item_id(reference);
    if state.item_closers.contains_key(&id) {
        return;
    }
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(reference.owner.clone())
        .path(reference.path.clone())
        .interface(ITEM_INTERFACE)
        .build()
        .ok();
    let Some(rule) = rule else { return };
    let stream_result = match tokio::time::timeout(
        DBUS_CALL_TIMEOUT,
        MessageStream::for_match_rule(rule, conn, None),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => {
            eprintln!("[tray] watch item {id}: context deadline exceeded");
            return;
        }
    };
    let Ok(mut stream) = stream_result else {
        eprintln!("[tray] watch item {id}: failed to create signal stream");
        return;
    };
    let (close_tx, mut close_rx) = oneshot::channel::<()>();
    state.item_closers.insert(id, close_tx);
    let tx = state.fwd_tx.clone();
    tokio::spawn(async move {
        let mut drop_logged = false;
        loop {
            tokio::select! {
                _ = &mut close_rx => break,
                message = stream.next() => {
                    match message {
                        Some(Ok(message)) => {
                            match tx.try_send(ForwardMsg::Item(message)) {
                                Ok(()) => {}
                                Err(tokio_mpsc::error::TrySendError::Full(_)) => {
                                    if !drop_logged {
                                        drop_logged = true;
                                        eprintln!("[tray] forwarder channel full, dropping item signal");
                                    }
                                }
                                Err(tokio_mpsc::error::TrySendError::Closed(_)) => break,
                            }
                        }
                        _ => break,
                    }
                }
            }
        }
    });
}

fn spawn_refresh(conn: Connection, core: Arc<Core>, id: String) {
    tokio::spawn(async move {
        for attempt in 0..3 {
            match refresh_item(&conn, &core, &id).await {
                Ok(()) => {
                    publish_listeners(
                        &core,
                        Event {
                            event_type: "changed".to_string(),
                            items: sorted_items(&core),
                            ..Default::default()
                        },
                    );
                    return;
                }
                Err(err) => {
                    if attempt == 2 {
                        eprintln!("[tray] read item {id}: {err}");
                    } else {
                        tokio::time::sleep(Duration::from_millis(100 * (attempt as u64 + 1))).await;
                    }
                }
            }
        }
    });
}

fn sorted_items(core: &Core) -> Vec<Item> {
    let state = core.state.lock().unwrap();
    let mut result: Vec<Item> = state.items.values().cloned().collect();
    result.sort_by(|a, b| a.category.cmp(&b.category).then_with(|| a.id.cmp(&b.id)));
    result
}

pub(crate) async fn refresh_item(
    conn: &Connection,
    core: &Arc<Core>,
    id: &str,
) -> Result<(), String> {
    let reference = {
        let state = core.state.lock().unwrap();
        match state.refs.get(id) {
            Some(reference) => reference.clone(),
            None => return Err(format!("tray item \"{id}\" not found")),
        }
    };
    let values = get_all(conn, &reference.service, &reference.path, ITEM_INTERFACE)
        .await
        .map_err(|e| e.to_string())?;
    let get = |key: &str| values.get(key);
    let mut item = Item {
        id: id.to_string(),
        service: reference.service.clone(),
        object_path: reference.path.clone(),
        category: variant_string(get("Category"), "ApplicationStatus"),
        title: variant_string(get("Title"), ""),
        status: variant_string(get("Status"), "Active"),
        icon_name: variant_string(get("IconName"), ""),
        menu: variant_object_path(get("Menu")),
        item_is_menu: variant_bool(get("ItemIsMenu")),
        ..Default::default()
    };
    if item.icon_name.starts_with('/') {
        item.icon_path = item.icon_name.clone();
    } else {
        let theme_path = variant_string(get("IconThemePath"), "");
        let icon_name = item.icon_name.clone();
        item.icon_path =
            tokio::task::spawn_blocking(move || resolve_theme_icon(&theme_path, &icon_name))
                .await
                .unwrap_or_default();
    }
    if let Some(tip_variant) = get("ToolTip") {
        if let Some(tip) = parse_tooltip(tip_variant) {
            item.tooltip_title = tip.title.clone();
            item.tooltip = tip.text.clone();
            if item.icon_name.is_empty() {
                item.icon_name = tip.icon_name.clone();
            }
            if item.icon_name.is_empty() && !tip.icon_data.is_empty() {
                let core_clone = core.clone();
                let icon_data = tip.icon_data;
                if let Ok(Ok(path)) =
                    tokio::task::spawn_blocking(move || save_pixmap(&core_clone, icon_data)).await
                {
                    item.icon_path = path;
                }
            }
        }
    }
    if item.icon_name.is_empty() {
        if let Some(pixmap_variant) = get("IconPixmap") {
            let variant_owned = pixmap_variant.clone();
            let core_clone = core.clone();
            if let Ok(Ok(path)) = tokio::task::spawn_blocking(move || {
                save_pixmap_variant(&core_clone, &variant_owned)
            })
            .await
            {
                item.icon_path = path;
            }
        }
    }
    if item.icon_path.is_empty() && !item.icon_name.is_empty() && item.icon_name.starts_with('/') {
        item.icon_path = item.icon_name.clone();
    }
    if item.title.is_empty() {
        item.title = variant_string(get("Id"), id);
    }
    let mut state = core.state.lock().unwrap();
    if !state.refs.contains_key(id) {
        return Err(format!("tray item \"{id}\" was removed"));
    }
    state.items.insert(id.to_string(), item);
    Ok(())
}

struct Tooltip {
    icon_name: String,
    icon_data: Vec<crate::conversions::IconPixmap>,
    title: String,
    text: String,
}

fn parse_tooltip(value: &OwnedVariant) -> Option<Tooltip> {
    let Variant::Structure(structure) = &**value else {
        return None;
    };
    let fields = structure.fields();
    if fields.len() != 4 {
        return None;
    }
    let icon_name = match &fields[0] {
        Variant::Str(s) => s.to_string(),
        _ => return None,
    };
    let icon_data = crate::conversions::parse_pixmaps(&fields[1]).ok()?;
    let title = match &fields[2] {
        Variant::Str(s) => s.to_string(),
        _ => return None,
    };
    let text = match &fields[3] {
        Variant::Str(s) => s.to_string(),
        _ => return None,
    };
    Some(Tooltip {
        icon_name,
        icon_data,
        title,
        text,
    })
}

pub(crate) async fn get_all(
    conn: &Connection,
    destination: &str,
    path: &str,
    iface: &str,
) -> Result<std::collections::HashMap<String, OwnedVariant>, String> {
    let proxy = new_proxy(
        conn,
        destination.to_string(),
        path.to_string(),
        "org.freedesktop.DBus.Properties",
    )
    .await?;
    let values: Option<std::collections::HashMap<String, OwnedVariant>> =
        call_no_autostart(&proxy, "GetAll", &(iface,)).await?;
    Ok(values.unwrap_or_default())
}

async fn call_item(
    conn: &Connection,
    core: &Arc<Core>,
    id: &str,
    method: &str,
    body: &CallBody,
) -> Result<(), String> {
    let reference = {
        let state = core.state.lock().unwrap();
        match state.refs.get(id) {
            Some(reference) => reference.clone(),
            None => return Err(format!("tray item \"{id}\" not found")),
        }
    };
    let proxy = new_proxy(
        conn,
        reference.service.clone(),
        reference.path.clone(),
        ITEM_INTERFACE,
    )
    .await?;
    let call = async {
        match body {
            CallBody::TwoI32(x, y) => {
                let result: Option<()> = proxy
                    .call_with_flags(method, MethodFlags::NO_AUTO_START, &(*x, *y))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(result)
            }
            CallBody::Scroll(delta, orientation) => {
                let result: Option<()> = proxy
                    .call_with_flags(
                        method,
                        MethodFlags::NO_AUTO_START,
                        &(*delta, orientation.as_str()),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(result)
            }
        }
    };
    match call_with_timeout(Duration::from_secs(3), call).await {
        Ok(_) => Ok(()),
        Err(err) => Err(err),
    }
}

async fn menu(
    conn: &Connection,
    core: &Arc<Core>,
    id: &str,
) -> Result<(u32, Vec<MenuItem>), String> {
    let (item, reference) = {
        let state = core.state.lock().unwrap();
        let item = state.items.get(id).cloned();
        let reference = state.refs.get(id).cloned();
        (item, reference)
    };
    let Some(item) = item else {
        return Err(format!("tray item \"{id}\" has no menu"));
    };
    let Some(reference) = reference else {
        return Err(format!("tray item \"{id}\" has no menu"));
    };
    if item.menu.is_empty() {
        return Err(format!("tray item \"{id}\" has no menu"));
    }
    if !crate::rescan::object_path_valid(&item.menu) {
        return Err(format!("tray item \"{id}\" has invalid menu path"));
    }
    let proxy = new_proxy(
        conn,
        reference.service.clone(),
        item.menu.clone(),
        MENU_INTERFACE,
    )
    .await?;
    let _about: Result<Result<Option<()>, zbus::Error>, tokio::time::error::Elapsed> =
        tokio::time::timeout(
            Duration::from_secs(3),
            proxy.call_with_flags("AboutToShow", MethodFlags::NO_AUTO_START, &(0u32,)),
        )
        .await;
    let _ = _about;
    let call = async {
        let reply = proxy
            .call_method("GetLayout", &(0i32, -1i32, Vec::<String>::new()))
            .await
            .map_err(|e| e.to_string())?;
        parse_layout_reply(&reply)
    };
    call_with_timeout(Duration::from_secs(3), call).await
}

/// A single dbusmenu layout node: `(id, properties, children)`.
type MenuLayoutNode = (i32, HashMap<String, OwnedVariant>, Vec<OwnedVariant>);

/// Parses a `GetLayout` reply. Real-world servers disagree on the shape:
/// most return the root node as a single struct `(u(ia{sv}av))`, while
/// spec-strict ones wrap it in an array `(ua(ia{sv}av))`. Dispatch on the
/// reply signature instead of assuming one form.
fn parse_layout_reply(reply: &Message) -> Result<(u32, Vec<MenuItem>), String> {
    let body = reply.body();
    let invalid = || "invalid menu layout".to_string();
    let (revision, children) = match body.signature().to_string().as_str() {
        "(u(ia{sv}av))" => {
            let (revision, (_id, _properties, children)): (u32, MenuLayoutNode) =
                body.deserialize().map_err(|_| invalid())?;
            (revision, children)
        }
        "(ua(ia{sv}av))" => {
            let (revision, nodes): (u32, Vec<MenuLayoutNode>) =
                body.deserialize().map_err(|_| invalid())?;
            let children = nodes
                .into_iter()
                .next()
                .map(|(_id, _properties, children)| children)
                .unwrap_or_default();
            (revision, children)
        }
        _ => return Err(invalid()),
    };
    Ok((revision, menu_children(&children)))
}

#[cfg(test)]
mod layout_reply_tests {
    use super::*;

    fn node_variant(id: i32, label: &str, children: Vec<OwnedVariant>) -> OwnedVariant {
        let mut properties = HashMap::new();
        properties.insert(
            "label".to_string(),
            OwnedVariant::try_from(zbus::zvariant::Value::Str(label.into())).unwrap(),
        );
        let node = (id, properties, children);
        OwnedVariant::try_from(zbus::zvariant::Value::Structure(
            zbus::zvariant::Structure::from(node),
        ))
        .unwrap()
    }

    #[test]
    fn parses_single_struct_layout() {
        let grandchild = node_variant(8, "Grandchild", Vec::new());
        let child = node_variant(7, "Child", vec![grandchild]);
        let root: MenuLayoutNode = (0, HashMap::new(), vec![child]);
        let reply = Message::method_call("/MenuBar", "GetLayout")
            .build(&(42u32, root))
            .unwrap();
        let (revision, items) = parse_layout_reply(&reply).unwrap();
        assert_eq!(revision, 42);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "Child");
        assert_eq!(items[0].children.len(), 1);
        assert_eq!(items[0].children[0].label, "Grandchild");
    }

    #[test]
    fn parses_array_layout() {
        let child = node_variant(9, "ArrayChild", Vec::new());
        let root: MenuLayoutNode = (0, HashMap::new(), vec![child]);
        let reply = Message::method_call("/MenuBar", "GetLayout")
            .build(&(7u32, vec![root]))
            .unwrap();
        let (revision, items) = parse_layout_reply(&reply).unwrap();
        assert_eq!(revision, 7);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "ArrayChild");
    }
}

async fn menu_event(
    conn: &Connection,
    core: &Arc<Core>,
    id: &str,
    menu_id: i32,
    event: &str,
) -> Result<(), String> {
    let (item, reference) = {
        let state = core.state.lock().unwrap();
        (state.items.get(id).cloned(), state.refs.get(id).cloned())
    };
    let Some(item) = item else {
        return Err(format!("tray item \"{id}\" has no menu"));
    };
    let Some(reference) = reference else {
        return Err(format!("tray item \"{id}\" has no menu"));
    };
    if item.menu.is_empty() {
        return Err(format!("tray item \"{id}\" has no menu"));
    }
    if !crate::rescan::object_path_valid(&item.menu) {
        return Err(format!("tray item \"{id}\" has invalid menu path"));
    }
    let proxy = new_proxy(
        conn,
        reference.service.clone(),
        item.menu.clone(),
        MENU_INTERFACE,
    )
    .await?;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u32)
        .unwrap_or(0);
    let data = OwnedVariant::from(0i32);
    let call = async {
        let result: Option<()> = proxy
            .call_with_flags(
                "Event",
                MethodFlags::NO_AUTO_START,
                &(menu_id, event, data, timestamp),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok::<Option<()>, String>(result)
    };
    let _ = call_with_timeout(DBUS_CALL_TIMEOUT, call).await?;
    Ok(())
}

async fn handle_item_signal(conn: &Connection, core: &Arc<Core>, message: &zbus::Message) {
    let header = message.header();
    let Some(sender) = header.sender() else {
        return;
    };
    let Some(path) = header.path() else { return };
    let id = {
        let state = core.state.lock().unwrap();
        let mut found = String::new();
        for (candidate, reference) in &state.refs {
            if reference.path == path.as_str() && reference.owner == sender.as_str() {
                found = candidate.clone();
                break;
            }
        }
        found
    };
    if id.is_empty() {
        return;
    }
    let _ = refresh_item(conn, core, &id).await;
    publish_listeners(
        core,
        Event {
            event_type: "changed".to_string(),
            items: sorted_items(core),
            ..Default::default()
        },
    );
}

async fn handle_watcher_signal(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    message: &zbus::Message,
) {
    let header = message.header();
    let Some(sender) = header.sender() else {
        return;
    };
    let is_existing = {
        let guard = core.state.lock().unwrap();
        !guard.owns_watcher
            && !guard.watcher_owner.is_empty()
            && sender.as_str() == guard.watcher_owner.as_str()
    };
    if !is_existing {
        return;
    }
    let Some(member) = header.member() else {
        return;
    };
    match member.as_str() {
        "StatusNotifierItemRegistered" => {
            if let Ok((address,)) = message.body().deserialize::<(String,)>() {
                track_existing_item(conn, core, state, &address).await;
            }
        }
        "StatusNotifierItemUnregistered" => {
            if let Ok((address,)) = message.body().deserialize::<(String,)>() {
                remove_existing_item(conn, core, state, &address).await;
            }
        }
        _ => {}
    }
}

async fn handle_owner_changed(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    message: &zbus::Message,
) {
    let Ok((name, old_owner, new_owner)) = message.body().deserialize::<(String, String, String)>()
    else {
        return;
    };
    if name == WATCHER_NAME {
        handle_watcher_owner_changed(conn, core, state, &new_owner).await;
        return;
    }
    if name.starts_with(':') && !old_owner.is_empty() && new_owner.is_empty() {
        remove_owner(conn, core, state, &name).await;
    }
}

async fn handle_watcher_owner_changed(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    new_owner: &str,
) {
    let (current_owner, owns_watcher, closed) = {
        let guard = core.state.lock().unwrap();
        (
            guard.watcher_owner.clone(),
            guard.owns_watcher,
            guard.closed,
        )
    };
    if closed {
        return;
    }
    let self_name = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    if new_owner == self_name {
        if owns_watcher && current_owner == self_name {
            return;
        }
        {
            let mut guard = core.state.lock().unwrap();
            guard.owns_watcher = true;
            guard.watcher_owner = self_name.clone();
            guard.status = "available".to_string();
        }
        state.watcher_stream = None;
        register_as_host(conn, core, WATCHER_NAME).await;
        emit_items_property(conn, core, state).await;
        let items = registered_items_locked(&core.state.lock().unwrap());
        for address in items {
            emit_watcher_signal(conn, "StatusNotifierItemRegistered", &(address.as_str(),)).await;
        }
        restore_items(conn, core, state).await;
        return;
    }
    let mut new_owner_owned = new_owner.to_string();
    if new_owner.is_empty() {
        match tokio::time::timeout(
            DBUS_CALL_TIMEOUT,
            conn.request_name_with_flags(WATCHER_NAME, RequestNameFlags::DO_NOT_QUEUE),
        )
        .await
        {
            Ok(Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)) => {
                Box::pin(handle_watcher_owner_changed(conn, core, state, &self_name)).await;
                return;
            }
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                eprintln!("[tray] acquire watcher name: {err}");
            }
            Err(_) => {
                eprintln!("[tray] acquire watcher name: context deadline exceeded");
            }
        }
        match get_name_owner(conn, WATCHER_NAME).await {
            Ok(owner) => new_owner_owned = owner,
            Err(_) => return,
        }
    }
    if new_owner_owned.is_empty() {
        return;
    }
    {
        let mut guard = core.state.lock().unwrap();
        guard.owns_watcher = false;
        guard.watcher_owner = new_owner_owned.clone();
        guard.status = "available".to_string();
    }
    state.watch_existing_watcher(&new_owner_owned).await;
    register_as_host(conn, core, &new_owner_owned).await;
    sync_watcher_items(conn, core, state, &new_owner_owned).await;
}

async fn remove_existing_item(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    address: &str,
) {
    let Ok((service, path)) = item_address_parts(address) else {
        return;
    };
    let id = {
        let state = core.state.lock().unwrap();
        let mut found = format!("{service}{path}");
        if !state.refs.contains_key(&found) {
            for (candidate, reference) in &state.refs {
                if reference.path == path
                    && (reference.service == service || reference.owner == service)
                {
                    found = candidate.clone();
                    break;
                }
            }
        }
        found
    };
    if core.state.lock().unwrap().refs.contains_key(&id) {
        remove_item_with_signal(conn, core, state, &id).await;
    }
}

async fn remove_owner(conn: &Connection, core: &Arc<Core>, state: &mut LoopState, owner: &str) {
    let ids: Vec<String> = {
        let guard = core.state.lock().unwrap();
        guard
            .refs
            .iter()
            .filter(|(_, reference)| reference.owner == owner)
            .map(|(id, _)| id.clone())
            .collect()
    };
    for id in &ids {
        remove_item_with_signal(conn, core, state, id).await;
    }
    let last = {
        let mut guard = core.state.lock().unwrap();
        guard.hosts.remove(owner);
        guard.hosts.is_empty()
    };
    emit_host_property(conn, core, state).await;
    if last {
        emit_watcher_signal(conn, "StatusNotifierHostUnregistered", &()).await;
    }
}

async fn remove_item_with_signal(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    id: &str,
) {
    let reference = {
        let mut guard = core.state.lock().unwrap();
        let Some(reference) = guard.refs.remove(id) else {
            return;
        };
        guard.items.remove(id);
        reference
    };
    close_item_stream(state, id);
    if core.state.lock().unwrap().owns_watcher {
        emit_watcher_signal(
            conn,
            "StatusNotifierItemUnregistered",
            &(item_address(&reference).as_str(),),
        )
        .await;
    }
    emit_items_property(conn, core, state).await;
    publish_listeners(
        core,
        Event {
            event_type: "removed".to_string(),
            id: id.to_string(),
            ..Default::default()
        },
    );
    if let Err(err) = persist::persist_refs_async(core.clone()).await {
        eprintln!("[tray] persist registrations: {err}");
    }
}

fn close_item_stream(state: &mut LoopState, id: &str) {
    if let Some(sender) = state.item_closers.remove(id) {
        let _ = sender.send(());
    }
}

async fn track_existing_item(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    address: &str,
) {
    match item_ref_from_address(conn, address).await {
        Ok(reference) => {
            track_resolved_item_with_stream(conn, core, state, reference).await;
        }
        Err(err) => {
            eprintln!("[tray] invalid item address \"{address}\": {err}");
        }
    }
}

async fn track_resolved_item_with_stream(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    reference: ItemRef,
) -> bool {
    let id = item_id(&reference);
    let existing = {
        let guard = core.state.lock().unwrap();
        let mut found = String::new();
        for (candidate, existing) in &guard.refs {
            if candidate == &id
                || (existing.owner == reference.owner && existing.path == reference.path)
            {
                found = candidate.clone();
                break;
            }
        }
        let loaded = guard.items.contains_key(&found);
        (found, loaded)
    };
    if !existing.0.is_empty() {
        if !existing.1 {
            spawn_refresh(conn.clone(), core.clone(), existing.0.clone());
        }
        return false;
    }
    watch_item_stream(conn, core, state, &reference).await;
    {
        let mut guard = core.state.lock().unwrap();
        if guard.closed {
            return false;
        }
        for (candidate, existing) in &guard.refs {
            if candidate == &id
                || (existing.owner == reference.owner && existing.path == reference.path)
            {
                return false;
            }
        }
        guard.refs.insert(id.clone(), reference.clone());
    }
    emit_items_property(conn, core, state).await;
    emit_watcher_signal(
        conn,
        "StatusNotifierItemRegistered",
        &(item_address(&reference).as_str(),),
    )
    .await;
    if let Err(err) = persist::persist_refs_async(core.clone()).await {
        eprintln!("[tray] persist registrations: {err}");
    }
    spawn_refresh(conn.clone(), core.clone(), id);
    true
}

pub(crate) async fn item_ref_from_address_pub(
    conn: &Connection,
    address: &str,
) -> Result<ItemRef, String> {
    item_ref_from_address(conn, address).await
}

async fn item_ref_from_address(conn: &Connection, address: &str) -> Result<ItemRef, String> {
    let (service, path) = item_address_parts(address)?;
    let owner = get_name_owner(conn, &service).await?;
    Ok(ItemRef {
        service,
        owner,
        path,
    })
}

pub(crate) fn item_address_parts(address: &str) -> Result<(String, String), String> {
    if address.starts_with('/') {
        return Err("item address does not include a service".to_string());
    }
    let mut service = address.to_string();
    let mut path = MENU_PATH_FALLBACK.to_string();
    if let Some(idx) = address.find('/') {
        service = address[..idx].to_string();
        path = address[idx..].to_string();
    }
    if !crate::dbus_name_valid(&service) || !crate::rescan::object_path_valid(&path) {
        return Err("invalid service or object path".to_string());
    }
    Ok((service, path))
}

pub(crate) async fn sync_watcher_items(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    owner: &str,
) -> i32 {
    let proxy = match new_proxy(
        conn,
        owner.to_string(),
        WATCHER_PATH.to_string(),
        "org.freedesktop.DBus.Properties",
    )
    .await
    {
        Ok(proxy) => proxy,
        Err(err) => {
            eprintln!("[tray] read items from watcher {owner}: {err}");
            return 0;
        }
    };
    let call = async {
        let result: Option<OwnedVariant> = call_no_autostart(
            &proxy,
            "Get",
            &(WATCHER_INTERFACE, "RegisteredStatusNotifierItems"),
        )
        .await?;
        Ok::<Option<OwnedVariant>, String>(result)
    };
    let value = match call_with_timeout(Duration::from_secs(3), call).await {
        Ok(Some(value)) => value,
        Ok(None) => return 0,
        Err(err) => {
            eprintln!("[tray] read items from watcher {owner}: {err}");
            return 0;
        }
    };
    let Variant::Array(array) = &*value else {
        eprintln!("[tray] decode watcher items from {owner}: unexpected type");
        return 0;
    };
    let mut registered = 0;
    for item in array.inner() {
        if state.startup_abort.load(Ordering::SeqCst) {
            return registered;
        }
        let Variant::Str(address) = item else {
            continue;
        };
        // This helper runs inside the runtime loop through a
        // LoopState-less path (rescan command): track_resolved_item
        // only registers the ref; signal watching for these items is
        // installed by track_existing_item in the watcher-signal path.
        // To keep streams consistent, delegate via a temporary state
        // is not possible here, so resolve + register directly.
        match item_ref_from_address(conn, address).await {
            Ok(reference) => {
                if track_resolved_item_with_stream(conn, core, state, reference).await {
                    registered += 1;
                }
            }
            Err(err) => {
                eprintln!("[tray] invalid item address \"{address}\": {err}");
            }
        }
    }
    registered
}

async fn restore_items(conn: &Connection, core: &Arc<Core>, state: &mut LoopState) {
    for reference in persist::load_refs_async(core.clone()).await {
        if state.startup_abort.load(Ordering::SeqCst) {
            return;
        }
        restore_item(conn, core, state, reference).await;
    }
    if state.startup_abort.load(Ordering::SeqCst) {
        return;
    }
    emit_items_property(conn, core, state).await;
    if let Err(err) = persist::persist_refs_async(core.clone()).await {
        eprintln!("[tray] persist registrations: {err}");
    }
}

async fn restore_item(
    conn: &Connection,
    core: &Arc<Core>,
    state: &mut LoopState,
    reference: ItemRef,
) -> bool {
    if reference.service.is_empty()
        || reference.owner.is_empty()
        || !crate::rescan::object_path_valid(&reference.path)
    {
        return false;
    }
    let matches = match get_name_owner(conn, &reference.service).await {
        Ok(owner) => owner == reference.owner,
        Err(_) => false,
    };
    if !matches {
        return false;
    }
    track_resolved_item_with_stream(conn, core, state, reference).await
}

pub(crate) fn _unused_hashmap(_m: &HashMap<String, String>) {}

#[cfg(test)]
mod isolation_tests {
    #[test]
    fn for_match_rule_completes() {
        let (sender, receiver) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let result = runtime.block_on(async {
                let conn = zbus::Connection::session()
                    .await
                    .map_err(|e| e.to_string())?;
                let rule = zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .interface("org.freedesktop.DBus")
                    .member("NameOwnerChanged")
                    .build()
                    .map_err(|e| e.to_string())?;
                match tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    zbus::MessageStream::for_match_rule(rule, &conn, None),
                )
                .await
                {
                    Ok(Ok(_stream)) => Ok("stream-created".to_string()),
                    Ok(Err(err)) => Err(format!("stream error: {err}")),
                    Err(_) => Err("timeout".to_string()),
                }
            });
            let _ = sender.send(format!("{result:?}"));
        });
        let outcome = receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("isolation reply");
        assert!(
            outcome == "Ok(\"stream-created\")" || outcome == "Ok(\"no-session-bus\")",
            "{outcome}"
        );
    }
}
