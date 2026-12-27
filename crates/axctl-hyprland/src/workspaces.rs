use axctl_ipc::{Result, Workspace, WorkspaceManager};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::Hyprland;
use crate::transport::{go_quote, hypr_target, lua_target_field};

#[derive(Deserialize)]
struct WorkspaceInfo {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    address: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    monitor: String,
}

fn is_special_workspace(w: &WorkspaceInfo) -> bool {
    w.id < 0 || w.name == "special" || w.name.starts_with("special:")
}

// hyprctl lists the active workspace first; taskbar consumers expect
// ascending order. Keep special workspaces last.
fn sort_workspaces(workspaces: &mut Vec<WorkspaceInfo>) {
    workspaces.sort_by_key(|w| (is_special_workspace(w), w.id));
}

fn workspace_with_focus(id: String, name: String, monitor: String, is_active: bool) -> Workspace {
    let mut metadata = Map::new();
    metadata.insert("focused".into(), Value::Bool(is_active));
    Workspace {
        id,
        name,
        monitor_id: monitor,
        is_active,
        is_empty: false,
        metadata: Some(metadata),
        ..Default::default()
    }
}

impl WorkspaceManager for Hyprland {
    fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let mut workspaces: Vec<WorkspaceInfo> = self.dispatch_json("j/workspaces")?;
        sort_workspaces(&mut workspaces);
        let mut active_id = String::new();
        if let Ok(resp) = self.dispatch("j/activeworkspace") {
            if !resp.is_empty() {
                if let Ok(active_ws) = serde_json::from_str::<WorkspaceInfo>(&resp) {
                    active_id = self.workspace_identity(&active_ws.address, active_ws.id);
                }
            }
        }
        Ok(workspaces
            .into_iter()
            .map(|w| {
                let id = self.workspace_identity(&w.address, w.id);
                let is_active = !active_id.is_empty() && id == active_id;
                workspace_with_focus(id, w.name, w.monitor, is_active)
            })
            .collect())
    }

    fn active_workspace(&self) -> Result<Option<Workspace>> {
        let ws: WorkspaceInfo = self.dispatch_json("j/activeworkspace")?;
        Ok(Some(workspace_with_focus(
            self.workspace_identity(&ws.address, ws.id),
            ws.name,
            ws.monitor,
            true,
        )))
    }

    fn switch_workspace(&self, id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("workspace {id}"),
            &format!("hl.dsp.focus({{ workspace = {} }})", go_quote(id)),
        )?;
        Ok(())
    }

    fn move_to_workspace(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("movetoworkspace {workspace_id},{}", hypr_target(window_id)),
            &format!(
                "hl.dsp.window.move({{ workspace = {}{} }})",
                go_quote(workspace_id),
                lua_target_field(window_id)
            ),
        )?;
        Ok(())
    }

    fn move_to_workspace_silent(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!(
                "movetoworkspacesilent {workspace_id},{}",
                hypr_target(window_id)
            ),
            &format!(
                "hl.dsp.window.move({{ workspace = {}, follow = false{} }})",
                go_quote(workspace_id),
                lua_target_field(window_id)
            ),
        )?;
        Ok(())
    }

    fn toggle_special_workspace(&self, name: &str) -> Result<()> {
        if name.is_empty() {
            self.dispatch_versioned(
                "togglespecialworkspace",
                "hl.dsp.workspace.toggle_special()",
            )?;
        } else {
            self.dispatch_versioned(
                &format!("togglespecialworkspace {name}"),
                &format!("hl.dsp.workspace.toggle_special({})", go_quote(name)),
            )?;
        }
        Ok(())
    }

    fn toggle_overview(&self) -> Result<()> {
        Err(axctl_ipc::IpcError::NotSupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: i64, name: &str) -> WorkspaceInfo {
        WorkspaceInfo {
            id,
            address: String::new(),
            name: name.to_string(),
            monitor: String::new(),
        }
    }

    #[test]
    fn sort_key_puts_special_last() {
        assert!(is_special_workspace(&info(-99, "special")));
        assert!(is_special_workspace(&info(-98, "special:scratchpad")));
        assert!(is_special_workspace(&info(5, "special:foo")));
        assert!(!is_special_workspace(&info(1, "1")));
        assert!(!is_special_workspace(&info(3, "3")));
    }

    #[test]
    fn active_first_order_normalizes_to_ascending() {
        // hyprctl reports the active workspace (3) first.
        let mut workspaces = vec![
            info(3, "3"),
            info(1, "1"),
            info(-99, "special"),
            info(4, "4"),
            info(2, "2"),
        ];
        sort_workspaces(&mut workspaces);
        let ids: Vec<i64> = workspaces.iter().map(|w| w.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4, -99]);
    }
}
