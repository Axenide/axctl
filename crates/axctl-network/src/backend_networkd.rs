//! systemd-networkd backend (read-only), ported from Go
//! `pkg/network/backend_networkd.go`.

use zbus::proxy::MethodFlags;
use zbus::wire::OwnedObjectPath;
use zbus::{Connection, Proxy};

use crate::dbusutil::{Props, prop_path, prop_string};
use crate::observer::infer_kind_pub;
use crate::runtime::map_dbus_error;
use crate::types::{Device, ERR_UNAVAILABLE};

pub const NETWORKD_DEST: &str = "org.freedesktop.network1";
const NETWORKD_MANAGER_PATH: &str = "/org/freedesktop/network1";
const NETWORKD_LINK_IFACE: &str = "org.freedesktop.network1.Link";
const NETWORKD_MANAGER_IFACE: &str = "org.freedesktop.network1.Manager";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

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
        .call_with_flags(
            "GetNameOwner",
            MethodFlags::NO_AUTO_START,
            &(NETWORKD_DEST,),
        )
        .await;
    matches!(result, Ok(Some(owner)) if !owner.is_empty())
}

pub async fn probe(conn: &Connection) -> Result<(), String> {
    if !has_owner(conn).await {
        return Err(format!(
            "{ERR_UNAVAILABLE}: systemd-networkd has no owner on the system bus"
        ));
    }
    Ok(())
}

pub async fn list_devices(conn: &Connection) -> Result<Vec<Device>, String> {
    probe(conn).await?;
    let proxy = Proxy::new(
        conn,
        NETWORKD_DEST,
        NETWORKD_MANAGER_PATH,
        NETWORKD_MANAGER_IFACE,
    )
    .await
    .map_err(|e| map_dbus_error(&e))?;
    let links: Option<Vec<(i32, String, OwnedObjectPath)>> = proxy
        .call_with_flags("ListLinks", MethodFlags::NO_AUTO_START, &())
        .await
        .map_err(|e| map_dbus_error(&e))?;
    let mut out: Vec<Device> = Vec::new();
    for (index, name, path) in links.unwrap_or_default() {
        let path_s = path.to_string();
        let mut d = Device {
            id: name.clone(),
            index,
            name: name.clone(),
            kind: infer_kind_pub(&name, "", false, false),
            backend: "systemd-networkd".to_string(),
            backend_ref: path_s.clone(),
            managed: true,
            ..Default::default()
        };
        if let Ok(props) = get_all_link(conn, &path_s).await {
            let op = prop_string(&props, "OperationalState").to_lowercase();
            let online = prop_string(&props, "OnlineState").to_lowercase();
            d.state = op.clone();
            d.connected = online == "online" || op == "routable";
            d.up = op != "off" && op != "missing";
        }
        out.push(d);
    }
    Ok(out)
}

async fn get_all_link(conn: &Connection, path: &str) -> Result<Props, String> {
    let proxy = Proxy::new(conn, NETWORKD_DEST, path.to_string(), PROPS_IFACE)
        .await
        .map_err(|e| map_dbus_error(&e))?;
    let result: Option<Props> = proxy
        .call_with_flags(
            "GetAll",
            MethodFlags::NO_AUTO_START,
            &(NETWORKD_LINK_IFACE,),
        )
        .await
        .map_err(|e| map_dbus_error(&e))?;
    Ok(result.unwrap_or_default())
}

#[allow(dead_code)]
fn _unused(_: &dyn Fn(&Props) -> String) {
    let _ = prop_path;
}
