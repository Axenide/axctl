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
        "daemon" => {
            // Release the stdio locks: daemon threads print from many
            // threads, and holding stdout()/stderr() locks here would
            // block every println!/eprintln! outside the main thread.
            drop(stdout);
            drop(stderr);
            run_daemon(&custom_config)
        }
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

struct MainStatusProbe {
    applications: bool,
    media: bool,
    notifications: Option<Arc<axctl_notifications::Service>>,
    tray: Option<Arc<axctl_tray::Service>>,
    bluetooth: Arc<axctl_bluetooth::Service>,
    audio: Arc<axctl_audio::Service>,
    network: Arc<axctl_network::Service>,
}

impl axctl_server::ServiceStatusProbe for MainStatusProbe {
    fn flags(&self) -> axctl_server::ServiceStatusFlags {
        axctl_server::ServiceStatusFlags {
            applications: self.applications,
            icons: true,
            media: self.media,
            notifications: self
                .notifications
                .as_ref()
                .is_some_and(|service| service.status() == "available"),
            tray: self
                .tray
                .as_ref()
                .is_some_and(|service| service.status() == "available"),
            screenshot: true,
            bluetooth: !self.bluetooth.disabled(),
            audio: !self.audio.disabled(),
            network: !self.network.disabled(),
            ..Default::default()
        }
    }
}

fn mango_session_detected() -> bool {
    if !std::env::var("MANGO_INSTANCE_SIGNATURE")
        .unwrap_or_default()
        .is_empty()
    {
        return true;
    }
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .any(|desktop| desktop.trim().eq_ignore_ascii_case("mango"))
}

struct Detected {
    bundle: Bundle,
    type_name: Option<&'static str>,
    descriptor: Option<Arc<dyn axctl_ipc::BackendDescriptor>>,
}

fn detect_compositor() -> (Detected, Option<String>) {
    if mango_session_detected() {
        // A Mango session tries Mango only.
        return match axctl_mango::Mango::new() {
            Ok(mango) => {
                let instance = Arc::new(mango);
                let descriptor: Arc<dyn axctl_ipc::BackendDescriptor> = instance.clone();
                (
                    Detected {
                        bundle: instance.bundle(),
                        type_name: Some("*mango.Mango"),
                        descriptor: Some(descriptor),
                    },
                    None,
                )
            }
            Err(err) => (
                Detected {
                    bundle: Bundle::default(),
                    type_name: None,
                    descriptor: None,
                },
                Some(err),
            ),
        };
    }
    if let Ok(hyprland) = axctl_hyprland::Hyprland::new() {
        let instance = Arc::new(hyprland);
        let descriptor: Arc<dyn axctl_ipc::BackendDescriptor> = instance.clone();
        return (
            Detected {
                bundle: instance.bundle(),
                type_name: Some("*hyprland.Hyprland"),
                descriptor: Some(descriptor),
            },
            None,
        );
    }
    if let Ok(niri) = axctl_niri::Niri::new() {
        let instance = Arc::new(niri);
        let descriptor: Arc<dyn axctl_ipc::BackendDescriptor> = instance.clone();
        return (
            Detected {
                bundle: instance.bundle(),
                type_name: Some("*niri.Niri"),
                descriptor: Some(descriptor),
            },
            None,
        );
    }
    if let Ok(mango) = axctl_mango::Mango::new() {
        let instance = Arc::new(mango);
        let descriptor: Arc<dyn axctl_ipc::BackendDescriptor> = instance.clone();
        return (
            Detected {
                bundle: instance.bundle(),
                type_name: Some("*mango.Mango"),
                descriptor: Some(descriptor),
            },
            None,
        );
    }
    (
        Detected {
            bundle: Bundle::default(),
            type_name: None,
            descriptor: None,
        },
        Some("MANGO_INSTANCE_SIGNATURE not set".to_string()),
    )
}

fn run_daemon(custom_config: &str) -> i32 {
    let (detected, detect_err) = detect_compositor();
    let bundle = detected.bundle.clone();
    match &detect_err {
        None => {
            if let Some(type_name) = detected.type_name {
                println!("Detected compositor: {type_name}");
            }
        }
        Some(err) => {
            println!(
                "No supported compositor detected; starting without compositor-dependent features: {err}"
            );
        }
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

    let mut renderers: axctl_config::RendererRegistry = Default::default();
    renderers.insert(
        "hyprland".to_string(),
        Arc::new(axctl_hyprland::Hyprland::headless()) as Arc<dyn axctl_ipc::BackendDescriptor>,
    );
    renderers.insert(
        "niri".to_string(),
        Arc::new(axctl_niri::Niri::headless()) as Arc<dyn axctl_ipc::BackendDescriptor>,
    );
    renderers.insert(
        "mango".to_string(),
        Arc::new(axctl_mango::Mango::headless()) as Arc<dyn axctl_ipc::BackendDescriptor>,
    );
    let _ = &detected.descriptor;

    let has_compositor = !bundle.is_zero();
    let mut handlers = axctl_server::compositor_handlers();
    handlers.insert(
        axctl_server::Category::Config,
        Arc::new(axctl_server::ConfigRpcHandler),
    );
    handlers.insert(
        axctl_server::Category::Darkmode,
        Arc::new(axctl_server::DarkmodeHandler::new()),
    );
    let keymon_monitor = Arc::new(axctl_keymon::Monitor::new());
    let (media_client, media_connect_error): (Option<Arc<axctl_mpris::Client>>, Option<String>) =
        match axctl_mpris::Client::connect() {
            Ok(client) => (Some(Arc::new(client)), None),
            Err(err) => (None, Some(err)),
        };
    let catalog: Option<Arc<axctl_applications::Catalog>> = match axctl_applications::Catalog::new()
    {
        Ok(catalog) => Some(Arc::new(catalog)),
        Err(err) => {
            println!("Warning: Failed to initialize application catalog: {err}");
            None
        }
    };
    if let Some(catalog) = &catalog {
        catalog.set_activator(axctl_applications::dbus_activator());
    }
    let icon_resolver = Arc::new(axctl_icons::Resolver::new());
    handlers.insert(
        axctl_server::Category::Application,
        Arc::new(axctl_server::ApplicationHandler::new(catalog.clone())),
    );
    handlers.insert(
        axctl_server::Category::Icon,
        Arc::new(axctl_server::IconHandler::new(icon_resolver)),
    );
    handlers.insert(
        axctl_server::Category::Media,
        Arc::new(axctl_server::MediaHandler::new(
            media_client
                .clone()
                .map(|client| client as Arc<dyn axctl_server::MediaClient>),
            media_connect_error.clone(),
        )),
    );
    let network_service = axctl_network::Service::new(axctl_network::Options::default());
    handlers.insert(
        axctl_server::Category::Network,
        Arc::new(axctl_server::NetworkHandler::new(network_service.clone())),
    );
    let audio_service = axctl_audio::Service::new(axctl_audio::Options::default());
    handlers.insert(
        axctl_server::Category::Audio,
        Arc::new(axctl_server::AudioHandler::new(audio_service.clone())),
    );
    let bluetooth_service = axctl_bluetooth::Service::new(axctl_bluetooth::Options::default());
    handlers.insert(
        axctl_server::Category::Bluetooth,
        Arc::new(axctl_server::BluetoothHandler::new(
            bluetooth_service.clone(),
        )),
    );
    let tray_service: Option<Arc<axctl_tray::Service>> = match axctl_tray::Service::new() {
        Ok(service) => Some(Arc::new(service)),
        Err(err) => {
            println!("Warning: Failed to initialize tray service: {err}");
            None
        }
    };
    let clipboard_bindings = Arc::new(axctl_clipboard::ClipboardBindings::new());
    handlers.insert(
        axctl_server::Category::Clipboard,
        Arc::new(axctl_server::ClipboardHandler::new(
            clipboard_bindings.clone(),
        )),
    );
    handlers.insert(
        axctl_server::Category::Screenshot,
        Arc::new(axctl_server::ScreenshotHandler::new(
            Arc::new(axctl_screenshot::Service::new()),
            clipboard_bindings.clone(),
        )),
    );
    handlers.insert(
        axctl_server::Category::Tray,
        Arc::new(axctl_server::TrayHandler::new(tray_service.clone())),
    );
    let notifications_service: Option<Arc<axctl_notifications::Service>> =
        match axctl_notifications::Service::new() {
            Ok(service) => Some(Arc::new(service)),
            Err(err) => {
                println!("Warning: Failed to initialize notification service: {err}");
                None
            }
        };
    handlers.insert(
        axctl_server::Category::Notification,
        Arc::new(axctl_server::NotificationHandler::new(
            notifications_service.clone(),
        )),
    );
    let brightness_service = Arc::new(axctl_brightness::Service::new(Default::default()));
    brightness_service.warm();
    handlers.insert(
        axctl_server::Category::Brightness,
        Arc::new(axctl_server::BrightnessHandler::new(
            brightness_service.clone(),
        )),
    );
    let idle_manager: Option<Arc<axctl_idle::IdleManager>> = match axctl_idle::IdleManager::new() {
        Ok(manager) => Some(Arc::new(manager)),
        Err(err) => {
            println!("Warning: Failed to initialize Wayland Idle Manager: {err}");
            None
        }
    };
    let server = Arc::new(Server::with_options(
        bundle.clone(),
        socket_path.clone(),
        axctl_server::ServerOptions {
            handlers,
            idle_handler: idle_manager.clone().map(
                |manager| -> Arc<dyn axctl_server::CategoryHandler> {
                    Arc::new(axctl_server::IdleHandler::new(manager))
                },
            ),
            keymon_status: Some(keymon_monitor.clone() as Arc<dyn axctl_server::KeymonStatusProbe>),
            status_probe: Some(Arc::new(MainStatusProbe {
                applications: catalog.is_some(),
                media: media_client.is_some(),
                notifications: notifications_service.clone(),
                tray: tray_service.clone(),
                bluetooth: bluetooth_service.clone(),
                audio: audio_service.clone(),
                network: network_service.clone(),
            })),
            ..Default::default()
        },
    ));
    if bundle.backend_name() == "mango" && !server.cfg_state().has() {
        server.seed_config_state(axctl_ipc::ConfigUniversal::default());
    }
    if let Some(manager) = &idle_manager {
        let hub = server.hub();
        manager.set_idle_monitor_callback(Arc::new(move |id, is_idle| {
            let mut params = serde_json::Map::new();
            params.insert("id".into(), serde_json::Value::from(id));
            params.insert("is_idle".into(), serde_json::Value::from(is_idle));
            hub.broadcast(
                "Event.IdleMonitorChanged",
                Some(serde_json::Value::Object(params)),
            );
        }));
    }
    {
        let hub = server.hub();
        bluetooth_service.set_on_event(Arc::new(move |ev| {
            let method = match ev.event_type.as_str() {
                "adapter-changed" => "Event.BluetoothAdapterChanged",
                "device-changed" => "Event.BluetoothDeviceChanged",
                "pairing-prompt" => "Event.BluetoothPairingPrompt",
                "pairing-canceled" => "Event.BluetoothPairingCanceled",
                "agent-changed" => "Event.BluetoothAgentChanged",
                "service-changed" => "Event.BluetoothServiceChanged",
                _ => "Event.BluetoothChanged",
            };
            hub.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&ev));
        }));
    }
    {
        let hub = server.hub();
        audio_service.set_on_event(Arc::new(move |ev| {
            let method = match ev.facility.as_str() {
                "sink" | "source" | "server" => "Event.AudioDeviceChanged",
                "sink-input" | "source-output" => "Event.AudioStreamChanged",
                "card" => "Event.AudioCardChanged",
                _ => "Event.AudioChanged",
            };
            hub.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&ev));
        }));
    }
    {
        let hub = server.hub();
        network_service.set_on_event(Arc::new(move |ev| {
            let method = match ev.event_type.as_str() {
                "device-changed" => "Event.NetworkDeviceChanged",
                "connection-changed" => "Event.NetworkConnectionChanged",
                "wifi-scan-done" => "Event.NetworkWifiScanDone",
                "radio-changed" => "Event.NetworkRadioChanged",
                _ => "Event.NetworkChanged",
            };
            hub.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&ev));
        }));
    }
    network_service.start();
    audio_service.start();
    bluetooth_service.start();
    server.start_event_watching();
    {
        let hub = server.hub();
        brightness_service.set_on_change(Arc::new(move |key, value| {
            let mut params = serde_json::Map::new();
            params.insert("monitor".into(), serde_json::Value::String(key));
            params.insert("value".into(), axctl_protocol::f64_value(value));
            hub.broadcast(
                "Event.BrightnessChanged",
                Some(serde_json::Value::Object(params)),
            );
        }));
    }

    let mut notifications_events: Option<std::thread::JoinHandle<()>> = None;
    if let Some(service) = &notifications_service {
        let (receiver, _unsubscribe) = service.subscribe();
        if let Err(err) = service.start() {
            println!("Warning: Notification D-Bus service: {err}");
        }
        let hub_cb = server.hub();
        notifications_events = Some(thread::spawn(move || {
            for event in receiver {
                let method = match event.event_type.as_str() {
                    "received" => "Event.NotificationReceived",
                    "action-invoked" => "Event.NotificationActionInvoked",
                    "closed" => "Event.NotificationClosed",
                    "popup-hidden" => "Event.NotificationPopupHidden",
                    "deleted" => "Event.NotificationDeleted",
                    "history-cleared" => "Event.NotificationHistoryCleared",
                    "dnd-changed" => "Event.NotificationDNDChanged",
                    _ => continue,
                };
                hub_cb.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&event));
            }
        }));
    }

    let mut tray_events: Option<std::thread::JoinHandle<()>> = None;
    if let Some(service) = &tray_service {
        let (receiver, _unsubscribe) = service.subscribe();
        if let Err(err) = service.start() {
            println!("Warning: StatusNotifier tray service: {err}");
        }
        let hub_cb = server.hub();
        tray_events = Some(thread::spawn(move || {
            for event in receiver {
                let method = if event.event_type == "removed" {
                    "Event.TrayItemRemoved"
                } else {
                    "Event.TrayChanged"
                };
                hub_cb.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&event));
            }
        }));
    }

    let mut apps_watch: Option<axctl_applications::WatchHandle> = None;
    if let Some(catalog) = &catalog {
        let server_cb = server.clone();
        let hub_cb = server.hub();
        match catalog.start_watching(Arc::new(move |_entries| {
            let revision = server_cb
                .app_revision()
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let mut params = serde_json::Map::new();
            params.insert("revision".into(), serde_json::Value::from(revision));
            hub_cb.broadcast_standalone(
                "Event.ApplicationsChanged",
                serde_json::Value::Object(params),
            );
        })) {
            Ok(handle) => apps_watch = Some(handle),
            Err(err) => println!("Warning: Failed to watch application entries: {err}"),
        }
    }

    let mut media_watch: Option<axctl_mpris::WatchHandle> = None;
    if let Some(client) = &media_client {
        let hub_cb = server.hub();
        match client.watch(Arc::new(move |event: axctl_mpris::Event| {
            let method = match event.kind.as_str() {
                "added" => "Event.MediaPlayerAdded",
                "removed" => "Event.MediaPlayerRemoved",
                "changed" => "Event.MediaPlayerChanged",
                "seeked" => "Event.MediaSeeked",
                _ => return,
            };
            hub_cb.broadcast_standalone_raw(method, &axctl_protocol::raw_value(&event));
        })) {
            Ok(handle) => media_watch = Some(handle),
            Err(err) => println!("Warning: Failed to watch MPRIS players: {err}"),
        }
    }

    println!("Starting axctl daemon on {}", socket_path.display());

    let config_path = if custom_config.is_empty() {
        axctl_config::default_config_path()
    } else {
        custom_config.to_string()
    };
    let mut watcher: Option<axctl_config::ConfigWatcher> = None;
    if std::path::Path::new(&config_path).exists() {
        match axctl_config::load_config(&config_path) {
            Err(err) => {
                println!("[axctl-config] Error loading config: {err}");
            }
            Ok(cfg) => {
                println!("[axctl-config] Loaded config from {config_path}");
                if let Some(net_cfg) = &cfg.network {
                    if net_cfg.enabled == Some(false) {
                        network_service.disable();
                    } else {
                        network_service.set_preferences(
                            &net_cfg.wifi_backend,
                            &net_cfg.link_backend,
                            &net_cfg.vpn_backend,
                            &net_cfg.radio_backend,
                        );
                    }
                }
                if let Some(audio_cfg) = &cfg.audio {
                    if audio_cfg.enabled == Some(false) {
                        audio_service.disable();
                    } else if !audio_cfg.backend.is_empty() {
                        audio_service.set_preferences(&audio_cfg.backend);
                    }
                }
                if let Some(bt) = &cfg.bluetooth {
                    if bt.enabled == Some(false) {
                        bluetooth_service.disable();
                    } else if let Some(cap) = &bt.agent_capability {
                        if !cap.is_empty() && bluetooth_service.agent_capability() != *cap {
                            if let Err(err) = bluetooth_service.set_agent_capability(cap) {
                                println!(
                                    "Warning: Failed to apply Bluetooth agent capability: {err}"
                                );
                            }
                        }
                    }
                }
                if cfg
                    .clipboard
                    .as_ref()
                    .and_then(|c| c.enabled)
                    .unwrap_or(false)
                {
                    let with_history = cfg
                        .clipboard
                        .as_ref()
                        .and_then(|c| c.history)
                        .unwrap_or(false);
                    match axctl_clipboard::ClipboardService::start(with_history) {
                        Ok(service) => clipboard_bindings.set_service(service),
                        Err(err) => {
                            clipboard_bindings.set_err(err.clone());
                            println!("Warning: Failed to start clipboard manager: {err}");
                        }
                    }
                }
                // Network/audio/bluetooth/clipboard service toggles from
                // [network]/[audio]/[bluetooth]/[clipboard] wire in with
                // their service crates.
                if has_compositor {
                    let config_dir = std::path::Path::new(&config_path)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    match axctl_config::apply_config_with_renderers(
                        &cfg,
                        &bundle,
                        &config_dir,
                        &renderers,
                    ) {
                        Err(err) => {
                            println!("[axctl-config] Error applying config: {err}")
                        }
                        Ok(()) => server.seed_config_state(cfg.to_ipc_config()),
                    }
                    match axctl_config::ConfigWatcher::new() {
                        Ok(mut config_watcher) => {
                            let server_cb = server.clone();
                            let apply_mu = server.apply_lock();
                            let bundle_cb = bundle.clone();
                            let renderers_cb = renderers.clone();
                            let dir_cb = config_dir.clone();
                            match config_watcher.start(
                                config_path.clone(),
                                Arc::new(move |new_cfg: &axctl_config::TomlConfig| {
                                    println!("[axctl-config] Config changed, reloading...");
                                    let _guard = apply_mu.lock().unwrap();
                                    match axctl_config::apply_config_with_renderers(
                                        new_cfg,
                                        &bundle_cb,
                                        &dir_cb,
                                        &renderers_cb,
                                    ) {
                                        Err(err) => {
                                            println!("[axctl-config] Error applying config: {err}")
                                        }
                                        Ok(()) => {
                                            server_cb.seed_config_state(new_cfg.to_ipc_config())
                                        }
                                    }
                                }),
                            ) {
                                Ok(()) => watcher = Some(config_watcher),
                                Err(err) => println!(
                                    "[axctl-config] Warning: could not start watcher: {err}"
                                ),
                            }
                        }
                        Err(err) => {
                            println!("[axctl-config] Warning: could not start watcher: {err}")
                        }
                    }
                }
            }
        }
    } else if has_compositor {
        println!("[axctl-config] No config file at {config_path}, skipping");
    } else {
        println!("[axctl-config] Skipping compositor configuration without a supported compositor");
    }

    let runner = server.clone();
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
    if let Some(mut watcher) = watcher.take() {
        watcher.stop();
    }
    if let Some(mut handle) = apps_watch.take() {
        handle.stop();
    }
    if let Some(mut handle) = media_watch.take() {
        handle.stop();
    }
    brightness_service.close();
    if let Some(service) = &notifications_service {
        let _ = service.close();
    }
    if let Some(service) = &tray_service {
        let _ = service.close();
    }
    if let Some(manager) = &idle_manager {
        let _ = manager.close();
    }
    clipboard_bindings.close();
    let _ = bluetooth_service.close();
    let _ = audio_service.close();
    let _ = network_service.close();
    drop(tray_events);
    drop(notifications_events);
    let _ = std::fs::remove_file(&socket_path);
    0
}
