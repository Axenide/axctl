package server

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/ipc"
)

// eventWireParams builds the canonical broadcast params for a compositor
// event from its typed fields. Keys are stable across backends:
// window_id, title, app_id, workspace_id, workspace_name, monitor_id,
// floating, fullscreen, urgent, focused, failed, action,
// active_window_id, monitors, active, workspaces. Nil when no field applies.
func eventWireParams(e ipc.Event) any {
	params := map[string]any{}
	if id := e.ResolvedWindowID(); id != "" {
		params["window_id"] = id
	}
	if title := e.ResolvedTitle(); title != "" {
		params["title"] = title
	}
	appID := e.AppID
	if appID == "" && e.Window != nil {
		appID = e.Window.AppID
	}
	if appID != "" {
		params["app_id"] = appID
	}
	workspaceID := e.WorkspaceID
	if workspaceID == "" && e.Window != nil {
		workspaceID = e.Window.WorkspaceID
	}
	if workspaceID != "" {
		params["workspace_id"] = workspaceID
	}
	if e.WorkspaceName != "" {
		params["workspace_name"] = e.WorkspaceName
	}
	monitorID := e.MonitorID
	if monitorID == "" && e.Window != nil {
		monitorID = e.Window.MonitorID
	}
	if monitorID != "" {
		params["monitor_id"] = monitorID
	}
	if e.Floating != nil {
		params["floating"] = *e.Floating
	}
	if e.Fullscreen != nil {
		params["fullscreen"] = *e.Fullscreen
	}
	if e.Urgent != nil {
		params["urgent"] = *e.Urgent
	}
	if e.Focused != nil {
		params["focused"] = *e.Focused
	}
	if e.Failed != nil {
		params["failed"] = *e.Failed
	}
	if e.Action != "" {
		params["action"] = e.Action
	}
	if e.ActiveWindowID != "" {
		params["active_window_id"] = e.ActiveWindowID
	}
	if e.OverviewOpen != nil {
		params["is_open"] = *e.OverviewOpen
	}
	if len(e.Monitors) > 0 {
		params["monitors"] = e.Monitors
	}
	if e.ActiveMonitor != "" {
		params["active"] = e.ActiveMonitor
	}
	if len(e.Workspaces) > 0 {
		params["workspaces"] = e.Workspaces
	}
	if len(params) == 0 {
		return nil
	}
	return params
}

func (s *Server) watchEvents() {
	events, err := s.bundle.Events.Subscribe()
	if err != nil {
		fmt.Printf("[Server] Error subscribing to events: %v\n", err)
		return
	}

	for e := range events {
		switch e.Type {
		case ipc.EventWindowCreated:
			// The event carries the workspace NAME and no monitor info,
			// which does not match the ID-based window dump (special and
			// named workspaces would never match). Replace the appended
			// entry with a fresh dump instead of trusting it.
			s.initCache()
			if e.Window != nil {
				s.broadcastEvent("Event.WindowCreated", e.Window)
			}
		case ipc.EventWindowClosed:
			if id := e.ResolvedWindowID(); id != "" {
				s.cache.RemoveWindow(id)
				s.broadcastEvent("Event.WindowClosed", eventWireParams(e))
			}
		case ipc.EventWindowFocused:
			// Mark focus in cache BEFORE broadcasting
			if addr := e.ResolvedWindowID(); addr != "" {
				s.cache.MarkWindowFocused(addr)
			}
			// Track window in cache if not already present (helps Mango accumulate windows)
			if e.Window != nil && e.Window.ID != "" {
				found := false
				for _, w := range s.cache.GetWindows() {
					if w.ID == e.Window.ID {
						found = true
						break
					}
				}
				if !found {
					s.cache.AddWindow(*e.Window)
				}
			}
			s.broadcastEvent("Event.WindowFocused", eventWireParams(e))
		case ipc.EventWindowTitleChanged:
			if id := e.ResolvedWindowID(); id != "" {
				if title := e.ResolvedTitle(); title != "" {
					s.cache.UpdateWindowTitle(id, title)
				}
			}
			// Unfocused windows open as title-changed events; if the
			// window is not tracked yet (e.g. it opened on a workspace
			// that just emptied), add it instead of dropping it.
			if e.Window != nil && e.Window.ID != "" {
				found := false
				for _, w := range s.cache.GetWindows() {
					if w.ID == e.Window.ID {
						found = true
						break
					}
				}
				if !found {
					s.cache.AddWindow(*e.Window)
				}
			}
			s.broadcastEvent("Event.WindowTitleChanged", eventWireParams(e))
		case ipc.EventWorkspaceChanged:
			s.initCache()
			s.broadcastEvent("Event.WorkspaceChanged", eventWireParams(e))
		case ipc.EventWindowMoved:
			// Same as window created: the event's workspace value is a
			// name, not the dump's numeric ID, so patching a single entry
			// can desync the cache. Refresh instead.
			s.initCache()
			s.broadcastEvent("Event.WindowMoved", eventWireParams(e))
		case ipc.EventMonitorChanged:
			s.initCache()
			s.broadcastEvent("Event.MonitorChanged", eventWireParams(e))
		case ipc.EventConfigReloaded:
			s.initCache()
			s.broadcastEvent("Event.ConfigReloaded", eventWireParams(e))
		case ipc.EventFullscreenChanged:
			// Fullscreen changes are not limited to the focused window
			// (clients can request fullscreen on any monitor), so a
			// targeted cache patch is unreliable. Refresh the whole cache
			// so subscribers immediately see the real state.
			s.initCache()
			s.broadcastEvent("Event.FullscreenChanged", eventWireParams(e))
		case ipc.EventFocusedMonitorChanged:
			s.initCache()
			s.broadcastEvent("Event.FocusedMonitorChanged", eventWireParams(e))
		case ipc.EventOverviewChanged:
			if open, ok := e.OverviewOpenValue(); ok {
				s.mu.Lock()
				s.overviewOpen = &open
				s.mu.Unlock()
			}
			s.broadcastEvent("Event.OverviewChanged", eventWireParams(e))
		case ipc.EventFloatingChanged:
			if addr := e.ResolvedWindowID(); addr != "" {
				if floating, ok := e.FloatingValue(); ok {
					s.cache.UpdateWindowFloating(addr, floating)
					s.broadcastEvent("Event.FloatingChanged", eventWireParams(e))
					continue
				}
			}
			s.initCache()
			s.broadcastEvent("Event.CacheRefreshed", nil)
		case ipc.EventWindowGeometryChanged:
			if id := e.ResolvedWindowID(); id != "" && e.Window != nil {
				if s.cache.UpdateWindowGeometry(id, e.Window.X, e.Window.Y, e.Window.Width, e.Window.Height) {
					s.broadcastEvent("Event.CacheRefreshed", nil)
					continue
				}
			}
			s.initCache()
			s.broadcastEvent("Event.CacheRefreshed", nil)
		case ipc.EventCacheRefreshed:
			s.initCache()
			s.broadcastEvent("Event.CacheRefreshed", nil)
		default:
			s.initCache()
			s.broadcastEvent("Event.CacheRefreshed", nil)
		}
	}
}

type Request struct {
	ID     interface{}     `json:"id"`
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

type Response struct {
	ID     interface{} `json:"id"`
	Result interface{} `json:"result,omitempty"`
	Error  string      `json:"error,omitempty"`
}
