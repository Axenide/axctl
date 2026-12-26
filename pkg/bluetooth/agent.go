package bluetooth

import (
	"errors"
	"strings"

	"github.com/godbus/dbus/v5"
)

type bluetoothAgent struct {
	handler AgentHandler
}

func agentError(err error) *dbus.Error {
	if err == nil {
		return nil
	}
	msg := err.Error()
	switch {
	case strings.Contains(msg, "timed out"):
		return dbus.NewError("org.bluez.Error.AuthenticationTimeout", []any{msg})
	case errors.Is(err, ErrCanceled):
		return dbus.NewError("org.bluez.Error.Canceled", []any{msg})
	default:
		return dbus.NewError("org.bluez.Error.Rejected", []any{msg})
	}
}

func (a *bluetoothAgent) Release() *dbus.Error {
	if a.handler != nil {
		a.handler.AgentReleased()
	}
	return nil
}

func (a *bluetoothAgent) RequestPinCode(device dbus.ObjectPath) (string, *dbus.Error) {
	if a.handler == nil {
		return "", dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	pin, err := a.handler.RequestPinCode(string(device))
	if err != nil {
		return "", agentError(err)
	}
	return pin, nil
}

func (a *bluetoothAgent) DisplayPinCode(device dbus.ObjectPath, pincode string) *dbus.Error {
	if a.handler == nil {
		return dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	return agentError(a.handler.DisplayPinCode(string(device), pincode))
}

func (a *bluetoothAgent) RequestPasskey(device dbus.ObjectPath) (uint32, *dbus.Error) {
	if a.handler == nil {
		return 0, dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	passkey, err := a.handler.RequestPasskey(string(device))
	if err != nil {
		return 0, agentError(err)
	}
	return passkey, nil
}

func (a *bluetoothAgent) DisplayPasskey(device dbus.ObjectPath, passkey uint32, entered uint16) *dbus.Error {
	if a.handler == nil {
		return dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	return agentError(a.handler.DisplayPasskey(string(device), passkey, entered))
}

func (a *bluetoothAgent) RequestConfirmation(device dbus.ObjectPath, passkey uint32) *dbus.Error {
	if a.handler == nil {
		return dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	return agentError(a.handler.RequestConfirmation(string(device), passkey))
}

func (a *bluetoothAgent) RequestAuthorization(device dbus.ObjectPath) *dbus.Error {
	if a.handler == nil {
		return dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	return agentError(a.handler.RequestAuthorization(string(device)))
}

func (a *bluetoothAgent) AuthorizeService(device dbus.ObjectPath, uuid string) *dbus.Error {
	if a.handler == nil {
		return dbus.NewError("org.bluez.Error.Rejected", []any{"no pairing agent handler"})
	}
	return agentError(a.handler.AuthorizeService(string(device), uuid))
}

func (a *bluetoothAgent) Cancel() *dbus.Error {
	if a.handler != nil {
		a.handler.AgentCanceled()
	}
	return nil
}
