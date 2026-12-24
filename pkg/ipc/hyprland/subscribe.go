package hyprland

import (
	"bufio"
	"net"
	"strings"
	"sync"
	"time"

	"axctl/pkg/ipc"
)

const geometryPollInterval = 500 * time.Millisecond

func (h *Hyprland) Subscribe() (<-chan ipc.Event, error) {
	conn, err := net.Dial("unix", h.getSocketPath(".socket2.sock"))
	if err != nil {
		return nil, err
	}

	ch := make(chan ipc.Event, 64)
	done := make(chan struct{})
	var wg sync.WaitGroup
	wg.Add(2)

	go func() {
		defer wg.Done()
		defer close(done)
		defer conn.Close()
		scanner := bufio.NewScanner(conn)
		for scanner.Scan() {
			ev := h.parseSocket2Line(scanner.Text())
			if ev.Type != "" {
				select {
				case ch <- ev:
				case <-done:
					return
				}
			}
		}
	}()

	go func() {
		ticker := time.NewTicker(geometryPollInterval)
		defer ticker.Stop()
		defer wg.Done()
		var prev []ipc.Window
		seeded := false
		for {
			select {
			case <-done:
				return
			case <-ticker.C:
				curr, err := h.ListWindows()
				if err != nil {
					continue
				}
				if seeded {
					for _, ev := range geometryDiffEvents(prev, curr) {
						select {
						case ch <- ev:
						case <-done:
							return
						}
					}
				}
				prev = curr
				seeded = true
			}
		}
	}()

	go func() {
		wg.Wait()
		close(ch)
	}()

	return ch, nil
}

func (h *Hyprland) parseSocket2Line(line string) ipc.Event {
	event := ipc.Event{Timestamp: time.Now().Unix()}
	parts := strings.SplitN(line, ">>", 2)
	if len(parts) < 2 {
		return event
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
	case "kill":
		event.Type = ipc.EventWindowClosed
		event.WindowID = "0x" + parts[1]
	case "activewindow":
		event.Type = ipc.EventWindowFocused
		data := strings.SplitN(parts[1], ",", 2)
		if len(data) >= 2 {
			event.AppID = data[0]
			event.Title = data[1]
		}
	case "activewindowv2":
		event.Type = ipc.EventWindowFocused
		addr := strings.TrimSpace(parts[1])
		if addr != "" {
			event.WindowID = "0x" + addr
		}
	case "workspace":
		event.Type = ipc.EventWorkspaceChanged
		event.WorkspaceName = parts[1]
	case "workspacev2":
		event.Type = ipc.EventWorkspaceChanged
		data := strings.Split(parts[1], ",")
		if len(data) >= 2 {
			event.WorkspaceName = data[1]
		} else {
			event.WorkspaceName = data[0]
		}
	case "movewindow":
		data := strings.SplitN(parts[1], ",", 2)
		if len(data) >= 2 {
			event.Type = ipc.EventWindowMoved
			event.WindowID = "0x" + data[0]
			event.WorkspaceID = data[1]
		}
	case "movewindowv2":
		data := strings.Split(parts[1], ",")
		if len(data) >= 2 {
			event.Type = ipc.EventWindowMoved
			event.WindowID = "0x" + data[0]
			event.WorkspaceID = data[1]
		}
	case "changefloatingmode", "floating":
		data := strings.SplitN(parts[1], ",", 2)
		if len(data) >= 2 {
			event.Type = ipc.EventFloatingChanged
			event.WindowID = "0x" + data[0]
			floating := data[1] == "1"
			event.Floating = &floating
		}
	case "activespecial":
		event.Type = ipc.EventWorkspaceChanged
		event.WorkspaceName = parts[1]
	case "activespecialv2":
		event.Type = ipc.EventWorkspaceChanged
		data := strings.SplitN(parts[1], ",", 2)
		event.WorkspaceName = data[0]
	case "fullscreen":
		event.Type = ipc.EventFullscreenChanged
		fs := parts[1] == "2"
		event.Fullscreen = &fs
		if addr, err := h.ActiveWindow(); err == nil && addr != "" {
			event.WindowID = addr
		}
	case "monitoradded":
		event.Type = ipc.EventMonitorChanged
		event.MonitorID = parts[1]
		event.Action = "added"
	case "monitorremoved":
		event.Type = ipc.EventMonitorChanged
		event.MonitorID = parts[1]
		event.Action = "removed"
	case "monitoraddedv2":
		event.Type = ipc.EventMonitorChanged
		event.Action = "added"
		data := strings.Split(parts[1], ",")
		if len(data) >= 2 {
			event.MonitorID = data[1]
		}
	case "monitorremovedv2":
		event.Type = ipc.EventMonitorChanged
		event.Action = "removed"
		data := strings.Split(parts[1], ",")
		if len(data) >= 2 {
			event.MonitorID = data[1]
		}
	case "configreloaded":
		event.Type = ipc.EventConfigReloaded
	case "focusedmon":
		event.Type = ipc.EventFocusedMonitorChanged
		data := strings.SplitN(parts[1], ",", 2)
		if len(data) >= 2 {
			event.MonitorID = data[0]
			event.WorkspaceName = data[1]
		}
	case "focusedmonv2":
		event.Type = ipc.EventFocusedMonitorChanged
		data := strings.Split(parts[1], ",")
		if len(data) >= 2 {
			event.MonitorID = data[0]
			event.WorkspaceName = data[1]
		}
	case "windowtitle":
		event.Type = ipc.EventWindowTitleChanged
		event.WindowID = "0x" + parts[1]
	case "windowtitlev2":
		event.Type = ipc.EventWindowTitleChanged
		data := strings.SplitN(parts[1], ",", 2)
		if len(data) >= 1 {
			event.WindowID = "0x" + data[0]
		}
		if len(data) >= 2 {
			event.Title = data[1]
		}
	case "pin", "minimized", "togglegroup", "moveintogroup", "moveoutofgroup", "openlayer", "closelayer", "createworkspace", "createworkspacev2", "destroyworkspace", "destroyworkspacev2", "moveworkspace", "moveworkspacev2", "renameworkspace":
		event.Type = ipc.EventCacheRefreshed
	}

	return event
}

func geometryDiffEvents(prev, curr []ipc.Window) []ipc.Event {
	prevByID := make(map[string]ipc.Window, len(prev))
	for _, w := range prev {
		prevByID[w.ID] = w
	}
	var events []ipc.Event
	for _, w := range curr {
		p, ok := prevByID[w.ID]
		if ok && p.X == w.X && p.Y == w.Y && p.Width == w.Width && p.Height == w.Height && p.WorkspaceID == w.WorkspaceID {
			continue
		}
		win := w
		events = append(events, ipc.Event{
			Type:      ipc.EventWindowGeometryChanged,
			Timestamp: time.Now().Unix(),
			WindowID:  w.ID,
			Window:    &win,
		})
	}
	return events
}
