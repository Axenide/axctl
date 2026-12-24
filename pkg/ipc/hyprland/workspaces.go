package hyprland

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/ipc"
)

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
