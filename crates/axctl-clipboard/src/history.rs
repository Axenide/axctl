//! Encrypted clipboard history ported from Go `pkg/clipboard/history.go`.
//! Entries are AES-256-GCM sealed with a keyring-provided key; on-disk
//! layout (`index`, `item-<hex id>`) is byte-compatible with Go.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::keyring::KeyError;

const HISTORY_INDEX: &str = "index";
const MAX_ENTRIES: usize = 100;
const MAX_HISTORY: usize = 128 << 20;
const MAX_ITEM: usize = 16 << 20;
const MAX_FORMATS: usize = 16;
const MAX_MIME: usize = 1024;
const MAX_INDEX: usize = 12 << 20;
const ERR_NOT_EXIST: &str = "file does not exist";
const ERR_INVALID: &str = "invalid argument";

/// Supplies the 32-byte history key; `allow_create` permits creating the
/// key when missing. Mirrors Go's `KeyProvider` seam.
pub type KeyProvider = Arc<dyn Fn(bool) -> Result<Vec<u8>, KeyError> + Send + Sync>;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub date: String,
    pub formats: Vec<Format>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Format {
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub size: i64,
    pub checksum: String,
}

#[derive(Clone, Copy, PartialEq)]
struct FileTag {
    dev: u64,
    ino: u64,
    mtime_nsec: i128,
    size: u64,
}

pub struct History {
    mu: Mutex<HistoryInner>,
    dir_path: PathBuf,
    dir_file: File,
    key: KeyProvider,
}

struct HistoryInner {
    seen: bool,
    index_tag: Option<FileTag>,
    key_tag: Option<[u8; 32]>,
    entries: Vec<Entry>,
}

impl History {
    pub fn open(dir: &Path, key: KeyProvider) -> Result<Self, String> {
        let existed = dir.exists();
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("open clipboard history: {}", io_err_text(&e)))?;
        if !existed {
            let _ =
                std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700));
        }
        let dir_file = OpenOptions::new()
            .read(true)
            .open(dir)
            .map_err(|e| format!("open clipboard history: {}", io_err_text(&e)))?;
        let meta = std::fs::metadata(dir)
            .map_err(|e| format!("open clipboard history: {}", io_err_text(&e)))?;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(
                "open clipboard history: clipboard history directory is not private".to_string(),
            );
        }
        // Exclusive non-blocking flock on the directory, like Go.
        let rc =
            unsafe { libc::flock(dir_file.as_fd().as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(format!(
                "open clipboard history: {}",
                crate::go_io_error_text(&std::io::Error::last_os_error())
            ));
        }
        Ok(Self {
            mu: Mutex::new(HistoryInner {
                seen: false,
                index_tag: None,
                key_tag: None,
                entries: Vec::new(),
            }),
            dir_path: dir.to_path_buf(),
            dir_file,
            key,
        })
    }

    pub fn close(&self) -> Result<(), String> {
        let mut inner = self.mu.lock().unwrap();
        inner.entries = Vec::new();
        inner.index_tag = None;
        inner.key_tag = None;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Entry>, String> {
        let (inner, _) = self.lock_and_unlock(false)?;
        Ok(inner.entries.clone())
    }

    pub fn read(&self, id: &str) -> Result<HashMap<String, Vec<u8>>, String> {
        let (inner, unlocked) = self.lock_and_unlock(false)?;
        let aead = match unlocked {
            Some(aead) => aead,
            None => Aes256Gcm::new((&[0u8; 32]).into()),
        };
        if !valid_hex(id, 16) {
            return Err("invalid clipboard history ID".to_string());
        }
        let Some(entry) = inner.entries.iter().find(|e| e.id == id).cloned() else {
            return Err(format!("clipboard history entry {id}: {ERR_NOT_EXIST}"));
        };
        let size = item_size(&entry);
        let mut data = self.read_encrypted(&aead, &payload_name(id), size)?;
        if data.len() != size {
            return Err("invalid clipboard history payload size".to_string());
        }
        let mut out = HashMap::new();
        for format in &entry.formats {
            let n = format.size as usize;
            let body: Vec<u8> = data.drain(..n).collect();
            if checksum(&body) != format.checksum {
                return Err("clipboard history payload checksum mismatch".to_string());
            }
            out.insert(format.mime_type.clone(), body);
        }
        Ok(out)
    }

    pub fn add(&self, formats: &HashMap<String, Vec<u8>>, date: SystemTime) -> Result<(), String> {
        let (entry, data) = prepare_add(formats, date)?;
        let (mut inner, unlocked) = self.lock_and_unlock(true)?;
        let aead = match unlocked {
            Some(aead) => aead,
            None => Aes256Gcm::new((&[0u8; 32]).into()),
        };
        add_inner(self, &mut inner, &aead, entry, data)
    }

    pub fn clear(&self) -> Result<(), String> {
        let (mut inner, aead) = self.lock_and_unlock(false)?;
        if inner.entries.is_empty() {
            return Ok(());
        }
        let aead = aead.unwrap_or_else(|| Aes256Gcm::new((&[0u8; 32]).into()));
        let removed = inner.entries.clone();
        self.commit_index(&mut inner, &aead, Vec::new())?;
        self.remove_payloads(&removed)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let (mut inner, aead) = self.lock_and_unlock(false)?;
        let i = entry_index(&inner, id)?;
        let aead = aead.unwrap_or_else(|| Aes256Gcm::new((&[0u8; 32]).into()));
        let removed = vec![inner.entries[i].clone()];
        let mut next = inner.entries.clone();
        next.remove(i);
        self.commit_index(&mut inner, &aead, next)?;
        self.remove_payloads(&removed)
    }

    pub fn move_entry(&self, id: &str, position: i64) -> Result<(), String> {
        let (mut inner, aead) = self.lock_and_unlock(false)?;
        let i = entry_index(&inner, id)?;
        if position < 1 || position > inner.entries.len() as i64 {
            return Err(format!(
                "clipboard history position out of range: {ERR_INVALID}"
            ));
        }
        let target = (position - 1) as usize;
        if i == target {
            return Ok(());
        }
        let aead = aead.unwrap_or_else(|| Aes256Gcm::new((&[0u8; 32]).into()));
        let mut next = inner.entries.clone();
        let entry = next.remove(i);
        next.insert(target, entry);
        self.commit_index(&mut inner, &aead, next)?;
        Ok(())
    }

    /// Resolves the key via the provider without holding `mu` (the
    /// keyring call can take seconds), then locks `mu` and refreshes
    /// the in-memory index. Retries once if a concurrent operation
    /// flipped `seen` while the key was being resolved, so the
    /// allow-create basis matches the locked state.
    fn lock_and_unlock(
        &self,
        create: bool,
    ) -> Result<(MutexGuard<'_, HistoryInner>, Option<Aes256Gcm>), String> {
        loop {
            let cached_seen = self.mu.lock().unwrap().seen;
            let file_seen = std::fs::symlink_metadata(self.dir_path.join(HISTORY_INDEX)).is_ok();
            let allow_create = create && !cached_seen && !file_seen;
            let key_result = (self.key)(allow_create);
            let mut inner = self.mu.lock().unwrap();
            if inner.seen != cached_seen {
                continue;
            }
            let aead = self.unlock(&mut inner, create, key_result)?;
            return Ok((inner, aead));
        }
    }

    /// Mirrors Go `unlock`: refreshes the in-memory index when the file
    /// or key changed. Returns Ok(None) in the Go `(nil, nil)` case
    /// (no index yet and no key and creation not allowed); callers then
    /// only touch the (empty) entry list.
    fn unlock(
        &self,
        inner: &mut HistoryInner,
        create: bool,
        key_result: Result<Vec<u8>, KeyError>,
    ) -> Result<Option<Aes256Gcm>, String> {
        match self.unlock_inner(inner, create, key_result) {
            Ok(v) => Ok(v),
            Err(e) => {
                clear_index(inner);
                Err(e)
            }
        }
    }

    fn unlock_inner(
        &self,
        inner: &mut HistoryInner,
        create: bool,
        key_result: Result<Vec<u8>, KeyError>,
    ) -> Result<Option<Aes256Gcm>, String> {
        let index_path = self.dir_path.join(HISTORY_INDEX);
        let stat = std::fs::symlink_metadata(&index_path);
        let mut info: Option<FileTag> = None;
        match &stat {
            Ok(meta) => {
                inner.seen = true;
                info = Some(tag_of(meta));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !inner.seen => {}
            Err(e) => return Err(format!("stat clipboard history index: {}", io_err_text(e))),
        }

        let key = match key_result {
            Ok(key) => key,
            Err(KeyError::NotFound) if !inner.seen && !create => {
                clear_index(inner);
                return Ok(None);
            }
            Err(e) => return Err(format!("unlock clipboard history: {e}")),
        };
        if key.len() != 32 {
            return Err("invalid clipboard history key size".to_string());
        }
        let aead = Aes256Gcm::new((&key[..]).into());
        let key_tag: [u8; 32] = Sha256::digest(&key).into();

        match info {
            None => clear_index(inner),
            Some(tag) => {
                let meta = std::fs::symlink_metadata(&index_path)
                    .map_err(|e| format!("stat clipboard history index: {}", io_err_text(&e)))?;
                if !private_file(&meta) {
                    return Err("clipboard history index is not a private regular file".to_string());
                }
                let stale = inner.index_tag != Some(tag) || inner.key_tag != Some(key_tag);
                if stale {
                    let data = self.read_encrypted(&aead, HISTORY_INDEX, MAX_INDEX)?;
                    let entries: Vec<Entry> = serde_json::from_slice(&data)
                        .map_err(|e| format!("decode clipboard history index: {e}"))?;
                    if !valid_entries(&entries) {
                        return Err("invalid clipboard history index".to_string());
                    }
                    inner.entries = entries;
                    inner.index_tag = Some(tag);
                    self.remove_orphans(&inner.entries);
                }
            }
        }
        inner.key_tag = Some(key_tag);
        Ok(Some(aead))
    }

    fn commit_index(
        &self,
        inner: &mut HistoryInner,
        aead: &Aes256Gcm,
        entries: Vec<Entry>,
    ) -> Result<bool, String> {
        let index_data = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
        if index_data.len() > MAX_INDEX {
            return Err("clipboard history index is too large".to_string());
        }
        self.write_encrypted(aead, HISTORY_INDEX, &index_data)?;
        inner.seen = true;
        if let Err(e) = self.dir_file.sync_all() {
            clear_index(inner);
            return Err(format!(
                "sync clipboard history index directory: {}",
                io_err_text(&e)
            ));
        }
        inner.entries = entries;
        inner.index_tag = std::fs::symlink_metadata(self.dir_path.join(HISTORY_INDEX))
            .ok()
            .map(|m| tag_of(&m));
        Ok(true)
    }

    fn remove_payloads(&self, entries: &[Entry]) -> Result<(), String> {
        let mut cleanup: Option<String> = None;
        let mut removed = false;
        for entry in entries {
            match std::fs::remove_file(self.dir_path.join(payload_name(&entry.id))) {
                Ok(()) => removed = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    let text = format!("{}: {}", payload_name(&entry.id), io_err_text(&e));
                    cleanup = Some(match cleanup {
                        None => text,
                        Some(prev) => format!("{prev}\n{text}"),
                    });
                }
            }
        }
        if removed {
            if let Err(e) = self.dir_file.sync_all() {
                let text = io_err_text(&e);
                cleanup = Some(match cleanup {
                    None => text,
                    Some(prev) => format!("{prev}\n{text}"),
                });
            }
        }
        match cleanup {
            Some(text) => Err(format!(
                "clipboard history index updated but payload cleanup failed: {text}"
            )),
            None => Ok(()),
        }
    }

    fn remove_orphans(&self, entries: &[Entry]) {
        let Ok(rd) = std::fs::read_dir(&self.dir_path) else {
            return;
        };
        if self.dir_file.sync_all().is_err() {
            return;
        }
        let live: HashSet<String> = entries.iter().map(|e| payload_name(&e.id)).collect();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_payload = name
                .strip_prefix("item-")
                .is_some_and(|id| valid_hex(id, 16));
            let is_tmp = name
                .strip_prefix(".tmp-")
                .is_some_and(|id| valid_hex(id, 16));
            if (is_payload && !live.contains(&name)) || is_tmp {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn read_encrypted(
        &self,
        aead: &Aes256Gcm,
        name: &str,
        limit: usize,
    ) -> Result<Vec<u8>, String> {
        let path = self.dir_path.join(name);
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("stat clipboard history file: {}", io_err_text(&e)))?;
        if !private_file(&meta) {
            return Err("clipboard history file is not a private regular file".to_string());
        }
        let max = limit + aead_tag_len();
        if meta.len() > max as u64 {
            return Err("clipboard history ciphertext is too large".to_string());
        }
        let mut data = Vec::new();
        {
            use std::io::Read;
            let mut f = File::open(&path)
                .map_err(|e| format!("open clipboard history file: {}", io_err_text(&e)))?;
            f.by_ref()
                .take(max as u64 + 1)
                .read_to_end(&mut data)
                .map_err(|e| io_err_text(&e))?;
        }
        if data.len() > max {
            return Err("clipboard history ciphertext is too large".to_string());
        }
        decrypt(aead, name, &data)
            .map_err(|e| format!("authenticate clipboard history {name}: {e}"))
    }

    fn write_encrypted(&self, aead: &Aes256Gcm, name: &str, data: &[u8]) -> Result<(), String> {
        let id = crate::random_bytes::<16>()?;
        let tmp = format!(".tmp-{}", hex::encode(&id));
        let tmp_path = self.dir_path.join(&tmp);
        let result = (|| -> Result<(), String> {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)
                .map_err(|e| io_err_text(&e))?;
            use std::io::Write;
            let sealed = encrypt(aead, name, data)?;
            f.write_all(&sealed).map_err(|e| io_err_text(&e))?;
            f.sync_all().map_err(|e| io_err_text(&e))?;
            drop(f);
            std::fs::rename(&tmp_path, self.dir_path.join(name)).map_err(|e| io_err_text(&e))?;
            Ok(())
        })();
        let _ = std::fs::remove_file(&tmp_path);
        result
    }
}

fn prepare_add(
    formats: &HashMap<String, Vec<u8>>,
    date: SystemTime,
) -> Result<(Entry, Vec<u8>), String> {
    if formats.is_empty() || formats.len() > MAX_FORMATS {
        return Err("invalid number of clipboard representations".to_string());
    }
    let mut entry_formats: Vec<Format> = Vec::new();
    let mut size: usize = 0;
    for (mime, data) in formats {
        if !valid_mime(mime) || data.len() > MAX_ITEM - size {
            return Err("invalid or oversized clipboard representation".to_string());
        }
        size += data.len();
        entry_formats.push(Format {
            mime_type: mime.clone(),
            size: data.len() as i64,
            checksum: checksum(data),
        });
    }
    entry_formats.sort_by(|a, b| a.mime_type.cmp(&b.mime_type));
    let id = crate::random_bytes::<16>()?;
    let entry = Entry {
        id: hex::encode(&id),
        date: format_rfc3339(date),
        formats: entry_formats,
    };
    let mut data: Vec<u8> = Vec::with_capacity(size);
    for format in &entry.formats {
        data.extend_from_slice(&formats[&format.mime_type]);
    }
    Ok((entry, data))
}

fn add_inner(
    history: &History,
    inner: &mut HistoryInner,
    aead: &Aes256Gcm,
    entry: Entry,
    data: Vec<u8>,
) -> Result<(), String> {
    let mut next: Vec<Entry> = vec![entry.clone()];
    next.extend(inner.entries.iter().cloned());
    let retained = retained_entries(&next);

    let name = payload_name(&entry.id);
    history.write_encrypted(aead, &name, &data)?;
    if let Err(e) = history.dir_file.sync_all() {
        let _ = std::fs::remove_file(history.dir_path.join(&name));
        return Err(io_err_text(&e));
    }
    let published_entries: Vec<Entry> = next[..retained].to_vec();
    match history.commit_index(inner, aead, published_entries) {
        Ok(_) => {}
        Err(e) => {
            let _ = std::fs::remove_file(history.dir_path.join(&name));
            return Err(e);
        }
    }
    let dropped: Vec<Entry> = next.into_iter().skip(retained).collect();
    history.remove_payloads(&dropped)
}

fn clear_index(inner: &mut HistoryInner) {
    inner.entries = Vec::new();
    inner.index_tag = None;
    inner.key_tag = None;
}

fn entry_index(inner: &HistoryInner, id: &str) -> Result<usize, String> {
    if !valid_hex(id, 16) {
        return Err(format!("invalid clipboard history ID: {ERR_INVALID}"));
    }
    inner
        .entries
        .iter()
        .position(|e| e.id == id)
        .ok_or_else(|| format!("clipboard history entry {id}: {ERR_NOT_EXIST}"))
}

fn aead_tag_len() -> usize {
    16
}

fn encrypt(aead: &Aes256Gcm, name: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let nonce_bytes = crate::random_bytes::<12>()?;
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ct = aead
        .encrypt(
            nonce,
            Payload {
                msg: data,
                aad: history_aad(name).as_bytes(),
            },
        )
        .map_err(|e| e.to_string())?;
    let mut out = Vec::with_capacity(nonce_bytes.len() + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn decrypt(aead: &Aes256Gcm, name: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 12 + aead_tag_len() {
        return Err("ciphertext too short".to_string());
    }
    let (nonce, ct) = data.split_at(12);
    aead.decrypt(
        Nonce::from_slice(nonce),
        Payload {
            msg: ct,
            aad: history_aad(name).as_bytes(),
        },
    )
    .map_err(|e| e.to_string())
}

fn history_aad(name: &str) -> String {
    format!("axctl clipboard history v1:{name}")
}

fn checksum(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn payload_name(id: &str) -> String {
    format!("item-{id}")
}

fn valid_hex(value: &str, size: usize) -> bool {
    value.len() == size * 2
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_mime(mime: &str) -> bool {
    !mime.is_empty()
        && mime.len() <= MAX_MIME
        && std::str::from_utf8(mime.as_bytes()).is_ok()
        && !mime.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n')
}

fn private_file(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_file() && meta.permissions().mode() & 0o077 == 0
}

fn item_size(entry: &Entry) -> usize {
    entry.formats.iter().map(|f| f.size.max(0) as usize).sum()
}

fn retained_entries(entries: &[Entry]) -> usize {
    let mut total: usize = 0;
    for (i, entry) in entries.iter().enumerate() {
        total += item_size(entry);
        if i >= MAX_ENTRIES || total > MAX_HISTORY {
            return i;
        }
    }
    entries.len()
}

fn valid_entries(entries: &[Entry]) -> bool {
    if entries.len() > MAX_ENTRIES {
        return false;
    }
    let mut ids: HashSet<&str> = HashSet::new();
    for entry in entries {
        if !valid_hex(&entry.id, 16)
            || !ids.insert(entry.id.as_str())
            || entry.formats.is_empty()
            || entry.formats.len() > MAX_FORMATS
        {
            return false;
        }
        let mut total: i64 = 0;
        for (j, format) in entry.formats.iter().enumerate() {
            if !valid_mime(&format.mime_type)
                || !valid_hex(&format.checksum, 32)
                || format.size < 0
                || format.size > (MAX_ITEM as i64 - total)
            {
                return false;
            }
            if j > 0 && entry.formats[j - 1].mime_type.as_str() >= format.mime_type.as_str() {
                return false;
            }
            total += format.size;
        }
    }
    retained_entries(entries) == entries.len()
}

fn tag_of(meta: &std::fs::Metadata) -> FileTag {
    FileTag {
        dev: meta.dev(),
        ino: meta.ino(),
        mtime_nsec: meta.mtime() as i128 * 1_000_000_000 + meta.mtime_nsec() as i128,
        size: meta.size(),
    }
}

fn io_err_text(e: &std::io::Error) -> String {
    crate::go_io_error_text(e)
}

// Go's os.Root confines paths under the history dir; all names here are
// internal constants or hex-validated ids, so plain joins are confined.

/// Formats a SystemTime as Go's `time.Time` JSON (RFC3339Nano, UTC).
pub fn format_rfc3339(t: SystemTime) -> String {
    let dur = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let nanos = dur.subsec_nanos();
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let (hour, min, sec) = (tod / 3600, (tod % 3600) / 60, tod % 60);
    let (y, m, d) = civil_from_days(days);
    let base = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        y, m, d, hour, min, sec
    );
    if nanos == 0 {
        format!("{base}Z")
    } else {
        let mut frac = format!("{:09}", nanos);
        while frac.ends_with('0') {
            frac.pop();
        }
        format!("{base}.{frac}Z")
    }
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}
