//! IWD backend over the system bus, ported from Go
//! `pkg/network/backend_iwd.go`.

use std::collections::HashMap;
use std::time::Duration;

use zbus::proxy::MethodFlags;
use zbus::wire::{OwnedObjectPath, OwnedVariant};
use zbus::{Connection, Proxy};

use crate::dbusutil::{Props, prop_bool, prop_path, prop_string, prop_uint32, variant};
use crate::observer::dbm_to_percent;
use crate::runtime::map_dbus_error;
use crate::types::{
    AccessPoint, ConnectRequest, ConnectionProfile, Device, DeviceKind, ERR_NOT_FOUND,
    ERR_UNAVAILABLE, ERR_UNSUPPORTED, HotspotRequest, Radio,
};

pub const IWD_DEST: &str = "net.connman.iwd";
const IWD_ROOT: &str = "/";
const IWD_DEVICE_IFACE: &str = "net.connman.iwd.Device";
const IWD_STATION_IFACE: &str = "net.connman.iwd.Station";
const IWD_NETWORK_IFACE: &str = "net.connman.iwd.Network";
const IWD_KNOWN_IFACE: &str = "net.connman.iwd.KnownNetwork";
const IWD_AP_IFACE: &str = "net.connman.iwd.AccessPoint";
const OBJ_MGR_IFACE: &str = "org.freedesktop.DBus.ObjectManager";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

type IfaceMap = HashMap<String, HashMap<String, OwnedVariant>>;

async fn proxy<'a>(
    conn: &'a Connection,
    path: &str,
    iface: &'static str,
) -> Result<Proxy<'a>, String> {
    Proxy::new(conn, IWD_DEST, path.to_string(), iface)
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
        Ok(None) => Err("bluez: missing reply".to_string()),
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
        .call_with_flags("GetNameOwner", MethodFlags::NO_AUTO_START, &(IWD_DEST,))
        .await;
    matches!(result, Ok(Some(owner)) if !owner.is_empty())
}

pub async fn probe(conn: &Connection) -> Result<(), String> {
    if !has_owner(conn).await {
        return Err(format!(
            "{ERR_UNAVAILABLE}: iwd has no owner on the system bus"
        ));
    }
    Ok(())
}

async fn managed_objects(conn: &Connection) -> Result<HashMap<String, IfaceMap>, String> {
    let raw: HashMap<OwnedObjectPath, IfaceMap> =
        call(conn, IWD_ROOT, OBJ_MGR_IFACE, "GetManagedObjects", &()).await?;
    Ok(raw.into_iter().map(|(p, v)| (p.to_string(), v)).collect())
}

fn iwd_security(t: &str) -> String {
    match t.to_lowercase().as_str() {
        "open" => "open".to_string(),
        "psk" => "psk".to_string(),
        "8021x" => "wpa-eap".to_string(),
        "wep" => "wep".to_string(),
        _ => t.to_string(),
    }
}

fn iwd_signal_percent(v: i16) -> i32 {
    dbm_to_percent(v as i32 / 100)
}

pub async fn list_devices(conn: &Connection) -> Result<Vec<Device>, String> {
    probe(conn).await?;
    let objs = managed_objects(conn).await?;
    let mut out: Vec<Device> = Vec::new();
    for (path, ifaces) in &objs {
        let Some(dev_props) = ifaces.get(IWD_DEVICE_IFACE) else {
            continue;
        };
        let name = prop_string(dev_props, "Name");
        let powered = prop_bool(dev_props, "Powered");
        let mut d = Device {
            id: if name.is_empty() {
                path.clone()
            } else {
                name.clone()
            },
            name,
            kind: DeviceKind::Wifi,
            backend: "iwd".to_string(),
            backend_ref: path.clone(),
            managed: true,
            mac: prop_string(dev_props, "Address"),
            powered: Some(powered),
            ..Default::default()
        };
        if let Some(st) = ifaces.get(IWD_STATION_IFACE) {
            d.state = prop_string(st, "State").to_lowercase();
            d.connected = d.state == "connected";
            let cn = prop_path(st, "ConnectedNetwork");
            if cn != "/" {
                if let Some(net_props) = objs.get(&cn).and_then(|o| o.get(IWD_NETWORK_IFACE)) {
                    d.ssid = prop_string(net_props, "Name");
                }
            }
        } else if let Some(ap) = ifaces.get(IWD_AP_IFACE) {
            d.state = "ap".to_string();
            d.connected = prop_bool(ap, "Started");
            d.ssid = prop_string(ap, "Name");
            d.frequency = prop_uint32(ap, "Frequency") as i32;
        }
        out.push(d);
    }
    Ok(out)
}

async fn wait_scan_done(conn: &Connection, dev_path: &str) {
    for _ in 0..40 {
        if let Ok(objs) = managed_objects(conn).await {
            if let Some(st) = objs.get(dev_path).and_then(|o| o.get(IWD_STATION_IFACE)) {
                if !prop_bool(st, "Scanning") {
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn wrap_no_agent(err: String) -> String {
    if err.contains("NoAgent") {
        format!(
            "{ERR_UNSUPPORTED}: iwd needs a passphrase through an agent, which axctl does not provide yet: {err}"
        )
    } else {
        err
    }
}

pub async fn access_points(
    conn: &Connection,
    device: &Device,
    scan: bool,
) -> Result<Vec<AccessPoint>, String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    if scan {
        call_void(conn, &dev_path, IWD_STATION_IFACE, "Scan", &())
            .await
            .map_err(wrap_no_agent)?;
        wait_scan_done(conn, &dev_path).await;
    }
    let ordered: Vec<(OwnedObjectPath, i16)> = call(
        conn,
        &dev_path,
        IWD_STATION_IFACE,
        "GetOrderedNetworks",
        &(),
    )
    .await?;
    let objs = managed_objects(conn).await.unwrap_or_default();
    let mut out: Vec<AccessPoint> = Vec::new();
    for (rec_path, signal) in &ordered {
        let rec_s = rec_path.to_string();
        let dbm = *signal as i32 / 100;
        let mut ap = AccessPoint {
            device: device.name.clone(),
            signal: iwd_signal_percent(*signal),
            signal_dbm: Some(dbm),
            backend_ref: rec_s.clone(),
            ..Default::default()
        };
        if let Some(props) = objs.get(&rec_s).and_then(|o| o.get(IWD_NETWORK_IFACE)) {
            ap.ssid = prop_string(props, "Name");
            ap.security = iwd_security(&prop_string(props, "Type"));
            ap.connected = prop_bool(props, "Connected");
            let kp = prop_path(props, "KnownNetwork");
            if kp != "/" && !kp.is_empty() {
                ap.saved = true;
            }
        }
        if !device.ssid.is_empty() && ap.ssid == device.ssid {
            ap.connected = true;
        }
        out.push(ap);
    }
    if let Ok(hidden) = call::<Vec<(String, i16, String)>>(
        conn,
        &dev_path,
        IWD_STATION_IFACE,
        "GetHiddenAccessPoints",
        &(),
    )
    .await
    {
        for (address, signal, typ) in hidden {
            let dbm = signal as i32 / 100;
            out.push(AccessPoint {
                device: device.name.clone(),
                bssid: address,
                signal: iwd_signal_percent(signal),
                signal_dbm: Some(dbm),
                security: iwd_security(&typ),
                hidden: true,
                ..Default::default()
            });
        }
    }
    Ok(out)
}

async fn find_network(conn: &Connection, device: &Device, ssid: &str) -> Option<(String, Props)> {
    let objs = managed_objects(conn).await.ok()?;
    for (path, ifaces) in &objs {
        let Some(props) = ifaces.get(IWD_NETWORK_IFACE) else {
            continue;
        };
        if prop_string(props, "Name") != ssid {
            continue;
        }
        let dev = prop_path(props, "Device");
        if dev != "/" && !device.backend_ref.is_empty() && dev != device.backend_ref {
            continue;
        }
        return Some((path.clone(), props.clone()));
    }
    None
}

pub async fn connect_wifi(
    conn: &Connection,
    device: &Device,
    req: &ConnectRequest,
) -> Result<(), String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    let found = find_network(conn, device, &req.ssid).await;
    let (path, props) = match found {
        Some(v) => v,
        None => {
            if req.hidden {
                if !req.password.is_empty() {
                    return Err(format!(
                        "{ERR_UNSUPPORTED}: iwd hidden-network provisioning needs a secret agent, which axctl does not provide yet"
                    ));
                }
                return call_void(
                    conn,
                    &dev_path,
                    IWD_STATION_IFACE,
                    "ConnectHiddenNetwork",
                    &(req.ssid.as_str(),),
                )
                .await
                .map_err(wrap_no_agent);
            }
            let _ = call_void(conn, &dev_path, IWD_STATION_IFACE, "Scan", &()).await;
            wait_scan_done(conn, &dev_path).await;
            match find_network(conn, device, &req.ssid).await {
                Some(v) => v,
                None => {
                    return Err(format!(
                        "{ERR_NOT_FOUND}: network {:?} not found in iwd scan results",
                        req.ssid
                    ));
                }
            }
        }
    };
    let typ = prop_string(&props, "Type").to_lowercase();
    if typ == "wep" {
        return Err(format!(
            "{ERR_UNSUPPORTED}: iwd cannot connect to WEP networks"
        ));
    }
    let known_path = prop_path(&props, "KnownNetwork");
    let known = known_path != "/" && !known_path.is_empty();
    if typ != "open" && !known {
        return Err(format!(
            "{ERR_UNSUPPORTED}: new iwd {typ} network {:?} needs a passphrase through an agent, which axctl does not provide yet",
            req.ssid
        ));
    }
    call_void(conn, &path, IWD_NETWORK_IFACE, "Connect", &())
        .await
        .map_err(wrap_no_agent)
}

pub async fn disconnect_device(conn: &Connection, device: &Device) -> Result<(), String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    let objs = managed_objects(conn).await.unwrap_or_default();
    if objs
        .get(&dev_path)
        .map(|o| o.contains_key(IWD_AP_IFACE))
        .unwrap_or(false)
    {
        call_void(conn, &dev_path, IWD_AP_IFACE, "Stop", &()).await?;
        return set_property(
            conn,
            &dev_path,
            IWD_DEVICE_IFACE,
            "Mode",
            variant("station".to_string()),
        )
        .await;
    }
    call_void(conn, &dev_path, IWD_STATION_IFACE, "Disconnect", &()).await
}

async fn set_property(
    conn: &Connection,
    path: &str,
    iface: &str,
    prop: &str,
    value: OwnedVariant,
) -> Result<(), String> {
    call_void(conn, path, PROPS_IFACE, "Set", &(iface, prop, value)).await
}

pub async fn forget_wifi(conn: &Connection, ssid: &str) -> Result<(), String> {
    probe(conn).await?;
    let objs = managed_objects(conn).await?;
    for (path, ifaces) in &objs {
        if let Some(props) = ifaces.get(IWD_KNOWN_IFACE) {
            if prop_string(props, "Name") == ssid || path == ssid {
                return call_void(conn, path, IWD_KNOWN_IFACE, "Forget", &()).await;
            }
        }
    }
    for ifaces in objs.values() {
        if let Some(props) = ifaces.get(IWD_NETWORK_IFACE) {
            if prop_string(props, "Name") != ssid {
                continue;
            }
            let kp = prop_path(props, "KnownNetwork");
            if kp != "/" {
                return call_void(conn, &kp, IWD_KNOWN_IFACE, "Forget", &()).await;
            }
        }
    }
    Err(format!(
        "{ERR_NOT_FOUND}: no iwd known network for {ssid:?}"
    ))
}

pub async fn profiles(conn: &Connection) -> Result<Vec<ConnectionProfile>, String> {
    probe(conn).await?;
    let objs = managed_objects(conn).await?;
    let mut active_known: std::collections::HashSet<String> = std::collections::HashSet::new();
    for ifaces in objs.values() {
        if let Some(props) = ifaces.get(IWD_NETWORK_IFACE) {
            if prop_bool(props, "Connected") {
                let kp = prop_path(props, "KnownNetwork");
                if kp != "/" {
                    active_known.insert(kp);
                }
            }
        }
    }
    let mut out = Vec::new();
    for (path, ifaces) in &objs {
        let Some(props) = ifaces.get(IWD_KNOWN_IFACE) else {
            continue;
        };
        let typ = prop_string(props, "Type");
        let prof_type = if typ == "hotspot" {
            "wifi-hotspot"
        } else {
            "802-11-wireless"
        };
        out.push(ConnectionProfile {
            id: path.clone(),
            uuid: String::new(),
            name: prop_string(props, "Name"),
            profile_type: prof_type.to_string(),
            backend: "iwd".to_string(),
            backend_ref: path.clone(),
            device: String::new(),
            active: active_known.contains(path),
        });
    }
    Ok(out)
}

pub async fn activate_profile(
    conn: &Connection,
    profile: &ConnectionProfile,
) -> Result<(), String> {
    probe(conn).await?;
    let objs = managed_objects(conn).await?;
    for (path, ifaces) in &objs {
        if let Some(props) = ifaces.get(IWD_NETWORK_IFACE) {
            if prop_path(props, "KnownNetwork") == profile.backend_ref {
                return call_void(conn, path, IWD_NETWORK_IFACE, "Connect", &())
                    .await
                    .map_err(wrap_no_agent);
            }
        }
    }
    Err(format!(
        "{ERR_NOT_FOUND}: iwd network for profile {:?} is not currently in range",
        profile.name
    ))
}

pub async fn deactivate_profile(
    conn: &Connection,
    profile: &ConnectionProfile,
) -> Result<(), String> {
    probe(conn).await?;
    let objs = managed_objects(conn).await?;
    for ifaces in objs.values() {
        if let Some(props) = ifaces.get(IWD_NETWORK_IFACE) {
            if !prop_bool(props, "Connected") {
                continue;
            }
            if prop_path(props, "KnownNetwork") == profile.backend_ref {
                let dev = prop_path(props, "Device");
                if dev != "/" {
                    return call_void(conn, &dev, IWD_STATION_IFACE, "Disconnect", &()).await;
                }
            }
        }
    }
    Err(format!(
        "{ERR_NOT_FOUND}: iwd profile {:?} is not active",
        profile.name
    ))
}

pub async fn radios(conn: &Connection) -> Result<Vec<Radio>, String> {
    let devs = list_devices(conn).await?;
    Ok(devs
        .iter()
        .map(|d| Radio {
            id: d.backend_ref.clone(),
            kind: "wifi".to_string(),
            name: "wifi".to_string(),
            device: d.name.clone(),
            powered: d.powered.unwrap_or(false),
            hard: false,
            backend: "iwd".to_string(),
        })
        .collect())
}

pub async fn set_radio_power(
    conn: &Connection,
    radio: &Radio,
    powered: bool,
) -> Result<(), String> {
    if radio.kind != "wifi" {
        return Err(format!(
            "{ERR_UNSUPPORTED}: iwd radio control only supports wifi, not {}",
            radio.kind
        ));
    }
    probe(conn).await?;
    let mut path = radio.id.clone();
    if path.is_empty() || path == "/" {
        let objs = managed_objects(conn).await?;
        for (p, ifaces) in &objs {
            if let Some(props) = ifaces.get(IWD_DEVICE_IFACE) {
                if prop_string(props, "Name") == radio.device {
                    path = p.clone();
                    break;
                }
            }
        }
    }
    if path.is_empty() || path == "/" {
        return Err(format!("{ERR_NOT_FOUND}: iwd device {}", radio.device));
    }
    set_property(conn, &path, IWD_DEVICE_IFACE, "Powered", variant(powered)).await
}

pub async fn start_hotspot(
    conn: &Connection,
    device: &Device,
    req: &HotspotRequest,
) -> Result<(), String> {
    probe(conn).await?;
    let dev_path = device.backend_ref.clone();
    set_property(
        conn,
        &dev_path,
        IWD_DEVICE_IFACE,
        "Mode",
        variant("ap".to_string()),
    )
    .await?;
    for _ in 0..20 {
        let objs = managed_objects(conn).await.unwrap_or_default();
        if objs
            .get(&dev_path)
            .map(|o| o.contains_key(IWD_AP_IFACE))
            .unwrap_or(false)
        {
            return call_void(
                conn,
                &dev_path,
                IWD_AP_IFACE,
                "Start",
                &(req.ssid.as_str(), req.password.as_str()),
            )
            .await;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(format!(
        "{ERR_UNAVAILABLE}: iwd AccessPoint interface did not appear after switching mode to ap"
    ))
}
