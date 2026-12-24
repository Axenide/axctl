# IPC ADAPTERS

## OVERVIEW
This package contains the core abstraction layer for Wayland compositors. Each subdirectory represents a specific compositor's IPC implementation.

## STRUCTURE
```
pkg/ipc/
├── hyprland/    # Socket2 + Dispatcher implementation
├── niri/        # JSON-RPC request/reply implementation
├── mango/       # mmsg Unix socket queries, dispatches, and watches
├── mock/        # Test utilities and interface mocks (Bundle() assembles capabilities)
├── */          # Adapters split by responsibility (transport/windows/workspaces/monitors/config/subscribe/system)
├── interface.go # Capability interfaces + Bundle assembly
└── types.go     # Shared domain models (Window, Workspace, Event)
```

## WHERE TO LOOK
- **Interface Definition**: `interface.go` is the source of truth for all supported actions: narrow capability interfaces assembled into `Bundle` via `BundleOf`.
- **Shared Types**: `types.go` defines the cross-compositor schema for windows and workspaces.
- **Testing**: `mock/compositor.go` provides call tracking, error injection, and event emission for tests.
- **Cache**: `cache.go` provides memory-backed state for rapid read-only queries.

## CONVENTIONS
- **ID Normalization**: Convert all compositor-specific IDs to normalized strings.
- **Event Mapping**: Compositor-specific events MUST be mapped to the typed fields of `Event` in `types.go` (`WindowID`, `Title`, `AppID`, `WorkspaceID`, `MonitorID`, `Floating`, `Fullscreen`, `OverviewOpen`, …). There is no raw payload bag.
- **Active Window**: Use `ActiveWindow()` method to resolve targets when ID is omitted in CLI calls.

## ANTI-PATTERNS
- **Package Leaks**: Do not expose compositor-specific types outside of their respective packages.
- **Blocking Calls**: Ensure event subscriptions do not block the main command execution path.
- **Direct Net Dial**: Always use the provided abstraction rather than manual socket dialing.
- **Thread Safety**: In `pkg/idle` (Wayland idle handling), ALWAYS set handlers while holding `wlMu`, BEFORE unlocking.
