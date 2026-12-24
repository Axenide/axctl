package mango

import (
	"fmt"

	"axctl/pkg/ipc"
)

func (m *Mango) Subscribe() (<-chan ipc.Event, error) {
	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		return nil, fmt.Errorf("mango: connection closed")
	}
	if m.subscribed {
		m.mu.Unlock()
		ch := m.eventCh
		if ch == nil {
			return nil, fmt.Errorf("already subscribed")
		}
		return ch, nil
	}
	ch := make(chan ipc.Event, 64)
	m.eventCh = ch
	m.subscribed = true
	socketPath := m.socketPath
	m.mu.Unlock()

	events := []string{"all-clients", "all-monitors", "all-tags", "focusing-client"}
	ws, err := openWatches(socketPath, events)
	if err != nil {
		m.mu.Lock()
		m.subscribed = false
		m.mu.Unlock()
		close(ch)
		return nil, fmt.Errorf("subscribe: %w", err)
	}

	m.mu.Lock()
	if m.closed {
		m.subscribed = false
		m.mu.Unlock()
		ws.Close()
		close(ch)
		return nil, fmt.Errorf("mango: connection closed")
	}
	m.watch = ws
	m.mu.Unlock()
	go m.forwardWatchEvents(ch, ws)

	return ch, nil
}

func (m *Mango) GetCapabilities() (ipc.Capabilities, error) {
	return ipc.Capabilities{
		Blur:                true,
		Shadows:             true,
		Animations:          true,
		RoundedCorners:      true,
		WindowsSupported:    true,
		WorkspacesSupported: true,
		LayoutIntrospection: true,
		LayoutSetSupported:  true,
	}, nil
}

func normalizeDirection(dir string) string {
	switch dir {
	case "l":
		return "left"
	case "r":
		return "right"
	case "u":
		return "up"
	case "d":
		return "down"
	default:
		return dir
	}
}

func mangoDirection(dir string) (string, error) {
	dir = normalizeDirection(dir)
	switch dir {
	case "left", "right", "up", "down":
		return dir, nil
	default:
		return "", fmt.Errorf("invalid direction %q", dir)
	}
}
