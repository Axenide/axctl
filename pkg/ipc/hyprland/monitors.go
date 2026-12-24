package hyprland

import (
	"encoding/json"
	"fmt"
	"os/exec"
	"strings"

	"axctl/pkg/ipc"
)

func (h *Hyprland) ListMonitors() ([]ipc.Monitor, error) {
	resp, err := h.dispatch("j/monitors")
	if err != nil {
		return nil, err
	}

	var monitors []struct {
		ID              int     `json:"id"`
		Name            string  `json:"name"`
		Width           int     `json:"width"`
		Height          int     `json:"height"`
		RefreshRate     float64 `json:"refreshRate"`
		Focused         bool    `json:"focused"`
		Scale           float64 `json:"scale"`
		X               int     `json:"x"`
		Y               int     `json:"y"`
		Transform       int     `json:"transform"`
		ActiveWorkspace struct {
			ID      int    `json:"id"`
			Address string `json:"address"`
			Name    string `json:"name"`
		} `json:"activeWorkspace"`
		SpecialWorkspace struct {
			ID      int    `json:"id"`
			Address string `json:"address"`
			Name    string `json:"name"`
		} `json:"specialWorkspace"`
	}

	if err := json.Unmarshal([]byte(resp), &monitors); err != nil {
		return nil, err
	}

	res := make([]ipc.Monitor, len(monitors))
	for i, m := range monitors {
		// The special workspace overlays the regular one (activeWorkspace
		// keeps pointing at the workspace underneath), so the workspace the
		// user actually sees is the special one while it is open. Since
		// 0.57 the special workspace carries no numeric id, so the open
		// check relies on the name/address instead.
		activeID := h.workspaceIdentity(m.ActiveWorkspace.Address, m.ActiveWorkspace.ID)
		visibleID := activeID
		if specialWorkspaceOpen(m.SpecialWorkspace.Name, m.SpecialWorkspace.Address, m.SpecialWorkspace.ID) {
			visibleID = h.workspaceIdentity(m.SpecialWorkspace.Address, m.SpecialWorkspace.ID)
		}
		res[i] = ipc.Monitor{
			ID:                fmt.Sprintf("%d", m.ID),
			Name:              m.Name,
			Description:       "",
			Width:             m.Width,
			Height:            m.Height,
			RefreshRate:       m.RefreshRate,
			Scale:             m.Scale,
			X:                 m.X,
			Y:                 m.Y,
			ActiveWorkspaceID: activeID,
			IsFocused:         m.Focused,
			Metadata: map[string]interface{}{
				"active_workspace":  activeID,
				"visible_workspace": visibleID,
				"x":                 m.X,
				"y":                 m.Y,
				"transform":         m.Transform,
			},
		}
		// Hyprland reports width/height in physical pixels and x/y in
		// logical pixels.
		res[i].LogicalWidth, res[i].LogicalHeight = ipc.LogicalSizeFromPhysical(m.Width, m.Height, m.Scale)
	}
	return res, nil
}

func (h *Hyprland) FocusMonitor(id string) error {
	_, err := h.dispatchVersioned(
		fmt.Sprintf("focusmonitor %s", id),
		fmt.Sprintf("hl.dsp.focus({ monitor = %q })", id),
	)
	return err
}

func (h *Hyprland) MoveToMonitor(windowID, monitorID string) error {
	target := hyprTarget(windowID)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movewindowmon %s,%s", monitorID, target),
		fmt.Sprintf("hl.dsp.window.move({ monitor = %q%s })", monitorID, luaTargetField(windowID)),
	)
	return err
}

func (h *Hyprland) SetDpms(monitorID string, on bool) error {
	state := "off"
	if on {
		state = "on"
	}
	if monitorID != "" {
		_, err := h.dispatchVersioned(
			fmt.Sprintf("dpms %s %s", state, monitorID),
			fmt.Sprintf("hl.dsp.dpms({ action = %q, monitor = %q })", state, monitorID),
		)
		return err
	}
	_, err := h.dispatchVersioned(
		fmt.Sprintf("dpms %s", state),
		fmt.Sprintf("hl.dsp.dpms({ action = %q })", state),
	)
	return err
}

func (h *Hyprland) SetLayout(name string) error {
	_, err := h.dispatch(fmt.Sprintf("eval hl.config({ general = { layout = %q } })", name))
	return err
}

func (h *Hyprland) ListLayouts() ([]ipc.Layout, error) {
	items, source, err := h.fetchLayouts()
	if err != nil {
		return nil, err
	}
	current, _ := h.fetchActiveLayout()
	for i := range items {
		if items[i].Name == current {
			items[i].Current = true
		}
		items[i].Source = source
	}
	return items, nil
}

func (h *Hyprland) fetchLayouts() ([]ipc.Layout, ipc.LayoutSource, error) {
	if resp, err := h.dispatch("j/layouts"); err == nil {
		trimmed := strings.TrimSpace(resp)
		if strings.HasPrefix(trimmed, "[") {
			var names []string
			if err := json.Unmarshal([]byte(trimmed), &names); err == nil {
				return namesToLayouts(names), ipc.LayoutSourceDynamic, nil
			}
		}
	}
	if resp, err := h.dispatch("layouts"); err == nil && strings.TrimSpace(resp) != "" && !strings.HasPrefix(strings.TrimSpace(resp), "unknown") {
		return parseHyprctlLayoutsList(resp), ipc.LayoutSourceDynamic, nil
	}
	if names, err := hyprctlSubprocessLayouts(); err == nil && len(names) > 0 {
		return namesToLayouts(names), ipc.LayoutSourceDynamic, nil
	}
	return namesToLayouts(hyprlandBuiltInLayouts), ipc.LayoutSourceStatic, nil
}

func hyprctlSubprocessLayouts() ([]string, error) {
	for _, arg := range []string{"-j", "layouts"} {
		out, err := exec.Command("hyprctl", arg).Output()
		if err != nil {
			continue
		}
		text := strings.TrimSpace(string(out))
		if text == "" || strings.HasPrefix(text, "unknown") {
			continue
		}
		if strings.HasPrefix(text, "[") {
			var names []string
			if jerr := json.Unmarshal(out, &names); jerr == nil {
				return names, nil
			}
		}
		return parseHyprctlLayoutsText(text), nil
	}
	return nil, fmt.Errorf("hyprctl unavailable")
}

func parseHyprctlLayoutsText(text string) []string {
	seen := map[string]struct{}{}
	var out []string
	for _, line := range strings.Split(text, "\n") {
		name := strings.TrimSpace(line)
		if name == "" {
			continue
		}
		if idx := strings.Index(name, " "); idx > 0 {
			name = name[:idx]
		}
		if _, ok := seen[name]; ok {
			continue
		}
		seen[name] = struct{}{}
		out = append(out, name)
	}
	return out
}

var hyprlandBuiltInLayouts = []string{"dwindle", "master", "scrolling", "monocle"}

func (h *Hyprland) fetchActiveLayout() (string, error) {
	resp, err := h.dispatch("j/getoption general:layout")
	if err != nil {
		return "", err
	}
	var payload struct {
		Str string `json:"str"`
	}
	if err := json.Unmarshal([]byte(resp), &payload); err == nil {
		return payload.Str, nil
	}
	var anyVal interface{}
	if err := json.Unmarshal([]byte(resp), &anyVal); err == nil {
		if m, ok := anyVal.(map[string]interface{}); ok {
			if v, ok := m["str"].(string); ok {
				return v, nil
			}
		}
	}
	return "", nil
}

func namesToLayouts(names []string) []ipc.Layout {
	out := make([]ipc.Layout, 0, len(names))
	for _, n := range names {
		n = strings.TrimSpace(n)
		if n == "" {
			continue
		}
		out = append(out, ipc.Layout{Name: n})
	}
	return out
}

func parseHyprctlLayoutsList(resp string) []ipc.Layout {
	seen := map[string]struct{}{}
	var out []ipc.Layout
	for _, line := range strings.Split(resp, "\n") {
		name := strings.TrimSpace(line)
		if name == "" {
			continue
		}
		if idx := strings.Index(name, " "); idx > 0 {
			name = name[:idx]
		}
		if _, ok := seen[name]; ok {
			continue
		}
		seen[name] = struct{}{}
		out = append(out, ipc.Layout{Name: name})
	}
	return out
}

func (h *Hyprland) MoveWindowPixel(id string, x, y int) error {
	target := hyprTarget(id)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movewindowpixel exact %d %d,%s", x, y, target),
		fmt.Sprintf("hl.dsp.window.move({ x = %d, y = %d%s })", x, y, luaTargetField(id)),
	)
	return err
}

func (h *Hyprland) MoveToWorkspaceSilent(windowID, workspaceID string) error {
	target := hyprTarget(windowID)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movetoworkspacesilent %s,%s", workspaceID, target),
		fmt.Sprintf("hl.dsp.window.move({ workspace = %q, follow = false%s })", workspaceID, luaTargetField(windowID)),
	)
	return err
}

func (h *Hyprland) ToggleSpecialWorkspace(name string) error {
	if name == "" {
		_, err := h.dispatchVersioned("togglespecialworkspace", "hl.dsp.workspace.toggle_special()")
		return err
	}
	_, err := h.dispatchVersioned(
		fmt.Sprintf("togglespecialworkspace %s", name),
		fmt.Sprintf("hl.dsp.workspace.toggle_special(%q)", name),
	)
	return err
}

func (h *Hyprland) ToggleOverview() error {
	return ipc.ErrNotSupported
}
