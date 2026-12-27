use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use futures_lite::StreamExt;
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream};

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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_position"
    )]
    pub position: Option<f64>,
}

fn serialize_position<S>(position: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match position {
        Some(value) => axctl_protocol::f64_value(*value).serialize(serializer),
        None => serializer.serialize_none(),
    }
}

const WATCH_BACKOFF_INITIAL: Duration = Duration::from_millis(500);
const WATCH_BACKOFF_MAX: Duration = Duration::from_secs(5);
const WATCH_HEALTHY_RESET: Duration = Duration::from_secs(30);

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
        let (ready_sender, ready_receiver) = mpsc::channel::<Result<(), String>>();
        let thread = thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(err) => {
                    let _ = ready_sender.send(Err(err.to_string()));
                    return;
                }
            };
            runtime.block_on(async move {
                watch_loop(on_event, thread_stop, ready_sender).await;
            });
        });
        match ready_receiver.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(WatchHandle {
                stop,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                stop.store(true, Ordering::SeqCst);
                let _ = thread.join();
                Err("register MPRIS watch: timed out".to_string())
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let _ = thread.join();
                Err("register MPRIS watch: watcher exited before ready".to_string())
            }
        }
    }
}

async fn watch_loop(
    on_event: EventCallback,
    stop: Arc<AtomicBool>,
    ready_sender: mpsc::Sender<Result<(), String>>,
) {
    let mut ready_sender = Some(ready_sender);
    let mut backoff = WATCH_BACKOFF_INITIAL;
    loop {
        if stop.load(Ordering::SeqCst) {
            if let Some(sender) = ready_sender.take() {
                let _ = sender.send(Err("register MPRIS watch: stopped".to_string()));
            }
            return;
        }
        let mut setup = match setup_watch().await {
            Ok(setup) => setup,
            Err(err) => {
                if let Some(sender) = ready_sender.take() {
                    let _ = sender.send(Err(err));
                    return;
                }
                if sleep_backoff(&stop, backoff).await {
                    return;
                }
                backoff = next_backoff(backoff);
                continue;
            }
        };
        let healthy_since = Instant::now();
        if let Some(sender) = ready_sender.take() {
            let _ = sender.send(Ok(()));
        }
        let failure = run_event_loop(
            &on_event,
            &stop,
            &mut setup.owners,
            &mut setup.props_stream,
            &mut setup.seeked_stream,
            &mut setup.owner_stream,
        )
        .await;
        if failure.is_none() || stop.load(Ordering::SeqCst) {
            return;
        }
        if healthy_since.elapsed() >= WATCH_HEALTHY_RESET {
            backoff = WATCH_BACKOFF_INITIAL;
        }
        if sleep_backoff(&stop, backoff).await {
            return;
        }
        backoff = next_backoff(backoff);
    }
}

struct WatchSetup {
    _conn: Connection,
    props_stream: MessageStream,
    seeked_stream: MessageStream,
    owner_stream: MessageStream,
    owners: HashMap<String, String>,
}

async fn setup_watch() -> Result<WatchSetup, String> {
    let conn = Connection::session().await.map_err(|e| e.to_string())?;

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

    let props_stream = MessageStream::for_match_rule(props_rule, &conn, None)
        .await
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let seeked_stream = MessageStream::for_match_rule(seeked_rule, &conn, None)
        .await
        .map_err(|e| format!("register MPRIS watch: {e}"))?;
    let owner_stream = MessageStream::for_match_rule(
        owner_rule,
        &conn,
        Some(std::num::NonZeroUsize::new(64).unwrap()),
    )
    .await
    .map_err(|e| format!("register MPRIS watch: {e}"))?;

    let mut owners: HashMap<String, String> = HashMap::new();
    let names = list_players(&conn)
        .await
        .map_err(|e| format!("list MPRIS watch owners: {e}"))?;
    for player in names {
        if let Ok(owner) = get_name_owner(&conn, &format!("{PLAYER_PREFIX}{player}")).await {
            owners.insert(player, owner);
        }
    }

    Ok(WatchSetup {
        _conn: conn,
        props_stream,
        seeked_stream,
        owner_stream,
        owners,
    })
}

async fn run_event_loop(
    on_event: &EventCallback,
    stop: &AtomicBool,
    owners: &mut HashMap<String, String>,
    props_stream: &mut MessageStream,
    seeked_stream: &mut MessageStream,
    owner_stream: &mut MessageStream,
) -> Option<String> {
    loop {
        if stop.load(Ordering::SeqCst) {
            return None;
        }
        tokio::select! {
            message = props_stream.next() => {
                match message {
                    Some(Ok(message)) => {
                        handle_properties_message(&message, owners, on_event);
                    }
                    Some(Err(err)) => {
                        return Some(format!("MPRIS properties stream error: {err}"));
                    }
                    None => return Some("MPRIS properties stream ended".to_string()),
                }
            }
            message = seeked_stream.next() => {
                match message {
                    Some(Ok(message)) => {
                        handle_seeked_message(&message, owners, on_event);
                    }
                    Some(Err(err)) => {
                        return Some(format!("MPRIS seeked stream error: {err}"));
                    }
                    None => return Some("MPRIS seeked stream ended".to_string()),
                }
            }
            message = owner_stream.next() => {
                match message {
                    Some(Ok(message)) => {
                        handle_owner_message(&message, owners, on_event);
                    }
                    Some(Err(err)) => {
                        return Some(format!("MPRIS owner stream error: {err}"));
                    }
                    None => return Some("MPRIS owner stream ended".to_string()),
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
    }
}

fn next_backoff(current: Duration) -> Duration {
    (current * 2).min(WATCH_BACKOFF_MAX)
}

async fn sleep_backoff(stop: &AtomicBool, duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    loop {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let remaining = deadline - now;
        tokio::time::sleep(remaining.min(Duration::from_millis(100))).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeked_position_serializes_go_style() {
        let event = Event {
            kind: "seeked".to_string(),
            player: "mpv".to_string(),
            position: Some(60.0),
            ..Default::default()
        };
        let bytes = axctl_protocol::to_bytes(&event).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"player":"mpv","position":60}"#
        );
        let event = Event {
            position: Some(61.5),
            ..event
        };
        let bytes = axctl_protocol::to_bytes(&event).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"player":"mpv","position":61.5}"#
        );
    }

    #[test]
    fn watch_backoff_doubles_and_caps() {
        assert_eq!(
            next_backoff(Duration::from_millis(500)),
            Duration::from_millis(1000)
        );
        assert_eq!(next_backoff(Duration::from_secs(5)), Duration::from_secs(5));
        assert_eq!(
            next_backoff(Duration::from_millis(4000)),
            Duration::from_secs(5)
        );
    }
}
