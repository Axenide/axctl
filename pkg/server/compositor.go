package server

import (
	"encoding/json"
	"errors"
	"fmt"
)

func (s *Server) handleWindows(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		return s.cache.GetWindows(), nil
	case "Active":
		activeID, err := s.windows.ActiveWindow()
		if err != nil {
			return nil, err
		}
		return map[string]string{"id": activeID}, nil
	case "Focus":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.windows.FocusWindow(p.ID)
	case "FocusDir":
		var p struct {
			Direction string `json:"direction"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.windows.FocusDir(p.Direction)
	case "Close":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.CloseWindow(id)
	case "Move":
		var p struct {
			ID        string `json:"id"`
			Direction string `json:"direction"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.MoveWindow(id, p.Direction)
	case "Resize":
		var p struct {
			ID     string `json:"id"`
			Width  int    `json:"width"`
			Height int    `json:"height"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.ResizeWindow(id, p.Width, p.Height)
	case "ToggleFloating":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.ToggleFloating(id)
	case "Fullscreen":
		var p struct {
			ID    string `json:"id"`
			State bool   `json:"state"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.SetFullscreen(id, p.State)
	case "Maximize":
		var p struct {
			ID    string `json:"id"`
			State bool   `json:"state"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.SetMaximized(id, p.State)
	case "FakeFullscreen":
		var p struct {
			ID    string `json:"id"`
			State bool   `json:"state"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.SetFakeFullscreen(id, p.State)
	case "Pin":
		var p struct {
			ID    string `json:"id"`
			State bool   `json:"state"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.PinWindow(id, p.State)
	case "ToggleGroup":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.ToggleGroup(id)
	case "GroupNav":
		var p struct {
			Direction string `json:"direction"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.windows.GroupNav(p.Direction)
	case "LayoutProp":
		var p struct {
			ID    string `json:"id"`
			Key   string `json:"key"`
			Value string `json:"value"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.SetLayoutProperty(id, p.Key, p.Value)
	case "MovePixel":
		var p struct {
			ID string `json:"id"`
			X  int    `json:"x"`
			Y  int    `json:"y"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.ID)
		return nil, s.windows.MoveWindowPixel(id, p.X, p.Y)
	case "MoveToWorkspaceSilent":
		var p struct {
			WindowID    string `json:"window_id"`
			WorkspaceID string `json:"workspace_id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.WindowID)
		return nil, s.workspaces.MoveToWorkspaceSilent(id, p.WorkspaceID)
	}
	return nil, fmt.Errorf("method not found")
}

func (s *Server) handleWorkspaces(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		return s.cache.GetWorkspaces(), nil
	case "Active":
		ws, err := s.workspaces.ActiveWorkspace()
		if err != nil {
			return nil, err
		}
		return ws, nil
	case "Switch":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.workspaces.SwitchWorkspace(p.ID)
	case "MoveTo":
		var p struct {
			WindowID    string `json:"window_id"`
			WorkspaceID string `json:"workspace_id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.WindowID)
		return nil, s.workspaces.MoveToWorkspace(id, p.WorkspaceID)
	case "ToggleSpecial":
		var p struct {
			Name string `json:"name"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.workspaces.ToggleSpecialWorkspace(p.Name)
	}
	return nil, fmt.Errorf("method not found")
}

func (s *Server) handleMonitors(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		return s.cache.GetMonitors(), nil
	case "Focus":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.monitors.FocusMonitor(p.ID)
	case "MoveTo":
		var p struct {
			WindowID  string `json:"window_id"`
			MonitorID string `json:"monitor_id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		id, _ := s.resolveID(p.WindowID)
		return nil, s.monitors.MoveToMonitor(id, p.MonitorID)
	case "SetDpms":
		var p struct {
			MonitorID string `json:"monitor_id"`
			On        bool   `json:"on"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.monitors.SetDpms(p.MonitorID, p.On)
	}
	return nil, fmt.Errorf("method not found")
}

func (s *Server) handleLayouts(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		return s.listLayouts()
	case "Set":
		var p struct {
			Name string `json:"name"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Name == "" {
			return nil, errors.New("layout name is required")
		}
		if items, lerr := s.layouts.ListLayouts(); lerr == nil && len(items) > 0 {
			if !layoutExists(items, p.Name) {
				return nil, fmt.Errorf("layout %q is not available; use Layout.List to see options", p.Name)
			}
		}
		return nil, s.layouts.SetLayout(p.Name)
	case "Current":
		return s.currentLayout()
	case "Next", "Prev":
		var p struct {
			Wrap *bool `json:"wrap,omitempty"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		direction := +1
		if action == "Prev" {
			direction = -1
		}
		return s.cycleLayout(direction, p.Wrap)
	}
	return nil, fmt.Errorf("method not found")
}
