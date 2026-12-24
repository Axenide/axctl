package niri

import (
	"encoding/json"
	"fmt"
	"time"

	"axctl/pkg/ipc"
)

func (n *Niri) ListWindows() ([]ipc.Window, error) {
	windows := make([]ipc.Window, 0)
	niriWindows, err := n.rawWindows()
	if err != nil {
		return nil, err
	}
	n.rememberWindowSizes(niriWindows)

	wsOutputMap := make(map[string]string)
	if workspaces, werr := n.rawWorkspaces(); werr == nil {
		for _, ws := range workspaces {
			if ws.Output != nil {
				wsOutputMap[fmt.Sprintf("%d", ws.ID)] = *ws.Output
			}
		}
		n.fsMu.Lock()
		n.wsOutputs = wsOutputMap
		n.wsOutputsAt = time.Now()
		n.fsMu.Unlock()
	}
	sizes := n.outputLogicalSizes()

	for _, w := range niriWindows {
		title := ""
		if w.Title != nil {
			title = *w.Title
		}
		appID := ""
		if w.AppID != nil {
			appID = *w.AppID
		}
		wsID := ""
		if w.WorkspaceID != nil {
			wsID = fmt.Sprintf("%d", *w.WorkspaceID)
		}
		monitorID := ""
		if wsID != "" {
			monitorID = wsOutputMap[wsID]
		}

		metadata := map[string]interface{}{
			"monitor_id": monitorID,
			"is_urgent":  w.IsUrgent,
			"pid":        w.PID,
		}
		// niri reports window size via layout.window_size [w, h] in logical
		// pixels. There is no absolute position, so x/y stay unset.
		if w.Layout != nil && w.Layout.WindowSize != nil {
			metadata["width"] = w.Layout.WindowSize[0]
			metadata["height"] = w.Layout.WindowSize[1]
		}

		pid := 0
		if w.PID != nil {
			pid = int(*w.PID)
		}
		winW, winH := 0, 0
		if w.Layout != nil && w.Layout.WindowSize != nil {
			winW, winH = w.Layout.WindowSize[0], w.Layout.WindowSize[1]
		}
		windows = append(windows, ipc.Window{
			ID:           fmt.Sprintf("%d", w.ID),
			Title:        title,
			AppID:        appID,
			WorkspaceID:  wsID,
			MonitorID:    monitorID,
			PID:          pid,
			IsUrgent:     w.IsUrgent,
			Width:        winW,
			Height:       winH,
			IsFocused:    w.IsFocused,
			IsFloating:   w.IsFloating,
			IsFullscreen: niriWindowIsFullscreen(w, wsOutputMap, sizes),
			IsHidden:     false,
			Metadata:     metadata,
		})
	}
	return windows, nil
}

func (n *Niri) ActiveWindow() (string, error) {
	raw, err := n.requestRaw("FocusedWindow")
	if err != nil {
		return "", err
	}
	variant, err := unwrapVariant(raw, "FocusedWindow")
	if err != nil {
		return "", err
	}
	if len(variant) == 0 || string(variant) == "null" {
		return "", nil
	}
	var window struct {
		ID uint64 `json:"id"`
	}
	if err := json.Unmarshal(variant, &window); err != nil {
		return "", err
	}
	if window.ID == 0 {
		return "", nil
	}
	return fmt.Sprintf("%d", window.ID), nil
}

func (n *Niri) FocusWindow(id string) error {
	v, err := parseUint64ID(id)
	if err != nil {
		return err
	}
	return n.requestAction(map[string]interface{}{"FocusWindow": map[string]interface{}{"id": v}})
}

func (n *Niri) FocusDir(direction string) error {
	action, err := niriFocusDirection(direction)
	if err != nil {
		return err
	}
	return n.requestAction(action)
}

func niriFocusDirection(direction string) (string, error) {
	switch direction {
	case "l":
		return "FocusColumnLeft", nil
	case "r":
		return "FocusColumnRight", nil
	case "u":
		return "FocusWindowUp", nil
	case "d":
		return "FocusWindowDown", nil
	default:
		return "", fmt.Errorf("invalid direction %q", direction)
	}
}

func (n *Niri) CloseWindow(id string) error {
	args := map[string]interface{}{}
	idArg, err := n.windowIDField(id)
	if err != nil {
		return err
	}
	if idArg != nil {
		args["id"] = idArg["id"]
	}
	return n.requestAction(map[string]interface{}{"CloseWindow": args})
}

func (n *Niri) MoveWindow(id string, direction string) error {
	action, err := niriMoveDirection(direction)
	if err != nil {
		return err
	}
	if id != "" {
		if err := n.FocusWindow(id); err != nil {
			return err
		}
	}
	return n.requestAction(action)
}

func niriMoveDirection(direction string) (string, error) {
	switch direction {
	case "l":
		return "MoveColumnLeft", nil
	case "r":
		return "MoveColumnRight", nil
	case "u":
		return "MoveWindowUp", nil
	case "d":
		return "MoveWindowDown", nil
	default:
		return "", fmt.Errorf("invalid direction %q", direction)
	}
}

func (n *Niri) ResizeWindow(id string, width, height int) error {
	idArg, err := n.windowIDField(id)
	if err != nil {
		return err
	}

	widthAction := map[string]interface{}{
		"change": map[string]interface{}{"SetFixed": width},
	}
	if idArg != nil {
		widthAction["id"] = idArg["id"]
	}
	if err := n.requestAction(map[string]interface{}{"SetWindowWidth": widthAction}); err != nil {
		return err
	}

	heightAction := map[string]interface{}{
		"change": map[string]interface{}{"SetFixed": height},
	}
	if idArg != nil {
		heightAction["id"] = idArg["id"]
	}
	return n.requestAction(map[string]interface{}{"SetWindowHeight": heightAction})
}

func (n *Niri) ToggleFloating(id string) error {
	args := map[string]interface{}{}
	idArg, err := n.windowIDField(id)
	if err != nil {
		return err
	}
	if idArg != nil {
		args["id"] = idArg["id"]
	}
	return n.requestAction(map[string]interface{}{"ToggleWindowFloating": args})
}

// SetFullscreen applies the requested fullscreen state. niri's IPC only
// exposes FullscreenWindow as a toggle, so the current state is inferred by
// comparing the window size with the logical size of its output: a
// fullscreen tile always covers the entire output.
func (n *Niri) PinWindow(id string, state bool) error {
	return ipc.ErrNotSupported
}

func (n *Niri) ToggleGroup(id string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) GroupNav(direction string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) SetLayoutProperty(id string, key, value string) error {
	return ipc.ErrNotSupported
}

func (n *Niri) rawWorkspaces() ([]niriWorkspace, error) {
	raw, err := n.requestRaw("Workspaces")
	if err != nil {
		return nil, err
	}
	variant, err := unwrapVariant(raw, "Workspaces")
	if err != nil {
		return nil, err
	}
	var workspaces []niriWorkspace
	if err := json.Unmarshal(variant, &workspaces); err != nil {
		return nil, err
	}
	return workspaces, nil
}
