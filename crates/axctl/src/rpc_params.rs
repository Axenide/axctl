use std::io::Write;

use axctl_protocol::f64_value;
use serde_json::{Map, Value};

use crate::goformat::go_quote;

/// Mirrors Go's `fmt.Sscanf(s, "%d", &int)`: leading optional sign and
/// digits, trailing junk ignored, no digits yields 0.
fn scan_i64(s: &str) -> i64 {
    scan_i64_checked(s).unwrap_or(0)
}

fn scan_i64_checked(s: &str) -> Option<i64> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return None;
    }
    s[..i].parse::<i64>().ok()
}

/// Mirrors Go's `Sscanf(s, "%d", &uint32)`: unsigned decimal only — a
/// sign or overflow is an error, trailing junk is ignored.
fn scan_u32(s: &str) -> Option<u32> {
    let s = s.trim_start();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    match s[..i].parse::<u64>() {
        Ok(v) if v <= u32::MAX as u64 => Some(v as u32),
        _ => None,
    }
}

/// Mirrors Go's `Sscanf(s, "%f", &float64)`: longest valid float prefix
/// (including `.5`, exponents and `inf`/`nan`), error when there is none.
fn scan_f64(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let lower = s.to_lowercase();
    let (sign, rest) = if let Some(r) = lower.strip_prefix('-') {
        (-1.0, r)
    } else if let Some(r) = lower.strip_prefix('+') {
        (1.0, r)
    } else {
        (1.0, lower.as_str())
    };
    if rest.starts_with("inf") || rest.starts_with("infinity") {
        return Some(sign * f64::INFINITY);
    }
    if rest.starts_with("nan") {
        return Some(f64::NAN);
    }
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let mut saw_digit = i > int_start;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        saw_digit = saw_digit || i > frac_start;
    }
    if !saw_digit {
        return None;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    s[..i].parse::<f64>().ok()
}

fn parse_bool_arg(raw: &str) -> bool {
    matches!(
        raw.trim().to_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

/// Returns (`volume`|`delta`, value) like Go's `parseAudioLevel`.
fn parse_audio_level(raw: &str) -> Option<(&'static str, f64)> {
    if raw.starts_with('+') || raw.starts_with('-') {
        return raw.parse::<f64>().ok().map(|v| ("delta", v));
    }
    let trimmed = raw.strip_suffix('%').unwrap_or(raw);
    let mut value = trimmed.parse::<f64>().ok()?;
    if raw.ends_with('%') || value > 1.0 {
        value /= 100.0;
    }
    Some(("volume", value))
}

/// Translates positional CLI args for `method` into RPC params. `args`
/// includes the action token at index 0, exactly like the Go CLI.
/// Returns `None` when validation already printed an error (to stdout)
/// and the caller must abort without contacting the daemon.
pub fn build_rpc_params(
    method: &str,
    args: &[String],
    stdout: &mut dyn Write,
) -> Option<Map<String, Value>> {
    let mut params = Map::new();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let has = |i: usize| args.len() > i;

    macro_rules! abort {
        ($msg:expr) => {{
            let _ = writeln!(stdout, "{}", $msg);
            return None;
        }};
    }

    if let Some(verb) = method.strip_prefix("Notification.") {
        let supported = matches!(
            method,
            "Notification.List"
                | "Notification.History"
                | "Notification.Active"
                | "Notification.Status"
                | "Notification.Dismiss"
                | "Notification.Close"
                | "Notification.Delete"
                | "Notification.Pause"
                | "Notification.Resume"
                | "Notification.Action"
                | "Notification.SetDnd"
                | "Notification.SetDND"
                | "Notification.ClearHistory"
                | "Notification.Clear"
                | "Notification.DND"
                | "Notification.Dnd"
        );
        if !supported {
            abort!(format!(
                "Error: unsupported notification action {} (supported: list, history, active, status, dismiss, close, delete, pause, resume, action, set-dnd, clear-history, clear, dnd; use notify-send or IPC Notification.Send to create notifications)",
                go_quote(arg(0).unwrap_or(verb))
            ));
        }
    }

    match method {
        "Window.Focus" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.FocusDir" => {
            if has(1) {
                params.insert("direction".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.Close" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.Move" => {
            if has(1) {
                params.insert("direction".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("id".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Window.Resize" => {
            if has(2) {
                params.insert("width".into(), Value::from(scan_i64(arg(1).unwrap())));
                params.insert("height".into(), Value::from(scan_i64(arg(2).unwrap())));
            }
            if has(3) {
                params.insert("id".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Window.ToggleFloating" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.Fullscreen" | "Window.Maximize" | "Window.FakeFullscreen" | "Window.Pin" => {
            if has(1) {
                params.insert("state".into(), Value::Bool(arg(1).unwrap() == "1"));
            }
            if has(2) {
                params.insert("id".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Window.ToggleGroup" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.GroupNav" => {
            if has(1) {
                params.insert("direction".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Window.LayoutProp" => {
            if has(2) {
                params.insert("key".into(), Value::String(arg(1).unwrap().into()));
                params.insert("value".into(), Value::String(arg(2).unwrap().into()));
            }
            if has(3) {
                params.insert("id".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Window.MovePixel" => {
            if has(2) {
                params.insert("x".into(), Value::from(scan_i64(arg(1).unwrap())));
                params.insert("y".into(), Value::from(scan_i64(arg(2).unwrap())));
            }
            if has(3) {
                params.insert("id".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Window.MoveToWorkspaceSilent" => {
            if has(1) {
                params.insert("workspace_id".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("window_id".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Workspace.Switch" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Workspace.MoveTo" => {
            if has(1) {
                params.insert("workspace_id".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("window_id".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Workspace.ToggleSpecial" => {
            if has(1) {
                params.insert("name".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Monitor.Focus" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Monitor.MoveTo" => {
            if has(1) {
                params.insert("monitor_id".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("window_id".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Monitor.SetDpms" => {
            if has(1) {
                params.insert("monitor_id".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("on".into(), Value::Bool(arg(2).unwrap() == "1"));
            }
        }
        "Layout.Set" => {
            if has(1) {
                params.insert("name".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Layout.Next" | "Layout.Prev" => {
            if has(1) {
                let v = arg(1).unwrap();
                params.insert(
                    "wrap".into(),
                    Value::Bool(v == "1" || v.eq_ignore_ascii_case("true")),
                );
            }
        }
        "Config.Get" => {
            if has(1) {
                params.insert("key".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Config.Set" => {
            if has(2) {
                params.insert("key".into(), Value::String(arg(1).unwrap().into()));
                params.insert("value".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Config.Apply" => {
            if has(1) {
                params.insert("payload".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Config.RawBatch" => {
            if has(1) {
                params.insert("command".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Config.Batch" => {
            if has(1) {
                match serde_json::from_str::<Value>(arg(1).unwrap()) {
                    Ok(Value::Object(configs)) => {
                        params.insert("configs".into(), Value::Object(configs));
                    }
                    Ok(Value::Null) => {
                        params.insert("configs".into(), Value::Object(Map::new()));
                    }
                    Ok(value) => {
                        let kind = match value {
                            Value::Array(_) => "array",
                            Value::String(_) => "string",
                            Value::Number(_) => "number",
                            Value::Bool(_) => "bool",
                            _ => "value",
                        };
                        abort!(format!(
                            "Error parsing JSON: json: cannot unmarshal {kind} into Go value of type map[string]interface {{}}"
                        ));
                    }
                    Err(err) => abort!(format!("Error parsing JSON: {err}")),
                }
            }
        }
        "Config.BindKey" => {
            if has(3) {
                params.insert("mods".into(), Value::String(arg(1).unwrap().into()));
                params.insert("key".into(), Value::String(arg(2).unwrap().into()));
                params.insert("command".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Config.UnbindKey" => {
            if has(2) {
                params.insert("mods".into(), Value::String(arg(1).unwrap().into()));
                params.insert("key".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Config.KeybindsBatch" => {
            if has(1) {
                params.insert("payload".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "System.Execute" => {
            if has(1) {
                params.insert("command".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "System.SwitchKeyboardLayout" => {
            if has(1) {
                params.insert("action".into(), Value::String(arg(1).unwrap().into()));
            } else {
                params.insert("action".into(), Value::String("next".into()));
            }
        }
        "System.SetKeyboardLayouts" => {
            if has(1) {
                params.insert("layouts".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("variants".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "System.IdleInhibit" => {
            if has(1) {
                params.insert("on".into(), Value::Bool(arg(1).unwrap() == "1"));
            }
        }
        "System.IdleWait"
        | "System.ResumeWait"
        | "System.IsIdle"
        | "System.InputIdleWait"
        | "System.InputResumeWait"
        | "System.IsInputIdle" => {
            if has(1) {
                params.insert("timeout_ms".into(), Value::from(scan_i64(arg(1).unwrap())));
            }
        }
        "System.IdleMonitorCreate" => {
            if has(1) {
                params.insert("timeout_ms".into(), Value::from(scan_i64(arg(1).unwrap())));
            }
            if has(2) {
                params.insert(
                    "respect_inhibitors".into(),
                    Value::Bool(arg(2).unwrap() == "1"),
                );
            }
            if has(3) {
                params.insert("enabled".into(), Value::Bool(arg(3).unwrap() == "1"));
            }
        }
        "System.IdleMonitorUpdate" => {
            if has(1) {
                params.insert("id".into(), Value::from(scan_i64(arg(1).unwrap())));
            }
            if has(2) {
                params.insert("timeout_ms".into(), Value::from(scan_i64(arg(2).unwrap())));
            }
            if has(3) {
                params.insert(
                    "respect_inhibitors".into(),
                    Value::Bool(arg(3).unwrap() == "1"),
                );
            }
            if has(4) {
                params.insert("enabled".into(), Value::Bool(arg(4).unwrap() == "1"));
            }
        }
        "System.IdleMonitorGet" | "System.IdleMonitorDestroy" => {
            if has(1) {
                params.insert("id".into(), Value::from(scan_i64(arg(1).unwrap())));
            }
        }
        "System.IdleInhibitorCreate" => {
            if has(1) {
                params.insert("enabled".into(), Value::Bool(arg(1).unwrap() == "1"));
            }
        }
        "System.IdleInhibitorSet" => {
            if has(2) {
                params.insert("id".into(), Value::from(scan_i64(arg(1).unwrap())));
                params.insert("enabled".into(), Value::Bool(arg(2).unwrap() == "1"));
            }
        }
        "System.IdleInhibitorGet" | "System.IdleInhibitorDestroy" => {
            if has(1) {
                params.insert("id".into(), Value::from(scan_i64(arg(1).unwrap())));
            }
        }
        "System.InhibitSystem" => {
            if has(1) {
                params.insert("on".into(), Value::Bool(arg(1).unwrap() == "1"));
            }
        }
        "System.AppInhibitCheck" => {
            if has(1) {
                let patterns: Vec<Value> =
                    args[1..].iter().map(|a| Value::String(a.clone())).collect();
                params.insert("patterns".into(), Value::Array(patterns));
            }
        }
        "Brightness.List" | "Brightness.Get" | "Brightness.Save" | "Brightness.Restore"
        | "Brightness.Flush" => {
            if has(1) {
                params.insert("monitor".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Brightness.Set" => {
            if has(2) {
                params.insert("monitor".into(), Value::String(arg(1).unwrap().into()));
                match scan_f64(arg(2).unwrap()) {
                    Some(v) => {
                        params.insert("value".into(), f64_value(v));
                    }
                    None => abort!(format!(
                        "Error: invalid brightness value {} (expected 0..1)",
                        go_quote(arg(2).unwrap())
                    )),
                }
            } else if has(1) {
                match scan_f64(arg(1).unwrap()) {
                    Some(v) => {
                        params.insert("monitor".into(), Value::String(String::new()));
                        params.insert("value".into(), f64_value(v));
                    }
                    None => abort!(format!(
                        "Error: invalid brightness value {} (expected 0..1)",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
        }
        "Brightness.Adjust" => {
            if has(2) {
                params.insert("monitor".into(), Value::String(arg(1).unwrap().into()));
                match scan_f64(arg(2).unwrap()) {
                    Some(v) => {
                        params.insert("delta".into(), f64_value(v));
                    }
                    None => abort!(format!(
                        "Error: invalid delta {}",
                        go_quote(arg(2).unwrap())
                    )),
                }
            } else if has(1) {
                match scan_f64(arg(1).unwrap()) {
                    Some(v) => {
                        params.insert("monitor".into(), Value::String(String::new()));
                        params.insert("delta".into(), f64_value(v));
                    }
                    None => abort!(format!(
                        "Error: invalid delta {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
        }
        "Application.Search" => {
            if has(1) {
                params.insert("query".into(), Value::String(args[1..].join(" ")));
            }
        }
        "Application.Get" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Application.Launch" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("actionId".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Icon.Resolve" => {
            if has(1) {
                params.insert("name".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                match scan_i64_checked(arg(2).unwrap()) {
                    Some(size) => {
                        params.insert("size".into(), Value::from(size));
                    }
                    None => abort!(format!(
                        "Error: invalid icon size {}",
                        go_quote(arg(2).unwrap())
                    )),
                }
            }
        }
        "Notification.Dismiss"
        | "Notification.Close"
        | "Notification.Delete"
        | "Notification.Pause"
        | "Notification.Resume" => {
            if has(1) {
                match scan_u32(arg(1).unwrap()) {
                    Some(id) => {
                        params.insert("id".into(), Value::from(id));
                    }
                    None => abort!(format!(
                        "Error: invalid notification ID {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
        }
        "Notification.Action" => {
            if has(1) {
                match scan_u32(arg(1).unwrap()) {
                    Some(id) => {
                        params.insert("id".into(), Value::from(id));
                    }
                    None => abort!(format!(
                        "Error: invalid notification ID {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
            if has(2) {
                params.insert("actionId".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Notification.SetDnd" | "Notification.SetDND" => {
            if has(1) {
                let v = arg(1).unwrap().trim().to_lowercase();
                let enabled = match v.as_str() {
                    "on" | "true" | "1" => true,
                    "off" | "false" | "0" => false,
                    _ => abort!(format!(
                        "Error: invalid set-dnd value {} (expected on, off, true, or false)",
                        go_quote(arg(1).unwrap())
                    )),
                };
                params.insert("enabled".into(), Value::Bool(enabled));
            }
        }
        "Network.WifiNetworks" | "Network.WifiScan" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Network.WifiConnect" => {
            if has(1) {
                params.insert("ssid".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("device".into(), Value::String(arg(2).unwrap().into()));
            }
            if has(3) {
                params.insert("password".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Network.WifiDisconnect" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Network.WifiForget" => {
            if has(1) {
                params.insert("ssid".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("device".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Network.Activate" | "Network.Deactivate" => {
            if has(1) {
                params.insert("id".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Network.RadioSet" => {
            if has(1) {
                params.insert("kind".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                let v = arg(2).unwrap();
                params.insert(
                    "powered".into(),
                    Value::Bool(
                        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"),
                    ),
                );
            }
            if has(3) {
                params.insert("device".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Network.HotspotStart" => {
            if has(1) {
                params.insert("ssid".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("device".into(), Value::String(arg(2).unwrap().into()));
            }
            if has(3) {
                params.insert("password".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Network.HotspotStop" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Audio.Devices" | "Audio.Streams" => {
            if has(1) {
                params.insert("kind".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Audio.SinkVolume" | "Audio.SourceVolume" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                match parse_audio_level(arg(2).unwrap()) {
                    Some((key, value)) => {
                        params.insert(key.into(), f64_value(value));
                    }
                    None => abort!(format!(
                        "Error: invalid volume level {} (use 0..1, percent, or +/-delta)",
                        go_quote(arg(2).unwrap())
                    )),
                }
            }
        }
        "Audio.SinkMute" | "Audio.SourceMute" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("muted".into(), Value::Bool(parse_bool_arg(arg(2).unwrap())));
            }
        }
        "Audio.DefaultSink" | "Audio.DefaultSource" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
        }
        "Audio.SinkPort" | "Audio.SourcePort" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("port".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Audio.SuspendSink" | "Audio.SuspendSource" => {
            if has(1) {
                params.insert("device".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert(
                    "suspended".into(),
                    Value::Bool(parse_bool_arg(arg(2).unwrap())),
                );
            }
        }
        "Audio.StreamVolume" => {
            if has(1) {
                match arg(1).unwrap().parse::<u32>() {
                    Ok(index) => {
                        params.insert("index".into(), Value::from(index));
                    }
                    Err(_) => abort!(format!(
                        "Error: invalid stream index {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
            if has(2) {
                match parse_audio_level(arg(2).unwrap()) {
                    Some((key, value)) => {
                        params.insert(key.into(), f64_value(value));
                    }
                    None => abort!(format!(
                        "Error: invalid volume level {} (use 0..1, percent, or +/-delta)",
                        go_quote(arg(2).unwrap())
                    )),
                }
            }
            if has(3) {
                params.insert("kind".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Audio.StreamMute" => {
            if has(1) {
                match arg(1).unwrap().parse::<u32>() {
                    Ok(index) => {
                        params.insert("index".into(), Value::from(index));
                    }
                    Err(_) => abort!(format!(
                        "Error: invalid stream index {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
            if has(2) {
                params.insert("muted".into(), Value::Bool(parse_bool_arg(arg(2).unwrap())));
            }
            if has(3) {
                params.insert("kind".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Audio.StreamMove" => {
            if has(1) {
                match arg(1).unwrap().parse::<u32>() {
                    Ok(index) => {
                        params.insert("index".into(), Value::from(index));
                    }
                    Err(_) => abort!(format!(
                        "Error: invalid stream index {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
            if has(2) {
                params.insert("device".into(), Value::String(arg(2).unwrap().into()));
            }
            if has(3) {
                params.insert("kind".into(), Value::String(arg(3).unwrap().into()));
            }
        }
        "Audio.StreamKill" => {
            if has(1) {
                match arg(1).unwrap().parse::<u32>() {
                    Ok(index) => {
                        params.insert("index".into(), Value::from(index));
                    }
                    Err(_) => abort!(format!(
                        "Error: invalid stream index {}",
                        go_quote(arg(1).unwrap())
                    )),
                }
            }
            if has(2) {
                params.insert("kind".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        "Audio.CardProfile" => {
            if has(1) {
                params.insert("card".into(), Value::String(arg(1).unwrap().into()));
            }
            if has(2) {
                params.insert("profile".into(), Value::String(arg(2).unwrap().into()));
            }
        }
        _ => {}
    }

    Some(params)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(method: &str, args: &[&str]) -> (Option<Map<String, Value>>, String) {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let mut out = Vec::new();
        let result = build_rpc_params(method, &args, &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn window_cases_match_go() {
        let (params, _) = build("Window.Resize", &["resize", "800", "600", "0x1"]);
        let params = params.unwrap();
        assert_eq!(params["width"], Value::from(800));
        assert_eq!(params["height"], Value::from(600));
        assert_eq!(params["id"], Value::String("0x1".into()));

        let (params, _) = build("Window.Fullscreen", &["fullscreen", "1", "0x2"]);
        let params = params.unwrap();
        assert_eq!(params["state"], Value::Bool(true));
        assert_eq!(params["id"], Value::String("0x2".into()));
    }

    #[test]
    fn invalid_brightness_aborts() {
        let (params, out) = build("Brightness.Set", &["set", "mon", "banana"]);
        assert!(params.is_none());
        assert_eq!(
            out,
            "Error: invalid brightness value \"banana\" (expected 0..1)\n"
        );
        let (params, _) = build("Brightness.Set", &["set", "mon", "0.5"]);
        let params = params.unwrap();
        assert_eq!(params["value"], serde_json::json!(0.5));
    }

    #[test]
    fn audio_cases_match_go() {
        let (params, _) = build("Audio.SinkVolume", &["sink-volume", "sink0", "50%"]);
        let params = params.unwrap();
        assert_eq!(params["device"], Value::String("sink0".into()));
        assert_eq!(params["volume"], serde_json::json!(0.5));

        let (params, _) = build("Audio.SourceVolume", &["source-volume", "source0", "-0.1"]);
        let params = params.unwrap();
        assert_eq!(params["delta"], serde_json::json!(-0.1));

        let (params, _) = build("Audio.StreamMute", &["stream-mute", "7", "1", "record"]);
        let params = params.unwrap();
        assert_eq!(params["index"], Value::from(7));
        assert_eq!(params["muted"], Value::Bool(true));
        assert_eq!(params["kind"], Value::String("record".into()));

        let (params, out) = build("Audio.StreamVolume", &["stream-volume", "nope", "0.5"]);
        assert!(params.is_none());
        assert_eq!(out, "Error: invalid stream index \"nope\"\n");
    }

    #[test]
    fn config_batch_non_object_errors() {
        for (input, kind) in [
            ("[]", "array"),
            ("\"x\"", "string"),
            ("3", "number"),
            ("true", "bool"),
        ] {
            let (params, out) = build("Config.Batch", &["batch", input]);
            assert!(params.is_none(), "{input}");
            assert_eq!(
                out,
                format!(
                    "Error parsing JSON: json: cannot unmarshal {kind} into Go value of type map[string]interface {{}}\n"
                )
            );
        }
        let (params, _) = build("Config.Batch", &["batch", r#"{"a":1}"#]);
        assert_eq!(params.unwrap()["configs"], serde_json::json!({"a": 1}));
    }

    #[test]
    fn notification_cases() {
        let (params, _) = build("Notification.Pause", &["pause", "7"]);
        assert_eq!(params.unwrap()["id"], Value::from(7));

        let (params, _) = build("Notification.Resume", &["resume", "8"]);
        assert_eq!(params.unwrap()["id"], Value::from(8));

        let (params, _) = build("Notification.Action", &["action", "3", "open"]);
        let params = params.unwrap();
        assert_eq!(params["id"], Value::from(3));
        assert_eq!(params["actionId"], Value::String("open".into()));

        for (token, expected) in [
            ("on", true),
            ("off", false),
            ("true", true),
            ("false", false),
        ] {
            let (params, _) = build("Notification.SetDnd", &["set-dnd", token]);
            assert_eq!(params.unwrap()["enabled"], Value::Bool(expected), "{token}");
        }

        let (params, out) = build("Notification.Dismiss", &["dismiss", "banana"]);
        assert!(params.is_none());
        assert_eq!(out, "Error: invalid notification ID \"banana\"\n");

        let (params, out) = build("Notification.SetDnd", &["set-dnd", "banana"]);
        assert!(params.is_none());
        assert_eq!(
            out,
            "Error: invalid set-dnd value \"banana\" (expected on, off, true, or false)\n"
        );
    }

    #[test]
    fn notification_send_and_unknown_verbs_rejected() {
        let supported = "list, history, active, status, dismiss, close, delete, pause, \
            resume, action, set-dnd, clear-history, clear, dnd";
        let (params, out) = build("Notification.Send", &["send"]);
        assert!(params.is_none());
        assert_eq!(
            out,
            format!(
                "Error: unsupported notification action \"send\" (supported: {supported}; \
                 use notify-send or IPC Notification.Send to create notifications)\n"
            )
        );

        let (params, out) = build("Notification.Frobnicate", &["frobnicate"]);
        assert!(params.is_none());
        assert_eq!(
            out,
            format!(
                "Error: unsupported notification action \"frobnicate\" (supported: {supported}; \
                 use notify-send or IPC Notification.Send to create notifications)\n"
            )
        );

        for (method, verb) in [
            ("Notification.List", "list"),
            ("Notification.History", "history"),
            ("Notification.Active", "active"),
            ("Notification.Status", "status"),
            ("Notification.ClearHistory", "clear-history"),
            ("Notification.Clear", "clear"),
            ("Notification.DND", "dnd"),
            ("Notification.Dnd", "dnd"),
        ] {
            let (params, _) = build(method, &[verb]);
            assert!(params.unwrap().is_empty(), "{method}");
        }
    }

    #[test]
    fn unknown_method_empty_params() {
        let (params, _) = build("Window.DefinitelyNotReal", &["x"]);
        assert!(params.unwrap().is_empty());
    }

    #[test]
    fn sscanf_semantics() {
        assert_eq!(scan_i64("12abc"), 12);
        assert_eq!(scan_i64("abc"), 0);
        assert_eq!(scan_i64("-3x"), -3);
        assert_eq!(scan_f64("1e2z"), Some(100.0));
        assert_eq!(scan_f64(".5"), Some(0.5));
        assert!(scan_f64("inf").unwrap().is_infinite());
        assert_eq!(scan_u32("12abc"), Some(12));
        assert_eq!(scan_u32("-1"), None);
        assert_eq!(scan_u32("+3"), None);
        assert_eq!(scan_u32("4294967296"), None);
        assert_eq!(parse_audio_level("2"), Some(("volume", 0.02)));
        assert_eq!(parse_audio_level("+0.1"), Some(("delta", 0.1)));
    }
}
