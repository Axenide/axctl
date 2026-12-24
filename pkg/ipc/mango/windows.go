package mango

import (
	"fmt"
	"math"
	"strconv"
	"strings"

	"axctl/pkg/ipc"
)

func (m *Mango) ListWindows() ([]ipc.Window, error) {
	var response mangoClients
	if err := m.query("get all-clients", &response); err != nil {
		return nil, err
	}
	wins := make([]ipc.Window, 0, len(response.Clients))
	for i := range response.Clients {
		wins = append(wins, windowFromMango(&response.Clients[i]))
	}
	return wins, nil
}

func windowFromMango(c *mangoClient) ipc.Window {
	wsID := ""
	if c.Monitor != "" && len(c.Tags) > 0 {
		wsID = workspaceID(c.Monitor, primaryTag(c.Tags))
	}
	tags := append([]int(nil), c.Tags...)
	return ipc.Window{
		ID:           strconv.FormatUint(c.ID, 10),
		Title:        c.Title,
		AppID:        c.AppID,
		WorkspaceID:  wsID,
		MonitorID:    c.Monitor,
		PID:          c.PID,
		IsUrgent:     c.Urgent.value(),
		X:            c.X,
		Y:            c.Y,
		Width:        c.Width,
		Height:       c.Height,
		IsFocused:    c.Focused.value(),
		IsFloating:   c.Floating.value(),
		IsFullscreen: c.Fullscreen.value(),
		IsHidden:     c.Minimized.value() || c.Scratchpad.value() || c.NamedScratchpad.value(),
		Metadata: map[string]interface{}{
			"monitor":             c.Monitor,
			"monitor_id":          c.Monitor,
			"is_visible":          c.Visible.value(),
			"pid":                 c.PID,
			"foreign_toplevel_id": c.ForeignID,
			"tags":                tags,
			"maximized":           c.Maximized.value(),
			"global":              c.Global.value(),
			"overlay":             c.Overlay.value(),
			"fake_fullscreen":     c.FakeFullscreen.value(),
			"urgent":              c.Urgent.value(),
			"is_group":            c.IsGroup.value(),
			"is_group_focus":      c.GroupFocus.value(),
			"scratchpad":          c.Scratchpad.value(),
			"named_scratchpad":    c.NamedScratchpad.value(),
			"xwayland":            c.XWayland.value(),
			"x":                   c.X,
			"y":                   c.Y,
			"width":               c.Width,
			"height":              c.Height,
			"scroller_proportion": c.ScrollerRatio,
		},
	}
}

func primaryTag(tags []int) int {
	for _, tag := range tags {
		if tag == 0 {
			return 0
		}
	}
	for _, tag := range tags {
		if tag > 0 {
			return tag
		}
	}
	return 0
}

func workspaceID(monitor string, tag int) string {
	return monitor + ":" + strconv.Itoa(tag)
}

func mangoOverviewOpen(activeTags []int) bool {
	for _, tag := range activeTags {
		if tag == 0 {
			return true
		}
	}
	return false
}

func (m *Mango) ActiveWindow() (string, error) {
	var cur mangoClient
	if err := m.query("get focusing-client", &cur); err != nil {
		if strings.Contains(err.Error(), "no focused client") {
			return "", nil
		}
		return "", err
	}
	if cur.ID == 0 {
		return "", nil
	}
	return strconv.FormatUint(cur.ID, 10), nil
}

func (m *Mango) FocusWindow(id string) error {
	return m.dispatch("focusid", nil, id)
}

func (m *Mango) FocusDir(direction string) error {
	dir, err := mangoDirection(direction)
	if err != nil {
		return err
	}
	return m.dispatch("focusdir", []string{dir}, "")
}

func (m *Mango) CloseWindow(id string) error {
	return m.dispatch("killclient", nil, id)
}

func (m *Mango) MoveWindow(id string, direction string) error {
	dir, err := mangoDirection(direction)
	if err != nil {
		return err
	}
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	function := "move_client"
	if c.Floating.value() {
		function = "smartmovewin"
	}
	return m.dispatch(function, []string{dir}, id)
}

func (m *Mango) ResizeWindow(id string, width, height int) error {
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	if width < 0 || height < 0 {
		return fmt.Errorf("window dimensions must not be negative")
	}
	if !c.Floating.value() {
		width -= c.Width
		height -= c.Height
	}
	return m.dispatch("resizewin", []string{strconv.Itoa(width), strconv.Itoa(height)}, id)
}

func (m *Mango) ToggleFloating(id string) error {
	return m.dispatch("togglefloating", nil, id)
}

func (m *Mango) SetFullscreen(id string, state bool) error {
	if _, err := parseClientID(id); err != nil {
		return err
	}
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	current := c.Fullscreen.value()
	if current == state {
		return nil
	}
	return m.dispatch("togglefullscreen", nil, id)
}

func (m *Mango) SetMaximized(id string, state bool) error {
	if _, err := parseClientID(id); err != nil {
		return err
	}
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	current := c.Maximized.value()
	if current == state {
		return nil
	}
	return m.dispatch("togglemaximizescreen", nil, id)
}

func (m *Mango) SetFakeFullscreen(id string, state bool) error {
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	if c.FakeFullscreen.value() == state {
		return nil
	}
	return m.dispatch("togglefakefullscreen", nil, id)
}

func (m *Mango) PinWindow(id string, state bool) error {
	if _, err := parseClientID(id); err != nil {
		return err
	}
	c, err := m.queryClientState(id)
	if err != nil {
		return err
	}
	current := c.Global.value()
	if current == state {
		return nil
	}
	return m.dispatch("toggleglobal", nil, id)
}

func (m *Mango) ToggleGroup(id string) error { return ipc.ErrNotSupported }

func (m *Mango) GroupNav(direction string) error {
	dir := ""
	switch direction {
	case "", "f", "r", "next", "forward":
		dir = "next"
	case "l", "u", "b", "prev", "backward":
		dir = "prev"
	default:
		return fmt.Errorf("invalid group direction %q", direction)
	}
	return m.dispatch("groupfocus", []string{dir}, "")
}

func (m *Mango) SetLayoutProperty(id string, key, value string) error {
	if key != "proportion" && key != "scroller_proportion" {
		return ipc.ErrNotSupported
	}
	layouts, err := m.ListLayouts()
	if err != nil {
		return err
	}
	currentLayout := ""
	for _, layout := range layouts {
		if layout.Current {
			currentLayout = layout.Name
			break
		}
	}
	if currentLayout != "scroller" && currentLayout != "vertical_scroller" {
		return ipc.ErrNotSupported
	}
	clientID := id
	if clientID == "" {
		clientID, err = m.ActiveWindow()
		if err != nil {
			return err
		}
		if clientID == "" {
			return fmt.Errorf("no active window for scroller proportion")
		}
	}
	client, err := m.queryClientState(clientID)
	if err != nil {
		return err
	}
	monitor, err := m.selectedMonitor()
	if err != nil {
		return err
	}
	if client.Monitor != monitor {
		return ipc.ErrNotSupported
	}
	value = strings.TrimSpace(value)
	proportion, err := strconv.ParseFloat(value, 64)
	if err != nil {
		return fmt.Errorf("invalid scroller proportion %q: %w", value, err)
	}
	if math.IsNaN(proportion) || math.IsInf(proportion, 0) {
		return fmt.Errorf("invalid scroller proportion %q", value)
	}
	if strings.HasPrefix(value, "+") || strings.HasPrefix(value, "-") {
		if client.ScrollerRatio < 0.1 || client.ScrollerRatio > 1 {
			return fmt.Errorf("window %s has no valid scroller proportion", clientID)
		}
		proportion = math.Max(0.1, math.Min(1, client.ScrollerRatio+proportion))
	} else if proportion < 0.1 || proportion > 1 {
		return fmt.Errorf("scroller proportion %q must be between 0.1 and 1", value)
	}
	proportion = math.Round(proportion*10000) / 10000
	value = strconv.FormatFloat(proportion, 'f', -1, 64)
	return m.dispatch("set_proportion", []string{value}, clientID)
}

func (m *Mango) MoveWindowPixel(id string, x, y int) error {
	return m.dispatch("movewin", []string{strconv.Itoa(x), strconv.Itoa(y)}, id)
}
