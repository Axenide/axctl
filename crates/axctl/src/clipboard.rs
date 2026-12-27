use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Map, Value};

use crate::json_text::indent_json;
use crate::rpc_client::{RpcError, capitalize, rpc_call};

pub const CLIPBOARD_COPY_LIMIT: usize = 16 << 20;
pub const CLIPBOARD_USAGE: &str = "Usage: axctl clipboard <action>\n\n  copy [--mime MIME]            Copy bytes from stdin (default: text/plain;charset=utf-8)\n  paste [--mime MIME] [--id ID] Write current or historical bytes to stdout\n  history [list]                List history metadata as JSON\n  history clear                 Delete all stored items; leave the active selection intact\n  history delete ID             Delete one stored item\n  history move ID POSITION      Move a stored item to a 1-based position\n  restore ID                    Advertise a history item's representations as the current clipboard\n  clear                        Clear only the active selection; leave history intact\n  types                        List active selection MIME types as a JSON array\n  status                        Show clipboard availability and MIME types as JSON\n";

fn fail<E: Write>(stderr: &mut E, message: String) -> i32 {
    let _ = writeln!(stderr, "axctl clipboard: {message}");
    1
}

pub fn run_clipboard_cli<I: Read, O: Write, E: Write>(
    args: &[String],
    stdin: &mut I,
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    if args.is_empty() || (args.len() == 1 && (args[0] == "--help" || args[0] == "-h")) {
        return match stdout.write_all(CLIPBOARD_USAGE.as_bytes()) {
            Ok(()) => 0,
            Err(err) => fail(stderr, format!("writing help: {err}")),
        };
    }
    let (method, mut params) = match parse_clipboard_args(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "axctl clipboard: {err} (see axctl clipboard --help)"
            );
            return 2;
        }
    };
    if method == "Clipboard.Copy" {
        let mut data = Vec::new();
        if let Err(err) = stdin
            .take((CLIPBOARD_COPY_LIMIT + 1) as u64)
            .read_to_end(&mut data)
        {
            return fail(stderr, format!("reading stdin: {err}"));
        }
        if data.len() > CLIPBOARD_COPY_LIMIT {
            return fail(stderr, "stdin exceeds 16 MiB".to_string());
        }
        params.insert("data".into(), Value::String(BASE64.encode(&data)));
    }

    let resp = match rpc_call(&method, Value::Object(params), true) {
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

    match method.as_str() {
        "Clipboard.Copy"
        | "Clipboard.Restore"
        | "Clipboard.Clear"
        | "Clipboard.HistoryClear"
        | "Clipboard.HistoryDelete"
        | "Clipboard.HistoryMove" => {
            if resp.result_value() != Some(Value::Bool(true)) {
                return fail(stderr, "daemon did not confirm success".to_string());
            }
        }
        "Clipboard.Paste" => {
            let Some(data_b64) = resp
                .result_value()
                .and_then(|v| v.get("data").and_then(Value::as_str).map(str::to_string))
            else {
                return fail(stderr, "invalid paste response".to_string());
            };
            let Ok(data) = BASE64.decode(data_b64.as_bytes()) else {
                return fail(stderr, "invalid paste data".to_string());
            };
            if stdout.write_all(&data).is_err() {
                return fail(stderr, "writing clipboard bytes: broken pipe".to_string());
            }
        }
        _ => {
            let raw = resp.result_raw().unwrap_or("null");
            if writeln!(stdout, "{}", indent_json(raw)).is_err() {
                return fail(stderr, "writing result: broken pipe".to_string());
            }
        }
    }
    0
}

pub fn parse_clipboard_args(args: &[String]) -> Result<(String, Map<String, Value>), String> {
    let action = &args[0];
    let mut values = &args[1..];
    let mut params = Map::new();
    match action.as_str() {
        "copy" | "paste" => {
            while !values.is_empty() {
                let option = &values[0];
                let key = match option.as_str() {
                    "--mime" => "mimeType",
                    "--id" if action == "paste" => "id",
                    _ => return Err(format!("unexpected argument to {action}")),
                };
                if values.len() < 2 || values[1].is_empty() || values[1].starts_with('-') {
                    return Err(format!("{option} requires a value"));
                }
                if params.contains_key(key) {
                    return Err(format!("{option} may only be specified once"));
                }
                params.insert(key.into(), Value::String(values[1].clone()));
                values = &values[2..];
            }
            if action == "copy" && !params.contains_key("mimeType") {
                params.insert(
                    "mimeType".into(),
                    Value::String("text/plain;charset=utf-8".into()),
                );
            }
        }
        "restore" => {
            if values.len() != 1 || values[0].is_empty() || values[0].starts_with('-') {
                return Err("restore requires one history ID".to_string());
            }
            params.insert("id".into(), Value::String(values[0].clone()));
        }
        "history" => return parse_clipboard_history_args(values),
        "status" | "clear" | "types" => {
            if !values.is_empty() {
                return Err(format!("{action} does not accept arguments"));
            }
        }
        _ => return Err("unknown action".to_string()),
    }
    Ok((format!("Clipboard.{}", capitalize(action)), params))
}

fn parse_clipboard_history_args(args: &[String]) -> Result<(String, Map<String, Value>), String> {
    let mut params = Map::new();
    if args.is_empty() || (args.len() == 1 && args[0] == "list") {
        return Ok(("Clipboard.History".into(), params));
    }
    match args[0].as_str() {
        "clear" => {
            if args.len() == 1 {
                return Ok(("Clipboard.HistoryClear".into(), params));
            }
        }
        "delete" | "move" => {
            let want = if args[0] == "move" { 3 } else { 2 };
            if args.len() != want || args[1].is_empty() || args[1].starts_with('-') {
                return Err("expected history [list|clear|delete ID|move ID POSITION]".to_string());
            }
            params.insert("id".into(), Value::String(args[1].clone()));
            if args[0] == "delete" {
                return Ok(("Clipboard.HistoryDelete".into(), params));
            }
            let position: i64 = match args[2].parse() {
                Ok(p) if p >= 1 => p,
                _ => {
                    return Err("history position must be a positive integer".to_string());
                }
            };
            params.insert("position".into(), Value::from(position));
            return Ok(("Clipboard.HistoryMove".into(), params));
        }
        _ => {}
    }
    Err("expected history [list|clear|delete ID|move ID POSITION]".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use axctl_ipc::Bundle;
    use axctl_server::{Category, CategoryHandler, HandlerCtx, Server, ServerOptions};
    use serde_json::value::RawValue;

    fn parse(args: &[&str]) -> Result<(String, Map<String, Value>), String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse_clipboard_args(&args)
    }

    #[test]
    fn parse_cases() {
        let (method, params) = parse(&["copy"]).unwrap();
        assert_eq!(method, "Clipboard.Copy");
        assert_eq!(
            params["mimeType"],
            Value::String("text/plain;charset=utf-8".into())
        );
        let (method, params) = parse(&["history", "move", "123", "2"]).unwrap();
        assert_eq!(method, "Clipboard.HistoryMove");
        assert_eq!(params["position"], Value::from(2));
        let (method, _) = parse(&["history"]).unwrap();
        assert_eq!(method, "Clipboard.History");
        for args in [
            &["copy", "--mime"][..],
            &["copy", "--id", "123"][..],
            &["copy", "payload"][..],
            &["paste", "--id", "--mime"][..],
            &["paste", "--id", "a", "--id", "b"][..],
            &["restore"][..],
            &["restore", "a", "b"][..],
            &["history", "extra"][..],
            &["status", "--mime", "text/plain"][..],
            &["clear", "extra"][..],
            &["types", "extra"][..],
            &["history", "clear", "extra"][..],
            &["history", "delete"][..],
            &["history", "move", "id", "0"][..],
            &["history", "move", "id", "abc"][..],
            &["history", "move", "id"][..],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    struct Recording {
        calls: Arc<Mutex<Vec<(String, Option<Value>)>>>,
        results: HashMap<String, Value>,
    }

    impl CategoryHandler for Recording {
        fn handle(
            &self,
            _ctx: &HandlerCtx,
            action: &str,
            params: Option<&RawValue>,
        ) -> Result<Option<Box<RawValue>>, String> {
            let value = params.and_then(|raw| serde_json::from_str(raw.get()).ok());
            self.calls.lock().unwrap().push((action.to_string(), value));
            Ok(self.results.get(action).map(axctl_protocol::raw_value))
        }
    }

    #[test]
    fn binary_round_trip_against_rust_server() {
        let payload: &[u8] = &[0, 0xff, b'\r', b'\n', 0x80];
        let encoded = BASE64.encode(payload);
        let mut results: HashMap<String, Value> = HashMap::new();
        results.insert("Copy".into(), Value::Bool(true));
        results.insert(
            "Paste".into(),
            serde_json::json!({"mimeType": "image/png", "data": encoded}),
        );
        results.insert(
            "Types".into(),
            serde_json::json!(["image/png", "text/plain"]),
        );
        results.insert("HistoryMove".into(), Value::Bool(true));

        let path = std::env::temp_dir().join(format!(
            "axctl-clipboard-cli-test-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        // SAFETY: only this test dials through AXCTL_SOCKET in this binary
        // while it runs; cases below run sequentially.
        unsafe { std::env::set_var("AXCTL_SOCKET", &path) };
        let listener = UnixListener::bind(&path).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut handlers: HashMap<Category, Arc<dyn CategoryHandler>> = HashMap::new();
        handlers.insert(
            Category::Clipboard,
            Arc::new(Recording {
                calls: calls.clone(),
                results,
            }),
        );
        let server = Arc::new(Server::with_options(
            Bundle::default(),
            path.clone(),
            ServerOptions {
                handlers,
                ..ServerOptions::default()
            },
        ));
        thread::spawn(move || {
            let _ = server.serve(listener);
        });

        let mut stdout: Vec<u8> = Vec::new();
        let mut stderr: Vec<u8> = Vec::new();
        let mut stdin = Cursor::new(payload.to_vec());
        let code = run_clipboard_cli(
            &["copy".into(), "--mime".into(), "image/png".into()],
            &mut stdin,
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));

        let mut stdin = Cursor::new(Vec::new());
        let code = run_clipboard_cli(
            &[
                "paste".into(),
                "--mime".into(),
                "image/png".into(),
                "--id".into(),
                "123".into(),
            ],
            &mut stdin,
            &mut stdout,
            &mut stderr,
        );
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
        assert_eq!(stdout, payload);

        stdout.clear();
        let code = run_clipboard_cli(&["types".into()], &mut stdin, &mut stdout, &mut stderr);
        assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            "[\n  \"image/png\",\n  \"text/plain\"\n]\n"
        );

        let recorded = calls.lock().unwrap().clone();
        assert_eq!(recorded[0].0, "Copy");
        assert_eq!(
            recorded[0].1,
            Some(serde_json::json!({"mimeType": "image/png", "data": BASE64.encode(payload)}))
        );
        assert_eq!(
            recorded[1].1,
            Some(serde_json::json!({"mimeType": "image/png", "id": "123"}))
        );
        assert_eq!(recorded[2].0, "Types");
    }

    #[test]
    fn stdin_limit_matches_go() {
        // Parse fails before touching stdin for bad args; the oversize
        // path needs no daemon because it aborts before dialing.
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut stdin = Cursor::new(vec![0u8; CLIPBOARD_COPY_LIMIT + 2]);
        let code = run_clipboard_cli(&["copy".into()], &mut stdin, &mut stdout, &mut stderr);
        assert_eq!(code, 1);
        assert!(String::from_utf8_lossy(&stderr).contains("stdin exceeds 16 MiB"));
        assert_eq!(stdin.position(), (CLIPBOARD_COPY_LIMIT + 1) as u64);
    }
}
