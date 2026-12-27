use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use axctl_ipc::Bundle;
use axctl_server::{Category, CategoryHandler, HandlerCtx, Server, ServerOptions};
use serde_json::Value;
use serde_json::value::RawValue;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_socket() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("axctl-server-test-{}-{n}.sock", std::process::id()))
}

struct Fixture {
    server: Arc<Server>,
    path: PathBuf,
}

fn start(options: ServerOptions) -> Fixture {
    let path = temp_socket();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    let server = Arc::new(Server::with_options(
        Bundle::default(),
        path.clone(),
        options,
    ));
    let runner = server.clone();
    thread::spawn(move || {
        let _ = runner.serve(listener);
    });
    Fixture { server, path }
}

struct Client {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl Client {
    fn connect(path: &PathBuf) -> Self {
        let stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let writer = stream.try_clone().unwrap();
        Self {
            reader: BufReader::new(stream),
            writer,
        }
    }

    fn call(&mut self, request: &str) -> String {
        self.writer.write_all(request.as_bytes()).unwrap();
        self.writer.flush().unwrap();
        self.read_line()
    }

    fn read_line(&mut self) -> String {
        let mut line = String::new();
        let n = self.reader.read_line(&mut line).unwrap();
        assert!(n > 0, "connection closed while waiting for a line");
        line
    }
}

#[test]
fn compositor_gated_method_answers_no_compositor() {
    let fixture = start(ServerOptions::default());
    let mut client = Client::connect(&fixture.path);
    let line = client.call("{\"id\":1,\"method\":\"Window.List\",\"params\":{}}\n");
    assert_eq!(
        line,
        "{\"id\":1,\"error\":\"no supported compositor is available\"}\n"
    );
}

#[test]
fn unknown_method_answers_method_not_found() {
    let fixture = start(ServerOptions::default());
    let mut client = Client::connect(&fixture.path);
    let line = client.call("{\"id\":1,\"method\":\"Bogus.Method\",\"params\":{}}\n");
    assert_eq!(
        line,
        "{\"id\":1,\"result\":\"ok\",\"error\":\"method not found\"}\n"
    );
}

#[test]
fn service_status_matches_go_shape_and_key_order() {
    let fixture = start(ServerOptions::default());
    let mut client = Client::connect(&fixture.path);
    let line = client.call("{\"id\":1,\"method\":\"Service.Status\"}\n");
    assert_eq!(
        line,
        "{\"id\":1,\"result\":{\"apiVersion\":1,\"applications\":false,\"audio\":false,\"bluetooth\":false,\"compositor\":\"unknown\",\"icons\":false,\"media\":false,\"network\":false,\"notifications\":false,\"screenshot\":false,\"tray\":false}}\n"
    );
}

#[test]
fn registered_category_without_handler_answers_not_supported() {
    let fixture = start(ServerOptions::default());
    let mut client = Client::connect(&fixture.path);
    let line = client.call("{\"id\":1,\"method\":\"Clipboard.Get\",\"params\":{}}\n");
    assert_eq!(
        line,
        "{\"id\":1,\"error\":\"feature not supported on this compositor\"}\n"
    );
}

struct EchoBrightness;

impl CategoryHandler for EchoBrightness {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        action: &str,
        params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        assert_eq!(action, "List");
        match params {
            Some(raw) => assert_eq!(raw.get(), "{}"),
            None => panic!("params expected"),
        }
        Ok(Some(axctl_protocol::raw_value(
            &serde_json::json!([{"monitor": "eDP-1"}]),
        )))
    }
}

#[test]
fn registered_handler_receives_action_and_params() {
    let mut handlers: HashMap<Category, Arc<dyn CategoryHandler>> = HashMap::new();
    handlers.insert(Category::Brightness, Arc::new(EchoBrightness));
    let fixture = start(ServerOptions {
        handlers,
        ..ServerOptions::default()
    });
    let mut client = Client::connect(&fixture.path);
    // No trailing newline: the Go decoder returns as soon as the JSON
    // value is complete, and so must we.
    let line = client.call("{\"id\":1,\"method\":\"Brightness.List\",\"params\":{}}");
    assert_eq!(line, "{\"id\":1,\"result\":[{\"monitor\":\"eDP-1\"}]}\n");
}

#[test]
fn subscribe_sends_state_dump_then_broadcasts_in_order() {
    let fixture = start(ServerOptions::default());
    // Known before subscribing: the initial dump still omits it (Go quirk).
    fixture.server.set_overview_open(Some(true));
    let mut client = Client::connect(&fixture.path);
    let line = client.call("{\"id\":1,\"method\":\"System.Subscribe\",\"params\":{}}\n");
    assert_eq!(line, "{\"id\":1,\"result\":\"subscribed\"}\n");
    let dump = client.read_line();
    assert_eq!(
        dump,
        "{\"jsonrpc\":\"2.0\",\"method\":\"State.Dump\",\"state\":{\"windows\":[],\"workspaces\":[],\"monitors\":[]}}\n"
    );
    fixture.server.hub().broadcast_standalone(
        "Event.BrightnessChanged",
        serde_json::json!({"monitor": "eDP-1", "value": 0.5}),
    );
    let event = client.read_line();
    assert_eq!(
        event,
        "{\"jsonrpc\":\"2.0\",\"method\":\"Event.BrightnessChanged\",\"params\":{\"monitor\":\"eDP-1\",\"value\":0.5}}\n"
    );
    // A state broadcast carries a snapshot alongside the params.
    fixture.server.hub().broadcast(
        "Event.WindowFocused",
        Some(serde_json::json!({"window_id": "0x1"})),
    );
    let event = client.read_line();
    assert_eq!(
        event,
        "{\"jsonrpc\":\"2.0\",\"method\":\"Event.WindowFocused\",\"params\":{\"window_id\":\"0x1\"},\"state\":{\"windows\":[],\"workspaces\":[],\"monitors\":[],\"overview_open\":true}}\n"
    );
}

#[test]
fn oversized_request_closes_connection_without_response() {
    let fixture = start(ServerOptions {
        max_request_bytes: Some(16),
        ..ServerOptions::default()
    });
    let mut client = Client::connect(&fixture.path);
    let _ = client
        .writer
        .write_all(b"{\"id\":1,\"method\":\"Service.Status\",\"params\":{}}\n");
    let _ = client.writer.flush();
    let mut line = String::new();
    let n = client.reader.read_line(&mut line).unwrap();
    assert_eq!(n, 0, "expected closed connection, got {line:?}");
}
