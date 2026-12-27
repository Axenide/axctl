use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};

use crate::loader::{load_config, resolve_include_paths};
use crate::types::TomlConfig;

const DEBOUNCE: Duration = Duration::from_millis(200);

pub type ConfigCallback = Arc<dyn Fn(&TomlConfig) + Send + Sync>;

struct Shared {
    watcher: notify::RecommendedWatcher,
    watched: HashSet<PathBuf>,
    config_path: String,
}

impl Shared {
    fn update_watched_files(&mut self) -> Vec<String> {
        let mut messages = Vec::new();
        let paths = resolve_include_paths(&self.config_path);
        let new_watched: HashSet<PathBuf> = paths.iter().map(PathBuf::from).collect();
        for path in &new_watched {
            // Re-adding is idempotent; it also self-heals watches lost
            // to rename/unlink. Missing files are not an error.
            if let Err(err) = self.watcher.watch(path, RecursiveMode::NonRecursive) {
                messages.push(format!(
                    "[axctl-config] Warning: cannot watch {}: {err}",
                    path.display()
                ));
            }
        }
        for old in self.watched.difference(&new_watched) {
            let _ = self.watcher.unwatch(old);
        }
        self.watched = new_watched;
        messages
    }
}

/// Watches the main config and its includes, reloading on changes with
/// a 200 ms debounce (matching the Go fsnotify watcher).
pub struct ConfigWatcher {
    shared: Option<Arc<Mutex<Shared>>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl ConfigWatcher {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            shared: None,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
        })
    }

    pub fn start(&mut self, path: String, callback: ConfigCallback) -> Result<(), String> {
        let (sender, receiver) = mpsc::channel::<notify::Result<notify::Event>>();
        let watcher = notify::recommended_watcher(move |res| {
            let _ = sender.send(res);
        })
        .map_err(|e| e.to_string())?;
        let shared = Arc::new(Mutex::new(Shared {
            watcher,
            watched: HashSet::new(),
            config_path: path.clone(),
        }));
        let messages = {
            let mut guard = shared.lock().unwrap();
            guard.update_watched_files()
        };
        for message in messages {
            println!("{message}");
        }
        let stop = self.stop.clone();
        let thread_shared = shared.clone();
        self.thread = Some(thread::spawn(move || {
            watcher_loop(receiver, thread_shared, path, callback, stop);
        }));
        self.shared = Some(shared);
        Ok(())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        self.shared = None;
    }
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn op_label(kind: &EventKind) -> Option<&'static str> {
    match kind {
        EventKind::Remove(_) => Some("REMOVE"),
        EventKind::Modify(notify::event::ModifyKind::Name(_)) => Some("RENAME"),
        EventKind::Modify(notify::event::ModifyKind::Data(_)) => Some("WRITE"),
        EventKind::Create(_) => Some("CREATE"),
        _ => None,
    }
}

fn watcher_loop(
    receiver: mpsc::Receiver<notify::Result<notify::Event>>,
    shared: Arc<Mutex<Shared>>,
    config_path: String,
    callback: ConfigCallback,
    stop: Arc<AtomicBool>,
) {
    let mut pending_deadline: Option<Instant> = None;
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(event)) => {
                let Some(op) = op_label(&event.kind) else {
                    continue;
                };
                if op == "REMOVE" {
                    let name = event
                        .paths
                        .first()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let messages = shared.lock().unwrap().update_watched_files();
                    println!("[axctl-config] Watch invalidated for {name} ({op}), re-registering");
                    for message in messages {
                        println!("{message}");
                    }
                }
                pending_deadline = Some(Instant::now() + DEBOUNCE);
            }
            Ok(Err(err)) => {
                println!("[axctl-config] Watcher error: {err}");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(deadline) = pending_deadline {
                    if Instant::now() >= deadline {
                        pending_deadline = None;
                        reload(&shared, &config_path, &callback);
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn reload(shared: &Arc<Mutex<Shared>>, config_path: &str, callback: &ConfigCallback) {
    match load_config(config_path) {
        Err(err) => {
            println!("[axctl-config] Error reloading config: {err}");
        }
        Ok(cfg) => {
            let messages = shared.lock().unwrap().update_watched_files();
            println!("[axctl-config] Config reloaded from {config_path}");
            for message in messages {
                println!("{message}");
            }
            callback(&cfg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn watcher_reloads_on_change() {
        let dir = std::env::temp_dir().join(format!("axctl-watcher-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[appearance.gaps]\ninner = 1\n").unwrap();

        let (sender, receiver) = mpsc::channel::<i64>();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits2 = hits.clone();
        let mut watcher = ConfigWatcher::new().unwrap();
        watcher
            .start(
                path.to_string_lossy().into_owned(),
                Arc::new(move |cfg: &TomlConfig| {
                    hits2.fetch_add(1, Ordering::SeqCst);
                    let value = cfg
                        .appearance
                        .as_ref()
                        .and_then(|a| a.gaps.as_ref())
                        .and_then(|g| g.inner)
                        .unwrap_or(-1);
                    let _ = sender.send(value);
                }),
            )
            .unwrap();

        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(&path, "[appearance.gaps]\ninner = 42\n").unwrap();
        let got = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("watcher callback");
        assert_eq!(got, 42);
        assert!(hits.load(Ordering::SeqCst) >= 1);

        watcher.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
