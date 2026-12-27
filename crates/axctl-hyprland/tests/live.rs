use std::sync::Arc;

use axctl_hyprland::Hyprland;
use axctl_ipc::{LayoutManager, MonitorManager, WindowManager, WorkspaceManager};

#[test]
fn live_hyprland_lists() {
    if std::env::var("AXCTL_HYPRLAND_LIVE").ok().as_deref() != Some("1") {
        eprintln!("skipping live Hyprland test (set AXCTL_HYPRLAND_LIVE=1)");
        return;
    }
    let hypr = Arc::new(Hyprland::new().expect("hyprland adapter"));
    let windows = hypr.list_windows().expect("list windows");
    eprintln!("windows={}", serde_json::to_string(&windows).unwrap());
    let workspaces = hypr.list_workspaces().expect("list workspaces");
    eprintln!("workspaces={}", serde_json::to_string(&workspaces).unwrap());
    let monitors = hypr.list_monitors().expect("list monitors");
    eprintln!("monitors={}", serde_json::to_string(&monitors).unwrap());
    let layouts = hypr.list_layouts().expect("list layouts");
    eprintln!("layouts={}", serde_json::to_string(&layouts).unwrap());
    let active = hypr.active_window().expect("active window");
    eprintln!("active={active}");
    assert!(!windows.is_empty(), "expected live windows in this session");
    assert!(!monitors.is_empty());
    assert!(
        windows.iter().any(|w| w.id == active),
        "active window in list"
    );
}
