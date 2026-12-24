package server

import (
	"encoding/json"
	"net"
	"sync"

	"axctl/pkg/ipc"
)

// eventHub owns subscribed client connections and serialized broadcasts.
// Each client has its own outbound queue drained by a dedicated writer
// goroutine, so notifications reach a client in broadcast order; writing
// directly from ephemeral goroutines let concurrent broadcasts race and
// deliver stale state dumps after fresh ones (e.g. inverted overview_open).
type eventHub struct {
	mu           sync.RWMutex
	clients      map[net.Conn]*eventClient
	cache        *ipc.StateCache
	overviewOpen func() *bool
}

func newEventHub(cache *ipc.StateCache, overviewOpen func() *bool) *eventHub {
	return &eventHub{clients: make(map[net.Conn]*eventClient), cache: cache, overviewOpen: overviewOpen}
}

func (h *eventHub) register(conn net.Conn) {
	if h == nil {
		return
	}
	ec := &eventClient{conn: conn, out: make(chan []byte, eventClientQueueSize)}
	notif := Notification{
		JSONRPC: "2.0",
		Method:  "State.Dump",
		State: &StateDump{
			Windows:    h.cache.GetWindows(),
			Workspaces: h.cache.GetWorkspaces(),
			Monitors:   h.cache.GetMonitors(),
		},
	}
	if data, err := json.Marshal(notif); err == nil {
		data = append(data, '\n')
		ec.out <- data
	}

	h.mu.Lock()
	if previous, ok := h.clients[conn]; ok {
		close(previous.out)
	}
	h.clients[conn] = ec
	h.mu.Unlock()
	go ec.writeLoop()
}

func (h *eventHub) unregister(conn net.Conn) {
	if h == nil {
		return
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if ec, ok := h.clients[conn]; ok {
		close(ec.out)
		delete(h.clients, conn)
	}
}

func (h *eventHub) broadcast(method string, params interface{}) {
	if h == nil {
		return
	}
	h.mu.RLock()
	defer h.mu.RUnlock()

	if len(h.clients) == 0 {
		return
	}

	notif := Notification{
		JSONRPC: "2.0",
		Method:  method,
		Params:  params,
		State: &StateDump{
			Windows:      h.cache.GetWindows(),
			Workspaces:   h.cache.GetWorkspaces(),
			Monitors:     h.cache.GetMonitors(),
			OverviewOpen: h.overviewOpen(),
		},
	}

	data, err := json.Marshal(notif)
	if err != nil {
		return
	}
	data = append(data, '\n')

	for _, ec := range h.clients {
		select {
		case ec.out <- data:
		default:
			_ = ec.conn.Close()
		}
	}
}

func (h *eventHub) broadcastStandalone(method string, params interface{}) {
	if h == nil {
		return
	}
	data, err := json.Marshal(Notification{JSONRPC: "2.0", Method: method, Params: params})
	if err != nil {
		return
	}
	data = append(data, '\n')
	h.mu.RLock()
	defer h.mu.RUnlock()
	for _, ec := range h.clients {
		select {
		case ec.out <- data:
		default:
			_ = ec.conn.Close()
		}
	}
}

type StateDump struct {
	Windows      []ipc.Window    `json:"windows"`
	Workspaces   []ipc.Workspace `json:"workspaces"`
	Monitors     []ipc.Monitor   `json:"monitors"`
	OverviewOpen *bool           `json:"overview_open,omitempty"`
}

type Notification struct {
	JSONRPC string      `json:"jsonrpc"`
	Method  string      `json:"method"`
	Params  interface{} `json:"params,omitempty"`
	State   *StateDump  `json:"state,omitempty"`
}

func (s *Server) getOverviewOpen() *bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.overviewOpen
}

func (s *Server) startSubscription(conn net.Conn) {
	s.hub.register(conn)
}

func (s *Server) broadcastEvent(method string, params interface{}) {
	s.hub.broadcast(method, params)
}

func (s *Server) broadcastStandaloneEvent(method string, params interface{}) {
	s.hub.broadcastStandalone(method, params)
}

func (s *Server) handleIdleMonitorChanged(id uint32, isIdle bool) {
	params := map[string]interface{}{
		"id":      id,
		"is_idle": isIdle,
	}
	s.broadcastEvent("Event.IdleMonitorChanged", params)
}

func (s *Server) broadcastBrightnessChange(monitor string, value float64) {
	params := map[string]interface{}{
		"monitor": monitor,
		"value":   value,
	}
	s.broadcastEvent("Event.BrightnessChanged", params)
}
