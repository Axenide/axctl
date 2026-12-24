package server

import (
	"encoding/json"
	"strings"
)

var idleActions = map[string]bool{
	"IdleInhibit": true, "IdleWait": true, "ResumeWait": true, "InputIdleWait": true,
	"InputResumeWait": true, "IsIdle": true, "IsInhibited": true, "IsInputIdle": true,
	"IdleMonitorCreate": true, "IdleMonitorUpdate": true, "IdleMonitorGet": true, "IdleMonitorDestroy": true,
	"IdleInhibitorCreate": true, "IdleInhibitorSet": true, "IdleInhibitorGet": true, "IdleInhibitorDestroy": true,
	"InhibitSystem": true, "IsSystemInhibited": true, "AppInhibitCheck": true, "MediaInhibitCheck": true,
}

// dispatchRequest routes a decoded request to its category handler.
// It returns handled=false for methods outside every known category so the
// transport loop can answer "method not found" exactly as before.
// subscribed is true only for System.Subscribe.
func (s *Server) dispatchRequest(req Request) (result any, err error, handled bool, subscribed bool) {
	method := req.Method
	route := func(prefix string, handler func(string, json.RawMessage) (any, error)) (any, error, bool, bool) {
		if strings.HasPrefix(method, prefix) {
			r, e := handler(strings.TrimPrefix(method, prefix), req.Params)
			return r, e, true, false
		}
		return nil, nil, false, false
	}
	if r, e, ok, sub := route("Clipboard.", s.handleClipboard); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Media.", s.handleMedia); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Window.", s.handleWindows); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Workspace.", s.handleWorkspaces); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Monitor.", s.handleMonitors); ok {
		return r, e, ok, sub
	}
	if method == "Overview.Toggle" {
		return nil, s.compositor.ToggleOverview(), true, false
	}
	if r, e, ok, sub := route("Layout.", s.handleLayouts); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Config.", s.handleConfig); ok {
		return r, e, ok, sub
	}
	if method == "System.Subscribe" {
		return "subscribed", nil, true, true
	}
	if strings.HasPrefix(method, "System.") {
		action := strings.TrimPrefix(method, "System.")
		if idleActions[action] {
			r, e := s.handleIdle(action, req.Params)
			return r, e, true, false
		}
		r, e := s.handleSystem(action, req.Params)
		return r, e, true, false
	}
	if r, e, ok, sub := route("Darkmode.", s.handleDarkmode); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Brightness.", s.handleBrightness); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Application.", s.handleApplications); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Icon.", s.handleIcons); ok {
		return r, e, ok, sub
	}
	if method == "Service.Status" {
		return s.serviceStatus(), nil, true, false
	}
	if r, e, ok, sub := route("Notification.", s.handleNotifications); ok {
		return r, e, ok, sub
	}
	if r, e, ok, sub := route("Tray.", s.handleTray); ok {
		return r, e, ok, sub
	}
	return nil, nil, false, false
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
	}
}
