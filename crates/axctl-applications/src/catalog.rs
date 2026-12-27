use std::collections::{BTreeMap, HashSet};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use serde::Serialize;

use super::Entry;
use crate::exec::{expand_exec, terminal_command};
use crate::parse::{
    application_dirs, entry_allowed, locale_name, parse_entry, score_entry, try_exec_available,
};
use crate::usage::UsageStore;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SearchResult {
    #[serde(flatten)]
    pub entry: Entry,
    pub score: i64,
    #[serde(rename = "usageScore")]
    pub usage_score: i64,
    #[serde(rename = "totalScore")]
    pub total_score: i64,
}

struct Inner {
    dirs: Vec<String>,
    entries: BTreeMap<String, Entry>,
    current: Vec<String>,
    locale: String,
}

/// D-Bus activation seam (org.freedesktop.Application.*). Wired by the
/// composition root once the D-Bus stack lands; `None` falls back to
/// Exec exactly like a failed activation with a non-empty Exec.
pub type Activator = Arc<dyn Fn(&Entry, &str, &[String]) -> Result<(), String> + Send + Sync>;

struct CatalogInner {
    state: Mutex<Inner>,
    usage: Arc<UsageStore>,
    activator: Mutex<Option<Activator>>,
    reaper_tx: Mutex<Option<mpsc::Sender<std::process::Child>>>,
}

#[derive(Clone)]
pub struct Catalog {
    inner: Arc<CatalogInner>,
}

impl Catalog {
    pub fn new() -> Result<Self, String> {
        Self::with_dirs(application_dirs())
    }

    pub fn with_dirs(dirs: Vec<String>) -> Result<Self, String> {
        let usage = Arc::new(UsageStore::new()?);
        let catalog = Catalog {
            inner: Arc::new(CatalogInner {
                state: Mutex::new(Inner {
                    dirs,
                    entries: BTreeMap::new(),
                    current: Vec::new(),
                    locale: locale_name(),
                }),
                usage,
                activator: Mutex::new(None),
                reaper_tx: Mutex::new(None),
            }),
        };
        catalog.refresh()?;
        Ok(catalog)
    }

    pub fn set_activator(&self, activator: Activator) {
        *self.inner.activator.lock().unwrap() = Some(activator);
    }

    pub fn dirs(&self) -> Vec<String> {
        self.inner.state.lock().unwrap().dirs.clone()
    }

    pub fn refresh(&self) -> Result<(), String> {
        let (dirs, locale) = {
            let inner = self.inner.state.lock().unwrap();
            (inner.dirs.clone(), inner.locale.clone())
        };
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        for root in &dirs {
            let root_path = PathBuf::from(root);
            match walk_desktop_files(&root_path) {
                Ok(files) => {
                    for path in files {
                        let Ok(rel) = path.strip_prefix(&root_path) else {
                            continue;
                        };
                        let id = rel.to_string_lossy().replace('/', "-");
                        if !seen.insert(id.clone()) {
                            continue;
                        }
                        if let Ok(entry) = parse_entry(&path, &id, &locale) {
                            entries.insert(id, entry);
                        }
                    }
                }
                Err(err) => {
                    let kind = err.kind();
                    if kind != io::ErrorKind::NotFound && kind != io::ErrorKind::PermissionDenied {
                        return Err(format!("scan applications in {root}: {err}"));
                    }
                }
            }
        }
        let mut current: Vec<String> = entries
            .iter()
            .filter(|(_, entry)| {
                !entry.hidden
                    && !entry.no_display
                    && entry_allowed(entry)
                    && try_exec_available(&entry.try_exec)
            })
            .map(|(id, _)| id.clone())
            .collect();
        current.sort_by(|a, b| {
            let (left, right) = (&entries[a], &entries[b]);
            let by_name = left.name.to_lowercase().cmp(&right.name.to_lowercase());
            if by_name == std::cmp::Ordering::Equal {
                left.id.cmp(&right.id)
            } else {
                by_name
            }
        });
        let mut inner = self.inner.state.lock().unwrap();
        inner.entries = entries;
        inner.current = current;
        Ok(())
    }

    pub fn list(&self) -> Vec<Entry> {
        let inner = self.inner.state.lock().unwrap();
        inner
            .current
            .iter()
            .filter_map(|id| inner.entries.get(id).cloned())
            .collect()
    }

    pub fn top(&self, limit: i64) -> Vec<SearchResult> {
        let entries = self.list();
        let limit = if limit <= 0 {
            entries.len()
        } else {
            limit as usize
        };
        let mut result: Vec<SearchResult> = entries
            .into_iter()
            .map(|entry| {
                let usage = self.inner.usage.score(&entry.id);
                SearchResult {
                    entry,
                    score: 0,
                    usage_score: usage,
                    total_score: usage,
                }
            })
            .collect();
        result.sort_by(|a, b| {
            b.total_score.cmp(&a.total_score).then_with(|| {
                a.entry
                    .name
                    .to_lowercase()
                    .cmp(&b.entry.name.to_lowercase())
            })
        });
        result.truncate(limit);
        result
    }

    pub fn get(&self, id: &str) -> Option<Entry> {
        let inner = self.inner.state.lock().unwrap();
        inner.entries.get(id).filter(|entry| !entry.hidden).cloned()
    }

    pub fn resolve(&self, identity: &str) -> Option<Entry> {
        let identity = identity
            .strip_suffix(".desktop")
            .unwrap_or(identity)
            .to_lowercase();
        let inner = self.inner.state.lock().unwrap();
        for entry in inner.entries.values() {
            if entry.hidden {
                continue;
            }
            let entry_id = entry.id.strip_suffix(".desktop").unwrap_or(&entry.id);
            let command_base = entry
                .command
                .first()
                .map(|c| {
                    Path::new(c)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase()
                })
                .unwrap_or_default();
            if entry_id.to_lowercase() == identity
                || entry.startup_wm_class.to_lowercase() == identity
                || entry.name.to_lowercase() == identity
                || (!command_base.is_empty() && command_base == identity)
            {
                return Some(entry.clone());
            }
        }
        None
    }

    pub fn search(&self, query: &str, limit: i64) -> Vec<SearchResult> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let limit = if limit <= 0 { 10 } else { limit as usize };
        let mut results: Vec<SearchResult> = Vec::new();
        for entry in self.list() {
            let score = score_entry(&entry, &query);
            if score == 0 {
                continue;
            }
            let usage = self.inner.usage.score(&entry.id);
            results.push(SearchResult {
                total_score: score + usage,
                score,
                usage_score: usage,
                entry,
            });
        }
        results.sort_by(|a, b| {
            b.total_score.cmp(&a.total_score).then_with(|| {
                a.entry
                    .name
                    .to_lowercase()
                    .cmp(&b.entry.name.to_lowercase())
            })
        });
        results.truncate(limit);
        results
    }

    pub fn record_usage(&self, id: &str) -> Result<(), String> {
        self.inner.usage.record(id)
    }

    fn reap_child(&self, child: std::process::Child) {
        let result = {
            let mut guard = self.inner.reaper_tx.lock().unwrap();
            if guard.is_none() {
                let (tx, rx) = mpsc::channel::<std::process::Child>();
                thread::spawn(move || run_child_reaper(rx));
                *guard = Some(tx);
            }
            guard.as_ref().unwrap().send(child)
        };
        if let Err(mpsc::SendError(mut child)) = result {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }

    pub fn launch(&self, id: &str, action_id: &str, uris: &[String]) -> Result<(), String> {
        let entry = self
            .get(id)
            .or_else(|| self.resolve(id))
            .ok_or_else(|| format!("application \"{id}\" not found"))?;

        let mut exec_line = entry.exec.clone();
        if !action_id.is_empty() {
            match entry.actions.iter().find(|a| a.id == action_id) {
                Some(action) => exec_line = action.exec.clone(),
                None => {
                    return Err(format!("application action \"{action_id}\" not found"));
                }
            }
        }

        if entry.dbus_activatable {
            let activator = self.inner.activator.lock().unwrap().clone();
            let activation = match &activator {
                Some(activator) => activator(&entry, action_id, uris),
                None => Err("dbus activation unavailable".to_string()),
            };
            match activation {
                Ok(()) => return self.record_usage(&entry.id),
                Err(err) => {
                    if exec_line.is_empty() {
                        return Err(err);
                    }
                }
            }
        }

        let mut argv = expand_exec(&exec_line, &entry.name, &entry.path, &entry.icon, uris)?;
        if argv.is_empty() {
            return Err(format!("application \"{id}\" has no executable command"));
        }
        if entry.terminal {
            argv = terminal_command(&argv)?;
        }

        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]);
        if !entry.working_directory.is_empty() {
            command.current_dir(&entry.working_directory);
        }
        command.env_remove("HL_INITIAL_WORKSPACE_TOKEN");
        // SAFETY: setsid is async-signal-safe.
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| format!("launch {id}: {e}"))?;
        self.reap_child(child);
        self.record_usage(&entry.id)
    }

    /// Watches application dirs (150 ms debounce) and calls back with
    /// the refreshed list on changes.
    pub fn start_watching(
        &self,
        on_change: Arc<dyn Fn(Vec<Entry>) + Send + Sync>,
    ) -> Result<WatchHandle, String> {
        let (sender, receiver) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = sender.send(res);
        })
        .map_err(|e| e.to_string())?;

        let dirs = self.dirs();
        let mut watch_error: Option<String> = None;
        for root in &dirs {
            let root_path = PathBuf::from(root);
            let result = if root_path.exists() {
                Some(watcher.watch(&root_path, RecursiveMode::Recursive))
            } else if let Some(parent) = root_path.parent() {
                Some(watcher.watch(parent, RecursiveMode::NonRecursive))
            } else {
                None
            };
            if let Some(Err(err)) = result
                && watch_error.is_none()
            {
                watch_error = Some(err.to_string());
            }
        }
        if let Some(err) = watch_error {
            return Err(err);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let catalog = self.clone_handle();
        let handle = thread::spawn(move || {
            let mut deadline: Option<Instant> = None;
            loop {
                if thread_stop.load(Ordering::SeqCst) {
                    return;
                }
                // Check the debounce deadline every iteration: under a
                // flood of (filtered) Access events a timeout-only check
                // may not fire for long stretches.
                if deadline.is_some_and(|d| Instant::now() >= d) {
                    deadline = None;
                    let before = catalog.list();
                    if catalog.refresh().is_ok() {
                        let after = catalog.list();
                        if after != before {
                            on_change(after);
                        }
                    }
                }
                match receiver.recv_timeout(Duration::from_millis(50)) {
                    Ok(Ok(event)) => {
                        // Reading .desktop files during refresh must not
                        // retrigger the watcher (notify reports Access/Open
                        // events that fsnotify never delivered).
                        if !matches!(event.kind, notify::EventKind::Access(_)) {
                            deadline = Some(Instant::now() + Duration::from_millis(150));
                        }
                    }
                    Ok(Err(err)) => {
                        eprintln!("[applications] watcher: {err}");
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Ok(WatchHandle {
            stop,
            thread: Some(handle),
            _watcher: watcher,
        })
    }

    fn clone_handle(&self) -> Catalog {
        self.clone()
    }
}

pub struct WatchHandle {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
    _watcher: notify::RecommendedWatcher,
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

fn run_child_reaper(rx: mpsc::Receiver<std::process::Child>) {
    let mut children: Vec<std::process::Child> = Vec::new();
    let mut disconnected = false;
    loop {
        if disconnected {
            thread::sleep(Duration::from_millis(100));
        } else {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(child) => children.push(child),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => disconnected = true,
            }
        }
        children.retain_mut(|child| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(_) => false,
        });
        if disconnected && children.is_empty() {
            return;
        }
    }
}

fn walk_desktop_files(root: &Path) -> Result<Vec<PathBuf>, io::Error> {
    let mut out = Vec::new();
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), io::Error> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) => return Err(err),
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let is_dir = path.is_dir();
            if is_dir {
                match visit(&path, out) {
                    Ok(()) => {}
                    Err(err)
                        if err.kind() == io::ErrorKind::NotFound
                            || err.kind() == io::ErrorKind::PermissionDenied =>
                    {
                        continue;
                    }
                    Err(err) => return Err(err),
                }
            } else if path
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase().ends_with(".desktop"))
                .unwrap_or(false)
            {
                out.push(path);
            }
        }
        Ok(())
    }
    visit(root, &mut out)?;
    Ok(out)
}

pub(crate) fn look_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let path = PathBuf::from(name);
        return is_executable(&path).then_some(path);
    }
    let path_var = std::env::var("PATH").ok()?;
    for dir in path_var.split(':') {
        let dir = if dir.is_empty() { "." } else { dir };
        let candidate = PathBuf::from(dir).join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

pub type TopResult = SearchResult;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_apps_dir() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("axctl-apps-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_entry(dir: &Path, file: &str, name: &str, extra: &str) {
        std::fs::write(
            dir.join(file),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec=foot --title={name}\nIcon={name}\nCategories=Utility;\n{extra}"
            ),
        )
        .unwrap();
    }

    #[test]
    fn refresh_list_get_resolve_search() {
        let dir = temp_apps_dir();
        write_entry(
            &dir,
            "foot.desktop",
            "Foot",
            "Comment=A terminal\nKeywords=term;\n",
        );
        write_entry(&dir, "hidden.desktop", "HiddenApp", "Hidden=true\n");
        write_entry(
            &dir,
            "nodisplay.desktop",
            "NoDisplayApp",
            "NoDisplay=true\n",
        );
        std::fs::write(
            dir.join("notapp.desktop"),
            "[Desktop Entry]\nType=Link\nName=Nope\n",
        )
        .unwrap();

        let catalog = Catalog::with_dirs(vec![dir.to_string_lossy().into_owned()]).unwrap();
        let list = catalog.list();
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].id, "foot.desktop");
        assert_eq!(list[0].name, "Foot");
        assert_eq!(list[0].command, vec!["foot", "--title=Foot"]);

        assert!(catalog.get("foot.desktop").is_some());
        assert!(catalog.get("hidden.desktop").is_none());
        let resolved = catalog.resolve("foot").unwrap();
        assert_eq!(resolved.id, "foot.desktop");
        let resolved = catalog.resolve("Foot").unwrap();
        assert_eq!(resolved.id, "foot.desktop");

        let results = catalog.search("foot", 10);
        assert_eq!(results.len(), 1);
        assert!(results[0].score >= 100);
        assert!(catalog.search("   ", 10).is_empty());
        assert!(catalog.top(0).len() == 1);

        assert!(
            catalog
                .launch("missing.desktop", "", &[])
                .unwrap_err()
                .contains("not found")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn subdirectory_id_dash_joining() {
        let dir = temp_apps_dir();
        let sub = dir.join("kde");
        std::fs::create_dir_all(&sub).unwrap();
        write_entry(&sub, "tool.desktop", "Tool", "");
        let catalog = Catalog::with_dirs(vec![dir.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(catalog.list()[0].id, "kde-tool.desktop");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn launch_true_twice() {
        let dir = temp_apps_dir();
        std::fs::write(
            dir.join("true.desktop"),
            "[Desktop Entry]\nType=Application\nName=TrueApp\nExec=/bin/true\nCategories=Utility;\n",
        )
        .unwrap();
        let catalog = Catalog::with_dirs(vec![dir.to_string_lossy().into_owned()]).unwrap();
        assert!(catalog.launch("true.desktop", "", &[]).is_ok());
        assert!(catalog.launch("true.desktop", "", &[]).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_emits_once_per_real_change_and_not_on_reads() {
        let dir = temp_apps_dir();
        write_entry(&dir, "foot.desktop", "Foot", "");
        let catalog = Catalog::with_dirs(vec![dir.to_string_lossy().into_owned()]).unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let changes_cb = changes.clone();
        let mut handle = catalog
            .start_watching(Arc::new(move |_entries| {
                changes_cb.fetch_add(1, Ordering::SeqCst);
            }))
            .unwrap();

        // Reads from refresh/list must not retrigger events (the storm).
        for _ in 0..5 {
            catalog.refresh().unwrap();
            catalog.list();
        }
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(
            changes.load(Ordering::SeqCst),
            0,
            "read-only activity must not emit"
        );

        write_entry(&dir, "new.desktop", "NewApp", "");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while changes.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(changes.load(Ordering::SeqCst), 1, "one change expected");

        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(
            changes.load(Ordering::SeqCst),
            1,
            "no duplicate events expected"
        );
        handle.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod flood_repro_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn watcher_fires_under_access_flood() {
        let dir = std::env::temp_dir().join(format!("axctl-flood-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("base.desktop"),
            "[Desktop Entry]\nType=Application\nName=Base\nExec=/bin/true\nCategories=Utility;\n",
        )
        .unwrap();
        let catalog = Catalog::with_dirs(vec![dir.to_string_lossy().into_owned()]).unwrap();
        let fired = Arc::new(AtomicBool::new(false));
        let fired_cb = fired.clone();
        let mut handle = catalog
            .start_watching(Arc::new(move |_entries| {
                fired_cb.store(true, Ordering::SeqCst);
            }))
            .unwrap();

        // Flood: continuously read all system desktop files.
        let stop = Arc::new(AtomicBool::new(false));
        let stop_read = stop.clone();
        let reader = std::thread::spawn(move || {
            let mut files: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = std::fs::read_dir("/usr/share/applications") {
                for e in rd.flatten() {
                    files.push(e.path());
                }
            }
            while !stop_read.load(Ordering::SeqCst) {
                for f in &files {
                    let _ = std::fs::read(f);
                }
            }
        });

        std::thread::sleep(Duration::from_millis(500));
        std::fs::write(
            dir.join("new.desktop"),
            "[Desktop Entry]\nType=Application\nName=NewApp\nExec=/bin/true\nCategories=Utility;\n",
        )
        .unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !fired.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        stop.store(true, Ordering::SeqCst);
        let _ = reader.join();
        handle.stop();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            fired.load(Ordering::SeqCst),
            "on_change must fire under access flood"
        );
    }
}
