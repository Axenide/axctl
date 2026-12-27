use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use axctl_ipc::{Event, EventType, Window, Workspace};
use axctl_ipc_mock::MockCompositor;
use axctl_server::{Server, ServerOptions, compositor_handlers};

fn temp_socket() -> PathBuf {
    std::env::temp_dir().join(format!(
        "axctl-events-watch-test-{}.sock",
        std::process::id()
    ))
}

fn window(id: &str, title: &str) -> Window {
    Window {
        id: id.to_string(),
        title: title.to_string(),
        app_id: "app".into(),
        workspace_id: "1".into(),
        monitor_id: "0".into(),
        ..Default::default()
    }
}

#[test]
fn compositor_events_update_cache_and_broadcast() {
    let mock = MockCompositor::new();
    mock.add_window(window("0x1", "One"));
    mock.add_workspace(Workspace {
        id: "1".into(),
        name: "1".into(),
        monitor_id: "0".into(),
        is_active: true,
        ..Default::default()
    });

    let path = temp_socket();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    let server = Arc::new(Server::with_options(
        mock.bundle(),
        path.clone(),
        ServerOptions {
            handlers: compositor_handlers(),
            ..ServerOptions::default()
        },
    ));
    assert!(server.start_event_watching());
    assert!(!server.start_event_watching());
    let runner = server.clone();
    thread::spawn(move || {
        let _ = runner.serve(listener);
    });

    let stream = UnixStream::connect(&path).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    let mut read_line = |reader: &mut BufReader<UnixStream>| -> String {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "connection closed");
        line
    };

    writer
        .write_all(b"{\"id\":1,\"method\":\"System.Subscribe\",\"params\":{}}\n")
        .unwrap();
    assert_eq!(
        read_line(&mut reader),
        "{\"id\":1,\"result\":\"subscribed\"}\n"
    );
    let dump = read_line(&mut reader);
    assert!(dump.contains("\"method\":\"State.Dump\""), "{dump}");
    assert!(dump.contains("\"id\":\"0x1\""), "{dump}");
    assert!(!dump.contains("overview_open"), "{dump}");

    mock.emit_event(Event {
        window_id: "0x1".into(),
        ..Event::new(EventType::WindowClosed)
    });
    let line = read_line(&mut reader);
    assert!(line.contains("\"method\":\"Event.WindowClosed\""), "{line}");
    assert!(line.contains("\"window_id\":\"0x1\""), "{line}");
    assert!(line.contains("\"windows\":[]"), "{line}");

    mock.add_window(window("0x2", "Two"));
    mock.emit_event(Event {
        window: Some(window("0x2", "Two")),
        ..Event::new(EventType::WindowCreated)
    });
    let line = read_line(&mut reader);
    assert!(
        line.contains("\"method\":\"Event.WindowCreated\""),
        "{line}"
    );
    assert!(
        line.contains("\"params\":{\"id\":\"0x2\",\"title\":\"Two\""),
        "{line}"
    );
    assert!(line.contains("\"id\":\"0x2\""), "{line}");

    mock.emit_event(Event {
        overview_open: Some(true),
        ..Event::new(EventType::OverviewChanged)
    });
    let line = read_line(&mut reader);
    assert!(
        line.contains("\"method\":\"Event.OverviewChanged\""),
        "{line}"
    );
    assert!(line.contains("\"is_open\":true"), "{line}");
    assert!(line.contains("\"overview_open\":true"), "{line}");
}
