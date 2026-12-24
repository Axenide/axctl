package server

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"sync"

	"axctl/pkg/applications"
	"axctl/pkg/config"
	"axctl/pkg/icons"
	"axctl/pkg/idle"
	"axctl/pkg/ipc"
	"axctl/pkg/keymon"
	"axctl/pkg/mpris"
	"axctl/pkg/notifications"
	"axctl/pkg/transport"
	"axctl/pkg/tray"
)

// keyMonitorBackend is the narrow port the server needs from keymon.
type keyMonitorBackend interface {
	Status() keymon.Status
	SetBinds(map[string]string)
}

type Server struct {
	// compositor is retained for descriptor/name queries and config handler
	// construction; day-to-day operations go through the narrow capability
	// fields below, derived from it at construction.
	compositor    ipc.Compositor
	windows       ipc.WindowManager
	workspaces    ipc.WorkspaceManager
	monitors      ipc.MonitorManager
	layouts       ipc.LayoutManager
	configs       ipc.ConfigManager
	sysManager    ipc.SystemManager
	events        ipc.EventSource
	capabilities  ipc.CapabilityProvider
	socketPath    string
	cache         *ipc.StateCache
	cfgState      *config.ConfigState
	apps          applicationCatalogBackend
	iconResolver  iconResolverBackend
	notifications notificationBackend
	tray          trayBackend
	keyMon        keyMonitorBackend
	clients       map[net.Conn]*eventClient
	clientsMu     sync.RWMutex
	idleMgr       *idle.IdleManager
	media         mediaPlayerClient
	mediaErr      error
	clipboard     *clipboardService
	clipboardErr  error

	mu           sync.RWMutex
	overviewOpen *bool
	servicesCtx  context.Context
	servicesStop context.CancelFunc
	appRevision  uint64
}

// eventClient is a subscribed connection with its own serialized outbound
// queue. A dedicated writer goroutine drains the queue so notifications
// reach the client in the order they were broadcast; writing directly from
// ephemeral goroutines let concurrent broadcasts race and deliver stale
// state dumps after fresh ones (e.g. an inverted overview_open).
type eventClient struct {
	conn net.Conn
	out  chan []byte
}

const eventClientQueueSize = 256

func (ec *eventClient) writeLoop() {
	for data := range ec.out {
		if _, err := ec.conn.Write(data); err != nil {
			return
		}
	}
}

// Options carries pre-built dependencies for NewWithOptions. A nil field
// means "construct the default" exactly as New historically did; a non-nil
// field is used as-is and its constructor (and warning) is skipped. The
// zero Options is therefore equivalent to New.
type Options struct {
	IdleManager   *idle.IdleManager
	DisableIdle   bool
	IconResolver  *icons.Resolver
	KeyMonitor    *keymon.Monitor
	Applications  *applications.Catalog
	Notifications *notifications.Service
	Tray          *tray.Service
	Media         mediaPlayerClient
	MediaErr      error
	HasMediaErr   bool
}

func New(c ipc.Compositor, path string) *Server {
	return NewWithOptions(c, path, nil)
}

// NewWithOptions constructs a Server, using any pre-built dependencies from
// opts and constructing the rest as before (degrading with a warning when a
// service cannot start, matching the historical New behavior).
func NewWithOptions(c ipc.Compositor, path string, opts *Options) *Server {
	if opts == nil {
		opts = &Options{}
	}
	var idleMgr *idle.IdleManager
	if opts.IdleManager != nil {
		idleMgr = opts.IdleManager
	} else if !opts.DisableIdle {
		var err error
		idleMgr, err = idle.NewIdleManager()
		if err != nil {
			fmt.Printf("Warning: Failed to initialize Wayland Idle Manager: %v\n", err)
		}
	}

	servicesCtx, servicesStop := context.WithCancel(context.Background())
	iconResolver := opts.IconResolver
	if iconResolver == nil {
		iconResolver = icons.NewResolver()
	}
	keyMon := opts.KeyMonitor
	if keyMon == nil {
		keyMon = keymon.NewMonitor()
	}
	s := &Server{
		compositor:   c,
		socketPath:   path,
		cache:        ipc.NewStateCache(),
		cfgState:     config.NewConfigState(),
		iconResolver: iconResolver,
		keyMon:       keyMon,
		clients:      make(map[net.Conn]*eventClient),
		idleMgr:      idleMgr,
		servicesCtx:  servicesCtx,
		servicesStop: servicesStop,
	}
	if c != nil {
		s.windows = c
		s.workspaces = c
		s.monitors = c
		s.layouts = c
		s.configs = c
		s.sysManager = c
		s.events = c
		s.capabilities = c
	}
	apps := opts.Applications
	if apps == nil {
		var appsErr error
		apps, appsErr = applications.NewCatalog()
		if appsErr != nil {
			fmt.Printf("Warning: Failed to initialize application catalog: %v\n", appsErr)
		}
	}
	if apps != nil {
		s.apps = apps
		if watchErr := apps.StartWatching(servicesCtx, func([]applications.Entry) {
			s.mu.Lock()
			s.appRevision++
			revision := s.appRevision
			s.mu.Unlock()
			s.broadcastStandaloneEvent("Event.ApplicationsChanged", map[string]uint64{"revision": revision})
		}); watchErr != nil {
			fmt.Printf("Warning: Failed to watch application entries: %v\n", watchErr)
		}
	}
	if opts.Notifications != nil {
		s.notifications = opts.Notifications
	} else if service, serviceErr := notifications.New(); serviceErr == nil {
		s.notifications = service
	} else {
		fmt.Printf("Warning: Failed to initialize notification service: %v\n", serviceErr)
	}
	if opts.Tray != nil {
		s.tray = opts.Tray
	} else if service, serviceErr := tray.New(); serviceErr == nil {
		s.tray = service
	} else {
		fmt.Printf("Warning: Failed to initialize tray service: %v\n", serviceErr)
	}
	if opts.Media != nil {
		s.media = opts.Media
		s.mediaErr = opts.MediaErr
	} else if opts.HasMediaErr {
		s.mediaErr = opts.MediaErr
	} else if client, err := mpris.Connect(); err == nil {
		s.media = client
	} else {
		s.mediaErr = err
	}
	if idleMgr != nil {
		idleMgr.SetIdleMonitorCallback(s.handleIdleMonitorChanged)
	}
	if s.isMango() {
		s.cfgState.Seed(ipc.ConfigUniversal{})
	}
	if c != nil {
		s.initCache()
		go s.watchEvents()
	}
	return s
}

func (s *Server) Close() {
	if s.servicesStop != nil {
		s.servicesStop()
	}
	if s.idleMgr != nil {
		_ = s.idleMgr.Close()
	}
	if s.notifications != nil {
		_ = s.notifications.Close()
	}
	if s.tray != nil {
		_ = s.tray.Close()
	}
	if s.media != nil {
		_ = s.media.Close()
	}
	if s.clipboard != nil {
		s.clipboard.close()
	}
}

func (s *Server) StartServices() {
	if s.notifications != nil {
		events, cancel := s.notifications.Subscribe()
		if err := s.notifications.Start(); err != nil {
			fmt.Printf("Warning: Notification D-Bus service: %v\n", err)
		}
		go func() {
			defer cancel()
			for {
				select {
				case <-s.servicesCtx.Done():
					return
				case event, ok := <-events:
					if !ok {
						return
					}
					method := map[string]string{
						"received":        "Event.NotificationReceived",
						"action-invoked":  "Event.NotificationActionInvoked",
						"closed":          "Event.NotificationClosed",
						"deleted":         "Event.NotificationDeleted",
						"history-cleared": "Event.NotificationHistoryCleared",
						"dnd-changed":     "Event.NotificationDNDChanged",
					}[event.Type]
					if method != "" {
						s.broadcastStandaloneEvent(method, event)
					}
				}
			}
		}()
	}
	if s.tray != nil {
		events, cancel := s.tray.Subscribe()
		if err := s.tray.Start(); err != nil {
			fmt.Printf("Warning: StatusNotifier tray service: %v\n", err)
		}
		go func() {
			defer cancel()
			for {
				select {
				case <-s.servicesCtx.Done():
					return
				case event, ok := <-events:
					if !ok {
						return
					}
					method := "Event.TrayChanged"
					if event.Type == "removed" {
						method = "Event.TrayItemRemoved"
					}
					s.broadcastStandaloneEvent(method, event)
				}
			}
		}()
	}
	s.startMediaEvents()
}

func (s *Server) initCache() {
	w, err := s.windows.ListWindows()
	if err == nil {
		s.cache.SetWindows(w)
	}

	if activeID, err := s.windows.ActiveWindow(); err == nil && activeID != "" {
		s.cache.MarkWindowFocused(activeID)
	}

	ws, err := s.workspaces.ListWorkspaces()
	if err == nil {
		s.cache.SetWorkspaces(ws)
	}

	m, err := s.monitors.ListMonitors()
	if err == nil {
		s.cache.SetMonitors(m)
	}
}

// SeedConfigState loads the last applied config payload into the cache so
// partial updates (Config.Set, Config.KeybindsBatch) can regenerate the
// generated file. The daemon calls it after applying the TOML at startup
// and on reload.
func (s *Server) SeedConfigState(payload ipc.ConfigUniversal) {
	s.cfgState.Seed(payload)
	s.syncKeyMonitor()
}

// syncKeyMonitor re-registers the modifier-alone binds (e.g. Super_L with
// SUPER) from the cached config payload. The keymon evdev monitor is only
// used on niri, which cannot express "released alone" natively — Hyprland
// and MangoWC handle those binds themselves through their release-based
// bind variants, so nothing is registered here there.
func (s *Server) syncKeyMonitor() {
	if !s.isNiri() {
		s.keyMon.SetBinds(map[string]string{})
		return
	}
	payload, ok := s.cfgState.Current()
	if !ok {
		s.keyMon.SetBinds(map[string]string{})
		return
	}
	s.keyMon.SetBinds(config.KeymonBindsFromPayload(payload))
}

func (s *Server) isNiri() bool {
	return ipc.BackendNameOf(s.compositor) == "niri"
}

func (s *Server) isMango() bool {
	return ipc.BackendNameOf(s.compositor) == "mango"
}

func isCachedAppearanceKey(key string) bool {
	var appearance ipc.ConfigAppearance
	_, ok := ipc.GetAppearanceKey(&appearance, key)
	return ok
}

// mergeKeybindsPayload applies a batch keybinds payload to the cached
// config state without touching the compositor, so partial updates keep
// the state keymon syncs from in step with runtime changes.
func (s *Server) mergeKeybindsPayload(jsonPayload string) error {
	var payload ipc.BatchKeybindsPayload
	if err := json.Unmarshal([]byte(jsonPayload), &payload); err != nil {
		return err
	}
	_, err := s.cfgState.ApplyKeybinds(payload)
	return err
}

// applyGeneratedConfig regenerates the compositor-specific generated config
// from a planned payload and reloads the active compositor. The plan is
// committed to the cache (and keymon resynced) only after the handler has
// written the files and reloaded successfully, so a failed apply leaves
// the cached state matching the last good config. Mutate closures must use
// the Plan* methods; committing variants remain for cache-only merges
// (mergeKeybindsPayload, modifier-self binds).
func (s *Server) applyGeneratedConfig(mutate func(state *config.ConfigState) (ipc.ConfigUniversal, error)) error {
	payload, err := mutate(s.cfgState)
	if err != nil {
		return err
	}
	if err := config.NewConfigHandler(s.compositor).ApplyConfig(payload); err != nil {
		return err
	}
	s.cfgState.Commit(payload)
	s.syncKeyMonitor()
	return nil
}

func (s *Server) listLayouts() (ipc.Layouts, error) {
	items, err := s.layouts.ListLayouts()
	if err != nil {
		return ipc.Layouts{}, err
	}
	if items == nil {
		items = []ipc.Layout{}
	}
	active := ""
	source := ipc.LayoutSourceDynamic
	for i, item := range items {
		if item.Current {
			active = item.Name
			items[i] = item
		}
		if item.Source == ipc.LayoutSourceStatic {
			source = ipc.LayoutSourceStatic
		}
	}
	return ipc.Layouts{
		Items:      items,
		Active:     active,
		Compositor: s.compositorName(),
		Source:     source,
	}, nil
}

func (s *Server) currentLayout() (ipc.Layout, error) {
	items, err := s.layouts.ListLayouts()
	if err != nil {
		return ipc.Layout{}, err
	}
	for _, item := range items {
		if item.Current {
			return item, nil
		}
	}
	if len(items) > 0 {
		return items[0], nil
	}
	return ipc.Layout{}, fmt.Errorf("no layouts available")
}

func (s *Server) cycleLayout(direction int, wrap *bool) (ipc.Layout, error) {
	items, err := s.layouts.ListLayouts()
	if err != nil {
		return ipc.Layout{}, err
	}
	if len(items) == 0 {
		return ipc.Layout{}, fmt.Errorf("no layouts available")
	}
	currentIdx := -1
	for i, item := range items {
		if item.Current {
			currentIdx = i
			break
		}
	}
	doWrap := true
	if wrap != nil {
		doWrap = *wrap
	}
	nextIdx := currentIdx + direction
	if nextIdx < 0 {
		if doWrap {
			nextIdx = len(items) - 1
		} else {
			return items[currentIdx], nil
		}
	}
	if nextIdx >= len(items) {
		if doWrap {
			nextIdx = 0
		} else {
			return items[currentIdx], nil
		}
	}
	target := items[nextIdx]
	if err := s.layouts.SetLayout(target.Name); err != nil {
		return ipc.Layout{}, err
	}
	for i := range items {
		items[i].Current = items[i].Name == target.Name
	}
	return target, nil
}

func layoutExists(items []ipc.Layout, name string) bool {
	for _, item := range items {
		if item.Name == name {
			return true
		}
	}
	return false
}

func (s *Server) compositorName() string {
	return ipc.BackendNameOf(s.compositor)
}

func (s *Server) Start() error {
	_ = os.Remove(s.socketPath)
	l, err := net.Listen("unix", s.socketPath)
	if err != nil {
		return err
	}
	defer l.Close()

	for {
		conn, err := l.Accept()
		if err != nil {
			continue
		}
		go s.handleConnection(conn)
	}
}

func (s *Server) resolveID(id string) (string, error) {
	if id != "" {
		return id, nil
	}
	if s.compositor == nil {
		return "", fmt.Errorf("no supported compositor is available")
	}
	return s.windows.ActiveWindow()
}

func (s *Server) handleConnection(conn net.Conn) {
	defer conn.Close()
	if err := transport.VerifyPeerUID(conn); err != nil {
		fmt.Printf("[axctl] rejected connection: %v\n", err)
		return
	}
	defer func() {
		s.clientsMu.Lock()
		if ec, ok := s.clients[conn]; ok {
			close(ec.out)
			delete(s.clients, conn)
		}
		s.clientsMu.Unlock()
	}()

	dec := newRequestDecoder(conn, maxRequestBytes)
	enc := json.NewEncoder(conn)

	for {
		var req Request
		if err := dec.Decode(&req); err != nil {
			return
		}

		resp := Response{ID: req.ID}
		if s.compositor == nil && methodRequiresCompositor(req.Method) {
			resp.Error = "no supported compositor is available"
			if err := enc.Encode(resp); err != nil {
				return
			}
			continue
		}

		result, err, handled, startSubscription := s.dispatchRequest(req)
		if !handled {
			resp.Error = "method not found"
		}

		if err != nil {
			resp.Error = err.Error()
		} else if result != nil {
			resp.Result = result
		} else {
			resp.Result = "ok"
		}

		if err := enc.Encode(resp); err != nil {
			return
		}
		if startSubscription {
			s.startSubscription(conn)
			for {
				var ignored json.RawMessage
				if err := dec.Decode(&ignored); err != nil {
					return
				}
			}
		}
	}
}
