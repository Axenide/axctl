use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use axctl_ipc::{
    Layout, LayoutManager, LayoutSource, Layouts, Monitor, MonitorManager, Result,
    logical_size_from_physical,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::Hyprland;
use crate::transport::{go_quote, hypr_target, lua_target_field};

#[derive(Default, Deserialize)]
struct WorkspaceRef {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    address: String,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct MonitorInfo {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
    #[serde(default, rename = "refreshRate")]
    refresh_rate: f64,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    scale: f64,
    #[serde(default)]
    x: i64,
    #[serde(default)]
    y: i64,
    #[serde(default)]
    transform: i64,
    #[serde(default, rename = "activeWorkspace")]
    active_workspace: WorkspaceRef,
    #[serde(default, rename = "specialWorkspace")]
    special_workspace: WorkspaceRef,
}

impl MonitorManager for Hyprland {
    fn list_monitors(&self) -> Result<Vec<Monitor>> {
        let monitors: Vec<MonitorInfo> = self.dispatch_json("j/monitors")?;
        Ok(monitors
            .into_iter()
            .map(|m| {
                let active_id =
                    self.workspace_identity(&m.active_workspace.address, m.active_workspace.id);
                let mut visible_id = active_id.clone();
                if crate::transport::special_workspace_open(
                    &m.special_workspace.name,
                    &m.special_workspace.address,
                    m.special_workspace.id,
                ) {
                    visible_id = self
                        .workspace_identity(&m.special_workspace.address, m.special_workspace.id);
                }
                let (logical_width, logical_height) =
                    logical_size_from_physical(m.width, m.height, m.scale);
                let mut metadata = Map::new();
                metadata.insert("visible_workspace".into(), Value::String(visible_id));
                metadata.insert("transform".into(), Value::from(m.transform));
                Monitor {
                    id: format!("{}", m.id),
                    name: m.name,
                    description: String::new(),
                    width: m.width,
                    height: m.height,
                    logical_width,
                    logical_height,
                    refresh_rate: m.refresh_rate,
                    scale: m.scale,
                    x: m.x,
                    y: m.y,
                    active_workspace_id: active_id,
                    is_focused: m.focused,
                    metadata: Some(metadata),
                }
            })
            .collect())
    }

    fn focus_monitor(&self, id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("focusmonitor {id}"),
            &format!("hl.dsp.focus({{ monitor = {} }})", go_quote(id)),
        )?;
        Ok(())
    }

    fn move_to_monitor(&self, window_id: &str, monitor_id: &str) -> Result<()> {
        self.dispatch_versioned(
            &format!("movewindowmon {monitor_id},{}", hypr_target(window_id)),
            &format!(
                "hl.dsp.window.move({{ monitor = {}{} }})",
                go_quote(monitor_id),
                lua_target_field(window_id)
            ),
        )?;
        Ok(())
    }

    fn set_dpms(&self, monitor_id: &str, on: bool) -> Result<()> {
        let state = if on { "on" } else { "off" };
        if !monitor_id.is_empty() {
            self.dispatch_versioned(
                &format!("dpms {state} {monitor_id}"),
                &format!(
                    "hl.dsp.dpms({{ action = {}, monitor = {} }})",
                    go_quote(state),
                    go_quote(monitor_id)
                ),
            )?;
        } else {
            self.dispatch_versioned(
                &format!("dpms {state}"),
                &format!("hl.dsp.dpms({{ action = {} }})", go_quote(state)),
            )?;
        }
        Ok(())
    }
}

const BUILT_IN_LAYOUTS: &[&str] = &["dwindle", "master", "scrolling", "monocle"];

fn names_to_layouts(names: &[String]) -> Vec<Layout> {
    names
        .iter()
        .map(|n| n.trim())
        .filter(|n| !n.is_empty())
        .map(|n| Layout {
            name: n.to_string(),
            ..Default::default()
        })
        .collect()
}

fn parse_layouts_text(text: &str) -> Vec<Layout> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut name = line.trim();
        if let Some(idx) = name.find(' ') {
            if idx > 0 {
                name = &name[..idx];
            }
        }
        if name.is_empty() || !seen.insert(name.to_string()) {
            continue;
        }
        out.push(Layout {
            name: name.to_string(),
            ..Default::default()
        });
    }
    out
}

fn run_hyprctl_with_timeout(arg: &str) -> Option<std::process::Output> {
    let mut child = Command::new("hyprctl")
        .arg(arg)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return None,
        }
    }
    child.wait_with_output().ok()
}

fn hyprctl_subprocess_layouts() -> Option<Vec<String>> {
    // Mirrors the Go fallback loop, which tries `hyprctl -j` and then
    // `hyprctl layouts` as separate single-argument invocations.
    for arg in ["-j", "layouts"] {
        let Some(output) = run_hyprctl_with_timeout(arg) else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let text = text.trim();
        if text.is_empty() || text.starts_with("unknown") {
            continue;
        }
        if text.starts_with('[') {
            if let Ok(names) = serde_json::from_str::<Vec<String>>(text) {
                return Some(names);
            }
        }
        return Some(
            parse_layouts_text(text)
                .into_iter()
                .map(|l| l.name)
                .collect(),
        );
    }
    None
}

#[derive(Deserialize)]
struct GetOptionPayload {
    #[serde(default, rename = "str")]
    string: String,
}

impl Hyprland {
    fn fetch_layouts(&self) -> (Vec<Layout>, LayoutSource) {
        if let Ok(resp) = self.dispatch("j/layouts") {
            let trimmed = resp.trim();
            if trimmed.starts_with('[') {
                if let Ok(names) = serde_json::from_str::<Vec<String>>(trimmed) {
                    return (names_to_layouts(&names), LayoutSource::Dynamic);
                }
            }
        }
        if let Ok(resp) = self.dispatch("layouts") {
            let trimmed = resp.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("unknown") {
                return (parse_layouts_text(trimmed), LayoutSource::Dynamic);
            }
        }
        if let Some(names) = hyprctl_subprocess_layouts() {
            if !names.is_empty() {
                return (names_to_layouts(&names), LayoutSource::Dynamic);
            }
        }
        (
            names_to_layouts(
                &BUILT_IN_LAYOUTS
                    .iter()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>(),
            ),
            LayoutSource::Static,
        )
    }

    fn fetch_active_layout(&self) -> String {
        let Ok(resp) = self.dispatch("j/getoption general:layout") else {
            return String::new();
        };
        if let Ok(payload) = serde_json::from_str::<GetOptionPayload>(&resp) {
            return payload.string;
        }
        if let Ok(value) = serde_json::from_str::<Value>(&resp) {
            if let Some(s) = value.get("str").and_then(Value::as_str) {
                return s.to_string();
            }
        }
        String::new()
    }
}

impl LayoutManager for Hyprland {
    fn set_layout(&self, name: &str) -> Result<()> {
        self.dispatch(&format!(
            "eval hl.config({{ general = {{ layout = {} }} }})",
            go_quote(name)
        ))?;
        Ok(())
    }

    fn list_layouts(&self) -> Result<Layouts> {
        let (mut items, source) = self.fetch_layouts();
        let current = self.fetch_active_layout();
        for item in &mut items {
            if item.name == current {
                item.current = true;
            }
            item.source = Some(source);
        }
        Ok(Layouts {
            items: Some(items),
            active: String::new(),
            compositor: "hyprland".to_string(),
            source,
        })
    }
}
