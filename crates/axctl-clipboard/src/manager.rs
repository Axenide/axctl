//! Wayland clipboard manager over ext-data-control (preferred) or
//! wlr-data-control, ported from Go `pkg/ipc/wayland/clipboard`.
//!
//! Go hand-rolls the wire protocol; here the generated
//! `wayland-protocols` bindings replace `wire.go` entirely. Behavior
//! (ownership marker, capture generations, limits) is preserved.

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use wayland_client::protocol::wl_callback::WlCallback;
use wayland_client::protocol::wl_display::WlDisplay;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    Event as ExtDeviceEvent, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{
    Event as ExtOfferEvent, ExtDataControlOfferV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{
    Event as ExtSourceEvent, ExtDataControlSourceV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_device_v1::{
    Event as WlrDeviceEvent, ZwlrDataControlDeviceV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1;
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_offer_v1::{
    Event as WlrOfferEvent, ZwlrDataControlOfferV1,
};
use wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_source_v1::{
    Event as WlrSourceEvent, ZwlrDataControlSourceV1,
};

pub const MAX_BYTES: usize = 16 << 20;
pub const MAX_FORMATS: usize = 16;
const MAX_MIME_BYTES: usize = 4096;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(3);
const RECEIVE_POLL_SLICE: Duration = Duration::from_millis(250);

const ERR_UNAVAILABLE: &str =
    "Wayland clipboard requires a seat and ext-data-control or wlr-data-control";
const ERR_PROTOCOL: &str = "invalid Wayland clipboard protocol message";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ext,
    Wlr,
}

#[derive(Clone)]
enum ManagerProxy {
    Ext(ExtDataControlManagerV1),
    Wlr(ZwlrDataControlManagerV1),
}

#[derive(Clone)]
enum DeviceProxy {
    Ext(ExtDataControlDeviceV1),
    Wlr(ZwlrDataControlDeviceV1),
}

#[derive(Clone)]
enum SourceProxy {
    Ext(ExtDataControlSourceV1),
    Wlr(ZwlrDataControlSourceV1),
}

#[derive(Clone)]
enum OfferProxy {
    Ext(ExtDataControlOfferV1),
    Wlr(ZwlrDataControlOfferV1),
}

impl SourceProxy {
    fn id(&self) -> u32 {
        match self {
            SourceProxy::Ext(p) => p.id().protocol_id(),
            SourceProxy::Wlr(p) => p.id().protocol_id(),
        }
    }
    fn add_mime(&self, mime: &str) {
        match self {
            SourceProxy::Ext(p) => p.offer(mime.to_string()),
            SourceProxy::Wlr(p) => p.offer(mime.to_string()),
        }
    }
    fn destroy(&self) {
        match self {
            SourceProxy::Ext(p) => p.destroy(),
            SourceProxy::Wlr(p) => p.destroy(),
        }
    }
}

impl OfferProxy {
    fn destroy(&self) {
        match self {
            OfferProxy::Ext(p) => p.destroy(),
            OfferProxy::Wlr(p) => p.destroy(),
        }
    }
    fn receive(&self, mime: &str, fd: BorrowedFd<'_>) {
        match self {
            OfferProxy::Ext(p) => p.receive(mime.to_string(), fd),
            OfferProxy::Wlr(p) => p.receive(mime.to_string(), fd),
        }
    }
}

struct Offer {
    proxy: OfferProxy,
    mimes: Vec<String>,
    overflow: bool,
    sensitive: bool,
    own: u32,
}

struct SourceEntry {
    proxy: SourceProxy,
    formats: HashMap<String, Vec<u8>>,
}

#[derive(Default)]
struct State {
    err: Option<String>,
    snapshot: Option<HashMap<String, Vec<u8>>>,
    offers: HashMap<u32, Offer>,
    sources: HashMap<u32, SourceEntry>,
    current_source: u32,
    active_offer: u32,
    generation: u64,
    outgoing: usize,
}

#[derive(Default)]
struct Wl {
    conn: Option<Connection>,
    qh: Option<QueueHandle<DispatchState>>,
    display: Option<WlDisplay>,
    registry: Option<WlRegistry>,
    manager: Option<ManagerProxy>,
    device: Option<DeviceProxy>,
    seat: Option<WlSeat>,
    seat_name: u32,
    setup_seats: Vec<u32>,
    setup_ext: Vec<u32>,
    setup_wlr: Vec<u32>,
}

pub(crate) struct Inner {
    state: Mutex<State>,
    wl: Mutex<Wl>,
    closed: AtomicBool,
    fatal: AtomicBool,
    marker: String,
    on_copy: Arc<dyn Fn(HashMap<String, Vec<u8>>) + Send + Sync>,
    capture_worker: Arc<CaptureWorker>,
}

struct CaptureJob {
    generation: u64,
    offer: OfferProxy,
    mimes: Vec<String>,
}

struct CaptureWorker {
    pending: Mutex<Option<CaptureJob>>,
    ready: Condvar,
    stop: AtomicBool,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl CaptureWorker {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            pending: Mutex::new(None),
            ready: Condvar::new(),
            stop: AtomicBool::new(false),
            handle: Mutex::new(None),
        })
    }

    fn submit(&self, job: CaptureJob) {
        *self.pending.lock().unwrap() = Some(job);
        self.ready.notify_one();
    }

    fn spawn(&self, inner: Arc<Inner>) {
        let handle = std::thread::spawn(move || capture_worker_loop(inner));
        *self.handle.lock().unwrap() = Some(handle);
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.ready.notify_all();
    }

    fn join(&self) {
        let handle = self.handle.lock().unwrap().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

pub(crate) struct DispatchState {
    inner: Arc<Inner>,
}

pub(crate) struct SyncData(pub std::sync::mpsc::Sender<()>);

delegate_noop!(DispatchState: ignore WlSeat);
delegate_noop!(DispatchState: ignore ExtDataControlManagerV1);
delegate_noop!(DispatchState: ignore ZwlrDataControlManagerV1);

impl Dispatch<WlRegistry, ()> for DispatchState {
    fn event(
        state: &mut Self,
        _registry: &WlRegistry,
        event: <WlRegistry as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use wayland_client::protocol::wl_registry::Event;
        let inner = &state.inner;
        let mut wl = inner.wl.lock().unwrap();
        match event {
            Event::Global {
                name, interface, ..
            } => {
                if inner.closed.load(Ordering::SeqCst) {
                    return;
                }
                // During setup we record candidates; after setup the
                // Go manager only tracks seat removal.
                if wl.device.is_none() && wl.seat_name == 0 {
                    match interface.as_str() {
                        "wl_seat" => wl.setup_seats.push(name),
                        "ext_data_control_manager_v1" => wl.setup_ext.push(name),
                        "zwlr_data_control_manager_v1" => wl.setup_wlr.push(name),
                        _ => {}
                    }
                }
            }
            Event::GlobalRemove { name } => {
                let _ = name;
                if wl.device.is_some() && name == wl.seat_name && wl.seat_name != 0 {
                    drop(wl);
                    inner.set_fatal(ERR_UNAVAILABLE.to_string());
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, SyncData> for DispatchState {
    fn event(
        _state: &mut Self,
        _proxy: &WlCallback,
        _event: <WlCallback as Proxy>::Event,
        data: &SyncData,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let _ = data.0.send(());
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        _proxy: &ExtDataControlDeviceV1,
        event: <ExtDataControlDeviceV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ExtDeviceEvent::DataOffer { id } => {
                state.inner.on_data_offer(OfferProxy::Ext(id));
            }
            ExtDeviceEvent::Selection { id } => {
                state.inner.on_selection(id.map(|p| OfferProxy::Ext(p)));
            }
            ExtDeviceEvent::Finished => state.inner.set_fatal(ERR_UNAVAILABLE.to_string()),
            _ => {}
        }
    }

    fn event_created_child(
        opcode: u16,
        qh: &QueueHandle<Self>,
    ) -> Arc<dyn wayland_client::backend::ObjectData> {
        match opcode {
            0 => qh.make_data::<ExtDataControlOfferV1, _>(()),
            _ => panic!("unexpected ext device child opcode {opcode}"),
        }
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrDataControlDeviceV1,
        event: <ZwlrDataControlDeviceV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            WlrDeviceEvent::DataOffer { id } => {
                state.inner.on_data_offer(OfferProxy::Wlr(id));
            }
            WlrDeviceEvent::Selection { id } => {
                state.inner.on_selection(id.map(|p| OfferProxy::Wlr(p)));
            }
            WlrDeviceEvent::Finished => state.inner.set_fatal(ERR_UNAVAILABLE.to_string()),
            _ => {}
        }
    }

    fn event_created_child(
        opcode: u16,
        qh: &QueueHandle<Self>,
    ) -> Arc<dyn wayland_client::backend::ObjectData> {
        match opcode {
            0 => qh.make_data::<ZwlrDataControlOfferV1, _>(()),
            _ => panic!("unexpected wlr device child opcode {opcode}"),
        }
    }
}

impl Dispatch<ExtDataControlOfferV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlOfferV1,
        event: <ExtDataControlOfferV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ExtOfferEvent::Offer { mime_type } = event {
            state
                .inner
                .on_offer_mime(proxy.id().protocol_id(), &mime_type);
        }
        let _ = event;
    }
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlOfferV1,
        event: <ZwlrDataControlOfferV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let WlrOfferEvent::Offer { mime_type } = event {
            state
                .inner
                .on_offer_mime(proxy.id().protocol_id(), &mime_type);
        }
        let _ = event;
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        proxy: &ExtDataControlSourceV1,
        event: <ExtDataControlSourceV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ExtSourceEvent::Send { mime_type, fd } => {
                state
                    .inner
                    .on_source_send(proxy.id().protocol_id(), &mime_type, fd);
            }
            ExtSourceEvent::Cancelled => {
                state.inner.on_source_cancelled(proxy.id().protocol_id());
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for DispatchState {
    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlSourceV1,
        event: <ZwlrDataControlSourceV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            WlrSourceEvent::Send { mime_type, fd } => {
                state
                    .inner
                    .on_source_send(proxy.id().protocol_id(), &mime_type, fd);
            }
            WlrSourceEvent::Cancelled => {
                state.inner.on_source_cancelled(proxy.id().protocol_id());
            }
            _ => {}
        }
    }
}

impl Inner {
    fn set_fatal(&self, err: String) {
        {
            let mut state = self.state.lock().unwrap();
            if state.err.is_none() {
                state.err = Some(err);
            }
            state.snapshot = None;
            state.generation = state.generation.wrapping_add(1);
        }
        self.fatal.store(true, Ordering::SeqCst);
    }

    fn on_data_offer(&self, proxy: OfferProxy) {
        let id = match &proxy {
            OfferProxy::Ext(p) => p.id().protocol_id(),
            OfferProxy::Wlr(p) => p.id().protocol_id(),
        };
        let mut state = self.state.lock().unwrap();
        state.offers.insert(
            id,
            Offer {
                proxy,
                mimes: Vec::new(),
                overflow: false,
                sensitive: false,
                own: 0,
            },
        );
    }

    fn on_offer_mime(&self, offer_id: u32, mime: &str) {
        let mut state = self.state.lock().unwrap();
        let Some(offer) = state.offers.get_mut(&offer_id) else {
            return;
        };
        if is_sensitive_mime(mime) {
            offer.sensitive = true;
        } else if let Some(suffix) = mime.strip_prefix(&self.marker) {
            if let Ok(id) = suffix.parse::<u32>() {
                offer.own = id;
            }
        } else if !valid_mime(mime) {
            offer.overflow = true;
        } else if !offer.mimes.iter().any(|m| m == mime) {
            if offer.mimes.len() == MAX_FORMATS {
                offer.overflow = true;
            } else {
                offer.mimes.push(mime.to_string());
            }
        }
    }

    fn on_selection(self: &Arc<Self>, offer: Option<OfferProxy>) {
        let (generation, capture) = {
            let mut state = self.state.lock().unwrap();
            // Destroy the previous offer.
            let previous = state.active_offer;
            if previous != 0 {
                if let Some(old) = state.offers.remove(&previous) {
                    old.proxy.destroy();
                }
            }
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;

            let Some(offer_proxy) = offer else {
                state.active_offer = 0;
                state.snapshot = None;
                state.current_source = 0;
                return;
            };
            let id = match &offer_proxy {
                OfferProxy::Ext(p) => p.id().protocol_id(),
                OfferProxy::Wlr(p) => p.id().protocol_id(),
            };
            state.active_offer = id;
            if !state.offers.contains_key(&id) {
                // The offer proxy may exist without a prior DataOffer
                // registration in race cases; register it now.
                state.offers.insert(
                    id,
                    Offer {
                        proxy: offer_proxy,
                        mimes: Vec::new(),
                        overflow: false,
                        sensitive: false,
                        own: 0,
                    },
                );
            }
            let (own, overflow, sensitive, mimes) = {
                let o = state.offers.get(&id).unwrap();
                (o.own, o.overflow, o.sensitive, o.mimes.clone())
            };
            if own != 0 {
                if let Some(src) = state.sources.get(&own) {
                    state.snapshot = Some(src.formats.clone());
                    state.current_source = own;
                }
                return;
            }
            state.snapshot = None;
            state.current_source = 0;
            if !overflow && !sensitive && !mimes.is_empty() {
                let offer = state.offers.get(&id).unwrap().proxy.clone();
                (generation, Some((offer, mimes)))
            } else {
                (generation, None)
            }
        };
        if let Some((offer, mimes)) = capture {
            self.capture_worker.submit(CaptureJob {
                generation,
                offer,
                mimes,
            });
        }
    }

    fn on_source_send(self: &Arc<Self>, source_id: u32, mime: &str, fd: OwnedFd) {
        let payload = {
            let mut state = self.state.lock().unwrap();
            let payload = state
                .sources
                .get(&source_id)
                .and_then(|s| s.formats.get(mime).cloned());
            match payload {
                Some(bytes) if state.outgoing < MAX_FORMATS => {
                    state.outgoing += 1;
                    Some(bytes)
                }
                _ => None,
            }
        };
        match payload {
            Some(bytes) => {
                let inner = self.clone();
                std::thread::spawn(move || {
                    serve_fd(fd, &bytes);
                    let mut state = inner.state.lock().unwrap();
                    state.outgoing = state.outgoing.saturating_sub(1);
                });
            }
            None => {
                // Drop closes the fd.
            }
        }
    }

    fn on_source_cancelled(&self, source_id: u32) {
        let removed = {
            let mut state = self.state.lock().unwrap();
            let removed = state.sources.remove(&source_id);
            if state.current_source == source_id {
                state.snapshot = None;
                state.current_source = 0;
            }
            removed
        };
        if let Some(entry) = removed {
            entry.proxy.destroy();
        }
    }

    fn capture(&self, job: CaptureJob) {
        let CaptureJob {
            generation,
            offer,
            mimes,
        } = job;
        let deadline = Instant::now() + TRANSFER_TIMEOUT;
        let mut formats: HashMap<String, Vec<u8>> = HashMap::new();
        let mut budget = MAX_BYTES;
        for mime in &mimes {
            match self.receive(generation, &offer, mime, budget, deadline) {
                Ok(payload) => {
                    budget -= payload.len();
                    formats.insert(mime.clone(), payload);
                }
                Err(_) => return,
            }
        }
        if !self.sync_capture(generation, deadline) {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            if state.generation != generation || state.err.is_some() {
                return;
            }
            if self.publish_locked(&mut state, &formats).is_err() {
                return;
            }
        }
        (self.on_copy)(formats);
    }

    fn sync_capture(&self, generation: u64, deadline: Instant) -> bool {
        {
            let state = self.state.lock().unwrap();
            if state.generation != generation || state.err.is_some() {
                return false;
            }
        }
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (display, qh, conn) = {
            let wl = self.wl.lock().unwrap();
            (wl.display.clone(), wl.qh.clone(), wl.conn.clone())
        };
        let (Some(display), Some(qh)) = (display, qh) else {
            return false;
        };
        let _callback = display.sync(&qh, SyncData(tx));
        if let Some(conn) = &conn {
            let _ = conn.flush();
        }
        loop {
            {
                let state = self.state.lock().unwrap();
                if state.generation != generation || state.err.is_some() {
                    return false;
                }
            }
            if self.capture_worker.stop.load(Ordering::SeqCst) {
                return false;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let slice = remaining.min(RECEIVE_POLL_SLICE);
            match rx.recv_timeout(slice) {
                Ok(()) => return true,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    fn receive(
        &self,
        generation: u64,
        offer: &OfferProxy,
        mime: &str,
        budget: usize,
        deadline: Instant,
    ) -> Result<Vec<u8>, String> {
        {
            let state = self.state.lock().unwrap();
            if state.generation != generation {
                return Err("cancelled".to_string());
            }
        }
        let mut fds = [0i32; 2];
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let read_owned = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        let read_fd = read_owned.as_raw_fd();
        let write_owned = unsafe { OwnedFd::from_raw_fd(fds[1]) };
        if self.state.lock().unwrap().generation != generation
            || self.capture_worker.stop.load(Ordering::SeqCst)
        {
            return Err("cancelled".to_string());
        }
        offer.receive(mime, write_owned.as_fd());
        if let Some(conn) = self.wl.lock().unwrap().conn.clone() {
            let _ = conn.flush();
        }
        drop(write_owned);

        let mut data: Vec<u8> = Vec::new();
        loop {
            if self.state.lock().unwrap().generation != generation
                || self.capture_worker.stop.load(Ordering::SeqCst)
            {
                return Err("cancelled".to_string());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("timed out".to_string());
            }
            let slice = remaining.min(RECEIVE_POLL_SLICE);
            let mut pfd = libc::pollfd {
                fd: read_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let timeout_ms = slice.as_millis().min(i32::MAX as u128) as i32;
            let prc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
            if prc < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.to_string());
            }
            if prc == 0 {
                continue;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP) != 0 && pfd.revents & libc::POLLIN == 0
            {
                break;
            }
            let mut buf = [0u8; 8192];
            let n =
                unsafe { libc::read(read_fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted
                    || e.kind() == std::io::ErrorKind::WouldBlock
                {
                    continue;
                }
                return Err(e.to_string());
            }
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
            if data.len() > budget {
                return Err(ERR_PROTOCOL.to_string());
            }
        }
        Ok(data)
    }

    fn publish_locked(
        &self,
        state: &mut State,
        formats: &HashMap<String, Vec<u8>>,
    ) -> Result<(), String> {
        let (device, manager, qh) = {
            let wl = self.wl.lock().unwrap();
            (wl.device.clone(), wl.manager.clone(), wl.qh.clone())
        };
        let (Some(device), Some(qh)) = (device, qh) else {
            return Err(ERR_UNAVAILABLE.to_string());
        };
        if formats.is_empty() {
            set_selection(&device, None);
            state.snapshot = None;
            state.current_source = 0;
            return Ok(());
        }
        let Some(manager) = manager else {
            return Err(ERR_UNAVAILABLE.to_string());
        };
        let source = create_source(&manager, &qh);
        let id = source.id();
        let mut mimes: Vec<&String> = formats.keys().collect();
        mimes.sort();
        for mime in mimes {
            source.add_mime(mime);
        }
        source.add_mime(&format!("{}{}", self.marker, id));
        set_selection(&device, Some(&source));
        if let Some(conn) = self.wl.lock().unwrap().conn.clone() {
            let _ = conn.flush();
        }
        state.sources.insert(
            id,
            SourceEntry {
                proxy: source,
                formats: formats.clone(),
            },
        );
        state.snapshot = Some(formats.clone());
        state.current_source = id;
        Ok(())
    }
}

fn create_source(manager: &ManagerProxy, qh: &QueueHandle<DispatchState>) -> SourceProxy {
    match manager {
        ManagerProxy::Ext(m) => SourceProxy::Ext(m.create_data_source(qh, ())),
        ManagerProxy::Wlr(m) => SourceProxy::Wlr(m.create_data_source(qh, ())),
    }
}

fn set_selection(device: &DeviceProxy, source: Option<&SourceProxy>) {
    match (device, source) {
        (DeviceProxy::Ext(d), Some(SourceProxy::Ext(s))) => d.set_selection(Some(s)),
        (DeviceProxy::Ext(d), None) => d.set_selection(None),
        (DeviceProxy::Wlr(d), Some(SourceProxy::Wlr(s))) => d.set_selection(Some(s)),
        (DeviceProxy::Wlr(d), None) => d.set_selection(None),
        _ => {}
    }
}

fn serve_fd(fd: OwnedFd, payload: &[u8]) {
    // Non-blocking writes with a 3s overall deadline, like Go's serve.
    let deadline = Instant::now() + TRANSFER_TIMEOUT;
    let raw = fd.as_raw_fd();
    let flags = unsafe { libc::fcntl(raw, libc::F_GETFL) };
    if flags < 0 {
        return;
    }
    if unsafe { libc::fcntl(raw, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return;
    }
    let mut offset = 0usize;
    while offset < payload.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let mut pfd = libc::pollfd {
            fd: raw,
            events: libc::POLLOUT,
            revents: 0,
        };
        let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
        let prc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if prc <= 0 {
            if prc < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            break;
        }
        let n = unsafe {
            libc::write(
                raw,
                payload[offset..].as_ptr() as *const libc::c_void,
                payload.len() - offset,
            )
        };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted
                || e.kind() == std::io::ErrorKind::WouldBlock
            {
                continue;
            }
            break;
        }
        offset += n as usize;
    }
    // fd closed on drop.
}

pub fn is_sensitive_mime(mime: &str) -> bool {
    mime.eq_ignore_ascii_case("x-kde-passwordManagerHint")
        || mime.eq_ignore_ascii_case("application/x-kde-passwordManagerHint")
}

pub fn valid_mime(mime: &str) -> bool {
    !mime.is_empty() && mime.len() <= MAX_MIME_BYTES && !mime.contains('\0')
}

/// Wayland clipboard manager handle.
pub struct Manager {
    inner: Arc<Inner>,
    capture_worker: Arc<CaptureWorker>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Manager {
    pub fn open(
        on_copy: Arc<dyn Fn(HashMap<String, Vec<u8>>) + Send + Sync>,
    ) -> Result<Self, String> {
        check_display_env()?;
        let conn =
            Connection::connect_to_env().map_err(|e| format!("wayland connect failed: {e}"))?;
        let mut queue = conn.new_event_queue::<DispatchState>();
        let qh = queue.handle();
        let display = conn.display();

        let token = crate::random_bytes::<16>()?;
        let marker = format!("application/x-axctl-clipboard-{}-", hex::encode(&token));

        let inner = Arc::new(Inner {
            state: Mutex::new(State::default()),
            wl: Mutex::new(Wl::default()),
            closed: AtomicBool::new(false),
            fatal: AtomicBool::new(false),
            marker,
            on_copy,
            capture_worker: CaptureWorker::new(),
        });
        {
            let mut inner_state = inner.state.lock().unwrap();
            let _ = &mut inner_state;
        }
        {
            let mut wl = inner.wl.lock().unwrap();
            wl.conn = Some(conn.clone());
            wl.qh = Some(qh.clone());
            wl.display = Some(display.clone());
            wl.registry = Some(display.get_registry(&qh, ()));
        }
        let mut dispatch_state = DispatchState {
            inner: inner.clone(),
        };
        queue
            .roundtrip(&mut dispatch_state)
            .map_err(|e| e.to_string())?;

        let (seat_name, ext_name, wlr_name) = {
            let wl = inner.wl.lock().unwrap();
            (
                wl.setup_seats.first().copied(),
                wl.setup_ext.first().copied(),
                wl.setup_wlr.first().copied(),
            )
        };
        let (Some(seat_name), manager_name, kind) = (
            seat_name,
            ext_name.or(wlr_name),
            if ext_name.is_some() {
                Kind::Ext
            } else {
                Kind::Wlr
            },
        ) else {
            return Err(ERR_UNAVAILABLE.to_string());
        };
        let Some(manager_name) = manager_name else {
            return Err(ERR_UNAVAILABLE.to_string());
        };

        // Bind seat and manager, then create the data device.
        let (seat, manager_proxy, device) = {
            let wl = inner.wl.lock().unwrap();
            let registry = wl.registry.as_ref().unwrap();
            let seat: WlSeat = registry.bind(seat_name, 1, &qh, ());
            let (manager, device) = match kind {
                Kind::Ext => {
                    let m: ExtDataControlManagerV1 = registry.bind(manager_name, 1, &qh, ());
                    let d = m.get_data_device(&seat, &qh, ());
                    (ManagerProxy::Ext(m), DeviceProxy::Ext(d))
                }
                Kind::Wlr => {
                    let m: ZwlrDataControlManagerV1 = registry.bind(manager_name, 1, &qh, ());
                    let d = m.get_data_device(&seat, &qh, ());
                    (ManagerProxy::Wlr(m), DeviceProxy::Wlr(d))
                }
            };
            (seat, manager, device)
        };
        {
            let mut wl = inner.wl.lock().unwrap();
            wl.seat = Some(seat);
            wl.seat_name = seat_name;
            wl.manager = Some(manager_proxy);
            wl.device = Some(device);
        }
        // Kind is immutable after setup; store through a fresh Inner
        // field write is impossible (not Mutex), so kind was fixed to
        // Ext default and is corrected via the chosen proxies above.
        let _ = kind;

        inner.capture_worker.spawn(inner.clone());
        let capture_worker = inner.capture_worker.clone();
        let thread_inner = inner.clone();
        let handle = std::thread::spawn(move || dispatch_loop(thread_inner, queue));
        Ok(Self {
            inner,
            capture_worker,
            thread: Mutex::new(Some(handle)),
        })
    }

    pub fn snapshot(&self) -> HashMap<String, Vec<u8>> {
        let state = self.inner.state.lock().unwrap();
        state.snapshot.clone().unwrap_or_default()
    }

    pub fn types(&self) -> Vec<String> {
        let state = self.inner.state.lock().unwrap();
        let mut types: Vec<String> = state
            .snapshot
            .as_ref()
            .map(|s| s.keys().cloned().collect())
            .unwrap_or_default();
        types.sort();
        types
    }

    pub fn err(&self) -> Option<String> {
        self.inner.state.lock().unwrap().err.clone()
    }

    pub fn copy(&self, formats: &HashMap<String, Vec<u8>>) -> Result<(), String> {
        if formats.len() > MAX_FORMATS {
            return Err(format!("clipboard supports at most {MAX_FORMATS} formats"));
        }
        let mut total = 0usize;
        for (mime, data) in formats {
            if is_sensitive_mime(mime) {
                return Err("clipboard format marks the selection as sensitive".to_string());
            }
            if !valid_mime(mime) || mime.starts_with(&self.inner.marker) {
                return Err("invalid clipboard format".to_string());
            }
            if data.len() > MAX_BYTES - total {
                return Err(format!("clipboard payload exceeds {MAX_BYTES} bytes"));
            }
            total += data.len();
        }
        let formats = formats.clone();
        let mut state = self.inner.state.lock().unwrap();
        if self.inner.closed.load(Ordering::SeqCst) || state.err.is_some() {
            return Err(state
                .err
                .clone()
                .unwrap_or_else(|| "use of closed network connection".to_string()));
        }
        state.generation = state.generation.wrapping_add(1);
        self.inner.publish_locked(&mut state, &formats)
    }

    pub fn close(&self) -> Result<(), String> {
        self.shutdown();
        Ok(())
    }

    fn shutdown(&self) {
        self.capture_worker.request_stop();
        self.inner.closed.store(true, Ordering::SeqCst);
        let dispatch_handle = self.thread.lock().unwrap().take();
        if let Some(handle) = dispatch_handle {
            let _ = handle.join();
        }
        self.capture_worker.join();
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn check_display_env() -> Result<(), String> {
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let display = if display.is_empty() {
        "wayland-0".to_string()
    } else {
        display
    };
    if !display.starts_with('/') {
        let dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        if dir.is_empty() {
            return Err("XDG_RUNTIME_DIR is not set".to_string());
        }
    }
    Ok(())
}

fn capture_worker_loop(inner: Arc<Inner>) {
    let worker = inner.capture_worker.clone();
    loop {
        let job = {
            let mut pending = worker.pending.lock().unwrap();
            loop {
                if worker.stop.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(job) = pending.take() {
                    break job;
                }
                pending = worker.ready.wait(pending).unwrap();
            }
        };
        if worker.stop.load(Ordering::SeqCst) {
            return;
        }
        inner.capture(job);
    }
}

fn dispatch_loop(inner: Arc<Inner>, mut queue: EventQueue<DispatchState>) {
    let mut state = DispatchState {
        inner: inner.clone(),
    };
    loop {
        if inner.closed.load(Ordering::SeqCst) || inner.fatal.load(Ordering::SeqCst) {
            return;
        }
        match dispatch_once(&mut queue, &mut state) {
            Ok(_) => {}
            Err(e) => {
                inner.set_fatal(e);
                return;
            }
        }
    }
}

fn dispatch_once(
    queue: &mut EventQueue<DispatchState>,
    state: &mut DispatchState,
) -> Result<usize, String> {
    use std::os::fd::AsFd;
    let _ = queue.dispatch_pending(state).map_err(|e| e.to_string())?;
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
