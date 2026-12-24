package hyprland

import (
	"encoding/json"
	"fmt"
	"strings"

	"axctl/pkg/ipc"
)

func (h *Hyprland) GetConfig(key string) (interface{}, error) {
	resp, err := h.dispatch(fmt.Sprintf("j/getoption %s", key))
	if err != nil {
		return nil, err
	}
	var data interface{}
	if err := json.Unmarshal([]byte(resp), &data); err != nil {
		return nil, err
	}
	return data, nil
}

func (h *Hyprland) BatchConfig(configs map[string]interface{}) error {
	var cmds []string

	mapping := map[string]string{
		"gaps.inner":            "general:gaps_in",
		"gaps.outer":            "general:gaps_out",
		"border.width":          "general:border_size",
		"border.active_color":   "general:col.active_border",
		"border.inactive_color": "general:col.inactive_border",
		"opacity.active":        "decoration:active_opacity",
		"opacity.inactive":      "decoration:inactive_opacity",
		"blur.enabled":          "decoration:blur:enabled",
		"blur.size":             "decoration:blur:size",
		"blur.passes":           "decoration:blur:passes",
	}

	for k, v := range configs {
		hyprKey := k
		if mapped, ok := mapping[k]; ok {
			hyprKey = mapped
		}
		cmds = append(cmds, fmt.Sprintf("keyword %s %v", hyprKey, v))
	}
	_, err := h.dispatch(fmt.Sprintf("[[BATCH]]%s", strings.Join(cmds, ";")))
	return err
}

func (h *Hyprland) BatchKeybinds(jsonPayload string) error {
	var payload ipc.BatchKeybindsPayload
	if err := json.Unmarshal([]byte(jsonPayload), &payload); err != nil {
		return fmt.Errorf("invalid keybinds payload: %w", err)
	}

	var cmds []string

	// Process unbinds first
	for _, u := range payload.Unbinds {
		mods := strings.Join(u.Modifiers, " ")
		cmds = append(cmds, fmt.Sprintf("keyword unbind %s,%s", mods, u.Key))
	}

	// Process binds
	for _, b := range payload.Binds {
		mods := strings.Join(b.Modifiers, " ")
		bindKeyword := "bind"
		if ipc.ModifierSelfGroup(b) != "" {
			// Release binds only fire when no other key was pressed while
			// the modifier was held, matching modifier-alone semantics.
			bindKeyword = "bindr"
		} else if b.Flags != "" {
			bindKeyword = "bind" + b.Flags
		}
		if b.Flags == "m" && b.Argument == "" {
			cmds = append(cmds, fmt.Sprintf("keyword %s %s,%s,%s", bindKeyword, mods, b.Key, b.Dispatcher))
		} else {
			cmds = append(cmds, fmt.Sprintf("keyword %s %s,%s,%s,%s", bindKeyword, mods, b.Key, b.Dispatcher, b.Argument))
		}
	}

	if len(cmds) == 0 {
		return nil
	}

	_, err := h.dispatch("[[BATCH]]" + strings.Join(cmds, ";"))
	return err
}

func (h *Hyprland) RawBatch(command string) error {
	_, err := h.dispatch("[[BATCH]]" + command)
	return err
}

func (h *Hyprland) GetAnimations() (interface{}, error) {
	resp, err := h.dispatch("j/animations")
	if err != nil {
		return nil, err
	}
	var data interface{}
	if err := json.Unmarshal([]byte(resp), &data); err != nil {
		return nil, err
	}
	return data, nil
}

func (h *Hyprland) GetCursorPosition() (int, int, error) {
	resp, err := h.dispatch("j/cursorpos")
	if err != nil {
		return 0, 0, err
	}
	var pos struct {
		X int `json:"x"`
		Y int `json:"y"`
	}
	if err := json.Unmarshal([]byte(resp), &pos); err != nil {
		return 0, 0, err
	}
	return pos.X, pos.Y, nil
}

func (h *Hyprland) BindKey(mods, key, command string) error {
	_, err := h.dispatch(fmt.Sprintf("keyword bind %s,%s,%s", mods, key, command))
	return err
}

func (h *Hyprland) UnbindKey(mods, key string) error {
	_, err := h.dispatch(fmt.Sprintf("keyword unbind %s,%s", mods, key))
	return err
}

func (h *Hyprland) SetConfig(key string, value interface{}) error {
	mapping := map[string]string{
		"gaps.inner":            "general:gaps_in",
		"gaps.outer":            "general:gaps_out",
		"border.width":          "general:border_size",
		"border.active_color":   "general:col.active_border",
		"border.inactive_color": "general:col.inactive_border",
		"opacity.active":        "decoration:active_opacity",
		"opacity.inactive":      "decoration:inactive_opacity",
		"blur.enabled":          "decoration:blur:enabled",
		"blur.size":             "decoration:blur:size",
		"blur.passes":           "decoration:blur:passes",
	}

	hyprKey, ok := mapping[key]
	if !ok {
		hyprKey = key
	}

	_, err := h.dispatch(fmt.Sprintf("keyword %s %v", hyprKey, value))
	return err
}

func (h *Hyprland) ReloadConfig() error {
	_, err := h.dispatch("reload")
	return err
}

func (h *Hyprland) Execute(command string) error {
	_, err := h.dispatchVersioned(
		fmt.Sprintf("exec %s", command),
		fmt.Sprintf("hl.dsp.exec_cmd(%q)", command),
	)
	return err
}

func (h *Hyprland) Exit() error {
	_, err := h.dispatchVersioned("exit", "hl.dsp.exit()")
	return err
}
