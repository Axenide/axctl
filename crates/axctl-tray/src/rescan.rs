use std::collections::HashSet;
use std::time::Duration;

use zbus::Connection;
use zbus::wire::OwnedVariant;

use super::ItemRef;
use crate::dbus::call_no_autostart;
pub(crate) fn object_path_valid(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    if path == "/" {
        return true;
    }
    !path.ends_with('/')
        && path.split('/').skip(1).all(|seg| {
            !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
}

const RESCAN_CALL_TIMEOUT: Duration = Duration::from_millis(500);
const RESCAN_MAX_DEPTH: usize = 8;
const RESCAN_MAX_OBJECT_PATHS: usize = 32;

#[derive(Default)]
struct IntrospectionNode {
    interfaces: Vec<String>,
    nodes: Vec<String>,
}

fn parse_introspection(xml: &str) -> Option<IntrospectionNode> {
    // Minimal extraction matching Go's encoding/xml walk: interface
    // names and child node names in document order.
    let mut node = IntrospectionNode::default();
    for tag in xml.split('<') {
        let tag = tag.trim_start();
        if let Some(rest) = tag.strip_prefix("interface ") {
            if let Some(name) = attr_value(rest, "name") {
                node.interfaces.push(name);
            }
        } else if let Some(rest) = tag.strip_prefix("node ") {
            if let Some(name) = attr_value(rest, "name") {
                node.nodes.push(name);
            }
        }
    }
    Some(node)
}

fn attr_value(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

fn child_object_path(parent: &str, child: &str) -> Option<String> {
    let path = if child.starts_with('/') {
        child.to_string()
    } else if parent == "/" {
        format!("/{child}")
    } else {
        format!("{parent}/{child}")
    };
    object_path_valid(&path).then_some(path)
}

pub(crate) async fn has_status_notifier_properties(
    conn: &Connection,
    owner: &str,
    path: &str,
) -> bool {
    let Ok(proxy) = zbus::Proxy::new(
        conn,
        owner.to_string(),
        path.to_string(),
        "org.freedesktop.DBus.Properties",
    )
    .await
    else {
        return false;
    };
    let call = async {
        call_no_autostart::<std::collections::HashMap<String, OwnedVariant>>(
            &proxy,
            "GetAll",
            &("org.kde.StatusNotifierItem",),
        )
        .await
    };
    match tokio::time::timeout(RESCAN_CALL_TIMEOUT, call).await {
        Ok(Ok(Some(values))) => values.contains_key("Category") && values.contains_key("Status"),
        _ => false,
    }
}

pub(crate) async fn scan_service_items(
    conn: &Connection,
    owner: &str,
    deadline: tokio::time::Instant,
) -> Vec<ItemRef> {
    let mut paths: HashSet<String> = HashSet::new();
    if has_status_notifier_properties(conn, owner, "/StatusNotifierItem").await {
        paths.insert("/StatusNotifierItem".to_string());
    }
    let mut queue: Vec<(String, usize)> = vec![("/".to_string(), 0)];
    let mut visited: HashSet<String> = HashSet::new();
    while !queue.is_empty() && visited.len() < RESCAN_MAX_OBJECT_PATHS {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        let (current, depth) = queue.remove(0);
        if !visited.insert(current.clone()) {
            continue;
        }
        let document: String = match tokio::time::timeout(
            RESCAN_CALL_TIMEOUT,
            introspect(conn, owner, &current),
        )
        .await
        {
            Ok(Ok(doc)) => doc,
            _ => continue,
        };
        let Some(node) = parse_introspection(&document) else {
            continue;
        };
        for iface in &node.interfaces {
            if iface == "org.kde.StatusNotifierItem"
                && has_status_notifier_properties(conn, owner, &current).await
            {
                paths.insert(current.clone());
                break;
            }
        }
        if depth >= RESCAN_MAX_DEPTH {
            continue;
        }
        for child in &node.nodes {
            if child.is_empty() {
                continue;
            }
            if let Some(path) = child_object_path(&current, child) {
                queue.push((path, depth + 1));
            }
        }
    }
    paths
        .into_iter()
        .map(|path| ItemRef {
            service: owner.to_string(),
            owner: owner.to_string(),
            path,
        })
        .collect()
}

async fn introspect(conn: &Connection, owner: &str, path: &str) -> Result<String, String> {
    let proxy = zbus::Proxy::new(
        conn,
        owner.to_string(),
        path.to_string(),
        "org.freedesktop.DBus.Introspectable",
    )
    .await
    .map_err(|e| e.to_string())?;
    let doc: Option<String> = call_no_autostart(&proxy, "Introspect", &()).await?;
    doc.ok_or_else(|| "missing introspection reply".to_string())
}

/// Collects candidate item refs from the current watcher plus a scan of
/// every unique bus name. Runs on a spawned task; tracking (with signal
/// streams) happens on the runtime loop.
pub(crate) async fn collect_rescan_refs(
    conn: &Connection,
    watcher_owner: &str,
) -> Result<Vec<crate::ItemRef>, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    let mut refs: Vec<crate::ItemRef> = Vec::new();
    if !watcher_owner.is_empty() {
        if let Ok(addresses) = watcher_item_addresses(conn, watcher_owner).await {
            for address in addresses {
                match crate::dbus::item_ref_from_address_pub(conn, &address).await {
                    Ok(reference) => refs.push(reference),
                    Err(err) => {
                        eprintln!("[tray] invalid item address \"{address}\": {err}");
                    }
                }
            }
        }
    }
    let names: Vec<String> = {
        let proxy = crate::dbus::bus_proxy(conn).await?;
        match tokio::time::timeout(
            Duration::from_secs(2),
            call_no_autostart::<Vec<String>>(&proxy, "ListNames", &()),
        )
        .await
        {
            Ok(Ok(Some(names))) => names,
            Ok(Ok(None)) => Vec::new(),
            Ok(Err(err)) => return Err(err),
            Err(_) => return Err("context deadline exceeded".to_string()),
        }
    };
    let self_name = conn
        .unique_name()
        .map(|n| n.to_string())
        .unwrap_or_default();
    let mut owners: Vec<String> = names
        .into_iter()
        .filter(|name| name.starts_with(':') && name != &self_name)
        .collect();
    owners.sort();
    let mut tasks = Vec::new();
    for owner in owners {
        let conn_clone = conn.clone();
        tasks.push(tokio::spawn(async move {
            scan_service_items(&conn_clone, &owner, deadline).await
        }));
    }
    for task in tasks {
        if let Ok(mut found) = task.await {
            refs.append(&mut found);
        }
        if tokio::time::Instant::now() >= deadline {
            break;
        }
    }
    Ok(refs)
}

async fn watcher_item_addresses(conn: &Connection, owner: &str) -> Result<Vec<String>, String> {
    let proxy = zbus::Proxy::new(
        conn,
        owner.to_string(),
        "/StatusNotifierWatcher",
        "org.freedesktop.DBus.Properties",
    )
    .await
    .map_err(|e| e.to_string())?;
    let call = async {
        let result: Option<zbus::wire::OwnedVariant> = call_no_autostart(
            &proxy,
            "Get",
            &(
                "org.kde.StatusNotifierWatcher",
                "RegisteredStatusNotifierItems",
            ),
        )
        .await?;
        Ok::<Option<zbus::wire::OwnedVariant>, String>(result)
    };
    let value = match tokio::time::timeout(Duration::from_secs(3), call).await {
        Ok(Ok(Some(value))) => value,
        Ok(Ok(None)) => return Ok(Vec::new()),
        Ok(Err(err)) => return Err(err),
        Err(_) => return Err("context deadline exceeded".to_string()),
    };
    let zbus::wire::Variant::Array(array) = &*value else {
        return Err("unexpected watcher items type".to_string());
    };
    let mut out = Vec::new();
    for item in array.inner() {
        if let zbus::wire::Variant::Str(s) = item {
            out.push(s.to_string());
        }
    }
    Ok(out)
}
