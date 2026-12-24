package server

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/ipc"
)

func (s *Server) watchEvents() {
	events, err := s.compositor.Subscribe()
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
			if id, ok := e.Payload["address"].(string); ok {
				s.cache.RemoveWindow(id)
				s.broadcastEvent("Event.WindowClosed", map[string]string{"ID": id})
			} else if id, ok := e.Payload["id"].(string); ok {
				s.cache.RemoveWindow(id)
				s.broadcastEvent("Event.WindowClosed", map[string]string{"ID": id})
			} else if id, ok := e.Payload["id"].(int); ok {
				strID := fmt.Sprintf("%d", id)
				s.cache.RemoveWindow(strID)
				s.broadcastEvent("Event.WindowClosed", map[string]string{"ID": strID})
			}
		case ipc.EventWindowFocused:
			// Mark focus in cache BEFORE broadcasting
			if addr, ok := e.Payload["address"].(string); ok {
				s.cache.MarkWindowFocused(addr)
			}
			// Track window in cache if not already present (helps Mango accumulate windows)
			if e.Window != nil && e.Window.ID != "" {
				existing := s.cache.GetWindows()
				found := false
				for _, w := range existing {
					if w.ID == e.Window.ID {
						found = true
						break
					}
				}
				if !found {
					s.cache.AddWindow(*e.Window)
				}
			}
			s.broadcastEvent("Event.WindowFocused", e.Payload)
		case ipc.EventWindowTitleChanged:
			var id string
			if addr, ok := e.Payload["address"].(string); ok {
				id = addr
			} else if idStr, ok := e.Payload["id"].(string); ok {
				id = idStr
			} else if idInt, ok := e.Payload["id"].(int); ok {
				id = fmt.Sprintf("%d", idInt)
			}
			if id != "" {
				if title, ok := e.Payload["title"].(string); ok {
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
			s.broadcastEvent("Event.WindowTitleChanged", e.Payload)
		case ipc.EventWorkspaceChanged:
			s.initCache()
			if name, ok := e.Payload["name"].(string); ok {
				s.broadcastEvent("Event.WorkspaceChanged", map[string]string{"Name": name})
			} else {
				s.broadcastEvent("Event.WorkspaceChanged", e.Payload)
			}
		case ipc.EventWindowMoved:
			// Same as window created: the event's workspace value is a
			// name, not the dump's numeric ID, so patching a single entry
			// can desync the cache. Refresh instead.
			s.initCache()
			s.broadcastEvent("Event.WindowMoved", e.Payload)
		case ipc.EventMonitorChanged:
			s.initCache()
			s.broadcastEvent("Event.MonitorChanged", e.Payload)
		case ipc.EventConfigReloaded:
			s.initCache()
			s.broadcastEvent("Event.ConfigReloaded", nil)
		case ipc.EventFullscreenChanged:
			// Fullscreen changes are not limited to the focused window
			// (clients can request fullscreen on any monitor), so a
			// targeted cache patch is unreliable. Refresh the whole cache
			// so subscribers immediately see the real state.
			s.initCache()
			s.broadcastEvent("Event.FullscreenChanged", e.Payload)
		case ipc.EventFocusedMonitorChanged:
			s.initCache()
			s.broadcastEvent("Event.FocusedMonitorChanged", e.Payload)
		case ipc.EventOverviewChanged:
			if open, ok := e.Payload["is_open"].(bool); ok {
				s.mu.Lock()
				s.overviewOpen = &open
				s.mu.Unlock()
			}
			s.broadcastEvent("Event.OverviewChanged", e.Payload)
		default:
			// Check if this is a floating mode change (has address + floating in payload)
			if addr, ok := e.Payload["address"].(string); ok {
				if floating, ok := e.Payload["floating"].(bool); ok {
					s.cache.UpdateWindowFloating(addr, floating)
					s.broadcastEvent("Event.FloatingChanged", e.Payload)
					continue
				}
			}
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
