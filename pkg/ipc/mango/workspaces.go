package mango

import (
	"fmt"
	"strconv"
	"strings"

	"axctl/pkg/ipc"
)

func (m *Mango) ListWorkspaces() ([]ipc.Workspace, error) {
	var response mangoAllTags
	if err := m.query("get all-tags", &response); err != nil {
		return nil, err
	}
	var layoutResponse mangoLayouts
	layoutNames := make(map[string]string)
	if err := m.query("get layouts", &layoutResponse); err == nil {
		for _, layout := range layoutResponse.Layouts {
			layoutNames[layout.Symbol] = layout.Name
		}
	}
	var monitors mangoMonitors
	if err := m.query("get all-monitors", &monitors); err != nil {
		return nil, err
	}
	var clientResponse mangoClients
	if err := m.query("get all-clients", &clientResponse); err != nil {
		return nil, err
	}
	activeTags := make(map[string]map[int]bool, len(monitors.Monitors))
	overviewOpen := make(map[string]bool, len(monitors.Monitors))
	for _, monitor := range monitors.Monitors {
		activeTags[monitor.Name] = make(map[int]bool, len(monitor.ActiveTags))
		overviewOpen[monitor.Name] = mangoOverviewOpen(monitor.ActiveTags)
		for _, tag := range monitor.ActiveTags {
			if tag > 0 {
				activeTags[monitor.Name][tag] = true
			}
		}
	}
	specialCounts := make(map[string]int)
	for i := range clientResponse.Clients {
		client := &clientResponse.Clients[i]
		for _, tag := range client.Tags {
			if tag == 0 {
				specialCounts[client.Monitor]++
				break
			}
		}
	}
	out := make([]ipc.Workspace, 0)
	for _, group := range response.Monitors {
		active := activeTags[group.Monitor]
		isOverviewOpen := overviewOpen[group.Monitor]
		for i := range group.Tags {
			t := &group.Tags[i]
			isActive := t.Active.value()
			if len(active) > 0 && !isOverviewOpen {
				isActive = active[t.Index]
			}
			name := strconv.Itoa(t.Index)
			layoutName := t.Layout
			if normalized, ok := layoutNames[t.Layout]; ok {
				layoutName = normalized
			}
			out = append(out, ipc.Workspace{
				ID:        workspaceID(group.Monitor, t.Index),
				Name:      name,
				MonitorID: group.Monitor,
				IsActive:  isActive,
				IsEmpty:   t.ClientCount == 0,
				Metadata: map[string]interface{}{
					"index":         t.Index,
					"urgent":        t.Urgent.value(),
					"focused":       isActive,
					"layout":        layoutName,
					"layout_symbol": t.Layout,
				},
			})
		}
		out = append(out, ipc.Workspace{
			ID:        workspaceID(group.Monitor, 0),
			Name:      "0",
			MonitorID: group.Monitor,
			IsActive:  false,
			IsEmpty:   true,
			Metadata: map[string]interface{}{
				"index":   0,
				"special": true,
				"focused": false,
			},
		})
		out[len(out)-1].IsEmpty = specialCounts[group.Monitor] == 0
	}
	return out, nil
}

func (m *Mango) ActiveWorkspace() (*ipc.Workspace, error) {
	monitor, err := m.selectedMonitor()
	if err != nil {
		return nil, err
	}
	workspaces, err := m.ListWorkspaces()
	if err != nil {
		return nil, err
	}
	for i := range workspaces {
		if workspaces[i].MonitorID == monitor && workspaces[i].IsActive {
			return &workspaces[i], nil
		}
	}
	return nil, fmt.Errorf("no active workspace on monitor %q", monitor)
}

func (m *Mango) SwitchWorkspace(id string) error {
	switch id {
	case "+1", "r+1":
		return m.dispatch("viewtoright", nil, "")
	case "-1", "r-1":
		return m.dispatch("viewtoleft", nil, "")
	}
	monitor, tag, err := m.resolveWorkspace(id)
	if err != nil {
		return err
	}
	active, err := m.selectedMonitor()
	if err != nil {
		return err
	}
	if monitor != active {
		return m.dispatch("viewcrossmon", []string{strconv.Itoa(tag), monitor}, "")
	}
	return m.dispatch("view", []string{strconv.Itoa(tag)}, "")
}

func (m *Mango) MoveToWorkspace(windowID, workspaceID string) error {
	monitor, tag, err := m.resolveWorkspace(workspaceID)
	if err != nil {
		return err
	}
	return m.dispatch("tagcrossmon", []string{strconv.Itoa(tag), monitor}, windowID)
}

func (m *Mango) MoveToWorkspaceSilent(windowID, workspaceID string) error {
	monitor, tag, err := m.resolveWorkspace(workspaceID)
	if err != nil {
		return err
	}
	active, err := m.selectedMonitor()
	if err != nil {
		return err
	}
	if monitor != active {
		return ipc.ErrNotSupported
	}
	return m.dispatch("tagsilent", []string{strconv.Itoa(tag)}, windowID)
}

func (m *Mango) ToggleSpecialWorkspace(name string) error {
	if name != "" {
		return ipc.ErrNotSupported
	}
	return m.dispatch("toggle_special_tag", nil, "")
}

func (m *Mango) ToggleOverview() error {
	return m.dispatch("toggleoverview", nil, "")
}

func (m *Mango) selectedMonitor() (string, error) {
	var response mangoMonitors
	if err := m.query("get all-monitors", &response); err != nil {
		return "", err
	}
	for _, monitor := range response.Monitors {
		if monitor.Active.value() {
			return monitor.Name, nil
		}
	}
	if len(response.Monitors) > 0 {
		return response.Monitors[0].Name, nil
	}
	return "", fmt.Errorf("no active monitors")
}

func (m *Mango) resolveWorkspace(id string) (string, int, error) {
	if strings.Contains(id, ":") {
		monitor, rawTag, ok := strings.Cut(id, ":")
		if !ok || monitor == "" {
			return "", 0, fmt.Errorf("invalid workspace id %q", id)
		}
		tag, err := parseTag(rawTag)
		return monitor, tag, err
	}
	tag, err := parseTag(id)
	if err != nil {
		return "", 0, err
	}
	monitor, err := m.selectedMonitor()
	return monitor, tag, err
}

func parseTag(raw string) (int, error) {
	tag, err := strconv.Atoi(raw)
	if err != nil || tag < 0 || tag > 31 {
		return 0, fmt.Errorf("invalid Mango tag %q", raw)
	}
	return tag, nil
}
