use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::Digest;
use zbus::wire::{OwnedVariant, Variant};

use crate::{Core, Emit, Event, MAX_HISTORY, MAX_IMAGE_SIZE, Notification};

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn publish(core: &Core, event: Event) {
    let mut listeners = core.listeners.lock().unwrap();
    listeners.retain(|slot| slot.sender.try_send(event.clone()).is_ok());
}

pub(crate) fn insert(
    core: &Arc<Core>,
    replaces_id: u32,
    mut input: Notification,
    timeout: i32,
) -> Result<u32, String> {
    if input.app_name.is_empty() {
        input.app_name = "Unknown".to_string();
    }
    if input.time == 0 {
        input.time = now_millis();
    }
    {
        let mut state = core.state.lock().unwrap();
        if state.closed {
            return Err("notification service is closed".to_string());
        }
        let mut id = replaces_id;
        let replacing = state.active.get(&id).cloned();
        if id == 0 || replacing.is_none() {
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
            for entry in state.history.iter_mut() {
                if entry.id == old.id {
                    *entry = input.clone();
                }
            }
        } else {
            state.history.push(input.clone());
        }
        if state.history.len() > MAX_HISTORY {
            let excess = state.history.len() - MAX_HISTORY;
            state.history.drain(..excess);
        }
        let save_result = save_locked(core, &state);
        drop(state);
        if timeout > 0 {
            schedule_timer_arc(core, id, Duration::from_millis(timeout as u64));
        }
        if let Err(err) = &save_result {
            eprintln!("[notifications] persist history: {err}");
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
        Ok(id)
    }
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

pub(crate) fn close_notification(core: &Core, id: u32, reason: u32) {
    let (notification, save_result) = {
        let mut state = core.state.lock().unwrap();
        let Some(mut notification) = state.active.remove(&id) else {
            return;
        };
        state.timers_remove(id);
        notification.popup = false;
        for entry in state.history.iter_mut() {
            if entry.id == id {
                entry.popup = false;
                break;
            }
        }
        let result = save_locked(core, &state);
        (notification, result)
    };
    core.emit(Emit::NotificationClosed { id, reason });
    publish(
        core,
        Event {
            event_type: "closed".to_string(),
            notification,
            action_id: String::new(),
            reason,
        },
    );
    if let Err(err) = save_result {
        eprintln!("[notifications] persist close: {err}");
    }
}

pub(crate) fn notify_internal(core: &Arc<Core>, mut input: Notification) -> Result<u32, String> {
    if input.time == 0 {
        input.time = now_millis();
    }
    if input.timeout < 0 {
        input.timeout = 5000;
    }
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
    insert(core, replaces_id, input, timeout)
}

pub(crate) fn pause(core: &Core, id: u32) {
    let mut state = core.state.lock().unwrap();
    if let Some(deadline) = state.deadlines.remove(&id) {
        let next_gen = state.generations.get(&id).copied().unwrap_or(0) + 1;
        state.generations.insert(id, next_gen);
        let remaining = deadline.saturating_duration_since(Instant::now());
        state.remaining.insert(id, remaining);
    }
}

pub(crate) fn resume(core: &Arc<Core>, id: u32) {
    let remaining = {
        let mut state = core.state.lock().unwrap();
        if state.closed {
            return;
        }
        state.remaining.remove(&id)
    };
    let Some(remaining) = remaining else {
        return;
    };
    if remaining.is_zero() {
        close_notification(core, id, 1);
        return;
    }
    schedule_timer_arc(core, id, remaining);
}

pub(crate) fn delete(core: &Core, id: u32) {
    close_notification(core, id, 2);
    let save_result = {
        let mut state = core.state.lock().unwrap();
        state.history.retain(|n| n.id != id);
        save_locked(core, &state)
    };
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
    if let Err(err) = save_result {
        eprintln!("[notifications] persist delete: {err}");
    }
}

pub(crate) fn clear_history(core: &Core) -> Result<(), String> {
    let result = {
        let mut state = core.state.lock().unwrap();
        state.history = Vec::new();
        save_locked(core, &state)
    };
    publish(
        core,
        Event {
            event_type: "history-cleared".to_string(),
            ..Default::default()
        },
    );
    result
}

pub(crate) fn set_do_not_disturb(core: &Core, enabled: bool) {
    let result = {
        let mut state = core.state.lock().unwrap();
        state.dnd = enabled;
        save_locked(core, &state)
    };
    if let Err(err) = result {
        eprintln!("[notifications] persist do-not-disturb: {err}");
    }
    publish(
        core,
        Event {
            event_type: "dnd-changed".to_string(),
            ..Default::default()
        },
    );
}

#[derive(Serialize, Deserialize)]
struct Persisted {
    history: Vec<Notification>,
    dnd: bool,
}

pub(crate) fn load(core: &Core) -> Result<(), String> {
    let data = match std::fs::read(&core.state_path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.to_string()),
    };
    let persisted: Persisted =
        serde_json::from_slice(&data).map_err(|e| format!("parse notification history: {e}"))?;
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
    Ok(())
}

fn save_locked(core: &Core, state: &crate::State) -> Result<(), String> {
    let dir = core
        .state_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    let data = serde_json::to_string_pretty(&Persisted {
        history: state.history.clone(),
        dnd: state.dnd,
    })
    .map_err(|e| e.to_string())?;
    let tmp_path = dir.join(format!(".notifications-{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)
            .map_err(|e| e.to_string())?;
        file.write_all(data.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp_path, &core.state_path).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(&tmp_path);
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

pub(crate) fn image_from_hints(
    core: &Core,
    hints: &HashMap<String, OwnedVariant>,
) -> Result<String, String> {
    for key in ["image-path", "image_path", "imagefile"] {
        if let Some(value) = hint_string(hints.get(key)).filter(|v| !v.is_empty()) {
            let value = value.strip_prefix("file://").unwrap_or(&value).to_string();
            let path = std::path::Path::new(&value);
            if path.is_absolute() && path.is_file() {
                return Ok(value);
            }
        }
    }
    for key in ["image-data", "image_data", "icon-data", "icon_data"] {
        if let Some(variant) = hints.get(key) {
            let data = parse_image_data(variant)?;
            return save_image_data(core, &data);
        }
    }
    Ok(String::new())
}

pub(crate) fn save_image_data(core: &Core, data: &ImageData) -> Result<String, String> {
    if data.width < 1
        || data.height < 1
        || data.width > 4096
        || data.height > 4096
        || data.bits_per_sample != 8
        || (data.channels != 3 && data.channels != 4)
    {
        return Err("invalid notification image dimensions or format".to_string());
    }
    let row_bytes = data.width as i64 * data.channels as i64;
    if (data.row_stride as i64) < row_bytes
        || (data.row_stride as i64) * (data.height as i64) > MAX_IMAGE_SIZE as i64
        || (data.data.len() as i64) < (data.row_stride as i64) * (data.height as i64)
    {
        return Err("notification image data exceeds valid bounds".to_string());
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
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }
    if encoded.len() > MAX_IMAGE_SIZE {
        return Err("encoded notification image is too large".to_string());
    }
    let hash: [u8; 32] = sha2::Sha256::digest(&encoded).into();
    let name = format!("{}.png", hex::encode(hash));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&core.image_dir)
        .map_err(|e| e.to_string())?;
    let path = core.image_dir.join(&name);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| e.to_string())?;
    file.write_all(&encoded).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

pub(crate) fn schedule_timer_arc(core: &Arc<Core>, id: u32, duration: Duration) {
    let (generation, deadline) = {
        let mut state = core.state.lock().unwrap();
        let generation = state.generations.get(&id).copied().unwrap_or(0) + 1;
        state.generations.insert(id, generation);
        let deadline = Instant::now() + duration;
        state.deadlines.insert(id, deadline);
        (generation, deadline)
    };
    let core_clone = core.clone();
    std::thread::spawn(move || {
        std::thread::sleep(duration);
        let still_valid = {
            let state = core_clone.state.lock().unwrap();
            state.generations.get(&id).copied() == Some(generation)
                && state.deadlines.get(&id) == Some(&deadline)
                && !state.closed
        };
        if still_valid {
            close_notification(&core_clone, id, 1);
        }
    });
}
