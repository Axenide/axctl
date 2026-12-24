package server

import (
	"encoding/json"
	"fmt"
	"strings"

	"axctl/pkg/notifications"
)

// notificationBackend is the narrow port the server needs from the
// notifications context; the concrete *notifications.Service satisfies it.
type notificationBackend interface {
	Status() string
	Snapshot() []notifications.Notification
	Active() []notifications.Notification
	Subscribe() (<-chan notifications.Event, func())
	Start() error
	Close() error
	NotifyInternal(notifications.Notification) (uint32, error)
	Dismiss(uint32)
	CloseUser(uint32)
	Pause(uint32)
	Resume(uint32)
	Delete(uint32)
	ClearAll() error
	ClearHistory() error
	SetDoNotDisturb(bool)
	DoNotDisturb() bool
	InvokeAction(uint32, string) error
}

func (s *Server) notificationService() (notificationBackend, error) {
	if s.notifications == nil {
		return nil, fmt.Errorf("notification service is unavailable")
	}
	return s.notifications, nil
}

func (s *Server) handleNotifications(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List", "History":
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		return svc.Snapshot(), nil
	case "Active":
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		return svc.Active(), nil
	case "Status":
		if s.notifications == nil {
			return map[string]string{"status": "unavailable"}, nil
		}
		return map[string]string{"status": s.notifications.Status()}, nil
	case "Send":
		var p struct {
			AppName         string `json:"appName"`
			AppIcon         string `json:"appIcon"`
			Summary         string `json:"summary"`
			Body            string `json:"body"`
			Image           string `json:"image"`
			Urgency         string `json:"urgency"`
			Timeout         int32  `json:"expireTimeout"`
			HistoryPriority int    `json:"historyPriority"`
			ReplaceKey      string `json:"replaceKey"`
			OwnerToken      string `json:"ownerToken"`
			Popup           *bool  `json:"popup"`
			Actions         []struct {
				ID    string `json:"identifier"`
				Label string `json:"text"`
			} `json:"actions"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		actions := make([]notifications.Action, 0, len(p.Actions))
		for _, a := range p.Actions {
			actions = append(actions, notifications.Action{ID: a.ID, Label: a.Label})
		}
		urgency := uint8(1)
		switch strings.ToLower(p.Urgency) {
		case "low", "0":
			urgency = 0
		case "critical", "2":
			urgency = 2
		}
		popup := true
		if p.Popup != nil {
			popup = *p.Popup
		}
		id, err := svc.NotifyInternal(notifications.Notification{
			AppName: p.AppName, AppIcon: p.AppIcon, Summary: p.Summary, Body: p.Body, Image: p.Image,
			Urgency: urgency, Timeout: p.Timeout, HistoryPriority: p.HistoryPriority, ReplaceKey: p.ReplaceKey,
			OwnerToken: p.OwnerToken, Actions: actions, Popup: popup,
		})
		if err != nil {
			return nil, err
		}
		return map[string]uint32{"id": id}, nil
	case "Close", "Dismiss", "Delete":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		switch action {
		case "Dismiss":
			svc.Dismiss(p.ID)
		case "Delete":
			svc.Delete(p.ID)
		default:
			svc.CloseUser(p.ID)
		}
		return nil, nil
	case "Action":
		var p struct {
			ID       uint32 `json:"id"`
			ActionID string `json:"actionId"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		return nil, svc.InvokeAction(p.ID, p.ActionID)
	case "Pause", "Resume":
		var p struct {
			ID uint32 `json:"id"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		if action == "Pause" {
			svc.Pause(p.ID)
		} else {
			svc.Resume(p.ID)
		}
		return nil, nil
	case "ClearHistory":
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		return nil, svc.ClearHistory()
	case "Clear":
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		return nil, svc.ClearAll()
	case "SetDND":
		var p struct {
			Enabled bool `json:"enabled"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, err
		}
		svc, err := s.notificationService()
		if err != nil {
			return nil, err
		}
		svc.SetDoNotDisturb(p.Enabled)
		return nil, nil
	case "DND":
		if s.notifications == nil {
			return map[string]bool{"enabled": false}, nil
		}
		return map[string]bool{"enabled": s.notifications.DoNotDisturb()}, nil
	}
	return nil, fmt.Errorf("method not found")
}
