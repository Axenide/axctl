//! Wayland idle management context: idle monitors and inhibitors over
//! `ext_idle_notify_v1` / `zwp_idle_inhibit_manager_v1`, plus the
//! systemd-inhibit system inhibitor and the app/media inhibitor checks.
//! Ported from Go `pkg/idle`.

pub mod checks;
pub mod surface;
pub mod wayland;

use std::collections::HashMap;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::ExtIdleNotificationV1;
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;

use wayland::WlGlobals;

const MAX_IDLE_MONITORS: usize = 1024;
const MAX_IDLE_INHIBITORS: usize = 1024;
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Serialize)]
pub struct IdleMonitorState {
    pub id: u32,
    pub enabled: bool,
    #[serde(rename = "timeout_ms")]
    pub timeout_ms: u32,
    #[serde(rename = "respect_inhibitors")]
    pub respect_inhibitors: bool,
    #[serde(rename = "is_idle")]
    pub is_idle: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IdleInhibitorState {
    pub id: u32,
    pub enabled: bool,
}

#[derive(Debug)]
pub(crate) struct Monitor {
    pub id: u32,
    pub timeout_ms: u32,
    pub respect_inhibitors: bool,
    pub enabled: bool,
    pub is_idle: bool,
    pub deleted: bool,
    pub notification: Option<ExtIdleNotificationV1>,
}

#[derive(Debug)]
#[allow(dead_code)]
pub(crate) struct Inhibitor {
    pub id: u32,
    pub enabled: bool,
    pub deleted: bool,
    pub pending: bool,
    pub generation: u64,
    pub inhibitor: Option<ZwpIdleInhibitorV1>,
    pub surface: Option<WlSurface>,
    pub layer_surf: Option<ZwlrLayerSurfaceV1>,
    pub buffer: Option<WlBuffer>,
    pub pool: Option<WlShmPool>,
    pub region: Option<WlRegion>,
}

pub(crate) struct SystemInhibitor {
    enabled: bool,
    child: Option<Child>,
}

impl Default for SystemInhibitor {
    fn default() -> Self {
        Self {
            enabled: false,
            child: None,
        }
    }
}

pub(crate) type IdleMonitorCallback = Arc<dyn Fn(u32, bool) + Send + Sync>;

#[derive(Default)]
pub(crate) struct State {
    pub legacy_inhibitor_id: u32,
    pub next_monitor_id: u32,
    pub monitors: HashMap<u32, Monitor>,
    pub next_inhibitor_id: u32,
    pub inhibitors: HashMap<u32, Inhibitor>,
    pub system_inhibitor: SystemInhibitor,
    pub on_idle_monitor_changed: Option<IdleMonitorCallback>,
}

pub(crate) struct Inner {
    pub state: Mutex<State>,
    pub wl: Mutex<WlGlobals>,
    pub closed: AtomicBool,
}

impl Inner {
    fn set_monitor_idle(&self, id: u32, is_idle: bool) {
        let callback = {
            let mut state = self.state.lock().unwrap();
            let Some(mon) = state.monitors.get_mut(&id) else {
                return;
            };
            if mon.deleted || mon.is_idle == is_idle {
                return;
            }
            mon.is_idle = is_idle;
            state.on_idle_monitor_changed.clone()
        };
        if let Some(callback) = callback {
            callback(id, is_idle);
        }
    }

    fn invalidate_stale_proxies(&self) {
        *self.wl.lock().unwrap() = WlGlobals::default();
        let mut state = self.state.lock().unwrap();
        for mon in state.monitors.values_mut() {
            mon.notification = None;
        }
        for inh in state.inhibitors.values_mut() {
            inh.inhibitor = None;
            inh.surface = None;
            inh.layer_surf = None;
            inh.buffer = None;
            inh.pool = None;
            inh.region = None;
        }
    }
}

/// Idle manager port. Constructing connects to the Wayland compositor
/// and spawns the dispatch thread; on compositor restart it reconnects
/// with exponential backoff, mirroring the Go implementation.
pub struct IdleManager {
    inner: Arc<Inner>,
}

impl IdleManager {
    pub fn new() -> Result<Self, String> {
        let inner = Arc::new(Inner {
            state: Mutex::new(State::default()),
            wl: Mutex::new(WlGlobals::default()),
            closed: AtomicBool::new(false),
        });
        let queue = wayland::connect(inner.clone())?;
        let thread_inner = inner.clone();
        std::thread::spawn(move || wayland::dispatch_loop(thread_inner, queue));
        Ok(Self { inner })
    }

    pub fn close(&self) -> Result<(), String> {
        self.inner.closed.store(true, Ordering::SeqCst);
        let child = {
            let mut state = self.inner.state.lock().unwrap();
            state.system_inhibitor.child.take()
        };
        if let Some(child) = child {
            kill_child_process(child);
        }
        {
            let mut state = self.inner.state.lock().unwrap();
            if state.system_inhibitor.child.is_none() {
                state.system_inhibitor.enabled = false;
            }
        }
        *self.inner.wl.lock().unwrap() = WlGlobals::default();
        Ok(())
    }

    pub fn set_idle_monitor_callback(&self, callback: IdleMonitorCallback) {
        let mut state = self.inner.state.lock().unwrap();
        state.on_idle_monitor_changed = Some(callback);
    }

    // -- Monitors -------------------------------------------------------

    pub fn create_idle_monitor(
        &self,
        timeout_ms: u32,
        respect_inhibitors: bool,
        enabled: bool,
    ) -> Result<IdleMonitorState, String> {
        let id = {
            let mut state = self.inner.state.lock().unwrap();
            if state.monitors.len() >= MAX_IDLE_MONITORS {
                return Err("too many idle monitors".to_string());
            }
            state.next_monitor_id += 1;
            let id = state.next_monitor_id;
            state.monitors.insert(
                id,
                Monitor {
                    id,
                    timeout_ms,
                    respect_inhibitors,
                    enabled,
                    is_idle: false,
                    deleted: false,
                    notification: None,
                },
            );
            id
        };
        if let Err(err) = self.refresh_monitor(id) {
            self.inner.state.lock().unwrap().monitors.remove(&id);
            return Err(err);
        }
        self.get_idle_monitor(id)
    }

    pub fn update_idle_monitor(
        &self,
        id: u32,
        timeout_ms: u32,
        respect_inhibitors: bool,
        enabled: bool,
    ) -> Result<IdleMonitorState, String> {
        {
            let mut state = self.inner.state.lock().unwrap();
            let Some(mon) = state.monitors.get_mut(&id) else {
                return Err("idle monitor not found".to_string());
            };
            if mon.deleted {
                return Err("idle monitor not found".to_string());
            }
            mon.timeout_ms = timeout_ms;
            mon.respect_inhibitors = respect_inhibitors;
            mon.enabled = enabled;
        }
        self.refresh_monitor(id)?;
        self.get_idle_monitor(id)
    }

    pub fn destroy_idle_monitor(&self, id: u32) -> Result<(), String> {
        let notif = {
            let mut state = self.inner.state.lock().unwrap();
            let Some(mon) = state.monitors.get_mut(&id) else {
                return Err("idle monitor not found".to_string());
            };
            if mon.deleted {
                return Err("idle monitor not found".to_string());
            }
            mon.deleted = true;
            let notif = mon.notification.take();
            state.monitors.remove(&id);
            notif
        };
        if let Some(notif) = notif {
            notif.destroy();
        }
        Ok(())
    }

    pub fn get_idle_monitor(&self, id: u32) -> Result<IdleMonitorState, String> {
        let state = self.inner.state.lock().unwrap();
        let Some(mon) = state.monitors.get(&id) else {
            return Err("idle monitor not found".to_string());
        };
        if mon.deleted {
            return Err("idle monitor not found".to_string());
        }
        Ok(monitor_state(mon))
    }

    fn refresh_monitor(&self, id: u32) -> Result<(), String> {
        let (old_notif, enabled, timeout_ms, respect) = {
            let mut state = self.inner.state.lock().unwrap();
            let Some(mon) = state.monitors.get_mut(&id) else {
                return Err("idle monitor not found".to_string());
            };
            if mon.deleted {
                return Err("idle monitor destroyed".to_string());
            }
            (
                mon.notification.take(),
                mon.enabled,
                mon.timeout_ms,
                mon.respect_inhibitors,
            )
        };
        if let Some(old) = old_notif {
            old.destroy();
        }
        self.set_monitor_idle_value(id, false);
        if !enabled {
            return Ok(());
        }
        let notif = wayland::create_notification(
            &self.inner,
            timeout_ms,
            respect,
            wayland::NotifData::Monitor {
                inner: self.inner.clone(),
                id,
            },
        )?;
        let mut state = self.inner.state.lock().unwrap();
        let Some(mon) = state.monitors.get_mut(&id) else {
            notif.destroy();
            return Err("idle monitor destroyed".to_string());
        };
        if mon.deleted {
            drop(state);
            notif.destroy();
            return Err("idle monitor destroyed".to_string());
        }
        mon.notification = Some(notif);
        Ok(())
    }

    fn set_monitor_idle_value(&self, id: u32, is_idle: bool) {
        self.inner.set_monitor_idle(id, is_idle);
    }

    // -- Inhibitors -----------------------------------------------------

    pub fn create_idle_inhibitor(&self, enabled: bool) -> Result<IdleInhibitorState, String> {
        let id = {
            let mut state = self.inner.state.lock().unwrap();
            if state.inhibitors.len() >= MAX_IDLE_INHIBITORS {
                return Err("too many idle inhibitors".to_string());
            }
            state.next_inhibitor_id += 1;
            let id = state.next_inhibitor_id;
            state.inhibitors.insert(
                id,
                Inhibitor {
                    id,
                    enabled: false,
                    deleted: false,
                    pending: false,
                    generation: 0,
                    inhibitor: None,
                    surface: None,
                    layer_surf: None,
                    buffer: None,
                    pool: None,
                    region: None,
                },
            );
            id
        };
        if enabled {
            if let Err(err) = set_inhibitor_enabled(&self.inner, id, true) {
                self.inner.state.lock().unwrap().inhibitors.remove(&id);
                return Err(err);
            }
        }
        self.get_idle_inhibitor(id)
    }

    pub fn set_idle_inhibitor_enabled(
        &self,
        id: u32,
        enabled: bool,
    ) -> Result<IdleInhibitorState, String> {
        let enabled_now = set_inhibitor_enabled(&self.inner, id, enabled)?;
        Ok(IdleInhibitorState {
            id,
            enabled: enabled_now,
        })
    }

    pub fn get_idle_inhibitor(&self, id: u32) -> Result<IdleInhibitorState, String> {
        let state = self.inner.state.lock().unwrap();
        let Some(inh) = state.inhibitors.get(&id) else {
            return Err("idle inhibitor not found".to_string());
        };
        if inh.deleted {
            return Err("idle inhibitor not found".to_string());
        }
        Ok(IdleInhibitorState {
            id,
            enabled: inh.enabled,
        })
    }

    pub fn destroy_idle_inhibitor(&self, id: u32) -> Result<(), String> {
        let mut inh = {
            let mut state = self.inner.state.lock().unwrap();
            let Some(existing) = state.inhibitors.get(&id) else {
                return Err("idle inhibitor not found".to_string());
            };
            if existing.deleted {
                return Err("idle inhibitor not found".to_string());
            }
            if state.legacy_inhibitor_id == id {
                state.legacy_inhibitor_id = 0;
            }
            state.inhibitors.remove(&id).unwrap()
        };
        teardown_inhibitor(&mut inh);
        Ok(())
    }

    // -- Legacy inhibit / waits -----------------------------------------

    pub fn inhibit(&self, on: bool) -> Result<(), String> {
        let legacy_id = {
            let mut state = self.inner.state.lock().unwrap();
            if state.legacy_inhibitor_id == 0 {
                if state.inhibitors.len() >= MAX_IDLE_INHIBITORS {
                    return Err("too many idle inhibitors".to_string());
                }
                state.next_inhibitor_id += 1;
                state.legacy_inhibitor_id = state.next_inhibitor_id;
                let legacy_id = state.legacy_inhibitor_id;
                state.inhibitors.insert(
                    legacy_id,
                    Inhibitor {
                        id: legacy_id,
                        enabled: false,
                        deleted: false,
                        pending: false,
                        generation: 0,
                        inhibitor: None,
                        surface: None,
                        layer_surf: None,
                        buffer: None,
                        pool: None,
                        region: None,
                    },
                );
            }
            state.legacy_inhibitor_id
        };
        let result = set_inhibitor_enabled(&self.inner, legacy_id, on);
        let exists = self
            .inner
            .state
            .lock()
            .unwrap()
            .inhibitors
            .get(&legacy_id)
            .map(|inh| !inh.deleted)
            .unwrap_or(false);
        if !exists {
            return Err("idle inhibitor not initialized".to_string());
        }
        result.map(|_| ())
    }

    pub fn is_inhibited(&self) -> bool {
        let state = self.inner.state.lock().unwrap();
        if state.legacy_inhibitor_id == 0 {
            return false;
        }
        state
            .inhibitors
            .get(&state.legacy_inhibitor_id)
            .map(|inh| inh.enabled)
            .unwrap_or(false)
    }

    pub fn wait_idle(&self, timeout_ms: u32) -> Result<(), String> {
        self.wait_idle_internal(timeout_ms, false)
    }

    pub fn wait_input_idle(&self, timeout_ms: u32) -> Result<(), String> {
        self.wait_idle_internal(timeout_ms, true)
    }

    pub fn wait_resume(&self, timeout_ms: u32) -> Result<(), String> {
        self.wait_resume_internal(timeout_ms, false)
    }

    pub fn wait_input_resume(&self, timeout_ms: u32) -> Result<(), String> {
        self.wait_resume_internal(timeout_ms, true)
    }

    pub fn is_idle(&self, timeout_ms: u32) -> Result<bool, String> {
        self.is_idle_internal(timeout_ms, false)
    }

    pub fn is_input_idle(&self, timeout_ms: u32) -> Result<bool, String> {
        self.is_idle_internal(timeout_ms, true)
    }

    fn wait_idle_internal(&self, timeout_ms: u32, input_only: bool) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let notif = wayland::create_notification(
            &self.inner,
            timeout_ms,
            !input_only,
            wayland::NotifData::Wait { tx },
        )?;
        let result = self.wait_for_notification(&rx);
        notif.destroy();
        result
    }

    fn wait_resume_internal(&self, timeout_ms: u32, input_only: bool) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let notif = wayland::create_notification(
            &self.inner,
            timeout_ms,
            !input_only,
            wayland::NotifData::WaitResume {
                has_idled: Arc::new(AtomicBool::new(false)),
                tx,
            },
        )?;
        // Best-effort sync so an already-fired idled event is observed,
        // mirroring the Go 2s sync wait.
        let _ = wayland::sync_wait(&self.inner, Duration::from_secs(2));
        let result = self.wait_for_notification(&rx);
        notif.destroy();
        result
    }

    fn wait_for_notification(&self, rx: &std::sync::mpsc::Receiver<()>) -> Result<(), String> {
        loop {
            if self.inner.closed.load(Ordering::SeqCst) {
                return Err("idle service is closed".to_string());
            }
            match rx.recv_timeout(WAIT_POLL_INTERVAL) {
                Ok(()) => return Ok(()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    if self.inner.closed.load(Ordering::SeqCst) {
                        return Err("idle service is closed".to_string());
                    }
                    return Ok(());
                }
            }
        }
    }

    fn is_idle_internal(&self, timeout_ms: u32, input_only: bool) -> Result<bool, String> {
        let flag = Arc::new(AtomicBool::new(false));
        let notif = wayland::create_notification(
            &self.inner,
            timeout_ms,
            !input_only,
            wayland::NotifData::Probe { flag: flag.clone() },
        )?;
        let result = wayland::sync_wait(&self.inner, Duration::from_secs(2));
        notif.destroy();
        result?;
        Ok(flag.load(Ordering::SeqCst))
    }

    // -- System inhibitor + checks --------------------------------------

    pub fn inhibit_system(&self, on: bool) -> Result<(), String> {
        if on {
            let mut state = self.inner.state.lock().unwrap();
            let system = &mut state.system_inhibitor;
            if system.enabled {
                return Ok(());
            }
            if system.child.is_some() {
                return Ok(());
            }
            let child = std::process::Command::new("systemd-inhibit")
                .args([
                    "--what=sleep:idle",
                    "--who=axctl",
                    "--why=IPC daemon running",
                    "--mode=block",
                    "sleep",
                    "infinity",
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| format!("failed to start systemd-inhibit: {e}"))?;
            system.child = Some(child);
            system.enabled = true;
            return Ok(());
        }
        let child = {
            let mut state = self.inner.state.lock().unwrap();
            if !state.system_inhibitor.enabled && state.system_inhibitor.child.is_none() {
                return Ok(());
            }
            state.system_inhibitor.child.take()
        };
        if let Some(child) = child {
            kill_child_process(child);
        }
        let mut state = self.inner.state.lock().unwrap();
        if state.system_inhibitor.child.is_none() {
            state.system_inhibitor.enabled = false;
        }
        Ok(())
    }

    pub fn is_system_inhibited(&self) -> bool {
        self.inner.state.lock().unwrap().system_inhibitor.enabled
    }

    pub fn media_inhibitor_check(&self) -> Result<checks::MediaCheck, String> {
        Ok(checks::check_media_apps())
    }

    pub fn app_inhibitor_check(
        &self,
        patterns: &[String],
    ) -> Result<std::collections::BTreeMap<String, bool>, String> {
        Ok(checks::app_inhibitor_check(patterns))
    }
}

fn monitor_state(mon: &Monitor) -> IdleMonitorState {
    IdleMonitorState {
        id: mon.id,
        enabled: mon.enabled,
        timeout_ms: mon.timeout_ms,
        respect_inhibitors: mon.respect_inhibitors,
        is_idle: mon.is_idle,
    }
}

fn kill_child_process(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn clear_inhibitor_pending(inner: &Arc<Inner>, id: u32) {
    if let Some(inh) = inner.state.lock().unwrap().inhibitors.get_mut(&id) {
        inh.pending = false;
    }
}

fn take_inhibitor_proxies(inh: &mut Inhibitor) -> Inhibitor {
    Inhibitor {
        id: inh.id,
        enabled: false,
        deleted: false,
        pending: false,
        generation: inh.generation,
        inhibitor: inh.inhibitor.take(),
        surface: inh.surface.take(),
        layer_surf: inh.layer_surf.take(),
        buffer: inh.buffer.take(),
        pool: inh.pool.take(),
        region: inh.region.take(),
    }
}

fn disable_inhibitor(inner: &Arc<Inner>, id: u32) -> Result<bool, String> {
    let mut stale = {
        let mut state = inner.state.lock().unwrap();
        let Some(inh) = state.inhibitors.get_mut(&id) else {
            return Err("idle inhibitor not found".to_string());
        };
        if inh.deleted {
            return Err("idle inhibitor not found".to_string());
        }
        inh.generation += 1;
        inh.enabled = false;
        take_inhibitor_proxies(inh)
    };
    teardown_inhibitor(&mut stale);
    Ok(false)
}

enum BeginInhibitorCreation {
    Creator(u64),
    AlreadyEnabled,
    DisabledWhileWaiting,
    PendingByOther,
}

fn begin_inhibitor_creation(inner: &Arc<Inner>, id: u32) -> Result<BeginInhibitorCreation, String> {
    let mut waited_generation: Option<u64> = None;
    loop {
        let outcome = {
            let mut state = inner.state.lock().unwrap();
            let Some(inh) = state.inhibitors.get_mut(&id) else {
                return Err("idle inhibitor not found".to_string());
            };
            if inh.deleted {
                return Err("idle inhibitor not found".to_string());
            }
            if inh.enabled {
                BeginInhibitorCreation::AlreadyEnabled
            } else if inh.pending {
                if waited_generation.is_none() {
                    waited_generation = Some(inh.generation);
                }
                BeginInhibitorCreation::PendingByOther
            } else if waited_generation.is_some_and(|waited| waited != inh.generation) {
                BeginInhibitorCreation::DisabledWhileWaiting
            } else {
                inh.pending = true;
                BeginInhibitorCreation::Creator(inh.generation)
            }
        };
        match outcome {
            BeginInhibitorCreation::PendingByOther => {
                if inner.closed.load(Ordering::SeqCst) {
                    return Err("idle service is closed".to_string());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            other => return Ok(other),
        }
    }
}

fn set_inhibitor_enabled(inner: &Arc<Inner>, id: u32, enabled: bool) -> Result<bool, String> {
    if !enabled {
        return disable_inhibitor(inner, id);
    }
    let generation = match begin_inhibitor_creation(inner, id)? {
        BeginInhibitorCreation::Creator(generation) => generation,
        BeginInhibitorCreation::AlreadyEnabled => return Ok(true),
        BeginInhibitorCreation::DisabledWhileWaiting => return Ok(false),
        BeginInhibitorCreation::PendingByOther => unreachable!(),
    };

    let surface = {
        let wl = inner.wl.lock().unwrap();
        match (&wl.compositor, &wl.qh) {
            (Some(compositor), Some(qh)) => Some(compositor.create_surface(qh, ())),
            _ => None,
        }
    };
    let Some(surface) = surface else {
        clear_inhibitor_pending(inner, id);
        return Err("idle_inhibit not supported by compositor".to_string());
    };

    let (layer_surf, buffer, pool, region) =
        match crate::surface::map_inhibitor_surface(inner, &surface) {
            Ok(mapped) => mapped,
            Err(err) => {
                clear_inhibitor_pending(inner, id);
                surface.destroy();
                return Err(err);
            }
        };

    let inhibitor = {
        let wl = inner.wl.lock().unwrap();
        match (&wl.inhibitor_mgr, &wl.qh) {
            (Some(manager), Some(qh)) => Some(manager.create_inhibitor(&surface, qh, ())),
            _ => None,
        }
    };
    let Some(inhibitor) = inhibitor else {
        clear_inhibitor_pending(inner, id);
        let mut stale = Inhibitor {
            id,
            enabled: false,
            deleted: false,
            pending: false,
            generation,
            inhibitor: None,
            surface: Some(surface),
            layer_surf,
            buffer,
            pool,
            region,
        };
        teardown_inhibitor(&mut stale);
        return Err("idle_inhibit not supported by compositor".to_string());
    };

    let mut created = Inhibitor {
        id,
        enabled: true,
        deleted: false,
        pending: false,
        generation,
        inhibitor: Some(inhibitor),
        surface: Some(surface),
        layer_surf,
        buffer,
        pool,
        region,
    };
    let stored = {
        let mut state = inner.state.lock().unwrap();
        match state.inhibitors.get_mut(&id) {
            Some(inh) if !inh.deleted && inh.pending && inh.generation == generation => {
                inh.inhibitor = created.inhibitor.take();
                inh.surface = created.surface.take();
                inh.layer_surf = created.layer_surf.take();
                inh.buffer = created.buffer.take();
                inh.pool = created.pool.take();
                inh.region = created.region.take();
                inh.enabled = true;
                inh.pending = false;
                true
            }
            _ => false,
        }
    };
    if stored {
        return Ok(true);
    }
    clear_inhibitor_pending(inner, id);
    teardown_inhibitor(&mut created);
    let state = inner.state.lock().unwrap();
    match state.inhibitors.get(&id) {
        Some(inh) if !inh.deleted => Ok(inh.enabled),
        _ => Err("idle inhibitor not found".to_string()),
    }
}

fn teardown_inhibitor(inh: &mut Inhibitor) {
    if let Some(inhibitor) = inh.inhibitor.take() {
        inhibitor.destroy();
    }
    if let Some(layer) = inh.layer_surf.take() {
        layer.destroy();
    }
    if let Some(buffer) = inh.buffer.take() {
        buffer.destroy();
    }
    if let Some(pool) = inh.pool.take() {
        pool.destroy();
    }
    if let Some(region) = inh.region.take() {
        region.destroy();
    }
    if let Some(surface) = inh.surface.take() {
        surface.destroy();
    }
}
