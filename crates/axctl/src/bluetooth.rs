use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use axctl_protocol::{Request, read_raw_value, write_value};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::bluetooth_usage::BLUETOOTH_USAGE;
use crate::goformat::go_quote;
use crate::json_text::{indent_json, split_json_array};
use crate::rpc_client::{capitalize, dial_daemon, print_result, rpc_call};

const VALUE_FLAGS: &[&str] = &[
    "adapter",
    "alias",
    "duration",
    "transport",
    "uuid",
    "discoverable-timeout",
    "pairable-timeout",
    "pin",
    "passkey",
];

const BOOL_FLAGS: &[&str] = &[
    "powered",
    "unpowered",
    "discoverable",
    "no-discoverable",
    "pairable",
    "no-pairable",
    "connectable",
    "no-connectable",
    "accept",
    "reject",
];

#[derive(Debug, Default)]
struct BluetoothFlags {
    values: HashMap<String, String>,
    bools: HashMap<String, bool>,
    present: Vec<String>,
    bool_order: Vec<String>,
    uuids: Vec<String>,
    positional: Vec<String>,
}

impl BluetoothFlags {
    fn has(&self, name: &str) -> bool {
        self.present.iter().any(|n| n == name)
    }
}

fn parse_bluetooth_flags(args: &[String]) -> Result<BluetoothFlags, String> {
    let mut flags = BluetoothFlags::default();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            flags.positional.extend_from_slice(&args[i + 1..]);
            break;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let body = &arg[2..];
            let (name, inline, has_inline) = match body.find('=') {
                Some(idx) => (&body[..idx], &body[idx + 1..], true),
                None => (body, "", false),
            };
            if VALUE_FLAGS.contains(&name) {
                let value: String;
                if has_inline {
                    if inline.is_empty() {
                        return Err(format!("--{name} requires a value"));
                    }
                    value = inline.to_string();
                } else {
                    if i + 1 >= args.len() || args[i + 1].is_empty() || args[i + 1].starts_with('-')
                    {
                        return Err(format!("--{name} requires a value"));
                    }
                    i += 1;
                    value = args[i].clone();
                }
                if !flags.has(name) {
                    flags.present.push(name.to_string());
                }
                if name == "uuid" {
                    flags.uuids.push(value);
                } else {
                    flags.values.insert(name.to_string(), value);
                }
            } else if BOOL_FLAGS.contains(&name) {
                let value = if has_inline {
                    parse_bluetooth_bool_value(inline).map_err(|err| format!("--{name}: {err}"))?
                } else {
                    true
                };
                if !flags.has(name) {
                    flags.present.push(name.to_string());
                }
                flags.bools.insert(name.to_string(), value);
                flags.bool_order.push(name.to_string());
            } else {
                return Err(format!("unknown option {}", go_quote(arg)));
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            return Err(format!("unknown option {}", go_quote(arg)));
        }
        flags.positional.push(arg.clone());
        i += 1;
    }
    Ok(flags)
}

fn parse_bluetooth_bool_value(s: &str) -> Result<bool, String> {
    match s.trim().to_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(format!("invalid boolean value {}", go_quote(s))),
    }
}

fn parse_bluetooth_on_off(s: &str) -> Result<bool, String> {
    match s.to_lowercase().as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("expected on or off, got {}", go_quote(s))),
    }
}

pub fn parse_bluetooth_args(args: &[String]) -> Result<(String, Map<String, Value>), String> {
    if args.is_empty() {
        return Err("missing action".to_string());
    }
    let action = args[0].clone();
    let flags = parse_bluetooth_flags(&args[1..])?;
    let mut params = Map::new();
    let method: String;

    let check_allowed = |allowed: &[&str]| -> Result<(), String> {
        for name in &flags.present {
            if !allowed.contains(&name.as_str()) {
                return Err(format!("{action} does not take option --{name}"));
            }
        }
        Ok(())
    };
    let expect_pos = |n: usize| -> Result<(), String> {
        if flags.positional.len() != n {
            return Err(format!(
                "{action} expects {n} argument(s), got {}",
                flags.positional.len()
            ));
        }
        Ok(())
    };
    macro_rules! adapter_only {
        () => {
            check_allowed(&["adapter"])?
        };
    }
    macro_rules! set_adapter {
        () => {
            if flags.has("adapter") {
                params.insert(
                    "adapter".into(),
                    Value::String(flags.values["adapter"].clone()),
                );
            }
        };
    }

    match action.as_str() {
        "status" | "capabilities" | "adapters" | "pairing-pending" => {
            check_allowed(&[])?;
            expect_pos(0)?;
            method = format!("Bluetooth.{}", capitalize(&action));
        }
        "adapter-set" => {
            check_allowed(&[
                "adapter",
                "alias",
                "powered",
                "unpowered",
                "discoverable",
                "no-discoverable",
                "pairable",
                "no-pairable",
                "connectable",
                "no-connectable",
                "discoverable-timeout",
                "pairable-timeout",
            ])?;
            expect_pos(0)?;
            set_adapter!();
            if flags.has("alias") {
                params.insert("alias".into(), Value::String(flags.values["alias"].clone()));
            }
            for name in &flags.bool_order {
                let value = flags.bools[name];
                let effective = if name == "unpowered" || name.starts_with("no-") {
                    !value
                } else {
                    value
                };
                let key = match name.as_str() {
                    "powered" | "unpowered" => "powered",
                    "discoverable" | "no-discoverable" => "discoverable",
                    "pairable" | "no-pairable" => "pairable",
                    "connectable" | "no-connectable" => "connectable",
                    _ => continue,
                };
                params.insert(key.into(), Value::Bool(effective));
            }
            for (flag, key) in [
                ("discoverable-timeout", "discoverable_timeout"),
                ("pairable-timeout", "pairable_timeout"),
            ] {
                if flags.has(flag) {
                    let n: u32 = flags.values[flag]
                        .parse()
                        .map_err(|_| format!("--{flag} must be a non-negative integer"))?;
                    params.insert(key.into(), Value::from(n));
                }
            }
            method = "Bluetooth.AdapterSet".into();
        }
        "power" | "discoverable" | "pairable" => {
            adapter_only!();
            expect_pos(1)?;
            let on = parse_bluetooth_on_off(&flags.positional[0])?;
            set_adapter!();
            let key = match action.as_str() {
                "power" => "powered",
                "discoverable" => "discoverable",
                _ => "pairable",
            };
            params.insert(key.into(), Value::Bool(on));
            method = "Bluetooth.AdapterSet".into();
        }
        "scan" => {
            check_allowed(&["adapter", "duration", "transport", "uuid"])?;
            expect_pos(0)?;
            set_adapter!();
            if flags.has("duration") {
                let seconds: f64 = flags.values["duration"].parse().map_err(|_| {
                    "--duration must be a non-negative number of seconds".to_string()
                })?;
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err("--duration must be a non-negative number of seconds".into());
                }
                params.insert(
                    "duration_ms".into(),
                    Value::from((seconds * 1000.0).round() as i64),
                );
            }
            if let Some(filter) = bluetooth_discovery_filter(&flags)? {
                params.insert("filter".into(), Value::Object(filter));
            }
            method = "Bluetooth.Scan".into();
        }
        "discovery-start" => {
            check_allowed(&["adapter", "transport", "uuid"])?;
            expect_pos(0)?;
            set_adapter!();
            if let Some(filter) = bluetooth_discovery_filter(&flags)? {
                params.insert("filter".into(), Value::Object(filter));
            }
            method = "Bluetooth.DiscoveryStart".into();
        }
        "discovery-stop" => {
            adapter_only!();
            expect_pos(0)?;
            set_adapter!();
            method = "Bluetooth.DiscoveryStop".into();
        }
        "discovery-filters" => {
            adapter_only!();
            expect_pos(0)?;
            set_adapter!();
            method = "Bluetooth.DiscoveryFilters".into();
        }
        "devices" => {
            adapter_only!();
            expect_pos(0)?;
            set_adapter!();
            method = "Bluetooth.Devices".into();
        }
        "device" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.DeviceGet".into();
        }
        "pair" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.Pair".into();
        }
        "cancel-pairing" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.CancelPairing".into();
        }
        "connect" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.Connect".into();
        }
        "disconnect" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.Disconnect".into();
        }
        "connect-profile" | "disconnect-profile" => {
            adapter_only!();
            expect_pos(2)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            params.insert("uuid".into(), Value::String(flags.positional[1].clone()));
            method = format!("Bluetooth.{}", capitalize(&action));
        }
        "remove" | "unpair" => {
            adapter_only!();
            expect_pos(1)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.RemoveDevice".into();
        }
        "trust" | "block" => {
            adapter_only!();
            expect_pos(2)?;
            let on = parse_bluetooth_on_off(&flags.positional[1])?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            params.insert(
                if action == "trust" {
                    "trusted"
                } else {
                    "blocked"
                }
                .into(),
                Value::Bool(on),
            );
            method = "Bluetooth.DeviceSet".into();
        }
        "alias" => {
            adapter_only!();
            expect_pos(2)?;
            set_adapter!();
            params.insert("device".into(), Value::String(flags.positional[0].clone()));
            params.insert("alias".into(), Value::String(flags.positional[1].clone()));
            method = "Bluetooth.DeviceSet".into();
        }
        "pairing-reply" => {
            check_allowed(&["pin", "passkey", "accept", "reject"])?;
            expect_pos(1)?;
            let modes = ["pin", "passkey", "accept", "reject"]
                .iter()
                .filter(|name| flags.has(name))
                .count();
            if modes != 1 {
                return Err(
                    "pairing-reply requires exactly one of --pin, --passkey, --accept, or --reject"
                        .into(),
                );
            }
            params.insert("id".into(), Value::String(flags.positional[0].clone()));
            if flags.has("pin") {
                params.insert("pincode".into(), Value::String(flags.values["pin"].clone()));
            } else if flags.has("passkey") {
                let n: u32 = flags.values["passkey"]
                    .parse()
                    .map_err(|_| "--passkey must be between 0 and 999999".to_string())?;
                if n > 999_999 {
                    return Err("--passkey must be between 0 and 999999".into());
                }
                params.insert("passkey".into(), Value::from(n));
            } else if flags.has("accept") {
                params.insert("accept".into(), Value::Bool(flags.bools["accept"]));
            } else {
                params.insert("accept".into(), Value::Bool(!flags.bools["reject"]));
            }
            method = "Bluetooth.PairingReply".into();
        }
        "pairing-cancel" => {
            check_allowed(&[])?;
            expect_pos(1)?;
            params.insert("id".into(), Value::String(flags.positional[0].clone()));
            method = "Bluetooth.PairingCancel".into();
        }
        _ => return Err(format!("unknown action {}", go_quote(&action))),
    }
    Ok((method, params))
}

fn bluetooth_discovery_filter(
    flags: &BluetoothFlags,
) -> Result<Option<Map<String, Value>>, String> {
    let transport = if flags.has("transport") {
        flags.values["transport"].to_lowercase()
    } else {
        String::new()
    };
    match transport.as_str() {
        "" | "auto" | "bredr" | "le" => {}
        _ => return Err("--transport must be auto, bredr, or le".into()),
    }
    if (transport.is_empty() || transport == "auto") && flags.uuids.is_empty() {
        return Ok(None);
    }
    let mut filter = Map::new();
    if !transport.is_empty() && transport != "auto" {
        filter.insert("transport".into(), Value::String(transport));
    }
    if !flags.uuids.is_empty() {
        filter.insert(
            "uuids".into(),
            Value::Array(
                flags
                    .uuids
                    .iter()
                    .map(|u| Value::String(u.clone()))
                    .collect(),
            ),
        );
    }
    Ok(Some(filter))
}

pub fn run_bluetooth_cli<I: Read, O: Write, E: Write>(
    args: &[String],
    stdin: &mut I,
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    if args.is_empty() || (args.len() == 1 && matches!(args[0].as_str(), "help" | "--help" | "-h"))
    {
        let _ = stdout.write_all(BLUETOOTH_USAGE.as_bytes());
        return 0;
    }
    let (method, params) = match parse_bluetooth_args(args) {
        Ok(parsed) => parsed,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "axctl bluetooth: {err} (see axctl bluetooth --help)"
            );
            return 2;
        }
    };
    if args[0] == "pair" {
        return run_bluetooth_pair(params, stdin, stdout, stderr);
    }
    if args[0] == "devices" && !params.contains_key("adapter") {
        return run_bluetooth_devices_all(stdout, stderr);
    }
    let resp = match rpc_call(&method, Value::Object(params), false) {
        Ok(resp) => resp,
        Err(err) => {
            let _ = writeln!(stderr, "axctl bluetooth: {err}");
            return 1;
        }
    };
    if !resp.error.is_empty() {
        let _ = writeln!(stderr, "axctl bluetooth: {}", resp.error);
        return 1;
    }
    print_result(&resp, stdout);
    0
}

fn run_bluetooth_devices_all<O: Write, E: Write>(stdout: &mut O, stderr: &mut E) -> i32 {
    let resp = match rpc_call("Bluetooth.Adapters", Value::Object(Map::new()), false) {
        Ok(resp) => resp,
        Err(err) => {
            let _ = writeln!(stderr, "axctl bluetooth: {err}");
            return 1;
        }
    };
    if !resp.error.is_empty() {
        let _ = writeln!(stderr, "axctl bluetooth: {}", resp.error);
        return 1;
    }
    let Some(adapters) = resp.result_raw().map(split_json_array) else {
        let _ = writeln!(
            stderr,
            "axctl bluetooth: invalid adapters response: missing result"
        );
        return 1;
    };
    let mut combined: Vec<String> = Vec::new();
    for adapter_raw in &adapters {
        let Some(adapter_id) = serde_json::from_str::<Value>(adapter_raw)
            .ok()
            .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
        else {
            let _ = writeln!(
                stderr,
                "axctl bluetooth: invalid adapters response: missing id"
            );
            return 1;
        };
        let r = match rpc_call(
            "Bluetooth.Devices",
            serde_json::json!({"adapter": adapter_id}),
            false,
        ) {
            Ok(r) => r,
            Err(err) => {
                let _ = writeln!(stderr, "axctl bluetooth: {err}");
                return 1;
            }
        };
        if !r.error.is_empty() {
            let _ = writeln!(stderr, "axctl bluetooth: {}", r.error);
            return 1;
        }
        let Some(raw) = r.result_raw() else {
            let _ = writeln!(
                stderr,
                "axctl bluetooth: invalid devices response: missing result"
            );
            return 1;
        };
        combined.extend(split_json_array(raw));
    }
    if combined.is_empty() {
        let _ = writeln!(stdout, "[]");
        return 0;
    }
    let mut out = String::from("[\n");
    for (i, element) in combined.iter().enumerate() {
        let indented = indent_json(element);
        for (j, line) in indented.lines().enumerate() {
            if j > 0 {
                out.push('\n');
            }
            out.push_str("  ");
            out.push_str(line);
        }
        if i + 1 < combined.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push(']');
    let _ = writeln!(stdout, "{out}");
    0
}

#[derive(Debug, Clone, Default, Deserialize)]
struct PairingPrompt {
    #[serde(default)]
    id: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    pincode: String,
    #[serde(default)]
    passkey: Option<u32>,
    #[serde(default)]
    entered: u32,
    #[serde(default)]
    uuid: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct BluetoothEventWire {
    #[serde(rename = "type", default)]
    event_type: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    pairing: Option<PairingPrompt>,
}

struct PairSession<'a, I: Read, O: Write> {
    reader: BufReader<&'a mut I>,
    stdout: &'a mut O,
    handled: HashSet<String>,
    displayed: HashSet<String>,
}

impl<I: Read, O: Write> PairSession<'_, I, O> {
    fn write(&mut self, text: &str) {
        let _ = self.stdout.write_all(text.as_bytes());
        let _ = self.stdout.flush();
    }

    fn read_line(&mut self) -> (String, bool) {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => (String::new(), true),
            Ok(_) => (line.trim().to_string(), false),
            Err(_) => (line.trim().to_string(), true),
        }
    }

    fn reply(&self, mut params: Map<String, Value>) {
        let _ = params;
        let _ = rpc_call("Bluetooth.PairingReply", Value::Object(params), false);
    }

    fn cancel(&self, id: &str) {
        let _ = rpc_call(
            "Bluetooth.PairingCancel",
            serde_json::json!({"id": id}),
            false,
        );
    }

    fn handle_prompt(&mut self, prompt: &PairingPrompt) {
        match prompt.kind.as_str() {
            "pin-code-display" => {
                let key = format!("{}|{}|{}", prompt.id, prompt.kind, prompt.entered);
                if !self.displayed.insert(key) {
                    return;
                }
                self.write(&format!(
                    "PIN for {} ({}): {}\n",
                    prompt.device, prompt.name, prompt.pincode
                ));
            }
            "passkey-display" => {
                let key = format!("{}|{}|{}", prompt.id, prompt.kind, prompt.entered);
                if !self.displayed.insert(key) {
                    return;
                }
                self.write(&format!(
                    "Passkey {:06} for {} ({}) ({} entered)\n",
                    prompt.passkey.unwrap_or(0),
                    prompt.device,
                    prompt.name,
                    prompt.entered
                ));
            }
            "pin-code-request" => {
                if !self.handled.insert(prompt.id.clone()) {
                    return;
                }
                for attempt in 0..2 {
                    self.write(&format!(
                        "Enter PIN for {} ({}): ",
                        prompt.device, prompt.name
                    ));
                    let (line, had_err) = self.read_line();
                    if line.is_empty() && had_err {
                        self.cancel(&prompt.id);
                        return;
                    }
                    if valid_bluetooth_pin(&line) {
                        let mut params = Map::new();
                        params.insert("id".into(), Value::String(prompt.id.clone()));
                        params.insert("pincode".into(), Value::String(line));
                        self.reply(params);
                        return;
                    }
                    if attempt == 0 {
                        self.write("Invalid PIN, try again.\n");
                        continue;
                    }
                    self.cancel(&prompt.id);
                    return;
                }
            }
            "passkey-request" => {
                if !self.handled.insert(prompt.id.clone()) {
                    return;
                }
                self.write(&format!(
                    "Enter passkey (0-999999) for {} ({}): ",
                    prompt.device, prompt.name
                ));
                let (line, had_err) = self.read_line();
                if line.is_empty() && had_err {
                    self.cancel(&prompt.id);
                    return;
                }
                let parsed: Result<u32, _> = line.parse();
                match parsed {
                    Ok(n) if n <= 999_999 => {
                        let mut params = Map::new();
                        params.insert("id".into(), Value::String(prompt.id.clone()));
                        params.insert("passkey".into(), Value::from(n));
                        self.reply(params);
                    }
                    _ => self.cancel(&prompt.id),
                }
            }
            "confirm-passkey" => {
                if !self.handled.insert(prompt.id.clone()) {
                    return;
                }
                self.write(&format!(
                    "Confirm passkey {:06} for {} ({})? [y/N]: ",
                    prompt.passkey.unwrap_or(0),
                    prompt.device,
                    prompt.name
                ));
                let (line, _) = self.read_line();
                let mut params = Map::new();
                params.insert("id".into(), Value::String(prompt.id.clone()));
                params.insert("accept".into(), Value::Bool(is_bluetooth_yes(&line)));
                self.reply(params);
            }
            "authorize" | "authorize-service" => {
                if !self.handled.insert(prompt.id.clone()) {
                    return;
                }
                let extra = if prompt.kind == "authorize-service" && !prompt.uuid.is_empty() {
                    format!(" service {}", prompt.uuid)
                } else {
                    String::new()
                };
                self.write(&format!(
                    "Allow pairing{extra} for {} ({})? [y/N]: ",
                    prompt.device, prompt.name
                ));
                let (line, _) = self.read_line();
                let mut params = Map::new();
                params.insert("id".into(), Value::String(prompt.id.clone()));
                params.insert("accept".into(), Value::Bool(is_bluetooth_yes(&line)));
                self.reply(params);
            }
            _ => {}
        }
    }
}

fn valid_bluetooth_pin(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 16
        && s.bytes()
            .all(|c| c.is_ascii_digit() || c.is_ascii_alphabetic())
}

fn is_bluetooth_yes(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

fn start_bluetooth_subscription() -> Option<mpsc::Receiver<BluetoothEventWire>> {
    let conn: UnixStream = dial_daemon(false).ok()?;
    let mut writer = conn.try_clone().ok()?;
    let request = Request::new(
        Value::from(1),
        "System.Subscribe".to_string(),
        Value::Object(Map::new()),
    );
    write_value(&mut writer, &request).ok()?;
    let (sender, receiver) = mpsc::sync_channel::<BluetoothEventWire>(16);
    thread::spawn(move || {
        let mut reader = BufReader::new(conn);
        loop {
            let Ok(Some(raw)) = read_raw_value(&mut reader) else {
                return;
            };
            let Ok(msg) = serde_json::from_str::<Value>(&raw) else {
                continue;
            };
            let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
            if method != "Event.BluetoothPairingPrompt"
                && method != "Event.BluetoothPairingCanceled"
            {
                continue;
            }
            let Some(params) = msg.get("params") else {
                continue;
            };
            let Ok(event) = serde_json::from_value::<BluetoothEventWire>(params.clone()) else {
                continue;
            };
            if sender.send(event).is_err() {
                return;
            }
        }
    });
    Some(receiver)
}

fn run_bluetooth_pair<I: Read, O: Write, E: Write>(
    params: Map<String, Value>,
    stdin: &mut I,
    stdout: &mut O,
    stderr: &mut E,
) -> i32 {
    let device = params
        .get("device")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let events = start_bluetooth_subscription();
    let (pair_sender, pair_receiver) = mpsc::channel();
    thread::spawn(move || {
        let result = rpc_call("Bluetooth.Pair", Value::Object(params), false);
        let _ = pair_sender.send(result);
    });

    let mut session = PairSession {
        reader: BufReader::new(stdin),
        stdout,
        handled: HashSet::new(),
        displayed: HashSet::new(),
    };
    let mut events = events;
    let mut last_poll = Instant::now();
    loop {
        if let Ok(result) = pair_receiver.try_recv() {
            return match result {
                Err(err) => {
                    let _ = writeln!(stderr, "axctl bluetooth: {err}");
                    1
                }
                Ok(resp) if !resp.error.is_empty() => {
                    let _ = writeln!(stderr, "axctl bluetooth: {}", resp.error);
                    1
                }
                Ok(_) => {
                    let _ = writeln!(session.stdout, "Paired {device}");
                    0
                }
            };
        }
        match &events {
            Some(receiver) => match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => {
                    if event.event_type == "pairing-canceled" {
                        let (device_name, name) = match &event.pairing {
                            Some(p) => (p.device.clone(), p.name.clone()),
                            None => (event.device.clone(), String::new()),
                        };
                        if !event.reason.is_empty() {
                            let _ = writeln!(
                                stderr,
                                "Pairing canceled for {device_name} ({name}): {}",
                                event.reason
                            );
                        } else {
                            let _ = writeln!(stderr, "Pairing canceled for {device_name} ({name})");
                        }
                    } else if let Some(prompt) = &event.pairing {
                        let prompt = prompt.clone();
                        session.handle_prompt(&prompt);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => events = None,
            },
            None => match pair_receiver.recv_timeout(Duration::from_millis(250)) {
                Ok(result) => {
                    return match result {
                        Err(err) => {
                            let _ = writeln!(stderr, "axctl bluetooth: {err}");
                            1
                        }
                        Ok(resp) if !resp.error.is_empty() => {
                            let _ = writeln!(stderr, "axctl bluetooth: {}", resp.error);
                            1
                        }
                        Ok(_) => {
                            let _ = writeln!(session.stdout, "Paired {device}");
                            0
                        }
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = writeln!(stderr, "axctl bluetooth: reading response: EOF");
                    return 1;
                }
            },
        }
        if last_poll.elapsed() >= Duration::from_millis(250) {
            last_poll = Instant::now();
            if let Ok(resp) = rpc_call("Bluetooth.PairingPending", Value::Object(Map::new()), false)
            {
                if resp.error.is_empty() {
                    if let Some(Value::Array(pending)) = resp.result_value() {
                        for item in pending {
                            if let Ok(prompt) = serde_json::from_value::<PairingPrompt>(item) {
                                session.handle_prompt(&prompt);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<(String, Map<String, Value>), String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse_bluetooth_args(&args)
    }

    #[test]
    fn parse_cases() {
        let (method, params) = parse(&["status"]).unwrap();
        assert_eq!(method, "Bluetooth.Status");
        assert!(params.is_empty());

        let (method, params) = parse(&["power", "on", "--adapter", "hci0"]).unwrap();
        assert_eq!(method, "Bluetooth.AdapterSet");
        assert_eq!(params["powered"], Value::Bool(true));
        assert_eq!(params["adapter"], Value::String("hci0".into()));

        let (_, params) =
            parse(&["adapter-set", "--unpowered", "--no-discoverable=false"]).unwrap();
        assert_eq!(params["powered"], Value::Bool(false));
        assert_eq!(params["discoverable"], Value::Bool(true));

        let (_, params) = parse(&["adapter-set", "--discoverable-timeout", "30"]).unwrap();
        assert_eq!(params["discoverable_timeout"], Value::from(30));

        let (method, params) = parse(&[
            "scan",
            "--duration",
            "2.5",
            "--transport",
            "le",
            "--uuid",
            "180f",
            "--uuid=180a",
        ])
        .unwrap();
        assert_eq!(method, "Bluetooth.Scan");
        assert_eq!(params["duration_ms"], Value::from(2500));
        assert_eq!(params["filter"]["transport"], Value::String("le".into()));
        assert_eq!(
            params["filter"]["uuids"],
            serde_json::json!(["180f", "180a"])
        );

        let (_, params) = parse(&["scan", "--transport", "auto"]).unwrap();
        assert!(!params.contains_key("filter"));

        let (method, params) = parse(&["device", "AA:BB"]).unwrap();
        assert_eq!(method, "Bluetooth.DeviceGet");
        assert_eq!(params["device"], Value::String("AA:BB".into()));

        let (method, params) = parse(&["remove", "AA:BB"]).unwrap();
        assert_eq!(method, "Bluetooth.RemoveDevice");

        let (method, params) = parse(&["trust", "AA:BB", "off"]).unwrap();
        assert_eq!(method, "Bluetooth.DeviceSet");
        assert_eq!(params["trusted"], Value::Bool(false));

        let (_, params) = parse(&["pairing-reply", "id1", "--passkey", "123456"]).unwrap();
        assert_eq!(params["passkey"], Value::from(123456));
        let (_, params) = parse(&["pairing-reply", "id1", "--reject"]).unwrap();
        assert_eq!(params["accept"], Value::Bool(false));
        let (_, params) = parse(&["pairing-reply", "id1", "--accept=false"]).unwrap();
        assert_eq!(params["accept"], Value::Bool(false));
    }

    #[test]
    fn parse_errors() {
        for args in [
            &["status", "extra"][..],
            &["status", "--adapter", "hci0"][..],
            &["power"][..],
            &["power", "maybe"][..],
            &["adapter-set", "--discoverable-timeout", "-1"][..],
            &["scan", "--duration", "-1"][..],
            &["scan", "--duration", "banana"][..],
            &["scan", "--transport", "wifi"][..],
            &["device"][..],
            &["pairing-reply", "id1"][..],
            &["pairing-reply", "id1", "--pin", "1", "--accept"][..],
            &["pairing-reply", "id1", "--passkey", "1000000"][..],
            &["pairing-cancel"][..],
            &["bogus"][..],
            &["status", "--bogus"][..],
            &["status", "-x"][..],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn run_help_and_usage_errors() {
        let mut stdin = std::io::empty();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        assert_eq!(
            run_bluetooth_cli(&[], &mut stdin, &mut stdout, &mut stderr),
            0
        );
        assert!(String::from_utf8_lossy(&stdout).contains("Usage: axctl bluetooth"));
        stdout.clear();
        let args = vec!["bogus".to_string()];
        assert_eq!(
            run_bluetooth_cli(&args, &mut stdin, &mut stdout, &mut stderr),
            2
        );
        assert!(String::from_utf8_lossy(&stderr).contains("(see axctl bluetooth --help)"));
    }

    #[test]
    fn pin_validation() {
        assert!(valid_bluetooth_pin("1234"));
        assert!(valid_bluetooth_pin("AbC9"));
        assert!(!valid_bluetooth_pin(""));
        assert!(!valid_bluetooth_pin("12345678901234567"));
        assert!(!valid_bluetooth_pin("12-34"));
        assert!(is_bluetooth_yes("YES"));
        assert!(!is_bluetooth_yes("yep"));
    }
}
