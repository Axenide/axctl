package niri

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/ipc"
)

func (n *Niri) ListMonitors() ([]ipc.Monitor, error) {
	raw, err := n.requestRaw("Outputs")
	if err != nil {
		return nil, err
	}
	variant, err := unwrapVariant(raw, "Outputs")
	if err != nil {
		return nil, err
	}
	var outputs map[string]niriOutput
	if err := json.Unmarshal(variant, &outputs); err != nil {
		return nil, err
	}

	// Outputs carry no focused flag; the focused workspace knows its output.
	// Derive the focused output and each output's active workspace from a
	// single workspaces query. Failures degrade gracefully to unfocused.
	focusedOutput := ""
	activeWorkspaceByOutput := make(map[string]string)
	if wsRaw, wsErr := n.requestRaw("Workspaces"); wsErr == nil {
		if wsVariant, wsErr := unwrapVariant(wsRaw, "Workspaces"); wsErr == nil {
			var niriWorkspaces []niriWorkspace
			if json.Unmarshal(wsVariant, &niriWorkspaces) == nil {
				for _, w := range niriWorkspaces {
					output := ""
					if w.Output != nil {
						output = *w.Output
					}
					if w.IsFocused && focusedOutput == "" {
						focusedOutput = output
					}
					if w.IsActive && output != "" {
						if _, exists := activeWorkspaceByOutput[output]; !exists {
							activeWorkspaceByOutput[output] = fmt.Sprintf("%d", w.ID)
						}
					}
				}
			}
		}
	}

	res := make([]ipc.Monitor, 0, len(outputs))
	for name, o := range outputs {
		m := ipc.Monitor{
			ID:          name,
			Name:        name,
			Description: fmt.Sprintf("%s %s", o.Make, o.Model),
			IsFocused:   name == focusedOutput,
			Metadata:    make(map[string]interface{}),
		}
		if id, ok := activeWorkspaceByOutput[name]; ok {
			m.ActiveWorkspaceID = id
			m.Metadata["active_workspace"] = id
		}
		m.Metadata["make"] = o.Make
		m.Metadata["model"] = o.Model
		m.Metadata["serial"] = o.Serial
		m.Metadata["is_custom_mode"] = o.IsCustomMode
		m.Metadata["vrr_supported"] = o.VRRSupported
		m.Metadata["vrr_enabled"] = o.VRREnabled
		m.Metadata["max_bpc"] = o.MaxBPC
		if o.PhysicalSize != nil {
			m.Metadata["physical_size"] = map[string]interface{}{
				"width":  o.PhysicalSize[0],
				"height": o.PhysicalSize[1],
			}
		}
		if o.Logical != nil {
			m.Width = int(o.Logical.Width)
			m.Height = int(o.Logical.Height)
			m.LogicalWidth = m.Width
			m.LogicalHeight = m.Height
			m.Scale = o.Logical.Scale
			m.X = int(o.Logical.X)
			m.Y = int(o.Logical.Y)
			m.Metadata["x"] = o.Logical.X
			m.Metadata["y"] = o.Logical.Y
			m.Metadata["transform"] = niriTransformToInt(o.Logical.Transform)
		}
		if o.CurrentMode != nil && int(*o.CurrentMode) < len(o.Modes) {
			mode := o.Modes[*o.CurrentMode]
			m.RefreshRate = float64(mode.RefreshRate) / 1000.0
			if m.Width == 0 {
				m.Width = int(mode.Width)
			}
			if m.Height == 0 {
				m.Height = int(mode.Height)
			}
			// Mode dimensions are physical; without a Logical payload the
			// best we can do is derive from scale (0 → identity).
			if m.LogicalWidth == 0 {
				m.LogicalWidth, m.LogicalHeight = ipc.LogicalSizeFromPhysical(m.Width, m.Height, m.Scale)
			}
		}
		res = append(res, m)
	}
	return res, nil
}

func niriTransformToInt(t string) int {
	switch t {
	case "Normal":
		return 0
	case "90":
		return 1
	case "180":
		return 2
	case "270":
		return 3
	case "Flipped":
		return 4
	case "Flipped90":
		return 5
	case "Flipped180":
		return 6
	case "Flipped270":
		return 7
	default:
		return 0
	}
}

func (n *Niri) FocusMonitor(id string) error {
	return n.requestAction(map[string]interface{}{"FocusMonitor": map[string]interface{}{"output": id}})
}

func (n *Niri) MoveToMonitor(windowID, monitorID string) error {
	args := map[string]interface{}{"output": monitorID}
	if windowID != "" {
		idArg, err := n.windowIDField(windowID)
		if err != nil {
			return err
		}
		args["id"] = idArg["id"]
	}
	return n.requestAction(map[string]interface{}{"MoveWindowToMonitor": args})
}

func (n *Niri) MoveWindowPixel(id string, x, y int) error {
	args := map[string]interface{}{
		"x": map[string]interface{}{"SetFixed": float64(x)},
		"y": map[string]interface{}{"SetFixed": float64(y)},
	}
	if id != "" {
		idArg, err := n.windowIDField(id)
		if err != nil {
			return err
		}
		args["id"] = idArg["id"]
	}
	return n.requestAction(map[string]interface{}{"MoveFloatingWindow": args})
}

func (n *Niri) ToggleSpecialWorkspace(name string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) ToggleOverview() error {
	return n.requestAction(map[string]interface{}{"ToggleOverview": map[string]interface{}{}})
}
