package niri

import (
	"encoding/json"
	"fmt"
	"time"

	"axctl/pkg/ipc"
)

func (n *Niri) Subscribe() (<-chan ipc.Event, error) {
	conn, err := n.dial()
	if err != nil {
		return nil, err
	}

	if err := n.writeRequest(conn, "EventStream"); err != nil {
		_ = conn.Close()
		return nil, err
	}

	dec := json.NewDecoder(conn)
	if _, err := readReplyFromDecoder(dec); err != nil {
		_ = conn.Close()
		return nil, err
	}

	ch := make(chan ipc.Event, 64)
	go func() {
		defer conn.Close()
		defer close(ch)
		for {
			raw, derr := decodeEvent(dec)
			if derr != nil {
				return
			}
			if len(raw) == 0 {
				continue
			}

			event := ipc.Event{
				Timestamp: time.Now().Unix(),
				Payload:   make(map[string]interface{}),
			}

			for name, data := range raw {
				n.handleEvent(name, data, &event)
			}
			event.FillTypedFromPayload()

			if event.Type != "" {
				select {
				case ch <- event:
				default:
				}
			}
		}
	}()

	return ch, nil
}

func decodeEvent(dec *json.Decoder) (map[string]json.RawMessage, error) {
	var raw map[string]json.RawMessage
	if err := dec.Decode(&raw); err != nil {
		return nil, err
	}
	return raw, nil
}

func (n *Niri) handleEvent(name string, data json.RawMessage, event *ipc.Event) {
	switch name {
	case "WorkspacesChanged":
		event.Type = ipc.EventWorkspaceChanged
	case "WorkspaceUrgencyChanged":
		var d struct {
			ID     uint64 `json:"id"`
			Urgent bool   `json:"urgent"`
		}
		_ = json.Unmarshal(data, &d)
		event.Payload["id"] = fmt.Sprintf("%d", d.ID)
		event.Payload["urgent"] = d.Urgent
	case "WorkspaceActivated":
		event.Type = ipc.EventWorkspaceChanged
		var d struct {
			ID      uint64 `json:"id"`
			Focused bool   `json:"focused"`
		}
		_ = json.Unmarshal(data, &d)
		event.Payload["id"] = fmt.Sprintf("%d", d.ID)
		event.Payload["focused"] = d.Focused
	case "WorkspaceActiveWindowChanged":
		var d struct {
			WorkspaceID    uint64  `json:"workspace_id"`
			ActiveWindowID *uint64 `json:"active_window_id"`
		}
		_ = json.Unmarshal(data, &d)
		event.Payload["workspace_id"] = fmt.Sprintf("%d", d.WorkspaceID)
		if d.ActiveWindowID != nil {
			event.Payload["active_window_id"] = fmt.Sprintf("%d", *d.ActiveWindowID)
		} else {
			event.Payload["active_window_id"] = nil
		}
	case "WindowsChanged":
		event.Type = ipc.EventWorkspaceChanged
		var d struct {
			Windows []niriWindow `json:"windows"`
		}
		_ = json.Unmarshal(data, &d)
		n.rememberWindowSizes(d.Windows)
	case "WindowOpenedOrChanged":
		var d niriWindowEvent
		_ = json.Unmarshal(data, &d)
		n.rememberWindowSizes([]niriWindow{d.Window})
		title := ""
		if d.Window.Title != nil {
			title = *d.Window.Title
		}
		appID := ""
		if d.Window.AppID != nil {
			appID = *d.Window.AppID
		}
		wsID := ""
		if d.Window.WorkspaceID != nil {
			wsID = fmt.Sprintf("%d", *d.Window.WorkspaceID)
		}
		// The event window carries the full state; enrich it so the
		// server can add it to the cache with the same shape a dump
		// would have. Without the workspace id the QML side filters
		// the window out until the next full refresh.
		wsOutput := n.eventWorkspaceOutputMap()
		metadata := map[string]interface{}{
			"monitor_id": wsOutput[wsID],
			"is_urgent":  d.Window.IsUrgent,
			"pid":        d.Window.PID,
		}
		if d.Window.Layout != nil && d.Window.Layout.WindowSize != nil {
			metadata["width"] = d.Window.Layout.WindowSize[0]
			metadata["height"] = d.Window.Layout.WindowSize[1]
		}
		pid := 0
		if d.Window.PID != nil {
			pid = int(*d.Window.PID)
		}
		winW, winH := 0, 0
		if d.Window.Layout != nil && d.Window.Layout.WindowSize != nil {
			winW, winH = d.Window.Layout.WindowSize[0], d.Window.Layout.WindowSize[1]
		}
		event.Window = &ipc.Window{
			ID:           fmt.Sprintf("%d", d.Window.ID),
			Title:        title,
			AppID:        appID,
			WorkspaceID:  wsID,
			MonitorID:    wsOutput[wsID],
			PID:          pid,
			IsUrgent:     d.Window.IsUrgent,
			Width:        winW,
			Height:       winH,
			IsFocused:    d.Window.IsFocused,
			IsFloating:   d.Window.IsFloating,
			IsFullscreen: niriWindowIsFullscreen(d.Window, wsOutput, n.eventOutputSizes()),
			IsHidden:     false,
			Metadata:     metadata,
		}
		if d.Window.IsFocused {
			event.Payload["address"] = event.Window.ID
			event.Type = ipc.EventWindowFocused
		} else {
			event.Type = ipc.EventWindowTitleChanged
		}
		event.Payload["id"] = fmt.Sprintf("%d", d.Window.ID)
		event.Payload["title"] = title
	case "WindowClosed":
		event.Type = ipc.EventWindowClosed
		var d struct {
			ID uint64 `json:"id"`
		}
		_ = json.Unmarshal(data, &d)
		n.forgetWindowSize(d.ID)
		event.Payload["id"] = fmt.Sprintf("%d", d.ID)
	case "WindowFocusChanged":
		event.Type = ipc.EventWindowFocused
		var d struct {
			ID *uint64 `json:"id"`
		}
		_ = json.Unmarshal(data, &d)
		if d.ID != nil {
			// The server marks cache focus via the "address" payload;
			// niri only provides the numeric id.
			event.Payload["address"] = fmt.Sprintf("%d", *d.ID)
			event.Payload["id"] = fmt.Sprintf("%d", *d.ID)
		} else {
			event.Payload["id"] = nil
		}
	case "WindowLayoutsChanged":
		var d struct {
			Changes [][2]json.RawMessage `json:"changes"`
		}
		_ = json.Unmarshal(data, &d)
		for _, change := range d.Changes {
			var id uint64
			if err := json.Unmarshal(change[0], &id); err != nil {
				continue
			}
			var layout niriWindowLayout
			if err := json.Unmarshal(change[1], &layout); err != nil || layout.WindowSize == nil {
				continue
			}
			if n.detectFullscreenTransition(id, *layout.WindowSize) {
				event.Type = ipc.EventFullscreenChanged
				event.Payload["id"] = fmt.Sprintf("%d", id)
			}
		}
	case "KeyboardLayoutsChanged", "KeyboardLayoutSwitched":
		event.Type = ipc.EventConfigReloaded
	case "OverviewOpenedOrClosed":
		event.Type = ipc.EventOverviewChanged
		var d struct {
			IsOpen bool `json:"is_open"`
		}
		_ = json.Unmarshal(data, &d)
		event.Payload["is_open"] = d.IsOpen
	case "ConfigLoaded":
		event.Type = ipc.EventConfigReloaded
		var d struct {
			Failed bool `json:"failed"`
		}
		_ = json.Unmarshal(data, &d)
		event.Payload["failed"] = d.Failed
	}
}
