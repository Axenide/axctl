use axctl_ipc::{IpcError, Result, Window, WindowManager};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::Hyprland;
use crate::transport::{go_quote, hypr_target, lua_direction, lua_target_field};

#[derive(Deserialize)]
struct ClientInfo {
    #[serde(default)]
    address: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    fullscreen: i64,
    #[serde(default, rename = "fullscreenClient")]
    fullscreen_client: i64,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    monitor: i64,
    #[serde(default)]
    at: Vec<i64>,
    #[serde(default)]
    size: Vec<i64>,
    #[serde(default)]
    workspace: ClientWorkspace,
}

#[derive(Default, Deserialize)]
struct ClientWorkspace {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    address: String,
}

#[derive(Deserialize)]
struct ActiveWindowInfo {
    #[serde(default)]
    address: String,
}

impl Hyprland {
    fn at(&self, v: &[i64], idx: usize) -> i64 {
        v.get(idx).copied().unwrap_or(0)
    }
}

impl WindowManager for Hyprland {
    fn list_windows(&self) -> Result<Vec<Window>> {
        let resp = self.dispatch("j/clients")?;
        if resp.is_empty() || resp == "[]" {
            return Ok(Vec::new());
        }
        let clients: Vec<ClientInfo> = match serde_json::from_str(&resp) {
            Ok(clients) => clients,
            Err(err) => {
                println!("[Hyprland] Unmarshal error: {err} | Raw: {resp}");
                return Err(IpcError::Message(err.to_string()));
            }
        };
        Ok(clients
            .into_iter()
            .map(|c| {
                let mut metadata = Map::new();
                metadata.insert("pinned".into(), Value::Bool(c.pinned));
                Window {
                    id: c.address.clone(),
                    title: c.title.clone(),
                    app_id: c.class.clone(),
                    workspace_id: self.workspace_identity(&c.workspace.address, c.workspace.id),
                    monitor_id: format!("{}", c.monitor),
                    is_focused: false,
                    is_floating: c.floating,
                    // Only true fullscreen counts: internal 2 covers fake
                    // fullscreen too, while fullscreenClient is 2 only
                    // when the client was actually told.
                    is_fullscreen: c.fullscreen == 2 && c.fullscreen_client == 2,
                    is_hidden: false,
                    x: self.at(&c.at, 0),
                    y: self.at(&c.at, 1),
                    width: self.at(&c.size, 0),
                    height: self.at(&c.size, 1),
                    metadata: Some(metadata),
                    ..Default::default()
                }
            })
            .collect())
    }

    fn active_window(&self) -> Result<String> {
        let active: ActiveWindowInfo = self.dispatch_json("j/activewindow")?;
        Ok(active.address)
    }

    fn focus_window(&self, id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("focuswindow {}", hypr_target(id)),
            &format!(
                "hl.dsp.focus({{ window = {} }})",
                go_quote(&hypr_target(id))
            ),
        )?;
        Ok(())
    }

    fn focus_dir(&self, direction: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("movefocus {direction}"),
            &format!(
                "hl.dsp.focus({{ direction = {} }})",
                go_quote(lua_direction(direction))
            ),
        )?;
        Ok(())
    }

    fn close_window(&self, id: &str) -> Result<()> {
        let target = hypr_target(id);
        let lua = if target.is_empty() {
            "hl.dsp.window.close()".to_string()
        } else {
            format!("hl.dsp.window.close({{ window = {} }})", go_quote(&target))
        };
        self.dispatch_versioned(&format!("closewindow {target}"), &lua)?;
        Ok(())
    }

    fn move_window(&self, id: &str, direction: &str) -> Result<()> {
        let arg = if id.is_empty() {
            direction.to_string()
        } else {
            format!("{direction},{}", hypr_target(id))
        };
        self.dispatch_versioned(
            &format!("movewindow {arg}"),
            &format!(
                "hl.dsp.window.move({{ direction = {}{} }})",
                go_quote(lua_direction(direction)),
                lua_target_field(id)
            ),
        )?;
        Ok(())
    }

    fn resize_window(&self, id: &str, width: i64, height: i64) -> Result<()> {
        self.dispatch_versioned(
            &format!(
                "resizewindowpixel exact {width} {height},{}",
                hypr_target(id)
            ),
            &format!(
                "hl.dsp.window.resize({{ x = {width}, y = {height}{} }})",
                lua_target_field(id)
            ),
        )?;
        Ok(())
    }

    fn toggle_floating(&self, id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("togglefloating {}", hypr_target(id)),
            &format!(
                "hl.dsp.window.float({{ action = \"toggle\"{} }})",
                lua_target_field(id)
            ),
        )?;
        Ok(())
    }

    fn set_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        let windows = self.list_windows()?;
        let target_id = if id.is_empty() {
            self.active_window().unwrap_or_default()
        } else {
            id.to_string()
        };
        let is_fullscreen = windows
            .iter()
            .find(|w| w.id == target_id)
            .map(|w| w.is_fullscreen)
            .unwrap_or(false);
        if is_fullscreen != state {
            self.dispatch_versioned(
                "fullscreen 0",
                "hl.dsp.window.fullscreen({ mode = \"fullscreen\", action = \"toggle\" })",
            )?;
        }
        Ok(())
    }

    fn set_maximized(&self, id: &str, state: bool) -> Result<()> {
        let _ = id;
        let val = if state { "1" } else { "0" };
        let action = if state { "set" } else { "unset" };
        self.dispatch_versioned(
            &format!("fullscreen {val}"),
            &format!(
                "hl.dsp.window.fullscreen({{ mode = \"maximized\", action = {} }})",
                go_quote(action)
            ),
        )?;
        Ok(())
    }

    fn set_fake_fullscreen(&self, id: &str, _state: bool) -> Result<()> {
        if !self.supports_lua_dispatchers() {
            return Err(IpcError::NotSupported);
        }
        self.dispatch(&format!(
            "dispatch hl.dsp.window.fullscreen_state({{ internal = 0, client = 2, action = \"toggle\"{} }})",
            lua_target_field(id)
        ))?;
        Ok(())
    }

    fn pin_window(&self, id: &str, _state: bool) -> Result<()> {
        self.dispatch_versioned(
            &format!("pin {}", hypr_target(id)),
            &format!(
                "hl.dsp.window.pin({{ action = \"toggle\"{} }})",
                lua_target_field(id)
            ),
        )?;
        Ok(())
    }

    fn toggle_group(&self, _id: &str) -> Result<()> {
        self.dispatch_versioned("togglegroup", "hl.dsp.group.toggle()")?;
        Ok(())
    }

    fn group_nav(&self, direction: &str) -> Result<()> {
        let dir = if matches!(direction, "l" | "u" | "b") {
            "b"
        } else {
            "f"
        };
        let lua_dir = if dir == "b" { "prev" } else { "next" };
        self.dispatch_versioned(
            &format!("changegroupactive {dir}"),
            &format!("hl.dsp.group.{lua_dir}()"),
        )?;
        Ok(())
    }

    fn set_layout_property(&self, _id: &str, _key: &str, _value: &str) -> Result<()> {
        Err(IpcError::NotSupported)
    }

    fn move_window_pixel(&self, id: &str, x: i64, y: i64) -> Result<()> {
        self.dispatch_versioned(
            &format!("movewindowpixel exact {x} {y},{}", hypr_target(id)),
            &format!(
                "hl.dsp.window.move({{ x = {x}, y = {y}{} }})",
                lua_target_field(id)
            ),
        )?;
        Ok(())
    }
}
