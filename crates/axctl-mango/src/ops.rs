//! Window/workspace/monitor/config/system operations, mirroring Go
//! `windows.go`, `workspaces.go`, `monitors.go`, `config.go`.

use std::collections::HashMap;

use axctl_ipc::error::{IpcError, Result};
use axctl_ipc::types::{Layout, LayoutSource, Layouts, Monitor, Window, Workspace};
use serde_json::{Map, Value};

use crate::client::{Mango, parse_client_id};
use crate::colors::mango_color;
use crate::types::*;

pub(crate) fn err_not_supported() -> IpcError {
    IpcError::NotSupported
}

pub(crate) fn msg_err(s: String) -> IpcError {
    IpcError::Message(s)
}

fn meta(pairs: Vec<(&str, Value)>) -> Option<Map<String, Value>> {
    let mut map = Map::new();
    for (k, v) in pairs {
        map.insert(k.to_string(), v);
    }
    Some(map)
}

pub(crate) fn window_from_mango(c: &MangoClient) -> Window {
    let ws_id = if !c.monitor.is_empty() && !c.tags.is_empty() {
        workspace_id(&c.monitor, primary_tag(&c.tags))
    } else {
        String::new()
    };
    let tags_value = if c.tags.is_empty() {
        Value::Null
    } else {
        Value::Array(c.tags.iter().map(|t| Value::from(*t)).collect())
    };
    Window {
        id: c.id.to_string(),
        title: c.title.clone(),
        app_id: c.app_id.clone(),
        workspace_id: ws_id,
        monitor_id: c.monitor.clone(),
        pid: c.pid,
        is_urgent: c.urgent.value(),
        x: c.x,
        y: c.y,
        width: c.width,
        height: c.height,
        is_focused: c.focused.value(),
        is_floating: c.floating.value(),
        is_fullscreen: c.fullscreen.value(),
        is_hidden: c.minimized.value() || c.scratchpad.value() || c.named_scratchpad.value(),
        metadata: meta(vec![
            ("is_visible", Value::Bool(c.visible.value())),
            ("foreign_toplevel_id", Value::String(c.foreign_id.clone())),
            ("tags", tags_value),
            ("maximized", Value::Bool(c.maximized.value())),
            ("global", Value::Bool(c.global.value())),
            ("overlay", Value::Bool(c.overlay.value())),
            ("fake_fullscreen", Value::Bool(c.fake_fullscreen.value())),
            ("is_group", Value::Bool(c.is_group.value())),
            ("is_group_focus", Value::Bool(c.group_focus.value())),
            ("scratchpad", Value::Bool(c.scratchpad.value())),
            ("named_scratchpad", Value::Bool(c.named_scratchpad.value())),
            ("xwayland", Value::Bool(c.xwayland.value())),
            (
                "scroller_proportion",
                serde_json::Number::from_f64(c.scroller_ratio)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
            ),
        ]),
    }
}

pub(crate) fn primary_tag(tags: &[i32]) -> i32 {
    for t in tags {
        if *t == 0 {
            return 0;
        }
    }
    for t in tags {
        if *t > 0 {
            return *t;
        }
    }
    0
}

pub(crate) fn workspace_id(monitor: &str, tag: i32) -> String {
    format!("{monitor}:{tag}")
}

pub(crate) fn mango_overview_open(active_tags: &[i32]) -> bool {
    active_tags.iter().any(|t| *t == 0)
}

impl Mango {
    pub fn list_windows(&self) -> Result<Vec<Window>> {
        let response: MangoClients = self.query("get all-clients").map_err(msg_err)?;
        Ok(response.clients.iter().map(window_from_mango).collect())
    }

    pub fn active_window(&self) -> Result<String> {
        match self.query::<MangoClient>("get focusing-client") {
            Ok(cur) => {
                if cur.id == 0 {
                    Ok(String::new())
                } else {
                    Ok(cur.id.to_string())
                }
            }
            Err(e) => {
                if e.contains("no focused client") {
                    Ok(String::new())
                } else {
                    Err(msg_err(e))
                }
            }
        }
    }

    pub(crate) fn query_client_state(&self, id: &str) -> std::result::Result<MangoClient, String> {
        parse_client_id(id)?;
        self.query(&format!("get client {id}"))
    }

    pub fn focus_window(&self, id: &str) -> Result<()> {
        self.dispatch("focusid", &[], id).map_err(msg_err)
    }

    pub fn focus_dir(&self, direction: &str) -> Result<()> {
        let dir = mango_direction(direction)?;
        self.dispatch("focusdir", &[&dir], "").map_err(msg_err)
    }

    pub fn close_window(&self, id: &str) -> Result<()> {
        self.dispatch("killclient", &[], id).map_err(msg_err)
    }

    pub fn move_window(&self, id: &str, direction: &str) -> Result<()> {
        let dir = mango_direction(direction)?;
        let c = self.query_client_state(id).map_err(msg_err)?;
        let function = if c.floating.value() {
            "smartmovewin"
        } else {
            "move_client"
        };
        self.dispatch(function, &[&dir], id).map_err(msg_err)
    }

    pub fn resize_window(&self, id: &str, width: i64, height: i64) -> Result<()> {
        let c = self.query_client_state(id).map_err(msg_err)?;
        if width < 0 || height < 0 {
            return Err(msg_err(
                "window dimensions must not be negative".to_string(),
            ));
        }
        let (mut w, mut h) = (width, height);
        if !c.floating.value() {
            w -= c.width;
            h -= c.height;
        }
        self.dispatch("resizewin", &[&w.to_string(), &h.to_string()], id)
            .map_err(msg_err)
    }

    pub fn toggle_floating(&self, id: &str) -> Result<()> {
        self.dispatch("togglefloating", &[], id).map_err(msg_err)
    }

    pub fn set_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        parse_client_id(id).map_err(msg_err)?;
        let c = self.query_client_state(id).map_err(msg_err)?;
        if c.fullscreen.value() == state {
            return Ok(());
        }
        self.dispatch("togglefullscreen", &[], id).map_err(msg_err)
    }

    pub fn set_maximized(&self, id: &str, state: bool) -> Result<()> {
        parse_client_id(id).map_err(msg_err)?;
        let c = self.query_client_state(id).map_err(msg_err)?;
        if c.maximized.value() == state {
            return Ok(());
        }
        self.dispatch("togglemaximizescreen", &[], id)
            .map_err(msg_err)
    }

    pub fn set_fake_fullscreen(&self, id: &str, state: bool) -> Result<()> {
        let c = self.query_client_state(id).map_err(msg_err)?;
        if c.fake_fullscreen.value() == state {
            return Ok(());
        }
        self.dispatch("togglefakefullscreen", &[], id)
            .map_err(msg_err)
    }

    pub fn pin_window(&self, id: &str, state: bool) -> Result<()> {
        parse_client_id(id).map_err(msg_err)?;
        let c = self.query_client_state(id).map_err(msg_err)?;
        if c.global.value() == state {
            return Ok(());
        }
        self.dispatch("toggleglobal", &[], id).map_err(msg_err)
    }

    pub fn group_nav(&self, direction: &str) -> Result<()> {
        let dir = match direction {
            "" | "f" | "r" | "next" | "forward" => "next",
            "l" | "u" | "b" | "prev" | "backward" => "prev",
            other => return Err(msg_err(format!("invalid group direction {other:?}"))),
        };
        self.dispatch("groupfocus", &[dir], "").map_err(msg_err)
    }

    pub fn set_layout_property(&self, id: &str, key: &str, value: &str) -> Result<()> {
        if key != "proportion" && key != "scroller_proportion" {
            return Err(err_not_supported());
        }
        let layouts = self.list_layouts()?;
        let mut current_layout = String::new();
        if let Some(items) = &layouts.items {
            for layout in items {
                if layout.current {
                    current_layout = layout.name.clone();
                    break;
                }
            }
        }
        if current_layout != "scroller" && current_layout != "vertical_scroller" {
            return Err(err_not_supported());
        }
        let mut client_id = id.to_string();
        if client_id.is_empty() {
            client_id = self.active_window()?;
            if client_id.is_empty() {
                return Err(msg_err(
                    "no active window for scroller proportion".to_string(),
                ));
            }
        }
        let client = self.query_client_state(&client_id).map_err(msg_err)?;
        let monitor = self.selected_monitor().map_err(msg_err)?;
        if client.monitor != monitor {
            return Err(err_not_supported());
        }
        let value_trimmed = value.trim();
        let mut proportion: f64 = value_trimmed.parse().map_err(|_| {
            msg_err(format!(
                "invalid scroller proportion {value_trimmed:?}: strconv.ParseFloat: parsing {value_trimmed:?}: invalid syntax"
            ))
        })?;
        if proportion.is_nan() || proportion.is_infinite() {
            return Err(msg_err(format!(
                "invalid scroller proportion {value_trimmed:?}"
            )));
        }
        if value_trimmed.starts_with('+') || value_trimmed.starts_with('-') {
            if client.scroller_ratio < 0.1 || client.scroller_ratio > 1.0 {
                return Err(msg_err(format!(
                    "window {client_id} has no valid scroller proportion"
                )));
            }
            proportion = client.scroller_ratio + proportion;
            proportion = proportion.max(0.1).min(1.0);
        } else if proportion < 0.1 || proportion > 1.0 {
            return Err(msg_err(format!(
                "scroller proportion {value_trimmed:?} must be between 0.1 and 1"
            )));
        }
        proportion = (proportion * 10000.0).round() / 10000.0;
        let value_str = go_format_float_f(proportion);
        self.dispatch("set_proportion", &[&value_str], &client_id)
            .map_err(msg_err)
    }

    pub fn move_window_pixel(&self, id: &str, x: i64, y: i64) -> Result<()> {
        self.dispatch("movewin", &[&x.to_string(), &y.to_string()], id)
            .map_err(msg_err)
    }

    // -- Workspaces -----------------------------------------------------

    pub fn list_workspaces(&self) -> Result<Vec<Workspace>> {
        let response: MangoAllTags = self.query("get all-tags").map_err(msg_err)?;
        let mut layout_names: HashMap<String, String> = HashMap::new();
        if let Ok(layout_response) = self.query::<MangoLayouts>("get layouts") {
            for layout in &layout_response.layouts {
                layout_names.insert(layout.symbol.clone(), layout.name.clone());
            }
        }
        let monitors: MangoMonitors = self.query("get all-monitors").map_err(msg_err)?;
        let client_response: MangoClients = self.query("get all-clients").map_err(msg_err)?;

        let mut active_tags: HashMap<String, std::collections::HashSet<i32>> = HashMap::new();
        let mut overview_open: HashMap<String, bool> = HashMap::new();
        for monitor in &monitors.monitors {
            overview_open.insert(
                monitor.name.clone(),
                mango_overview_open(&monitor.active_tags),
            );
            let set: std::collections::HashSet<i32> = monitor
                .active_tags
                .iter()
                .copied()
                .filter(|t| *t > 0)
                .collect();
            active_tags.insert(monitor.name.clone(), set);
        }
        let mut special_counts: HashMap<String, i32> = HashMap::new();
        for client in &client_response.clients {
            if client.tags.contains(&0) {
                *special_counts.entry(client.monitor.clone()).or_insert(0) += 1;
            }
        }
        let mut out: Vec<Workspace> = Vec::new();
        for group in &response.monitors {
            let active = active_tags.get(&group.monitor);
            let is_overview = overview_open.get(&group.monitor).copied().unwrap_or(false);
            for t in &group.tags {
                let mut is_active = t.active.value();
                if let Some(active_set) = active {
                    if !active_set.is_empty() && !is_overview {
                        is_active = active_set.contains(&t.index);
                    }
                }
                let layout_name = layout_names
                    .get(&t.layout)
                    .cloned()
                    .unwrap_or_else(|| t.layout.clone());
                out.push(Workspace {
                    id: workspace_id(&group.monitor, t.index),
                    name: t.index.to_string(),
                    monitor_id: group.monitor.clone(),
                    is_active,
                    is_empty: t.client_count == 0,
                    metadata: meta(vec![
                        ("index", Value::from(t.index)),
                        ("urgent", Value::Bool(t.urgent.value())),
                        ("focused", Value::Bool(is_active)),
                        ("layout", Value::String(layout_name)),
                        ("layout_symbol", Value::String(t.layout.clone())),
                    ]),
                    ..Default::default()
                });
            }
            let special_empty = special_counts.get(&group.monitor).copied().unwrap_or(0) == 0;
            out.push(Workspace {
                id: workspace_id(&group.monitor, 0),
                name: "0".to_string(),
                monitor_id: group.monitor.clone(),
                is_active: false,
                is_empty: special_empty,
                metadata: meta(vec![
                    ("index", Value::from(0)),
                    ("special", Value::Bool(true)),
                    ("focused", Value::Bool(false)),
                ]),
                ..Default::default()
            });
        }
        Ok(out)
    }

    pub fn active_workspace(&self) -> Result<Option<Workspace>> {
        let monitor = self.selected_monitor().map_err(msg_err)?;
        let workspaces = self.list_workspaces()?;
        for w in &workspaces {
            if w.monitor_id == monitor && w.is_active {
                return Ok(Some(w.clone()));
            }
        }
        Err(msg_err(format!(
            "no active workspace on monitor {monitor:?}"
        )))
    }

    pub fn switch_workspace(&self, id: &str) -> Result<()> {
        match id {
            "+1" | "r+1" => return self.dispatch("viewtoright", &[], "").map_err(msg_err),
            "-1" | "r-1" => return self.dispatch("viewtoleft", &[], "").map_err(msg_err),
            _ => {}
        }
        let (monitor, tag) = self.resolve_workspace(id).map_err(msg_err)?;
        let active = self.selected_monitor().map_err(msg_err)?;
        if monitor != active {
            return self
                .dispatch("viewcrossmon", &[&tag.to_string(), &monitor], "")
                .map_err(msg_err);
        }
        self.dispatch("view", &[&tag.to_string()], "")
            .map_err(msg_err)
    }

    pub fn move_to_workspace(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        let (monitor, tag) = self.resolve_workspace(workspace_id).map_err(msg_err)?;
        self.dispatch("tagcrossmon", &[&tag.to_string(), &monitor], window_id)
            .map_err(msg_err)
    }

    pub fn move_to_workspace_silent(&self, window_id: &str, workspace_id: &str) -> Result<()> {
        let (monitor, tag) = self.resolve_workspace(workspace_id).map_err(msg_err)?;
        let active = self.selected_monitor().map_err(msg_err)?;
        if monitor != active {
            return Err(err_not_supported());
        }
        self.dispatch("tagsilent", &[&tag.to_string()], window_id)
            .map_err(msg_err)
    }

    pub fn toggle_special_workspace(&self, name: &str) -> Result<()> {
        if !name.is_empty() {
            return Err(err_not_supported());
        }
        self.dispatch("toggle_special_tag", &[], "")
            .map_err(msg_err)
    }

    pub fn toggle_overview(&self) -> Result<()> {
        self.dispatch("toggleoverview", &[], "").map_err(msg_err)
    }

    pub(crate) fn selected_monitor(&self) -> std::result::Result<String, String> {
        let response: MangoMonitors = self.query("get all-monitors")?;
        for monitor in &response.monitors {
            if monitor.active.value() {
                return Ok(monitor.name.clone());
            }
        }
        if let Some(first) = response.monitors.first() {
            return Ok(first.name.clone());
        }
        Err("no active monitors".to_string())
    }

    fn resolve_workspace(&self, id: &str) -> std::result::Result<(String, i32), String> {
        if id.contains(':') {
            let (monitor, raw_tag) = id.split_once(':').unwrap();
            if monitor.is_empty() {
                return Err(format!("invalid workspace id {id:?}"));
            }
            let tag = parse_tag(raw_tag)?;
            return Ok((monitor.to_string(), tag));
        }
        let tag = parse_tag(id)?;
        let monitor = self.selected_monitor()?;
        Ok((monitor, tag))
    }

    // -- Monitors / layouts ---------------------------------------------

    pub fn list_monitors(&self) -> Result<Vec<Monitor>> {
        let response: MangoMonitors = self.query("get all-monitors").map_err(msg_err)?;
        let mut out = Vec::new();
        for mm in &response.monitors {
            let scale = if mm.scale > 0.0 { mm.scale } else { 1.0 };
            let active_tags_value = if mm.active_tags.is_empty() {
                Value::Null
            } else {
                Value::Array(mm.active_tags.iter().map(|t| Value::from(*t)).collect())
            };
            out.push(Monitor {
                id: mm.name.clone(),
                name: mm.name.clone(),
                width: mm.width,
                height: mm.height,
                logical_width: mm.width,
                logical_height: mm.height,
                scale,
                x: mm.x,
                y: mm.y,
                is_focused: mm.active.value(),
                metadata: meta(vec![
                    ("index", Value::from(mm.index)),
                    ("active", Value::Bool(mm.active.value())),
                    ("layout_index", Value::from(mm.layout_index)),
                    ("layout_symbol", Value::String(mm.layout_symbol.clone())),
                    (
                        "overview_open",
                        Value::Bool(mango_overview_open(&mm.active_tags)),
                    ),
                    ("active_tags", active_tags_value),
                    ("is_hdr", Value::Bool(mm.is_hdr.value())),
                    ("is_vrr", Value::Bool(mm.is_vrr.value())),
                ]),
                ..Default::default()
            });
        }
        Ok(out)
    }

    pub fn focus_monitor(&self, id: &str) -> Result<()> {
        self.dispatch("focusmon", &[id], "").map_err(msg_err)
    }

    pub fn move_to_monitor(&self, window_id: &str, monitor_id: &str) -> Result<()> {
        self.dispatch("tagmon", &[monitor_id], window_id)
            .map_err(msg_err)
    }

    pub fn set_dpms(&self, monitor_id: &str, on: bool) -> Result<()> {
        let command = if on {
            "wakeup_monitor"
        } else {
            "sleep_monitor"
        };
        self.dispatch(command, &[monitor_id], "").map_err(msg_err)
    }

    pub fn set_layout(&self, name: &str) -> Result<()> {
        if name.is_empty() || name.contains([',', ' ', '\t', '\r', '\n']) {
            return Err(msg_err(format!("invalid Mango layout name {name:?}")));
        }
        let layouts = self.list_layouts()?;
        if let Some(items) = &layouts.items {
            if !items.is_empty() && !items.iter().any(|l| l.name == name) {
                return Err(msg_err(format!("Mango layout {name:?} is not available")));
            }
        }
        self.dispatch("setlayout", &[name], "").map_err(msg_err)
    }

    pub fn list_layouts(&self) -> Result<Layouts> {
        let (response, source) = match self.query::<MangoLayouts>("get layouts") {
            Ok(r) => (r, LayoutSource::Dynamic),
            Err(_) => {
                let layouts = MANGO_KNOWN_LAYOUTS
                    .iter()
                    .map(|name| MangoLayout {
                        symbol: String::new(),
                        name: name.to_string(),
                    })
                    .collect();
                (MangoLayouts { layouts }, LayoutSource::Static)
            }
        };
        let active = self.mango_active_layout_index();
        let items: Vec<Layout> = response
            .layouts
            .iter()
            .enumerate()
            .map(|(i, layout)| Layout {
                name: layout.name.clone(),
                current: i as i32 == active,
                source: Some(source),
            })
            .collect();
        Ok(Layouts {
            items: Some(items),
            active: String::new(),
            compositor: "mango".to_string(),
            source,
        })
    }

    fn mango_active_layout_index(&self) -> i32 {
        let Ok(response) = self.query::<MangoMonitors>("get all-monitors") else {
            return -1;
        };
        for monitor in &response.monitors {
            if monitor.active.value() {
                return monitor.layout_index;
            }
        }
        response
            .monitors
            .first()
            .map(|m| m.layout_index)
            .unwrap_or(-1)
    }

    // -- Config / system --------------------------------------------------

    pub fn set_config(&self, key: &str, value: &Value) -> Result<()> {
        let v = mango_value_string(value);
        match key {
            "gaps.inner" => {
                self.set_option("gap_inner_horizontal", &v)?;
                self.set_option("gap_inner_vertical", &v)
            }
            "gaps.outer" => {
                self.set_option("gap_outer_horizontal", &v)?;
                self.set_option("gap_outer_vertical", &v)
            }
            "border.width" => self.set_option("border_px", &v),
            "border.active_color" => self.set_option("focus_color", &mango_color(&v)),
            "border.inactive_color" => self.set_option("border_color", &mango_color(&v)),
            "border.rounding" | "rounding" | "border_radius" => {
                self.set_option("border_radius", &v)
            }
            "opacity.active" => self.set_option("focused_opacity", &v),
            "opacity.inactive" => self.set_option("unfocused_opacity", &v),
            "blur.enabled" => self.set_option("blur", &v),
            "blur.size" => self.set_option("blur_params_radius", &v),
            "blur.passes" => self.set_option("blur_params_num_passes", &v),
            "blur.brightness" => self.set_option("blur_params_brightness", &v),
            "blur.contrast" => self.set_option("blur_params_contrast", &v),
            "blur.saturation" => self.set_option("blur_params_saturation", &v),
            "shadows" | "shadow.enabled" => self.set_option("shadows", &v),
            "shadow.size" => self.set_option("shadows_size", &v),
            "shadow.color" => self.set_option("shadows_color", &mango_color(&v)),
            "animations.enabled" => self.set_option("animations", &v),
            _ => Err(err_not_supported()),
        }
    }

    fn set_option(&self, key: &str, value: &str) -> Result<()> {
        if key.is_empty() || key.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
            return Err(msg_err("invalid Mango option".to_string()));
        }
        self.dispatch("setoption", &[key, value], "")
            .map_err(msg_err)
    }

    pub fn reload_config(&self) -> Result<()> {
        let r = self.dispatch("reload_config", &[], "").map_err(msg_err);
        r
    }

    pub fn get_cursor_position(&self) -> Result<(i64, i64)> {
        let cur: MangoCursorPos = self.query("get cursorpos").map_err(msg_err)?;
        Ok((cur.x.round() as i64, cur.y.round() as i64))
    }

    pub fn execute(&self, command: &str) -> Result<()> {
        if command.trim().is_empty() {
            return Err(msg_err("command is required".to_string()));
        }
        self.dispatch("spawn_shell", &[command], "")
            .map_err(msg_err)
    }

    pub fn exit(&self) -> Result<()> {
        self.dispatch("quit", &[], "").map_err(msg_err)
    }

    pub fn switch_keyboard_layout(&self, action: &str) -> Result<()> {
        if action.is_empty() || action.eq_ignore_ascii_case("next") {
            return self
                .dispatch("switch_keyboard_layout", &["0"], "")
                .map_err(msg_err);
        }
        if action.eq_ignore_ascii_case("prev") || action.eq_ignore_ascii_case("previous") {
            return Err(err_not_supported());
        }
        let index: i64 = action
            .parse()
            .map_err(|_| msg_err(format!("invalid keyboard layout action {action:?}")))?;
        if !(1..=100).contains(&index) {
            return Err(msg_err(format!(
                "invalid keyboard layout action {action:?}"
            )));
        }
        self.dispatch("switch_keyboard_layout", &[&index.to_string()], "")
            .map_err(msg_err)
    }

    pub fn set_keyboard_layouts(&self, layouts: &str, variants: &str) -> Result<()> {
        if layouts.contains(['\r', '\n']) || variants.contains(['\r', '\n']) {
            return Err(msg_err(
                "keyboard layouts and variants cannot contain newlines".to_string(),
            ));
        }
        self.set_option("xkb_rules_layout", layouts)?;
        self.set_option("xkb_rules_variant", variants)
    }
}

pub const MANGO_KNOWN_LAYOUTS: [&str; 14] = [
    "tile",
    "scroller",
    "grid",
    "monocle",
    "deck",
    "center_tile",
    "vertical_scroller",
    "vertical_tile",
    "vertical_grid",
    "vertical_deck",
    "right_tile",
    "dwindle",
    "fair",
    "vertical_fair",
];

pub(crate) fn mango_direction(direction: &str) -> Result<String> {
    let dir = match direction {
        "l" => "left",
        "r" => "right",
        "u" => "up",
        "d" => "down",
        other => other,
    };
    match dir {
        "left" | "right" | "up" | "down" => Ok(dir.to_string()),
        _ => Err(msg_err(format!("invalid direction {direction:?}"))),
    }
}

fn parse_tag(raw: &str) -> std::result::Result<i32, String> {
    match raw.parse::<i32>() {
        Ok(tag) if (0..=31).contains(&tag) => Ok(tag),
        _ => Err(format!("invalid Mango tag {raw:?}")),
    }
}

pub fn mango_value_string(value: &Value) -> String {
    match value {
        Value::Bool(true) => "1".to_string(),
        Value::Bool(false) => "0".to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else if let Some(f) = n.as_f64() {
                go_format_float_f(f)
            } else {
                n.to_string()
            }
        }
        Value::Null => "<nil>".to_string(),
        other => other.to_string(),
    }
}

pub fn go_format_float_f(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() <= 9.0e15 {
        format!("{}", v as i64)
    } else {
        let s = format!("{v}");
        if s.contains('e') || s.contains('E') {
            let mut fixed = format!("{v:.15}");
            while fixed.contains('.') && fixed.ends_with('0') {
                fixed.pop();
            }
            if fixed.ends_with('.') {
                fixed.pop();
            }
            fixed
        } else {
            s
        }
    }
}
