use std::io::BufReader;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use axctl::bluetooth::run_bluetooth_cli;
use axctl::clipboard::run_clipboard_cli;
use axctl::docs::run_docs_command;
use axctl::media::run_media_cli;
use axctl::rpc_client::{dial_daemon, handle_rpc};
use axctl::screenshot::run_screenshot_cli;
use axctl::source::run_source_command;
use axctl::usage::USAGE_TEXT;
use axctl_ipc::Bundle;
use axctl_protocol::{Request, read_raw_value, write_value};
use axctl_server::Server;
use axctl_transport::default_socket_path;
use serde_json::Value;

fn version() -> &'static str {
    option_env!("AXCTL_VERSION").unwrap_or("dev")
}

fn print_usage() {
    print!("{USAGE_TEXT}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();

    if args.len() >= 2 {
        match args[1].as_str() {
            "--version" | "-v" | "version" => {
                println!("axctl {}", version());
                return 0;
            }
            "docs" | "skill" => {
                return run_docs_command(&args[1], &args[2..], &mut stdout, &mut stderr);
            }
            "source" => {
                return run_source_command(&args[2..], &mut stdout, &mut stderr);
            }
            _ => {}
        }
    }

    if args.len() < 2 {
        print_usage();
        return 0;
    }

    // Parse -c before the command (only meaningful for daemon, but
    // consumed before any command exactly like the Go CLI).
    let mut custom_config = String::new();
    let mut i = 1;
    while i < args.len() && args[i] != "daemon" {
        if args[i] == "-c" && i + 1 < args.len() {
            custom_config = args[i + 1].clone();
            i += 2;
        } else {
            break;
        }
    }
    let remaining = &args[i..];
    if remaining.is_empty() {
        print_usage();
        return 0;
    }

    match remaining[0].as_str() {
        "daemon" => run_daemon(&custom_config),
        "subscribe" => run_subscribe(),
        "media" => run_media_cli(&remaining[1..], &mut stdout, &mut stderr),
        "clipboard" => {
            let mut stdin = std::io::stdin().lock();
            run_clipboard_cli(&remaining[1..], &mut stdin, &mut stdout, &mut stderr)
        }
        "screenshot" => run_screenshot_cli(&remaining[1..], &mut stdout, &mut stderr),
        "bluetooth" => {
            let mut stdin = std::io::stdin().lock();
            run_bluetooth_cli(&remaining[1..], &mut stdin, &mut stdout, &mut stderr)
        }
        "window" | "workspace" | "monitor" | "layout" | "config" | "system" | "darkmode"
        | "brightness" | "overview" | "application" | "icon" | "notification" | "network"
        | "audio" => {
            if remaining.len() < 2 {
                print_usage();
                return 0;
            }
            handle_rpc(&remaining[0], &remaining[1..], &mut stdout);
            0
        }
        _ => {
            print_usage();
            0
        }
    }
}

fn run_subscribe() -> i32 {
    let stream = match dial_daemon(false) {
        Ok(stream) => stream,
        Err(err) => {
            println!("Error connecting to daemon: {err}");
            return 1;
        }
    };
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(err) => {
            println!("Connection closed or error: {err}");
            return 1;
        }
    };
    let request = Request::new(
        Value::from(1),
        "System.Subscribe".to_string(),
        Value::Object(serde_json::Map::new()),
    );
    let _ = write_value(&mut writer, &request);

    let mut reader = BufReader::new(stream);
    loop {
        match read_raw_value(&mut reader) {
            Ok(Some(raw)) => {
                let is_notification = serde_json::from_str::<Value>(&raw)
                    .ok()
                    .and_then(|v| v.get("jsonrpc").and_then(Value::as_str).map(str::to_string))
                    == Some("2.0".to_string());
                if is_notification {
                    println!("{raw}");
                }
            }
            Ok(None) => {
                println!("Connection closed or error: EOF");
                return 1;
            }
            Err(err) => {
                println!("Connection closed or error: {err}");
                return 1;
            }
        }
    }
}

static SIGNAL_RECEIVED: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_signum: i32) {
    SIGNAL_RECEIVED.store(true, Ordering::SeqCst);
}

/// Compositor detection placeholder until the adapters land: reports no
/// compositor, matching the daemon's zero-bundle startup path.
fn detect_compositor() -> (Bundle, Option<String>) {
    (
        Bundle::default(),
        Some("MANGO_INSTANCE_SIGNATURE not set".to_string()),
    )
}

fn run_daemon(custom_config: &str) -> i32 {
    let _ = custom_config;
    let (bundle, detect_err) = detect_compositor();
    match &detect_err {
        None => {}
        Some(err) => {
            println!(
                "No supported compositor detected; starting without compositor-dependent features: {err}"
            );
        }
    }
    if detect_err.is_none() {
        println!("Detected compositor: {}", bundle.backend_name());
    }
    println!("Creating server...");

    let socket_path: PathBuf = default_socket_path();
    if std::os::unix::net::UnixStream::connect(&socket_path).is_ok() {
        println!("Error: axctl daemon is already running.");
        return 1;
    }
    if let Err(err) = std::fs::remove_file(&socket_path) {
        if err.kind() != std::io::ErrorKind::NotFound {
            println!(
                "Warning: could not remove stale socket {}: {err}",
                socket_path.display()
            );
        }
    }

    let server = Arc::new(Server::new(bundle, socket_path.clone()));
    let runner = server.clone();
    println!("Starting axctl daemon on {}", socket_path.display());
    thread::spawn(move || {
        if let Err(err) = runner.start() {
            println!("Server error: {err}");
            std::process::exit(1);
        }
    });

    // SAFETY: registering a plain flag-setting handler is async-signal-safe.
    unsafe {
        libc::signal(libc::SIGINT, on_signal as *const () as usize);
        libc::signal(libc::SIGTERM, on_signal as *const () as usize);
    }
    while !SIGNAL_RECEIVED.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&socket_path);
    0
}
