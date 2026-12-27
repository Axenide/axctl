use std::sync::Arc;

use axctl_protocol::raw_value;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::server::{CategoryHandler, HandlerCtx};

fn decode<T: serde::de::DeserializeOwned + Default>(
    params: Option<&RawValue>,
) -> Result<T, String> {
    match params {
        None => Err("invalid params: unexpected end of JSON input".to_string()),
        Some(raw) if raw.get().trim() == "null" => Ok(T::default()),
        Some(raw) => serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}")),
    }
}

fn bool_string(v: bool) -> &'static str {
    if v { "true" } else { "false" }
}

#[derive(Default, Deserialize)]
struct OnParams {
    #[serde(default)]
    on: bool,
}

#[derive(Default, Deserialize)]
struct TimeoutParams {
    #[serde(default, rename = "timeout_ms")]
    timeout_ms: u32,
}

#[derive(Default, Deserialize)]
struct MonitorCreateParams {
    #[serde(default, rename = "timeout_ms")]
    timeout_ms: Option<u32>,
    #[serde(default, rename = "respect_inhibitors")]
    respect_inhibitors: Option<bool>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Default, Deserialize)]
struct MonitorUpdateParams {
    #[serde(default)]
    id: u32,
    #[serde(default, rename = "timeout_ms")]
    timeout_ms: Option<u32>,
    #[serde(default, rename = "respect_inhibitors")]
    respect_inhibitors: Option<bool>,
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Default, Deserialize)]
struct IdParams {
    #[serde(default)]
    id: u32,
}

#[derive(Default, Deserialize)]
struct InhibitorCreateParams {
    #[serde(default)]
    enabled: Option<bool>,
}

#[derive(Default, Deserialize)]
struct InhibitorSetParams {
    #[serde(default)]
    id: u32,
    #[serde(default)]
    enabled: bool,
}

#[derive(Default, Deserialize)]
struct AppCheckParams {
    #[serde(default)]
    patterns: Vec<String>,
}

/// Handler for the System-level idle actions (`System.IdleInhibit`,
/// `System.IdleMonitorCreate`, ...), mirroring Go `handleIdle`.
pub struct IdleHandler {
    manager: Arc<axctl_idle::IdleManager>,
}

impl IdleHandler {
    pub fn new(manager: Arc<axctl_idle::IdleManager>) -> Self {
        Self { manager }
    }
}

impl CategoryHandler for IdleHandler {
    fn handle(
        &self,
        ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        match action {
            "IdleInhibit" => {
                let p: OnParams = decode(params)?;
                self.manager.inhibit(p.on)?;
                Ok(None)
            }
            "IdleWait" | "ResumeWait" | "InputIdleWait" | "InputResumeWait" => {
                let p: TimeoutParams = decode(params)?;
                match action {
                    "IdleWait" => self.manager.wait_idle(p.timeout_ms)?,
                    "ResumeWait" => self.manager.wait_resume(p.timeout_ms)?,
                    "InputIdleWait" => self.manager.wait_input_idle(p.timeout_ms)?,
                    _ => self.manager.wait_input_resume(p.timeout_ms)?,
                }
                Ok(None)
            }
            "IsIdle" => {
                let p: TimeoutParams = decode(params)?;
                Ok(Some(raw_value(&bool_string(
                    self.manager.is_idle(p.timeout_ms)?,
                ))))
            }
            "IsInputIdle" => {
                let p: TimeoutParams = decode(params)?;
                Ok(Some(raw_value(&bool_string(
                    self.manager.is_input_idle(p.timeout_ms)?,
                ))))
            }
            "IsInhibited" => Ok(Some(raw_value(&bool_string(self.manager.is_inhibited())))),
            "IdleMonitorCreate" => {
                let p: MonitorCreateParams = decode(params)?;
                Ok(Some(raw_value(&self.manager.create_idle_monitor(
                    p.timeout_ms.unwrap_or(0),
                    p.respect_inhibitors.unwrap_or(true),
                    p.enabled.unwrap_or(true),
                )?)))
            }
            "IdleMonitorUpdate" => {
                let p: MonitorUpdateParams = decode(params)?;
                let current = self.manager.get_idle_monitor(p.id)?;
                Ok(Some(raw_value(&self.manager.update_idle_monitor(
                    p.id,
                    p.timeout_ms.unwrap_or(current.timeout_ms),
                    p.respect_inhibitors.unwrap_or(current.respect_inhibitors),
                    p.enabled.unwrap_or(current.enabled),
                )?)))
            }
            "IdleMonitorGet" => {
                let p: IdParams = decode(params)?;
                Ok(Some(raw_value(&self.manager.get_idle_monitor(p.id)?)))
            }
            "IdleMonitorDestroy" => {
                let p: IdParams = decode(params)?;
                self.manager.destroy_idle_monitor(p.id)?;
                Ok(None)
            }
            "IdleInhibitorCreate" => {
                let p: InhibitorCreateParams = decode(params)?;
                Ok(Some(raw_value(
                    &self
                        .manager
                        .create_idle_inhibitor(p.enabled.unwrap_or(false))?,
                )))
            }
            "IdleInhibitorSet" => {
                let p: InhibitorSetParams = decode(params)?;
                Ok(Some(raw_value(
                    &self.manager.set_idle_inhibitor_enabled(p.id, p.enabled)?,
                )))
            }
            "IdleInhibitorGet" => {
                let p: IdParams = decode(params)?;
                Ok(Some(raw_value(&self.manager.get_idle_inhibitor(p.id)?)))
            }
            "IdleInhibitorDestroy" => {
                let p: IdParams = decode(params)?;
                self.manager.destroy_idle_inhibitor(p.id)?;
                Ok(None)
            }
            "InhibitSystem" => {
                let p: OnParams = decode(params)?;
                self.manager.inhibit_system(p.on)?;
                Ok(None)
            }
            "IsSystemInhibited" => Ok(Some(raw_value(&bool_string(
                self.manager.is_system_inhibited(),
            )))),
            "AppInhibitCheck" => {
                let p: AppCheckParams = decode(params)?;
                let mut matches = self.manager.app_inhibitor_check(&p.patterns)?;
                if ctx.bundle.backend_name() == "mango" {
                    let patterns: Vec<String> = if p.patterns.is_empty() {
                        [
                            "vlc", "mpv", "firefox", "chromium", "chrome", "brave", "vivaldi",
                            "steam",
                        ]
                        .iter()
                        .map(|s| s.to_string())
                        .collect()
                    } else {
                        p.patterns.clone()
                    };
                    for window in ctx.cache.get_windows() {
                        let lc_app = window.app_id.to_lowercase();
                        for pattern in &patterns {
                            if lc_app.contains(&pattern.to_lowercase()) {
                                matches.insert(window.app_id.clone(), true);
                                break;
                            }
                        }
                    }
                }
                Ok(Some(raw_value(&matches)))
            }
            "MediaInhibitCheck" => {
                let check = self.manager.media_inhibitor_check()?;
                Ok(Some(raw_value(&check)))
            }
            _ => Err("method not found".to_string()),
        }
    }
}
