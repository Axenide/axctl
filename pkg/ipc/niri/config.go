package niri

import (
	"fmt"

	"axctl/pkg/ipc"
)

func (n *Niri) GetConfig(key string) (interface{}, error) {
	return nil, ipc.ErrNotSupported
}

func (n *Niri) BatchConfig(configs map[string]interface{}) error {
	for k, v := range configs {
		if err := n.SetConfig(k, v); err != nil {
			return err
		}
	}
	return nil
}

func (n *Niri) BatchKeybinds(jsonPayload string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) RawBatch(command string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) GetAnimations() (interface{}, error) {
	return nil, ipc.ErrNotSupported
}

func (n *Niri) GetCursorPosition() (int, int, error) {
	return 0, 0, ipc.ErrNotSupported
}

func (n *Niri) BindKey(mods, key, command string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) UnbindKey(mods, key string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) SetLayout(name string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) ListLayouts() ([]ipc.Layout, error) {
	return []ipc.Layout{
		{Name: "scrolling", Current: true, Source: ipc.LayoutSourceStatic},
	}, nil
}

func (n *Niri) SetConfig(key string, value interface{}) error {
	switch key {
	case "border.active_color", "border.inactive_color":
		_ = ipc.FirstColor(fmt.Sprintf("%v", value))
		return ipc.ErrNotSupported
	default:
		return ipc.ErrNotSupported
	}
}

func (n *Niri) LoadConfig(path string) error {
	args := map[string]interface{}{}
	if path != "" {
		args["path"] = path
	}
	return n.requestAction(map[string]interface{}{"LoadConfigFile": args})
}

func (n *Niri) ReloadConfig() error {
	return n.LoadConfig("")
}

func (n *Niri) SetDpms(monitorID string, on bool) error {
	action := "Off"
	if on {
		action = "On"
	}
	return n.request(map[string]interface{}{
		"Output": map[string]interface{}{
			"output": monitorID,
			"action": action,
		},
	}, nil)
}

func (n *Niri) Execute(command string) error {
	return n.requestAction(map[string]interface{}{
		"Spawn": map[string]interface{}{"command": []string{"sh", "-c", command}},
	})
}

func (n *Niri) Exit() error {
	return n.requestAction(map[string]interface{}{
		"Quit": map[string]interface{}{"skip_confirmation": true},
	})
}
