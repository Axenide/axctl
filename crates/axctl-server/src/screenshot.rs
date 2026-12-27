use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axctl_protocol::raw_value;
use base64::Engine;
use serde::Deserialize;
use serde_json::{Map, Value, value::RawValue};

use crate::server::{CategoryHandler, HandlerCtx};

#[derive(Default, Deserialize)]
struct ScreenshotParams {
    #[serde(default)]
    mode: String,
    #[serde(default)]
    monitor: String,
    #[serde(default, rename = "windowId")]
    window_id: String,
    #[serde(default)]
    region: Option<RegionParams>,
    #[serde(default)]
    output: String,
    #[serde(default, rename = "overlayCursor")]
    overlay_cursor: bool,
    #[serde(default)]
    clipboard: bool,
}

#[derive(Debug, Clone, Copy, Deserialize)]
struct RegionParams {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Handler for the `Screenshot.*` category, mirroring Go
/// `handleScreenshot` request resolution and result shapes.
pub struct ScreenshotHandler {
    service: Arc<axctl_screenshot::Service>,
    clipboard_bindings: Arc<axctl_clipboard::ClipboardBindings>,
}

impl ScreenshotHandler {
    pub fn new(
        service: Arc<axctl_screenshot::Service>,
        clipboard_bindings: Arc<axctl_clipboard::ClipboardBindings>,
    ) -> Self {
        Self {
            service,
            clipboard_bindings,
        }
    }
}

struct Resolved {
    req: axctl_screenshot::Request,
    window_id: String,
    window_monitor_id: String,
}

impl CategoryHandler for ScreenshotHandler {
    fn handle(
        &self,
        ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        if action != "Capture" {
            return Err("method not found".to_string());
        }
        let p: ScreenshotParams = match params {
            None => ScreenshotParams::default(),
            Some(raw) if raw.get().trim() == "null" => ScreenshotParams::default(),
            Some(raw) => {
                serde_json::from_str(raw.get()).map_err(|e| format!("invalid params: {e}"))?
            }
        };

        let resolved = resolve_request(ctx, &p)?;
        let result = self.service.capture(&resolved.req)?;

        if p.clipboard {
            self.copy_to_clipboard(&result.png)
                .map_err(|e| format!("capture succeeded but clipboard copy failed: {e}"))?;
        }

        let outputs = result.outputs.clone().unwrap_or_default();
        let mut monitor = result.monitor.clone();
        if p.mode == "window" && !resolved.window_monitor_id.is_empty() {
            monitor = resolved.window_monitor_id.clone();
        }
        let mut out = Map::new();
        out.insert("width".into(), Value::from(result.width));
        out.insert("height".into(), Value::from(result.height));
        out.insert("format".into(), Value::String("png".to_string()));
        out.insert("monitor".into(), Value::String(monitor));
        out.insert(
            "outputs".into(),
            Value::Array(outputs.into_iter().map(Value::String).collect()),
        );
        if p.mode == "window" {
            out.insert("windowId".into(), Value::String(resolved.window_id.clone()));
            let source = if result.window_source.is_empty() {
                "crop".to_string()
            } else {
                result.window_source.clone()
            };
            out.insert("windowCapture".into(), Value::String(source));
        }
        if p.clipboard {
            out.insert("clipboard".into(), Value::Bool(true));
        }

        match p.output.as_str() {
            "-" => {
                out.insert(
                    "data".into(),
                    Value::String(base64::engine::general_purpose::STANDARD.encode(&result.png)),
                );
            }
            "" => {
                let path = write_default_screenshot(&result.png)?;
                out.insert("path".into(), Value::String(path));
            }
            other => {
                let path = expand_screenshot_path(other)?;
                write_screenshot_file(&path, &result.png)?;
                out.insert("path".into(), Value::String(path));
            }
        }
        Ok(Some(raw_value(&Value::Object(out))))
    }
}

impl ScreenshotHandler {
    fn copy_to_clipboard(&self, png: &[u8]) -> Result<(), String> {
        let Some(service) = self.clipboard_bindings.service() else {
            return Err(self
                .clipboard_bindings
                .error()
                .unwrap_or_else(|| "clipboard manager is disabled".to_string()));
        };
        let mut formats = HashMap::new();
        formats.insert("image/png".to_string(), png.to_vec());
        service
            .with_selection(|m| m.copy(&formats))
            .unwrap_or_else(|| Err("clipboard manager is disabled".to_string()))?;
        service.record(&formats);
        Ok(())
    }
}

fn resolve_request(ctx: &HandlerCtx, p: &ScreenshotParams) -> Result<Resolved, String> {
    let mut req = axctl_screenshot::Request {
        mode: axctl_screenshot::Mode::Monitor,
        monitor: String::new(),
        region: axctl_screenshot::Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        },
        window_id: String::new(),
        window_title: String::new(),
        window_app_id: String::new(),
        window_hidden: false,
        overlay_cursor: p.overlay_cursor,
    };
    let mut resolved = Resolved {
        req,
        window_id: String::new(),
        window_monitor_id: String::new(),
    };
    match p.mode.as_str() {
        "" | "monitor" => {
            let monitor = resolve_monitor(ctx, &p.monitor)?;
            resolved.req.mode = axctl_screenshot::Mode::Monitor;
            resolved.req.monitor = monitor.clone();
            resolved.window_monitor_id = monitor;
        }
        "window" => {
            let r = resolve_window(ctx, &p.window_id)?;
            resolved.window_id = r.window_id.clone();
            resolved.window_monitor_id = r.monitor_id;
            resolved.req.mode = axctl_screenshot::Mode::Window;
            resolved.req.window_id = r.window_id;
            resolved.req.window_title = r.title;
            resolved.req.window_app_id = r.app_id;
            resolved.req.window_hidden = r.hidden;
            resolved.req.region = r.region;
        }
        "region" => {
            let Some(region) = p.region else {
                return Err("region is required for region mode".to_string());
            };
            if region.width <= 0 || region.height <= 0 {
                return Err("region width and height must be positive".to_string());
            }
            resolved.req.mode = axctl_screenshot::Mode::Region;
            resolved.req.region = axctl_screenshot::Rect {
                x: region.x,
                y: region.y,
                width: region.width,
                height: region.height,
            };
        }
        "all" => {
            resolved.req.mode = axctl_screenshot::Mode::All;
        }
        other => {
            return Err(format!("unknown screenshot mode {other:?}"));
        }
    }
    req = resolved.req.clone();
    let _ = req;
    Ok(resolved)
}

fn resolve_monitor(ctx: &HandlerCtx, selector: &str) -> Result<String, String> {
    if selector.is_empty() || selector == "focused" {
        let Some(monitors_mgr) = &ctx.bundle.monitors else {
            return Err("no supported compositor is available".to_string());
        };
        if ctx.bundle.is_zero() {
            return Err("no supported compositor is available".to_string());
        }
        let monitors = monitors_mgr.list_monitors().map_err(|e| e.to_string())?;
        for m in &monitors {
            if m.is_focused {
                if !m.name.is_empty() {
                    return Ok(m.name.clone());
                }
                if !m.id.is_empty() {
                    return Ok(m.id.clone());
                }
                return Err("focused monitor has no name or id".to_string());
            }
        }
        return Err("no focused monitor is available".to_string());
    }
    if ctx.bundle.is_zero() || ctx.bundle.monitors.is_none() {
        return Ok(selector.to_string());
    }
    let monitors = ctx
        .bundle
        .monitors
        .as_ref()
        .unwrap()
        .list_monitors()
        .map_err(|e| e.to_string())?;
    for m in &monitors {
        if m.id == selector || m.name == selector {
            if !m.name.is_empty() {
                return Ok(m.name.clone());
            }
            return Ok(m.id.clone());
        }
    }
    Ok(selector.to_string())
}

struct ResolvedWindow {
    window_id: String,
    monitor_id: String,
    title: String,
    app_id: String,
    region: axctl_screenshot::Rect,
    hidden: bool,
}

fn resolve_window(ctx: &HandlerCtx, id: &str) -> Result<ResolvedWindow, String> {
    if ctx.bundle.is_zero() || ctx.bundle.windows.is_none() {
        return Err("no supported compositor is available".to_string());
    }
    let windows_mgr = ctx.bundle.windows.as_ref().unwrap();
    let mut window_id = id.to_string();
    if window_id.is_empty() {
        window_id = windows_mgr.active_window().map_err(|e| e.to_string())?;
    }
    let windows = windows_mgr.list_windows().map_err(|e| e.to_string())?;
    let mut active_workspace_id = String::new();
    if let Some(ws_mgr) = &ctx.bundle.workspaces {
        if let Ok(Some(ws)) = ws_mgr.active_workspace() {
            active_workspace_id = ws.id.clone();
        }
    }
    for w in &windows {
        if w.id != window_id {
            continue;
        }
        if w.width <= 0 || w.height <= 0 {
            return Err(format!("window {window_id} has no geometry"));
        }
        let hidden = w.is_hidden
            || (!active_workspace_id.is_empty()
                && !w.workspace_id.is_empty()
                && w.workspace_id != active_workspace_id);
        let checked = |value: i64| {
            i32::try_from(value).map_err(|_| format!("window {window_id} has no geometry"))
        };
        return Ok(ResolvedWindow {
            window_id: window_id.clone(),
            monitor_id: w.monitor_id.clone(),
            title: w.title.clone(),
            app_id: w.app_id.clone(),
            region: axctl_screenshot::Rect {
                x: checked(w.x)?,
                y: checked(w.y)?,
                width: checked(w.width)?,
                height: checked(w.height)?,
            },
            hidden,
        });
    }
    Err(format!("window {window_id} not found"))
}

fn user_home_dir() -> Result<String, String> {
    std::env::var("HOME").map_err(|_| "screenshot output path: $HOME is not defined".to_string())
}

fn write_default_screenshot(png: &[u8]) -> Result<String, String> {
    let dir = match std::env::var("XDG_PICTURES_DIR") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(user_home_dir()?).join("Pictures"),
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("screenshot output directory: {e}"))?;
    let base = format!("axctl-{}", format_local_timestamp());
    let mut path = dir.join(format!("{base}.png"));
    let mut i = 1;
    loop {
        match std::fs::metadata(&path) {
            Ok(_) => {
                path = dir.join(format!("{base}-{i}.png"));
                i += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("screenshot output path: {e}")),
        }
    }
    write_screenshot_file(&path.to_string_lossy(), png)?;
    Ok(path.to_string_lossy().into_owned())
}

fn expand_screenshot_path(path: &str) -> Result<String, String> {
    if path == "~" {
        return user_home_dir();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return Ok(Path::new(&user_home_dir()?)
            .join(rest)
            .to_string_lossy()
            .into_owned());
    }
    Ok(path.to_string())
}

fn write_screenshot_file(path: &str, data: &[u8]) -> Result<(), String> {
    let dir = Path::new(path)
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let tmp_path = {
        let attempt_dir = dir.clone();
        loop {
            let rand: [u8; 8] = random_temp_suffix();
            let candidate = attempt_dir.join(format!(".axctl-screenshot-{}", hex8(&rand)));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => break (candidate, file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!("write screenshot to {path}: {e}"));
                }
            }
        }
    };
    let (tmp_path, mut file) = tmp_path;
    use std::io::Write;
    let cleanup = |tmp_path: &Path| {
        let _ = std::fs::remove_file(tmp_path);
    };
    let result = (|| -> Result<(), String> {
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .map_err(|e| format!("write screenshot to {path}: {e}"))?;
        file.write_all(data)
            .map_err(|e| format!("write screenshot to {path}: {e}"))?;
        drop(file);
        std::fs::rename(&tmp_path, path).map_err(|e| format!("write screenshot to {path}: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        cleanup(&tmp_path);
    }
    result
}

fn hex8(bytes: &[u8; 8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn format_local_timestamp() -> String {
    let time = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm = libc::tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    unsafe {
        libc::localtime_r(&time, &mut tm);
    }
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

// Small random helper local to this module (temp file suffixes).
pub(crate) fn random_temp_suffix() -> [u8; 8] {
    use std::io::Read;
    let mut buf = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    }
    buf
}
