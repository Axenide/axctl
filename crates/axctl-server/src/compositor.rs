use axctl_ipc::{Layout, LayoutSource, Layouts};
use axctl_protocol::{ERR_NO_COMPOSITOR, raw_value};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};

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

fn resolve_id(ctx: &HandlerCtx, id: &str) -> String {
    if !id.is_empty() {
        return id.to_string();
    }
    match &ctx.bundle.windows {
        Some(windows) => windows.active_window().unwrap_or_default(),
        None => String::new(),
    }
}

fn go_quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

type HandlerResult = Result<Option<Box<RawValue>>, String>;

fn ok() -> HandlerResult {
    Ok(None)
}

fn err_string(e: axctl_ipc::IpcError) -> String {
    e.to_string()
}

#[derive(Default, Deserialize)]
struct IdParams {
    #[serde(default)]
    id: String,
}

#[derive(Default, Deserialize)]
struct DirectionParams {
    #[serde(default)]
    direction: String,
}

#[derive(Default, Deserialize)]
struct MoveParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    direction: String,
}

#[derive(Default, Deserialize)]
struct ResizeParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    width: i64,
    #[serde(default)]
    height: i64,
}

#[derive(Default, Deserialize)]
struct StateParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    state: bool,
}

#[derive(Default, Deserialize)]
struct LayoutPropParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    value: String,
}

#[derive(Default, Deserialize)]
struct MovePixelParams {
    #[serde(default)]
    id: String,
    #[serde(default)]
    x: i64,
    #[serde(default)]
    y: i64,
}

#[derive(Default, Deserialize)]
struct MoveToWorkspaceParams {
    #[serde(default)]
    window_id: String,
    #[serde(default)]
    workspace_id: String,
}

#[derive(Default, Deserialize)]
struct NameParams {
    #[serde(default)]
    name: String,
}

#[derive(Default, Deserialize)]
struct MonitorMoveParams {
    #[serde(default)]
    window_id: String,
    #[serde(default)]
    monitor_id: String,
}

#[derive(Default, Deserialize)]
struct SetDpmsParams {
    #[serde(default)]
    monitor_id: String,
    #[serde(default)]
    on: bool,
}

#[derive(Serialize)]
struct ActiveId {
    id: String,
}

pub struct WindowHandler;

impl CategoryHandler for WindowHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        match action {
            "List" => Ok(Some(raw_value(&ctx.cache.get_windows()))),
            "Active" => {
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                let id = windows.active_window().map_err(err_string)?;
                Ok(Some(raw_value(&ActiveId { id })))
            }
            "Focus" => {
                let p: IdParams = decode(params)?;
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.focus_window(&p.id).map_err(err_string)?;
                ok()
            }
            "FocusDir" => {
                let p: DirectionParams = decode(params)?;
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.focus_dir(&p.direction).map_err(err_string)?;
                ok()
            }
            "Close" => {
                let p: IdParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.close_window(&id).map_err(err_string)?;
                ok()
            }
            "Move" => {
                let p: MoveParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.move_window(&id, &p.direction).map_err(err_string)?;
                ok()
            }
            "Resize" => {
                let p: ResizeParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows
                    .resize_window(&id, p.width, p.height)
                    .map_err(err_string)?;
                ok()
            }
            "ToggleFloating" => {
                let p: IdParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.toggle_floating(&id).map_err(err_string)?;
                ok()
            }
            "Fullscreen" => {
                let p: StateParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.set_fullscreen(&id, p.state).map_err(err_string)?;
                ok()
            }
            "Maximize" => {
                let p: StateParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.set_maximized(&id, p.state).map_err(err_string)?;
                ok()
            }
            "FakeFullscreen" => {
                let p: StateParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows
                    .set_fake_fullscreen(&id, p.state)
                    .map_err(err_string)?;
                ok()
            }
            "Pin" => {
                let p: StateParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.pin_window(&id, p.state).map_err(err_string)?;
                ok()
            }
            "ToggleGroup" => {
                let p: IdParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.toggle_group(&id).map_err(err_string)?;
                ok()
            }
            "GroupNav" => {
                let p: DirectionParams = decode(params)?;
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows.group_nav(&p.direction).map_err(err_string)?;
                ok()
            }
            "LayoutProp" => {
                let p: LayoutPropParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows
                    .set_layout_property(&id, &p.key, &p.value)
                    .map_err(err_string)?;
                ok()
            }
            "MovePixel" => {
                let p: MovePixelParams = decode(params)?;
                let id = resolve_id(ctx, &p.id);
                let windows = ctx
                    .bundle
                    .windows
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                windows
                    .move_window_pixel(&id, p.x, p.y)
                    .map_err(err_string)?;
                ok()
            }
            "MoveToWorkspaceSilent" => {
                let p: MoveToWorkspaceParams = decode(params)?;
                let id = resolve_id(ctx, &p.window_id);
                let workspaces = ctx
                    .bundle
                    .workspaces
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                workspaces
                    .move_to_workspace_silent(&id, &p.workspace_id)
                    .map_err(err_string)?;
                ok()
            }
            _ => Err("method not found".to_string()),
        }
    }
}

pub struct WorkspaceHandler;

impl CategoryHandler for WorkspaceHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        match action {
            "List" => Ok(Some(raw_value(&ctx.cache.get_workspaces()))),
            "Active" => {
                let workspaces = ctx
                    .bundle
                    .workspaces
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                let ws = workspaces.active_workspace().map_err(err_string)?;
                Ok(Some(match ws {
                    Some(ws) => raw_value(&ws),
                    None => raw_value(&Value::Null),
                }))
            }
            "Switch" => {
                let p: IdParams = decode(params)?;
                let workspaces = ctx
                    .bundle
                    .workspaces
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                workspaces.switch_workspace(&p.id).map_err(err_string)?;
                ok()
            }
            "MoveTo" => {
                let p: MoveToWorkspaceParams = decode(params)?;
                let id = resolve_id(ctx, &p.window_id);
                let workspaces = ctx
                    .bundle
                    .workspaces
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                workspaces
                    .move_to_workspace(&id, &p.workspace_id)
                    .map_err(err_string)?;
                ok()
            }
            "ToggleSpecial" => {
                let p: NameParams = decode(params)?;
                let workspaces = ctx
                    .bundle
                    .workspaces
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                workspaces
                    .toggle_special_workspace(&p.name)
                    .map_err(err_string)?;
                ok()
            }
            _ => Err("method not found".to_string()),
        }
    }
}

pub struct MonitorHandler;

impl CategoryHandler for MonitorHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        match action {
            "List" => Ok(Some(raw_value(&ctx.cache.get_monitors()))),
            "Focus" => {
                let p: IdParams = decode(params)?;
                let monitors = ctx
                    .bundle
                    .monitors
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                monitors.focus_monitor(&p.id).map_err(err_string)?;
                ok()
            }
            "MoveTo" => {
                let p: MonitorMoveParams = decode(params)?;
                let id = resolve_id(ctx, &p.window_id);
                let monitors = ctx
                    .bundle
                    .monitors
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                monitors
                    .move_to_monitor(&id, &p.monitor_id)
                    .map_err(err_string)?;
                ok()
            }
            "SetDpms" => {
                let p: SetDpmsParams = decode(params)?;
                let monitors = ctx
                    .bundle
                    .monitors
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                monitors.set_dpms(&p.monitor_id, p.on).map_err(err_string)?;
                ok()
            }
            _ => Err("method not found".to_string()),
        }
    }
}

fn list_layouts(ctx: &HandlerCtx) -> Result<Layouts, String> {
    let layouts = ctx
        .bundle
        .layouts
        .as_ref()
        .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
    let backend = layouts.list_layouts().map_err(err_string)?;
    let items = backend.items.unwrap_or_default();
    let mut active = String::new();
    let mut source = LayoutSource::Dynamic;
    for item in &items {
        if item.current {
            active = item.name.clone();
        }
        if item.source == Some(LayoutSource::Static) {
            source = LayoutSource::Static;
        }
    }
    Ok(Layouts {
        items: Some(items),
        active,
        compositor: ctx.bundle.backend_name(),
        source,
    })
}

fn backend_layout_items(ctx: &HandlerCtx) -> Result<Vec<Layout>, String> {
    let layouts = ctx
        .bundle
        .layouts
        .as_ref()
        .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
    let backend = layouts.list_layouts().map_err(err_string)?;
    Ok(backend.items.unwrap_or_default())
}

fn current_layout(ctx: &HandlerCtx) -> Result<Layout, String> {
    let items = backend_layout_items(ctx)?;
    for item in &items {
        if item.current {
            return Ok(item.clone());
        }
    }
    items
        .first()
        .cloned()
        .ok_or_else(|| "no layouts available".to_string())
}

fn cycle_layout(ctx: &HandlerCtx, direction: i32, wrap: Option<bool>) -> Result<Layout, String> {
    let mut items = backend_layout_items(ctx)?;
    if items.is_empty() {
        return Err("no layouts available".to_string());
    }
    let current_idx = items
        .iter()
        .position(|i| i.current)
        .map(|i| i as i32)
        .unwrap_or(-1);
    let do_wrap = wrap.unwrap_or(true);
    let len = items.len() as i32;
    let mut next_idx = current_idx + direction;
    if next_idx < 0 {
        if do_wrap {
            next_idx = len - 1;
        } else if current_idx >= 0 {
            return Ok(items[current_idx as usize].clone());
        } else {
            next_idx = 0;
        }
    }
    if next_idx >= len {
        if do_wrap {
            next_idx = 0;
        } else if current_idx >= 0 {
            return Ok(items[current_idx as usize].clone());
        } else {
            next_idx = len - 1;
        }
    }
    let target = items[next_idx as usize].clone();
    let layouts = ctx
        .bundle
        .layouts
        .as_ref()
        .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
    layouts.set_layout(&target.name).map_err(err_string)?;
    for item in items.iter_mut() {
        item.current = item.name == target.name;
    }
    // Go returns the pre-mutation copy: Current reflects the old state.
    Ok(target)
}

#[derive(Default, Deserialize)]
struct WrapParams {
    #[serde(default)]
    wrap: Option<bool>,
}

pub struct LayoutHandler;

impl CategoryHandler for LayoutHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        match action {
            "List" => Ok(Some(raw_value(&list_layouts(ctx)?))),
            "Set" => {
                let p: NameParams = decode(params)?;
                if p.name.is_empty() {
                    return Err("layout name is required".to_string());
                }
                let layouts = ctx
                    .bundle
                    .layouts
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                if let Ok(backend) = layouts.list_layouts() {
                    let items = backend.items.unwrap_or_default();
                    if !items.is_empty() && !items.iter().any(|i| i.name == p.name) {
                        return Err(format!(
                            "layout {} is not available; use Layout.List to see options",
                            go_quote(&p.name)
                        ));
                    }
                }
                layouts.set_layout(&p.name).map_err(err_string)?;
                ok()
            }
            "Current" => Ok(Some(raw_value(&current_layout(ctx)?))),
            "Next" | "Prev" => {
                let p: WrapParams = decode(params)?;
                let direction = if action == "Prev" { -1 } else { 1 };
                Ok(Some(raw_value(&cycle_layout(ctx, direction, p.wrap)?)))
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[derive(Default, Deserialize)]
struct CommandParams {
    #[serde(default)]
    command: String,
}

#[derive(Default, Deserialize)]
struct ActionParams {
    #[serde(default)]
    action: String,
}

#[derive(Default, Deserialize)]
struct KeyboardLayoutsParams {
    #[serde(default)]
    layouts: String,
    #[serde(default)]
    variants: String,
}

#[derive(Serialize)]
struct CursorPosition {
    x: i64,
    y: i64,
}

#[derive(Serialize)]
struct EmptyKeymonStatus {
    open: bool,
    binds: std::collections::BTreeMap<String, String>,
    devices: Vec<String>,
    errors: std::collections::BTreeMap<String, String>,
}

pub struct SystemHandler;

impl CategoryHandler for SystemHandler {
    fn handle(&self, ctx: &HandlerCtx, action: &str, params: Option<&RawValue>) -> HandlerResult {
        match action {
            "Execute" => {
                let p: CommandParams = decode(params)?;
                let system = ctx
                    .bundle
                    .system
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                system.execute(&p.command).map_err(err_string)?;
                ok()
            }
            "GetCursorPosition" => {
                let system = ctx
                    .bundle
                    .system
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                let (x, y) = system.get_cursor_position().map_err(err_string)?;
                Ok(Some(raw_value(&CursorPosition { x, y })))
            }
            "GetCapabilities" => {
                let caps = ctx
                    .bundle
                    .capabilities
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                Ok(Some(raw_value(
                    &caps.get_capabilities().map_err(err_string)?,
                )))
            }
            "GetCompositor" => Ok(Some(raw_value(&ctx.bundle.backend_name()))),
            "KeymonStatus" => {
                let probe = ctx.keymon_status.as_ref();
                match probe {
                    Some(probe) => Ok(Some(probe.status_json())),
                    None => Ok(Some(raw_value(&EmptyKeymonStatus {
                        open: false,
                        binds: Default::default(),
                        devices: Vec::new(),
                        errors: Default::default(),
                    }))),
                }
            }
            "Exit" => {
                let system = ctx
                    .bundle
                    .system
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                system.exit().map_err(err_string)?;
                ok()
            }
            "SwitchKeyboardLayout" => {
                let mut p: ActionParams = decode(params)?;
                if p.action.is_empty() {
                    p.action = "next".to_string();
                }
                let system = ctx
                    .bundle
                    .system
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                system
                    .switch_keyboard_layout(&p.action)
                    .map_err(err_string)?;
                ok()
            }
            "SetKeyboardLayouts" => {
                let p: KeyboardLayoutsParams = decode(params)?;
                let system = ctx
                    .bundle
                    .system
                    .as_ref()
                    .ok_or_else(|| ERR_NO_COMPOSITOR.to_string())?;
                system
                    .set_keyboard_layouts(&p.layouts, &p.variants)
                    .map_err(err_string)?;
                ok()
            }
            _ => Err("method not found".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axctl_ipc::{StateCache, Window, Workspace};
    use axctl_ipc_mock::MockCompositor;
    use serde_json::value::RawValue;
    use std::sync::RwLock;

    fn raw(json: &str) -> Box<RawValue> {
        RawValue::from_string(json.to_string()).unwrap()
    }

    fn ctx_for(mock: &MockCompositor) -> HandlerCtx {
        let cache = Arc::new(StateCache::new());
        HandlerCtx {
            bundle: mock.bundle(),
            hub: crate::hub::EventHub::new(cache.clone(), Arc::new(RwLock::new(None))),
            cache,
            overview_open: Arc::new(RwLock::new(None)),
            keymon_status: None,
            cfg_state: Arc::new(axctl_config::ConfigState::new()),
            apply_mu: Arc::new(std::sync::Mutex::new(())),
            app_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    use std::sync::Arc;

    fn window(id: &str) -> Window {
        Window {
            id: id.to_string(),
            title: format!("t{id}"),
            workspace_id: "1".into(),
            ..Default::default()
        }
    }

    #[test]
    fn window_list_active_focus_close() {
        let mock = MockCompositor::new();
        mock.add_window(window("0x1"));
        mock.add_window(window("0x2"));
        let ctx = ctx_for(&mock);
        ctx.cache.set_windows(vec![window("0x1"), window("0x2")]);

        let handler = WindowHandler;
        let result = handler
            .handle(&ctx, "List", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(
            result.get().starts_with(r#"[{"id":"0x1","title":"t0x1""#),
            "{}",
            result.get()
        );

        let active = handler
            .handle(&ctx, "Active", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(active.get(), r#"{"id":"0x1"}"#);

        // Focus resolves through the backend; unknown ids error coded.
        handler
            .handle(&ctx, "Focus", Some(&raw(r#"{"id":"0x2"}"#)))
            .unwrap();
        let err = handler
            .handle(&ctx, "Focus", Some(&raw(r#"{"id":"nope"}"#)))
            .unwrap_err();
        assert_eq!(err, "ipc: WINDOW_NOT_FOUND: window not found");

        // Close with no id resolves the active window.
        handler.handle(&ctx, "Close", Some(&raw("{}"))).unwrap();
        assert_eq!(mock.close_window_calls(), vec!["0x1"]);

        assert_eq!(
            handler.handle(&ctx, "Bogus", Some(&raw("{}"))).unwrap_err(),
            "method not found"
        );
        assert!(handler.handle(&ctx, "Focus", Some(&raw("\"x\""))).is_err());
        assert!(handler.handle(&ctx, "Focus", None).is_err());
    }

    #[test]
    fn workspace_active_and_switch() {
        let mock = MockCompositor::new();
        mock.add_workspace(Workspace {
            id: "1".into(),
            name: "1".into(),
            monitor_id: "0".into(),
            is_active: true,
            ..Default::default()
        });
        let ctx = ctx_for(&mock);
        let handler = WorkspaceHandler;
        let active = handler
            .handle(&ctx, "Active", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(active.get().contains(r#""is_active":true"#));
        assert!(
            handler
                .handle(&ctx, "Switch", Some(&raw(r#"{"id":"9"}"#)))
                .is_err()
        );
    }

    #[test]
    fn layout_flow() {
        let mock = MockCompositor::new();
        mock.set_layouts(Some(vec![
            Layout {
                name: "a".into(),
                current: true,
                source: Some(LayoutSource::Dynamic),
            },
            Layout {
                name: "b".into(),
                current: false,
                source: None,
            },
            Layout {
                name: "c".into(),
                current: false,
                source: None,
            },
        ]));
        let ctx = ctx_for(&mock);
        let handler = LayoutHandler;

        let listed = handler
            .handle(&ctx, "List", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(listed.get().contains(r#""active":"a""#), "{}", listed.get());
        assert!(listed.get().contains(r#""source":"dynamic""#));

        let current = handler
            .handle(&ctx, "Current", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(
            current.get(),
            r#"{"name":"a","current":true,"source":"dynamic"}"#
        );

        // Next returns the pre-mutation copy (Go quirk): b not current.
        let next = handler
            .handle(&ctx, "Next", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(next.get(), r#"{"name":"b"}"#);

        let err = handler
            .handle(&ctx, "Set", Some(&raw(r#"{"name":"nope"}"#)))
            .unwrap_err();
        assert_eq!(
            err,
            "layout \"nope\" is not available; use Layout.List to see options"
        );
        let err = handler.handle(&ctx, "Set", Some(&raw("{}"))).unwrap_err();
        assert_eq!(err, "layout name is required");
    }

    #[test]
    fn layout_current_empty_errors() {
        let mock = MockCompositor::new();
        let ctx = ctx_for(&mock);
        let handler = LayoutHandler;
        assert_eq!(
            handler
                .handle(&ctx, "Current", Some(&raw("{}")))
                .unwrap_err(),
            "no layouts available"
        );
        // List normalizes nil items to [].
        let listed = handler
            .handle(&ctx, "List", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(listed.get().contains(r#""items":[]"#), "{}", listed.get());
    }

    #[test]
    fn system_handler_basics() {
        let mock = MockCompositor::new();
        let ctx = ctx_for(&mock);
        let handler = SystemHandler;
        let comp = handler
            .handle(&ctx, "GetCompositor", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(comp.get(), "\"unknown\"");
        let caps = handler
            .handle(&ctx, "GetCapabilities", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert!(caps.get().contains(r#""blur":true"#));
        let cursor = handler
            .handle(&ctx, "GetCursorPosition", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(cursor.get(), r#"{"x":0,"y":0}"#);
        let keymon = handler
            .handle(&ctx, "KeymonStatus", Some(&raw("{}")))
            .unwrap()
            .unwrap();
        assert_eq!(
            keymon.get(),
            r#"{"open":false,"binds":{},"devices":[],"errors":{}}"#
        );
        handler
            .handle(&ctx, "SwitchKeyboardLayout", Some(&raw("{}")))
            .unwrap();
        assert_eq!(
            handler.handle(&ctx, "Bogus", Some(&raw("{}"))).unwrap_err(),
            "method not found"
        );
    }
}

/// Registers compositor handlers into a handlers map (composition
/// helper used by the binary's daemon wiring).
pub fn compositor_handlers()
-> std::collections::HashMap<crate::dispatch::Category, std::sync::Arc<dyn CategoryHandler>> {
    use crate::dispatch::Category;
    let mut map = std::collections::HashMap::new();
    map.insert(Category::Window, std::sync::Arc::new(WindowHandler) as _);
    map.insert(
        Category::Workspace,
        std::sync::Arc::new(WorkspaceHandler) as _,
    );
    map.insert(Category::Monitor, std::sync::Arc::new(MonitorHandler) as _);
    map.insert(Category::Layout, std::sync::Arc::new(LayoutHandler) as _);
    map.insert(Category::System, std::sync::Arc::new(SystemHandler) as _);
    map
}
