package ipc

import (
	"math"
)

type Window struct {
	ID           string `json:"id"`
	Title        string `json:"title"`
	AppID        string `json:"app_id"`
	WorkspaceID  string `json:"workspace_id"`
	MonitorID    string `json:"monitor_id,omitempty"`
	PID          int    `json:"pid,omitempty"`
	IsUrgent     bool   `json:"is_urgent,omitempty"`
	X            int    `json:"x,omitempty"`
	Y            int    `json:"y,omitempty"`
	Width        int    `json:"width,omitempty"`
	Height       int    `json:"height,omitempty"`
	IsFocused    bool   `json:"is_focused"`
	IsFloating   bool   `json:"is_floating"`
	IsFullscreen bool   `json:"is_fullscreen"`
	IsHidden     bool   `json:"is_hidden"`
	// Metadata is the backend-specific extension bag for data with no
	// universal typed field. Universal fields above are canonical and are
	// not duplicated here.
	Metadata map[string]interface{} `json:"metadata,omitempty"`
}

type Workspace struct {
	ID             string                 `json:"id"`
	Name           string                 `json:"name"`
	MonitorID      string                 `json:"monitor_id"`
	ActiveWindowID string                 `json:"active_window_id,omitempty"`
	IsActive       bool                   `json:"is_active"`
	IsEmpty        bool                   `json:"is_empty"`
	Metadata       map[string]interface{} `json:"metadata,omitempty"`
}

type Monitor struct {
	ID                string                 `json:"id"`
	Name              string                 `json:"name"`
	Description       string                 `json:"description,omitempty"`
	Width             int                    `json:"width"`
	Height            int                    `json:"height"`
	LogicalWidth      int                    `json:"logical_width,omitempty"`
	LogicalHeight     int                    `json:"logical_height,omitempty"`
	RefreshRate       float64                `json:"refresh_rate,omitempty"`
	Scale             float64                `json:"scale,omitempty"`
	X                 int                    `json:"x,omitempty"`
	Y                 int                    `json:"y,omitempty"`
	ActiveWorkspaceID string                 `json:"active_workspace,omitempty"`
	IsFocused         bool                   `json:"is_focused"`
	Metadata          map[string]interface{} `json:"metadata,omitempty"`
}

// LogicalSizeFromPhysical derives logical dimensions from physical mode
// size and output scale.
func LogicalSizeFromPhysical(w, h int, scale float64) (int, int) {
	if scale <= 0 {
		return w, h
	}
	return int(math.Round(float64(w) / scale)), int(math.Round(float64(h) / scale))
}

type Capabilities struct {
	Blur                bool `json:"blur"`
	Shadows             bool `json:"shadows"`
	Animations          bool `json:"animations"`
	RoundedCorners      bool `json:"rounded_corners"`
	WorkspacesSupported bool `json:"workspaces_supported"`
	WindowsSupported    bool `json:"windows_supported"`
	// Behavioral capabilities (additive): whether layout enumeration is
	// introspected (vs a static list), whether SetLayout works, whether
	// maximize/fake-fullscreen are blind toggles (state not queryable),
	// and whether GetConfig reads live compositor state.
	LayoutIntrospection bool `json:"layout_introspection"`
	LayoutSetSupported  bool `json:"layout_set_supported"`
	BlindStateToggles   bool `json:"blind_state_toggles"`
	LiveConfigGet       bool `json:"live_config_get"`
}

// LayoutSource describes how a layout list was obtained.
type LayoutSource string

const (
	LayoutSourceDynamic LayoutSource = "dynamic"
	LayoutSourceStatic  LayoutSource = "static"
)

// Layout represents a single available window layout in the compositor.
type Layout struct {
	Name    string       `json:"name"`
	Current bool         `json:"current,omitempty"`
	Source  LayoutSource `json:"source,omitempty"`
}

// Layouts is the response payload for ListLayouts.
type Layouts struct {
	Items      []Layout     `json:"items"`
	Active     string       `json:"active,omitempty"`
	Compositor string       `json:"compositor"`
	Source     LayoutSource `json:"source"`
}

// EventType represents the type of event occurring in the compositor.
type EventType string

const (
	// EventWindowCreated is fired when a new window is created.
	EventWindowCreated EventType = "window_created"
	// EventWindowClosed is fired when a window is closed.
	EventWindowClosed EventType = "window_closed"
	// EventWindowFocused is fired when a window gains focus.
	EventWindowFocused EventType = "window_focused"
	// EventWindowTitleChanged is fired when a window's title changes.
	EventWindowTitleChanged EventType = "window_title_changed"
	// EventWindowMoved is fired when a window is moved to another workspace.
	EventWindowMoved EventType = "window_moved"
	// EventWorkspaceChanged is fired when a workspace changes.
	EventWorkspaceChanged EventType = "workspace_changed"
	// EventMonitorChanged is fired when monitor layout changes.
	EventMonitorChanged EventType = "monitor_changed"
	// EventConfigReloaded is fired when the compositor config is reloaded.
	EventConfigReloaded EventType = "config_reloaded"
	// EventFullscreenChanged is fired when a window's fullscreen state changes.
	EventFullscreenChanged EventType = "fullscreen_changed"
	// EventFocusedMonitorChanged is fired when the focused monitor changes.
	EventFocusedMonitorChanged EventType = "focused_monitor_changed"
	// EventOverviewChanged is fired when the compositor overview opens or closes.
	EventOverviewChanged EventType = "overview_changed"
	// EventFloatingChanged is fired when a window's floating state changes.
	EventFloatingChanged EventType = "floating_changed"
	// EventWindowGeometryChanged is internal: adapter-observed geometry change, Event.Window carries current window.
	EventWindowGeometryChanged EventType = "window_geometry_changed"
	// EventCacheRefreshed is internal: adapter asks server to fully refresh cache + broadcast Event.CacheRefreshed.
	EventCacheRefreshed EventType = "cache_refreshed"
)

// Event represents a compositor event.
//
// The typed fields are the normalized domain view of the event: adapters
// fill them directly so consumers never reverse-engineer backend-specific
// payload keys. There is no raw payload bag.
type Event struct {
	// Type is the type of event.
	Type EventType
	// Timestamp is the Unix timestamp when the event occurred.
	Timestamp int64
	// Window is the affected window (nil if not applicable).
	Window *Window
	// Workspace is the affected workspace (nil if not applicable).
	Workspace      *Workspace
	WindowID       string
	Title          string
	AppID          string
	WorkspaceID    string
	WorkspaceName  string
	MonitorID      string
	ActiveWindowID string
	Floating       *bool
	Fullscreen     *bool
	OverviewOpen   *bool
	Urgent         *bool
	Focused        *bool
	Failed         *bool
	Action         string
	// Snapshot fields used by adapters that report whole lists at once
	// (Mango watches): current monitor names/active monitor, workspaces,
	// and windows.
	Monitors      []string
	ActiveMonitor string
	Workspaces    []Workspace
	Windows       []Window
}

// ResolvedWindowID returns the typed window id, falling back to Window.
func (e Event) ResolvedWindowID() string {
	if e.WindowID != "" {
		return e.WindowID
	}
	if e.Window != nil && e.Window.ID != "" {
		return e.Window.ID
	}
	return ""
}

// ResolvedTitle returns the typed title, falling back to Window.
func (e Event) ResolvedTitle() string {
	if e.Title != "" {
		return e.Title
	}
	if e.Window != nil && e.Window.Title != "" {
		return e.Window.Title
	}
	return ""
}

// FloatingValue reports the typed floating flag.
func (e Event) FloatingValue() (bool, bool) {
	if e.Floating != nil {
		return *e.Floating, true
	}
	return false, false
}

// OverviewOpenValue reports the typed overview state.
func (e Event) OverviewOpenValue() (bool, bool) {
	if e.OverviewOpen != nil {
		return *e.OverviewOpen, true
	}
	return false, false
}
