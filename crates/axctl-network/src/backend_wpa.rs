//! wpa_supplicant control-socket backend, ported from Go
//! `pkg/network/backend_wpa.go`.

use std::collections::HashMap;
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use crate::observer::dbm_to_percent;
use crate::rfkill::go_errno;
use crate::types::{
    AccessPoint, ConnectRequest, ConnectionProfile, Device, DeviceKind, ERR_NOT_FOUND,
    ERR_PERMISSION, ERR_UNAVAILABLE, ERR_UNSUPPORTED, Event,
};

pub const BACKEND_WPA: &str = "wpa_supplicant";

#[derive(Clone)]
pub struct WpaBackend {
    pub control_dir: String,
    pub runtime_dir: String,
    counter: Arc<AtomicU64>,
}

struct TempSocketPath {
    path: String,
}

impl TempSocketPath {
    fn path(&self) -> &str {
        &self.path
    }
}

impl Drop for TempSocketPath {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

impl Default for WpaBackend {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl WpaBackend {
    pub fn new(control_dir: Option<String>, runtime_dir: Option<String>) -> Self {
        let control_dir = control_dir
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/run/wpa_supplicant".to_string());
        let runtime_dir = runtime_dir
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::env::var("XDG_RUNTIME_DIR")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| std::env::temp_dir().to_string_lossy().into_owned());
        Self {
            control_dir,
            runtime_dir,
            counter: Arc::new(AtomicU64::new(0)),
        }
    }

    fn sockets(&self) -> Result<Vec<String>, String> {
        let rd = std::fs::read_dir(&self.control_dir)
            .map_err(|e| format!("open {}: {}", self.control_dir, go_errno(&e)))?;
        let mut out: Vec<String> = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "wpa_supplicant" {
                continue;
            }
            out.push(
                Path::new(&self.control_dir)
                    .join(&name)
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        out.sort();
        Ok(out)
    }

    pub fn probe(&self) -> Result<(), String> {
        let socks = self
            .sockets()
            .map_err(|e| format!("{ERR_UNAVAILABLE}: {}: {e}", self.control_dir))?;
        if socks.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant control sockets in {}",
                self.control_dir
            ));
        }
        for s in &socks {
            if self.request(s, "STATUS").is_ok() {
                return Ok(());
            }
        }
        Err(format!(
            "{ERR_PERMISSION}: wpa_supplicant control socket not accessible (permissions?)"
        ))
    }

    fn local_path(&self, iface: &str) -> String {
        let n = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let base = Path::new(iface)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!(
            "{}/axctl-wpa-{}-{}-{}.sock",
            self.runtime_dir.trim_end_matches('/'),
            unsafe { libc::getpid() },
            n,
            sanitize_socket_part(&base)
        )
    }

    fn dial(&self, socket_path: &str) -> Result<(UnixDatagram, TempSocketPath), String> {
        let local = TempSocketPath {
            path: self.local_path(socket_path),
        };
        let _ = std::fs::remove_file(local.path());
        let conn = UnixDatagram::bind(local.path())
            .map_err(|e| format!("bind {}: {}", local.path(), go_errno(&e)))?;
        conn.set_read_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| go_errno(&e))?;
        conn.set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(|e| go_errno(&e))?;
        conn.connect(socket_path)
            .map_err(|e| format!("connect {}: {}", socket_path, go_errno(&e)))?;
        Ok((conn, local))
    }

    pub fn request(&self, socket_path: &str, cmd: &str) -> Result<String, String> {
        let (conn, _local) = self.dial(socket_path)?;
        let result = request_on_conn(&conn, cmd);
        drop(conn);
        result
    }

    fn socket_for_device(&self, device: &Device) -> String {
        if !device.backend_ref.is_empty() && device.backend_ref.contains('/') {
            return device.backend_ref.clone();
        }
        if !device.name.is_empty() {
            return Path::new(&self.control_dir)
                .join(&device.name)
                .to_string_lossy()
                .into_owned();
        }
        String::new()
    }

    pub fn list_devices(&self) -> Result<Vec<Device>, String> {
        self.probe()?;
        let socks = self.sockets()?;
        let mut out: Vec<Device> = Vec::new();
        for s in &socks {
            let Ok(status) = self.request(s, "STATUS") else {
                continue;
            };
            let m = parse_key_values(&status);
            let state = m.get("wpa_state").cloned().unwrap_or_default();
            let name = Path::new(s)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut d = Device {
                id: name.clone(),
                name: name.clone(),
                kind: DeviceKind::Wifi,
                backend: BACKEND_WPA.to_string(),
                backend_ref: s.clone(),
                managed: true,
                state: state.to_lowercase(),
                connected: state == "COMPLETED",
                ssid: m.get("ssid").cloned().unwrap_or_default(),
                bssid: m.get("bssid").cloned().unwrap_or_default(),
                ..Default::default()
            };
            if let Some(f) = m.get("freq") {
                if let Ok(v) = f.parse::<i32>() {
                    d.frequency = v;
                }
            }
            if let Some(ip) = m.get("ip_address") {
                if !ip.is_empty() {
                    d.addresses = Some(vec![ip.clone()]);
                }
            }
            out.push(d);
        }
        Ok(out)
    }

    fn list_networks(&self, socket: &str) -> Result<Vec<WpaNetwork>, String> {
        let resp = self.request(socket, "LIST_NETWORKS")?;
        let mut out = Vec::new();
        for line in resp.trim().lines() {
            if line.is_empty() || line.starts_with("network id") {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 2 {
                continue;
            }
            out.push(WpaNetwork {
                id: parts[0].to_string(),
                ssid: parts[1].to_string(),
                bssid: parts.get(2).copied().unwrap_or_default().to_string(),
                flags: parts.get(3).copied().unwrap_or_default().to_string(),
            });
        }
        Ok(out)
    }

    fn scan_results(&self, socket: &str) -> Result<Vec<AccessPoint>, String> {
        let resp = self.request(socket, "SCAN_RESULTS")?;
        let dev_name = Path::new(socket)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut out = Vec::new();
        for line in resp.trim().lines() {
            if line.is_empty() || line.starts_with("bssid") {
                continue;
            }
            let ap = parse_scan_line(&dev_name, line);
            out.push(ap);
        }
        Ok(out)
    }

    pub fn access_points(&self, device: &Device, scan: bool) -> Result<Vec<AccessPoint>, String> {
        let socket = self.socket_for_device(device);
        if socket.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant socket for device {}",
                device.name
            ));
        }
        if scan {
            let resp = self.request(&socket, "SCAN").map_err(|e| format!("{e}"))?;
            if resp.trim().starts_with("FAIL") {
                return Err(format!(
                    "{ERR_PERMISSION}: wpa_supplicant SCAN failed: {}",
                    resp.trim()
                ));
            }
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            while std::time::Instant::now() < deadline {
                match self.scan_results(&socket) {
                    Ok(aps) if !aps.is_empty() => break,
                    _ => {}
                }
                std::thread::sleep(Duration::from_millis(400));
            }
        }
        let mut aps = self.scan_results(&socket)?;
        let mut saved: HashMap<String, bool> = HashMap::new();
        if let Ok(nets) = self.list_networks(&socket) {
            for n in &nets {
                saved.insert(n.ssid.clone(), true);
            }
        }
        for ap in &mut aps {
            ap.saved = saved.get(&ap.ssid).copied().unwrap_or(false);
            if !device.bssid.is_empty() && ap.bssid == device.bssid {
                ap.connected = true;
            }
        }
        Ok(aps)
    }

    pub fn connect_wifi(&self, device: &Device, req: &ConnectRequest) -> Result<(), String> {
        let socket = self.socket_for_device(device);
        if socket.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant socket for device {}",
                device.name
            ));
        }
        let nets = self.list_networks(&socket)?;
        for n in &nets {
            if n.ssid == req.ssid {
                wpa_ok(&self.request(&socket, &format!("ENABLE_NETWORK {}", n.id))?)?;
                let resp = self.request(&socket, &format!("SELECT_NETWORK {}", n.id))?;
                return wpa_ok(&resp);
            }
        }
        if req.password.is_empty() {
            let aps = self.scan_results(&socket).unwrap_or_default();
            for ap in &aps {
                if ap.ssid == req.ssid && ap.security != "open" && !req.hidden {
                    return Err(format!(
                        "{ERR_UNSUPPORTED}: no saved wpa_supplicant network for {:?} and a password is required",
                        req.ssid
                    ));
                }
            }
            if !req.hidden && !aps.is_empty() {
                if !aps.iter().any(|ap| ap.ssid == req.ssid) {
                    return Err(format!(
                        "{ERR_NOT_FOUND}: network {:?} not found; run a scan first",
                        req.ssid
                    ));
                }
            }
        }
        let resp = self.request(&socket, "ADD_NETWORK")?;
        wpa_ok(&resp)?;
        let id = resp.trim().to_string();
        if id.parse::<i64>().is_err() {
            return Err(format!("unexpected ADD_NETWORK reply {resp:?}"));
        }
        wpa_ok(&self.request(
            &socket,
            &format!("SET_NETWORK {id} ssid {}", wpa_quote(&req.ssid)),
        )?)?;
        if !req.password.is_empty() {
            wpa_ok(&self.request(
                &socket,
                &format!("SET_NETWORK {id} psk {}", wpa_quote(&req.password)),
            )?)?;
        } else {
            wpa_ok(&self.request(&socket, &format!("SET_NETWORK {id} key_mgmt NONE"))?)?;
        }
        let resp = self.request(&socket, &format!("SELECT_NETWORK {id}"))?;
        wpa_ok(&resp)
    }

    pub fn disconnect_device(&self, device: &Device) -> Result<(), String> {
        let socket = self.socket_for_device(device);
        if socket.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant socket for device {}",
                device.name
            ));
        }
        let resp = self.request(&socket, "DISCONNECT")?;
        wpa_ok(&resp)
    }

    pub fn forget_wifi(&self, device: &Device, ssid: &str) -> Result<(), String> {
        let socket = self.socket_for_device(device);
        if socket.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant socket for device {}",
                device.name
            ));
        }
        let nets = self.list_networks(&socket)?;
        for n in &nets {
            if n.ssid == ssid || n.id == ssid {
                let resp = self.request(&socket, &format!("REMOVE_NETWORK {}", n.id))?;
                return wpa_ok(&resp);
            }
        }
        Err(format!(
            "{ERR_NOT_FOUND}: no saved wpa_supplicant network for {ssid:?}"
        ))
    }

    pub fn profiles(&self) -> Result<Vec<ConnectionProfile>, String> {
        let socks = self.sockets()?;
        let mut out: Vec<ConnectionProfile> = Vec::new();
        for s in &socks {
            let Ok(nets) = self.list_networks(s) else {
                continue;
            };
            let status = self
                .request(s, "STATUS")
                .map(|r| parse_key_values(&r))
                .unwrap_or_default();
            let dev_name = Path::new(s)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            for n in &nets {
                out.push(ConnectionProfile {
                    id: n.id.clone(),
                    uuid: String::new(),
                    name: n.ssid.clone(),
                    profile_type: "802-11-wireless".to_string(),
                    backend: BACKEND_WPA.to_string(),
                    backend_ref: format!("{s}|{}", n.id),
                    device: dev_name.clone(),
                    active: status.get("ssid").map(|v| v == &n.ssid).unwrap_or(false)
                        && status
                            .get("wpa_state")
                            .map(|v| v == "COMPLETED")
                            .unwrap_or(false),
                });
            }
        }
        Ok(out)
    }

    pub fn activate_profile(&self, profile: &ConnectionProfile) -> Result<(), String> {
        let (socket, id) = split_wpa_ref(&profile.backend_ref).ok_or_else(|| {
            format!(
                "{ERR_UNAVAILABLE}: invalid wpa_supplicant profile reference {:?}",
                profile.backend_ref
            )
        })?;
        wpa_ok(&self.request(&socket, &format!("ENABLE_NETWORK {id}"))?)?;
        let resp = self.request(&socket, &format!("SELECT_NETWORK {id}"))?;
        wpa_ok(&resp)
    }

    pub fn deactivate_profile(&self, profile: &ConnectionProfile) -> Result<(), String> {
        let socket = match split_wpa_ref(&profile.backend_ref) {
            Some((socket, _)) => socket,
            None => self.socket_for_device(&Device {
                name: profile.device.clone(),
                ..Default::default()
            }),
        };
        let resp = self.request(&socket, "DISCONNECT")?;
        wpa_ok(&resp)
    }

    pub fn watch(
        &self,
        emit: Arc<dyn Fn(Event) + Send + Sync>,
        shutdown: Arc<AtomicBool>,
    ) -> Result<(), String> {
        let socks = self.sockets()?;
        if socks.is_empty() {
            return Err(format!(
                "{ERR_UNAVAILABLE}: no wpa_supplicant control sockets"
            ));
        }
        let mut handles = Vec::new();
        for s in socks {
            let emit = emit.clone();
            let shutdown = shutdown.clone();
            let backend = self.clone();
            handles.push(std::thread::spawn(move || {
                let mut backoff = Duration::from_secs(1);
                loop {
                    if shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    let started = std::time::Instant::now();
                    let _ = backend.watch_socket(&s, &emit, &shutdown);
                    if shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    if started.elapsed() > Duration::from_secs(30) {
                        backoff = Duration::from_secs(1);
                    }
                    sleep_while_shutdown(&shutdown, backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }));
        }
        for h in handles {
            let _ = h.join();
        }
        if shutdown.load(Ordering::SeqCst) {
            return Err("context canceled".to_string());
        }
        Err(ERR_UNAVAILABLE.to_string())
    }

    fn watch_socket(
        &self,
        socket: &str,
        emit: &Arc<dyn Fn(Event) + Send + Sync>,
        shutdown: &AtomicBool,
    ) -> Result<(), String> {
        let emit_fn: &dyn Fn(Event) = emit.as_ref();
        let emit = emit_fn;
        let (conn, _local) = self.dial(socket)?;
        let result = (|| -> Result<(), String> {
            let resp = request_on_conn(&conn, "ATTACH")?;
            if resp.trim() != "OK" {
                return Err(format!("{ERR_PERMISSION}: wpa_supplicant ATTACH refused"));
            }
            conn.set_read_timeout(Some(Duration::from_millis(200)))
                .map_err(|e| go_errno(&e))?;
            let mut buf = [0u8; 4096];
            loop {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                match conn.recv(&mut buf) {
                    Ok(n) => {
                        let msg = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let typ = if msg.contains("CTRL-EVENT-SCAN-RESULTS") {
                            "wifi-scan-done"
                        } else if msg.contains("CTRL-EVENT-CONNECTED")
                            || msg.contains("CTRL-EVENT-DISCONNECTED")
                        {
                            "connection-changed"
                        } else {
                            "device-changed"
                        };
                        let dev_name = Path::new(socket)
                            .file_name()
                            .map(|f| f.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        emit(Event {
                            event_type: typ.to_string(),
                            device: dev_name,
                            backend: BACKEND_WPA.to_string(),
                        });
                    }
                    Err(e) => {
                        if shutdown.load(Ordering::SeqCst) {
                            break;
                        }
                        if e.kind() == io::ErrorKind::WouldBlock
                            || e.kind() == io::ErrorKind::TimedOut
                        {
                            continue;
                        }
                        return Err(go_errno(&e));
                    }
                }
            }
            let _ = request_on_conn(&conn, "DETACH");
            Ok(())
        })();
        drop(conn);
        result
    }
}

fn sleep_while_shutdown(shutdown: &AtomicBool, duration: Duration) {
    let started = std::time::Instant::now();
    while started.elapsed() < duration {
        if shutdown.load(Ordering::SeqCst) {
            return;
        }
        let remaining = duration.saturating_sub(started.elapsed());
        std::thread::sleep(remaining.min(Duration::from_millis(200)));
    }
}

struct WpaNetwork {
    id: String,
    ssid: String,
    #[allow(dead_code)]
    bssid: String,
    #[allow(dead_code)]
    flags: String,
}

fn parse_key_values(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in s.lines() {
        if let Some((k, v)) = line.split_once('=') {
            out.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    out
}

fn parse_scan_line(dev_name: &str, line: &str) -> AccessPoint {
    // Fields: bssid, frequency, signal-mbm, flags, ssid (rest of line).
    let mut fields: Vec<String> = Vec::new();
    let mut rest = line;
    for _ in 0..4 {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        match trimmed.find([' ', '\t']) {
            Some(idx) => {
                fields.push(trimmed[..idx].to_string());
                rest = &trimmed[idx..];
            }
            None => {
                fields.push(trimmed.to_string());
                rest = "";
                break;
            }
        }
    }
    while fields.len() < 4 {
        fields.push(String::new());
    }
    let ssid = rest.trim().to_string();
    let freq: i32 = fields[1].parse().unwrap_or(0);
    let sig_dbm: i32 = fields[2].parse().unwrap_or(0);
    AccessPoint {
        device: dev_name.to_string(),
        ssid: ssid.clone(),
        bssid: fields[0].clone(),
        frequency: freq,
        signal: dbm_to_percent(sig_dbm),
        security: wpa_security(&fields[3]),
        hidden: ssid.is_empty(),
        signal_dbm: if sig_dbm != 0 { Some(sig_dbm) } else { None },
        ..Default::default()
    }
}

fn wpa_security(flags: &str) -> String {
    if flags.contains("WPA2-EAP") || flags.contains("WPA-EAP") {
        "wpa-eap".to_string()
    } else if flags.contains("WPA2-PSK") {
        "wpa2-psk".to_string()
    } else if flags.contains("WPA-PSK") {
        "wpa-psk".to_string()
    } else if flags.contains("WEP") {
        "wep".to_string()
    } else if flags.is_empty() || flags.contains("[ESS]") {
        "open".to_string()
    } else {
        "unknown".to_string()
    }
}

fn wpa_quote(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn wpa_ok(resp: &str) -> Result<(), String> {
    if resp.trim().starts_with("FAIL") {
        return Err(format!("wpa_supplicant command failed: {}", resp.trim()));
    }
    Ok(())
}

fn split_wpa_ref(reference: &str) -> Option<(String, String)> {
    let (socket, id) = reference.split_once('|')?;
    Some((socket.to_string(), id.to_string()))
}

fn request_on_conn(conn: &UnixDatagram, cmd: &str) -> Result<String, String> {
    conn.send(cmd.as_bytes()).map_err(|e| go_errno(&e))?;
    let mut buf = vec![0u8; 8192];
    let n = conn.recv(&mut buf).map_err(|e| go_errno(&e))?;
    Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
}

fn sanitize_socket_part(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[allow(dead_code)]
fn _unused(_: &PathBuf) {}
