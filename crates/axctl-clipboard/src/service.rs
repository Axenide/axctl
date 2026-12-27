//! Combined clipboard service ported from Go `pkg/server/clipboard.go`
//! service half: single-instance lockfile, Wayland selection manager,
//! encrypted history with a capture worker, and the shared bindings
//! the RPC handler (and later the screenshot service) read from.

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::SystemTime;

use crate::history::History;
use crate::manager::{Manager, is_sensitive_mime};

struct Capture {
    formats: HashMap<String, Vec<u8>>,
    date: SystemTime,
    epoch: u64,
}

struct ServiceInner {
    selection: Mutex<Option<Manager>>,
    history: Mutex<Option<Arc<History>>>,
    history_err: Mutex<Option<String>>,
    captures_tx: Mutex<Option<std::sync::mpsc::SyncSender<Capture>>>,
    epoch: AtomicU64,
    dropped: AtomicU64,
    history_mu: Mutex<()>,
    lock_file: Mutex<Option<File>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    stop: AtomicBool,
}

/// Clipboard service: selection manager plus optional encrypted
/// history fed by a capture worker thread.
pub struct ClipboardService {
    inner: Arc<ServiceInner>,
}

impl ClipboardService {
    pub fn start(with_history: bool) -> Result<Arc<Self>, String> {
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
        if runtime_dir.is_empty() {
            return Err("XDG_RUNTIME_DIR is required for the clipboard service".to_string());
        }
        let lock_path = PathBuf::from(&runtime_dir).join("axctl-clipboard.lock");
        let lock_file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .open(&lock_path)
            .map_err(|e| format!("open clipboard manager lock: {e}"))?;
        let rc =
            unsafe { libc::flock(lock_file.as_fd().as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(format!(
                "lock clipboard manager: {}",
                crate::go_io_error_text(&std::io::Error::last_os_error())
            ));
        }

        let service = Arc::new(Self {
            inner: Arc::new(ServiceInner {
                selection: Mutex::new(None),
                history: Mutex::new(None),
                history_err: Mutex::new(None),
                captures_tx: Mutex::new(None),
                epoch: AtomicU64::new(0),
                dropped: AtomicU64::new(0),
                history_mu: Mutex::new(()),
                lock_file: Mutex::new(Some(lock_file)),
                worker: Mutex::new(None),
                stop: AtomicBool::new(false),
            }),
        });

        if with_history {
            service.start_history();
        }

        let weak = Arc::downgrade(&service.inner);
        let selection = Manager::open(Arc::new(move |formats| {
            if let Some(inner) = weak.upgrade() {
                record_capture(&inner, formats);
            }
        }));
        match selection {
            Ok(manager) => {
                *service.inner.selection.lock().unwrap() = Some(manager);
                Ok(service)
            }
            Err(err) => {
                service.close();
                Err(err)
            }
        }
    }

    fn start_history(&self) {
        let dir = match history_dir() {
            Ok(dir) => dir,
            Err(e) => {
                *self.inner.history_err.lock().unwrap() = Some(e);
                return;
            }
        };
        let provider: crate::history::KeyProvider =
            Arc::new(|allow_create| crate::keyring::secret_key(allow_create));
        match History::open(&dir, provider) {
            Ok(history) => {
                *self.inner.history.lock().unwrap() = Some(Arc::new(history));
                let (tx, rx) = std::sync::mpsc::sync_channel::<Capture>(0);
                *self.inner.captures_tx.lock().unwrap() = Some(tx);
                let inner = self.inner.clone();
                let handle = std::thread::spawn(move || {
                    while let Ok(capture) = rx.recv() {
                        if inner.stop.load(Ordering::SeqCst) {
                            break;
                        }
                        archive_capture(&inner, capture);
                    }
                });
                *self.inner.worker.lock().unwrap() = Some(handle);
            }
            Err(e) => {
                *self.inner.history_err.lock().unwrap() = Some(e);
            }
        }
    }

    pub fn close(&self) {
        if let Some(manager) = self.inner.selection.lock().unwrap().take() {
            let _ = manager.close();
        }
        self.inner.stop.store(true, Ordering::SeqCst);
        let _tx = self.inner.captures_tx.lock().unwrap().take();
        if let Some(handle) = self.inner.worker.lock().unwrap().take() {
            let _ = handle.join();
        }
        if let Some(history) = self.inner.history.lock().unwrap().as_ref() {
            let _ = history.close();
        }
        let _ = self.inner.lock_file.lock().unwrap().take();
    }

    pub fn with_selection<R>(&self, f: impl FnOnce(&Manager) -> R) -> Option<R> {
        let guard = self.inner.selection.lock().unwrap();
        guard.as_ref().map(f)
    }

    pub fn selection_err(&self) -> Option<String> {
        self.with_selection(|m| m.err()).flatten()
    }

    pub fn selection_types(&self) -> Vec<String> {
        self.with_selection(|m| m.types()).unwrap_or_default()
    }

    pub fn has_history(&self) -> bool {
        self.inner.history.lock().unwrap().is_some()
    }

    fn history(&self) -> Option<Arc<History>> {
        self.inner.history.lock().unwrap().clone()
    }

    pub fn history_err(&self) -> Option<String> {
        self.inner.history_err.lock().unwrap().clone()
    }

    pub fn dropped(&self) -> u64 {
        self.inner.dropped.load(Ordering::SeqCst)
    }

    pub fn history_list(&self) -> Result<Vec<crate::history::Entry>, String> {
        match self.history() {
            Some(history) => history.list(),
            None => Err("clipboard history is disabled".to_string()),
        }
    }

    pub fn history_read(&self, id: &str) -> Result<HashMap<String, Vec<u8>>, String> {
        match self.history() {
            Some(history) => history.read(id),
            None => Err("clipboard history is disabled".to_string()),
        }
    }

    pub fn history_delete(&self, id: &str) -> Result<(), String> {
        match self.history() {
            Some(history) => history.delete(id),
            None => Err("clipboard history is disabled".to_string()),
        }
    }

    pub fn history_move(&self, id: &str, position: i64) -> Result<(), String> {
        match self.history() {
            Some(history) => history.move_entry(id, position),
            None => Err("clipboard history is disabled".to_string()),
        }
    }

    pub fn clear_history(&self) -> Result<(), String> {
        let _guard = self.inner.history_mu.lock().unwrap();
        let result = match self.history() {
            Some(history) => history.clear(),
            None => Err("clipboard history is disabled".to_string()),
        };
        self.inner.epoch.fetch_add(1, Ordering::SeqCst);
        result
    }

    pub fn record(&self, formats: &HashMap<String, Vec<u8>>) {
        record_capture(&self.inner, formats.clone());
    }
}

fn record_capture(inner: &Arc<ServiceInner>, formats: HashMap<String, Vec<u8>>) {
    if formats.is_empty() {
        return;
    }
    for mime in formats.keys() {
        if is_sensitive_mime(mime) {
            return;
        }
    }
    let tx = inner.captures_tx.lock().unwrap().clone();
    let Some(tx) = tx else {
        return;
    };
    let capture = Capture {
        formats,
        date: SystemTime::now(),
        epoch: inner.epoch.load(Ordering::SeqCst),
    };
    // Rendezvous channel like Go's unbuffered captures channel: drop
    // (and count) when the worker is busy.
    if tx.try_send(capture).is_err() {
        inner.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

fn archive_capture(inner: &Arc<ServiceInner>, capture: Capture) {
    let _guard = inner.history_mu.lock().unwrap();
    if capture.epoch != inner.epoch.load(Ordering::SeqCst) {
        return;
    }
    let history = inner.history.lock().unwrap().clone();
    if let Some(history) = &history {
        if history.add(&capture.formats, capture.date).is_err() {
            inner.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn history_dir() -> Result<PathBuf, String> {
    if let Ok(dir) = std::env::var("XDG_STATE_HOME") {
        if !dir.is_empty() {
            return Ok(PathBuf::from(dir).join("axctl").join("clipboard"));
        }
    }
    let home = std::env::var("HOME").map_err(|_| "user home directory not set".to_string())?;
    Ok(PathBuf::from(home)
        .join(".local")
        .join("state")
        .join("axctl")
        .join("clipboard"))
}

/// Shared handle the RPC layer reads: the running service (if any) and
/// the startup error (if any), mirroring Go's `s.clipboard` /
/// `s.clipboardErr` pair.
#[derive(Default)]
pub struct ClipboardBindings {
    service: Mutex<Option<Arc<ClipboardService>>>,
    err: Mutex<Option<String>>,
}

impl ClipboardBindings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_service(&self, service: Arc<ClipboardService>) {
        *self.service.lock().unwrap() = Some(service);
    }

    pub fn set_err(&self, err: String) {
        *self.err.lock().unwrap() = Some(err);
    }

    pub fn service(&self) -> Option<Arc<ClipboardService>> {
        self.service.lock().unwrap().clone()
    }

    pub fn error(&self) -> Option<String> {
        self.err.lock().unwrap().clone()
    }

    pub fn close(&self) {
        if let Some(service) = self.service.lock().unwrap().take() {
            service.close();
        }
    }
}

// The history/history_err fields need interior mutability for the
// set-once-during-start pattern; they are therefore stored behind
// their own lock helper through the bindings below.
#[allow(dead_code)]
fn _weak_marker(_: Weak<ServiceInner>) {}
