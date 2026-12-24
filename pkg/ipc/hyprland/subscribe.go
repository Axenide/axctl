package hyprland

import (
	"bufio"
	"net"
	"strings"
	"time"

	"axctl/pkg/ipc"
)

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
					event.WindowID = "0x" + data[0]
					event.Title = data[3]
					event.AppID = data[2]
					event.WorkspaceID = data[1]
					event.Window = &ipc.Window{
						ID:          "0x" + data[0],
						WorkspaceID: data[1],
						AppID:       data[2],
						Title:       data[3],
					}
				}
			case "closewindow":
				event.Type = ipc.EventWindowClosed
				event.WindowID = "0x" + parts[1]
				event.Payload["address"] = "0x" + parts[1]
			case "activewindow":
				event.Type = ipc.EventWindowFocused
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.AppID = data[0]
					event.Title = data[1]
					event.Payload["class"] = data[0]
					event.Payload["title"] = data[1]
				}
			case "activewindowv2":
				event.Type = ipc.EventWindowFocused
				addr := strings.TrimSpace(parts[1])
				if addr != "" {
					event.WindowID = "0x" + addr
					event.Payload["address"] = "0x" + addr
				}
			case "workspace":
				event.Type = ipc.EventWorkspaceChanged
				event.WorkspaceName = parts[1]
				event.Payload["name"] = parts[1]
			case "movewindow":
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Type = ipc.EventWindowMoved
					event.WindowID = "0x" + data[0]
					event.WorkspaceID = data[1]
					event.Payload["address"] = "0x" + data[0]
					event.Payload["workspace"] = data[1]
				}
			case "changefloatingmode", "floating":
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.Type = ipc.EventFloatingChanged
					event.WindowID = "0x" + data[0]
					floating := data[1] == "1"
					event.Floating = &floating
					event.Payload["address"] = "0x" + data[0]
					event.Payload["floating"] = data[1] == "1"
				}
			case "activespecial":
				// Special workspaces are not regular workspace switches
				// (no `workspace` event fires); route them through the
				// workspace event so the daemon refreshes its cache.
				event.Type = ipc.EventWorkspaceChanged
				event.WorkspaceName = parts[1]
				event.Payload["name"] = parts[1]
			case "fullscreen":
				event.Type = ipc.EventFullscreenChanged
				// Hyprland emits the internal mode (0 = none, 1 = maximize,
				// 2 = fullscreen, including fake fullscreen). Match the
				// window dump mapping: only real fullscreen (2, client 2)
				// reads as fullscreen, and the event cannot check the
				// client mode, so treat 2 as fullscreen and let the cache
				// refresh that follows apply the stricter rule.
				fs := parts[1] == "2"
				event.Fullscreen = &fs
				event.Payload["fullscreen"] = parts[1] == "2"
				// The event carries no window address. Resolve the active
				// window so the daemon can patch the cached state at once
				// instead of waiting for the next full refresh.
				if addr, err := h.ActiveWindow(); err == nil && addr != "" {
					event.WindowID = addr
					event.Payload["address"] = addr
				}
			case "monitoradded":
				event.Type = ipc.EventMonitorChanged
				event.MonitorID = parts[1]
				event.Action = "added"
				event.Payload["monitor"] = parts[1]
				event.Payload["action"] = "added"
			case "monitorremoved":
				event.Type = ipc.EventMonitorChanged
				event.MonitorID = parts[1]
				event.Action = "removed"
				event.Payload["monitor"] = parts[1]
				event.Payload["action"] = "removed"
			case "configreloaded":
				event.Type = ipc.EventConfigReloaded
			case "focusedmon":
				event.Type = ipc.EventFocusedMonitorChanged
				data := strings.SplitN(parts[1], ",", 2)
				if len(data) >= 2 {
					event.MonitorID = data[0]
					event.WorkspaceName = data[1]
					event.Payload["monitor"] = data[0]
					event.Payload["workspace"] = data[1]
				}
			case "windowtitle":
				event.Type = ipc.EventWindowTitleChanged
				event.WindowID = "0x" + parts[1]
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
