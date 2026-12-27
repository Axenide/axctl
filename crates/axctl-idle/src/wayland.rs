//! Wayland connection setup, registry binding, event dispatch and the
//! reconnecting dispatch loop. Ported from Go `wayland.go`/`monitors.go`
//! event handling.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_display::WlDisplay;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{
    Event as NotifEvent, ExtIdleNotificationV1,
};
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{
    Event as LayerEvent, ZwlrLayerSurfaceV1,
};

use crate::Inner;

#[derive(Default, Debug)]
pub(crate) struct WlGlobals {
    pub conn: Option<Connection>,
    pub qh: Option<QueueHandle<DispatchState>>,
    pub display: Option<WlDisplay>,
    pub compositor: Option<WlCompositor>,
    pub seat: Option<WlSeat>,
    pub shm: Option<WlShm>,
    pub notifier: Option<ExtIdleNotifierV1>,
    pub inhibitor_mgr: Option<ZwpIdleInhibitManagerV1>,
    pub layer_shell: Option<ZwlrLayerShellV1>,
    pub registry: Option<WlRegistry>,
}

pub(crate) struct DispatchState {
    pub inner: Arc<Inner>,
}

/// User-data attached to `ext_idle_notification_v1` objects.
pub(crate) enum NotifData {
    Monitor {
        inner: Arc<Inner>,
        id: u32,
    },
    Wait {
        tx: std::sync::mpsc::Sender<()>,
    },
    WaitResume {
        has_idled: Arc<AtomicBool>,
        tx: std::sync::mpsc::Sender<()>,
    },
    Probe {
        flag: Arc<AtomicBool>,
    },
}

/// User-data attached to layer surfaces created for inhibitors.
pub(crate) struct LayerData {
    pub surface: WlSurface,
    pub buffer: Arc<Mutex<Option<WlBuffer>>>,
    pub mapped_tx: std::sync::mpsc::Sender<()>,
    pub fired: Arc<AtomicBool>,
}

pub(crate) struct SyncData(pub std::sync::mpsc::Sender<()>);

delegate_noop!(DispatchState: ignore WlCompositor);
delegate_noop!(DispatchState: ignore WlSeat);
delegate_noop!(DispatchState: ignore WlShm);
delegate_noop!(DispatchState: ignore WlSurface);
delegate_noop!(DispatchState: ignore WlBuffer);
delegate_noop!(DispatchState: ignore wayland_client::protocol::wl_shm_pool::WlShmPool);
delegate_noop!(DispatchState: ignore wayland_client::protocol::wl_region::WlRegion);
delegate_noop!(DispatchState: ignore ExtIdleNotifierV1);
delegate_noop!(DispatchState: ignore ZwpIdleInhibitManagerV1);
delegate_noop!(DispatchState: ignore wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1);
delegate_noop!(DispatchState: ignore ZwlrLayerShellV1);

impl Dispatch<WlRegistry, ()> for DispatchState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: <WlRegistry as wayland_client::Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_registry::Event;
        let Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        let inner = state.inner.clone();
        let mut wl = inner.wl.lock().unwrap();
        match interface.as_str() {
            "wl_compositor" => {
                wl.compositor = Some(registry.bind::<WlCompositor, _, _>(name, 1, qh, ()));
            }
            "wl_seat" => {
                wl.seat = Some(registry.bind::<WlSeat, _, _>(name, 1, qh, ()));
            }
            "wl_shm" => {
                wl.shm = Some(registry.bind::<WlShm, _, _>(name, 1, qh, ()));
            }
            "ext_idle_notifier_v1" => {
                let ver = version.min(2);
                wl.notifier = Some(registry.bind::<ExtIdleNotifierV1, _, _>(name, ver, qh, ()));
            }
            "zwp_idle_inhibit_manager_v1" => {
                wl.inhibitor_mgr =
                    Some(registry.bind::<ZwpIdleInhibitManagerV1, _, _>(name, 1, qh, ()));
            }
            "zwlr_layer_shell_v1" => {
                let ver = version.min(4);
                wl.layer_shell = Some(registry.bind::<ZwlrLayerShellV1, _, _>(name, ver, qh, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtIdleNotificationV1, NotifData> for DispatchState {
    fn event(
        _state: &mut Self,
        _proxy: &ExtIdleNotificationV1,
        event: <ExtIdleNotificationV1 as wayland_client::Proxy>::Event,
        data: &NotifData,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            NotifEvent::Idled => match data {
                NotifData::Monitor { inner, id } => inner.set_monitor_idle(*id, true),
                NotifData::Wait { tx } => {
                    let _ = tx.send(());
                }
                NotifData::WaitResume { has_idled, .. } => {
                    has_idled.store(true, Ordering::SeqCst);
                }
                NotifData::Probe { flag } => {
                    flag.store(true, Ordering::SeqCst);
                }
            },
            NotifEvent::Resumed => match data {
                NotifData::Monitor { inner, id } => inner.set_monitor_idle(*id, false),
                NotifData::WaitResume { has_idled, tx } => {
                    if has_idled.load(Ordering::SeqCst) {
                        let _ = tx.send(());
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, LayerData> for DispatchState {
    fn event(
        _state: &mut Self,
        proxy: &ZwlrLayerSurfaceV1,
        event: <ZwlrLayerSurfaceV1 as wayland_client::Proxy>::Event,
        data: &LayerData,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let LayerEvent::Configure { serial, .. } = event {
            if data.fired.swap(true, Ordering::SeqCst) {
                return;
            }
            proxy.ack_configure(serial);
            if let Some(buffer) = data.buffer.lock().unwrap().as_ref() {
                data.surface.attach(Some(buffer), 0, 0);
            }
            data.surface.commit();
            let _ = data.mapped_tx.send(());
        }
    }
}

impl Dispatch<WlCallback, SyncData> for DispatchState {
    fn event(
        _state: &mut Self,
        _proxy: &WlCallback,
        _event: <WlCallback as wayland_client::Proxy>::Event,
        data: &SyncData,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let _ = data.0.send(());
    }
}

/// Connects to the compositor and binds globals, mirroring Go's
/// `connectWayland` (registry + sync roundtrip).
pub(crate) fn connect(inner: Arc<Inner>) -> Result<EventQueue<DispatchState>, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let display = conn.display();
    {
        let mut wl = inner.wl.lock().unwrap();
        wl.conn = Some(conn.clone());
        wl.qh = Some(qh.clone());
        wl.display = Some(display.clone());
        // Kept in WlGlobals for the connection lifetime: dropping the
        // last proxy clone destroys the object in the sys backend.
        wl.registry = Some(display.get_registry(&qh, ()));
    }
    let mut state = DispatchState {
        inner: inner.clone(),
    };
    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
    Ok(queue)
}

/// Dispatch loop with reconnect and exponential backoff (cap 30s),
/// mirroring Go's `dispatchLoop`/`tryReconnectWithBackoff`.
pub(crate) fn dispatch_loop(inner: Arc<Inner>, mut queue: EventQueue<DispatchState>) {
    let mut state = DispatchState {
        inner: inner.clone(),
    };
    let mut backoff = Duration::from_millis(500);
    loop {
        if inner.closed.load(Ordering::SeqCst) {
            return;
        }
        match dispatch_once(&mut queue, &mut state) {
            Ok(_) => {}
            Err(_) => {
                inner.invalidate_stale_proxies();
                drop(queue);
                // Reconnect with exponential backoff.
                loop {
                    if inner.closed.load(Ordering::SeqCst) {
                        return;
                    }
                    match connect(inner.clone()) {
                        Ok(new_queue) => {
                            queue = new_queue;
                            backoff = Duration::from_millis(500);
                            break;
                        }
                        Err(_) => {
                            std::thread::sleep(backoff);
                            backoff = (backoff * 2).min(Duration::from_secs(30));
                        }
                    }
                }
            }
        }
    }
}

fn dispatch_once(
    queue: &mut EventQueue<DispatchState>,
    state: &mut DispatchState,
) -> Result<usize, String> {
    use std::os::fd::{AsFd, AsRawFd};
    let _ = queue.dispatch_pending(state).map_err(|e| e.to_string())?;
    // Flush requests queued by API threads; with the sys backend they
    // otherwise sit in the C client buffer until the next dispatch.
    queue.flush().map_err(|e| e.to_string())?;
    let Some(read_guard) = queue.prepare_read() else {
        return queue.dispatch_pending(state).map_err(|e| e.to_string());
    };
    let mut pfd = libc::pollfd {
        fd: queue.as_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let rc = unsafe { libc::poll(&mut pfd, 1, 200) };
    if rc > 0 && pfd.revents & libc::POLLIN != 0 {
        read_guard.read().map_err(|e| e.to_string())?;
        queue.dispatch_pending(state).map_err(|e| e.to_string())
    } else {
        drop(read_guard);
        Ok(0)
    }
}

pub(crate) fn create_notification(
    inner: &Arc<Inner>,
    timeout_ms: u32,
    respect_inhibitors: bool,
    data: NotifData,
) -> Result<ExtIdleNotificationV1, String> {
    let wl = inner.wl.lock().unwrap();
    let (Some(notifier), Some(seat), Some(qh)) = (&wl.notifier, &wl.seat, &wl.qh) else {
        return Err("idle_notify not supported by compositor".to_string());
    };
    if respect_inhibitors {
        Ok(notifier.get_idle_notification(timeout_ms, seat, qh, data))
    } else {
        Ok(notifier.get_input_idle_notification(timeout_ms, seat, qh, data))
    }
}

/// Sends `wl_display.sync` and waits for its callback (2s budget is the
/// caller's). Mirrors the Go sync waits in `isIdleInternal`.
pub(crate) fn sync_wait(inner: &Arc<Inner>, timeout: Duration) -> Result<(), String> {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let (display, qh) = {
        let wl = inner.wl.lock().unwrap();
        let (Some(display), Some(qh)) = (&wl.display, &wl.qh) else {
            return Err("timeout waiting for idle sync callback".to_string());
        };
        (display.clone(), qh.clone())
    };
    // Keep the callback proxy alive until the Done event arrives: with
    // the sys backend, dropping the last proxy clone destroys the
    // object and the event is lost.
    let _callback = display.sync(&qh, SyncData(tx));
    let conn = inner.wl.lock().unwrap().conn.clone();
    if let Some(conn) = conn {
        let _ = conn.flush();
    }
    rx.recv_timeout(timeout)
        .map(|_| ())
        .map_err(|_| "timeout waiting for idle sync callback".to_string())
}
