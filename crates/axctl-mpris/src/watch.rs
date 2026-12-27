use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use futures_lite::StreamExt;
use serde::Serialize;
use serde_json::{Map, Value};
use zbus::message::Type;
use zbus::{MatchRule, MessageStream};

use crate::convert::variant_to_json;
use crate::worker::{
    PLAYER_IFACE, PLAYER_PATH, PLAYER_PREFIX, PROPERTIES_IFACE, get_name_owner, list_players,
};

/// A media-player event broadcast to subscribers.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Event {
    #[serde(skip)]
    pub kind: String,
    pub player: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub changed: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invalidated: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<f64>,
}

pub struct WatchHandle {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl WatchHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

type EventCallback = Arc<dyn Fn(Event) + Send + Sync>;

impl crate::Client {
    /// Watches player ownership and property changes on a dedicated
    /// session-bus connection, mirroring Go's `Watch`.
    pub fn watch(&self, on_event: EventCallback) -> Result<WatchHandle, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (ready_sender, ready_receiver) = std::sync::mpsc::channel::<Result<(), String>>();
        let thread = thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => {
                    let _ = ready_sender.send(Ok(()));
                    runtime
                }
                Err(err) => {
                    let _ = ready_sender.send(Err(err.to_string()));
                    return;
                }
            };
            runtime.block_on(async move {
                let _ = watch_loop(on_event, thread_stop).await;
            });
        });
        match ready_receiver.recv_timeout(std::time::Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(WatchHandle {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => Err("register MPRIS watch: timed out".to_string()),
        }
    }
}

async fn watch_loop(on_event: EventCallback, stop: Arc<AtomicBool>) -> Result<(), String> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|e| e.to_string())?;

    let props_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(PLAYER_PATH)
        .interface(PROPERTIES_IFACE)
        .member("PropertiesChanged")
        .add_arg(PLAYER_IFACE)
        .build()
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let seeked_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .path(PLAYER_PATH)
        .interface(PLAYER_IFACE)
        .member("Seeked")
        .build()
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let owner_rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.freedesktop.DBus")
        .path("/org/freedesktop/DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg0ns("org.mpris.MediaPlayer2")
        .build()
        .map_err(|e| format!("register MPRIS watch: {e}"))?;

    let mut props_stream = MessageStream::for_match_rule(props_rule, &conn, None)
        .await
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let mut seeked_stream = MessageStream::for_match_rule(seeked_rule, &conn, None)
        .await
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let mut owner_stream = MessageStream::for_match_rule(
        owner_rule,
        &conn,
        Some(std::num::NonZeroUsize::new(64).unwrap()),
    )
    .await
    .map_err(|e| format!("register MPRIS watch: {e}"))?;

    // Snapshot current owners after installing match rules.
    let mut owners: HashMap<String, String> = HashMap::new();
    let names = list_players(&conn)
        .await
        .map_err(|e| format!("list MPRIS watch owners: {e}"))?;
    for player in names {
        match get_name_owner(&conn, &format!("{PLAYER_PREFIX}{player}")).await {
            Ok(owner) => {
                owners.insert(player, owner);
            }
            Err(_) => {}
        }
    }

    loop {
        if stop.load(Ordering::SeqCst) {
            return Ok(());
        }
        tokio::select! {
            message = props_stream.next() => {
                let Some(Ok(message)) = message else { continue };
                handle_properties_message(&message, &owners, &on_event);
            }
            message = seeked_stream.next() => {
                let Some(Ok(message)) = message else { continue };
                handle_seeked_message(&message, &owners, &on_event);
            }
            message = owner_stream.next() => {
                let Some(Ok(message)) = message else { continue };
                handle_owner_message(&message, &mut owners, &on_event);
            }
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    }
}

fn message_sender_unique(message: &zbus::Message) -> String {
    message
        .header()
        .sender()
        .map(|name| name.to_string())
        .unwrap_or_default()
}

fn players_for_sender(owners: &HashMap<String, String>, sender: &str) -> Vec<String> {
    let mut players: Vec<String> = owners
        .iter()
        .filter(|(_, owner)| owner.as_str() == sender)
        .map(|(player, _)| player.clone())
        .collect();
    players.sort();
    players
}

fn handle_properties_message(
    message: &zbus::Message,
    owners: &HashMap<String, String>,
    on_event: &EventCallback,
) {
    let sender = message_sender_unique(message);
    if !sender.starts_with(':') {
        return;
    }
    let header = message.header();
    let Some(header_path) = header.path() else {
        return;
    };
    if header_path.as_str() != PLAYER_PATH {
        return;
    }
    let players = players_for_sender(owners, &sender);
    if players.is_empty() {
        return;
    }
    let Ok((iface, changed, invalidated)) = message.body().deserialize::<(
        String,
        std::collections::HashMap<String, zbus::wire::OwnedVariant>,
        Vec<String>,
    )>() else {
        return;
    };
    if iface != PLAYER_IFACE {
        return;
    }
    let mut changed_map = Map::new();
    for (name, value) in &changed {
        if let Ok(json_value) = variant_to_json(value) {
            changed_map.insert(name.clone(), json_value);
        }
    }
    if changed_map.is_empty() && invalidated.is_empty() {
        return;
    }
    for player in players {
        on_event(Event {
            kind: "changed".to_string(),
            player,
            changed: changed_map.clone(),
            invalidated: invalidated.clone(),
            position: None,
        });
    }
}

fn handle_seeked_message(
    message: &zbus::Message,
    owners: &HashMap<String, String>,
    on_event: &EventCallback,
) {
    let sender = message_sender_unique(message);
    if !sender.starts_with(':') {
        return;
    }
    let header = message.header();
    let Some(header_path) = header.path() else {
        return;
    };
    if header_path.as_str() != PLAYER_PATH {
        return;
    }
    let players = players_for_sender(owners, &sender);
    if players.is_empty() {
        return;
    }
    let Ok(position) = message.body().deserialize::<i64>() else {
        return;
    };
    for player in players {
        on_event(Event {
            kind: "seeked".to_string(),
            player,
            changed: Map::new(),
            invalidated: Vec::new(),
            position: Some(position as f64 / 1e6),
        });
    }
}

fn handle_owner_message(
    message: &zbus::Message,
    owners: &mut HashMap<String, String>,
    on_event: &EventCallback,
) {
    let header = message.header();
    let Some(sender) = header.sender() else {
        return;
    };
    if sender.as_str() != "org.freedesktop.DBus" {
        return;
    }
    let Some(header_path) = header.path() else {
        return;
    };
    if header_path.as_str() != "/org/freedesktop/DBus" {
        return;
    }
    let Ok((name, old_owner, new_owner)) = message.body().deserialize::<(String, String, String)>()
    else {
        return;
    };
    let Some(player) = name.strip_prefix(PLAYER_PREFIX) else {
        return;
    };
    if player.is_empty() || old_owner == new_owner {
        return;
    }
    if new_owner.is_empty() {
        owners.remove(player);
    } else {
        owners.insert(player.to_string(), new_owner.clone());
    }
    if !old_owner.is_empty() {
        on_event(Event {
            kind: "removed".to_string(),
            player: player.to_string(),
            ..Default::default()
        });
    }
    if !new_owner.is_empty() {
        on_event(Event {
            kind: "added".to_string(),
            player: player.to_string(),
            ..Default::default()
        });
    }
}
