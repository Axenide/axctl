package notifications

import (
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/godbus/dbus/v5"
	"github.com/godbus/dbus/v5/introspect"
)

const (
	serviceName  = "org.freedesktop.Notifications"
	objectPath   = dbus.ObjectPath("/org/freedesktop/Notifications")
	interfaceID  = "org.freedesktop.Notifications"
	maxImageSize = 32 * 1024 * 1024
	maxHistory   = 1000
)

type Action struct {
	ID    string `json:"identifier"`
	Label string `json:"text"`
}

type Notification struct {
	ID              uint32   `json:"id"`
	AppName         string   `json:"appName"`
	AppIcon         string   `json:"appIcon,omitempty"`
	Summary         string   `json:"summary"`
	Body            string   `json:"body"`
	Image           string   `json:"image,omitempty"`
	Actions         []Action `json:"actions,omitempty"`
	Urgency         uint8    `json:"urgency"`
	Category        string   `json:"category,omitempty"`
	DesktopEntry    string   `json:"desktopEntry,omitempty"`
	ReplaceKey      string   `json:"replaceKey,omitempty"`
	OwnerToken      string   `json:"ownerToken,omitempty"`
	HistoryPriority int      `json:"historyPriority,omitempty"`
	Time            int64    `json:"time"`
	Timeout         int32    `json:"timeout"`
	Resident        bool     `json:"resident,omitempty"`
	Transient       bool     `json:"transient,omitempty"`
	Popup           bool     `json:"popup"`
}

type Event struct {
	Type         string       `json:"type"`
	Notification Notification `json:"notification"`
	ActionID     string       `json:"actionId,omitempty"`
	Reason       uint32       `json:"reason,omitempty"`
}

type Service struct {
	mu        sync.RWMutex
	conn      *dbus.Conn
	status    string
	statePath string
	imageDir  string
	active    map[uint32]Notification
	history   []Notification
	timers    map[uint32]*time.Timer
	deadlines map[uint32]time.Time
	remaining map[uint32]time.Duration
	listeners map[chan Event]struct{}
	nextID    uint32
	dnd       bool
	closed    bool
}

type imageData struct {
	Width         int32
	Height        int32
	RowStride     int32
	HasAlpha      bool
	BitsPerSample int32
	Channels      int32
	Data          []byte
}

func New() (*Service, error) {
	stateHome := os.Getenv("XDG_STATE_HOME")
	cacheHome := os.Getenv("XDG_CACHE_HOME")
	home, err := os.UserHomeDir()
	if err != nil {
		return nil, err
	}
	if stateHome == "" {
		stateHome = filepath.Join(home, ".local", "state")
	}
	if cacheHome == "" {
		cacheHome = filepath.Join(home, ".cache")
	}
	s := &Service{
		statePath: filepath.Join(stateHome, "axctl", "notifications.json"),
		imageDir:  filepath.Join(cacheHome, "axctl", "notifications", "images"),
		active:    make(map[uint32]Notification),
		timers:    make(map[uint32]*time.Timer),
		deadlines: make(map[uint32]time.Time),
		remaining: make(map[uint32]time.Duration),
		listeners: make(map[chan Event]struct{}),
		nextID:    1,
		status:    "stopped",
	}
	if err := s.load(); err != nil {
		return nil, err
	}
	return s, nil
}

func (s *Service) Start() error {
	if os.Getenv("AXCTL_NOTIFICATIONS") == "0" {
		s.mu.Lock()
		s.status = "disabled"
		s.mu.Unlock()
		return nil
	}
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	reply, err := conn.RequestName(serviceName, dbus.NameFlagDoNotQueue)
	if err != nil {
		conn.Close()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	if reply != dbus.RequestNameReplyPrimaryOwner {
		conn.Close()
		err = fmt.Errorf("D-Bus name %s is already owned", serviceName)
		s.setStatus("conflict: " + err.Error())
		return err
	}
	if err := conn.Export(s, objectPath, interfaceID); err != nil {
		_, _ = conn.ReleaseName(serviceName)
		conn.Close()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	introspection := introspect.NewIntrospectable(&introspect.Node{
		Name: string(objectPath),
		Interfaces: []introspect.Interface{{
			Name:    interfaceID,
			Methods: introspect.Methods(s),
			Signals: []introspect.Signal{
				{Name: "ActionInvoked", Args: []introspect.Arg{{Name: "id", Type: "u"}, {Name: "action_key", Type: "s"}}},
				{Name: "NotificationClosed", Args: []introspect.Arg{{Name: "id", Type: "u"}, {Name: "reason", Type: "u"}}},
			},
		}},
	})
	if err := conn.Export(introspection, objectPath, "org.freedesktop.DBus.Introspectable"); err != nil {
		conn.Export(nil, objectPath, interfaceID)
		_, _ = conn.ReleaseName(serviceName)
		conn.Close()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	s.mu.Lock()
	s.conn = conn
	s.status = "available"
	s.mu.Unlock()
	return nil
}

func (s *Service) Close() error {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	for _, timer := range s.timers {
		timer.Stop()
	}
	s.timers = make(map[uint32]*time.Timer)
	conn := s.conn
	s.conn = nil
	for listener := range s.listeners {
		close(listener)
		delete(s.listeners, listener)
	}
	s.mu.Unlock()
	if conn == nil {
		return nil
	}
	_, releaseErr := conn.ReleaseName(serviceName)
	closeErr := conn.Close()
	if releaseErr != nil {
		return releaseErr
	}
	return closeErr
}
