use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axctl_mpris::MprisError;
use axctl_protocol::raw_value;
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

const MEDIA_READ_WORKERS: usize = 8;
const MEDIA_READ_TIMEOUT: Duration = Duration::from_secs(2);
const MEDIA_CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// Narrow port the media handler needs from the MPRIS client.
pub trait MediaClient: Send + Sync {
    fn list(&self, timeout: Duration) -> Result<Vec<String>, MprisError>;
    fn execute(
        &self,
        player: &str,
        action: &str,
        value: Option<&str>,
        key: &str,
        timeout: Duration,
    ) -> Result<Option<Box<RawValue>>, MprisError>;
}

impl MediaClient for axctl_mpris::Client {
    fn list(&self, timeout: Duration) -> Result<Vec<String>, MprisError> {
        self.list(timeout)
    }

    fn execute(
        &self,
        player: &str,
        action: &str,
        value: Option<&str>,
        key: &str,
        timeout: Duration,
    ) -> Result<Option<Box<RawValue>>, MprisError> {
        self.execute(player, action, value, key, timeout)
    }
}

#[derive(Default, Deserialize)]
struct MediaParams {
    #[serde(default)]
    player: String,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    key: String,
}

#[derive(Serialize)]
struct MediaPlayerResult {
    player: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Box<RawValue>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

fn media_result(result: Option<Box<RawValue>>) -> Box<RawValue> {
    match result {
        Some(raw) => raw,
        None => raw_value(&"ok"),
    }
}

fn is_media_read(action: &str) -> bool {
    matches!(
        action,
        "Info" | "Metadata" | "Status" | "Position" | "Volume" | "Loop" | "Shuffle"
    )
}

fn match_media_players(players: &[String], selector: &str) -> Vec<String> {
    let mut instances: Vec<String> = Vec::new();
    for player in players {
        if player == selector {
            instances.insert(0, player.clone());
        } else if player.starts_with(&format!("{selector}.")) {
            instances.push(player.clone());
        }
    }
    instances
}

fn go_quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Handler for the `Media.*` category.
pub struct MediaHandler {
    client: Option<Arc<dyn MediaClient>>,
    connect_error: Option<String>,
}

impl MediaHandler {
    pub fn new(client: Option<Arc<dyn MediaClient>>, connect_error: Option<String>) -> Self {
        Self {
            client,
            connect_error,
        }
    }

    fn execute_entry(
        &self,
        client: &dyn MediaClient,
        player: &str,
        action: &str,
        value: Option<&str>,
        key: &str,
        timeout: Duration,
    ) -> MediaPlayerResult {
        match client.execute(player, action, value, key, timeout) {
            Ok(result) => MediaPlayerResult {
                player: player.to_string(),
                result: Some(media_result(result)),
                error: String::new(),
            },
            Err(err) => MediaPlayerResult {
                player: player.to_string(),
                result: None,
                error: err.to_string(),
            },
        }
    }

    fn read_batch(
        &self,
        client: &dyn MediaClient,
        players: &[String],
        action: &str,
        key: &str,
    ) -> Vec<MediaPlayerResult> {
        let next = AtomicUsize::new(0);
        let results: Vec<MediaPlayerResult> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            let workers = MEDIA_READ_WORKERS.min(players.len());
            for _ in 0..workers {
                let next_ref = &next;
                handles.push(scope.spawn(move || {
                    let mut local: Vec<(usize, MediaPlayerResult)> = Vec::new();
                    loop {
                        let i = next_ref.fetch_add(1, Ordering::SeqCst);
                        if i >= players.len() {
                            break;
                        }
                        let entry = self.execute_entry(
                            client,
                            &players[i],
                            action,
                            None,
                            key,
                            MEDIA_READ_TIMEOUT,
                        );
                        local.push((i, entry));
                    }
                    local
                }));
            }
            let mut indexed: Vec<(usize, MediaPlayerResult)> = Vec::new();
            for handle in handles {
                indexed.extend(handle.join().unwrap());
            }
            indexed.sort_by_key(|(i, _)| *i);
            indexed.into_iter().map(|(_, entry)| entry).collect()
        });
        results
    }
}

impl CategoryHandler for MediaHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        let p: MediaParams = match params {
            Some(raw) if raw.get().trim() == "null" => MediaParams::default(),
            Some(raw) => {
                serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}"))?
            }
            None => MediaParams::default(),
        };
        if !p.key.is_empty() && action != "Metadata" {
            return Err("key is only supported by Media.Metadata".to_string());
        }
        match action {
            "Open" => {
                if p.value.as_deref().is_none_or(|v| v.is_empty()) {
                    return Err("Media.Open requires a URI or absolute file path".to_string());
                }
            }
            "Position" | "Volume" | "Loop" | "Shuffle" => {}
            _ => {
                if p.value.is_some() {
                    return Err(format!("Media.{action} does not accept a value"));
                }
            }
        }
        if action == "List" && (!p.player.is_empty() || p.all) {
            return Err("Media.List does not take a player selection".to_string());
        }
        let Some(client) = &self.client else {
            return Err(match &self.connect_error {
                Some(err) => format!("MPRIS session bus unavailable: {err}"),
                None => "MPRIS session bus unavailable".to_string(),
            });
        };

        let players = client.list(MEDIA_CALL_TIMEOUT).map_err(|e| e.to_string())?;
        if action == "List" {
            return Ok(Some(raw_value(&players)));
        }
        let players = if !p.player.is_empty() {
            let matched = match_media_players(&players, &p.player);
            if matched.is_empty() {
                return Err(format!("no MPRIS player matches {}", go_quote(&p.player)));
            }
            matched
        } else {
            players
        };

        if p.all {
            if p.value.is_none() && is_media_read(action) {
                let results = self.read_batch(&**client, &players, action, &p.key);
                return Ok(Some(raw_value(&results)));
            }
            let results: Vec<MediaPlayerResult> = players
                .iter()
                .map(|player| {
                    self.execute_entry(
                        &**client,
                        player,
                        action,
                        p.value.as_deref(),
                        &p.key,
                        MEDIA_CALL_TIMEOUT,
                    )
                })
                .collect();
            return Ok(Some(raw_value(&results)));
        }

        if players.is_empty() {
            return Err("no MPRIS players found".to_string());
        }
        let mut unsupported: Option<String> = None;
        for player in &players {
            match client.execute(
                player,
                action,
                p.value.as_deref(),
                &p.key,
                MEDIA_CALL_TIMEOUT,
            ) {
                Ok(result) => return Ok(Some(media_result(result))),
                Err(err) if err.is_unsupported() => {
                    if unsupported.is_none() {
                        unsupported = Some(format!("{player}: {err}"));
                    }
                }
                Err(err) => return Err(format!("{player}: {err}")),
            }
        }
        Err(unsupported.unwrap_or_else(|| "no MPRIS players found".to_string()))
    }
}

// Value import retained for raw_value callers constructing JSON values.
#[allow(dead_code)]
fn _value_marker(_v: Value) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    struct FakeClient {
        players: Vec<String>,
        results: HashMap<String, Result<Option<Box<RawValue>>, MprisError>>,
    }

    impl MediaClient for FakeClient {
        fn list(&self, _timeout: Duration) -> Result<Vec<String>, MprisError> {
            Ok(self.players.clone())
        }
        fn execute(
            &self,
            player: &str,
            _action: &str,
            _value: Option<&str>,
            _key: &str,
            _timeout: Duration,
        ) -> Result<Option<Box<RawValue>>, MprisError> {
            match self.results.get(player) {
                Some(Ok(raw)) => Ok(raw.clone()),
                Some(Err(err)) => Err(err.clone()),
                None => Ok(None),
            }
        }
    }

    fn ctx() -> HandlerCtx {
        let cache = Arc::new(axctl_ipc::StateCache::new());
        HandlerCtx {
            bundle: axctl_ipc::Bundle::default(),
            cache: cache.clone(),
            hub: crate::hub::EventHub::new(cache, Arc::new(std::sync::RwLock::new(None))),
            overview_open: Arc::new(std::sync::RwLock::new(None)),
            keymon_status: None,
            cfg_state: Arc::new(axctl_config::ConfigState::new()),
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_string()).unwrap()
    }

    #[test]
    fn list_and_single_execute_with_fallback() {
        let mut results: HashMap<String, Result<Option<Box<RawValue>>, MprisError>> =
            HashMap::new();
        results.insert(
            "foot".into(),
            Err(MprisError::Unsupported(
                "MPRIS operation not supported: CanPlay is false".into(),
            )),
        );
        results.insert("mpv".into(), Ok(Some(raw_value(&serde_json::json!(true)))));
        let client = Arc::new(FakeClient {
            players: vec!["foot".into(), "mpv".into()],
            results,
        });
        let handler = MediaHandler::new(Some(client), None);
        let ctx = ctx();

        let listed = handler
            .handle(&ctx, "List", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(listed.get(), r#"["foot","mpv"]"#);

        // foot is unsupported for Play, falls through to mpv.
        let played = handler
            .handle(&ctx, "Play", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(played.get(), "true");

        // Selector picks instances with prefix matching.
        let played = handler
            .handle(&ctx, "Play", Some(&raw(r#"{"player":"mp"}"#)))
            .unwrap_err();
        assert_eq!(played, "no MPRIS player matches \"mp\"");
    }

    #[test]
    fn all_reads_batch_and_validation() {
        let client = Arc::new(FakeClient {
            players: vec!["a".into(), "b".into()],
            results: HashMap::new(),
        });
        let handler = MediaHandler::new(Some(client), None);
        let ctx = ctx();
        let all = handler
            .handle(&ctx, "Status", Some(&raw(r#"{"all":true}"#)))
            .unwrap()
            .unwrap();
        assert!(all.get().contains("\"player\":\"a\""), "{}", all.get());
        assert!(all.get().contains("\"result\":\"ok\""), "{}", all.get());

        assert!(
            handler
                .handle(&ctx, "List", Some(&raw(r#"{"player":"a"}"#)))
                .is_err()
        );
        assert!(
            handler
                .handle(&ctx, "Play", Some(&raw(r#"{"value":"x"}"#)))
                .is_err()
        );
        assert!(handler.handle(&ctx, "Open", Some(&raw("{}"))).is_err());
        assert!(
            handler
                .handle(&ctx, "Status", Some(&raw(r#"{"key":"title"}"#)))
                .is_err()
        );
    }

    #[test]
    fn unavailable_client_errors() {
        let handler = MediaHandler::new(None, Some("no bus".into()));
        let ctx = ctx();
        assert_eq!(
            handler.handle(&ctx, "List", Some(&raw("{}"))).unwrap_err(),
            "MPRIS session bus unavailable: no bus"
        );
        let handler = MediaHandler::new(None, None);
        assert_eq!(
            handler.handle(&ctx, "List", Some(&raw("{}"))).unwrap_err(),
            "MPRIS session bus unavailable"
        );
    }

    #[test]
    fn selector_matching() {
        let players = vec![
            "foot".to_string(),
            "foot.instance1".to_string(),
            "mpv".to_string(),
        ];
        assert_eq!(
            match_media_players(&players, "foot"),
            vec!["foot".to_string(), "foot.instance1".to_string()]
        );
        assert_eq!(
            match_media_players(&players, "mpv"),
            vec!["mpv".to_string()]
        );
    }

    #[test]
    fn thread_safety_sanity() {
        let _lock = Mutex::new(());
    }
}
