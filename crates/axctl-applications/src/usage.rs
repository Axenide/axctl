use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub count: i64,
    #[serde(default, rename = "lastUsed")]
    pub last_used: i64,
}

pub struct UsageStore {
    path: PathBuf,
    values: Mutex<HashMap<String, Usage>>,
    persist_lock: Mutex<()>,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl UsageStore {
    pub fn new() -> Result<Self, String> {
        Self::with_path(default_usage_path()?)
    }

    pub fn with_path(path: PathBuf) -> Result<Self, String> {
        let mut store = Self {
            path,
            values: Mutex::new(HashMap::new()),
            persist_lock: Mutex::new(()),
        };
        store.load()?;
        Ok(store)
    }

    pub fn score(&self, id: &str) -> i64 {
        let values = self.values.lock().unwrap();
        let Some(usage) = values.get(id) else {
            return 0;
        };
        if usage.count < 1 {
            return 0;
        }
        let days = ((now_millis() - usage.last_used) as f64 / 86_400_000.0).max(0.0);
        (200.0 * (-days / 7.0).exp() + ((usage.count + 1) as f64).ln() * 20.0) as i64
    }

    pub fn record(&self, id: &str) -> Result<(), String> {
        if id.is_empty() {
            return Err("application ID is required".to_string());
        }
        let _persist_guard = self.persist_lock.lock().unwrap();
        let snapshot = {
            let mut values = self.values.lock().unwrap();
            let entry = values.entry(id.to_string()).or_default();
            entry.count += 1;
            entry.last_used = now_millis();
            values.clone()
        };
        self.persist_snapshot(&snapshot)
    }

    pub fn snapshot(&self) -> HashMap<String, Usage> {
        self.values.lock().unwrap().clone()
    }

    pub fn import(&self, imported: HashMap<String, Usage>) -> Result<(), String> {
        let _persist_guard = self.persist_lock.lock().unwrap();
        let snapshot = {
            let mut values = self.values.lock().unwrap();
            for (id, entry) in imported {
                if id.is_empty() || entry.count < 1 {
                    continue;
                }
                match values.get(&id) {
                    Some(existing) if existing.last_used >= entry.last_used => {}
                    _ => {
                        values.insert(id, entry);
                    }
                }
            }
            values.clone()
        };
        self.persist_snapshot(&snapshot)
    }

    fn load(&mut self) -> Result<(), String> {
        let data = match std::fs::read(&self.path) {
            Ok(data) => data,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.to_string()),
        };
        let values: HashMap<String, Usage> =
            serde_json::from_slice(&data).map_err(|e| format!("parse application usage: {e}"))?;
        *self.values.lock().unwrap() = values;
        Ok(())
    }

    fn persist_snapshot(&self, values: &HashMap<String, Usage>) -> Result<(), String> {
        let dir = self
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .map_err(|e| e.to_string())?;
        let data = serde_json::to_string_pretty(values).map_err(|e| e.to_string())?;
        let tmp_path = dir.join(format!(".application-usage-{}", std::process::id()));
        let save_result = (|| -> Result<(), String> {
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
            std::fs::rename(&tmp_path, &self.path).map_err(|e| e.to_string())
        })();
        let _ = std::fs::remove_file(&tmp_path);
        save_result
    }
}

fn default_usage_path() -> Result<PathBuf, String> {
    let state_home = match std::env::var("XDG_STATE_HOME") {
        Ok(value) if !value.is_empty() => value,
        _ => {
            let home = std::env::var("HOME").map_err(|_| "home directory not set".to_string())?;
            format!("{home}/.local/state")
        }
    };
    Ok(PathBuf::from(state_home)
        .join("axctl")
        .join("application-usage.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_and_score_roundtrip() {
        let dir = std::env::temp_dir().join(format!("axctl-usage-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("application-usage.json");
        let store = UsageStore::with_path(path.clone()).unwrap();
        assert_eq!(store.score("x"), 0);
        store.record("x").unwrap();
        store.record("x").unwrap();
        let reloaded = UsageStore::with_path(path.clone()).unwrap();
        assert!(reloaded.score("x") > 0);
        assert_eq!(reloaded.snapshot()["x"].count, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
