//! Service runtime thread: owns the system-bus connection, the
//! netlink observer, the wpa backend and all watch tasks. Synchronous
//! facade calls arrive as commands and reply over std channels.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use zbus::message::Type;
use zbus::wire::OwnedVariant;
use zbus::{Connection, MatchRule, MessageStream};

use crate::backend_iwd;
use crate::backend_networkd;
use crate::backend_nm;
use crate::backend_wpa::WpaBackend;
use crate::observer::{self, Observer};
use crate::service::ServiceInner;
use crate::types::{
    AccessPoint, ConnectRequest, ConnectionProfile, Device, ERR_UNAVAILABLE, Event, HotspotRequest,
    Radio, Route,
};

pub(crate) enum Reply<T> {
    Std(std::sync::mpsc::Sender<Result<T, String>>),
}

impl<T> Reply<T> {
    pub(crate) fn send(self, value: Result<T, String>) {
        match self {
            Reply::Std(sender) => {
                let _ = sender.send(value);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ProbeKind {
    Nm,
    Iwd,
    Wpa,
    Networkd,
}

pub(crate) enum Command {
    Probe {
        kind: ProbeKind,
        reply: Reply<()>,
    },
    ObserverSnapshot {
        reply: Reply<(Vec<Device>, Vec<Route>)>,
    },
    ObserverCachedAPs {
        device: String,
        reply: Reply<Vec<AccessPoint>>,
    },
    ObserverScan {
        device: String,
        reply: Reply<()>,
    },
    NmListDevices {
        reply: Reply<Vec<Device>>,
    },
    NmAccessPoints {
        device: Device,
        scan: bool,
        reply: Reply<Vec<AccessPoint>>,
    },
    NmConnect {
        device: Device,
        req: ConnectRequest,
        reply: Reply<()>,
    },
    NmDisconnect {
        device: Device,
        reply: Reply<()>,
    },
    NmForget {
        ssid: String,
        reply: Reply<()>,
    },
    NmProfiles {
        reply: Reply<Vec<ConnectionProfile>>,
    },
    NmActivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    NmDeactivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    NmRadios {
        reply: Reply<Vec<Radio>>,
    },
    NmSetRadio {
        radio: Radio,
        powered: bool,
        reply: Reply<()>,
    },
    NmConnectivity {
        reply: Reply<String>,
    },
    NmHotspot {
        device: Device,
        req: HotspotRequest,
        reply: Reply<()>,
    },
    IwdListDevices {
        reply: Reply<Vec<Device>>,
    },
    IwdAccessPoints {
        device: Device,
        scan: bool,
        reply: Reply<Vec<AccessPoint>>,
    },
    IwdConnect {
        device: Device,
        req: ConnectRequest,
        reply: Reply<()>,
    },
    IwdDisconnect {
        device: Device,
        reply: Reply<()>,
    },
    IwdForget {
        ssid: String,
        reply: Reply<()>,
    },
    IwdProfiles {
        reply: Reply<Vec<ConnectionProfile>>,
    },
    IwdActivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    IwdDeactivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    IwdRadios {
        reply: Reply<Vec<Radio>>,
    },
    IwdSetRadio {
        radio: Radio,
        powered: bool,
        reply: Reply<()>,
    },
    IwdHotspot {
        device: Device,
        req: HotspotRequest,
        reply: Reply<()>,
    },
    WpaListDevices {
        reply: Reply<Vec<Device>>,
    },
    WpaAccessPoints {
        device: Device,
        scan: bool,
        reply: Reply<Vec<AccessPoint>>,
    },
    WpaConnect {
        device: Device,
        req: ConnectRequest,
        reply: Reply<()>,
    },
    WpaDisconnect {
        device: Device,
        reply: Reply<()>,
    },
    WpaForget {
        device: Device,
        ssid: String,
        reply: Reply<()>,
    },
    WpaProfiles {
        reply: Reply<Vec<ConnectionProfile>>,
    },
    WpaActivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    WpaDeactivate {
        profile: ConnectionProfile,
        reply: Reply<()>,
    },
    NetworkdListDevices {
        reply: Reply<Vec<Device>>,
    },
    StartWatchers {
        reply: Reply<()>,
    },
    Shutdown {
        reply: Reply<()>,
    },
}

pub(crate) const COMMAND_CHANNEL_CAPACITY: usize = 128;

pub(crate) struct CommandEnvelope {
    cancelled: Arc<AtomicBool>,
    command: Command,
}

struct CancelGuard {
    cancelled: Arc<AtomicBool>,
    armed: bool,
}

impl CancelGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CancelGuard {
    fn drop(&mut self) {
        if self.armed {
            self.cancelled.store(true, Ordering::SeqCst);
        }
    }
}

pub(crate) fn call<R>(
    inner: &ServiceInner,
    build: impl FnOnce(Reply<R>) -> Command,
) -> Result<R, String> {
    call_with_timeout(inner, Duration::from_secs(180), build)
}

pub(crate) fn call_with_timeout<R>(
    inner: &ServiceInner,
    timeout: Duration,
    build: impl FnOnce(Reply<R>) -> Command,
) -> Result<R, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let mut guard = CancelGuard {
        cancelled: cancelled.clone(),
        armed: true,
    };
    let command = build(Reply::Std(tx));
    let sender = inner
        .backend_tx
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| format!("{ERR_UNAVAILABLE}: network backend closed"))?;
    let deadline = Instant::now() + timeout;
    let mut envelope = CommandEnvelope { cancelled, command };
    loop {
        match sender.try_send(envelope) {
            Ok(()) => break,
            Err(std::sync::mpsc::TrySendError::Full(returned)) => {
                envelope = returned;
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err("context deadline exceeded".to_string());
                }
                std::thread::sleep(remaining.min(Duration::from_millis(1)));
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                return Err(format!("{ERR_UNAVAILABLE}: network backend closed"));
            }
        }
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    let result = match rx.recv_timeout(remaining) {
        Ok(result) => result,
        Err(_) => return Err("context deadline exceeded".to_string()),
    };
    guard.disarm();
    result
}

async fn run_blocking<T>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(_) => Err(format!("{ERR_UNAVAILABLE}: network backend closed")),
    }
}

fn sleep_while_shutdown(shutdown: &std::sync::atomic::AtomicBool, duration: Duration) {
    let started = Instant::now();
    while started.elapsed() < duration {
        if shutdown.load(Ordering::SeqCst) {
            return;
        }
        let remaining = duration.saturating_sub(started.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(200)));
    }
}

pub(crate) fn run_runtime(
    inner: Arc<ServiceInner>,
    rx: std::sync::mpsc::Receiver<CommandEnvelope>,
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
            observer: Arc::new(Observer::new()),
            wpa: Arc::new(WpaBackend::default()),
            watch_started: false,
            observer_watch_started: false,
            wpa_watch_started: false,
        };
        loop {
            let envelope = match rx.try_recv() {
                Ok(envelope) => envelope,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
            };
            if envelope.cancelled.load(Ordering::SeqCst) {
                continue;
            }
            match envelope.command {
                Command::Probe { kind, reply } => {
                    let result = async {
                        match kind {
                            ProbeKind::Nm => {
                                let c = state.nm_conn().await?;
                                backend_nm::probe(&c).await
                            }
                            ProbeKind::Iwd => {
                                let c = state.nm_conn().await?;
                                backend_iwd::probe(&c).await
                            }
                            ProbeKind::Wpa => {
                                let wpa = state.wpa.clone();
                                run_blocking(move || wpa.probe()).await
                            }
                            ProbeKind::Networkd => {
                                let c = state.nm_conn().await?;
                                backend_networkd::probe(&c).await
                            }
                        }
                    }
                    .await;
                    reply.send(result);
                }
                Command::ObserverSnapshot { reply } => {
                    let observer = state.observer.clone();
                    reply.send(run_blocking(move || observer.snapshot()).await);
                }
                Command::ObserverCachedAPs { device, reply } => {
                    let observer = state.observer.clone();
                    reply.send(run_blocking(move || observer.cached_access_points(&device)).await);
                }
                Command::ObserverScan { device, reply } => {
                    let observer = state.observer.clone();
                    reply.send(run_blocking(move || observer.scan_access_points(&device)).await);
                }
                Command::NmListDevices { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::list_devices(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmAccessPoints {
                    device,
                    scan,
                    reply,
                } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::access_points(&conn, &device, scan).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmConnect { device, req, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::connect_wifi(&conn, &device, &req).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmDisconnect { device, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::disconnect_device(&conn, &device).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmForget { ssid, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::forget_wifi(&conn, &ssid).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmProfiles { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::profiles(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmActivate { profile, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::activate_profile(&conn, &profile).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmDeactivate { profile, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::deactivate_profile(&conn, &profile).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmRadios { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::radios(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmSetRadio {
                    radio,
                    powered,
                    reply,
                } => {
                    if radio.kind != "wifi" {
                        reply.send(Err(format!(
                            "{}: NetworkManager radio control only supports wifi, not {}",
                            crate::types::ERR_UNSUPPORTED,
                            radio.kind
                        )));
                        continue;
                    }
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::set_radio_power(&conn, &radio, powered).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmConnectivity { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::connectivity(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::NmHotspot { device, req, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_nm::start_hotspot(&conn, &device, &req).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdListDevices { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::list_devices(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdAccessPoints {
                    device,
                    scan,
                    reply,
                } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::access_points(&conn, &device, scan).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdConnect { device, req, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::connect_wifi(&conn, &device, &req).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdDisconnect { device, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::disconnect_device(&conn, &device).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdForget { ssid, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::forget_wifi(&conn, &ssid).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdProfiles { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::profiles(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdActivate { profile, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::activate_profile(&conn, &profile).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdDeactivate { profile, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::deactivate_profile(&conn, &profile).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdRadios { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::radios(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdSetRadio {
                    radio,
                    powered,
                    reply,
                } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::set_radio_power(&conn, &radio, powered).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::IwdHotspot { device, req, reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_iwd::start_hotspot(&conn, &device, &req).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::WpaListDevices { reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.list_devices()).await);
                }
                Command::WpaAccessPoints {
                    device,
                    scan,
                    reply,
                } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.access_points(&device, scan)).await);
                }
                Command::WpaConnect { device, req, reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.connect_wifi(&device, &req)).await);
                }
                Command::WpaDisconnect { device, reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.disconnect_device(&device)).await);
                }
                Command::WpaForget {
                    device,
                    ssid,
                    reply,
                } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.forget_wifi(&device, &ssid)).await);
                }
                Command::WpaProfiles { reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.profiles()).await);
                }
                Command::WpaActivate { profile, reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.activate_profile(&profile)).await);
                }
                Command::WpaDeactivate { profile, reply } => {
                    let wpa = state.wpa.clone();
                    reply.send(run_blocking(move || wpa.deactivate_profile(&profile)).await);
                }
                Command::NetworkdListDevices { reply } => {
                    let result = async {
                        let conn = state.nm_conn().await?;
                        backend_networkd::list_devices(&conn).await
                    }
                    .await;
                    reply.send(result);
                }
                Command::StartWatchers { reply } => {
                    if state.watch_started {
                        reply.send(Ok(()));
                    } else {
                        match state.start_watchers().await {
                            Ok(()) => {
                                state.watch_started = true;
                                reply.send(Ok(()));
                            }
                            Err(e) => {
                                state.watch_started = false;
                                reply.send(Err(e));
                            }
                        }
                    }
                }
                Command::Shutdown { reply } => {
                    reply.send(Ok(()));
                    break;
                }
            }
        }
    });
}

struct RuntimeState {
    inner: Arc<ServiceInner>,
    conn: Option<Connection>,
    observer: Arc<Observer>,
    wpa: Arc<WpaBackend>,
    watch_started: bool,
    observer_watch_started: bool,
    wpa_watch_started: bool,
}

impl RuntimeState {
    async fn nm_conn(&mut self) -> Result<Connection, String> {
        if let Some(conn) = &self.conn {
            return Ok(conn.clone());
        }
        let conn = zbus::connection::Builder::system()
            .method_timeout(Duration::from_secs(30))
            .build()
            .await
            .map_err(|e| format!("{ERR_UNAVAILABLE}: system bus: {e}"))?;
        self.conn = Some(conn.clone());
        Ok(conn)
    }

    async fn start_watchers(&mut self) -> Result<(), String> {
        let inner = self.inner.clone();
        // Observer rtnetlink watch on a dedicated std thread.
        if !self.observer_watch_started {
            let emit_inner = inner.clone();
            std::thread::spawn(move || observer_watch_thread(emit_inner));
            self.observer_watch_started = true;
        }
        // wpa watch threads.
        if !self.wpa_watch_started {
            let wpa = self.wpa.clone();
            let emit_inner = inner.clone();
            std::thread::spawn(move || {
                let mut backoff = Duration::from_secs(1);
                loop {
                    if emit_inner.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    let watch_inner = emit_inner.clone();
                    let started = Instant::now();
                    let _ = wpa.watch(
                        Arc::new(move |ev: Event| watch_inner.emit(ev)),
                        emit_inner.shutdown.clone(),
                    );
                    if emit_inner.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    if started.elapsed() > Duration::from_secs(30) {
                        backoff = Duration::from_secs(1);
                    }
                    sleep_while_shutdown(&emit_inner.shutdown, backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            });
            self.wpa_watch_started = true;
        }
        // D-Bus watchers on the runtime.
        let conn = self.nm_conn().await?;
        let inner_nm = inner.clone();
        let conn_nm = conn.clone();
        tokio::spawn(async move {
            watch_supervisor(inner_nm, conn_nm, WatchKind::Nm).await;
        });
        let inner_iwd = inner.clone();
        let conn_iwd = conn.clone();
        tokio::spawn(async move {
            watch_supervisor(inner_iwd, conn_iwd, WatchKind::Iwd).await;
        });
        let inner_nd = inner.clone();
        tokio::spawn(async move {
            watch_supervisor(inner_nd, conn, WatchKind::Networkd).await;
        });
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WatchKind {
    Nm,
    Iwd,
    Networkd,
}

async fn watch_supervisor(inner: Arc<ServiceInner>, conn: Connection, kind: WatchKind) {
    let mut backoff = Duration::from_secs(1);
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let started = Instant::now();
        let _ = watch_once(&inner, &conn, kind).await;
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() > Duration::from_secs(30) {
            backoff = Duration::from_secs(1);
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

async fn watch_once(
    inner: &Arc<ServiceInner>,
    conn: &Connection,
    kind: WatchKind,
) -> Result<(), String> {
    let (dest, iface_filter): (&str, Option<&str>) = match kind {
        WatchKind::Nm => ("org.freedesktop.NetworkManager", None),
        WatchKind::Iwd => ("net.connman.iwd", None),
        WatchKind::Networkd => (
            "org.freedesktop.network1",
            Some("org.freedesktop.DBus.Properties"),
        ),
    };
    // Owner check like Go's per-backend Watch.
    if !backend_has_owner(conn, dest).await {
        return Err(format!("{ERR_UNAVAILABLE}: {dest} has no owner"));
    }
    let mut builder = MatchRule::builder().msg_type(Type::Signal).sender(dest);
    if let Some(iface) = iface_filter {
        builder = builder.interface(iface);
    }
    let rule = builder.build().map_err(|e| e.to_string())?;
    let mut stream = MessageStream::for_match_rule(rule, conn, None)
        .await
        .map_err(|e| e.to_string())?;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if inner.shutdown.load(Ordering::SeqCst) { return Ok(()); }
            }
            message = stream.next() => {
                match message {
                    Some(Ok(msg)) => {
                        let member = msg.header().member().map(|m| m.as_str().to_string()).unwrap_or_default();
                        let iface = msg.header().interface().map(|i| i.as_str().to_string()).unwrap_or_default();
                        let typ = if kind == WatchKind::Nm && iface == "org.freedesktop.NetworkManager.Connection.Active" && member == "StateChanged" {
                            "connection-changed"
                        } else {
                            "device-changed"
                        };
                        let backend_name = match kind {
                            WatchKind::Nm => "networkmanager",
                            WatchKind::Iwd => "iwd",
                            WatchKind::Networkd => "systemd-networkd",
                        };
                        inner.emit(Event {
                            event_type: typ.to_string(),
                            backend: backend_name.to_string(),
                            ..Default::default()
                        });
                    }
                    _ => return Err("signal stream ended".to_string()),
                }
            }
        }
    }
}

async fn backend_has_owner(conn: &Connection, dest: &str) -> bool {
    use zbus::proxy::MethodFlags;
    let proxy = match zbus::Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .await
    {
        Ok(p) => p,
        Err(_) => return false,
    };
    let result: Result<Option<String>, zbus::Error> = proxy
        .call_with_flags("GetNameOwner", MethodFlags::NO_AUTO_START, &(dest,))
        .await;
    matches!(result, Ok(Some(owner)) if !owner.is_empty())
}

fn observer_watch_thread(inner: Arc<ServiceInner>) {
    let mut backoff = Duration::from_secs(1);
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        let started = Instant::now();
        let _ = observer_watch_once(&inner);
        if inner.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if started.elapsed() > Duration::from_secs(30) {
            backoff = Duration::from_secs(1);
        }
        sleep_while_shutdown(&inner.shutdown, backoff);
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
}

fn observer_watch_once(inner: &Arc<ServiceInner>) -> Result<(), String> {
    use std::os::fd::AsRawFd;
    let fd = observer::watch_socket()?;
    let raw = fd.as_raw_fd();
    loop {
        if inner.shutdown.load(Ordering::SeqCst) {
            return Ok(()); // fd dropped on return
        }
        let mut pfd = libc::pollfd {
            fd: raw,
            events: libc::POLLIN,
            revents: 0,
        };
        let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
        if rc <= 0 {
            continue;
        }
        let mut buf = vec![0u8; 65536];
        let n = unsafe { libc::recv(raw, buf.as_mut_ptr() as *mut libc::c_void, buf.len(), 0) };
        if n < 0 {
            return Err(crate::rfkill::go_errno(&std::io::Error::last_os_error()));
        }
        buf.truncate(n as usize);
        for (kind, name) in observer::parse_watch_messages(&buf) {
            let _ = kind;
            inner.emit(Event {
                event_type: "device-changed".to_string(),
                device: name,
                backend: "netlink".to_string(),
            });
        }
    }
}

pub(crate) fn map_dbus_error(err: &zbus::Error) -> String {
    match err {
        zbus::Error::MethodError(name, detail, _) => {
            let name = name.as_str();
            let detail = detail.clone().unwrap_or_default();
            if detail.is_empty() {
                format!("bluez: {name}")
            } else {
                format!("bluez: {name}: {detail}")
            }
        }
        zbus::Error::FDO(f) => format!("bluez: {f}"),
        _ => format!("bluez: {err}"),
    }
}

#[allow(dead_code)]
fn _unused(_: OwnedVariant) {}
