package server

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/tray"
)

// trayBackend is the narrow port the server needs from the tray context;
// the concrete *tray.Service satisfies it.
type trayBackend interface {
	Status() string
	List() []tray.Item
	Rescan() (int, error)
	Subscribe() (<-chan tray.Event, func())
	Start() error
	Close() error
	Activate(string, int32, int32) error
	SecondaryActivate(string, int32, int32) error
	ContextMenu(string, int32, int32) error
	Scroll(string, int32, string) error
	Menu(string) (uint32, []tray.MenuItem, error)
	MenuEvent(string, int32, string) error
}

func (s *Server) trayService() (trayBackend, error) {
	if s.tray == nil {
		return nil, fmt.Errorf("tray service is unavailable")
	}
	return s.tray, nil
}

func (s *Server) handleTray(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		return svc.List(), nil
	case "Rescan":
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		registered, err := svc.Rescan()
		if err != nil {
			return nil, err
		}
		return map[string]int{"registered": registered}, nil
	case "Status":
		if s.tray == nil {
			return map[string]string{"status": "unavailable"}, nil
		}
		return map[string]string{"status": s.tray.Status()}, nil
	case "Activate", "SecondaryActivate", "ContextMenu":
		var p struct {
			ID string `json:"id"`
			X  int32  `json:"x"`
			Y  int32  `json:"y"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		switch action {
		case "Activate":
			return nil, svc.Activate(p.ID, p.X, p.Y)
		case "SecondaryActivate":
			return nil, svc.SecondaryActivate(p.ID, p.X, p.Y)
		default:
			return nil, svc.ContextMenu(p.ID, p.X, p.Y)
		}
	case "Scroll":
		var p struct {
			ID          string `json:"id"`
			Delta       int32  `json:"delta"`
			Orientation string `json:"orientation"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		return nil, svc.Scroll(p.ID, p.Delta, p.Orientation)
	case "Menu":
		var p struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		revision, items, err := svc.Menu(p.ID)
		if err != nil {
			return nil, err
		}
		return map[string]interface{}{"revision": revision, "items": items}, nil
	case "MenuEvent":
		var p struct {
			ID     string `json:"id"`
			MenuID int32  `json:"menuId"`
			Event  string `json:"event"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.trayService()
		if err != nil {
			return nil, err
		}
		if p.Event == "" {
			p.Event = "clicked"
		}
		return nil, svc.MenuEvent(p.ID, p.MenuID, p.Event)
	}
	return nil, fmt.Errorf("method not found")
}
