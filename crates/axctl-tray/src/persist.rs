use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::sync::Arc;

use super::{Core, ItemRef, item_id};

pub(crate) fn persist_refs(core: &Core) -> Result<(), String> {
    let mut refs: Vec<ItemRef> = {
        let state = core.state.lock().unwrap();
        state.refs.values().cloned().collect()
    };
    refs.sort_by(|a, b| item_id(a).cmp(&item_id(b)));
    let data = serde_json::to_string(&refs).map_err(|e| e.to_string())?;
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
    let tmp_path = dir.join(format!(".tray-items-{}.tmp", std::process::id()));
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

pub(crate) async fn persist_refs_async(core: Arc<Core>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || persist_refs(&core))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) async fn load_refs_async(core: Arc<Core>) -> Vec<ItemRef> {
    tokio::task::spawn_blocking(move || load_refs(&core))
        .await
        .unwrap_or_default()
}

pub(crate) fn load_refs(core: &Core) -> Vec<ItemRef> {
    let data = match std::fs::read(&core.state_path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(err) => {
            eprintln!("[tray] read registrations: {err}");
            return Vec::new();
        }
    };
    match serde_json::from_slice::<Vec<ItemRef>>(&data) {
        Ok(refs) => refs,
        Err(err) => {
            eprintln!("[tray] decode registrations: {err}");
            Vec::new()
        }
    }
}
