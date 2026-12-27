//! NetworkManager backend over the system bus, ported from Go
//! `pkg/network/backend_nm.go`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedObjectPath, OwnedVariant};
use zbus::{Connection, Proxy};

use crate::dbusutil::{
    Props, nm_device_kind, nm_device_state_name, prop_bool, prop_bytes, prop_path, prop_paths,
    prop_string, prop_uint8, prop_uint32, uint32_ipv4, variant,
};
use crate::runtime::map_dbus_error;
use crate::types::{
    AccessPoint, ConnectRequest, ConnectionProfile, Device, DeviceKind, ERR_NOT_FOUND,
    ERR_UNAVAILABLE, ERR_UNSUPPORTED, HotspotRequest, Radio,
};

pub const NM_DEST: &str = "org.freedesktop.NetworkManager";
const NM_MANAGER_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const NM_MANAGER_IFACE: &str = "org.freedesktop.NetworkManager";
const NM_DEVICE_IFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_WIRELESS_IFACE: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const NM_AP_IFACE: &str = "org.freedesktop.NetworkManager.AccessPoint";
const NM_SETTINGS_IFACE: &str = "org.freedesktop.NetworkManager.Settings";
const NM_CONN_IFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const NM_ACTIVE_IFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const NM_IP4_IFACE: &str = "org.freedesktop.NetworkManager.IP4Config";
const NM_IP6_IFACE: &str = "org.freedesktop.NetworkManager.IP6Config";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

async fn proxy<'a>(
    conn: &'a Connection,
    path: &str,
    iface: &'static str,
) -> Result<Proxy<'a>, String> {
    Proxy::new(conn, NM_DEST, path.to_string(), iface)
        .await
        .map_err(|e| map_dbus_error(&e))
}

async fn call<R>(
    conn: &Connection,
    path: &str,
    iface: &'static str,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<R, String>
where
    R: for<'d> zbus::wire::DynamicDeserialize<'d>,
{
    let proxy = proxy(conn, path, iface).await?;
    match proxy
        .call_with_flags(method, MethodFlags::NO_AUTO_START, body)
        .await
    {
        Ok(Some(v)) => Ok(v),
        Ok(None) => Err("missing reply".to_string()),
        Err(e) => Err(map_dbus_error(&e)),
    }
}

async fn call_void(
    conn: &Connection,
    path: &str,
    iface: &'static str,
    method: &str,
    body: &(impl serde::Serialize + zbus::DynamicType),
) -> Result<(), String> {
    let proxy = proxy(conn, path, iface).await?;
    let _: Option<()> = proxy
        .call_with_flags(method, MethodFlags::NO_AUTO_START, body)
        .await
        .map_err(|e| map_dbus_error(&e))?;
    Ok(())
}

async fn get_all(conn: &Connection, path: &str, iface: &str) -> Result<Props, String> {
    call(conn, path, PROPS_IFACE, "GetAll", &(iface,)).await
}

async fn get_all_or_empty(conn: &Connection, path: &str, iface: &str) -> Props {
    get_all(conn, path, iface).await.unwrap_or_default()
}

fn has_owner_error_name(err: &zbus::Error) -> bool {
    matches!(err, zbus::Error::FDO(f) if matches!(&**f, zbus::fdo::Error::NameHasNoOwner(_)))
        || matches!(err, zbus::Error::MethodError(n, _, _) if n.as_str() == "org.freedesktop.DBus.Error.NameHasNoOwner")
}

pub async fn has_owner(conn: &Connection) -> bool {
    let proxy = match Proxy::new(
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
        .call_with_flags("GetNameOwner", MethodFlags::NO_AUTO_START, &(NM_DEST,))
        .await;
    match result {
        Ok(Some(owner)) => !owner.is_empty(),
        Ok(None) => false,
        Err(e) => {
            let _ = has_owner_error_name(&e);
            false
        }
    }
}

pub async fn probe(conn: &Connection) -> Result<(), String> {
    if !has_owner(conn).await {
        return Err(format!(
            "{ERR_UNAVAILABLE}: {NM_DEST} has no owner on the system bus"
        ));
    }
    Ok(())
}

pub async fn list_devices(conn: &Connection) -> Result<Vec<Device>, String> {
    probe(conn).await?;
    let paths: Vec<OwnedObjectPath> =
        call(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE, "GetDevices", &()).await?;
    let mut out: Vec<Device> = Vec::new();
    for path in &paths {
        let path_s = path.to_string();
        let Ok(props) = get_all(conn, &path_s, NM_DEVICE_IFACE).await else {
            continue;
        };
        let iface = prop_string(&props, "Interface");
        let typ = prop_uint32(&props, "Type");
        let state = prop_uint32(&props, "State");
        let mut d = Device {
            id: iface.clone(),
            name: iface.clone(),
            kind: nm_device_kind(typ),
            backend: "networkmanager".to_string(),
            backend_ref: path_s.clone(),
            managed: prop_bool(&props, "Managed"),
            state: nm_device_state_name(state).to_string(),
            mac: prop_string(&props, "HwAddress"),
            driver: prop_string(&props, "Driver"),
            connected: state == 100,
            ..Default::default()
        };
        if d.id.is_empty() {
            d.id = path_s.clone();
        }
        if d.driver.to_lowercase().contains("bluez") {
            d.kind = DeviceKind::Bluetooth;
        }
        let active = prop_path(&props, "ActiveConnection");
        if active != "/" && !active.is_empty() {
            enrich_active(conn, &active, &mut d).await;
        }
        if d.kind == DeviceKind::Wifi {
            enrich_wireless(conn, &path_s, &mut d).await;
        }
        out.push(d);
    }
    Ok(out)
}

async fn enrich_ap(conn: &Connection, ap_path: &str, d: &mut Device, fill_identity: bool) {
    let props = get_all_or_empty(conn, ap_path, NM_AP_IFACE).await;
    if fill_identity || d.ssid.is_empty() {
        d.ssid = String::from_utf8_lossy(&prop_bytes(&props, "Ssid"))
            .trim_end_matches('\0')
            .to_string();
        d.bssid = prop_string(&props, "HwAddress");
        d.frequency = prop_uint32(&props, "Frequency") as i32;
        let s = prop_uint8(&props, "Strength") as i32;
        d.signal = Some(s);
    }
}

async fn enrich_active(conn: &Connection, active_path: &str, d: &mut Device) {
    let props = get_all_or_empty(conn, active_path, NM_ACTIVE_IFACE).await;
    let specific = prop_path(&props, "SpecificObject");
    if specific != "/" {
        enrich_ap(conn, &specific, d, true).await;
    }
    let ip4 = prop_path(&props, "Ip4Config");
    if ip4 != "/" {
        let cfg = get_all_or_empty(conn, &ip4, NM_IP4_IFACE).await;
        let addrs = parse_nm_addresses(&cfg);
        if !addrs.is_empty() {
            d.addresses = Some(addrs);
        }
        let dns = parse_nm_nameservers(&cfg);
        if !dns.is_empty() {
            d.dns = Some(dns);
        }
    }
    let ip6 = prop_path(&props, "Ip6Config");
    if ip6 != "/" {
        let cfg = get_all_or_empty(conn, &ip6, NM_IP6_IFACE).await;
        let addrs = parse_nm_addresses(&cfg);
        if !addrs.is_empty() {
            d.addresses.get_or_insert_with(Vec::new).extend(addrs);
        }
    }
}

fn parse_nm_addresses(cfg: &Props) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(v) = cfg.get("AddressData") {
        if let zbus::wire::Variant::Array(array) = &**v {
            for item in array.inner() {
                let zbus::wire::Variant::Dict(dict) = item else {
                    continue;
                };
                let entries: HashMap<String, OwnedVariant> = dict
                    .iter()
                    .filter_map(|(k, val)| match k {
                        zbus::wire::Variant::Str(s) => OwnedVariant::try_from(val.clone())
                            .ok()
                            .map(|ov| (s.to_string(), ov)),
                        _ => None,
                    })
                    .collect();
                let ip = prop_string(&entries, "ip");
                let prefix = prop_uint32(&entries, "prefix");
                if !ip.is_empty() && prefix != 0 {
                    out.push(format!("{ip}/{prefix}"));
                } else if !ip.is_empty() {
                    out.push(ip);
                }
            }
            return out;
        }
    }
    if let Some(zbus::wire::Variant::Array(array)) = cfg.get("Addresses").map(|v| &**v) {
        for item in array.inner() {
            if let zbus::wire::Variant::Array(inner) = item {
                let vals: Vec<u32> = inner
                    .inner()
                    .iter()
                    .filter_map(|i| match i {
                        zbus::wire::Variant::U32(x) => Some(*x),
                        _ => None,
                    })
                    .collect();
                if vals.len() >= 2 {
                    out.push(format!("{}/{}", uint32_ipv4(vals[0]), vals[1]));
                }
            }
        }
    }
    out
}

fn parse_nm_nameservers(cfg: &Props) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(zbus::wire::Variant::Array(array)) = cfg.get("Nameservers").map(|v| &**v) {
        for item in array.inner() {
            if let zbus::wire::Variant::U32(n) = item {
                out.push(uint32_ipv4(*n));
            }
        }
    }
    out
}

async fn enrich_wireless(conn: &Connection, path: &str, d: &mut Device) {
    let props = get_all_or_empty(conn, path, NM_WIRELESS_IFACE).await;
    let ap = prop_path(&props, "ActiveAccessPoint");
    if ap != "/" && d.ssid.is_empty() {
        enrich_ap(conn, &ap, d, false).await;
    }
}

pub async fn access_points(
    conn: &Connection,
    device: &Device,
    scan: bool,
) -> Result<Vec<AccessPoint>, String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    let ap_paths: Vec<OwnedObjectPath> = if scan {
        call_void(
            conn,
            &dev_path,
            NM_WIRELESS_IFACE,
            "RequestScan",
            &(HashMap::<String, OwnedVariant>::new(),),
        )
        .await?;
        poll_aps(conn, &dev_path).await
    } else {
        call(
            conn,
            &dev_path,
            NM_WIRELESS_IFACE,
            "GetAllAccessPoints",
            &(),
        )
        .await?
    };
    let saved = saved_ssids(conn).await;
    let mut out: Vec<AccessPoint> = Vec::new();
    for p in &ap_paths {
        let p_s = p.to_string();
        let Ok(props) = get_all(conn, &p_s, NM_AP_IFACE).await else {
            continue;
        };
        let ssid = String::from_utf8_lossy(&prop_bytes(&props, "Ssid"))
            .trim_end_matches('\0')
            .to_string();
        let bssid = prop_string(&props, "HwAddress");
        let mut ap = AccessPoint {
            device: device.name.clone(),
            ssid: ssid.clone(),
            bssid: bssid.clone(),
            signal: prop_uint8(&props, "Strength") as i32,
            frequency: prop_uint32(&props, "Frequency") as i32,
            security: nm_ap_security(&props),
            saved: saved.contains(&ssid),
            hidden: ssid.is_empty(),
            backend_ref: p_s.clone(),
            ..Default::default()
        };
        if !device.bssid.is_empty() && ap.bssid == device.bssid {
            ap.connected = true;
        }
        out.push(ap);
    }
    Ok(out)
}

async fn poll_aps(conn: &Connection, dev_path: &str) -> Vec<OwnedObjectPath> {
    let mut last: Vec<OwnedObjectPath> = Vec::new();
    let mut stable = 0;
    for _ in 0..16 {
        if let Ok(paths) = call::<Vec<OwnedObjectPath>>(
            conn,
            dev_path,
            NM_WIRELESS_IFACE,
            "GetAllAccessPoints",
            &(),
        )
        .await
        {
            if paths.len() == last.len() {
                stable += 1;
                if stable >= 2 {
                    return paths;
                }
            } else {
                stable = 0;
            }
            last = paths;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    last
}

fn nm_ap_security(props: &Props) -> String {
    if prop_uint32(props, "RsnFlags") != 0 {
        "wpa2-psk".to_string()
    } else if prop_uint32(props, "WpaFlags") != 0 {
        "wpa-psk".to_string()
    } else {
        "open".to_string()
    }
}

async fn list_connection_paths(conn: &Connection) -> Result<Vec<OwnedObjectPath>, String> {
    call(
        conn,
        NM_SETTINGS_PATH,
        NM_SETTINGS_IFACE,
        "ListConnections",
        &(),
    )
    .await
}

async fn get_settings(conn: &Connection, path: &str) -> Result<HashMap<String, Props>, String> {
    call(conn, path, NM_CONN_IFACE, "GetSettings", &()).await
}

async fn saved_ssids(conn: &Connection) -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(paths) = list_connection_paths(conn).await else {
        return out;
    };
    for p in &paths {
        let Ok(settings) = get_settings(conn, &p.to_string()).await else {
            continue;
        };
        if let Some(conn_sec) = settings.get("connection") {
            if prop_string(conn_sec, "type") != "802-11-wireless" {
                continue;
            }
        }
        if let Some(w) = settings.get("802-11-wireless") {
            let ssid = String::from_utf8_lossy(&prop_bytes(w, "ssid"))
                .trim_end_matches('\0')
                .to_string();
            if !ssid.is_empty() {
                out.insert(ssid);
            }
        }
    }
    out
}

async fn find_saved_connection(conn: &Connection, ssid: &str) -> Option<String> {
    let paths = list_connection_paths(conn).await.ok()?;
    for p in &paths {
        let p_s = p.to_string();
        let Ok(settings) = get_settings(conn, &p_s).await else {
            continue;
        };
        let Some(conn_sec) = settings.get("connection") else {
            continue;
        };
        if prop_string(conn_sec, "type") != "802-11-wireless" {
            continue;
        }
        if prop_string(conn_sec, "uuid") == ssid || prop_string(conn_sec, "id") == ssid {
            return Some(p_s);
        }
        if let Some(w) = settings.get("802-11-wireless") {
            let s = String::from_utf8_lossy(&prop_bytes(w, "ssid"))
                .trim_end_matches('\0')
                .to_string();
            if s == ssid {
                return Some(p_s);
            }
        }
    }
    None
}

async fn ap_path_for_ssid(
    conn: &Connection,
    device: &Device,
    ssid: &str,
    bssid: &str,
) -> Result<String, String> {
    let Ok(aps) = access_points(conn, device, false).await else {
        return Ok("/".to_string());
    };
    for ap in &aps {
        if !bssid.is_empty() && ap.bssid == bssid {
            return Ok(ap.backend_ref.clone());
        }
        if ap.ssid == ssid {
            return Ok(ap.backend_ref.clone());
        }
    }
    Ok("/".to_string())
}

fn nm_wifi_settings(ssid: &str, password: &str) -> HashMap<String, HashMap<String, OwnedVariant>> {
    let mut wireless: HashMap<String, OwnedVariant> = HashMap::new();
    wireless.insert("ssid".to_string(), variant(ssid.as_bytes().to_vec()));
    wireless.insert("mode".to_string(), variant("infrastructure".to_string()));
    let mut settings: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
    let mut connection: HashMap<String, OwnedVariant> = HashMap::new();
    connection.insert("id".to_string(), variant(ssid.to_string()));
    connection.insert("type".to_string(), variant("802-11-wireless".to_string()));
    connection.insert("autoconnect".to_string(), variant(true));
    settings.insert("connection".to_string(), connection);
    settings.insert("802-11-wireless".to_string(), wireless);
    let mut ipv4: HashMap<String, OwnedVariant> = HashMap::new();
    ipv4.insert("method".to_string(), variant("auto".to_string()));
    settings.insert("ipv4".to_string(), ipv4);
    let mut ipv6: HashMap<String, OwnedVariant> = HashMap::new();
    ipv6.insert("method".to_string(), variant("auto".to_string()));
    settings.insert("ipv6".to_string(), ipv6);
    if !password.is_empty() {
        let mut sec: HashMap<String, OwnedVariant> = HashMap::new();
        sec.insert("key-mgmt".to_string(), variant("wpa-psk".to_string()));
        sec.insert("psk".to_string(), variant(password.to_string()));
        settings.insert("802-11-wireless-security".to_string(), sec);
    }
    settings
}

async fn activate(
    conn: &Connection,
    conn_path: &str,
    dev_path: &str,
    specific: &str,
) -> Result<String, String> {
    let active: OwnedObjectPath = call(
        conn,
        NM_MANAGER_PATH,
        NM_MANAGER_IFACE,
        "ActivateConnection",
        &(
            OwnedObjectPath::try_from(conn_path.to_string()).map_err(|e| e.to_string())?,
            OwnedObjectPath::try_from(dev_path.to_string()).map_err(|e| e.to_string())?,
            OwnedObjectPath::try_from(specific.to_string()).map_err(|e| e.to_string())?,
        ),
    )
    .await?;
    Ok(active.to_string())
}

async fn add_and_activate(
    conn: &Connection,
    settings: &HashMap<String, HashMap<String, OwnedVariant>>,
    dev_path: &str,
    specific: &str,
) -> Result<String, String> {
    let proxy = proxy(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE).await?;
    let dev = OwnedObjectPath::try_from(dev_path.to_string()).map_err(|e| e.to_string())?;
    let spec = OwnedObjectPath::try_from(specific.to_string()).map_err(|e| e.to_string())?;
    let result: Option<(OwnedObjectPath, OwnedObjectPath)> = proxy
        .call_with_flags(
            "AddAndActivateConnection",
            MethodFlags::NO_AUTO_START,
            &(settings, dev, spec),
        )
        .await
        .map_err(|e| map_dbus_error(&e))?;
    Ok(result.map(|(a, _)| a.to_string()).unwrap_or_default())
}

pub async fn connect_wifi(
    conn: &Connection,
    device: &Device,
    req: &ConnectRequest,
) -> Result<(), String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    if let Some(saved) = find_saved_connection(conn, &req.ssid).await {
        let specific = ap_path_for_ssid(conn, device, &req.ssid, &req.bssid).await?;
        activate(conn, &saved, &dev_path, &specific).await?;
        return Ok(());
    }
    let aps = access_points(conn, device, false).await.unwrap_or_default();
    let mut security = "open".to_string();
    let mut found = false;
    for ap in &aps {
        if ap.ssid == req.ssid || (!req.bssid.is_empty() && ap.bssid == req.bssid) {
            security = ap.security.clone();
            found = true;
            break;
        }
    }
    if req.password.is_empty() && security != "open" {
        if found {
            return Err(format!(
                "{ERR_UNSUPPORTED}: no saved connection for {:?} and a password is required",
                req.ssid
            ));
        }
        if !req.hidden {
            return Err(format!(
                "{ERR_NOT_FOUND}: network {:?} not found; run a scan first",
                req.ssid
            ));
        }
        return Err(format!(
            "{ERR_UNSUPPORTED}: hidden network {:?} needs a password when it is not saved",
            req.ssid
        ));
    }
    let settings = nm_wifi_settings(&req.ssid, &req.password);
    let specific = ap_path_for_ssid(conn, device, &req.ssid, &req.bssid).await?;
    add_and_activate(conn, &settings, &dev_path, &specific).await?;
    Ok(())
}

pub async fn disconnect_device(conn: &Connection, device: &Device) -> Result<(), String> {
    probe(conn).await?;
    let props = get_all(conn, &device.backend_ref, NM_DEVICE_IFACE).await?;
    let active = prop_path(&props, "ActiveConnection");
    if active == "/" {
        return Err(format!(
            "{ERR_NOT_FOUND}: device {} is not connected",
            device.name
        ));
    }
    call_void(
        conn,
        NM_MANAGER_PATH,
        NM_MANAGER_IFACE,
        "DeactivateConnection",
        &(OwnedObjectPath::try_from(active).map_err(|e| e.to_string())?,),
    )
    .await
}

pub async fn forget_wifi(conn: &Connection, ssid: &str) -> Result<(), String> {
    probe(conn).await?;
    if let Some(saved) = find_saved_connection(conn, ssid).await {
        return call_void(conn, &saved, NM_CONN_IFACE, "Delete", &()).await;
    }
    Err(format!("{ERR_NOT_FOUND}: no saved connection for {ssid:?}"))
}

pub async fn profiles(conn: &Connection) -> Result<Vec<ConnectionProfile>, String> {
    probe(conn).await?;
    let paths = list_connection_paths(conn).await?;
    let actives = active_connections(conn).await.unwrap_or_default();
    let mut out = Vec::new();
    for p in &paths {
        let p_s = p.to_string();
        let Ok(settings) = get_settings(conn, &p_s).await else {
            continue;
        };
        let conn_sec = settings.get("connection").cloned().unwrap_or_default();
        let name = prop_string(&conn_sec, "id");
        let uuid = prop_string(&conn_sec, "uuid");
        let typ = prop_string(&conn_sec, "type");
        let id = if uuid.is_empty() {
            name.clone()
        } else {
            uuid.clone()
        };
        let mut prof = ConnectionProfile {
            id,
            uuid,
            name,
            profile_type: typ,
            backend: "networkmanager".to_string(),
            backend_ref: p_s.clone(),
            device: String::new(),
            active: false,
        };
        if let Some(dev_name) = actives.get(&p_s) {
            prof.active = true;
            prof.device = dev_name.clone();
        }
        out.push(prof);
    }
    Ok(out)
}

async fn active_connections(conn: &Connection) -> Result<HashMap<String, String>, String> {
    let manager = get_all(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE).await?;
    let mut out = HashMap::new();
    for active_path in prop_paths(&manager, "ActiveConnections") {
        let Ok(props) = get_all(conn, &active_path, NM_ACTIVE_IFACE).await else {
            continue;
        };
        let conn_path = prop_path(&props, "Connection");
        let mut dev_name = String::new();
        let devs = prop_paths(&props, "Devices");
        if let Some(first) = devs.first() {
            let dp = get_all_or_empty(conn, first, NM_DEVICE_IFACE).await;
            dev_name = prop_string(&dp, "Interface");
        }
        out.insert(conn_path, dev_name);
    }
    Ok(out)
}

async fn device_path_by_name(conn: &Connection, name: &str) -> Result<String, String> {
    if name.is_empty() {
        return Ok("/".to_string());
    }
    let paths: Vec<OwnedObjectPath> =
        call(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE, "GetDevices", &()).await?;
    for p in &paths {
        let p_s = p.to_string();
        let props = get_all_or_empty(conn, &p_s, NM_DEVICE_IFACE).await;
        if prop_string(&props, "Interface") == name {
            return Ok(p_s);
        }
    }
    Ok("/".to_string())
}

pub async fn activate_profile(
    conn: &Connection,
    profile: &ConnectionProfile,
) -> Result<(), String> {
    probe(conn).await?;
    let dev_path = if !profile.device.is_empty() {
        device_path_by_name(conn, &profile.device).await?
    } else {
        "/".to_string()
    };
    activate(conn, &profile.backend_ref, &dev_path, "/").await?;
    Ok(())
}

pub async fn deactivate_profile(
    conn: &Connection,
    profile: &ConnectionProfile,
) -> Result<(), String> {
    probe(conn).await?;
    let manager = get_all(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE).await?;
    for active_path in prop_paths(&manager, "ActiveConnections") {
        let props = get_all_or_empty(conn, &active_path, NM_ACTIVE_IFACE).await;
        if prop_path(&props, "Connection") == profile.backend_ref {
            return call_void(
                conn,
                NM_MANAGER_PATH,
                NM_MANAGER_IFACE,
                "DeactivateConnection",
                &(OwnedObjectPath::try_from(active_path).map_err(|e| e.to_string())?,),
            )
            .await;
        }
    }
    Err(format!(
        "{ERR_NOT_FOUND}: connection {:?} is not active",
        profile.name
    ))
}

pub async fn radios(conn: &Connection) -> Result<Vec<Radio>, String> {
    probe(conn).await?;
    let props = get_all(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE).await?;
    Ok(vec![Radio {
        id: String::new(),
        kind: "wifi".to_string(),
        name: "wifi".to_string(),
        device: String::new(),
        powered: prop_bool(&props, "WirelessEnabled"),
        hard: false,
        backend: "networkmanager".to_string(),
    }])
}

pub async fn set_radio_power(
    conn: &Connection,
    radio: &Radio,
    powered: bool,
) -> Result<(), String> {
    if radio.kind != "wifi" {
        return Err(format!(
            "{ERR_UNSUPPORTED}: NetworkManager radio control only supports wifi, not {}",
            radio.kind
        ));
    }
    probe(conn).await?;
    call_void(
        conn,
        NM_MANAGER_PATH,
        PROPS_IFACE,
        "Set",
        &(NM_MANAGER_IFACE, "WirelessEnabled", variant(powered)),
    )
    .await
}

pub async fn connectivity(conn: &Connection) -> Result<String, String> {
    probe(conn).await?;
    let props = get_all(conn, NM_MANAGER_PATH, NM_MANAGER_IFACE).await?;
    let v = match prop_uint32(&props, "Connectivity") {
        1 => "none",
        2 => "portal",
        3 => "limited",
        4 => "full",
        _ => "unknown",
    };
    Ok(v.to_string())
}

pub async fn start_hotspot(
    conn: &Connection,
    device: &Device,
    req: &HotspotRequest,
) -> Result<(), String> {
    probe(conn).await?;
    let mut settings: HashMap<String, HashMap<String, OwnedVariant>> = HashMap::new();
    let mut connection: HashMap<String, OwnedVariant> = HashMap::new();
    connection.insert("id".to_string(), variant(req.ssid.clone()));
    connection.insert("type".to_string(), variant("802-11-wireless".to_string()));
    connection.insert("autoconnect".to_string(), variant(false));
    settings.insert("connection".to_string(), connection);
    let mut wireless: HashMap<String, OwnedVariant> = HashMap::new();
    wireless.insert("ssid".to_string(), variant(req.ssid.as_bytes().to_vec()));
    wireless.insert("mode".to_string(), variant("ap".to_string()));
    settings.insert("802-11-wireless".to_string(), wireless);
    let mut ipv4: HashMap<String, OwnedVariant> = HashMap::new();
    ipv4.insert("method".to_string(), variant("shared".to_string()));
    settings.insert("ipv4".to_string(), ipv4);
    let mut ipv6: HashMap<String, OwnedVariant> = HashMap::new();
    ipv6.insert("method".to_string(), variant("ignore".to_string()));
    settings.insert("ipv6".to_string(), ipv6);
    if !req.password.is_empty() {
        let mut sec: HashMap<String, OwnedVariant> = HashMap::new();
        sec.insert("key-mgmt".to_string(), variant("wpa-psk".to_string()));
        sec.insert("psk".to_string(), variant(req.password.clone()));
        settings.insert("802-11-wireless-security".to_string(), sec);
    }
    add_and_activate(conn, &settings, &device.backend_ref, "/").await?;
    Ok(())
}

pub fn nm_ap_security_value(props: &Props) -> String {
    nm_ap_security(props)
}
