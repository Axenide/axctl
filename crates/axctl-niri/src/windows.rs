use std::collections::HashMap;

use axctl_ipc::{IpcError, Result, Window, WindowManager};
use serde_json::Value;

use super::Niri;
use crate::fullscreen::niri_window_is_fullscreen;
use crate::transport::parse_uint64_id;
use crate::types::NiriWindow;

fn focus_direction(direction: &str) -> Result<&'static str> {
    match direction {
        "l" => Ok("FocusColumnLeft"),
        "r" => Ok("FocusColumnRight"),
        "u" => Ok("FocusWindowUp"),
        "d" => Ok("FocusWindowDown"),
        other => Err(IpcError::Message(format!("invalid direction {other:?}"))),
    }
}

fn move_direction(direction: &str) -> Result<&'static str> {
    match direction {
        "l" => Ok("MoveColumnLeft"),
        "r" => Ok("MoveColumnRight"),
        "u" => Ok("MoveWindowUp"),
        "d" => Ok("MoveWindowDown"),
        other => Err(IpcError::Message(format!("invalid direction {other:?}"))),
    }
}

pub(crate) fn to_ipc_window(
    window: &NiriWindow,
    ws_output: &HashMap<String, String>,
    sizes: &HashMap<String, [i64; 2]>,
) -> Window {
    let ws_id = window
        .workspace_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    let monitor_id = if ws_id.is_empty() {
        String::new()
    } else {
        ws_output.get(&ws_id).cloned().unwrap_or_default()
    };
    let (win_w, win_h) = window
        .layout
        .as_ref()
        .and_then(|l| l.window_size)
        .map(|[w, h]| (w, h))
        .unwrap_or((0, 0));
    Window {
        id: window.id.to_string(),
        title: window.title.clone().unwrap_or_default(),
        app_id: window.app_id.clone().unwrap_or_default(),
        workspace_id: ws_id,
        monitor_id,
        pid: window.pid.unwrap_or(0),
        is_urgent: window.is_urgent,
        width: win_w,
        height: win_h,
        is_focused: window.is_focused,
        is_floating: window.is_floating,
        is_fullscreen: niri_window_is_fullscreen(window, ws_output, sizes),
        is_hidden: false,
        ..Default::default()
    }
}

impl WindowManager for Niri {
    fn list_windows(&self) -> Result<Vec<Window>> {
        let niri_windows = self.raw_windows()?;
        self.remember_window_sizes(&niri_windows);

        let mut ws_output: HashMap<String, String> = HashMap::new();
        if let Ok(workspaces) = self.raw_workspaces() {
            ws_output = crate::fullscreen::workspace_output_map_of(&workspaces);
            let mut fs = self.inner.fs.lock().unwrap();
            fs.ws_outputs = Some(ws_output.clone());
            fs.ws_outputs_at = Some(std::time::Instant::now());
        }
        let sizes = self.output_logical_sizes().unwrap_or_default();
        Ok(niri_windows
            .iter()
            .map(|w| to_ipc_window(w, &ws_output, &sizes))
            .collect())
    }

    fn active_window(&self) -> Result<String> {
        Ok(self
            .active_window_id()?
            .map(|id| id.to_string())
            .unwrap_or_default())
    }

    fn focus_window(&self, id: &str) -> Result<()> {
        let v = parse_uint64_id(id)?;
        self.request_action(serde_json::json!({"FocusWindow": {"id": v}}))
    }

    fn focus_dir(&self, direction: &str) -> Result<()> {
        self.request_action(Value::String(focus_direction(direction)?.to_string()))
    }

    fn close_window(&self, id: &str) -> Result<()> {
        let mut args = serde_json::Map::new();
        if let Some(v) = self.window_id_field(id)? {
            args.insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"CloseWindow": Value::Object(args)}))
    }

    fn move_window(&self, id: &str, direction: &str) -> Result<()> {
        let action = move_direction(direction)?;
        if !id.is_empty() {
            self.focus_window(id)?;
        }
        self.request_action(Value::String(action.to_string()))
    }

    fn resize_window(&self, id: &str, width: i64, height: i64) -> Result<()> {
        let id_value = self.window_id_field(id)?;
        let mut width_action = serde_json::json!({"change": {"SetFixed": width}});
        if let Some(v) = id_value {
            width_action
                .as_object_mut()
                .unwrap()
                .insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"SetWindowWidth": width_action}))?;

        let mut height_action = serde_json::json!({"change": {"SetFixed": height}});
        if let Some(v) = id_value {
            height_action
                .as_object_mut()
                .unwrap()
                .insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"SetWindowHeight": height_action}))
    }

    fn toggle_floating(&self, id: &str) -> Result<()> {
        let mut args = serde_json::Map::new();
        if let Some(v) = self.window_id_field(id)? {
            args.insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"ToggleWindowFloating": Value::Object(args)}))
    }

    fn set_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        let Some(target_id) = self.resolve_target(id)? else {
            return Ok(());
        };
        let target = target_id.to_string();
        let current = self.window_is_fullscreen(&target)?;
        if current == state {
            return Ok(());
        }
        self.request_action(serde_json::json!({"FullscreenWindow": {"id": target_id}}))
    }

    fn set_maximized(&self, id: &str, _state: bool) -> Result<()> {
        let Some(target_id) = self.resolve_target(id)? else {
            return Ok(());
        };
        self.request_action(serde_json::json!({"MaximizeWindowToEdges": {"id": target_id}}))
    }

    fn set_fake_fullscreen(&self, id: &str, _state: bool) -> Result<()> {
        let Some(target_id) = self.resolve_target(id)? else {
            return Ok(());
        };
        self.request_action(serde_json::json!({"ToggleWindowedFullscreen": {"id": target_id}}))
    }

    fn pin_window(&self, _id: &str, _state: bool) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn toggle_group(&self, _id: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn group_nav(&self, _direction: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn set_layout_property(&self, _id: &str, _key: &str, _value: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn move_window_pixel(&self, id: &str, x: i64, y: i64) -> Result<()> {
        let mut args = serde_json::json!({
            "x": {"SetFixed": x},
            "y": {"SetFixed": y},
        });
        if !id.is_empty() {
            let v = self.window_id_field(id)?.unwrap();
            args.as_object_mut()
                .unwrap()
                .insert("id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"MoveFloatingWindow": args}))
    }
}
