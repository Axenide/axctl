package server

import (
	"axctl/pkg/idle"
	"encoding/json"
	"errors"
	"fmt"
	"strings"
)

var errIdleUnavailable = errors.New("Idle management not supported on this session")

// idleBackend is the narrow port the server needs from the idle context;
// *idle.IdleManager satisfies it.
type idleBackend interface {
	Close() error
	SetIdleMonitorCallback(func(id uint32, isIdle bool))
	Inhibit(on bool) error
	WaitIdle(timeoutMs uint32) error
	WaitResume(timeoutMs uint32) error
	WaitInputIdle(timeoutMs uint32) error
	WaitInputResume(timeoutMs uint32) error
	IsIdle(timeoutMs uint32) (bool, error)
	IsInputIdle(timeoutMs uint32) (bool, error)
	IsInhibited() bool
	CreateIdleMonitor(timeoutMs uint32, respectInhibitors bool, enabled bool) (idle.IdleMonitorState, error)
	UpdateIdleMonitor(id uint32, timeoutMs uint32, respectInhibitors bool, enabled bool) (idle.IdleMonitorState, error)
	DestroyIdleMonitor(id uint32) error
	GetIdleMonitor(id uint32) (idle.IdleMonitorState, error)
	CreateIdleInhibitor(enabled bool) (idle.IdleInhibitorState, error)
	SetIdleInhibitorEnabled(id uint32, enabled bool) (idle.IdleInhibitorState, error)
	GetIdleInhibitor(id uint32) (idle.IdleInhibitorState, error)
	DestroyIdleInhibitor(id uint32) error
	InhibitSystem(on bool) error
	IsSystemInhibited() bool
	MediaInhibitorCheck() (map[string]interface{}, error)
	AppInhibitorCheck(patterns []string) (map[string]bool, error)
}

var _ idleBackend = (*idle.IdleManager)(nil)

func (s *Server) idleManager() (idleBackend, error) {
	if s.idleMgr == nil {
		return nil, errIdleUnavailable
	}
	return s.idleMgr, nil
}

func boolString(v bool) string {
	if v {
		return "true"
	}
	return "false"
}

func (s *Server) handleSystem(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "Execute":
		var p struct {
			Command string `json:"command"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.bundle.System.Execute(p.Command)
	case "GetCursorPosition":
		x, y, err := s.bundle.System.GetCursorPosition()
		if err != nil {
			return nil, err
		}
		return map[string]int{"x": x, "y": y}, nil
	case "GetCapabilities":
		return s.bundle.Capabilities.GetCapabilities()
	case "GetCompositor":
		return s.compositorName(), nil
	case "KeymonStatus":
		return s.keyMon.Status(), nil
	case "Exit":
		return nil, s.bundle.System.Exit()
	case "SwitchKeyboardLayout":
		var p struct {
			Action string `json:"action"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Action == "" {
			p.Action = "next"
		}
		return nil, s.bundle.System.SwitchKeyboardLayout(p.Action)
	case "SetKeyboardLayouts":
		var p struct {
			Layouts  string `json:"layouts"`
			Variants string `json:"variants"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, s.bundle.System.SetKeyboardLayouts(p.Layouts, p.Variants)
	}
	return nil, fmt.Errorf("method not found")
}

func (s *Server) handleIdle(action string, raw json.RawMessage) (any, error) {
	im, err := s.idleManager()
	if err != nil {
		return nil, err
	}
	switch action {
	case "IdleInhibit":
		var p struct {
			On bool `json:"on"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, im.Inhibit(p.On)
	case "IdleWait", "ResumeWait", "InputIdleWait", "InputResumeWait":
		var p struct {
			TimeoutMs uint32 `json:"timeout_ms"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		switch action {
		case "IdleWait":
			return nil, im.WaitIdle(p.TimeoutMs)
		case "ResumeWait":
			return nil, im.WaitResume(p.TimeoutMs)
		case "InputIdleWait":
			return nil, im.WaitInputIdle(p.TimeoutMs)
		default:
			return nil, im.WaitInputResume(p.TimeoutMs)
		}
	case "IsIdle", "IsInputIdle":
		var p struct {
			TimeoutMs uint32 `json:"timeout_ms"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		var isIdle bool
		var err error
		if action == "IsIdle" {
			isIdle, err = im.IsIdle(p.TimeoutMs)
		} else {
			isIdle, err = im.IsInputIdle(p.TimeoutMs)
		}
		if err != nil {
			return nil, err
		}
		return boolString(isIdle), nil
	case "IsInhibited":
		return boolString(im.IsInhibited()), nil
	case "IdleMonitorCreate":
		var p struct {
			TimeoutMs         *uint32 `json:"timeout_ms"`
			RespectInhibitors *bool   `json:"respect_inhibitors"`
			Enabled           *bool   `json:"enabled"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		timeoutMs := uint32(0)
		respectInhibitors := true
		enabled := true
		if p.TimeoutMs != nil {
			timeoutMs = *p.TimeoutMs
		}
		if p.RespectInhibitors != nil {
			respectInhibitors = *p.RespectInhibitors
		}
		if p.Enabled != nil {
			enabled = *p.Enabled
		}
		return im.CreateIdleMonitor(timeoutMs, respectInhibitors, enabled)
	case "IdleMonitorUpdate":
		var p struct {
			ID                uint32  `json:"id"`
			TimeoutMs         *uint32 `json:"timeout_ms"`
			RespectInhibitors *bool   `json:"respect_inhibitors"`
			Enabled           *bool   `json:"enabled"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		current, err := im.GetIdleMonitor(p.ID)
		if err != nil {
			return nil, err
		}
		timeoutMs := current.TimeoutMs
		respectInhibitors := current.RespectInhibitors
		enabled := current.Enabled
		if p.TimeoutMs != nil {
			timeoutMs = *p.TimeoutMs
		}
		if p.RespectInhibitors != nil {
			respectInhibitors = *p.RespectInhibitors
		}
		if p.Enabled != nil {
			enabled = *p.Enabled
		}
		return im.UpdateIdleMonitor(p.ID, timeoutMs, respectInhibitors, enabled)
	case "IdleMonitorGet":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return im.GetIdleMonitor(p.ID)
	case "IdleMonitorDestroy":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, im.DestroyIdleMonitor(p.ID)
	case "IdleInhibitorCreate":
		var p struct {
			Enabled *bool `json:"enabled"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		enabled := false
		if p.Enabled != nil {
			enabled = *p.Enabled
		}
		return im.CreateIdleInhibitor(enabled)
	case "IdleInhibitorSet":
		var p struct {
			ID      uint32 `json:"id"`
			Enabled bool   `json:"enabled"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return im.SetIdleInhibitorEnabled(p.ID, p.Enabled)
	case "IdleInhibitorGet":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return im.GetIdleInhibitor(p.ID)
	case "IdleInhibitorDestroy":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, im.DestroyIdleInhibitor(p.ID)
	case "InhibitSystem":
		var p struct {
			On bool `json:"on"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, im.InhibitSystem(p.On)
	case "IsSystemInhibited":
		return boolString(im.IsSystemInhibited()), nil
	case "AppInhibitCheck":
		var p struct {
			Patterns []string `json:"patterns"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		matches, err := im.AppInhibitorCheck(p.Patterns)
		if err != nil {
			return nil, err
		}
		if s.isMango() {
			patterns := p.Patterns
			if len(patterns) == 0 {
				patterns = []string{"vlc", "mpv", "firefox", "chromium", "chrome", "brave", "vivaldi", "steam"}
			}
			for _, window := range s.cache.GetWindows() {
				for _, pattern := range patterns {
					if strings.Contains(strings.ToLower(window.AppID), strings.ToLower(pattern)) {
						matches[window.AppID] = true
						break
					}
				}
			}
		}
		return matches, nil
	case "MediaInhibitCheck":
		return im.MediaInhibitorCheck()
	}
	return nil, fmt.Errorf("method not found")
}
