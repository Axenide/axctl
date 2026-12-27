use std::collections::HashMap;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use axctl::rpc_client::{handle_rpc, rpc_call};
use axctl_ipc::Bundle;
use axctl_server::{Category, CategoryHandler, HandlerCtx, Server, ServerOptions};
use serde_json::Value;
use serde_json::value::RawValue;

struct StaticHandler(Value);

impl CategoryHandler for StaticHandler {
    fn handle(
        &self,
        _ctx: &HandlerCtx,
        _action: &str,
        _params: Option<&RawValue>,
    ) -> Result<Option<Box<RawValue>>, String> {
        Ok(Some(axctl_protocol::raw_value(&self.0)))
    }
}

fn start_server() -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("axctl-rpc-roundtrip-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    // SAFETY: this test binary's other tests never dial the daemon.
    unsafe { std::env::set_var("AXCTL_SOCKET", &path) };
    let listener = UnixListener::bind(&path).unwrap();
    let mut handlers: HashMap<Category, Arc<dyn CategoryHandler>> = HashMap::new();
    handlers.insert(
        Category::Brightness,
        Arc::new(StaticHandler(serde_json::json!("ok"))),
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
    path
}

#[test]
fn rpc_round_trip_against_rust_server() {
    let _path = start_server();

    let resp = rpc_call("Bogus.Method", serde_json::json!({}), false).unwrap();
    assert_eq!(resp.error, "method not found");
    assert_eq!(resp.result_raw(), Some("\"ok\""));

    let resp = rpc_call("Window.List", serde_json::json!({}), false).unwrap();
    assert_eq!(resp.error, "no supported compositor is available");
    assert_eq!(resp.result_raw(), None);

    let mut out: Vec<u8> = Vec::new();
    handle_rpc("window", &["list".to_string()], &mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Error: no supported compositor is available\n"
    );

    let mut out: Vec<u8> = Vec::new();
    handle_rpc(
        "brightness",
        &["list".to_string(), "eDP-1".to_string()],
        &mut out,
    );
    assert_eq!(String::from_utf8(out).unwrap(), "Success\n");
}
