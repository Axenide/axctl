use std::io::Write;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value};

use crate::json_text::indent_json;
use crate::rpc_client::{RpcError, rpc_call};

pub const SCREENSHOT_USAGE: &str = "Usage: axctl screenshot capture [flags]\n\ncapture:\n  capture [--monitor SEL | --window [ID] | --region X,Y,W,H | --all]\n          [--output PATH | --output -] [--clipboard] [--cursor]\n\n  Modes (mutually exclusive; default is the focused monitor):\n    --monitor SEL                 Capture one monitor by name or ID\n    --window [ID]                 Capture a window (active window if ID omitted);\n                                  real surface capture when the compositor offers it,\n                                  otherwise an output-region crop of its geometry\n    --region X,Y,W,H              Capture a logical region (width/height must be positive)\n    --all                         Capture all outputs best-effort\n\n  Options:\n    --output PATH                 Write the PNG to PATH (a leading ~/ is expanded).\n                                  The directory must already exist.\n    --output -                    Write the raw PNG bytes to stdout; nothing else\n                                  is written to stdout\n    --clipboard                   Also copy the PNG to the clipboard as image/png\n    --cursor                      Overlay the cursor in the capture\n\n  Flags accept both --flag value and --flag=value forms. For --window, the\n  ID is optional: a following token is used as the ID only when present and\n  not starting with \"-\".\n\n  By default the screenshot is written to $XDG_PICTURES_DIR, or ~/Pictures\n  when that is unset, as axctl-<YYYYMMDD-HHMMSS>.png (with -1, -2, ... added\n  when the name is taken). Use --output - to write the PNG to stdout instead.\n  Other runs print the capture result as JSON.\n\n";

fn fail<E: Write>(stderr: &mut E, message: String) -> i32 {
    let _ = writeln!(stderr, "axctl screenshot: {message}");
    1
}

pub fn run_screenshot_cli<O: Write, E: Write>(
    args: &[String],
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    let help = args.is_empty()
        || (args.len() == 1 && (args[0] == "--help" || args[0] == "-h"))
        || (args.len() == 2 && args[0] == "capture" && (args[1] == "--help" || args[1] == "-h"));
    if help {
        return match stdout.write_all(SCREENSHOT_USAGE.as_bytes()) {
            Ok(()) => 0,
            Err(err) => fail(stderr, format!("writing help: {err}")),
        };
    }
    let params = match parse_screenshot_args(args) {
        Ok(params) => params,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "axctl screenshot: {err} (see axctl screenshot --help)"
            );
            return 2;
        }
    };

    let output_is_dash = params.get("output") == Some(&Value::String("-".into()));
    let resp = match rpc_call("Screenshot.Capture", Value::Object(params), true) {
        Ok(resp) => resp,
        Err(err) => {
            if matches!(err, RpcError::Read(_)) {
                return fail(
                    stderr,
                    "reading response: invalid or incomplete daemon response".to_string(),
                );
            }
            return fail(stderr, err.to_string());
        }
    };
    if !resp.error.is_empty() {
        return fail(stderr, resp.error.clone());
    }

    if output_is_dash {
        let Some(data_b64) = resp
            .result_value()
            .and_then(|v| v.get("data").and_then(Value::as_str).map(str::to_string))
        else {
            return fail(stderr, "invalid screenshot response".to_string());
        };
        let Ok(data) = BASE64.decode(data_b64.as_bytes()) else {
            return fail(stderr, "invalid screenshot data".to_string());
        };
        if stdout.write_all(&data).is_err() {
            return fail(stderr, "writing screenshot bytes: broken pipe".to_string());
        }
        return 0;
    }

    let raw = resp.result_raw().unwrap_or("null");
    if writeln!(stdout, "{}", indent_json(raw)).is_err() {
        return fail(stderr, "writing result: broken pipe".to_string());
    }
    0
}

pub fn parse_screenshot_args(args: &[String]) -> Result<Map<String, Value>, String> {
    if args.is_empty() {
        return Err("unknown action".to_string());
    }
    match args[0].as_str() {
        "capture" => parse_screenshot_target_args(&args[1..]),
        _ => Err("unknown action".to_string()),
    }
}

fn parse_bool_value(value: &str) -> Option<bool> {
    match value {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

fn parse_screenshot_target_args(values: &[String]) -> Result<Map<String, Value>, String> {
    let mut params = Map::new();
    let mut mode = String::new();
    let mut seen_output = false;

    let mut rest = values;
    while !rest.is_empty() {
        let token = &rest[0];
        let (name, inline_value, has_value) = match token.find('=') {
            Some(idx) => (&token[..idx], &token[idx + 1..], true),
            None => (token.as_str(), "", false),
        };
        macro_rules! set_mode {
            ($m:expr) => {{
                if !mode.is_empty() {
                    return Err(
                        "--monitor, --window, --region and --all are mutually exclusive"
                            .to_string(),
                    );
                }
                mode = $m.to_string();
                params.insert("mode".into(), Value::String($m.into()));
            }};
        }
        macro_rules! bool_flag {
            ($name:expr) => {{
                if !has_value {
                    true
                } else {
                    match parse_bool_value(inline_value) {
                        Some(v) => v,
                        None => {
                            return Err(format!("{} requires a boolean value", $name));
                        }
                    }
                }
            }};
        }

        match name {
            "--monitor" => {
                set_mode!("monitor");
                let value: String;
                if has_value {
                    if inline_value.is_empty() {
                        return Err("--monitor requires a value".to_string());
                    }
                    value = inline_value.to_string();
                    rest = &rest[1..];
                } else {
                    if rest.len() < 2 || rest[1].is_empty() || rest[1].starts_with('-') {
                        return Err("--monitor requires a value".to_string());
                    }
                    value = rest[1].clone();
                    rest = &rest[2..];
                }
                params.insert("monitor".into(), Value::String(value));
            }
            "--window" => {
                set_mode!("window");
                rest = &rest[1..];
                if has_value {
                    if !inline_value.is_empty() {
                        params.insert("windowId".into(), Value::String(inline_value.to_string()));
                    }
                } else if !rest.is_empty() && !rest[0].is_empty() && !rest[0].starts_with('-') {
                    params.insert("windowId".into(), Value::String(rest[0].clone()));
                    rest = &rest[1..];
                }
            }
            "--region" => {
                set_mode!("region");
                let value: String;
                if has_value {
                    value = inline_value.to_string();
                    rest = &rest[1..];
                } else {
                    if rest.len() < 2 || rest[1].is_empty() {
                        return Err("--region requires a value".to_string());
                    }
                    value = rest[1].clone();
                    rest = &rest[2..];
                }
                let region = parse_screenshot_region(&value)?;
                params.insert("region".into(), Value::Object(region));
            }
            "--all" => {
                let v = bool_flag!(name);
                rest = &rest[1..];
                if v {
                    set_mode!("all");
                }
            }
            "--output" => {
                if seen_output {
                    return Err("--output may only be specified once".to_string());
                }
                seen_output = true;
                let value: String;
                if has_value {
                    if inline_value.is_empty() {
                        return Err("--output requires a value".to_string());
                    }
                    value = inline_value.to_string();
                    rest = &rest[1..];
                } else {
                    if rest.len() < 2
                        || rest[1].is_empty()
                        || (rest[1].starts_with('-') && rest[1] != "-")
                    {
                        return Err("--output requires a value".to_string());
                    }
                    value = rest[1].clone();
                    rest = &rest[2..];
                }
                params.insert("output".into(), Value::String(value));
            }
            "--clipboard" => {
                let v = bool_flag!(name);
                rest = &rest[1..];
                if v {
                    params.insert("clipboard".into(), Value::Bool(true));
                }
            }
            "--cursor" => {
                let v = bool_flag!(name);
                rest = &rest[1..];
                if v {
                    params.insert("overlayCursor".into(), Value::Bool(true));
                }
            }
            _ => {
                if token.starts_with('-') {
                    return Err(format!("unknown flag {token}"));
                }
                return Err(format!(
                    "unexpected argument {}",
                    crate::goformat::go_quote(token)
                ));
            }
        }
    }
    if mode.is_empty() {
        params.insert("mode".into(), Value::String("monitor".into()));
    }
    Ok(params)
}

fn parse_screenshot_region(value: &str) -> Result<Map<String, Value>, String> {
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() != 4 {
        return Err("--region requires X,Y,W,H".to_string());
    }
    let mut nums = [0i64; 4];
    for (i, part) in parts.iter().enumerate() {
        nums[i] = part
            .trim()
            .parse()
            .map_err(|_| "--region requires X,Y,W,H integers".to_string())?;
    }
    if nums[2] <= 0 || nums[3] <= 0 {
        return Err("--region width and height must be positive".to_string());
    }
    Ok(Map::from_iter([
        ("x".to_string(), Value::from(nums[0])),
        ("y".to_string(), Value::from(nums[1])),
        ("width".to_string(), Value::from(nums[2])),
        ("height".to_string(), Value::from(nums[3])),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Map<String, Value>, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse_screenshot_args(&args)
    }

    #[test]
    fn parse_modes_match_go() {
        assert_eq!(
            parse(&["capture"]).unwrap()["mode"],
            Value::String("monitor".into())
        );
        let p = parse(&["capture", "--monitor", "DP-1"]).unwrap();
        assert_eq!(p["monitor"], Value::String("DP-1".into()));
        let p = parse(&["capture", "--monitor=DP-1"]).unwrap();
        assert_eq!(p["mode"], Value::String("monitor".into()));
        let p = parse(&["capture", "--window"]).unwrap();
        assert_eq!(p["mode"], Value::String("window".into()));
        assert!(!p.contains_key("windowId"));
        let p = parse(&["capture", "--window", "0x123"]).unwrap();
        assert_eq!(p["windowId"], Value::String("0x123".into()));
        let p = parse(&["capture", "--window=0x123"]).unwrap();
        assert_eq!(p["windowId"], Value::String("0x123".into()));
        let p = parse(&["capture", "--window", "--clipboard"]).unwrap();
        assert_eq!(p["clipboard"], Value::Bool(true));
        assert!(!p.contains_key("windowId"));
        let p = parse(&["capture", "--region", "10,20,800,600"]).unwrap();
        assert_eq!(
            p["region"],
            serde_json::json!({"x": 10, "y": 20, "width": 800, "height": 600})
        );
        let p = parse(&["capture", "--region=-5,0,100,50"]).unwrap();
        assert_eq!(p["region"]["x"], Value::from(-5));
        let p = parse(&["capture", "--all"]).unwrap();
        assert_eq!(p["mode"], Value::String("all".into()));
        let p = parse(&["capture", "--output", "/tmp/shot.png"]).unwrap();
        assert_eq!(p["mode"], Value::String("monitor".into()));
        assert_eq!(p["output"], Value::String("/tmp/shot.png".into()));
        let p = parse(&["capture", "--output=/tmp/shot.png"]).unwrap();
        assert_eq!(p["output"], Value::String("/tmp/shot.png".into()));
        let p = parse(&["capture", "--output", "-"]).unwrap();
        assert_eq!(p["output"], Value::String("-".into()));
        let p = parse(&["capture", "--output=-"]).unwrap();
        assert_eq!(p["output"], Value::String("-".into()));
        let p = parse(&["capture", "--clipboard", "--cursor"]).unwrap();
        assert_eq!(p["clipboard"], Value::Bool(true));
        assert_eq!(p["overlayCursor"], Value::Bool(true));
    }

    #[test]
    fn argument_errors_exit_2() {
        for args in [
            vec!["bogus"],
            vec!["capture", "--bogus"],
            vec!["capture", "--monitor"],
            vec!["capture", "--monitor=DP-1", "--all"],
            vec!["capture", "--window", "--region", "0,0,10,10"],
            vec!["capture", "--all", "--all"],
            vec!["capture", "--region", "0,0,10"],
            vec!["capture", "--region", "0,0,0,10"],
            vec!["capture", "--region", "0,0,10,0"],
            vec!["capture", "--region", "a,b,c,d"],
            vec!["capture", "--output"],
            vec!["capture", "extra"],
            vec!["record", "--clipboard"],
            vec!["record", "--fps"],
            vec!["capture", "--bitrate", "12M"],
            vec!["stream-stop"],
        ] {
            let args_owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let code = run_screenshot_cli(&args_owned, &mut stdout, &mut stderr);
            assert_eq!(
                code,
                2,
                "{args:?} stderr={}",
                String::from_utf8_lossy(&stderr)
            );
            assert!(stdout.is_empty(), "{args:?}");
            assert!(!stderr.is_empty(), "{args:?}");
        }
    }

    #[test]
    fn help_forms() {
        for args in [
            vec![],
            vec!["--help".to_string()],
            vec!["-h".to_string()],
            vec!["capture".to_string(), "--help".to_string()],
        ] {
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let code = run_screenshot_cli(&args, &mut stdout, &mut stderr);
            assert_eq!(code, 0, "{args:?}");
            assert!(stderr.is_empty());
            let out = String::from_utf8(stdout).unwrap();
            assert!(out.contains("--output -"), "{out}");
            assert!(out.contains("focused monitor"), "{out}");
            assert!(out.contains("XDG_PICTURES_DIR"), "{out}");
        }
    }
}
