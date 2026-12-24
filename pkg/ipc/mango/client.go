package mango

import (
	"fmt"
	"strconv"
	"strings"
	"sync"
	"time"

	"axctl/pkg/ipc"
)

type Mango struct {
	mu         sync.Mutex
	conn       *mmsgConn
	socketPath string
	closed     bool

	eventCh    chan ipc.Event
	subscribed bool
	watch      *watchSession
}

func (m *Mango) BackendName() string { return "mango" }

func (m *Mango) ConfigGenerators() (ipc.ConfigGenerator, ipc.LuaConfigGenerator) {
	return NewGenerator(), nil
}

var _ ipc.BackendDescriptor = (*Mango)(nil)

func New() (*Mango, error) {
	return NewWithSocket("")
}

func NewWithSocket(socketPath string) (*Mango, error) {
	if socketPath == "" {
		p, err := resolveSocketPath()
		if err != nil {
			return nil, err
		}
		socketPath = p
	}
	conn, err := dialMango(socketPath, 3*time.Second)
	if err != nil {
		return nil, fmt.Errorf("mango: %w", err)
	}
	var probe struct{}
	if err := conn.Query("get cursorpos", &probe); err != nil {
		return nil, fmt.Errorf("mango: validate connection: %w", err)
	}
	return &Mango{socketPath: socketPath}, nil
}

func (m *Mango) SocketPath() string { return m.socketPath }

func (m *Mango) Close() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.closed = true
	if m.watch != nil {
		m.watch.Close()
		m.watch = nil
	}
	if m.conn != nil {
		err := m.conn.Close()
		m.conn = nil
		return err
	}
	return nil
}

func (m *Mango) acquire() (*mmsgConn, error) {
	m.mu.Lock()
	if m.closed {
		m.mu.Unlock()
		return nil, fmt.Errorf("mango: connection closed")
	}
	socketPath := m.socketPath
	m.mu.Unlock()
	if socketPath == "" {
		return nil, fmt.Errorf("mango: socket path is empty")
	}
	return dialMango(socketPath, 3*time.Second)
}

func (m *Mango) query(command string, out interface{}) error {
	conn, err := m.acquire()
	if err != nil {
		return err
	}
	return conn.Query(command, out)
}

func (m *Mango) dispatch(function string, args []string, clientID string) error {
	parts := make([]string, 0, len(args)+1)
	parts = append(parts, function)
	parts = append(parts, args...)
	payload := strings.Join(parts, ",")
	if clientID != "" {
		target, err := clientTarget(clientID)
		if err != nil {
			return err
		}
		payload += " " + target
	}
	conn, err := m.acquire()
	if err != nil {
		return err
	}
	return conn.Dispatch(payload)
}

func parseClientID(id string) (uint64, error) {
	if id == "" {
		return 0, fmt.Errorf("empty client id")
	}
	v, err := strconv.ParseUint(id, 10, 64)
	if err != nil {
		return 0, fmt.Errorf("invalid client id %q: %w", id, err)
	}
	return v, nil
}

func clientTarget(id string) (string, error) {
	if id == "" {
		return "", fmt.Errorf("client id required")
	}
	if _, err := parseClientID(id); err != nil {
		return "", err
	}
	return "client," + id, nil
}

func (m *Mango) queryClientState(id string) (*mangoClient, error) {
	if _, err := parseClientID(id); err != nil {
		return nil, err
	}
	var c mangoClient
	if err := m.query("get client "+id, &c); err != nil {
		return nil, err
	}
	return &c, nil
}
