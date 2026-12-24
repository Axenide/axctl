package ipc

import "fmt"

// WindowManager covers window placement and state operations.
type WindowManager interface {
	ListWindows() ([]Window, error)
	ActiveWindow() (string, error)
	FocusWindow(id string) error
	FocusDir(direction string) error
	CloseWindow(id string) error
	MoveWindow(id string, direction string) error
	ResizeWindow(id string, width, height int) error
	ToggleFloating(id string) error
	SetFullscreen(id string, state bool) error
	SetMaximized(id string, state bool) error
	SetFakeFullscreen(id string, state bool) error
	PinWindow(id string, state bool) error
	ToggleGroup(id string) error
	GroupNav(direction string) error
	SetLayoutProperty(id string, key, value string) error
	MoveWindowPixel(id string, x, y int) error
}

// WorkspaceManager covers workspace listing and navigation.
type WorkspaceManager interface {
	ListWorkspaces() ([]Workspace, error)
	ActiveWorkspace() (*Workspace, error)
	SwitchWorkspace(id string) error
	MoveToWorkspace(windowID, workspaceID string) error
	MoveToWorkspaceSilent(windowID, workspaceID string) error
	ToggleSpecialWorkspace(name string) error
	ToggleOverview() error
}

// MonitorManager covers monitor listing and output control.
type MonitorManager interface {
	ListMonitors() ([]Monitor, error)
	FocusMonitor(id string) error
	MoveToMonitor(windowID, monitorID string) error
	SetDpms(monitorID string, on bool) error
}

// LayoutManager covers compositor layout enumeration and selection.
type LayoutManager interface {
	SetLayout(name string) error
	ListLayouts() ([]Layout, error)
}

// ConfigManager covers live compositor configuration and keybinds.
type ConfigManager interface {
	GetConfig(key string) (interface{}, error)
	SetConfig(key string, value interface{}) error
	BatchConfig(configs map[string]interface{}) error
	BatchKeybinds(jsonPayload string) error
	RawBatch(command string) error
	ReloadConfig() error
	GetAnimations() (interface{}, error)
	BindKey(mods, key, command string) error
	UnbindKey(mods, key string) error
}

// SystemManager covers compositor-level actions outside window management.
type SystemManager interface {
	Execute(command string) error
	Exit() error
	GetCursorPosition() (int, int, error)
	SwitchKeyboardLayout(action string) error
	SetKeyboardLayouts(layouts string, variants string) error
}

// EventSource provides the compositor event stream.
type EventSource interface {
	Subscribe() (<-chan Event, error)
}

// CapabilityProvider reports which optional features a compositor supports.
type CapabilityProvider interface {
	GetCapabilities() (Capabilities, error)
}

// Compositor is the full backend contract. It composes the capability
// interfaces above so callers that need only one capability can depend on
// the narrower interface instead of the whole union.
type Compositor interface {
	WindowManager
	WorkspaceManager
	MonitorManager
	LayoutManager
	ConfigManager
	SystemManager
	EventSource
	CapabilityProvider
}

// BackendDescriptor is an optional interface adapters may implement to
// describe themselves without application code type-switching on concrete
// adapter types. Backends that do not implement it report name "unknown".
type BackendDescriptor interface {
	BackendName() string
	ConfigGenerators() (ConfigGenerator, LuaConfigGenerator)
}

// BackendNameOf returns the descriptor name of c, or "unknown" when c is
// nil or does not implement BackendDescriptor.
func BackendNameOf(c interface{}) string {
	if d, ok := c.(BackendDescriptor); ok {
		if name := d.BackendName(); name != "" {
			return name
		}
	}
	return "unknown"
}

var (
	ErrNotSupported = fmt.Errorf("feature not supported on this compositor")
)
