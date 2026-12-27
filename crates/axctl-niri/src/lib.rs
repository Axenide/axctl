//! niri adapter: JSON-RPC over the niri socket (`NIRI_SOCKET` or a
//! globbed `niri*.sock` in the runtime dir), event stream, and the KDL
//! config generator. Depends only on `axctl-ipc`/`axctl-protocol`.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use axctl_ipc::{BackendDescriptor, Bundle, ConfigGenerator, IpcError, LuaConfigGenerator};

pub mod config;
pub mod fullscreen;
pub mod generator;
pub mod monitors;
pub mod subscribe;
pub mod system;
pub mod transport;
pub mod types;
pub mod windows;
pub mod workspaces;

pub const OUTPUT_SIZE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct FsState {
    pub(crate) sizes: HashMap<u64, [i64; 2]>,
    pub(crate) outputs: Option<HashMap<String, [i64; 2]>>,
    pub(crate) outputs_at: Option<Instant>,
    pub(crate) ws_outputs: Option<HashMap<String, String>>,
    pub(crate) ws_outputs_at: Option<Instant>,
}

pub(crate) struct NiriInner {
    pub(crate) socket_path: String,
    pub(crate) mu: Mutex<()>,
    pub(crate) fs: Mutex<FsState>,
    pub(crate) maps_refreshing: AtomicBool,
}

#[derive(Clone)]
pub struct Niri {
    pub(crate) inner: Arc<NiriInner>,
}

impl Niri {
    pub fn new() -> Result<Self, IpcError> {
        let path = std::env::var("NIRI_SOCKET").unwrap_or_default();
        let path = if path.is_empty() {
            let pattern = format!(
                "{}/niri*.sock",
                std::env::var("XDG_RUNTIME_DIR").unwrap_or_default()
            );
            let mut matches: Vec<String> = glob_sorted(&pattern);
            matches.sort();
            if matches.is_empty() {
                return Err(IpcError::Message(
                    "NIRI_SOCKET not set and no niri socket found in XDG_RUNTIME_DIR".to_string(),
                ));
            }
            matches.remove(0)
        } else {
            path
        };
        Ok(Self {
            inner: Arc::new(NiriInner {
                socket_path: path,
                mu: Mutex::new(()),
                fs: Mutex::new(FsState {
                    sizes: HashMap::new(),
                    ..Default::default()
                }),
                maps_refreshing: AtomicBool::new(false),
            }),
        })
    }

    /// Stateless instance used only for config generation.
    pub fn headless() -> Self {
        Self::with_socket_path("")
    }

    pub fn with_socket_path(path: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(NiriInner {
                socket_path: path.into(),
                mu: Mutex::new(()),
                fs: Mutex::new(FsState {
                    sizes: HashMap::new(),
                    ..Default::default()
                }),
                maps_refreshing: AtomicBool::new(false),
            }),
        }
    }

    pub fn bundle(self: &Arc<Self>) -> Bundle {
        use axctl_ipc::{
            CapabilityProvider, ConfigManager, EventSource, LayoutManager, MonitorManager,
            SystemManager, WindowManager, WorkspaceManager,
        };
        Bundle::builder()
            .windows(self.clone() as Arc<dyn WindowManager>)
            .workspaces(self.clone() as Arc<dyn WorkspaceManager>)
            .monitors(self.clone() as Arc<dyn MonitorManager>)
            .layouts(self.clone() as Arc<dyn LayoutManager>)
            .configs(self.clone() as Arc<dyn ConfigManager>)
            .system(self.clone() as Arc<dyn SystemManager>)
            .events(self.clone() as Arc<dyn EventSource>)
            .capabilities(self.clone() as Arc<dyn CapabilityProvider>)
            .descriptor(self.clone() as Arc<dyn BackendDescriptor>)
            .build()
    }
}

fn glob_sorted(pattern: &str) -> Vec<String> {
    // Minimal equivalent of filepath.Glob for the niri*.sock pattern:
    // list the directory and match the literal prefix/suffix.
    let Some(idx) = pattern.rfind('/') else {
        return Vec::new();
    };
    let (dir, file_pat) = pattern.split_at(idx);
    let file_pat = &file_pat[1..];
    let (prefix, suffix) = file_pat.split_once('*').unwrap_or((file_pat, ""));
    let Ok(entries) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
        .map(|name| format!("{dir}/{name}"))
        .collect();
    out.sort();
    out
}

impl BackendDescriptor for Niri {
    fn backend_name(&self) -> String {
        "niri".to_string()
    }

    fn config_generators(
        &self,
    ) -> (
        Option<Arc<dyn ConfigGenerator>>,
        Option<Arc<dyn LuaConfigGenerator>>,
    ) {
        (Some(Arc::new(generator::Generator)), None)
    }
}
