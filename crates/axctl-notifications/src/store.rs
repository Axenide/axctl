use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use zbus::wire::{OwnedVariant, Variant};

use crate::{Core, Emit, Event, MAX_HISTORY, MAX_IMAGE_SIZE, Notification, NotificationError};

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn publish(core: &Core, event: Event) {
    let mut event = event;
    resolve_image_for_serve(core, &mut event.notification);
    let mut listeners = core.listeners.lock().unwrap();
    listeners.retain(|slot| match slot.sender.try_send(event.clone()) {
        Ok(()) => true,
        Err(std::sync::mpsc::TrySendError::Full(_)) => true,
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => false,
    });
}

struct StateBackup {
    active: BTreeMap<u32, Notification>,
    history: Vec<Notification>,
    deadlines: HashMap<u32, Instant>,
    generations: HashMap<u32, u64>,
    remaining: HashMap<u32, Duration>,
    next_id: u32,
    persist_seq: u64,
    dnd: bool,
}

fn backup_state(state: &crate::State) -> StateBackup {
    StateBackup {
        active: state.active.clone(),
        history: state.history.clone(),
        deadlines: state.deadlines.clone(),
        generations: state.generations.clone(),
        remaining: state.remaining.clone(),
        next_id: state.next_id,
        persist_seq: state.persist_seq,
        dnd: state.dnd,
    }
}

fn restore_state(core: &Core, backup: StateBackup) {
    let mut state = core.state.lock().unwrap();
    state.active = backup.active;
    state.history = backup.history;
    state.deadlines = backup.deadlines;
    state.generations = backup.generations;
    state.remaining = backup.remaining;
    state.next_id = backup.next_id;
    state.persist_seq = backup.persist_seq;
    state.dnd = backup.dnd;
}

fn validate_actions(actions: &[crate::Action]) -> Result<(), NotificationError> {
    let mut seen = HashSet::new();
    for action in actions {
        if action.id.is_empty() {
            return Err(NotificationError::EmptyActionId);
        }
        if !seen.insert(&action.id) {
            return Err(NotificationError::DuplicateActionId(action.id.clone()));
        }
    }
    Ok(())
}

pub(crate) fn insert(
    core: &Arc<Core>,
    replaces_id: u32,
    input: Notification,
    timeout: i32,
) -> Result<u32, NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    insert_locked(core, replaces_id, input, timeout)
}

fn insert_locked(
    core: &Arc<Core>,
    replaces_id: u32,
    mut input: Notification,
    timeout: i32,
) -> Result<u32, NotificationError> {
    if input.app_name.is_empty() {
        input.app_name = "Unknown".to_string();
    }
    if input.time == 0 {
        input.time = now_millis();
    }
    if core.state.lock().unwrap().closed {
        return Err(NotificationError::Closed);
    }
    validate_actions(&input.actions)?;
    normalize_input_image(core, &mut input.image)?;
    normalize_input_image(core, &mut input.app_icon)?;
    let (id, snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        if state.closed {
            return Err(NotificationError::Closed);
        }
        let backup = backup_state(&state);
        let mut id = replaces_id;
        let replacing = state.active.get(&id).cloned();
        if id == 0 || replacing.is_none() {
            if state.active.len() >= crate::MAX_ACTIVE_NOTIFICATIONS {
                return Err(NotificationError::TooManyActive);
            }
            id = state.next_id;
            if id == 0 {
                id = 1;
            }
            if state.active.contains_key(&id) {
                loop {
                    id = id.wrapping_add(1);
                    if id == 0 {
                        id = 1;
                    }
                    if !state.active.contains_key(&id) {
                        break;
                    }
                }
            }
            state.next_id = id.wrapping_add(1);
            if state.next_id == 0 {
                state.next_id = 1;
            }
        }
        input.id = id;
        input.popup = !state.dnd && input.popup;
        input.timeout = timeout;
        state.active.insert(id, input.clone());
        if let Some(old) = replacing {
            state.timers_remove(id);
            if input.transient {
                state.history.retain(|entry| entry.id != id);
            } else if let Some(entry) = state.history.iter_mut().find(|entry| entry.id == old.id) {
                *entry = input.clone();
            } else {
                state.history.push(input.clone());
            }
        } else if !input.transient {
            state.history.push(input.clone());
        }
        if state.history.len() > MAX_HISTORY {
            let excess = state.history.len() - MAX_HISTORY;
            state.history.drain(..excess);
        }
        let snapshot = snapshot_state(&mut state);
        (id, snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    if timeout > 0 {
        schedule_timer_arc(core, id, Duration::from_millis(timeout as u64));
    }
    publish(
        core,
        Event {
            event_type: "received".to_string(),
            notification: input,
            action_id: String::new(),
            reason: 0,
        },
    );
    gc_unreferenced_images(core);
    Ok(id)
}

trait TimerState {
    fn timers_remove(&mut self, id: u32);
}

impl TimerState for crate::State {
    fn timers_remove(&mut self, id: u32) {
        self.deadlines.remove(&id);
        self.remaining.remove(&id);
        self.generations
            .insert(id, self.generations.get(&id).copied().unwrap_or(0) + 1);
    }
}

fn emit_closed(core: &Core, notification: Notification, reason: u32) {
    core.emit(Emit::NotificationClosed {
        id: notification.id,
        reason,
    });
    publish(
        core,
        Event {
            event_type: "closed".to_string(),
            notification,
            action_id: String::new(),
            reason,
        },
    );
}

fn close_mutate_locked(
    core: &Core,
    id: u32,
    expected: Option<(u64, Instant)>,
) -> Result<Option<Notification>, NotificationError> {
    let (notification, snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        if let Some((generation, deadline)) = expected {
            if state.closed
                || state.generations.get(&id).copied() != Some(generation)
                || state.deadlines.get(&id) != Some(&deadline)
            {
                return Ok(None);
            }
        }
        if !state.active.contains_key(&id) {
            return Ok(None);
        }
        let backup = backup_state(&state);
        let mut notification = state
            .active
            .remove(&id)
            .expect("active notification checked above");
        state.timers_remove(id);
        notification.popup = false;
        for entry in state.history.iter_mut() {
            if entry.id == id {
                entry.popup = false;
                break;
            }
        }
        let snapshot = snapshot_state(&mut state);
        (notification, snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    Ok(Some(notification))
}

fn close_locked(
    core: &Core,
    id: u32,
    reason: u32,
    expected: Option<(u64, Instant)>,
) -> Result<bool, NotificationError> {
    let Some(notification) = close_mutate_locked(core, id, expected)? else {
        return Ok(false);
    };
    emit_closed(core, notification, reason);
    Ok(true)
}

pub(crate) fn close_notification(
    core: &Core,
    id: u32,
    reason: u32,
) -> Result<bool, NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    close_locked(core, id, reason, None)
}

fn requeue_expiry(core: &Core, id: u32, generation: u64) {
    let retry_deadline = Instant::now() + Duration::from_secs(1);
    let valid = {
        let mut state = core.state.lock().unwrap();
        if state.closed
            || !state.active.contains_key(&id)
            || state.generations.get(&id).copied() != Some(generation)
        {
            false
        } else {
            state.deadlines.insert(id, retry_deadline);
            true
        }
    };
    if valid {
        core.scheduler.push(retry_deadline, id as u64, generation);
    }
}

pub(crate) fn expire_notification(
    core: &Core,
    id: u32,
    generation: u64,
    deadline: Instant,
) -> Result<bool, NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    match close_locked(core, id, 1, Some((generation, deadline))) {
        Err(err) => {
            requeue_expiry(core, id, generation);
            Err(err)
        }
        Ok(closed) => Ok(closed),
    }
}

pub(crate) fn notify_internal(
    core: &Arc<Core>,
    mut input: Notification,
) -> Result<u32, NotificationError> {
    if input.time == 0 {
        input.time = now_millis();
    }
    if input.timeout < 0 {
        input.timeout = if input.urgency == 2 { 0 } else { 5000 };
    }
    let _guard = core.mutation_lock.lock().unwrap();
    let mut replaces_id = 0u32;
    if !input.replace_key.is_empty() {
        let state = core.state.lock().unwrap();
        for (id, current) in &state.active {
            if current.replace_key == input.replace_key {
                replaces_id = *id;
                break;
            }
        }
    }
    let timeout = input.timeout;
    insert_locked(core, replaces_id, input, timeout)
}

pub(crate) fn pause(core: &Core, id: u32) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let mut state = core.state.lock().unwrap();
    if !state.active.contains_key(&id) {
        return Err(NotificationError::NotFound(id));
    }
    if let Some(deadline) = state.deadlines.remove(&id) {
        let next_gen = state.generations.get(&id).copied().unwrap_or(0) + 1;
        state.generations.insert(id, next_gen);
        let remaining = deadline.saturating_duration_since(Instant::now());
        state.remaining.insert(id, remaining);
    }
    Ok(())
}

pub(crate) fn resume(core: &Arc<Core>, id: u32) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let remaining = {
        let mut state = core.state.lock().unwrap();
        if !state.active.contains_key(&id) {
            return Err(NotificationError::NotFound(id));
        }
        state.remaining.remove(&id)
    };
    let Some(remaining) = remaining else {
        return Ok(());
    };
    if remaining.is_zero() {
        return match close_locked(core, id, 1, None) {
            Ok(true) => Ok(()),
            Ok(false) => Err(NotificationError::NotFound(id)),
            Err(error) => {
                let mut state = core.state.lock().unwrap();
                if state.active.contains_key(&id) {
                    state.remaining.entry(id).or_insert(remaining);
                }
                Err(error)
            }
        };
    }
    schedule_timer_arc(core, id, remaining);
    Ok(())
}

pub(crate) fn invoke_action(
    core: &Core,
    id: u32,
    action_id: &str,
) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let notification = {
        let state = core.state.lock().unwrap();
        let notification = state
            .active
            .get(&id)
            .cloned()
            .ok_or(NotificationError::NotActive(id))?;
        if !notification.actions.iter().any(|a| a.id == action_id) {
            return Err(NotificationError::UnknownAction(action_id.to_string()));
        }
        notification
    };
    if notification.resident {
        core.emit(Emit::ActionInvoked {
            id,
            action: action_id.to_string(),
        });
        publish(
            core,
            Event {
                event_type: "action-invoked".to_string(),
                notification,
                action_id: action_id.to_string(),
                reason: 0,
            },
        );
        return Ok(());
    }
    let Some(closed) = close_mutate_locked(core, id, None)? else {
        return Err(NotificationError::NotActive(id));
    };
    core.emit(Emit::ActionInvoked {
        id,
        action: action_id.to_string(),
    });
    publish(
        core,
        Event {
            event_type: "action-invoked".to_string(),
            notification,
            action_id: action_id.to_string(),
            reason: 0,
        },
    );
    emit_closed(core, closed, 2);
    Ok(())
}

pub(crate) fn delete(core: &Core, id: u32) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let (closed, snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        if !state.active.contains_key(&id) && !state.history.iter().any(|n| n.id == id) {
            return Err(NotificationError::NotFound(id));
        }
        let backup = backup_state(&state);
        let closed = state.active.remove(&id).map(|mut notification| {
            state.timers_remove(id);
            notification.popup = false;
            notification
        });
        state.history.retain(|n| n.id != id);
        let snapshot = snapshot_state(&mut state);
        (closed, snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    if let Some(notification) = closed {
        emit_closed(core, notification, 2);
    }
    publish(
        core,
        Event {
            event_type: "deleted".to_string(),
            notification: Notification {
                id,
                ..Default::default()
            },
            action_id: String::new(),
            reason: 0,
        },
    );
    gc_unreferenced_images(core);
    Ok(())
}

pub(crate) fn clear_history(core: &Core) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let (snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        let backup = backup_state(&state);
        state.history = Vec::new();
        let snapshot = snapshot_state(&mut state);
        (snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    publish(
        core,
        Event {
            event_type: "history-cleared".to_string(),
            ..Default::default()
        },
    );
    gc_unreferenced_images(core);
    Ok(())
}

pub(crate) fn clear_all(core: &Core) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let (closed, snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        let backup = backup_state(&state);
        let active = std::mem::take(&mut state.active);
        let mut closed: Vec<Notification> = Vec::with_capacity(active.len());
        for (id, mut notification) in active {
            state.timers_remove(id);
            notification.popup = false;
            closed.push(notification);
        }
        closed.sort_by_key(|notification| notification.time);
        state.history = Vec::new();
        let snapshot = snapshot_state(&mut state);
        (closed, snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    for notification in closed {
        emit_closed(core, notification, 2);
    }
    publish(
        core,
        Event {
            event_type: "history-cleared".to_string(),
            ..Default::default()
        },
    );
    gc_unreferenced_images(core);
    Ok(())
}

pub(crate) fn set_do_not_disturb(core: &Core, enabled: bool) -> Result<(), NotificationError> {
    let _guard = core.mutation_lock.lock().unwrap();
    let (snapshot, backup) = {
        let mut state = core.state.lock().unwrap();
        let backup = backup_state(&state);
        state.dnd = enabled;
        let snapshot = snapshot_state(&mut state);
        (snapshot, backup)
    };
    if let Err(err) = save_snapshot(core, snapshot) {
        restore_state(core, backup);
        return Err(NotificationError::Persistence(err));
    }
    publish(
        core,
        Event {
            event_type: "dnd-changed".to_string(),
            ..Default::default()
        },
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    version: u32,
    // Go wrote a nil slice as JSON null for an empty history.
    #[serde(default, deserialize_with = "de_history")]
    history: Vec<Notification>,
    dnd: bool,
}

fn de_history<'de, D>(deserializer: D) -> Result<Vec<Notification>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let history = Option::<Vec<Notification>>::deserialize(deserializer)?;
    Ok(history.unwrap_or_default())
}

struct PersistSnapshot {
    seq: u64,
    persisted: Persisted,
}

const MAX_STATE_FILE_SIZE: u64 = 64 * 1024 * 1024;
// Maximum unreferenced cached images retained beyond the grace window.
const MAX_IMAGE_FILES: usize = 512;
const IMAGE_GC_GRACE: Duration = Duration::from_secs(60);
const MAX_ENCRYPTED_STATE_FILE_SIZE: u64 = MAX_STATE_FILE_SIZE + 512 * 1024;
const STATE_MAGIC: &[u8] = b"AXN1";
const STATE_VERSION: u8 = 1;
const STATE_AAD: &[u8] = b"axctl notifications history v1:notifications.json";
const IMAGE_MAGIC: &[u8] = b"AXI1";
const IMAGE_VERSION: u8 = 1;

#[derive(Debug)]
pub(crate) enum ImageCacheError {
    KeyUnavailable(String),
    Other(String),
}

impl std::fmt::Display for ImageCacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyUnavailable(msg) | Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ImageCacheError {}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        let hashed: [u8; 32] = sha2::Sha256::digest(key).into();
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner_hasher = sha2::Sha256::new();
    inner_hasher.update(key_block.iter().map(|b| b ^ 0x36).collect::<Vec<u8>>());
    inner_hasher.update(message);
    let inner: [u8; 32] = inner_hasher.finalize().into();
    let mut outer_hasher = sha2::Sha256::new();
    outer_hasher.update(key_block.iter().map(|b| b ^ 0x5c).collect::<Vec<u8>>());
    outer_hasher.update(inner);
    outer_hasher.finalize().into()
}

fn image_key(core: &Core) -> Result<Vec<u8>, ImageCacheError> {
    if writes_blocked(core) {
        let cache = core.key_cache.lock().unwrap();
        let msg = if cache.pending_ciphertext {
            "persisted history is locked; unlock the keyring and restart the daemon".to_string()
        } else {
            "persisted history path is not a private regular file or directory".to_string()
        };
        return Err(ImageCacheError::KeyUnavailable(msg));
    }
    get_key(core, true).map_err(ImageCacheError::KeyUnavailable)
}

fn cached_key(core: &Core) -> Option<Vec<u8>> {
    match &core.key_cache.lock().unwrap().state {
        crate::KeyState::Available(key) => Some(key.clone()),
        _ => None,
    }
}

fn random_nonce() -> Result<[u8; 12], String> {
    let mut nonce_bytes = [0u8; 12];
    let mut file = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
    file.read_exact(&mut nonce_bytes)
        .map_err(|e| e.to_string())?;
    Ok(nonce_bytes)
}

fn encrypt_blob(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    let nonce_bytes = random_nonce()?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    let mut out = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|e| e.to_string())?;
    out.splice(0..0, nonce_bytes);
    Ok(out)
}

fn decrypt_blob(key: &[u8], data: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 12 + 16 {
        return Err("ciphertext too short".to_string());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
    cipher
        .decrypt(
            Nonce::from_slice(&data[..12]),
            Payload {
                msg: &data[12..],
                aad,
            },
        )
        .map_err(|e| e.to_string())
}

fn image_aad(filename: &str) -> String {
    format!("axctl notifications image v1:{filename}")
}

fn encrypt_image(key: &[u8], filename: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let blob = encrypt_blob(key, plaintext, image_aad(filename).as_bytes())?;
    let mut out = Vec::with_capacity(4 + 1 + blob.len());
    out.extend_from_slice(IMAGE_MAGIC);
    out.push(IMAGE_VERSION);
    out.extend_from_slice(&blob);
    Ok(out)
}

fn decrypt_image(key: &[u8], filename: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 4 + 1 + 12 + 16 || &data[0..4] != IMAGE_MAGIC {
        return Err("invalid encrypted notification image".to_string());
    }
    if data[4] != IMAGE_VERSION {
        return Err("unsupported notification image format version".to_string());
    }
    decrypt_blob(key, &data[5..], image_aad(filename).as_bytes())
}

pub(crate) fn is_encrypted_image_file(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    match std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut magic)) {
        Ok(()) => &magic == IMAGE_MAGIC,
        Err(_) => false,
    }
}
const KEY_BACKOFF: Duration = Duration::from_secs(30);

fn current_euid() -> u32 {
    unsafe { libc::getuid() }
}

fn repair_private_file_mode(path: &Path) {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return,
    };
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return;
    }
    if metadata.mode() & 0o077 != 0 {
        match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            Ok(()) => {
                eprintln!(
                    "[notifications] repaired permissions on {} to 0600",
                    path.display()
                )
            }
            Err(err) => {
                eprintln!(
                    "[notifications] could not repair permissions on {}: {err}",
                    path.display()
                )
            }
        }
    }
}

fn repair_private_dir_mode(path: &Path) {
    if path.as_os_str() == "." {
        return;
    }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(_) => return,
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return;
    }
    if metadata.mode() & 0o077 != 0 {
        match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)) {
            Ok(()) => {
                eprintln!(
                    "[notifications] repaired permissions on {} to 0700",
                    path.display()
                )
            }
            Err(err) => {
                eprintln!(
                    "[notifications] could not repair permissions on {}: {err}",
                    path.display()
                )
            }
        }
    }
}

fn ensure_private_dir(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(format!("state directory is a symlink: {}", path.display()));
            }
            if !metadata.is_dir() {
                return Err(format!("state path is not a directory: {}", path.display()));
            }
            repair_private_dir_mode(path);
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|e| e.to_string()),
        Err(err) => Err(err.to_string()),
    }
}

fn writes_blocked(core: &Core) -> bool {
    let cache = core.key_cache.lock().unwrap();
    cache.pending_ciphertext || cache.persistence_blocked || cache.state_lock_blocked
}

pub(crate) fn open_state_lock(state_path: &Path) -> (Option<std::fs::File>, bool) {
    let mut lock_os = state_path.to_path_buf().into_os_string();
    lock_os.push(".lock");
    let lock_path = std::path::PathBuf::from(lock_os);
    if let Some(parent) = state_path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = ensure_private_dir(parent) {
                eprintln!(
                    "[notifications] could not lock notification history at {}: {err}; persistence blocked",
                    lock_path.display()
                );
                return (None, true);
            }
        }
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&lock_path)
    {
        Ok(file) => {
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                (Some(file), false)
            } else {
                let err = std::io::Error::last_os_error();
                eprintln!(
                    "[notifications] could not lock notification history at {}: {err}; persistence blocked",
                    lock_path.display()
                );
                (None, true)
            }
        }
        Err(err) => {
            eprintln!(
                "[notifications] could not open state lock {}: {err}; persistence blocked",
                lock_path.display()
            );
            (None, true)
        }
    }
}

fn get_key(core: &Core, allow_create: bool) -> Result<Vec<u8>, String> {
    let mut cache = core.key_cache.lock().unwrap();
    match &cache.state {
        crate::KeyState::Available(key) => return Ok(key.clone()),
        crate::KeyState::Unavailable { at, msg } if at.elapsed() < KEY_BACKOFF => {
            return Err(msg.clone());
        }
        _ => {}
    }
    match core.key_provider.history_key(allow_create) {
        Ok(key) if key.len() == 32 => {
            cache.state = crate::KeyState::Available(key.clone());
            Ok(key)
        }
        Ok(_) => {
            let msg = "invalid notification history key size".to_string();
            cache.state = crate::KeyState::Unavailable {
                at: Instant::now(),
                msg: msg.clone(),
            };
            Err(msg)
        }
        Err(msg) => {
            cache.state = crate::KeyState::Unavailable {
                at: Instant::now(),
                msg: msg.clone(),
            };
            Err(msg)
        }
    }
}

pub(crate) fn encrypt_state(key: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let blob = encrypt_blob(key, plaintext, STATE_AAD)?;
    let mut out = Vec::with_capacity(4 + 1 + blob.len());
    out.extend_from_slice(STATE_MAGIC);
    out.push(STATE_VERSION);
    out.extend_from_slice(&blob);
    Ok(out)
}

pub(crate) fn decrypt_state(key: &[u8], data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 4 + 1 + 12 + 16 || &data[0..4] != STATE_MAGIC {
        return Err("invalid encrypted notification history".to_string());
    }
    if data[4] != STATE_VERSION {
        return Err("unsupported notification history format version".to_string());
    }
    decrypt_blob(key, &data[5..], STATE_AAD)
}

fn snapshot_state(state: &mut crate::State) -> PersistSnapshot {
    state.persist_seq = state.persist_seq.wrapping_add(1);
    if state.persist_seq == 0 {
        state.persist_seq = 1;
    }
    PersistSnapshot {
        seq: state.persist_seq,
        persisted: Persisted {
            version: 1,
            history: state.history.clone(),
            dnd: state.dnd,
        },
    }
}

fn quarantine_state_file(path: &Path) -> Option<std::path::PathBuf> {
    let base = path.file_name()?.to_string_lossy().into_owned();
    let mut n = 0u32;
    loop {
        let suffix = if n == 0 {
            ".corrupt".to_string()
        } else {
            format!(".corrupt-{n}")
        };
        let candidate = path.with_file_name(format!("{base}{suffix}"));
        if !candidate.exists() {
            return match std::fs::rename(path, &candidate) {
                Ok(()) => Some(candidate),
                Err(_) => None,
            };
        }
        n += 1;
        if n > 10_000 {
            return None;
        }
    }
}

fn discard_corrupt_state_file(path: &Path, reason: String) {
    match quarantine_state_file(path) {
        Some(quarantined) => eprintln!(
            "[notifications] discarding corrupt notification history at {} ({reason}); quarantined to {}",
            path.display(),
            quarantined.display()
        ),
        None => eprintln!(
            "[notifications] discarding corrupt notification history at {} ({reason}); starting empty",
            path.display()
        ),
    }
}

enum StateFileGate {
    Missing,
    Proceed,
    Blocked,
    Quarantine(String),
}

fn gate_state_file(core: &Core) -> StateFileGate {
    let path = &core.state_path;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Ok(metadata) = std::fs::symlink_metadata(parent) {
                if metadata.file_type().is_symlink() {
                    return StateFileGate::Blocked;
                }
                if metadata.is_dir() && metadata.mode() & 0o077 != 0 {
                    repair_private_dir_mode(parent);
                }
            }
        }
    }
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => StateFileGate::Missing,
        Err(err) => StateFileGate::Quarantine(err.to_string()),
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return StateFileGate::Quarantine("state file is a symlink".to_string());
            }
            if !metadata.file_type().is_file() {
                return StateFileGate::Quarantine("state file is not a regular file".to_string());
            }
            if metadata.uid() != current_euid() {
                return StateFileGate::Quarantine(
                    "state file is owned by another user".to_string(),
                );
            }
            if metadata.mode() & 0o077 != 0 {
                repair_private_file_mode(path);
            }
            StateFileGate::Proceed
        }
    }
}

fn apply_persisted(core: &Core, persisted: Persisted) {
    let mut state = core.state.lock().unwrap();
    state.history = persisted.history;
    state.dnd = persisted.dnd;
    for entry in state.history.iter_mut() {
        entry.popup = false;
    }
    if state.history.len() > MAX_HISTORY {
        let excess = state.history.len() - MAX_HISTORY;
        state.history.drain(..excess);
    }
    let max_id = state.history.iter().map(|n| n.id).max();
    if let Some(max_id) = max_id {
        if max_id >= state.next_id {
            state.next_id = max_id.wrapping_add(1);
            if state.next_id == 0 {
                state.next_id = 1;
            }
        }
    }
}

pub(crate) fn load(core: &Core) {
    let path = &core.state_path;
    match gate_state_file(core) {
        StateFileGate::Missing => return,
        StateFileGate::Blocked => {
            core.key_cache.lock().unwrap().persistence_blocked = true;
            eprintln!(
                "[notifications] state directory {} is a symlink; persistence blocked",
                path.display()
            );
            return;
        }
        StateFileGate::Quarantine(reason) => {
            discard_corrupt_state_file(path, reason);
            return;
        }
        StateFileGate::Proceed => {}
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
        Err(err) => {
            discard_corrupt_state_file(path, err.to_string());
            return;
        }
    };
    if let Ok(metadata) = file.metadata() {
        if metadata.len() > MAX_ENCRYPTED_STATE_FILE_SIZE {
            discard_corrupt_state_file(
                path,
                "persisted notification history exceeds maximum size".to_string(),
            );
            return;
        }
    }
    let mut data = Vec::new();
    if let Err(err) = file
        .take(MAX_ENCRYPTED_STATE_FILE_SIZE + 1)
        .read_to_end(&mut data)
    {
        discard_corrupt_state_file(path, err.to_string());
        return;
    }
    if data.starts_with(STATE_MAGIC) {
        let key = match get_key(core, false) {
            Ok(key) => key,
            Err(_) => {
                core.key_cache.lock().unwrap().pending_ciphertext = true;
                eprintln!(
                    "[notifications] persisted history at {} is encrypted but the key is unavailable; starting degraded without modifying it",
                    path.display()
                );
                return;
            }
        };
        let persisted = match decrypt_state(&key, &data).and_then(|plaintext| {
            serde_json::from_slice(&plaintext)
                .map_err(|e| format!("parse notification history: {e}"))
        }) {
            Ok(persisted) => persisted,
            Err(err) => {
                discard_corrupt_state_file(path, format!("decrypt notification history: {err}"));
                return;
            }
        };
        apply_persisted(core, persisted);
        return;
    }
    if data.len() as u64 > MAX_STATE_FILE_SIZE {
        discard_corrupt_state_file(
            path,
            "persisted notification history exceeds maximum size".to_string(),
        );
        return;
    }
    let persisted: Persisted = match serde_json::from_slice(&data) {
        Ok(persisted) => persisted,
        Err(err) => {
            discard_corrupt_state_file(path, format!("parse notification history: {err}"));
            return;
        }
    };
    apply_persisted(core, persisted);
}

fn migrate_plain_cache_file(core: &Core, path: &Path) -> Option<String> {
    if !path.is_file() || is_encrypted_image_file(path) {
        return None;
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!(
                "[notifications] migrate legacy image {}: {err}",
                path.display()
            );
            return None;
        }
    };
    if bytes.len() > MAX_IMAGE_SIZE {
        eprintln!(
            "[notifications] migrate legacy image {}: image exceeds maximum size",
            path.display()
        );
        return None;
    }
    let ext = source_image_ext(path, &bytes);
    match save_image_bytes(core, &bytes, &ext) {
        Ok(name) => {
            let old_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            if Some(&name) == old_name.as_ref() {
                return None;
            }
            Some(name)
        }
        Err(err) => {
            eprintln!(
                "[notifications] migrate legacy image {}: {err}",
                path.display()
            );
            None
        }
    }
}

pub(crate) fn migrate_legacy_images(core: &Core) {
    if writes_blocked(core) {
        return;
    }
    let _guard = core.mutation_lock.lock().unwrap();
    let (snapshot, backup, old_plain_files) = {
        let mut state = core.state.lock().unwrap();
        let backup = backup_state(&state);
        let mut changed = false;
        let mut old_plain_files: Vec<std::path::PathBuf> = Vec::new();
        for entry in state.history.iter_mut() {
            let raw = entry.image.clone();
            if raw.is_empty() {
                continue;
            }
            if is_bare_filename(&raw) {
                let path = core.image_dir.join(&raw);
                if let Some(name) = migrate_plain_cache_file(core, &path) {
                    entry.image = name;
                    changed = true;
                    old_plain_files.push(path);
                }
                continue;
            }
            let path = Path::new(&raw);
            if !path.is_absolute() {
                continue;
            }
            if path.parent() == Some(core.image_dir.as_path()) {
                let Some(name) = path.file_name() else {
                    continue;
                };
                match migrate_plain_cache_file(core, path) {
                    Some(new_name) => {
                        entry.image = new_name;
                        old_plain_files.push(path.to_path_buf());
                    }
                    None => {
                        entry.image = name.to_string_lossy().into_owned();
                    }
                }
                changed = true;
                continue;
            }
            match cache_image_from_path(core, path) {
                Ok(Some(name)) => {
                    entry.image = name;
                    changed = true;
                }
                Ok(None) => {}
                Err(err) => {
                    eprintln!(
                        "[notifications] migrate legacy image {}: {err}",
                        path.display()
                    )
                }
            }
        }
        if !changed {
            return;
        }
        let snapshot = snapshot_state(&mut state);
        (snapshot, backup, old_plain_files)
    };
    match save_snapshot(core, snapshot) {
        Ok(()) => {
            for old in old_plain_files {
                let _ = std::fs::remove_file(old);
            }
        }
        Err(err) => {
            restore_state(core, backup);
            eprintln!("[notifications] persist migrated images: {err}");
        }
    }
}

fn persisted_json(persisted: &Persisted) -> Result<String, String> {
    let data = serde_json::to_string_pretty(persisted).map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_STATE_FILE_SIZE {
        return Err("persisted notification history exceeds maximum size".to_string());
    }
    Ok(data)
}

fn save_snapshot(core: &Core, snapshot: PersistSnapshot) -> Result<(), String> {
    let plaintext = persisted_json(&snapshot.persisted)?;
    if writes_blocked(core) {
        return Ok(());
    }
    let key = match get_key(core, true) {
        Ok(key) => key,
        Err(_) => return Ok(()),
    };
    let data = encrypt_state(&key, plaintext.as_bytes())?;
    let dir = core
        .state_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    ensure_private_dir(&dir)?;
    let mut persist = core.persist_lock.lock().unwrap();
    if snapshot.seq <= persist.last_written_seq {
        return Ok(());
    }
    let tmp_path = dir.join(format!(".notifications-{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|e| e.to_string())?;
        file.write_all(&data).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp_path, &core.state_path).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&tmp_path);
    if result.is_ok() {
        if let Ok(dir_file) = std::fs::File::open(&dir) {
            let _ = dir_file.sync_all();
        }
        persist.last_written_seq = snapshot.seq;
    }
    result
}

// --- hints & images ---

pub(crate) fn hint_string(variant: Option<&OwnedVariant>) -> Option<String> {
    match variant.map(|v| &**v) {
        Some(Variant::Str(s)) => Some(s.to_string()),
        _ => None,
    }
}

pub(crate) fn hint_bool(variant: Option<&OwnedVariant>) -> Option<bool> {
    match variant.map(|v| &**v) {
        Some(Variant::Bool(b)) => Some(*b),
        _ => None,
    }
}

pub(crate) fn hint_uint8(variant: Option<&OwnedVariant>) -> Option<u8> {
    match variant.map(|v| &**v) {
        Some(Variant::U8(v)) => Some(*v),
        Some(Variant::I32(v)) if (0..=255).contains(v) => Some(*v as u8),
        _ => None,
    }
}

pub(crate) struct ImageData {
    pub width: i32,
    pub height: i32,
    pub row_stride: i32,
    pub has_alpha: bool,
    pub bits_per_sample: i32,
    pub channels: i32,
    pub data: Vec<u8>,
}

pub(crate) fn parse_image_data(variant: &OwnedVariant) -> Result<ImageData, String> {
    let Variant::Structure(structure) = &**variant else {
        return Err("invalid notification image data".to_string());
    };
    let fields = structure.fields();
    if fields.len() != 7 {
        return Err("invalid notification image data".to_string());
    }
    let get_i32 = |idx: usize| -> Result<i32, String> {
        match &fields[idx] {
            Variant::I32(v) => Ok(*v),
            other => Err(format!(
                "invalid notification image field type: {}",
                other.value_signature()
            )),
        }
    };
    let has_alpha = match &fields[3] {
        Variant::Bool(b) => *b,
        _ => return Err("invalid notification image field type".to_string()),
    };
    let data = match &fields[6] {
        Variant::Array(array) => array
            .inner()
            .iter()
            .map(|item| match item {
                Variant::U8(b) => Ok(*b),
                _ => Err("invalid notification image data byte".to_string()),
            })
            .collect::<Result<Vec<u8>, String>>()?,
        _ => return Err("invalid notification image data".to_string()),
    };
    Ok(ImageData {
        width: get_i32(0)?,
        height: get_i32(1)?,
        row_stride: get_i32(2)?,
        has_alpha,
        bits_per_sample: get_i32(4)?,
        channels: get_i32(5)?,
        data,
    })
}

fn is_bare_filename(value: &str) -> bool {
    !value.is_empty() && !value.contains('/') && !value.contains('\\')
}

fn write_atomic(dir: &Path, final_path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        if attempt > 1000 {
            return Err("could not create temporary notification image file".to_string());
        }
        let counter = IMAGE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_path = dir.join(format!(".tmp-{}-{counter}-{nanos}", std::process::id()));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.to_string()),
        };
        let write_result = file.write_all(bytes).and_then(|_| file.sync_all());
        drop(file);
        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(err.to_string());
        }
        match std::fs::rename(&tmp_path, final_path) {
            Ok(()) => return Ok(()),
            Err(err) if final_path.is_file() => {
                let _ = std::fs::remove_file(&tmp_path);
                let _ = err;
                return Ok(());
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp_path);
                return Err(err.to_string());
            }
        }
    }
}

fn materialize_image(core: &Core, filename: &str, cached: &Path) -> Option<std::path::PathBuf> {
    let serve_path = core.image_serve_dir.join(filename);
    if serve_path.is_file() {
        return Some(serve_path);
    }
    let key = cached_key(core)?;
    let data = std::fs::read(cached).ok()?;
    let plaintext = decrypt_image(&key, filename, &data).ok()?;
    ensure_private_dir(&core.image_serve_dir).ok()?;
    write_atomic(&core.image_serve_dir, &serve_path, &plaintext).ok()?;
    if let Ok(dir_file) = std::fs::File::open(&core.image_serve_dir) {
        let _ = dir_file.sync_all();
    }
    Some(serve_path)
}

fn resolve_cached_name(core: &Core, value: &str) -> String {
    if !is_bare_filename(value) {
        return value.to_string();
    }
    let cached = core.image_dir.join(value);
    if !cached.is_file() {
        return value.to_string();
    }
    if !is_encrypted_image_file(&cached) {
        return cached.to_string_lossy().into_owned();
    }
    match materialize_image(core, value, &cached) {
        Some(serve_path) => serve_path.to_string_lossy().into_owned(),
        None => cached.to_string_lossy().into_owned(),
    }
}

pub(crate) fn resolve_image_for_serve(core: &Core, notification: &mut Notification) {
    let image = notification.image.clone();
    notification.image = resolve_cached_name(core, &image);
    let app_icon = notification.app_icon.clone();
    notification.app_icon = resolve_cached_name(core, &app_icon);
}

pub(crate) fn sweep_serve_dir(core: &Core) {
    let dir = &core.image_serve_dir;
    let Ok(metadata) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if metadata.file_type().is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn prune_serve_dir(core: &Core, referenced: &HashSet<String>) {
    let dir = &core.image_serve_dir;
    let Ok(metadata) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !referenced.contains(&name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

pub(crate) fn image_ext_by_magic(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else if bytes.starts_with(b"BM") {
        Some("bmp")
    } else if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        Some("ico")
    } else if bytes.starts_with(&[0x49, 0x49, 0x2a, 0x00])
        || bytes.starts_with(&[0x4d, 0x4d, 0x00, 0x2a])
    {
        Some("tiff")
    } else if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && matches!(&bytes[8..12], b"avif" | b"avis" | b"mif1" | b"msf1")
    {
        Some("avif")
    } else if sniff_svg(bytes) {
        Some("svg")
    } else {
        None
    }
}

fn sniff_svg(bytes: &[u8]) -> bool {
    let window = &bytes[..bytes.len().min(1024)];
    let lowered: Vec<u8> = window.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut start = 0usize;
    if lowered.starts_with(&[0xef, 0xbb, 0xbf]) {
        start = 3;
    }
    while start < lowered.len() && lowered[start].is_ascii_whitespace() {
        start += 1;
    }
    let rest = &lowered[start..];
    if rest.starts_with(b"<svg") {
        return true;
    }
    rest.starts_with(b"<?xml") && rest.windows(4).any(|window| window == b"<svg")
}

fn sanitize_image_ext(ext: &str) -> Option<String> {
    let lowered = ext.trim().trim_start_matches('.').to_lowercase();
    if (1..=8).contains(&lowered.len()) && lowered.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Some(lowered)
    } else {
        None
    }
}

fn read_cacheable_image(path: &Path) -> Option<Vec<u8>> {
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_IMAGE_SIZE as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() > MAX_IMAGE_SIZE || image_ext_by_magic(&bytes).is_none() {
        return None;
    }
    Some(bytes)
}

fn source_image_ext(path: &Path, bytes: &[u8]) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .and_then(sanitize_image_ext)
        .or_else(|| image_ext_by_magic(bytes).map(|e| e.to_string()))
        .unwrap_or_else(|| "img".to_string())
}

fn cache_image_from_path(core: &Core, path: &Path) -> Result<Option<String>, ImageCacheError> {
    let Some(bytes) = read_cacheable_image(path) else {
        return Ok(None);
    };
    let ext = source_image_ext(path, &bytes);
    Ok(Some(save_image_bytes(core, &bytes, &ext)?))
}

pub(crate) fn normalize_input_image(
    core: &Core,
    image: &mut String,
) -> Result<(), NotificationError> {
    if image.is_empty() || is_bare_filename(image) {
        return Ok(());
    }
    let raw = image.clone();
    let path = Path::new(&raw);
    if !path.is_absolute() {
        return Ok(());
    }
    if path.parent() == Some(core.image_dir.as_path()) {
        if let Some(name) = path.file_name() {
            *image = name.to_string_lossy().into_owned();
        }
        return Ok(());
    }
    match cache_image_from_path(core, path) {
        Ok(Some(name)) => {
            *image = name;
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(ImageCacheError::KeyUnavailable(_)) => Ok(()),
        Err(ImageCacheError::Other(msg)) => Err(NotificationError::Persistence(msg)),
    }
}

static IMAGE_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn save_image_bytes(
    core: &Core,
    bytes: &[u8],
    ext: &str,
) -> Result<String, ImageCacheError> {
    let key = image_key(core)?;
    let ext = sanitize_image_ext(ext)
        .or_else(|| image_ext_by_magic(bytes).map(|e| e.to_string()))
        .unwrap_or_else(|| "img".to_string());
    let name = format!("{}.{}", hex::encode(hmac_sha256(&key, bytes)), ext);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&core.image_dir)
        .map_err(|e| ImageCacheError::Other(e.to_string()))?;
    repair_private_dir_mode(&core.image_dir);
    let final_path = core.image_dir.join(&name);
    if final_path.is_file() && is_encrypted_image_file(&final_path) {
        repair_private_file_mode(&final_path);
        return Ok(name);
    }
    let encrypted = encrypt_image(&key, &name, bytes).map_err(ImageCacheError::Other)?;
    write_atomic(&core.image_dir, &final_path, &encrypted).map_err(ImageCacheError::Other)?;
    let dir_file =
        std::fs::File::open(&core.image_dir).map_err(|e| ImageCacheError::Other(e.to_string()))?;
    dir_file
        .sync_all()
        .map_err(|e| ImageCacheError::Other(e.to_string()))?;
    Ok(name)
}

pub(crate) fn image_from_hints(
    core: &Core,
    hints: &HashMap<String, OwnedVariant>,
) -> Result<String, String> {
    for key in ["image-path", "image_path", "imagefile"] {
        if let Some(value) = hint_string(hints.get(key)).filter(|v| !v.is_empty()) {
            let value = value.strip_prefix("file://").unwrap_or(&value).to_string();
            let path = std::path::Path::new(&value);
            if path.is_absolute() {
                match cache_image_from_path(core, path) {
                    Ok(Some(name)) => return Ok(name),
                    Ok(None) => {}
                    Err(err) => {
                        eprintln!("[notifications] cache image hint {}: {err}", path.display())
                    }
                }
            }
        }
    }
    for key in ["image-data", "image_data", "icon-data", "icon_data"] {
        if let Some(variant) = hints.get(key) {
            let data = parse_image_data(variant)?;
            return match save_image_data(core, &data) {
                Ok(name) => Ok(name),
                Err(ImageCacheError::KeyUnavailable(msg)) => {
                    eprintln!("[notifications] image data not cached: {msg}");
                    Ok(String::new())
                }
                Err(ImageCacheError::Other(msg)) => Err(msg),
            };
        }
    }
    Ok(String::new())
}

pub(crate) fn save_image_data(core: &Core, data: &ImageData) -> Result<String, ImageCacheError> {
    if data.width < 1
        || data.height < 1
        || data.width > 4096
        || data.height > 4096
        || data.bits_per_sample != 8
        || (data.channels != 3 && data.channels != 4)
    {
        return Err(ImageCacheError::Other(
            "invalid notification image dimensions or format".to_string(),
        ));
    }
    let row_bytes = data.width as i64 * data.channels as i64;
    if (data.row_stride as i64) < row_bytes
        || (data.row_stride as i64) * (data.height as i64) > MAX_IMAGE_SIZE as i64
        || (data.data.len() as i64) < (data.row_stride as i64) * (data.height as i64)
    {
        return Err(ImageCacheError::Other(
            "notification image data exceeds valid bounds".to_string(),
        ));
    }
    let mut rgba: Vec<u8> = Vec::with_capacity((data.width * data.height * 4) as usize);
    for y in 0..data.height as usize {
        let row_start = y * data.row_stride as usize;
        let row = &data.data[row_start..row_start + row_bytes as usize];
        for x in 0..data.width as usize {
            let offset = x * data.channels as usize;
            let alpha = if data.channels == 4 && data.has_alpha {
                row[offset + 3]
            } else {
                255
            };
            rgba.extend_from_slice(&[row[offset], row[offset + 1], row[offset + 2], alpha]);
        }
    }
    let mut encoded: Vec<u8> = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut encoded, data.width as u32, data.height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| ImageCacheError::Other(e.to_string()))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| ImageCacheError::Other(e.to_string()))?;
    }
    if encoded.len() > MAX_IMAGE_SIZE {
        return Err(ImageCacheError::Other(
            "encoded notification image is too large".to_string(),
        ));
    }
    save_image_bytes(core, &encoded, "png")
}

pub(crate) fn referenced_image_names(state: &crate::State, image_dir: &Path) -> HashSet<String> {
    let mut referenced = HashSet::new();
    for notification in state.active.values().chain(state.history.iter()) {
        let image = &notification.image;
        if image.is_empty() {
            continue;
        }
        if is_bare_filename(image) {
            referenced.insert(image.clone());
            continue;
        }
        let path = Path::new(image);
        if path.is_absolute() && path.parent() == Some(image_dir) {
            if let Some(name) = path.file_name() {
                referenced.insert(name.to_string_lossy().into_owned());
            }
        }
    }
    referenced
}

pub(crate) fn prune_image_dir(dir: &Path, referenced: &HashSet<String>, now: SystemTime) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let mut candidates: Vec<(SystemTime, std::path::PathBuf)> = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !metadata.file_type().is_file() {
            continue;
        }
        if metadata.uid() == current_euid() && metadata.mode() & 0o077 != 0 {
            match std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o600)) {
                Ok(()) => eprintln!(
                    "[notifications] repaired permissions on {} to 0600",
                    entry.path().display()
                ),
                Err(err) => eprintln!(
                    "[notifications] could not repair permissions on {}: {err}",
                    entry.path().display()
                ),
            }
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_temp = name.starts_with(".tmp-");
        if referenced.contains(&name) && !is_temp {
            continue;
        }
        let modified = metadata.modified().unwrap_or(UNIX_EPOCH);
        candidates.push((modified, entry.path()));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let excess = candidates.len().saturating_sub(MAX_IMAGE_FILES);
    for (index, (modified, path)) in candidates.iter().enumerate() {
        let past_grace = now
            .duration_since(*modified)
            .map(|age| age > IMAGE_GC_GRACE)
            .unwrap_or(false);
        if index < excess || past_grace {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub(crate) fn gc_unreferenced_images(core: &Core) {
    gc_unreferenced_images_at(core, SystemTime::now());
}

pub(crate) fn gc_unreferenced_images_at(core: &Core, now: SystemTime) {
    if writes_blocked(core) {
        return;
    }
    let referenced = {
        let state = core.state.lock().unwrap();
        referenced_image_names(&state, &core.image_dir)
    };
    prune_image_dir(&core.image_dir, &referenced, now);
    prune_serve_dir(core, &referenced);
}

pub(crate) fn schedule_timer_arc(core: &Arc<Core>, id: u32, duration: Duration) {
    let (generation, deadline) = {
        let mut state = core.state.lock().unwrap();
        if state.closed || !state.active.contains_key(&id) {
            return;
        }
        let generation = state.generations.get(&id).copied().unwrap_or(0) + 1;
        state.generations.insert(id, generation);
        let deadline = Instant::now() + duration;
        state.deadlines.insert(id, deadline);
        (generation, deadline)
    };
    core.scheduler.ensure_started(core);
    core.scheduler.push(deadline, id as u64, generation);
    let valid = {
        let state = core.state.lock().unwrap();
        state.active.contains_key(&id)
            && state.generations.get(&id).copied() == Some(generation)
            && state.deadlines.get(&id) == Some(&deadline)
    };
    if !valid {
        core.scheduler.remove(deadline, id as u64, generation);
        let mut state = core.state.lock().unwrap();
        if state.deadlines.get(&id) == Some(&deadline) {
            state.deadlines.remove(&id);
        }
    }
}

struct SchedulerInner {
    heap: BinaryHeap<Reverse<(Instant, u64, u64)>>,
    shutdown: bool,
}

pub(crate) struct SchedulerShared {
    inner: Mutex<SchedulerInner>,
    condvar: Condvar,
}

pub(crate) struct Scheduler {
    shared: Arc<SchedulerShared>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Scheduler {
    pub(crate) fn new() -> Self {
        Self {
            shared: Arc::new(SchedulerShared {
                inner: Mutex::new(SchedulerInner {
                    heap: BinaryHeap::new(),
                    shutdown: false,
                }),
                condvar: Condvar::new(),
            }),
            handle: Mutex::new(None),
        }
    }

    fn signal_shutdown(&self) {
        {
            let mut inner = self.shared.inner.lock().unwrap();
            inner.shutdown = true;
            inner.heap.clear();
        }
        self.shared.condvar.notify_all();
    }

    pub(crate) fn shutdown(&self) {
        self.signal_shutdown();
        let handle = self.handle.lock().unwrap().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    fn ensure_started(&self, core: &Arc<Core>) {
        let mut slot = self.handle.lock().unwrap();
        if slot.is_some() {
            return;
        }
        if self.shared.inner.lock().unwrap().shutdown {
            return;
        }
        let shared = self.shared.clone();
        let weak = Arc::downgrade(core);
        let thread = std::thread::spawn(move || scheduler_loop(shared, weak));
        *slot = Some(thread);
    }

    fn push(&self, deadline: Instant, id: u64, generation: u64) {
        {
            let mut inner = self.shared.inner.lock().unwrap();
            if inner.shutdown {
                return;
            }
            inner.heap.push(Reverse((deadline, id, generation)));
        }
        self.shared.condvar.notify_one();
    }

    fn remove(&self, deadline: Instant, id: u64, generation: u64) {
        {
            let mut inner = self.shared.inner.lock().unwrap();
            if inner.shutdown {
                return;
            }
            let target = (deadline, id, generation);
            inner.heap = inner
                .heap
                .drain()
                .filter(|Reverse(entry)| *entry != target)
                .collect();
        }
        self.shared.condvar.notify_one();
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.signal_shutdown();
    }
}

fn scheduler_loop(shared: Arc<SchedulerShared>, core: Weak<Core>) {
    loop {
        let due = {
            let mut inner = shared.inner.lock().unwrap();
            if inner.shutdown {
                return;
            }
            let Some(&Reverse((deadline, ..))) = inner.heap.peek() else {
                let _guard = shared.condvar.wait(inner).unwrap();
                continue;
            };
            let now = Instant::now();
            if deadline > now {
                let (_guard, _) = shared.condvar.wait_timeout(inner, deadline - now).unwrap();
                continue;
            }
            inner.heap.pop().unwrap().0
        };
        let (deadline, id, generation) = due;
        let Some(core) = core.upgrade() else {
            return;
        };
        if let Err(err) = expire_notification(&core, id as u32, generation, deadline) {
            eprintln!("[notifications] persist expiry: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_accepts_go_null_history() {
        let persisted: Persisted = serde_json::from_str(r#"{"history":null,"dnd":true}"#).unwrap();
        assert!(persisted.history.is_empty());
        assert!(persisted.dnd);
    }

    struct FixedKeyProvider;

    impl crate::HistoryKeyProvider for FixedKeyProvider {
        fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
            Ok(vec![7u8; 32])
        }
    }

    fn test_service() -> (crate::Service, std::path::PathBuf) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "axctl-notifications-store-test-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let service = crate::Service::with_paths_and_key_provider_and_serve_dir(
            dir.join("notifications.json"),
            dir.join("images"),
            dir.join("serve-images"),
            std::sync::Arc::new(FixedKeyProvider),
        )
        .unwrap();
        (service, dir)
    }

    fn str_variant(value: &str) -> OwnedVariant {
        OwnedVariant::try_from(Variant::new(value)).unwrap()
    }

    #[test]
    fn image_magic_table() {
        assert_eq!(image_ext_by_magic(b"\x89PNG\r\n\x1a\nx"), Some("png"));
        assert_eq!(image_ext_by_magic(b"\xff\xd8\xff\xe0x"), Some("jpg"));
        assert_eq!(image_ext_by_magic(b"GIF87ax"), Some("gif"));
        assert_eq!(image_ext_by_magic(b"GIF89ax"), Some("gif"));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBPVP8 ");
        assert_eq!(image_ext_by_magic(&webp), Some("webp"));
        assert_eq!(image_ext_by_magic(b"BMxxxx"), Some("bmp"));
        assert_eq!(image_ext_by_magic(&[0, 0, 1, 0, 0]), Some("ico"));
        assert_eq!(image_ext_by_magic(b"II*\x00x"), Some("tiff"));
        assert_eq!(image_ext_by_magic(b"MM\x00*x"), Some("tiff"));
        let mut avif = vec![0u8, 0, 0, 24];
        avif.extend_from_slice(b"ftypavif");
        assert_eq!(image_ext_by_magic(&avif), Some("avif"));
        let mut avis = vec![0u8, 0, 0, 24];
        avis.extend_from_slice(b"ftypavis");
        assert_eq!(image_ext_by_magic(&avis), Some("avif"));
        assert_eq!(
            image_ext_by_magic(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
            Some("svg")
        );
        assert_eq!(
            image_ext_by_magic(b"\xef\xbb\xbf \n<SVG viewBox=\"0 0 1 1\"/>"),
            Some("svg")
        );
        assert_eq!(
            image_ext_by_magic(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><svg/>"),
            Some("svg")
        );
        assert_eq!(image_ext_by_magic(b"not an image"), None);
        assert_eq!(image_ext_by_magic(b"<sv"), None);
        assert_eq!(image_ext_by_magic(b"\x89PNG"), None);
        assert_eq!(image_ext_by_magic(b""), None);
        let mut far_svg = vec![b' '; 1100];
        far_svg.extend_from_slice(b"<svg/>");
        assert_eq!(image_ext_by_magic(&far_svg), None);
        let mut bad_ftyp = vec![0u8, 0, 0, 24];
        bad_ftyp.extend_from_slice(b"ftypheic");
        assert_eq!(image_ext_by_magic(&bad_ftyp), None);
    }

    #[test]
    fn save_image_bytes_is_idempotent_and_atomic() {
        let (service, dir) = test_service();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\npayload";
        let name = save_image_bytes(&service.core, bytes, "PNG").unwrap();
        assert!(name.ends_with(".png"), "{name}");
        assert!(!name.contains('/'), "{name}");
        let path = dir.join("images").join(&name);
        let stored = std::fs::read(&path).unwrap();
        assert!(stored.starts_with(b"AXI1"), "{stored:?}");
        assert_ne!(stored, bytes);
        assert!(!stored.windows(b"payload".len()).any(|w| w == b"payload"));
        assert_ne!(
            name,
            format!("{}.png", hex::encode(sha2::Sha256::digest(bytes)))
        );
        assert_eq!(save_image_bytes(&service.core, bytes, "png").unwrap(), name);
        assert_eq!(
            save_image_bytes(&service.core, bytes, "../evil").unwrap(),
            name
        );
        let fallback = save_image_bytes(&service.core, b"hello", "bin!").unwrap();
        assert!(fallback.ends_with(".img"), "{fallback}");
        let entries: Vec<String> = std::fs::read_dir(dir.join("images"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries.iter().all(|entry| !entry.starts_with(".tmp-")),
            "{entries:?}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(dir.join("images"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let serve = dir.join("serve-images").join(&name);
        for _ in 0..2 {
            let mut probe = Notification {
                image: name.clone(),
                ..Default::default()
            };
            resolve_image_for_serve(&service.core, &mut probe);
            assert_eq!(probe.image, serve.to_string_lossy());
            assert_eq!(std::fs::read(&serve).unwrap(), bytes);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_path_hint_is_cached_by_filename() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: &[u8] = b"\x89PNG\r\n\x1a\npayload";
        let source = dir.join("source.png");
        std::fs::write(&source, bytes).unwrap();
        let hints = HashMap::from([(
            "image-path".to_string(),
            str_variant(&format!("file://{}", source.display())),
        )]);
        let name = image_from_hints(&service.core, &hints).unwrap();
        assert!(!name.contains('/'), "{name}");
        assert!(!name.contains('\\'), "{name}");
        assert!(name.ends_with(".png"), "{name}");
        let cached = dir.join("images").join(&name);
        assert!(std::fs::read(&cached).unwrap().starts_with(b"AXI1"));
        std::fs::remove_file(&source).unwrap();
        let mut probe = Notification {
            image: name.clone(),
            ..Default::default()
        };
        resolve_image_for_serve(&service.core, &mut probe);
        let serve = dir.join("serve-images").join(&name);
        assert_eq!(probe.image, serve.to_string_lossy());
        assert_eq!(std::fs::read(&serve).unwrap(), bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_image_path_hint_is_tolerated_as_empty() {
        let (service, dir) = test_service();
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("notes.txt");
        std::fs::write(&source, b"not an image").unwrap();
        let hints = HashMap::from([(
            "image-path".to_string(),
            str_variant(&source.to_string_lossy()),
        )]);
        let image = image_from_hints(&service.core, &hints).unwrap();
        assert_eq!(image, "");
        service
            .notify_internal(Notification {
                app_name: "test".into(),
                summary: "no image".into(),
                image,
                ..Default::default()
            })
            .unwrap();
        assert!(service.active()[0].image.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_data_hint_without_key_is_tolerated_as_empty() {
        struct FailingKeyProvider;
        impl crate::HistoryKeyProvider for FailingKeyProvider {
            fn history_key(&self, _allow_create: bool) -> Result<Vec<u8>, String> {
                Err("desktop keyring locked".to_string())
            }
        }
        let (_seed, dir) = test_service();
        drop(_seed);
        let _ = std::fs::remove_dir_all(&dir);
        let service = crate::Service::with_paths_and_key_provider_and_serve_dir(
            dir.join("notifications.json"),
            dir.join("images"),
            dir.join("serve-images"),
            std::sync::Arc::new(FailingKeyProvider),
        )
        .unwrap();
        assert!(matches!(
            save_image_bytes(&service.core, b"\x89PNG\r\n\x1a\npayload", "png"),
            Err(ImageCacheError::KeyUnavailable(_))
        ));
        let image_data = OwnedVariant::try_from(Variant::new(zbus::Structure::from((
            1i32,
            1i32,
            3i32,
            false,
            8i32,
            3i32,
            vec![255u8, 0, 0],
        ))))
        .unwrap();
        let hints = HashMap::from([("image-data".to_string(), image_data)]);
        assert_eq!(image_from_hints(&service.core, &hints).unwrap(), "");
        service
            .notify_internal(Notification {
                app_name: "test".into(),
                summary: "no image".into(),
                ..Default::default()
            })
            .unwrap();
        assert!(service.active()[0].image.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_caps_unreferenced_and_never_deletes_referenced() {
        let (_service, dir) = test_service();
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("referenced.png"), b"ref").unwrap();
        for i in 0..513 {
            std::fs::write(images.join(format!("old-{i:03}.png")), b"x").unwrap();
        }
        let referenced = HashSet::from(["referenced.png".to_string()]);
        let now = SystemTime::now();
        let unreferenced_count = |dir: &std::path::Path| {
            std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|entry| entry.ok())
                .filter(|entry| entry.file_name().to_string_lossy() != "referenced.png")
                .count()
        };
        prune_image_dir(&images, &referenced, now);
        assert!(images.join("referenced.png").exists());
        assert_eq!(unreferenced_count(&images), MAX_IMAGE_FILES);
        prune_image_dir(&images, &referenced, now + Duration::from_secs(3600));
        assert!(images.join("referenced.png").exists());
        assert_eq!(unreferenced_count(&images), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_respects_grace_for_fresh_unreferenced() {
        let (_service, dir) = test_service();
        let images = dir.join("images");
        std::fs::create_dir_all(&images).unwrap();
        let fresh = images.join("fresh.png");
        std::fs::write(&fresh, b"x").unwrap();
        let now = SystemTime::now();
        prune_image_dir(&images, &HashSet::new(), now);
        assert!(fresh.exists());
        prune_image_dir(&images, &HashSet::new(), now + Duration::from_secs(3600));
        assert!(!fresh.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persisted_accepts_empty_and_missing_history() {
        let persisted: Persisted = serde_json::from_str(r#"{"history":[],"dnd":false}"#).unwrap();
        assert!(persisted.history.is_empty());
        let persisted: Persisted = serde_json::from_str(r#"{"dnd":false}"#).unwrap();
        assert!(persisted.history.is_empty());
    }
}
