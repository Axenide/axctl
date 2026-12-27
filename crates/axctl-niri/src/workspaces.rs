use axctl_ipc::{IpcError, Result, Workspace, WorkspaceManager};
use serde_json::{Map, Value};

use super::Niri;

impl WorkspaceManager for Niri {
    fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let mut niri_workspaces = self.raw_workspaces()?;
        niri_workspaces.sort_by_key(|ws| ws.idx);
        Ok(niri_workspaces
            .iter()
            .map(|w| {
                let mut metadata = Map::new();
                metadata.insert("focused".into(), Value::Bool(w.is_focused));
                metadata.insert("index".into(), Value::from(w.idx));
                metadata.insert("is_urgent".into(), Value::Bool(w.is_urgent));
                Workspace {
                    id: w.id.to_string(),
                    name: w.name.clone().unwrap_or_default(),
                    monitor_id: w.output.clone().unwrap_or_default(),
                    active_window_id: w
                        .active_window_id
                        .map(|id| id.to_string())
                        .unwrap_or_default(),
                    is_active: w.is_active,
                    is_empty: false,
                    metadata: Some(metadata),
                }
            })
            .collect())
    }

    fn active_workspace(&self) -> Result<Option<Workspace>> {
        let workspaces = self.list_workspaces()?;
        for ws in &workspaces {
            let focused = ws
                .metadata
                .as_ref()
                .and_then(|m| m.get("focused"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if focused {
                return Ok(Some(ws.clone()));
            }
        }
        Err(IpcError::Message("no focused workspace found".to_string()))
    }

    fn switch_workspace(&self, id: &str) -> Result<()> {
        match id {
            "r+1" | "+1" => {
                return self.request_action(serde_json::json!({"FocusWorkspaceDown": {}}));
            }
            "r-1" | "-1" => {
                return self.request_action(serde_json::json!({"FocusWorkspaceUp": {}}));
            }
            _ => {}
        }
        let reference = self.workspace_reference(id)?;
        let reference = reference.get("reference").cloned().unwrap_or(Value::Null);
        self.request_action(serde_json::json!({"FocusWorkspace": {"reference": reference}}))
    }

    fn move_to_workspace(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.move_window_to_workspace(window_id, workspace_id, true)
    }

    fn move_to_workspace_silent(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.move_window_to_workspace(window_id, workspace_id, false)
    }

    fn toggle_special_workspace(&self, _name: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn toggle_overview(&self) -> Result<()> {
        self.request_action(serde_json::json!({"ToggleOverview": {}}))
    }
}

impl Niri {
    fn move_window_to_workspace(
        &self,
        window_id: &str,
        workspace_id: &str,
        focus: bool,
    ) -> Result<()> {
        let reference = self.workspace_reference(workspace_id)?;
        let reference = reference.get("reference").cloned().unwrap_or(Value::Null);
        let mut args = serde_json::json!({
            "reference": reference,
            "focus": focus,
        });
        if !window_id.is_empty() {
            let v = self.window_id_field(window_id)?.unwrap();
            args.as_object_mut()
                .unwrap()
                .insert("window_id".into(), Value::from(v));
        }
        self.request_action(serde_json::json!({"MoveWindowToWorkspace": args}))
    }
}
