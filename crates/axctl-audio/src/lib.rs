//! Audio context: native PulseAudio/PipeWire-pulse backend and the
//! service facade, ported from Go `pkg/audio`.

pub mod backend_pulse;
pub mod pulse;
pub mod types;

pub use backend_pulse::PulseBackend;
pub use types::*;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type EventCallback = Arc<dyn Fn(Event) + Send + Sync>;

pub struct Service {
    backend: Arc<PulseBackend>,
    disabled: AtomicBool,
    pref: Mutex<String>,
    on_event: Mutex<Option<EventCallback>>,
    started: AtomicBool,
    closed: AtomicBool,
}

#[derive(Default)]
pub struct Options {
    pub backend_name: String,
    pub disabled: bool,
}

fn env_disabled() -> bool {
    match std::env::var("AXCTL_AUDIO") {
        Ok(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        ),
        Err(_) => false,
    }
}

fn pref_value(opt: &str) -> String {
    if !opt.trim().is_empty() {
        return opt.trim().to_lowercase();
    }
    if let Ok(v) = std::env::var("AXCTL_AUDIO_BACKEND") {
        if !v.trim().is_empty() {
            return v.trim().to_lowercase();
        }
    }
    "auto".to_string()
}

impl Service {
    pub fn new(opts: Options) -> Arc<Self> {
        let pref = pref_value(&opts.backend_name);
        let disabled = opts.disabled || env_disabled();
        Arc::new(Self {
            backend: Arc::new(PulseBackend::new()),
            disabled: AtomicBool::new(disabled),
            pref: Mutex::new(pref),
            on_event: Mutex::new(None),
            started: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        })
    }

    pub fn disabled(&self) -> bool {
        self.disabled.load(Ordering::SeqCst)
    }

    pub fn disable(&self) {
        let _ = self.close();
        self.disabled.store(true, Ordering::SeqCst);
    }

    pub fn set_preferences(&self, backend: &str) {
        if backend.trim().is_empty() {
            return;
        }
        *self.pref.lock().unwrap() = backend.trim().to_lowercase();
    }

    pub fn set_on_event(&self, callback: EventCallback) {
        *self.on_event.lock().unwrap() = Some(callback);
    }

    fn emit(&self, ev: Event) {
        let callback = self.on_event.lock().unwrap().clone();
        if let Some(callback) = callback {
            callback(ev);
        }
    }

    fn pref(&self) -> String {
        self.pref.lock().unwrap().clone()
    }

    /// Whether the requested backend preference names a known backend.
    fn known(&self) -> bool {
        let pref = self.pref();
        pref.is_empty() || pref == "auto" || pref.eq_ignore_ascii_case("pulse")
    }

    pub fn start(self: &Arc<Self>) {
        if self.disabled() {
            return;
        }
        if self.started.swap(true, Ordering::SeqCst) || self.closed.load(Ordering::SeqCst) {
            return;
        }
        let backend = self.backend.clone();
        let service = self.clone();
        std::thread::spawn(move || {
            const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
            let mut backoff = INITIAL_BACKOFF;
            loop {
                let deadline = Instant::now() + Duration::from_secs(15);
                let emit_service = service.clone();
                let closed_service = service.clone();
                let watch_started = Instant::now();
                let _ = backend.watch(deadline, &move |ev| emit_service.emit(ev), &move || {
                    closed_service.closed.load(Ordering::SeqCst)
                });
                if service.closed.load(Ordering::SeqCst) {
                    return;
                }
                if watch_started.elapsed() > Duration::from_secs(30) {
                    backoff = INITIAL_BACKOFF;
                }
                service.emit(Event {
                    event_type: "changed".to_string(),
                    facility: "server".to_string(),
                    backend: "pulse".to_string(),
                    ..Default::default()
                });
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        });
    }

    pub fn close(&self) -> Result<(), String> {
        if self.closed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        self.backend.close()
    }

    fn backend_statuses(&self) -> Vec<BackendStatus> {
        vec![BackendStatus {
            name: "pulse".to_string(),
            available: self.known(),
            detail: String::new(),
            observer: true,
            watch: true,
            device_control: true,
            stream_control: true,
            card_control: true,
            suspend_control: true,
        }]
    }

    fn deadline() -> Instant {
        Instant::now() + backend_pulse::PULSE_CALL_TIMEOUT
    }

    pub fn snapshot(&self) -> Result<Snapshot, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: audio service disabled"));
        }
        if !self.known() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: unknown audio backend {:?}",
                self.pref()
            ));
        }
        self.backend.snapshot_at(Self::deadline())
    }

    pub fn status(&self) -> Result<Status, String> {
        let mut preferences = BTreeMap::new();
        preferences.insert("backend".to_string(), self.pref());
        let mut st = Status {
            state: String::new(),
            disabled: self.disabled(),
            backend: String::new(),
            server: None,
            backends: self.backend_statuses(),
            preferences: Some(preferences),
        };
        if self.disabled() {
            st.state = "disabled".to_string();
            return Ok(st);
        }
        match self.snapshot() {
            Err(_) => {
                st.state = "unavailable".to_string();
                Ok(st)
            }
            Ok(snap) => {
                st.state = "available".to_string();
                st.backend = snap.server.backend.clone();
                st.server = Some(snap.server);
                Ok(st)
            }
        }
    }

    pub fn capabilities(&self) -> Result<Capabilities, String> {
        let mut preferences = BTreeMap::new();
        preferences.insert("backend".to_string(), self.pref());
        let mut caps = Capabilities {
            backends: self.backend_statuses(),
            effective: None,
            preferences: Some(preferences),
        };
        if self.disabled() {
            return Ok(caps);
        }
        if let Ok(snap) = self.snapshot() {
            let mut effective = BTreeMap::new();
            effective.insert("backend".to_string(), snap.server.backend.clone());
            caps.effective = Some(effective);
        }
        Ok(caps)
    }

    pub fn devices(&self, kind: &str) -> Result<Option<Vec<Device>>, String> {
        let snap = self.snapshot()?;
        match kind {
            "" => {
                let mut out = snap.sinks.clone();
                out.extend(snap.sources.clone());
                Ok(none_if_empty(out))
            }
            "sink" => Ok(none_if_empty(snap.sinks)),
            "source" => Ok(none_if_empty(snap.sources)),
            _ => Err("kind must be \"sink\" or \"source\"".to_string()),
        }
    }

    pub fn streams(&self, kind: &str) -> Result<Option<Vec<Stream>>, String> {
        let snap = self.snapshot()?;
        if kind.is_empty() {
            return Ok(none_if_empty(snap.streams));
        }
        let sk = StreamKind::parse(kind)?;
        Ok(none_if_empty(
            snap.streams.into_iter().filter(|s| s.kind == sk).collect(),
        ))
    }

    pub fn cards(&self) -> Result<Option<Vec<Card>>, String> {
        Ok(none_if_empty(self.snapshot()?.cards))
    }

    fn resolve_device(&self, kind: DeviceKind, name: &str) -> Result<Device, String> {
        if !self.known() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: unknown audio backend {:?}",
                self.pref()
            ));
        }
        let snap = self.backend.snapshot_at(Self::deadline())?;
        let list = match kind {
            DeviceKind::Sink => &snap.sinks,
            DeviceKind::Source => &snap.sources,
        };
        for d in list {
            if d.name == name {
                return Ok(d.clone());
            }
        }
        Err(format!("{ERR_NOT_FOUND}: {} {name:?}", kind.as_str()))
    }

    fn device_controller_for(
        &self,
        kind_str: &str,
        name: &str,
    ) -> Result<(Device, DeviceKind), String> {
        let kind = DeviceKind::parse(kind_str)?;
        if name.is_empty() {
            return Err("device is required".to_string());
        }
        let dev = self.resolve_device(kind, name)?;
        Ok((dev, kind))
    }

    pub fn set_device_volume(&self, kind: &str, name: &str, volume: f64) -> Result<(), String> {
        validate_volume(volume)?;
        let (_, k) = self.device_controller_for(kind, name)?;
        self.backend
            .set_device_volume(Self::deadline(), k, name, volume)
    }

    pub fn adjust_device_volume(&self, kind: &str, name: &str, delta: f64) -> Result<(), String> {
        validate_delta(delta)?;
        let (dev, k) = self.device_controller_for(kind, name)?;
        let target = (dev.volume + delta).max(0.0);
        self.backend
            .set_device_volume(Self::deadline(), k, name, target)
    }

    pub fn set_device_mute(&self, kind: &str, name: &str, muted: bool) -> Result<(), String> {
        let (_, k) = self.device_controller_for(kind, name)?;
        self.backend
            .set_device_mute(Self::deadline(), k, name, muted)
    }

    pub fn set_default_device(&self, kind: &str, name: &str) -> Result<(), String> {
        let (_, k) = self.device_controller_for(kind, name)?;
        self.backend.set_default_device(Self::deadline(), k, name)
    }

    pub fn set_device_port(&self, kind: &str, name: &str, port: &str) -> Result<(), String> {
        if port.is_empty() {
            return Err("port is required".to_string());
        }
        let (_, k) = self.device_controller_for(kind, name)?;
        self.backend
            .set_device_port(Self::deadline(), k, name, port)
    }

    pub fn suspend_device(&self, kind: &str, name: &str, suspend: bool) -> Result<(), String> {
        let (_, k) = self.device_controller_for(kind, name)?;
        self.backend
            .suspend_device(Self::deadline(), k, name, suspend)
    }

    fn resolve_stream(&self, kind: StreamKind, index: u32) -> Result<(Stream, Snapshot), String> {
        if !self.known() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: unknown audio backend {:?}",
                self.pref()
            ));
        }
        let snap = self.backend.snapshot_at(Self::deadline())?;
        for s in &snap.streams {
            if s.kind == kind && s.index == index {
                return Ok((s.clone(), snap));
            }
        }
        Err(format!("{ERR_NOT_FOUND}: {} stream {index}", kind.as_str()))
    }

    fn stream_controller_for(
        &self,
        kind_str: &str,
        index: u32,
    ) -> Result<(Stream, Snapshot, StreamKind), String> {
        let kind = if kind_str.is_empty() {
            StreamKind::Playback
        } else {
            StreamKind::parse(kind_str)?
        };
        let (stream, snap) = self.resolve_stream(kind, index)?;
        Ok((stream, snap, kind))
    }

    pub fn set_stream_volume(&self, kind: &str, index: u32, volume: f64) -> Result<(), String> {
        validate_volume(volume)?;
        let (stream, _, k) = self.stream_controller_for(kind, index)?;
        if !stream.has_volume || !stream.volume_writable {
            return Err(format!(
                "{ERR_UNSUPPORTED}: stream {index} volume is not writable"
            ));
        }
        self.backend
            .set_stream_volume(Self::deadline(), k, index, volume)
    }

    pub fn adjust_stream_volume(&self, kind: &str, index: u32, delta: f64) -> Result<(), String> {
        validate_delta(delta)?;
        let (stream, _, k) = self.stream_controller_for(kind, index)?;
        if !stream.has_volume || !stream.volume_writable {
            return Err(format!(
                "{ERR_UNSUPPORTED}: stream {index} volume is not writable"
            ));
        }
        let target = (stream.volume + delta).max(0.0);
        self.backend
            .set_stream_volume(Self::deadline(), k, index, target)
    }

    pub fn set_stream_mute(&self, kind: &str, index: u32, muted: bool) -> Result<(), String> {
        let (_, _, k) = self.stream_controller_for(kind, index)?;
        self.backend
            .set_stream_mute(Self::deadline(), k, index, muted)
    }

    pub fn move_stream(&self, kind: &str, index: u32, device: &str) -> Result<(), String> {
        if device.is_empty() {
            return Err("device is required".to_string());
        }
        let (_, snap, k) = self.stream_controller_for(kind, index)?;
        let list = match k {
            StreamKind::Playback => &snap.sinks,
            StreamKind::Record => &snap.sources,
        };
        if !list.iter().any(|d| d.name == device) {
            return Err(format!("{ERR_NOT_FOUND}: device {device:?}"));
        }
        self.backend.move_stream(Self::deadline(), k, index, device)
    }

    pub fn kill_stream(&self, kind: &str, index: u32) -> Result<(), String> {
        let (_, _, k) = self.stream_controller_for(kind, index)?;
        self.backend.kill_stream(Self::deadline(), k, index)
    }

    pub fn set_card_profile(&self, card: &str, profile: &str) -> Result<(), String> {
        if card.is_empty() {
            return Err("card is required".to_string());
        }
        if profile.is_empty() {
            return Err("profile is required".to_string());
        }
        if !self.known() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: unknown audio backend {:?}",
                self.pref()
            ));
        }
        let snap = self.backend.snapshot_at(Self::deadline())?;
        for c in &snap.cards {
            if c.name == card {
                return self
                    .backend
                    .set_card_profile(Self::deadline(), card, profile);
            }
        }
        Err(format!("{ERR_NOT_FOUND}: card {card:?}"))
    }
}

fn none_if_empty<T>(values: Vec<T>) -> Option<Vec<T>> {
    if values.is_empty() {
        None
    } else {
        Some(values)
    }
}

fn validate_volume(v: f64) -> Result<(), String> {
    if v.is_nan() || v.is_infinite() || v < 0.0 {
        return Err("volume must be a finite number >= 0".to_string());
    }
    Ok(())
}

fn validate_delta(v: f64) -> Result<(), String> {
    if v.is_nan() || v.is_infinite() {
        return Err("delta must be a finite number".to_string());
    }
    Ok(())
}
