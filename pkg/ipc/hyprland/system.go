package hyprland

import (
	"fmt"

	"axctl/pkg/ipc"
)

func (h *Hyprland) SwitchKeyboardLayout(action string) error {
	cmd := fmt.Sprintf("switchxkblayout current %s", action)
	_, err := h.dispatch(cmd)
	return err
}

func (h *Hyprland) SetKeyboardLayouts(layouts string, variants string) error {
	if _, err := h.dispatch(fmt.Sprintf("keyword input:kb_layout %s", layouts)); err != nil {
		return err
	}
	if variants != "" {
		if _, err := h.dispatch(fmt.Sprintf("keyword input:kb_variant %s", variants)); err != nil {
			return err
		}
	} else {
		h.dispatch("keyword input:kb_variant ") // clear
	}
	return nil
}

func (h *Hyprland) GetCapabilities() (ipc.Capabilities, error) {
	return ipc.Capabilities{
		Blur:                true,
		Shadows:             true,
		Animations:          true,
		RoundedCorners:      true,
		WorkspacesSupported: true,
		WindowsSupported:    true,
		LayoutIntrospection: true,
		LayoutSetSupported:  true,
		LiveConfigGet:       true,
	}, nil
}
