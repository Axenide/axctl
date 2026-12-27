use axctl_ipc::{Monitor, MonitorManager, Result, logical_size_from_physical};
use serde_json::{Map, Value};

use super::Niri;

fn transform_to_int(transform: &str) -> i64 {
    match transform {
        "90" => 1,
        "180" => 2,
        "270" => 3,
        "Flipped" => 4,
        "Flipped90" => 5,
        "Flipped180" => 6,
        "Flipped270" => 7,
        _ => 0,
    }
}

impl MonitorManager for Niri {
    fn list_monitors(&self) -> Result<Vec<Monitor>> {
        let raw = self.request_raw(&serde_json::json!("Outputs"))?;
        let variant = crate::transport::unwrap_variant(&raw, "Outputs");
        let outputs: std::collections::HashMap<String, crate::types::NiriOutput> =
            serde_json::from_value(variant)
                .map_err(|e| axctl_ipc::IpcError::Message(e.to_string()))?;

        let mut focused_output = String::new();
        let mut active_workspace_by_output: std::collections::HashMap<String, String> =
            Default::default();
        if let Ok(workspaces) = self.raw_workspaces() {
            for w in &workspaces {
                let output = w.output.clone().unwrap_or_default();
                if w.is_focused && focused_output.is_empty() {
                    focused_output = output.clone();
                }
                if w.is_active && !output.is_empty() {
                    active_workspace_by_output
                        .entry(output)
                        .or_insert_with(|| w.id.to_string());
                }
            }
        }

        let mut monitors: Vec<Monitor> = Vec::with_capacity(outputs.len());
        for (name, output) in &outputs {
            let mut metadata = Map::new();
            metadata.insert("make".into(), Value::String(output.make.clone()));
            metadata.insert("model".into(), Value::String(output.model.clone()));
            metadata.insert(
                "serial".into(),
                output.serial.clone().map_or(Value::Null, Value::String),
            );
            metadata.insert("is_custom_mode".into(), Value::Bool(output.is_custom_mode));
            metadata.insert("vrr_supported".into(), Value::Bool(output.vrr_supported));
            metadata.insert("vrr_enabled".into(), Value::Bool(output.vrr_enabled));
            if let Some(max_bpc) = output.max_bpc {
                metadata.insert("max_bpc".into(), Value::from(max_bpc));
            } else {
                metadata.insert("max_bpc".into(), Value::Null);
            }
            let mut monitor = Monitor {
                id: name.clone(),
                name: name.clone(),
                description: format!("{} {}", output.make, output.model),
                is_focused: name == &focused_output,
                ..Default::default()
            };
            if let Some(active) = active_workspace_by_output.get(name) {
                monitor.active_workspace_id = active.clone();
            }
            if let Some(physical) = output.physical_size {
                let mut size = Map::new();
                size.insert("width".into(), Value::from(physical[0]));
                size.insert("height".into(), Value::from(physical[1]));
                metadata.insert("physical_size".into(), Value::Object(size));
            }
            if let Some(logical) = &output.logical {
                monitor.width = logical.width as i64;
                monitor.height = logical.height as i64;
                monitor.logical_width = monitor.width;
                monitor.logical_height = monitor.height;
                monitor.scale = logical.scale;
                monitor.x = logical.x;
                monitor.y = logical.y;
                metadata.insert(
                    "transform".into(),
                    Value::from(transform_to_int(&logical.transform)),
                );
            }
            if let Some(current_mode) = output.current_mode {
                let idx = current_mode as usize;
                if idx < output.modes.len() {
                    let mode = &output.modes[idx];
                    monitor.refresh_rate = mode.refresh_rate as f64 / 1000.0;
                    if monitor.width == 0 {
                        monitor.width = mode.width as i64;
                    }
                    if monitor.height == 0 {
                        monitor.height = mode.height as i64;
                    }
                    if monitor.logical_width == 0 {
                        let (lw, lh) = logical_size_from_physical(
                            monitor.width,
                            monitor.height,
                            monitor.scale,
                        );
                        monitor.logical_width = lw;
                        monitor.logical_height = lh;
                    }
                }
            }
            monitor.metadata = Some(metadata);
            monitors.push(monitor);
        }
        Ok(monitors)
    }

    fn focus_monitor(&self, id: &str) -> Result<()> {
        self.request_action(serde_json::json!({"FocusMonitor": {"output": id}}))
    }

    fn move_to_monitor(&self, window_id: &str, monitor_id: &str) -> Result<()> {
        let mut args = serde_json::json!({"output": monitor_id});
        if !window_id.is_empty() {
            let v = self.window_id_field(window_id)?.unwrap();
            args.as_object_mut()
                .unwrap()
                .insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"MoveWindowToMonitor": args}))
    }

    fn set_dpms(&self, monitor_id: &str, on: bool) -> Result<()> {
        let action = if on { "On" } else { "Off" };
        self.request(&serde_json::json!({
            "Output": {"output": monitor_id, "action": action},
        }))
    }
}
