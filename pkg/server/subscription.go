package server

import (
	"encoding/json"
	"net"

	"axctl/pkg/ipc"
)

func (s *Server) startSubscription(conn net.Conn) {
	ec := &eventClient{conn: conn, out: make(chan []byte, eventClientQueueSize)}
	notif := Notification{
		JSONRPC: "2.0",
		Method:  "State.Dump",
		State: &StateDump{
			Windows:    s.cache.GetWindows(),
			Workspaces: s.cache.GetWorkspaces(),
			Monitors:   s.cache.GetMonitors(),
		},
	}
	if data, err := json.Marshal(notif); err == nil {
		data = append(data, '\n')
		ec.out <- data
	}

	s.clientsMu.Lock()
	if previous, ok := s.clients[conn]; ok {
		close(previous.out)
	}
	s.clients[conn] = ec
	s.clientsMu.Unlock()
	go ec.writeLoop()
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

func (s *Server) broadcastEvent(method string, params interface{}) {
	s.clientsMu.RLock()
	defer s.clientsMu.RUnlock()

	if len(s.clients) == 0 {
		return
	}

	notif := Notification{
		JSONRPC: "2.0",
		Method:  method,
		Params:  params,
		State: &StateDump{
			Windows:      s.cache.GetWindows(),
			Workspaces:   s.cache.GetWorkspaces(),
			Monitors:     s.cache.GetMonitors(),
			OverviewOpen: s.getOverviewOpen(),
		},
	}

	data, err := json.Marshal(notif)
	if err != nil {
		return
	}
	data = append(data, '\n')

	for _, ec := range s.clients {
		select {
		case ec.out <- data:
		default:
			_ = ec.conn.Close()
		}
	}
}

func (s *Server) broadcastStandaloneEvent(method string, params interface{}) {
	data, err := json.Marshal(Notification{JSONRPC: "2.0", Method: method, Params: params})
	if err != nil {
		return
	}
	data = append(data, '\n')
	s.clientsMu.RLock()
	defer s.clientsMu.RUnlock()
	for _, ec := range s.clients {
		select {
		case ec.out <- data:
		default:
			_ = ec.conn.Close()
		}
	}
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
