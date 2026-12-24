package tray

import (
	"fmt"
	"os"
	"path/filepath"
	"sync"

	"github.com/godbus/dbus/v5"
	"github.com/godbus/dbus/v5/prop"
)

const (
	watcherName      = "org.kde.StatusNotifierWatcher"
	watcherPath      = dbus.ObjectPath("/StatusNotifierWatcher")
	watcherInterface = "org.kde.StatusNotifierWatcher"
	itemInterface    = "org.kde.StatusNotifierItem"
	menuInterface    = "com.canonical.dbusmenu"
)

type Item struct {
	ID           string `json:"id"`
	Service      string `json:"service"`
	ObjectPath   string `json:"objectPath"`
	Category     string `json:"category"`
	Title        string `json:"title"`
	Status       string `json:"status"`
	IconName     string `json:"iconName,omitempty"`
	IconPath     string `json:"iconPath,omitempty"`
	OverlayIcon  string `json:"overlayIcon,omitempty"`
	ToolTipTitle string `json:"toolTipTitle,omitempty"`
	ToolTip      string `json:"toolTip,omitempty"`
	Menu         string `json:"menu,omitempty"`
	ItemIsMenu   bool   `json:"itemIsMenu"`
}

type Event struct {
	Type  string `json:"type"`
	ID    string `json:"id,omitempty"`
	Items []Item `json:"items,omitempty"`
}

type ItemRef struct {
	Service string          `json:"service"`
	Owner   string          `json:"owner"`
	Path    dbus.ObjectPath `json:"path"`
}

type IconPixmap struct {
	Width  int32
	Height int32
	Data   []byte
}

type tooltip struct {
	IconName string
	IconData []IconPixmap
	Title    string
	Text     string
}

type MenuItem struct {
	ID          int32      `json:"id"`
	Label       string     `json:"label,omitempty"`
	Enabled     bool       `json:"enabled"`
	Visible     bool       `json:"visible"`
	IconName    string     `json:"iconName,omitempty"`
	IconData    string     `json:"iconData,omitempty"`
	Type        string     `json:"type,omitempty"`
	ToggleType  string     `json:"toggleType,omitempty"`
	ToggleState int32      `json:"toggleState,omitempty"`
	Children    []MenuItem `json:"children,omitempty"`
}

type menuNode struct {
	ID         int32
	Properties map[string]dbus.Variant
	Children   []dbus.Variant
}

type Service struct {
	mu           sync.RWMutex
	persistMu    sync.Mutex
	conn         *dbus.Conn
	properties   *prop.Properties
	ownsWatcher  bool
	watcherOwner string
	status       string
	items        map[string]Item
	refs         map[string]ItemRef
	hosts        map[string]struct{}
	listeners    map[chan Event]struct{}
	stop         chan struct{}
	closed       bool
	cacheDir     string
	statePath    string
}

func New() (*Service, error) {
	cacheHome := os.Getenv("XDG_CACHE_HOME")
	if cacheHome == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return nil, err
		}
		cacheHome = filepath.Join(home, ".cache")
	}
	cacheDir := filepath.Join(cacheHome, "axctl", "tray")
	statePath := filepath.Join(cacheDir, "registrations.json")
	if runtimeDir := os.Getenv("XDG_RUNTIME_DIR"); runtimeDir != "" {
		statePath = filepath.Join(runtimeDir, "axctl", "tray-items.json")
	}
	return &Service{
		status:    "stopped",
		items:     make(map[string]Item),
		refs:      make(map[string]ItemRef),
		hosts:     make(map[string]struct{}),
		listeners: make(map[chan Event]struct{}),
		stop:      make(chan struct{}),
		cacheDir:  cacheDir,
		statePath: statePath,
	}, nil
}

func (s *Service) Start() error {
	if os.Getenv("AXCTL_TRAY") == "0" {
		s.setStatus("disabled")
		return nil
	}
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	props, err := s.exportWatcher(conn)
	if err != nil {
		conn.Close()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	ch := make(chan *dbus.Signal, 128)
	conn.Signal(ch)
	if err := conn.AddMatchSignal(
		dbus.WithMatchInterface("org.freedesktop.DBus"),
		dbus.WithMatchMember("NameOwnerChanged"),
	); err != nil {
		conn.RemoveSignal(ch)
		s.unexportWatcher(conn)
		conn.Close()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	s.mu.Lock()
	s.conn = conn
	s.properties = props
	s.mu.Unlock()
	reply, err := conn.RequestName(watcherName, dbus.NameFlagDoNotQueue)
	if err != nil {
		conn.RemoveSignal(ch)
		s.unexportWatcher(conn)
		conn.Close()
		s.mu.Lock()
		s.conn = nil
		s.properties = nil
		s.mu.Unlock()
		s.setStatus("unavailable: " + err.Error())
		return err
	}
	if reply != dbus.RequestNameReplyPrimaryOwner {
		owner, ownerErr := s.nameOwner(watcherName)
		if ownerErr != nil || owner == "" {
			conn.RemoveSignal(ch)
			s.unexportWatcher(conn)
			conn.Close()
			s.mu.Lock()
			s.conn = nil
			s.properties = nil
			s.mu.Unlock()
			if ownerErr != nil {
				err = ownerErr
			} else {
				err = fmt.Errorf("D-Bus name %s has no owner", watcherName)
			}
			s.setStatus("conflict: " + err.Error())
			return err
		}
		if matchErr := s.watchWatcher(owner); matchErr != nil {
			fmt.Fprintf(os.Stderr, "[tray] watch existing watcher: %v\n", matchErr)
		}
		s.mu.Lock()
		s.watcherOwner = owner
		s.status = "available"
		s.mu.Unlock()
		go s.signalLoop(ch)
		s.registerAsHost(owner)
		s.syncWatcherItems(owner)
		go s.rescanInBackground()
		return nil
	}
	s.mu.Lock()
	s.ownsWatcher = true
	s.watcherOwner = string(conn.Names()[0])
	s.status = "available"
	s.mu.Unlock()
	go s.signalLoop(ch)
	s.registerAsHost(watcherName)
	s.restoreItems()
	go s.rescanInBackground()
	return nil
}
