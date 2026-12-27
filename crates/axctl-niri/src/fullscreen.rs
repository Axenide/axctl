use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::Instant;

use axctl_ipc::IpcError;

use super::Niri;
use crate::transport::parse_uint64_id;
use crate::types::{NiriOutput, NiriWindow, NiriWorkspace};

pub(crate) fn niri_window_is_fullscreen(
    window: &NiriWindow,
    ws_output: &HashMap<String, String>,
    sizes: &HashMap<String, [i64; 2]>,
) -> bool {
    let Some(size) = window.layout.as_ref().and_then(|l| l.window_size) else {
        return false;
    };
    let Some(ws_id) = window.workspace_id else {
        return false;
    };
    let Some(output) = ws_output.get(&ws_id.to_string()) else {
        return false;
    };
    sizes.get(output).is_some_and(|out_size| *out_size == size)
}

impl Niri {
    pub(crate) fn remember_window_sizes(&self, windows: &[NiriWindow]) {
        let mut fs = self.inner.fs.lock().unwrap();
        for window in windows {
            if let Some(layout) = &window.layout {
                if let Some(size) = layout.window_size {
                    fs.sizes.insert(window.id, size);
                }
            }
        }
    }

    pub(crate) fn forget_window_size(&self, id: u64) {
        self.inner.fs.lock().unwrap().sizes.remove(&id);
    }

    pub(crate) fn detect_fullscreen_transition(&self, id: u64, size: [i64; 2]) -> bool {
        let outputs = self.event_output_sizes();
        let mut fs = self.inner.fs.lock().unwrap();
        let known = fs.sizes.get(&id).copied();
        fs.sizes.insert(id, size);
        let Some(prev) = known else {
            return false;
        };
        if prev == size || outputs.is_empty() {
            return false;
        }
        size_matches_any_output(&prev, &outputs) != size_matches_any_output(&size, &outputs)
    }

    fn output_cache_fresh(fs: &crate::FsState) -> bool {
        fs.outputs.is_some()
            && fs
                .outputs_at
                .is_some_and(|at| at.elapsed() < crate::OUTPUT_SIZE_CACHE_TTL)
    }

    fn ws_cache_fresh(fs: &crate::FsState) -> bool {
        fs.ws_outputs.is_some()
            && fs
                .ws_outputs_at
                .is_some_and(|at| at.elapsed() < crate::OUTPUT_SIZE_CACHE_TTL)
    }

    #[allow(dead_code)]
    pub(crate) fn cached_output_sizes(&self) -> HashMap<String, [i64; 2]> {
        let (fresh, outputs) = {
            let fs = self.inner.fs.lock().unwrap();
            (Self::output_cache_fresh(&fs), fs.outputs.clone())
        };
        if fresh {
            return outputs.unwrap_or_default();
        }
        let sizes = self.output_logical_sizes();
        match &sizes {
            Some(sizes) => {
                self.store_output_sizes(sizes.clone());
                sizes.clone()
            }
            None => outputs.unwrap_or_default(),
        }
    }

    fn store_output_sizes(&self, sizes: HashMap<String, [i64; 2]>) {
        let mut fs = self.inner.fs.lock().unwrap();
        fs.outputs = Some(sizes);
        fs.outputs_at = Some(Instant::now());
    }

    /// Non-blocking cache read for event handlers; kicks off a
    /// background refresh when stale.
    pub(crate) fn event_output_sizes(&self) -> HashMap<String, [i64; 2]> {
        let (fresh, outputs) = {
            let fs = self.inner.fs.lock().unwrap();
            (Self::output_cache_fresh(&fs), fs.outputs.clone())
        };
        if !fresh {
            self.refresh_state_maps_async();
        }
        outputs.unwrap_or_default()
    }

    pub(crate) fn event_workspace_output_map(&self) -> HashMap<String, String> {
        let (fresh, outputs) = {
            let fs = self.inner.fs.lock().unwrap();
            (Self::ws_cache_fresh(&fs), fs.ws_outputs.clone())
        };
        if !fresh {
            self.refresh_state_maps_async();
        }
        outputs.unwrap_or_default()
    }

    #[allow(dead_code)]
    pub(crate) fn workspace_output_map(&self) -> HashMap<String, String> {
        let (fresh, outputs) = {
            let fs = self.inner.fs.lock().unwrap();
            (Self::ws_cache_fresh(&fs), fs.ws_outputs.clone())
        };
        if fresh {
            return outputs.unwrap_or_default();
        }
        let Ok(workspaces) = self.raw_workspaces() else {
            return outputs.unwrap_or_default();
        };
        let map = workspace_output_map_of(&workspaces);
        {
            let mut fs = self.inner.fs.lock().unwrap();
            fs.ws_outputs = Some(map.clone());
            fs.ws_outputs_at = Some(Instant::now());
        }
        map
    }

    pub(crate) fn refresh_state_maps_async(&self) {
        if self
            .inner
            .maps_refreshing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        let this = self.clone();
        std::thread::spawn(move || {
            let workspaces = this.raw_workspaces();
            let sizes = this.output_logical_sizes();
            let mut fs = this.inner.fs.lock().unwrap();
            if let Ok(workspaces) = workspaces {
                fs.ws_outputs = Some(workspace_output_map_of(&workspaces));
                fs.ws_outputs_at = Some(Instant::now());
            }
            if let Some(sizes) = sizes {
                fs.outputs = Some(sizes);
                fs.outputs_at = Some(Instant::now());
            }
            drop(fs);
            this.inner.maps_refreshing.store(false, Ordering::SeqCst);
        });
    }

    /// Output name -> logical [width, height]. Failures degrade to None.
    pub(crate) fn output_logical_sizes(&self) -> Option<HashMap<String, [i64; 2]>> {
        let raw = self.request_raw(&serde_json::json!("Outputs")).ok()?;
        let variant = crate::transport::unwrap_variant(&raw, "Outputs");
        if variant.is_null() {
            return None;
        }
        let outputs: HashMap<String, NiriOutput> = serde_json::from_value(variant).ok()?;
        let mut sizes = HashMap::with_capacity(outputs.len());
        for (name, output) in outputs {
            if let Some(logical) = output.logical {
                sizes.insert(name, [logical.width as i64, logical.height as i64]);
            }
        }
        Some(sizes)
    }

    pub(crate) fn raw_windows(&self) -> Result<Vec<NiriWindow>, IpcError> {
        let raw = self.request_raw(&serde_json::json!("Windows"))?;
        let variant = crate::transport::unwrap_variant(&raw, "Windows");
        serde_json::from_value(variant).map_err(|e| IpcError::Message(e.to_string()))
    }

    pub(crate) fn raw_workspaces(&self) -> Result<Vec<NiriWorkspace>, IpcError> {
        let raw = self.request_raw(&serde_json::json!("Workspaces"))?;
        let variant = crate::transport::unwrap_variant(&raw, "Workspaces");
        serde_json::from_value(variant).map_err(|e| IpcError::Message(e.to_string()))
    }

    pub(crate) fn window_is_fullscreen(&self, id: &str) -> Result<bool, IpcError> {
        let target = parse_uint64_id(id)?;
        let windows = self.raw_windows()?;
        for window in &windows {
            if window.id != target {
                continue;
            }
            let ws_output = match self.raw_workspaces() {
                Ok(workspaces) => workspace_output_map_of(&workspaces),
                Err(_) => HashMap::new(),
            };
            let sizes = self.output_logical_sizes().unwrap_or_default();
            return Ok(niri_window_is_fullscreen(window, &ws_output, &sizes));
        }
        Err(IpcError::Message(format!("window {id} not found")))
    }

    pub(crate) fn resolve_target(&self, id: &str) -> Result<Option<u64>, IpcError> {
        let target_id = if id.is_empty() {
            match self.active_window_id()? {
                Some(active) => active,
                None => return Ok(None),
            }
        } else {
            parse_uint64_id(id)?
        };
        Ok(Some(target_id))
    }

    pub(crate) fn active_window_id(&self) -> Result<Option<u64>, IpcError> {
        let raw = self.request_raw(&serde_json::json!("FocusedWindow"))?;
        let variant = crate::transport::unwrap_variant(&raw, "FocusedWindow");
        if variant.is_null() {
            return Ok(None);
        }
        let window: NiriWindow =
            serde_json::from_value(variant).map_err(|e| IpcError::Message(e.to_string()))?;
        if window.id == 0 {
            Ok(None)
        } else {
            Ok(Some(window.id))
        }
    }
}

pub(crate) fn workspace_output_map_of(workspaces: &[NiriWorkspace]) -> HashMap<String, String> {
    let mut map = HashMap::with_capacity(workspaces.len());
    for ws in workspaces {
        if let Some(output) = &ws.output {
            map.insert(ws.id.to_string(), output.clone());
        }
    }
    map
}

fn size_matches_any_output(size: &[i64; 2], outputs: &HashMap<String, [i64; 2]>) -> bool {
    outputs.values().any(|o| o == size)
}
