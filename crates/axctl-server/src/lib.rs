//! Transport loop, request dispatch, and event broadcast for the axctl
//! daemon. Business rules live in the service crates; this crate only
//! routes `Category.Action` requests to the handler that owns the
//! category and owns subscribed-connection ordering.

pub mod applications;
pub mod audio;
pub mod bluetooth;
pub mod brightness;
pub mod clipboard;
pub mod compositor;
pub mod config_rpc;
pub mod darkmode;
pub mod dispatch;
pub mod events;
pub mod hub;
pub mod idle;
pub mod keymon_probe;
pub mod media;
pub mod network;
pub mod notifications;
pub mod screenshot;
pub mod server;
pub mod tray;

pub use applications::{ApplicationHandler, IconHandler};
pub use audio::AudioHandler;
pub use bluetooth::BluetoothHandler;
pub use brightness::BrightnessHandler;
pub use clipboard::ClipboardHandler;
pub use compositor::{
    LayoutHandler, MonitorHandler, SystemHandler, WindowHandler, WorkspaceHandler,
    compositor_handlers,
};
pub use config_rpc::ConfigRpcHandler;
pub use darkmode::DarkmodeHandler;
pub use dispatch::{
    COMPOSITOR_PREFIXES, COMPOSITOR_SYSTEM_METHODS, Category, IDLE_ACTIONS, is_idle_action,
    method_requires_compositor, route_for_method,
};
pub use events::event_wire_params;
pub use hub::{EventHub, StateDump};
pub use idle::IdleHandler;
pub use media::{MediaClient, MediaHandler};
pub use network::NetworkHandler;
pub use notifications::NotificationHandler;
pub use screenshot::ScreenshotHandler;
pub use server::{
    CategoryHandler, HandlerCtx, KeymonStatusProbe, Server, ServerOptions, ServiceStatusFlags,
    ServiceStatusProbe, StaticServiceStatusProbe,
};
pub use tray::TrayHandler;
