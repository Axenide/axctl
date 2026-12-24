package niri

import (
	"fmt"

	"axctl/pkg/ipc"
)

func (n *Niri) SwitchKeyboardLayout(action string) error {
	var target interface{}
	switch action {
	case "next":
		target = "Next"
	case "prev":
		target = "Prev"
	default:
		var idx int
		if _, err := fmt.Sscanf(action, "%d", &idx); err != nil {
			return fmt.Errorf("invalid layout action %q: must be next, prev or an index", action)
		}
		if idx < 0 || idx > 255 {
			return fmt.Errorf("layout index out of range: %d", idx)
		}
		target = idx
	}
	return n.requestAction(map[string]interface{}{"SwitchLayout": target})
}

func (n *Niri) SetKeyboardLayouts(layouts string, variants string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) GetCapabilities() (ipc.Capabilities, error) {
	return ipc.Capabilities{
		Blur:                true,
		Shadows:             true,
		Animations:          true,
		RoundedCorners:      true,
		WorkspacesSupported: true,
		WindowsSupported:    true,
		BlindStateToggles:   true,
	}, nil
}

type niriWindow struct {
	ID          uint64            `json:"id"`
	Title       *string           `json:"title"`
	AppID       *string           `json:"app_id"`
	PID         *int32            `json:"pid"`
	WorkspaceID *uint64           `json:"workspace_id"`
	IsFocused   bool              `json:"is_focused"`
	IsFloating  bool              `json:"is_floating"`
	IsUrgent    bool              `json:"is_urgent"`
	Layout      *niriWindowLayout `json:"layout"`
}

type niriWindowLayout struct {
	WindowSize *[2]int `json:"window_size"`
}

type niriWindowEvent struct {
	Window niriWindow `json:"window"`
}

type niriWorkspace struct {
	ID             uint64  `json:"id"`
	Idx            uint8   `json:"idx"`
	Name           *string `json:"name"`
	Output         *string `json:"output"`
	IsUrgent       bool    `json:"is_urgent"`
	IsActive       bool    `json:"is_active"`
	IsFocused      bool    `json:"is_focused"`
	ActiveWindowID *uint64 `json:"active_window_id"`
}

type niriOutputMode struct {
	Width       uint16 `json:"width"`
	Height      uint16 `json:"height"`
	RefreshRate uint32 `json:"refresh_rate"`
	IsPreferred bool   `json:"is_preferred"`
}

type niriLogicalOutput struct {
	X         int     `json:"x"`
	Y         int     `json:"y"`
	Width     uint32  `json:"width"`
	Height    uint32  `json:"height"`
	Scale     float64 `json:"scale"`
	Transform string  `json:"transform"`
}

type niriOutput struct {
	Name         string             `json:"name"`
	Make         string             `json:"make"`
	Model        string             `json:"model"`
	Serial       *string            `json:"serial"`
	PhysicalSize *[2]uint32         `json:"physical_size"`
	Modes        []niriOutputMode   `json:"modes"`
	CurrentMode  *uint64            `json:"current_mode"`
	IsCustomMode bool               `json:"is_custom_mode"`
	VRRSupported bool               `json:"vrr_supported"`
	VRREnabled   bool               `json:"vrr_enabled"`
	Logical      *niriLogicalOutput `json:"logical"`
	MaxBPC       *uint8             `json:"max_bpc"`
}
