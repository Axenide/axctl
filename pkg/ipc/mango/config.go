package mango

import (
	"fmt"
	"math"
	"strconv"
	"strings"

	"axctl/pkg/ipc"
)

func (m *Mango) GetConfig(key string) (interface{}, error) {
	return nil, ipc.ErrNotSupported
}

func (m *Mango) SetConfig(key string, value interface{}) error {
	v := mangoValueString(value)
	switch key {
	case "gaps.inner":
		if err := m.setOption("gap_inner_horizontal", v); err != nil {
			return err
		}
		return m.setOption("gap_inner_vertical", v)
	case "gaps.outer":
		if err := m.setOption("gap_outer_horizontal", v); err != nil {
			return err
		}
		return m.setOption("gap_outer_vertical", v)
	case "border.width":
		return m.setOption("border_px", v)
	case "border.active_color":
		return m.setOption("focus_color", ipc.MangoColor(v))
	case "border.inactive_color":
		return m.setOption("border_color", ipc.MangoColor(v))
	case "border.rounding", "rounding", "border_radius":
		return m.setOption("border_radius", v)
	case "opacity.active":
		return m.setOption("focused_opacity", v)
	case "opacity.inactive":
		return m.setOption("unfocused_opacity", v)
	case "blur.enabled":
		return m.setOption("blur", v)
	case "blur.size":
		return m.setOption("blur_params_radius", v)
	case "blur.passes":
		return m.setOption("blur_params_num_passes", v)
	case "blur.brightness":
		return m.setOption("blur_params_brightness", v)
	case "blur.contrast":
		return m.setOption("blur_params_contrast", v)
	case "blur.saturation":
		return m.setOption("blur_params_saturation", v)
	case "shadows", "shadow.enabled":
		return m.setOption("shadows", v)
	case "shadow.size":
		return m.setOption("shadows_size", v)
	case "shadow.color":
		return m.setOption("shadows_color", ipc.MangoColor(v))
	case "animations.enabled":
		return m.setOption("animations", v)
	default:
		return ipc.ErrNotSupported
	}
}

func mangoValueString(value interface{}) string {
	switch v := value.(type) {
	case bool:
		if v {
			return "1"
		}
		return "0"
	default:
		return fmt.Sprint(value)
	}
}

func (m *Mango) setOption(key, value string) error {
	if key == "" || strings.ContainsAny(key+value, "\r\n") {
		return fmt.Errorf("invalid Mango option")
	}
	return m.dispatch("setoption", []string{key, value}, "")
}

func (m *Mango) BatchConfig(configs map[string]interface{}) error {
	for k, v := range configs {
		if err := m.SetConfig(k, v); err != nil {
			return err
		}
	}
	return nil
}

func (m *Mango) BatchKeybinds(jsonPayload string) error { return ipc.ErrNotSupported }
func (m *Mango) RawBatch(command string) error          { return ipc.ErrNotSupported }

func (m *Mango) ReloadConfig() error {
	return m.LoadConfig("")
}

func (m *Mango) LoadConfig(path string) error {
	if path == "" {
		return m.dispatch("reload_config", nil, "")
	}
	if strings.Contains(path, ",") {
		return fmt.Errorf("Mango config path cannot contain commas")
	}
	return m.dispatch("load_config_file", []string{path}, "")
}

func (m *Mango) GetAnimations() (interface{}, error) { return nil, ipc.ErrNotSupported }

func (m *Mango) GetCursorPosition() (int, int, error) {
	var cur mangoCursorPos
	if err := m.query("get cursorpos", &cur); err != nil {
		return 0, 0, err
	}
	return int(math.Round(cur.X)), int(math.Round(cur.Y)), nil
}

func (m *Mango) BindKey(mods, key, command string) error { return ipc.ErrNotSupported }
func (m *Mango) UnbindKey(mods, key string) error        { return ipc.ErrNotSupported }

func (m *Mango) Execute(command string) error {
	if strings.TrimSpace(command) == "" {
		return fmt.Errorf("command is required")
	}
	return m.dispatch("spawn_shell", []string{command}, "")
}

func (m *Mango) Exit() error {
	return m.dispatch("quit", nil, "")
}

func (m *Mango) SwitchKeyboardLayout(action string) error {
	if strings.EqualFold(action, "next") || action == "" {
		return m.dispatch("switch_keyboard_layout", []string{"0"}, "")
	}
	if strings.EqualFold(action, "prev") || strings.EqualFold(action, "previous") {
		return ipc.ErrNotSupported
	}
	index, err := strconv.Atoi(action)
	if err != nil || index < 1 || index > 100 {
		return fmt.Errorf("invalid keyboard layout action %q", action)
	}
	return m.dispatch("switch_keyboard_layout", []string{strconv.Itoa(index)}, "")
}

func (m *Mango) SetKeyboardLayouts(layouts string, variants string) error {
	if strings.ContainsAny(layouts+variants, "\r\n") {
		return fmt.Errorf("keyboard layouts and variants cannot contain newlines")
	}
	if err := m.setOption("xkb_rules_layout", layouts); err != nil {
		return err
	}
	return m.setOption("xkb_rules_variant", variants)
}
