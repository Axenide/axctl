package hyprland

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/ipc"
)

func (h *Hyprland) ListWindows() ([]ipc.Window, error) {
	resp, err := h.dispatch("j/clients")
	if err != nil {
		return nil, err
	}

	if resp == "" || resp == "[]" {
		return []ipc.Window{}, nil
	}

	var clients []struct {
		Address          string `json:"address"`
		Title            string `json:"title"`
		Class            string `json:"class"`
		Floating         bool   `json:"floating"`
		Fullscreen       int    `json:"fullscreen"`
		FullscreenClient int    `json:"fullscreenClient"`
		Pinned           bool   `json:"pinned"`
		Monitor          int    `json:"monitor"`
		At               []int  `json:"at"`
		Size             []int  `json:"size"`
		Workspace        struct {
			ID      int    `json:"id"`
			Address string `json:"address"`
		} `json:"workspace"`
	}

	if err := json.Unmarshal([]byte(resp), &clients); err != nil {
		fmt.Printf("[Hyprland] Unmarshal error: %v | Raw: %s\n", err, resp)
		return nil, err
	}

	windows := make([]ipc.Window, len(clients))
	for i, c := range clients {
		windows[i] = ipc.Window{
			ID:          c.Address,
			Title:       c.Title,
			AppID:       c.Class,
			WorkspaceID: h.workspaceIdentity(c.Workspace.Address, c.Workspace.ID),
			MonitorID:   fmt.Sprintf("%d", c.Monitor),
			IsFocused:   false, // Will be updated if active
			IsFloating:  c.Floating,
			// Only true fullscreen counts as fullscreen: the internal
			// `fullscreen` field is 2 for both real and fake fullscreen
			// ("fullscreen without fullscreen flag"), while `fullscreenClient`
			// is 2 only when the client was actually told. Maximize (1) and
			// fake fullscreen (internal 2 / client 0) must not read as
			// fullscreen — shells use this flag to hide the UI.
			IsFullscreen: c.Fullscreen == 2 && c.FullscreenClient == 2,
			IsHidden:     false,
			X:            c.At[0],
			Y:            c.At[1],
			Width:        c.Size[0],
			Height:       c.Size[1],
			Metadata: map[string]interface{}{
				"monitor_id": fmt.Sprintf("%d", c.Monitor),
				"pinned":     c.Pinned,
				"x":          c.At[0],
				"y":          c.At[1],
				"width":      c.Size[0],
				"height":     c.Size[1],
			},
		}
	}
	return windows, nil
}

func (h *Hyprland) ActiveWindow() (string, error) {
	resp, err := h.dispatch("j/activewindow")
	if err != nil {
		return "", err
	}
	var active struct {
		Address string `json:"address"`
	}
	if err := json.Unmarshal([]byte(resp), &active); err != nil {
		return "", err
	}
	return active.Address, nil
}

func (h *Hyprland) FocusWindow(id string) error {
	_, err := h.dispatchVersioned(
		fmt.Sprintf("focuswindow %s", hyprTarget(id)),
		fmt.Sprintf("hl.dsp.focus({ window = %q })", hyprTarget(id)),
	)
	return err
}

func (h *Hyprland) FocusDir(direction string) error {
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movefocus %s", direction),
		fmt.Sprintf("hl.dsp.focus({ direction = %q })", luaDirection(direction)),
	)
	return err
}

func (h *Hyprland) CloseWindow(id string) error {
	target := hyprTarget(id)
	lua := "hl.dsp.window.close()"
	if target != "" {
		lua = fmt.Sprintf("hl.dsp.window.close({ window = %q })", target)
	}
	_, err := h.dispatchVersioned(fmt.Sprintf("closewindow %s", target), lua)
	return err
}

func (h *Hyprland) MoveWindow(id string, direction string) error {
	arg := direction
	if id != "" {
		arg = direction + "," + hyprTarget(id)
	}
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movewindow %s", arg),
		fmt.Sprintf("hl.dsp.window.move({ direction = %q%s })", luaDirection(direction), luaTargetField(id)),
	)
	return err
}

func (h *Hyprland) ResizeWindow(id string, width, height int) error {
	target := hyprTarget(id)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("resizewindowpixel exact %d %d,%s", width, height, target),
		fmt.Sprintf("hl.dsp.window.resize({ x = %d, y = %d%s })", width, height, luaTargetField(id)),
	)
	return err
}

func (h *Hyprland) ToggleFloating(id string) error {
	target := hyprTarget(id)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("togglefloating %s", target),
		fmt.Sprintf("hl.dsp.window.float({ action = \"toggle\"%s })", luaTargetField(id)),
	)
	return err
}

func (h *Hyprland) SetFullscreen(id string, state bool) error {
	windows, err := h.ListWindows()
	if err != nil {
		return err
	}

	targetID := id
	if targetID == "" {
		targetID, _ = h.ActiveWindow()
	}

	isFs := false
	for _, w := range windows {
		if w.ID == targetID {
			isFs = w.IsFullscreen
			break
		}
	}

	if isFs != state {
		_, err := h.dispatchVersioned(
			"fullscreen 0",
			"hl.dsp.window.fullscreen({ mode = \"fullscreen\", action = \"toggle\" })",
		)
		return err
	}
	return nil
}

func (h *Hyprland) SetMaximized(id string, state bool) error {
	val := "0"
	if state {
		val = "1"
	}
	action := "unset"
	if state {
		action = "set"
	}
	_, err := h.dispatchVersioned(
		fmt.Sprintf("fullscreen %s", val),
		fmt.Sprintf("hl.dsp.window.fullscreen({ mode = \"maximized\", action = %q })", action),
	)
	return err
}

// SetFakeFullscreen toggles Hyprland's "client believes fullscreen" mode via
// fullscreen_state: internal 0 (the window keeps its layout-defined size)
// with client 2 (the application is told it is fullscreen). There is no
// legacy dispatcher with these semantics — legacy `fullscreen 2` is the
// opposite (internal fullscreen, client unaware) — so this requires Lua
// dispatchers (Hyprland >= 0.55).
func (h *Hyprland) SetFakeFullscreen(id string, state bool) error {
	if !h.supportsLuaDispatchers() {
		return ipc.ErrNotSupported
	}
	_, err := h.dispatch(fmt.Sprintf("dispatch hl.dsp.window.fullscreen_state({ internal = 0, client = 2, action = %q%s })", "toggle", luaTargetField(id)))
	return err
}

func (h *Hyprland) PinWindow(id string, state bool) error {
	target := hyprTarget(id)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("pin %s", target),
		fmt.Sprintf("hl.dsp.window.pin({ action = \"toggle\"%s })", luaTargetField(id)),
	)
	return err
}

func (h *Hyprland) ToggleGroup(id string) error {
	_, err := h.dispatchVersioned("togglegroup", "hl.dsp.group.toggle()")
	return err
}

func (h *Hyprland) GroupNav(direction string) error {
	dir := "f"
	if direction == "l" || direction == "u" || direction == "b" {
		dir = "b"
	}
	luaDir := "next"
	if dir == "b" {
		luaDir = "prev"
	}
	_, err := h.dispatchVersioned(
		fmt.Sprintf("changegroupactive %s", dir),
		fmt.Sprintf("hl.dsp.group.%s()", luaDir),
	)
	return err
}

func (h *Hyprland) SetLayoutProperty(id string, key, value string) error {
	return ipc.ErrNotSupported
}
