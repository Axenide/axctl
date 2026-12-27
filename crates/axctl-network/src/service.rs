//! Service facade: backend arbitration and merging, mirroring Go
//! `pkg/network/service.go` for the single-observer/multi-backend set.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::rfkill::RfkillBackend;
use crate::runtime::{self, Command, ProbeKind};
use crate::types::{
    AccessPoint, BackendStatus, Capabilities, ConnectRequest, ConnectionProfile, Device,
    DeviceKind, ERR_NOT_FOUND, ERR_UNAVAILABLE, ERR_UNSUPPORTED, Event, HotspotRequest, Radio,
    Route, Status,
};

pub const BACKEND_NM: &str = "networkmanager";
pub const BACKEND_IWD: &str = "iwd";
pub const BACKEND_WPA: &str = "wpa_supplicant";
pub const BACKEND_NETWORKD: &str = "systemd-networkd";
pub const BACKEND_NETLINK: &str = "netlink";
pub const BACKEND_RFKILL: &str = "rfkill";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackendKind {
    Nm,
    Iwd,
    Wpa,
    Networkd,
    Rfkill,
}

impl BackendKind {
    pub fn name(&self) -> &'static str {
        match self {
            BackendKind::Nm => BACKEND_NM,
            BackendKind::Iwd => BACKEND_IWD,
            BackendKind::Wpa => BACKEND_WPA,
            BackendKind::Networkd => BACKEND_NETWORKD,
            BackendKind::Rfkill => BACKEND_RFKILL,
        }
    }
    pub fn by_name(name: &str) -> Option<Self> {
        match name {
            BACKEND_NM => Some(BackendKind::Nm),
            BACKEND_IWD => Some(BackendKind::Iwd),
            BACKEND_WPA => Some(BackendKind::Wpa),
            BACKEND_NETWORKD => Some(BackendKind::Networkd),
            BACKEND_RFKILL => Some(BackendKind::Rfkill),
            _ => None,
        }
    }
    pub fn has_wifi(&self) -> bool {
        matches!(self, BackendKind::Nm | BackendKind::Iwd | BackendKind::Wpa)
    }
    pub fn has_profiles(&self) -> bool {
        matches!(self, BackendKind::Nm | BackendKind::Iwd | BackendKind::Wpa)
    }
    pub fn has_radio(&self) -> bool {
        matches!(
            self,
            BackendKind::Nm | BackendKind::Iwd | BackendKind::Rfkill
        )
    }
    pub fn has_hotspot(&self) -> bool {
        matches!(self, BackendKind::Nm | BackendKind::Iwd)
    }
    pub fn has_connectivity(&self) -> bool {
        matches!(self, BackendKind::Nm)
    }
}

const ALL_BACKENDS: [BackendKind; 5] = [
    BackendKind::Nm,
    BackendKind::Iwd,
    BackendKind::Wpa,
    BackendKind::Networkd,
    BackendKind::Rfkill,
];

#[derive(Default)]
pub struct Options {
    pub wifi_backend: String,
    pub link_backend: String,
    pub vpn_backend: String,
    pub radio_backend: String,
    pub disabled: bool,
}

type EventCallback = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Default)]
pub(crate) struct State {
    disabled: bool,
    on_event: Option<EventCallback>,
    prefs: BTreeMap<String, String>,
    started: bool,
}

pub(crate) struct ServiceInner {
    pub state: std::sync::Mutex<State>,
    pub backend_tx: std::sync::Mutex<Option<std::sync::mpsc::SyncSender<runtime::CommandEnvelope>>>,
    pub shutdown: Arc<AtomicBool>,
}

impl ServiceInner {
    pub fn emit(&self, ev: Event) {
        let callback = self.state.lock().unwrap().on_event.clone();
        if let Some(callback) = callback {
            callback(ev);
        }
    }
}

pub struct Service {
    pub(crate) inner: Arc<ServiceInner>,
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    rfkill: RfkillBackend,
}

fn env_disabled() -> bool {
    match std::env::var("AXCTL_NETWORK") {
        Ok(v) => matches!(
            v.trim().to_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        ),
        Err(_) => false,
    }
}

fn pref_value(opt: &str, env: &str) -> String {
    if !opt.trim().is_empty() {
        return opt.trim().to_lowercase();
    }
    if let Ok(v) = std::env::var(env) {
        if !v.trim().is_empty() {
            return v.trim().to_lowercase();
        }
    }
    "auto".to_string()
}

impl Service {
    pub fn new(opts: Options) -> Arc<Self> {
        let disabled = opts.disabled || env_disabled();
        let mut prefs = BTreeMap::new();
        if !disabled {
            prefs.insert(
                "wifi".to_string(),
                pref_value(&opts.wifi_backend, "AXCTL_NETWORK_WIFI_BACKEND"),
            );
            prefs.insert(
                "link".to_string(),
                pref_value(&opts.link_backend, "AXCTL_NETWORK_LINK_BACKEND"),
            );
            prefs.insert(
                "vpn".to_string(),
                pref_value(&opts.vpn_backend, "AXCTL_NETWORK_VPN_BACKEND"),
            );
            prefs.insert(
                "radio".to_string(),
                pref_value(&opts.radio_backend, "AXCTL_NETWORK_RADIO_BACKEND"),
            );
        }
        let inner = Arc::new(ServiceInner {
            state: std::sync::Mutex::new(State {
                disabled,
                on_event: None,
                prefs,
                started: false,
            }),
            backend_tx: std::sync::Mutex::new(None),
            shutdown: Arc::new(AtomicBool::new(false)),
        });
        let service = Arc::new(Self {
            inner: inner.clone(),
            thread: std::sync::Mutex::new(None),
            rfkill: RfkillBackend::default(),
        });
        if !disabled {
            let (tx, rx) = std::sync::mpsc::sync_channel::<runtime::CommandEnvelope>(
                runtime::COMMAND_CHANNEL_CAPACITY,
            );
            *inner.backend_tx.lock().unwrap() = Some(tx);
            let thread_inner = inner.clone();
            let handle = std::thread::spawn(move || runtime::run_runtime(thread_inner, rx));
            *service.thread.lock().unwrap() = Some(handle);
        }
        service
    }

    pub fn disabled(&self) -> bool {
        self.inner.state.lock().unwrap().disabled
    }

    pub fn set_preferences(&self, wifi: &str, link: &str, vpn: &str, radio: &str) {
        let mut state = self.inner.state.lock().unwrap();
        if !wifi.is_empty() {
            state.prefs.insert("wifi".to_string(), wifi.to_lowercase());
        }
        if !link.is_empty() {
            state.prefs.insert("link".to_string(), link.to_lowercase());
        }
        if !vpn.is_empty() {
            state.prefs.insert("vpn".to_string(), vpn.to_lowercase());
        }
        if !radio.is_empty() {
            state
                .prefs
                .insert("radio".to_string(), radio.to_lowercase());
        }
    }

    pub fn set_on_event(&self, callback: EventCallback) {
        self.inner.state.lock().unwrap().on_event = Some(callback);
    }

    pub fn start(&self) {
        {
            let state = self.inner.state.lock().unwrap();
            if state.disabled || state.started {
                return;
            }
        }
        match runtime::call::<()>(&self.inner, |reply| Command::StartWatchers { reply }) {
            Ok(()) => {
                self.inner.state.lock().unwrap().started = true;
            }
            Err(e) => {
                self.inner.state.lock().unwrap().started = false;
                eprintln!("[network] start watchers: {e}");
            }
        }
    }

    pub fn close(&self) -> Result<(), String> {
        self.inner.shutdown.store(true, Ordering::SeqCst);
        let _ = runtime::call_with_timeout::<()>(&self.inner, Duration::from_secs(5), |reply| {
            Command::Shutdown { reply }
        });
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = handle.join();
                let _ = tx.send(());
            });
            if rx.recv_timeout(Duration::from_secs(5)).is_err() {
                eprintln!("[network] timed out waiting for runtime thread to stop");
            }
        }
        *self.inner.backend_tx.lock().unwrap() = None;
        Ok(())
    }

    pub fn disable(&self) {
        let _ = self.close();
        self.inner.state.lock().unwrap().disabled = true;
    }

    fn pref(&self, plane: &str) -> String {
        self.inner
            .state
            .lock()
            .unwrap()
            .prefs
            .get(plane)
            .cloned()
            .unwrap_or_else(|| "auto".to_string())
    }

    fn preferences(&self) -> BTreeMap<String, String> {
        self.inner.state.lock().unwrap().prefs.clone()
    }

    fn ordered_entries(&self, plane: &str) -> Vec<BackendKind> {
        let pref = self.pref(plane);
        let mut out: Vec<BackendKind> = Vec::new();
        if !pref.is_empty() && pref != "auto" {
            for e in ALL_BACKENDS {
                if e.name() == pref {
                    out.push(e);
                }
            }
        }
        for e in ALL_BACKENDS {
            if !out.contains(&e) {
                out.push(e);
            }
        }
        out
    }

    fn probe_backend(&self, kind: BackendKind) -> Result<(), String> {
        match kind {
            BackendKind::Rfkill => self.rfkill.probe(),
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::Probe {
                kind: ProbeKind::Nm,
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::Probe {
                kind: ProbeKind::Iwd,
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::Probe {
                kind: ProbeKind::Wpa,
                reply,
            }),
            BackendKind::Networkd => runtime::call(&self.inner, |reply| Command::Probe {
                kind: ProbeKind::Networkd,
                reply,
            }),
        }
    }

    pub fn backend_status_list(&self) -> Vec<BackendStatus> {
        let mut out: Vec<BackendStatus> = Vec::new();
        match runtime::call::<(Vec<Device>, Vec<Route>)>(&self.inner, |reply| {
            Command::ObserverSnapshot { reply }
        }) {
            Ok(_) => out.push(BackendStatus {
                name: BACKEND_NETLINK.to_string(),
                available: true,
                detail: String::new(),
                observer: true,
                controller: false,
                wifi_control: false,
                profile_control: false,
                radio_control: false,
                hotspot: false,
            }),
            Err(e) => out.push(BackendStatus {
                name: BACKEND_NETLINK.to_string(),
                available: false,
                detail: e,
                observer: true,
                controller: false,
                wifi_control: false,
                profile_control: false,
                radio_control: false,
                hotspot: false,
            }),
        }
        for kind in ALL_BACKENDS {
            let mut st = BackendStatus {
                name: kind.name().to_string(),
                available: false,
                detail: String::new(),
                observer: false,
                controller: false,
                wifi_control: kind.has_wifi(),
                profile_control: kind.has_profiles(),
                radio_control: kind.has_radio(),
                hotspot: kind.has_hotspot(),
            };
            st.controller = st.wifi_control || st.profile_control || st.radio_control || st.hotspot;
            match self.probe_backend(kind) {
                Ok(()) => st.available = true,
                Err(e) => st.detail = e,
            }
            out.push(st);
        }
        out
    }

    fn available_names(&self, statuses: &[BackendStatus]) -> HashSet<String> {
        statuses
            .iter()
            .filter(|s| s.available)
            .map(|s| s.name.clone())
            .collect()
    }

    fn effective_planes(&self, statuses: &[BackendStatus]) -> BTreeMap<String, String> {
        let avail = self.available_names(statuses);
        let pick = |plane: &str, candidates: &[&str]| -> String {
            let pref = self.pref(plane);
            if !pref.is_empty() && pref != "auto" {
                if avail.contains(&pref) {
                    return pref.to_string();
                }
                for c in candidates {
                    if *c == pref && avail.contains(*c) {
                        return c.to_string();
                    }
                }
                return pref.to_string();
            }
            for c in candidates {
                if avail.contains(*c) {
                    return c.to_string();
                }
            }
            String::new()
        };
        let mut out = BTreeMap::new();
        let v = pick("wifi", &[BACKEND_NM, BACKEND_IWD, BACKEND_WPA]);
        if !v.is_empty() {
            out.insert("wifi".to_string(), v);
        }
        let v = pick("link", &[BACKEND_NM, BACKEND_NETWORKD, BACKEND_NETLINK]);
        if !v.is_empty() {
            out.insert("link".to_string(), v);
        }
        let v = pick("vpn", &[BACKEND_NM]);
        if !v.is_empty() {
            out.insert("vpn".to_string(), v);
        }
        let v = pick("radio", &[BACKEND_NM, BACKEND_IWD, BACKEND_RFKILL]);
        if !v.is_empty() {
            out.insert("radio".to_string(), v);
        }
        if avail.contains(BACKEND_NM) {
            out.insert("wwan".to_string(), BACKEND_NM.to_string());
        }
        out
    }

    pub fn status(&self) -> Result<Status, String> {
        if self.disabled() {
            return Ok(Status {
                state: "disabled".to_string(),
                disabled: true,
                connectivity: String::new(),
                backends: Vec::new(),
                effective: None,
                preferences: None,
            });
        }
        let backends = self.backend_status_list();
        let effective = self.effective_planes(&backends);
        let mut st = Status {
            state: "unavailable".to_string(),
            disabled: false,
            connectivity: String::new(),
            backends,
            effective: Some(effective),
            preferences: Some(self.preferences()),
        };
        if st.backends.iter().any(|b| b.available) {
            st.state = "available".to_string();
        }
        for kind in self.ordered_entries("wifi") {
            if kind.has_connectivity() {
                if let Ok(v) = self.nm_connectivity() {
                    if !v.is_empty() {
                        st.connectivity = v;
                        break;
                    }
                }
            }
        }
        Ok(st)
    }

    pub fn capabilities(&self) -> Result<Capabilities, String> {
        let st = self.status()?;
        Ok(Capabilities {
            backends: st.backends,
            effective: st.effective,
            preferences: st.preferences,
        })
    }

    fn nm_connectivity(&self) -> Result<String, String> {
        runtime::call(&self.inner, |reply| Command::NmConnectivity { reply })
    }

    pub fn devices(&self) -> Result<Vec<Device>, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let mut devices: Vec<Device> = Vec::new();
        let mut routes: Vec<Route> = Vec::new();
        let mut first_err: Option<String> = None;
        match runtime::call::<(Vec<Device>, Vec<Route>)>(&self.inner, |reply| {
            Command::ObserverSnapshot { reply }
        }) {
            Ok((d, r)) => {
                devices = d;
                routes = r;
            }
            Err(e) => first_err = Some(e),
        }
        for kind in self.ordered_entries("link") {
            let overlay = self.list_devices_backend(kind);
            if let Ok(ds) = overlay {
                devices = merge_devices(devices, ds, kind.name());
            }
        }
        if devices.is_empty() {
            if let Some(e) = first_err {
                return Err(e);
            }
        }
        apply_gateways(&mut devices, &routes);
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(devices)
    }

    fn list_devices_backend(&self, kind: BackendKind) -> Result<Vec<Device>, String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmListDevices { reply }),
            BackendKind::Iwd => {
                runtime::call(&self.inner, |reply| Command::IwdListDevices { reply })
            }
            BackendKind::Wpa => {
                runtime::call(&self.inner, |reply| Command::WpaListDevices { reply })
            }
            BackendKind::Networkd => {
                runtime::call(&self.inner, |reply| Command::NetworkdListDevices { reply })
            }
            BackendKind::Rfkill => Err(format!("{ERR_UNAVAILABLE}: no probe")),
        }
    }

    pub fn routes(&self) -> Result<Vec<Route>, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let (_, routes) = runtime::call::<(Vec<Device>, Vec<Route>)>(&self.inner, |reply| {
            Command::ObserverSnapshot { reply }
        })?;
        Ok(routes)
    }

    pub fn access_points(&self, device_id: &str, scan: bool) -> Result<Vec<AccessPoint>, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let dev = self.wifi_device(device_id)?;
        if let Some(kind) = self.wifi_controller_for_device(&dev) {
            match self.backend_access_points(kind, &dev, scan) {
                Ok(aps) => return Ok(aps),
                Err(e) => {
                    if !scan {
                        return Err(e);
                    }
                    if !e.contains("permission") {
                        return Err(e);
                    }
                }
            }
        }
        if scan {
            runtime::call::<()>(&self.inner, |reply| Command::ObserverScan {
                device: dev.name.clone(),
                reply,
            })?;
        }
        match runtime::call::<Vec<AccessPoint>>(&self.inner, |reply| Command::ObserverCachedAPs {
            device: dev.name.clone(),
            reply,
        }) {
            Ok(aps) => return Ok(aps),
            Err(_) => {}
        }
        Err(format!(
            "{ERR_UNSUPPORTED}: no wifi controller for device {}",
            dev.name
        ))
    }

    fn backend_access_points(
        &self,
        kind: BackendKind,
        dev: &Device,
        scan: bool,
    ) -> Result<Vec<AccessPoint>, String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmAccessPoints {
                device: dev.clone(),
                scan,
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdAccessPoints {
                device: dev.clone(),
                scan,
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaAccessPoints {
                device: dev.clone(),
                scan,
                reply,
            }),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control wifi",
                kind.name()
            )),
        }
    }

    fn wifi_device(&self, device_id: &str) -> Result<Device, String> {
        let devices = self.devices()?;
        let dev = find_device(&devices, device_id)?;
        if dev.kind != DeviceKind::Other && dev.kind != DeviceKind::Wifi {
            return Err(format!(
                "{ERR_UNSUPPORTED}: device {} is {}, not wifi",
                dev.name,
                dev.kind.as_str()
            ));
        }
        Ok(dev)
    }

    fn wifi_controller_for_device(&self, dev: &Device) -> Option<BackendKind> {
        if !dev.backend.is_empty() {
            if let Some(kind) = BackendKind::by_name(&dev.backend) {
                if kind.has_wifi() {
                    return Some(kind);
                }
            }
        }
        let pref = self.pref("wifi");
        if !pref.is_empty() && pref != "auto" && !dev.managed {
            if let Some(kind) = BackendKind::by_name(&pref) {
                if kind.has_wifi() {
                    return Some(kind);
                }
            }
        }
        None
    }

    pub fn connect_wifi(&self, req: &ConnectRequest) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        if req.ssid.is_empty() && req.bssid.is_empty() {
            return Err("ssid or bssid is required".to_string());
        }
        let dev = self.wifi_device(&req.device)?;
        let Some(kind) = self.wifi_controller_for_device(&dev) else {
            if !dev.backend.is_empty() {
                return Err(format!(
                    "{ERR_UNSUPPORTED}: backend {} cannot control wifi on {}",
                    dev.backend, dev.name
                ));
            }
            return Err(format!(
                "{ERR_UNSUPPORTED}: no wifi controller for unmanaged device {}",
                dev.name
            ));
        };
        let mut req = req.clone();
        if req.ssid.is_empty() {
            let aps = self.backend_access_points(kind, &dev, false)?;
            for ap in &aps {
                if ap.bssid == req.bssid {
                    req.ssid = ap.ssid.clone();
                    break;
                }
            }
            if req.ssid.is_empty() {
                return Err(format!("{ERR_NOT_FOUND}: access point {}", req.bssid));
            }
        }
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmConnect {
                device: dev.clone(),
                req: req.clone(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdConnect {
                device: dev.clone(),
                req: req.clone(),
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaConnect {
                device: dev.clone(),
                req: req.clone(),
                reply,
            }),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control wifi",
                kind.name()
            )),
        }
    }

    pub fn disconnect_device(&self, device_id: &str) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let devices = self.devices()?;
        let dev = find_device(&devices, device_id)?;
        self.disconnect_resolved(&dev)
    }

    fn disconnect_resolved(&self, dev: &Device) -> Result<(), String> {
        if !dev.backend.is_empty() {
            if let Some(kind) = BackendKind::by_name(&dev.backend) {
                if kind.has_wifi() {
                    return self.backend_disconnect(kind, dev);
                }
                if kind.has_profiles() {
                    if let Ok(profiles) = self.backend_profiles(kind) {
                        for p in &profiles {
                            if p.active && (p.device == dev.name || p.device == dev.id) {
                                return self.backend_deactivate_profile(kind, p);
                            }
                        }
                    }
                }
            }
        }
        if dev.kind == DeviceKind::Wifi {
            return Err(format!(
                "{ERR_UNSUPPORTED}: no wifi controller for device {}",
                dev.name
            ));
        }
        Err(format!(
            "{ERR_UNSUPPORTED}: backend {:?} cannot disconnect device {}",
            dev.backend, dev.name
        ))
    }

    fn backend_disconnect(&self, kind: BackendKind, dev: &Device) -> Result<(), String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmDisconnect {
                device: dev.clone(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdDisconnect {
                device: dev.clone(),
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaDisconnect {
                device: dev.clone(),
                reply,
            }),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control wifi",
                kind.name()
            )),
        }
    }

    fn backend_profiles(&self, kind: BackendKind) -> Result<Vec<ConnectionProfile>, String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmProfiles { reply }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdProfiles { reply }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaProfiles { reply }),
            _ => Err(format!("{ERR_UNAVAILABLE}: no probe")),
        }
    }

    fn backend_activate_profile(
        &self,
        kind: BackendKind,
        profile: &ConnectionProfile,
    ) -> Result<(), String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmActivate {
                profile: profile.clone(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdActivate {
                profile: profile.clone(),
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaActivate {
                profile: profile.clone(),
                reply,
            }),
            _ => Err(format!("{ERR_UNAVAILABLE}: no probe")),
        }
    }

    fn backend_deactivate_profile(
        &self,
        kind: BackendKind,
        profile: &ConnectionProfile,
    ) -> Result<(), String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmDeactivate {
                profile: profile.clone(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdDeactivate {
                profile: profile.clone(),
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaDeactivate {
                profile: profile.clone(),
                reply,
            }),
            _ => Err(format!("{ERR_UNAVAILABLE}: no probe")),
        }
    }

    pub fn forget_wifi(&self, device_id: &str, ssid: &str) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        if ssid.is_empty() {
            return Err("ssid is required".to_string());
        }
        let dev = self.wifi_device(device_id)?;
        let Some(kind) = self.wifi_controller_for_device(&dev) else {
            return Err(format!(
                "{ERR_UNSUPPORTED}: no wifi controller for device {}",
                dev.name
            ));
        };
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmForget {
                ssid: ssid.to_string(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdForget {
                ssid: ssid.to_string(),
                reply,
            }),
            BackendKind::Wpa => runtime::call(&self.inner, |reply| Command::WpaForget {
                device: dev.clone(),
                ssid: ssid.to_string(),
                reply,
            }),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control wifi",
                kind.name()
            )),
        }
    }

    pub fn profiles(&self) -> Result<Vec<ConnectionProfile>, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let mut out: Vec<ConnectionProfile> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for kind in self.ordered_entries("link") {
            if !kind.has_profiles() {
                continue;
            }
            let Ok(ps) = self.backend_profiles(kind) else {
                continue;
            };
            for p in ps {
                let key = format!("{}|{}|{}|{}", p.backend, p.profile_type, p.name, p.uuid);
                if seen.insert(key) {
                    out.push(p);
                }
            }
        }
        if out.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no connection profile backend available"
            ));
        }
        Ok(out)
    }

    fn find_profile(&self, id: &str) -> Result<(BackendKind, ConnectionProfile), String> {
        let profiles = self.profiles()?;
        for p in &profiles {
            if p.id == id || p.uuid == id || p.name == id || p.backend_ref == id {
                if let Some(kind) = BackendKind::by_name(&p.backend) {
                    if kind.has_profiles() {
                        return Ok((kind, p.clone()));
                    }
                }
            }
        }
        Err(format!("{ERR_NOT_FOUND}: connection profile {id:?}"))
    }

    pub fn activate_profile(&self, id: &str) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let (kind, profile) = self.find_profile(id)?;
        self.backend_activate_profile(kind, &profile)
    }

    pub fn deactivate_profile(&self, id: &str) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let (kind, profile) = self.find_profile(id)?;
        self.backend_deactivate_profile(kind, &profile)
    }

    pub fn radios(&self) -> Result<Vec<Radio>, String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let mut out: Vec<Radio> = Vec::new();
        let mut kinds_seen: HashSet<String> = HashSet::new();
        for kind in self.ordered_entries("radio") {
            if !kind.has_radio() {
                continue;
            }
            let Ok(rs) = self.backend_radios(kind) else {
                continue;
            };
            for r in rs {
                if r.backend == BACKEND_RFKILL && kinds_seen.contains(&r.kind) {
                    continue;
                }
                kinds_seen.insert(r.kind.clone());
                out.push(r);
            }
        }
        Ok(out)
    }

    fn backend_radios(&self, kind: BackendKind) -> Result<Vec<Radio>, String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmRadios { reply }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdRadios { reply }),
            BackendKind::Rfkill => self.rfkill.radios(),
            _ => Err(format!("{ERR_UNAVAILABLE}: no probe")),
        }
    }

    pub fn set_radio_power(&self, kind: &str, device: &str, powered: bool) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        let radios = self.radios()?;
        let kind_norm = kind.trim().to_lowercase();
        let pref = self.pref("radio");
        let mut fallback: Option<Radio> = None;
        let mut exact: Vec<Radio> = Vec::new();
        let mut wildcard: Vec<Radio> = Vec::new();
        for r in &radios {
            if !kind_norm.is_empty() && r.kind != kind_norm {
                continue;
            }
            let is_exact =
                !device.is_empty() && (r.device == device || r.id == device || r.name == device);
            let is_wildcard = device.is_empty() || r.device.is_empty();
            if !is_exact && !is_wildcard {
                continue;
            }
            if is_exact {
                exact.push(r.clone());
            } else {
                wildcard.push(r.clone());
            }
        }
        let mut ordered = exact;
        ordered.extend(wildcard);
        for r in &ordered {
            if !pref.is_empty() && pref != "auto" && r.backend != pref {
                if fallback.is_none() {
                    fallback = Some(r.clone());
                }
                continue;
            }
            if let Some(k) = BackendKind::by_name(&r.backend) {
                if k.has_radio() {
                    return self.backend_set_radio(k, r, powered);
                }
            }
        }
        if let Some(fb) = fallback {
            let kind_eff = if kind_norm.is_empty() {
                fb.kind.clone()
            } else {
                kind_norm.clone()
            };
            let _ = kind_eff;
            return self.set_radio_by_backend(&fb, powered);
        }
        if kind_norm == "wifi" || kind_norm == "bluetooth" || kind_norm == "wwan" {
            return Err(format!(
                "{ERR_UNSUPPORTED}: no radio backend for kind {kind_norm}"
            ));
        }
        Err(format!("{ERR_NOT_FOUND}: radio not found"))
    }

    fn set_radio_by_backend(&self, radio: &Radio, powered: bool) -> Result<(), String> {
        let Some(kind) = BackendKind::by_name(&radio.backend) else {
            return Err(format!("{ERR_NOT_FOUND}: radio backend {}", radio.backend));
        };
        if !kind.has_radio() {
            return Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control radios",
                radio.backend
            ));
        }
        self.backend_set_radio(kind, radio, powered)
    }

    fn backend_set_radio(
        &self,
        kind: BackendKind,
        radio: &Radio,
        powered: bool,
    ) -> Result<(), String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmSetRadio {
                radio: radio.clone(),
                powered,
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdSetRadio {
                radio: radio.clone(),
                powered,
                reply,
            }),
            BackendKind::Rfkill => self.rfkill.set_radio_power(radio, powered),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot control radios",
                kind.name()
            )),
        }
    }

    pub fn start_hotspot(&self, req: &HotspotRequest) -> Result<(), String> {
        if self.disabled() {
            return Err(format!("{ERR_UNAVAILABLE}: network service disabled"));
        }
        if req.ssid.is_empty() {
            return Err("ssid is required".to_string());
        }
        let dev = self.wifi_device(&req.device)?;
        if !dev.backend.is_empty() {
            if let Some(kind) = BackendKind::by_name(&dev.backend) {
                if kind.has_hotspot() {
                    return self.backend_hotspot(kind, &dev, req);
                }
            }
        }
        Err(format!(
            "{ERR_UNSUPPORTED}: backend {:?} cannot start a hotspot on {}",
            dev.backend, dev.name
        ))
    }

    fn backend_hotspot(
        &self,
        kind: BackendKind,
        dev: &Device,
        req: &HotspotRequest,
    ) -> Result<(), String> {
        match kind {
            BackendKind::Nm => runtime::call(&self.inner, |reply| Command::NmHotspot {
                device: dev.clone(),
                req: req.clone(),
                reply,
            }),
            BackendKind::Iwd => runtime::call(&self.inner, |reply| Command::IwdHotspot {
                device: dev.clone(),
                req: req.clone(),
                reply,
            }),
            _ => Err(format!(
                "{ERR_UNSUPPORTED}: backend {} cannot start a hotspot",
                kind.name()
            )),
        }
    }

    pub fn stop_hotspot(&self, device_id: &str) -> Result<(), String> {
        self.disconnect_device(device_id)
    }
}

fn merge_devices(mut base: Vec<Device>, overlay: Vec<Device>, owner: &str) -> Vec<Device> {
    for mut d in overlay {
        let idx = find_device_index(&base, &d);
        if idx < 0 {
            if d.backend.is_empty() && (d.managed || d.connected) {
                d.backend = owner.to_string();
            }
            base.push(d);
            continue;
        }
        let b = &mut base[idx as usize];
        if b.backend.is_empty() && (d.managed || d.connected) {
            b.backend = owner.to_string();
            copy_controller_fields(b, &d);
        }
        if b.state.is_empty() {
            b.state = d.state.clone();
        }
        if d.managed {
            b.managed = true;
        }
        if (b.kind == DeviceKind::Other) && d.kind != DeviceKind::Other {
            b.kind = d.kind;
        }
        if b.mac.is_empty() {
            b.mac = d.mac.clone();
        }
        if b.ssid.is_empty() {
            b.ssid = d.ssid.clone();
        }
        if b.addresses.is_none() {
            b.addresses = d.addresses.clone();
        }
        if b.dns.is_none() {
            b.dns = d.dns.clone();
        }
        if b.driver.is_empty() {
            b.driver = d.driver.clone();
        }
        if b.backend_ref.is_empty() {
            b.backend_ref = d.backend_ref.clone();
        }
        if b.id.is_empty() {
            b.id = d.id.clone();
        }
    }
    base
}

fn copy_controller_fields(dst: &mut Device, src: &Device) {
    dst.state = src.state.clone();
    dst.connected = src.connected;
    dst.ssid = src.ssid.clone();
    dst.bssid = src.bssid.clone();
    dst.signal = src.signal;
    dst.frequency = src.frequency;
    dst.powered = src.powered;
    dst.backend_ref = src.backend_ref.clone();
    dst.driver = src.driver.clone();
    dst.dns = src.dns.clone();
}

fn find_device_index(devices: &[Device], d: &Device) -> i32 {
    for (i, b) in devices.iter().enumerate() {
        if !d.name.is_empty() && b.name == d.name {
            return i as i32;
        }
        if !d.backend_ref.is_empty() && b.backend_ref == d.backend_ref {
            return i as i32;
        }
        if !d.id.is_empty() && b.id == d.id {
            return i as i32;
        }
    }
    -1
}

fn find_device(devices: &[Device], id: &str) -> Result<Device, String> {
    if id.is_empty() {
        for d in devices {
            if d.kind == DeviceKind::Wifi {
                return Ok(d.clone());
            }
        }
        return Err(format!(
            "{ERR_NOT_FOUND}: no wifi device specified and none found"
        ));
    }
    for d in devices {
        if d.id == id || d.name == id || d.backend_ref == id {
            return Ok(d.clone());
        }
    }
    Err(format!("{ERR_NOT_FOUND}: device {id:?}"))
}

fn apply_gateways(devices: &mut [Device], routes: &[Route]) {
    for r in routes {
        if r.gateway.is_empty() || r.device.is_empty() {
            continue;
        }
        if r.destination != "default" && r.destination != "0.0.0.0/0" && r.destination != "::/0" {
            continue;
        }
        for d in devices.iter_mut() {
            if d.name == r.device && d.gateway.is_empty() {
                d.gateway = r.gateway.clone();
            }
        }
    }
}
