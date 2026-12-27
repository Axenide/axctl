use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use zbus::Proxy;
use zbus::wire::OwnedVariant;

use crate::Entry;
use crate::catalog::Activator;

const APP_IFACE: &str = "org.freedesktop.Application";
const ACTIVATION_TIMEOUT: Duration = Duration::from_secs(5);

pub fn dbus_activator() -> Activator {
    Arc::new(move |entry: &Entry, action_id: &str, uris: &[String]| {
        let entry_id = entry.id.clone();
        let action_id = action_id.to_string();
        let uris = uris.to_vec();
        let handle = thread::spawn(move || activate(entry_id, action_id, uris));
        match handle.join() {
            Ok(result) => result,
            Err(_) => Err("dbus activation thread panicked".to_string()),
        }
    })
}

fn activate(entry_id: String, action_id: String, uris: Vec<String>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async move {
        let app_id = entry_id
            .strip_suffix(".desktop")
            .unwrap_or(entry_id.as_str())
            .to_string();
        let object = app_id.replace('.', "/").replace('-', "_");
        let object_path = format!("/{object}");
        if zbus::ObjectPath::try_from(object_path.as_str()).is_err() {
            return Err(format!(
                "invalid D-Bus application object path for {entry_id}"
            ));
        }
        let call = async move {
            let conn = zbus::Connection::session()
                .await
                .map_err(|e| e.to_string())?;
            let proxy = Proxy::new(&conn, app_id.as_str(), object_path.clone(), APP_IFACE)
                .await
                .map_err(|e| e.to_string())?;
            let platform_data: HashMap<String, OwnedVariant> = HashMap::new();
            if !action_id.is_empty() {
                let empty: Vec<OwnedVariant> = Vec::new();
                proxy
                    .call_method(
                        "ActivateAction",
                        &(action_id.as_str(), empty, platform_data),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
            } else if !uris.is_empty() {
                proxy
                    .call_method("Open", &(uris, platform_data))
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                proxy
                    .call_method("Activate", &(platform_data,))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        };
        match tokio::time::timeout(ACTIVATION_TIMEOUT, call).await {
            Ok(result) => result,
            Err(err) => Err(err.to_string()),
        }
    })
}
