package niri

import (
	"fmt"
	"sort"

	"axctl/pkg/ipc"
)

func (n *Niri) ListWorkspaces() ([]ipc.Workspace, error) {
	niriWorkspaces, err := n.rawWorkspaces()
	if err != nil {
		return nil, err
	}

	// Sort by workspace index so consumers see the real workspace order;
	// niri returns them in no guaranteed order.
	sort.SliceStable(niriWorkspaces, func(a, b int) bool {
		return niriWorkspaces[a].Idx < niriWorkspaces[b].Idx
	})

	res := make([]ipc.Workspace, len(niriWorkspaces))
	for i, w := range niriWorkspaces {
		name := ""
		if w.Name != nil {
			name = *w.Name
		}
		output := ""
		if w.Output != nil {
			output = *w.Output
		}
		activeWindowID := ""
		if w.ActiveWindowID != nil {
			activeWindowID = fmt.Sprintf("%d", *w.ActiveWindowID)
		}
		res[i] = ipc.Workspace{
			ID:             fmt.Sprintf("%d", w.ID),
			Name:           name,
			MonitorID:      output,
			ActiveWindowID: activeWindowID,
			IsActive:       w.IsActive,
			IsEmpty:        false,
			Metadata: map[string]interface{}{
				"focused":          w.IsFocused,
				"index":            w.Idx,
				"active_window_id": activeWindowID,
				"is_urgent":        w.IsUrgent,
			},
		}
	}
	return res, nil
}

func (n *Niri) ActiveWorkspace() (*ipc.Workspace, error) {
	workspaces, err := n.ListWorkspaces()
	if err != nil {
		return nil, err
	}
	for i := range workspaces {
		if v, ok := workspaces[i].Metadata["focused"].(bool); ok && v {
			return &workspaces[i], nil
		}
	}
	return nil, fmt.Errorf("no focused workspace found")
}

func (n *Niri) SwitchWorkspace(id string) error {
	// Hyprland-style relative ids (r+1/r-1, and the bare +1/-1 forms)
	// map to niri's relative focus actions, which clamp at the ends
	// just like Hyprland's r-suffixed relatives.
	switch id {
	case "r+1", "+1":
		return n.requestAction(map[string]interface{}{"FocusWorkspaceDown": map[string]interface{}{}})
	case "r-1", "-1":
		return n.requestAction(map[string]interface{}{"FocusWorkspaceUp": map[string]interface{}{}})
	}
	ref, err := n.workspaceReference(id)
	if err != nil {
		return err
	}
	return n.requestAction(map[string]interface{}{
		"FocusWorkspace": map[string]interface{}{
			"reference": ref["reference"],
		},
	})
}

func (n *Niri) MoveToWorkspace(windowID, workspaceID string) error {
	return n.moveWindowToWorkspace(windowID, workspaceID, true)
}

func (n *Niri) MoveToWorkspaceSilent(windowID, workspaceID string) error {
	return n.moveWindowToWorkspace(windowID, workspaceID, false)
}

func (n *Niri) moveWindowToWorkspace(windowID, workspaceID string, focus bool) error {
	ref, err := n.workspaceReference(workspaceID)
	if err != nil {
		return err
	}

	args := map[string]interface{}{
		"reference": ref["reference"],
		"focus":     focus,
	}
	if windowID != "" {
		idArg, err := n.windowIDField(windowID)
		if err != nil {
			return err
		}
		args["window_id"] = idArg["id"]
	}

	return n.requestAction(map[string]interface{}{"MoveWindowToWorkspace": args})
}
