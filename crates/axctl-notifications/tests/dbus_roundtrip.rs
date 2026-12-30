use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axctl_notifications::{HistoryKeyProvider, Service};
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::wire::OwnedVariant;
use zbus::{Connection, Proxy};

struct FixedKeyProvider;

impl HistoryKeyProvider for FixedKeyProvider {
    fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
        Ok(vec![7u8; 32])
    }
}

struct DaemonGuard(Child);

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_session_bus() -> (DaemonGuard, String) {
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--print-address", "--nofork"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn dbus-daemon (required for this test)");
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line.trim().to_string());
    });
    let address = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("dbus-daemon did not print its address within 5s");
    assert!(!address.is_empty(), "dbus-daemon printed an empty address");
    (DaemonGuard(child), address)
}

#[tokio::test]
async fn dbus_notify_action_and_close_roundtrip() {
    let (_guard, address) = spawn_session_bus();
    // SAFETY: this integration binary has a single test; no other thread
    // reads the environment concurrently at this point in the test.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
        std::env::remove_var("AXCTL_NOTIFICATIONS");
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "axctl-notifications-dbus-test-{}-{nanos}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let service = Service::with_paths_and_key_provider_and_serve_dir(
        dir.join("notifications.json"),
        dir.join("images"),
        dir.join("serve-images"),
        std::sync::Arc::new(FixedKeyProvider),
    )
    .unwrap();
    service.start().unwrap();

    let conn = Connection::session().await.unwrap();
    let proxy = Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await
    .unwrap();

    let reply = proxy.call_method("GetCapabilities", &()).await.unwrap();
    let capabilities: Vec<String> = reply.body().deserialize().unwrap();
    assert!(
        capabilities.iter().any(|c| c == "actions"),
        "{capabilities:?}"
    );

    let mut action_stream = proxy.receive_signal("ActionInvoked").await.unwrap();
    let mut closed_stream = proxy.receive_signal("NotificationClosed").await.unwrap();

    let actions: Vec<String> = ["act1", "Act", "default", "Open"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let hints: HashMap<String, OwnedVariant> = HashMap::new();
    let reply = proxy
        .call_method(
            "Notify",
            &(
                "test-app".to_string(),
                0u32,
                String::new(),
                "Hello".to_string(),
                "Body".to_string(),
                actions,
                hints,
                0i32,
            ),
        )
        .await
        .unwrap();
    let id: u32 = reply.body().deserialize().unwrap();
    assert!(id > 0, "Notify returned id {id}");

    service.invoke_action(id, "act1").unwrap();

    let action_msg = tokio::time::timeout(Duration::from_secs(5), action_stream.next())
        .await
        .expect("ActionInvoked signal timed out")
        .expect("ActionInvoked stream ended");
    let (action_id, action_key): (u32, String) = action_msg.body().deserialize().unwrap();
    assert_eq!(action_id, id);
    assert_eq!(action_key, "act1");

    let closed_msg = tokio::time::timeout(Duration::from_secs(5), closed_stream.next())
        .await
        .expect("NotificationClosed signal timed out")
        .expect("NotificationClosed stream ended");
    let (closed_id, reason): (u32, u32) = closed_msg.body().deserialize().unwrap();
    assert_eq!(closed_id, id);
    assert_eq!(reason, 2);

    let actions2: Vec<String> = ["default", "Open"].iter().map(|s| s.to_string()).collect();
    let reply = proxy
        .call_method(
            "Notify",
            &(
                "test-app".to_string(),
                0u32,
                String::new(),
                "Bye-close".to_string(),
                "Body".to_string(),
                actions2,
                HashMap::<String, OwnedVariant>::new(),
                0i32,
            ),
        )
        .await
        .unwrap();
    let id2: u32 = reply.body().deserialize().unwrap();
    assert!(id2 > 0 && id2 != id, "Notify returned id {id2}");

    proxy
        .call_method("CloseNotification", &(id2,))
        .await
        .unwrap();
    let closed_msg = tokio::time::timeout(Duration::from_secs(5), closed_stream.next())
        .await
        .expect("NotificationClosed(close) signal timed out")
        .expect("NotificationClosed stream ended");
    let (closed_id, reason): (u32, u32) = closed_msg.body().deserialize().unwrap();
    assert_eq!(closed_id, id2);
    assert_eq!(reason, 3);

    assert!(
        service.snapshot().iter().any(|n| n.summary == "Bye-close"),
        "closed notification missing from history"
    );

    service.close().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
