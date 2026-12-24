package mango

import (
	"fmt"
	"strings"

	"axctl/pkg/ipc"
)

func (m *Mango) ListMonitors() ([]ipc.Monitor, error) {
	var response mangoMonitors
	if err := m.query("get all-monitors", &response); err != nil {
		return nil, err
	}
	out := make([]ipc.Monitor, 0, len(response.Monitors))
	for i := range response.Monitors {
		mm := &response.Monitors[i]
		scale := 1.0
		if mm.Scale > 0 {
			scale = mm.Scale
		}
		isOverviewOpen := mangoOverviewOpen(mm.ActiveTags)
		out = append(out, ipc.Monitor{
			ID:            mm.Name,
			Name:          mm.Name,
			Width:         mm.Width,
			Height:        mm.Height,
			LogicalWidth:  mm.Width,
			LogicalHeight: mm.Height,
			Scale:         scale,
			X:             mm.X,
			Y:             mm.Y,
			IsFocused:     mm.Active.value(),
			Metadata: map[string]interface{}{
				"x":             mm.X,
				"y":             mm.Y,
				"index":         mm.Index,
				"active":        mm.Active.value(),
				"layout_index":  mm.LayoutIndex,
				"layout_symbol": mm.LayoutSymbol,
				"overview_open": isOverviewOpen,
				"active_tags":   append([]int(nil), mm.ActiveTags...),
				"is_hdr":        mm.IsHDR.value(),
				"is_vrr":        mm.IsVRR.value(),
			},
		})
	}
	return out, nil
}

func (m *Mango) FocusMonitor(id string) error {
	return m.dispatch("focusmon", []string{id}, "")
}

func (m *Mango) MoveToMonitor(windowID, monitorID string) error {
	return m.dispatch("tagmon", []string{monitorID}, windowID)
}

func (m *Mango) SetDpms(monitorID string, on bool) error {
	cmd := "wakeup_monitor"
	if !on {
		cmd = "sleep_monitor"
	}
	return m.dispatch(cmd, []string{monitorID}, "")
}

func (m *Mango) SetLayout(name string) error {
	if name == "" || strings.ContainsAny(name, ", \t\r\n") {
		return fmt.Errorf("invalid Mango layout name %q", name)
	}
	layouts, err := m.ListLayouts()
	if err != nil {
		return err
	}
	if len(layouts) > 0 {
		available := false
		for _, layout := range layouts {
			if layout.Name == name {
				available = true
				break
			}
		}
		if !available {
			return fmt.Errorf("Mango layout %q is not available", name)
		}
	}
	return m.dispatch("setlayout", []string{name}, "")
}

// mangoKnownLayouts lists built-in Mango layouts recognized by setlayout /
// switch_layout (src/layout/layout.h). Used as fallback when the live list
// cannot be obtained through mmsg.
var mangoKnownLayouts = []string{
	"tile",
	"scroller",
	"grid",
	"monocle",
	"deck",
	"center_tile",
	"vertical_scroller",
	"vertical_tile",
	"vertical_grid",
	"vertical_deck",
	"right_tile",
	"dwindle",
	"fair",
	"vertical_fair",
}

func (m *Mango) ListLayouts() ([]ipc.Layout, error) {
	var response mangoLayouts
	source := ipc.LayoutSourceDynamic
	if err := m.query("get layouts", &response); err != nil {
		source = ipc.LayoutSourceStatic
		response.Layouts = make([]mangoLayout, 0, len(mangoKnownLayouts))
		for _, name := range mangoKnownLayouts {
			response.Layouts = append(response.Layouts, mangoLayout{Name: name})
		}
	}
	active := mangoActiveLayoutIndex(m)
	out := make([]ipc.Layout, 0, len(response.Layouts))
	for i, layout := range response.Layouts {
		out = append(out, ipc.Layout{
			Name:    layout.Name,
			Current: i == active,
			Source:  source,
		})
	}
	return out, nil
}

func mangoActiveLayoutIndex(m *Mango) int {
	var response mangoMonitors
	if err := m.query("get all-monitors", &response); err != nil {
		return -1
	}
	for _, monitor := range response.Monitors {
		if monitor.Active.value() {
			return monitor.LayoutIndex
		}
	}
	if len(response.Monitors) > 0 {
		return response.Monitors[0].LayoutIndex
	}
	return -1
}
