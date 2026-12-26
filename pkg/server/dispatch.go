package server

import (
	"strings"
)

var idleActions = map[string]bool{
	"IdleInhibit": true, "IdleWait": true, "ResumeWait": true, "InputIdleWait": true,
	"InputResumeWait": true, "IsIdle": true, "IsInhibited": true, "IsInputIdle": true,
	"IdleMonitorCreate": true, "IdleMonitorUpdate": true, "IdleMonitorGet": true, "IdleMonitorDestroy": true,
	"IdleInhibitorCreate": true, "IdleInhibitorSet": true, "IdleInhibitorGet": true, "IdleInhibitorDestroy": true,
	"InhibitSystem": true, "IsSystemInhibited": true, "AppInhibitCheck": true, "MediaInhibitCheck": true,
}

// compositorMethods are the System.* methods that need a compositor; the
// remaining System.* methods (idle, keymon status) work without one.
var compositorMethods = map[string]bool{
	"System.Execute": true, "System.GetCursorPosition": true, "System.GetCapabilities": true,
	"System.GetCompositor": true, "System.Exit": true, "System.SwitchKeyboardLayout": true,
	"System.SetKeyboardLayouts": true,
}

type handlerKind int

const (
	kindClipboard handlerKind = iota
	kindMedia
	kindWindow
	kindWorkspace
	kindMonitor
	kindLayout
	kindConfig
	kindSystem
	kindDarkmode
	kindBrightness
	kindApplication
	kindIcon
	kindNotification
	kindTray
	kindNetwork
	kindAudio
	kindBluetooth
	kindScreenshot
)

// categoryRoutes is the single method catalog: prefix -> handler kind.
// The compositor guard derives its prefixes from the same table.
var categoryRoutes = []struct {
	prefix string
	kind   handlerKind
}{
	{"Clipboard.", kindClipboard},
	{"Media.", kindMedia},
	{"Window.", kindWindow},
	{"Workspace.", kindWorkspace},
	{"Monitor.", kindMonitor},
	{"Layout.", kindLayout},
	{"Config.", kindConfig},
	{"System.", kindSystem},
	{"Darkmode.", kindDarkmode},
	{"Brightness.", kindBrightness},
	{"Application.", kindApplication},
	{"Icon.", kindIcon},
	{"Notification.", kindNotification},
	{"Tray.", kindTray},
	{"Network.", kindNetwork},
	{"Audio.", kindAudio},
	{"Bluetooth.", kindBluetooth},
	{"Screenshot.", kindScreenshot},
}

// compositorPrefixes are the route prefixes that require a compositor.
var compositorPrefixes = []string{"Window.", "Workspace.", "Monitor.", "Layout.", "Config.", "Overview."}

// methodRequiresCompositor reports whether method needs a compositor. It is
// prefix-based (unknown methods in a gated category are gated too), matching
// the historical guard.
func methodRequiresCompositor(method string) bool {
	for _, prefix := range compositorPrefixes {
		if strings.HasPrefix(method, prefix) {
			return true
		}
	}
	return compositorMethods[method]
}

func routeForMethod(method string) (handlerKind, string, bool) {
	for _, route := range categoryRoutes {
		if strings.HasPrefix(method, route.prefix) {
			return route.kind, strings.TrimPrefix(method, route.prefix), true
		}
	}
	return 0, "", false
}

// dispatchRequest routes a decoded request to its category handler.
// It returns handled=false for methods outside every known category so the
// transport loop can answer "method not found" exactly as before.
// subscribed is true only for System.Subscribe.
func (s *Server) dispatchRequest(req Request) (result any, err error, handled bool, subscribed bool) {
	method := req.Method
	if method == "Overview.Toggle" {
		return nil, s.bundle.Workspaces.ToggleOverview(), true, false
	}
	if method == "Service.Status" {
		return s.serviceStatus(), nil, true, false
	}
	kind, action, ok := routeForMethod(method)
	if !ok {
		return nil, nil, false, false
	}
	switch kind {
	case kindClipboard:
		result, err = s.handleClipboard(action, req.Params)
	case kindMedia:
		result, err = s.handleMedia(action, req.Params)
	case kindWindow:
		result, err = s.handleWindows(action, req.Params)
	case kindWorkspace:
		result, err = s.handleWorkspaces(action, req.Params)
	case kindMonitor:
		result, err = s.handleMonitors(action, req.Params)
	case kindLayout:
		result, err = s.handleLayouts(action, req.Params)
	case kindConfig:
		result, err = s.handleConfig(action, req.Params)
	case kindSystem:
		if action == "Subscribe" {
			return "subscribed", nil, true, true
		}
		if idleActions[action] {
			result, err = s.handleIdle(action, req.Params)
		} else {
			result, err = s.handleSystem(action, req.Params)
		}
	case kindDarkmode:
		result, err = s.handleDarkmode(action, req.Params)
	case kindBrightness:
		result, err = s.handleBrightness(action, req.Params)
	case kindApplication:
		result, err = s.handleApplications(action, req.Params)
	case kindIcon:
		result, err = s.handleIcons(action, req.Params)
	case kindNotification:
		result, err = s.handleNotifications(action, req.Params)
	case kindTray:
		result, err = s.handleTray(action, req.Params)
	case kindNetwork:
		result, err = s.handleNetwork(action, req.Params)
	case kindAudio:
		result, err = s.handleAudio(action, req.Params)
	case kindBluetooth:
		result, err = s.handleBluetooth(action, req.Params)
	case kindScreenshot:
		result, err = s.handleScreenshot(action, req.Params)
	}
	return result, err, true, false
}

func (s *Server) serviceStatus() map[string]interface{} {
	return map[string]interface{}{
		"apiVersion":    1,
		"compositor":    s.compositorName(),
		"applications":  s.apps != nil,
		"icons":         s.iconResolver != nil,
		"media":         s.media != nil,
		"notifications": s.notifications != nil && s.notifications.Status() == "available",
		"tray":          s.tray != nil && s.tray.Status() == "available",
		"network":       s.network != nil && !s.network.Disabled(),
		"audio":         s.audio != nil && !s.audio.Disabled(),
		"bluetooth":     s.bluetooth != nil && !s.bluetooth.Disabled(),
		"screenshot":    s.screenshot != nil,
	}
}
