/// The single method catalog: category prefix -> handler kind. The
/// compositor guard derives its prefixes from the same table, mirroring
/// `pkg/server/dispatch.go`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Clipboard,
    Media,
    Window,
    Workspace,
    Monitor,
    Layout,
    Config,
    System,
    Darkmode,
    Brightness,
    Application,
    Icon,
    Notification,
    Tray,
    Network,
    Audio,
    Bluetooth,
    Screenshot,
}

const CATEGORY_ROUTES: &[(&str, Category)] = &[
    ("Clipboard.", Category::Clipboard),
    ("Media.", Category::Media),
    ("Window.", Category::Window),
    ("Workspace.", Category::Workspace),
    ("Monitor.", Category::Monitor),
    ("Layout.", Category::Layout),
    ("Config.", Category::Config),
    ("System.", Category::System),
    ("Darkmode.", Category::Darkmode),
    ("Brightness.", Category::Brightness),
    ("Application.", Category::Application),
    ("Icon.", Category::Icon),
    ("Notification.", Category::Notification),
    ("Tray.", Category::Tray),
    ("Network.", Category::Network),
    ("Audio.", Category::Audio),
    ("Bluetooth.", Category::Bluetooth),
    ("Screenshot.", Category::Screenshot),
];

/// Prefixes that require a compositor. `Audio.`, `Network.` and
/// `Bluetooth.` are deliberately absent: they are compositor-independent
/// services and must work with a zero bundle.
pub const COMPOSITOR_PREFIXES: &[&str] = &[
    "Window.",
    "Workspace.",
    "Monitor.",
    "Layout.",
    "Config.",
    "Overview.",
];

/// `System.*` methods that need a compositor; the remaining `System.*`
/// methods (idle, keymon status) work without one.
pub const COMPOSITOR_SYSTEM_METHODS: &[&str] = &[
    "System.Execute",
    "System.GetCursorPosition",
    "System.GetCapabilities",
    "System.GetCompositor",
    "System.Exit",
    "System.SwitchKeyboardLayout",
    "System.SetKeyboardLayouts",
];

/// `System.*` actions routed to the idle handler instead of the system
/// handler.
pub const IDLE_ACTIONS: &[&str] = &[
    "IdleInhibit",
    "IdleWait",
    "ResumeWait",
    "InputIdleWait",
    "InputResumeWait",
    "IsIdle",
    "IsInhibited",
    "IsInputIdle",
    "IdleMonitorCreate",
    "IdleMonitorUpdate",
    "IdleMonitorGet",
    "IdleMonitorDestroy",
    "IdleInhibitorCreate",
    "IdleInhibitorSet",
    "IdleInhibitorGet",
    "IdleInhibitorDestroy",
    "InhibitSystem",
    "IsSystemInhibited",
    "AppInhibitCheck",
    "MediaInhibitCheck",
];

pub fn route_for_method(method: &str) -> Option<(Category, &str)> {
    for &(prefix, category) in CATEGORY_ROUTES {
        if let Some(action) = method.strip_prefix(prefix) {
            return Some((category, action));
        }
    }
    None
}

/// Whether a method needs a compositor. Prefix-based: unknown methods in
/// a gated category are gated too, matching the historical guard.
pub fn method_requires_compositor(method: &str) -> bool {
    if COMPOSITOR_PREFIXES.iter().any(|p| method.starts_with(p)) {
        return true;
    }
    COMPOSITOR_SYSTEM_METHODS.contains(&method)
}

pub fn is_idle_action(action: &str) -> bool {
    IDLE_ACTIONS.contains(&action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_every_category() {
        for (method, category) in [
            ("Clipboard.Get", Category::Clipboard),
            ("Media.Players", Category::Media),
            ("Window.List", Category::Window),
            ("Workspace.List", Category::Workspace),
            ("Monitor.List", Category::Monitor),
            ("Layout.List", Category::Layout),
            ("Config.Get", Category::Config),
            ("System.Subscribe", Category::System),
            ("Darkmode.Status", Category::Darkmode),
            ("Brightness.List", Category::Brightness),
            ("Application.List", Category::Application),
            ("Icon.Resolve", Category::Icon),
            ("Notification.List", Category::Notification),
            ("Tray.List", Category::Tray),
            ("Network.Status", Category::Network),
            ("Audio.Status", Category::Audio),
            ("Bluetooth.Status", Category::Bluetooth),
            ("Screenshot.Capture", Category::Screenshot),
        ] {
            let (got, action) = route_for_method(method).unwrap();
            assert_eq!(got, category, "{method}");
            assert!(!action.is_empty(), "{method}");
        }
        assert_eq!(route_for_method("Overview.Toggle"), None);
        assert_eq!(route_for_method("Bogus.Method"), None);
        assert_eq!(route_for_method("WindowList"), None);
    }

    #[test]
    fn compositor_gate_matches_go() {
        for method in [
            "Window.List",
            "Config.Get",
            "Overview.Toggle",
            "System.Exit",
            "System.Execute",
        ] {
            assert!(method_requires_compositor(method), "{method}");
        }
        for method in [
            "System.Subscribe",
            "System.IdleWait",
            "System.KeymonStatus",
            "Audio.Status",
            "Network.Status",
            "Bluetooth.Status",
            "Clipboard.Get",
            "Brightness.List",
            "Service.Status",
        ] {
            assert!(!method_requires_compositor(method), "{method}");
        }
    }

    #[test]
    fn idle_actions_match_go_catalog() {
        assert_eq!(IDLE_ACTIONS.len(), 20);
        assert!(is_idle_action("IdleMonitorCreate"));
        assert!(is_idle_action("MediaInhibitCheck"));
        assert!(!is_idle_action("Subscribe"));
        assert!(!is_idle_action("Execute"));
    }
}
