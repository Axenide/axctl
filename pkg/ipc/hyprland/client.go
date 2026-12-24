package hyprland

import (
	"bufio"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
	"time"

	"axctl/pkg/ipc"
)

type Hyprland struct {
	signature         string
	mu                sync.Mutex
	versionMu         sync.Mutex
	versionKnown      bool
	useLuaDispatch    bool
	addressWorkspaces bool
}

func (h *Hyprland) BackendName() string { return "hyprland" }

func (h *Hyprland) ConfigGenerators() (ipc.ConfigGenerator, ipc.LuaConfigGenerator) {
	return NewGenerator(), NewLuaGenerator()
}

var _ ipc.BackendDescriptor = (*Hyprland)(nil)

func New() (*Hyprland, error) {
	sig := os.Getenv("HYPRLAND_INSTANCE_SIGNATURE")
	if sig == "" {
		return nil, fmt.Errorf("HYPRLAND_INSTANCE_SIGNATURE not set")
	}
	return &Hyprland{signature: sig}, nil
}

func (h *Hyprland) getSocketPath(socketName string) string {
	runtimeDir := os.Getenv("XDG_RUNTIME_DIR")
	return fmt.Sprintf("%s/hypr/%s/%s", runtimeDir, h.signature, socketName)
}

func (h *Hyprland) dispatch(cmd string) (string, error) {
	h.mu.Lock()
	defer h.mu.Unlock()

	conn, err := net.Dial("unix", h.getSocketPath(".socket.sock"))
	if err != nil {
		return "", err
	}
	defer conn.Close()

	if _, err := conn.Write([]byte(cmd)); err != nil {
		return "", err
	}

	response, err := io.ReadAll(conn)
	if err != nil {
		return "", err
	}
	resp := string(response)
	trimmed := strings.TrimSpace(resp)
	if strings.HasPrefix(trimmed, "error:") || trimmed == "unknown request" {
		return resp, fmt.Errorf("hyprland rejected request: %s", trimmed)
	}
	return resp, nil
}

func (h *Hyprland) versionInfo() (luaDispatch bool, addressWorkspaces bool) {
	h.versionMu.Lock()
	if h.versionKnown {
		lua, addr := h.useLuaDispatch, h.addressWorkspaces
		h.versionMu.Unlock()
		return lua, addr
	}
	h.versionMu.Unlock()

	resp, err := h.dispatch("j/version")
	if err != nil {
		return false, false
	}

	version, err := parseHyprlandVersion(resp)
	if err != nil {
		return false, false
	}

	luaDispatch = isHyprlandVersionAtLeast(version, 0, 55)
	// Hyprland 0.57 reworked workspace identities: workspaces gained a
	// string address and special workspaces stopped exposing a numeric id.
	addressWorkspaces = isHyprlandVersionAtLeast(version, 0, 57)

	h.versionMu.Lock()
	h.useLuaDispatch = luaDispatch
	h.addressWorkspaces = addressWorkspaces
	h.versionKnown = true
	h.versionMu.Unlock()
	return luaDispatch, addressWorkspaces
}

func (h *Hyprland) supportsLuaDispatchers() bool {
	lua, _ := h.versionInfo()
	return lua
}

func (h *Hyprland) usesAddressWorkspaces() bool {
	_, addr := h.versionInfo()
	return addr
}

// workspaceIdentity returns the canonical workspace identifier. On 0.57+
// the address is the only id every workspace has (specials lost their
// numeric id); older versions keep the numeric id.
func (h *Hyprland) workspaceIdentity(address string, id int) string {
	if h.usesAddressWorkspaces() && address != "" {
		return address
	}
	return fmt.Sprintf("%d", id)
}

// specialWorkspaceOpen reports whether the monitor JSON says a special
// workspace is open. Old Hyprland flagged it with the numeric id (-99);
// 0.57 keeps only the name and address.
func specialWorkspaceOpen(name, address string, id int) bool {
	if name == "" {
		return false
	}
	return address != "" || id != 0
}

func (h *Hyprland) dispatchVersioned(legacy, lua string) (string, error) {
	if h.supportsLuaDispatchers() {
		return h.dispatch("dispatch " + lua)
	}
	return h.dispatch("dispatch " + legacy)
}

func parseHyprlandVersion(resp string) (string, error) {
	trimmed := strings.TrimSpace(resp)
	if strings.HasPrefix(trimmed, "{") {
		var data struct {
			Version string `json:"version"`
			Tag     string `json:"tag"`
		}
		if err := json.Unmarshal([]byte(trimmed), &data); err != nil {
			return "", err
		}
		if data.Version != "" {
			return data.Version, nil
		}
		if data.Tag != "" {
			return data.Tag, nil
		}
		return "", fmt.Errorf("hyprland version response did not include version")
	}

	fields := strings.Fields(trimmed)
	for _, field := range fields {
		field = strings.TrimPrefix(field, "v")
		if _, err := parseVersionNumber(field); err == nil {
			return field, nil
		}
	}
	return "", fmt.Errorf("could not parse hyprland version from %q", trimmed)
}

func isHyprlandVersionAtLeast(version string, major, minor int) bool {
	parsed, err := parseVersionNumber(version)
	if err != nil {
		return false
	}
	if parsed.major != major {
		return parsed.major > major
	}
	return parsed.minor >= minor
}

type versionNumber struct {
	major int
	minor int
}

func parseVersionNumber(version string) (versionNumber, error) {
	clean := strings.TrimPrefix(strings.TrimSpace(version), "v")
	parts := strings.Split(clean, ".")
	if len(parts) < 2 {
		return versionNumber{}, fmt.Errorf("invalid version %q", version)
	}

	major, err := strconv.Atoi(versionDigits(parts[0]))
	if err != nil {
		return versionNumber{}, err
	}
	minor, err := strconv.Atoi(versionDigits(parts[1]))
	if err != nil {
		return versionNumber{}, err
	}
	return versionNumber{major: major, minor: minor}, nil
}

func versionDigits(value string) string {
	for i, r := range value {
		if r < '0' || r > '9' {
			return value[:i]
		}
	}
	return value
}

func hyprTarget(id string) string {
	if id == "" {
		return ""
	}
	return "address:" + id
}

func luaTargetField(id string) string {
	if id == "" {
		return ""
	}
	return fmt.Sprintf(", window = %q", hyprTarget(id))
}

func luaDirection(direction string) string {
	switch direction {
	case "l":
		return "left"
	case "r":
		return "right"
	case "u":
		return "up"
	case "d":
		return "down"
	default:
		return direction
	}
}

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

func (h *Hyprland) ListWorkspaces() ([]ipc.Workspace, error) {
	resp, err := h.dispatch("j/workspaces")
	if err != nil {
		return nil, err
	}

	var workspaces []struct {
		ID      int    `json:"id"`
		Address string `json:"address"`
		Name    string `json:"name"`
		Monitor string `json:"monitor"`
	}

	if err := json.Unmarshal([]byte(resp), &workspaces); err != nil {
		return nil, err
	}

	activeResp, _ := h.dispatch("j/activeworkspace")
	var activeWS struct {
		ID      int    `json:"id"`
		Address string `json:"address"`
	}
	activeID := ""
	if activeResp != "" {
		if err := json.Unmarshal([]byte(activeResp), &activeWS); err == nil {
			activeID = h.workspaceIdentity(activeWS.Address, activeWS.ID)
		}
	}

	res := make([]ipc.Workspace, len(workspaces))
	for i, w := range workspaces {
		id := h.workspaceIdentity(w.Address, w.ID)
		isActive := activeID != "" && id == activeID
		res[i] = ipc.Workspace{
			ID:        id,
			Name:      w.Name,
			MonitorID: w.Monitor,
			IsActive:  isActive,
			IsEmpty:   false, // Not directly available from basic j/workspaces without parsing windows
			Metadata: map[string]interface{}{
				"focused": isActive,
			},
		}
	}
	return res, nil
}

func (h *Hyprland) ActiveWorkspace() (*ipc.Workspace, error) {
	resp, err := h.dispatch("j/activeworkspace")
	if err != nil {
		return nil, err
	}
	var ws struct {
		ID      int    `json:"id"`
		Address string `json:"address"`
		Name    string `json:"name"`
		Monitor string `json:"monitor"`
	}
	if err := json.Unmarshal([]byte(resp), &ws); err != nil {
		return nil, err
	}
	return &ipc.Workspace{
		ID:        h.workspaceIdentity(ws.Address, ws.ID),
		Name:      ws.Name,
		MonitorID: ws.Monitor,
		IsActive:  true,
		IsEmpty:   false,
		Metadata: map[string]interface{}{
			"focused": true,
		},
	}, nil
}

func (h *Hyprland) SwitchWorkspace(id string) error {
	_, err := h.dispatchVersioned(
		fmt.Sprintf("workspace %s", id),
		fmt.Sprintf("hl.dsp.focus({ workspace = %q })", id),
	)
	return err
}

func (h *Hyprland) MoveToWorkspace(windowID, workspaceID string) error {
	target := hyprTarget(windowID)
	_, err := h.dispatchVersioned(
		fmt.Sprintf("movetoworkspace %s,%s", workspaceID, target),
		fmt.Sprintf("hl.dsp.window.move({ workspace = %q%s })", workspaceID, luaTargetField(windowID)),
	)
	return err
}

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
			ID:          fmt.Sprintf("%d", m.ID),
			Name:        m.Name,
			Description: "",
			Width:       m.Width,
			Height:      m.Height,
			RefreshRate: m.RefreshRate,
			Scale:       m.Scale,
			IsFocused:   m.Focused,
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

func (h *Hyprland) Subscribe() (<-chan ipc.Event, error) {
	conn, err := net.Dial("unix", h.getSocketPath(".socket2.sock"))
	if err != nil {
		return nil, err
	}

	ch := make(chan ipc.Event)
	go func() {
		defer conn.Close()
		defer close(ch)
		scanner := bufio.NewScanner(conn)
		for scanner.Scan() {
			line := scanner.Text()
			parts := strings.SplitN(line, ">>", 2)
			if len(parts) < 2 {
				continue
			}

			event := ipc.Event{
				Timestamp: time.Now().Unix(),
				Payload:   make(map[string]interface{}),
			}

			switch parts[0] {
			case "openwindow":
				event.Type = ipc.EventWindowCreated
				data := strings.SplitN(parts[1], ",", 4)
				if len(data) >= 4 {
					event.Window = &ipc.Window{
						ID:          "0x" + data[0],
						WorkspaceID: data[1],
						AppID:       data[2],
						Title:       data[3],
					}
				}
			case "closewindow":
				event.Type = ipc.EventWindowClosed
				event.Payload["address"] = "0x" + parts[1]
			case "activewindow":
				event.Type = ipc.EventWindowFocused
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Payload["class"] = data[0]
					event.Payload["title"] = data[1]
				}
			case "activewindowv2":
				event.Type = ipc.EventWindowFocused
				addr := strings.TrimSpace(parts[1])
				if addr != "" {
					event.Payload["address"] = "0x" + addr
				}
			case "workspace":
				event.Type = ipc.EventWorkspaceChanged
				event.Payload["name"] = parts[1]
			case "movewindow":
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Type = ipc.EventWindowMoved
					event.Payload["address"] = "0x" + data[0]
					event.Payload["workspace"] = data[1]
				}
			case "changefloatingmode", "floating":
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Payload["address"] = "0x" + data[0]
					event.Payload["floating"] = data[1] == "1"
				}
			case "activespecial":
				// Special workspaces are not regular workspace switches
				// (no `workspace` event fires); route them through the
				// workspace event so the daemon refreshes its cache.
				event.Type = ipc.EventWorkspaceChanged
				event.Payload["name"] = parts[1]
			case "fullscreen":
				event.Type = ipc.EventFullscreenChanged
				// Hyprland emits the internal mode (0 = none, 1 = maximize,
				// 2 = fullscreen, including fake fullscreen). Match the
				// window dump mapping: only real fullscreen (2, client 2)
				// reads as fullscreen, and the event cannot check the
				// client mode, so treat 2 as fullscreen and let the cache
				// refresh that follows apply the stricter rule.
				event.Payload["fullscreen"] = parts[1] == "2"
				// The event carries no window address. Resolve the active
				// window so the daemon can patch the cached state at once
				// instead of waiting for the next full refresh.
				if addr, err := h.ActiveWindow(); err == nil && addr != "" {
					event.Payload["address"] = addr
				}
			case "monitoradded":
				event.Type = ipc.EventMonitorChanged
				event.Payload["monitor"] = parts[1]
				event.Payload["action"] = "added"
			case "monitorremoved":
				event.Type = ipc.EventMonitorChanged
				event.Payload["monitor"] = parts[1]
				event.Payload["action"] = "removed"
			case "configreloaded":
				event.Type = ipc.EventConfigReloaded
			case "focusedmon":
				event.Type = ipc.EventFocusedMonitorChanged
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Payload["monitor"] = data[0]
					event.Payload["workspace"] = data[1]
				}
			case "windowtitle":
				event.Type = ipc.EventWindowTitleChanged
				event.Payload["address"] = "0x" + parts[1]
			}

			event.FillTypedFromPayload()
			if event.Type != "" || len(event.Payload) > 0 {
				ch <- event
			}
		}
	}()

	return ch, nil
}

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
	}, nil
}
