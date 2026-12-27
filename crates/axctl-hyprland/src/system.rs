use axctl_ipc::{Capabilities, Result, SystemManager};
use serde::Deserialize;

use super::Hyprland;
use crate::transport::go_quote;

#[derive(Deserialize)]
struct CursorPos {
    #[serde(default)]
    x: i64,
    #[serde(default)]
    y: i64,
}

impl SystemManager for Hyprland {
    fn execute(&self, command: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("exec {command}"),
            &format!("hl.dsp.exec_cmd({})", go_quote(command)),
        )?;
        Ok(())
    }

    fn exit(&self) -> Result<()> {
        self.dispatch_versioned("exit", "hl.dsp.exit()")?;
        Ok(())
    }

    fn get_cursor_position(&self) -> Result<(i64, i64)> {
        let pos: CursorPos = self.dispatch_json("j/cursorpos")?;
        Ok((pos.x, pos.y))
    }

    fn switch_keyboard_layout(&self, action: &str) -> Result<()> {
        self.dispatch(&format!("switchxkblayout current {action}"))?;
        Ok(())
    }

    fn set_keyboard_layouts(&self, layouts: &str, variants: &str) -> Result<()> {
        self.dispatch(&format!("keyword input:kb_layout {layouts}"))?;
        if !variants.is_empty() {
            self.dispatch(&format!("keyword input:kb_variant {variants}"))?;
        } else {
            let _ = self.dispatch("keyword input:kb_variant ");
        }
        Ok(())
    }
}

impl axctl_ipc::CapabilityProvider for Hyprland {
    fn get_capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            blur: true,
            shadows: true,
            animations: true,
            rounded_corners: true,
            workspaces_supported: true,
            windows_supported: true,
            layout_introspection: true,
            layout_set_supported: true,
            blind_state_toggles: false,
            live_config_get: true,
        })
    }
}
