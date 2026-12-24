package notifications

import (
	"fmt"

	"github.com/godbus/dbus/v5"
)

func (s *Service) Notify(appName string, replacesID uint32, appIcon, summary, body string, actions []string, hints map[string]dbus.Variant, expireTimeout int32) (uint32, *dbus.Error) {
	parsedActions := make([]Action, 0, len(actions)/2)
	for i := 0; i+1 < len(actions); i += 2 {
		parsedActions = append(parsedActions, Action{ID: actions[i], Label: actions[i+1]})
	}
	input := Notification{
		AppName: appName,
		AppIcon: appIcon,
		Summary: summary,
		Body:    body,
		Actions: parsedActions,
		Urgency: 1,
		Popup:   true,
	}
	if urgency, ok := hintUint8(hints["urgency"]); ok {
		if urgency > 2 {
			urgency = 1
		}
		input.Urgency = urgency
	}
	input.Category, _ = hintString(hints["category"])
	input.DesktopEntry, _ = hintString(hints["desktop-entry"])
	input.Resident, _ = hintBool(hints["resident"])
	input.Transient, _ = hintBool(hints["transient"])
	input.Image, _ = s.imageFromHints(hints)
	if expireTimeout < -1 {
		expireTimeout = -1
	}
	if expireTimeout == -1 || expireTimeout == 0 {
		expireTimeout = 5000
		if input.Urgency == 2 {
			expireTimeout = 0
		}
	}
	input.Timeout = expireTimeout
	id, err := s.insert(replacesID, input, expireTimeout)
	if err != nil {
		return 0, dbus.MakeFailedError(err)
	}
	return id, nil
}

func (s *Service) CloseNotification(id uint32) *dbus.Error {
	s.closeNotification(id, 3)
	return nil
}

func (s *Service) GetCapabilities() ([]string, *dbus.Error) {
	return []string{"actions", "body", "body-markup", "icon-static", "persistence"}, nil
}

func (s *Service) GetServerInformation() (string, string, string, string, *dbus.Error) {
	return "axctl", "Axenide", "1", "1.3", nil
}

func (s *Service) InvokeAction(id uint32, actionID string) error {
	s.mu.RLock()
	notification, ok := s.active[id]
	conn := s.conn
	s.mu.RUnlock()
	if !ok {
		return fmt.Errorf("notification %d is not active", id)
	}
	valid := false
	for _, action := range notification.Actions {
		if action.ID == actionID {
			valid = true
			break
		}
	}
	if !valid {
		return fmt.Errorf("unknown action %q", actionID)
	}
	if conn != nil {
		if err := conn.Emit(objectPath, interfaceID+".ActionInvoked", id, actionID); err != nil {
			return err
		}
	}
	s.publish(Event{Type: "action-invoked", Notification: notification, ActionID: actionID})
	if !notification.Resident {
		s.closeNotification(id, 2)
	}
	return nil
}
