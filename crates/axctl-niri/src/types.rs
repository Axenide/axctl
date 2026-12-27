use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NiriWindow {
    #[serde(default)]
    pub(crate) id: u64,
    #[serde(default)]
    pub(crate) title: Option<String>,
    #[serde(default)]
    pub(crate) app_id: Option<String>,
    #[serde(default)]
    pub(crate) pid: Option<i32>,
    #[serde(default)]
    pub(crate) workspace_id: Option<u64>,
    #[serde(default)]
    pub(crate) is_focused: bool,
    #[serde(default)]
    pub(crate) is_floating: bool,
    #[serde(default)]
    pub(crate) is_urgent: bool,
    #[serde(default)]
    pub(crate) layout: Option<NiriWindowLayout>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NiriWindowLayout {
    #[serde(default)]
    pub(crate) window_size: Option<[i64; 2]>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NiriWorkspace {
    #[serde(default)]
    pub(crate) id: u64,
    #[serde(default)]
    pub(crate) idx: u8,
    #[serde(default)]
    pub(crate) name: Option<String>,
    #[serde(default)]
    pub(crate) output: Option<String>,
    #[serde(default)]
    pub(crate) is_urgent: bool,
    #[serde(default)]
    pub(crate) is_active: bool,
    #[serde(default)]
    pub(crate) is_focused: bool,
    #[serde(default)]
    pub(crate) active_window_id: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[allow(dead_code)]
pub(crate) struct NiriOutputMode {
    #[serde(default)]
    pub(crate) width: u16,
    #[serde(default)]
    pub(crate) height: u16,
    #[serde(default)]
    pub(crate) refresh_rate: u32,
    #[serde(default)]
    pub(crate) is_preferred: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct NiriLogicalOutput {
    #[serde(default)]
    pub(crate) x: i64,
    #[serde(default)]
    pub(crate) y: i64,
    #[serde(default)]
    pub(crate) width: u32,
    #[serde(default)]
    pub(crate) height: u32,
    #[serde(default)]
    pub(crate) scale: f64,
    #[serde(default)]
    pub(crate) transform: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[allow(dead_code)]
pub(crate) struct NiriOutput {
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) make: String,
    #[serde(default)]
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) serial: Option<String>,
    #[serde(default)]
    pub(crate) physical_size: Option<[u32; 2]>,
    #[serde(default)]
    pub(crate) modes: Vec<NiriOutputMode>,
    #[serde(default)]
    pub(crate) current_mode: Option<u64>,
    #[serde(default)]
    pub(crate) is_custom_mode: bool,
    #[serde(default)]
    pub(crate) vrr_supported: bool,
    #[serde(default)]
    pub(crate) vrr_enabled: bool,
    #[serde(default)]
    pub(crate) logical: Option<NiriLogicalOutput>,
    #[serde(default)]
    pub(crate) max_bpc: Option<u8>,
}
