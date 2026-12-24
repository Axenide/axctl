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

// Bundle groups the capability interfaces of one backend instance. There
// is deliberately no single "Compositor" interface: consumers depend on
// the narrow capability they use, and the composition root assembles a
// Bundle from a concrete adapter via BundleOf.
type Bundle struct {
	Windows      WindowManager
	Workspaces   WorkspaceManager
	Monitors     MonitorManager
	Layouts      LayoutManager
	Configs      ConfigManager
	System       SystemManager
	Events       EventSource
	Capabilities CapabilityProvider
	Descriptor   BackendDescriptor
}

// BundleOf extracts each capability interface implemented by c (a concrete
// adapter or test double). Missing capabilities stay nil.
func BundleOf(c interface{}) Bundle {
	var b Bundle
	if c == nil {
		return b
	}
	b.Windows, _ = c.(WindowManager)
	b.Workspaces, _ = c.(WorkspaceManager)
	b.Monitors, _ = c.(MonitorManager)
	b.Layouts, _ = c.(LayoutManager)
	b.Configs, _ = c.(ConfigManager)
	b.System, _ = c.(SystemManager)
	b.Events, _ = c.(EventSource)
	b.Capabilities, _ = c.(CapabilityProvider)
	b.Descriptor, _ = c.(BackendDescriptor)
	return b
}

// IsZero reports whether the bundle carries no capabilities at all.
func (b Bundle) IsZero() bool {
	return b.Windows == nil && b.Workspaces == nil && b.Monitors == nil &&
		b.Layouts == nil && b.Configs == nil && b.System == nil &&
		b.Events == nil && b.Capabilities == nil
}

// BackendName implements BackendDescriptor for Bundle values.
func (b Bundle) BackendName() string {
	if b.Descriptor != nil {
		if name := b.Descriptor.BackendName(); name != "" {
			return name
		}
	}
	return "unknown"
}

// ConfigGenerators implements BackendDescriptor for Bundle values.
func (b Bundle) ConfigGenerators() (ConfigGenerator, LuaConfigGenerator) {
	if b.Descriptor != nil {
		return b.Descriptor.ConfigGenerators()
	}
	return nil, nil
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
