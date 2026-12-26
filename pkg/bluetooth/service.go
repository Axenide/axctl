package bluetooth

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
)

const pairingTimeout = 3 * time.Minute

type Options struct {
	Disabled        bool
	AgentCapability string
	Backend         Backend
}

type replyResult struct {
	pincode string
	passkey uint32
	accept  bool
	err     error
}

type pendingPrompt struct {
	prompt  PairingPrompt
	reply   chan replyResult
	seq     int
	display bool
	key     string
	timer   *time.Timer
}

type Service struct {
	mu              sync.Mutex
	backend         Backend
	disabled        bool
	onEvent         func(Event)
	agentCapability string
	startCtx        context.Context
	startStop       context.CancelFunc
	started         bool
	closed          bool

	discMu      sync.Mutex
	discoveries map[string]struct{}

	promptMu      sync.Mutex
	pending       map[string]*pendingPrompt
	display       map[string]string
	nextPrompt    int
	promptsClosed bool
}

func NewService(opts *Options) *Service {
	if opts == nil {
		opts = &Options{}
	}
	capability, err := sanitizeCapability(opts.AgentCapability)
	if err != nil {
		capability = capKeyboardDisplay
	}
	s := &Service{
		backend:         opts.Backend,
		agentCapability: capability,
		discoveries:     map[string]struct{}{},
		pending:         map[string]*pendingPrompt{},
		display:         map[string]string{},
	}
	if opts.Disabled || envDisabled() {
		s.disabled = true
		return s
	}
	if s.backend == nil {
		s.backend = newBluezBackend()
	}
	if ab, ok := s.backend.(agentBackend); ok {
		ab.SetAgentHandler(s, capability)
	}
	return s
}

func envDisabled() bool {
	switch strings.ToLower(strings.TrimSpace(os.Getenv("AXCTL_BLUETOOTH"))) {
	case "0", "off", "false", "no":
		return true
	}
	return false
}

func (s *Service) Disabled() bool { return s.disabled }

func (s *Service) backendName() string {
	if s.backend != nil {
		return s.backend.Name()
	}
	return "bluez"
}

func (s *Service) agentCapabilityValue() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.agentCapability
}

func (s *Service) SetOnEvent(fn func(Event)) {
	s.mu.Lock()
	s.onEvent = fn
	s.mu.Unlock()
}

func (s *Service) emit(ev Event) {
	s.mu.Lock()
	fn := s.onEvent
	s.mu.Unlock()
	if ev.Backend == "" {
		ev.Backend = s.backendName()
	}
	if fn != nil {
		fn(ev)
	}
}

func (s *Service) requireEnabled() error {
	if s.disabled {
		return fmt.Errorf("%w: bluetooth service disabled", ErrUnavailable)
	}
	return nil
}

func (s *Service) Start(ctx context.Context) {
	if s.disabled {
		return
	}
	s.mu.Lock()
	if s.started || s.closed {
		s.mu.Unlock()
		return
	}
	child, cancel := context.WithCancel(ctx)
	s.startCtx = child
	s.startStop = cancel
	s.started = true
	s.mu.Unlock()
	if wb, ok := s.backend.(watchBackend); ok {
		go s.watchLoop(child, wb)
	}
}

func (s *Service) watchLoop(ctx context.Context, wb watchBackend) {
	backoff := time.Second
	for {
		_ = wb.Watch(ctx, s.emit)
		if ctx.Err() != nil {
			return
		}
		s.emit(Event{Type: "service-changed", Reason: "watch-ended"})
		select {
		case <-ctx.Done():
			return
		case <-time.After(backoff):
		}
		backoff *= 2
		if backoff > 30*time.Second {
			backoff = 30 * time.Second
		}
	}
}

func (s *Service) Close() error {
	if s.disabled {
		return nil
	}
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	stop := s.startStop
	s.startStop = nil
	s.mu.Unlock()
	if stop != nil {
		stop()
	}
	s.promptMu.Lock()
	s.promptsClosed = true
	s.promptMu.Unlock()
	s.failAllPending("service-closed", fmt.Errorf("%w: bluetooth service closed", ErrCanceled))
	var firstErr error
	s.discMu.Lock()
	ids := make([]string, 0, len(s.discoveries))
	for id := range s.discoveries {
		ids = append(ids, id)
	}
	s.discoveries = map[string]struct{}{}
	s.discMu.Unlock()
	if ac, ok := s.backend.(adapterController); ok {
		sort.Strings(ids)
		for _, id := range ids {
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			err := ac.StopDiscovery(ctx, id)
			cancel()
			if err != nil && firstErr == nil {
				firstErr = err
			}
		}
	}
	if ab, ok := s.backend.(agentBackend); ok {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		err := ab.StopAgent(ctx)
		cancel()
		if err != nil && firstErr == nil {
			firstErr = err
		}
	}
	if c, ok := s.backend.(io.Closer); ok {
		if err := c.Close(); err != nil && firstErr == nil {
			firstErr = err
		}
	}
	return firstErr
}

func (s *Service) SetAgentCapability(ctx context.Context, capability string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	normalized, err := sanitizeCapability(capability)
	if err != nil {
		return err
	}
	s.mu.Lock()
	s.agentCapability = normalized
	s.mu.Unlock()
	if ab, ok := s.backend.(agentBackend); ok {
		return ab.SetAgentCapability(ctx, normalized)
	}
	return nil
}

func (s *Service) fetchSnapshot(ctx context.Context) (*Snapshot, error) {
	if s.backend == nil {
		return nil, fmt.Errorf("%w: no bluetooth backend configured", ErrUnavailable)
	}
	sb, ok := s.backend.(snapshotBackend)
	if !ok {
		return nil, fmt.Errorf("%w: backend %q cannot provide bluetooth snapshot", ErrUnsupported, s.backend.Name())
	}
	snap, err := sb.Snapshot(ctx)
	if err != nil {
		return nil, err
	}
	if snap == nil {
		snap = &Snapshot{Adapters: []Adapter{}, Devices: []Device{}}
	}
	return snap, nil
}

func resolveAdapter(snap *Snapshot, param string) (Adapter, error) {
	if snap == nil || len(snap.Adapters) == 0 {
		return Adapter{}, fmt.Errorf("%w: no bluetooth adapters available", ErrUnavailable)
	}
	param = strings.TrimSpace(param)
	if param == "" {
		if len(snap.Adapters) == 1 {
			return snap.Adapters[0], nil
		}
		ids := make([]string, 0, len(snap.Adapters))
		for _, a := range snap.Adapters {
			ids = append(ids, a.ID)
		}
		return Adapter{}, fmt.Errorf("%w: multiple bluetooth adapters (%s); specify adapter", ErrInvalidArgument, strings.Join(ids, ", "))
	}
	for _, a := range snap.Adapters {
		if strings.EqualFold(a.ID, param) || strings.EqualFold(a.Path, param) || (a.Address != "" && strings.EqualFold(a.Address, param)) || strings.EqualFold(a.ID, adapterIDFromPath(param)) {
			return a, nil
		}
	}
	return Adapter{}, fmt.Errorf("%w: bluetooth adapter %q", ErrNotFound, param)
}

func resolveDevice(snap *Snapshot, adapterParam, deviceParam string) (Adapter, Device, error) {
	deviceParam = strings.TrimSpace(deviceParam)
	if deviceParam == "" {
		return Adapter{}, Device{}, fmt.Errorf("%w: device is required", ErrInvalidArgument)
	}
	adapterParam = strings.TrimSpace(adapterParam)
	address := ""
	pathAdapter := ""
	if strings.HasPrefix(deviceParam, "/") {
		address = addressFromPath(deviceParam)
		pathAdapter = adapterIDFromPath(deviceParam)
	} else if idx := strings.Index(deviceParam, "/"); idx >= 0 {
		pathAdapter = strings.TrimSpace(deviceParam[:idx])
		address = strings.TrimSpace(deviceParam[idx+1:])
	} else {
		address = deviceParam
	}
	if address == "" {
		return Adapter{}, Device{}, fmt.Errorf("%w: invalid device %q", ErrInvalidArgument, deviceParam)
	}
	constraint := ""
	if adapterParam != "" && pathAdapter != "" {
		a1, err := resolveAdapter(snap, adapterParam)
		if err != nil {
			return Adapter{}, Device{}, err
		}
		a2, err := resolveAdapter(snap, pathAdapter)
		if err != nil {
			return Adapter{}, Device{}, err
		}
		if a1.ID != a2.ID {
			return Adapter{}, Device{}, fmt.Errorf("%w: device %q is on adapter %s, not %s", ErrInvalidArgument, deviceParam, a2.ID, a1.ID)
		}
		constraint = a1.ID
	} else if adapterParam != "" {
		a, err := resolveAdapter(snap, adapterParam)
		if err != nil {
			return Adapter{}, Device{}, err
		}
		constraint = a.ID
	} else if pathAdapter != "" {
		a, err := resolveAdapter(snap, pathAdapter)
		if err != nil {
			return Adapter{}, Device{}, err
		}
		constraint = a.ID
	}
	var matches []Device
	for _, d := range snap.Devices {
		if !strings.EqualFold(d.Address, address) {
			continue
		}
		if constraint != "" && d.Adapter != constraint {
			continue
		}
		matches = append(matches, d)
	}
	if len(matches) == 0 {
		for _, d := range snap.Devices {
			if constraint != "" && d.Adapter != constraint {
				continue
			}
			if d.ID == deviceParam || d.Path == deviceParam {
				matches = append(matches, d)
			}
		}
	}
	if len(matches) == 0 {
		return Adapter{}, Device{}, fmt.Errorf("%w: bluetooth device %q", ErrNotFound, deviceParam)
	}
	if len(matches) > 1 {
		ids := make([]string, 0, len(matches))
		for _, d := range matches {
			ids = append(ids, d.Adapter)
		}
		return Adapter{}, Device{}, fmt.Errorf("%w: device %s found on multiple adapters (%s); specify adapter", ErrInvalidArgument, strings.ToUpper(address), strings.Join(ids, ", "))
	}
	dev := matches[0]
	ad, err := resolveAdapter(snap, dev.Adapter)
	if err != nil {
		if errors.Is(err, ErrNotFound) {
			return Adapter{ID: dev.Adapter}, dev, nil
		}
		return Adapter{}, Device{}, err
	}
	return ad, dev, nil
}

func (s *Service) resolveDeviceOp(ctx context.Context, adapterParam, deviceParam string) (Adapter, Device, error) {
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return Adapter{}, Device{}, err
	}
	return resolveDevice(snap, adapterParam, deviceParam)
}

func (s *Service) agentRegistered() bool {
	if ab, ok := s.backend.(agentBackend); ok {
		return ab.AgentRegistered()
	}
	return false
}

func (s *Service) Status(ctx context.Context) (Status, error) {
	name := s.backendName()
	st := Status{
		Backend:         name,
		AgentCapability: s.agentCapabilityValue(),
		Adapters:        []Adapter{},
		Backends:        []BackendStatus{{Name: name}},
	}
	if s.disabled {
		st.State = "disabled"
		st.Disabled = true
		st.Backends[0].Detail = "bluetooth service disabled"
		return st, nil
	}
	st.AgentRegistered = s.agentRegistered()
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		st.State = "unavailable"
		st.Detail = err.Error()
		st.Backends[0].Detail = err.Error()
		return st, nil
	}
	st.State = "available"
	st.Backends[0].Available = true
	if len(snap.Adapters) > 0 {
		st.Adapters = append([]Adapter{}, snap.Adapters...)
	}
	return st, nil
}

func (s *Service) Capabilities(ctx context.Context) (Capabilities, error) {
	name := s.backendName()
	caps := Capabilities{
		Backend:         name,
		AgentCapability: s.agentCapabilityValue(),
		Backends:        []BackendStatus{{Name: name}},
	}
	if s.disabled {
		caps.Backends[0].Detail = "bluetooth service disabled"
		return caps, nil
	}
	if _, err := s.fetchSnapshot(ctx); err != nil {
		caps.Backends[0].Detail = err.Error()
		return caps, nil
	}
	caps.Backends[0].Available = true
	caps.MultiAdapter = true
	if _, ok := s.backend.(adapterController); ok {
		caps.Discovery = true
	}
	if _, ok := s.backend.(agentBackend); ok {
		caps.PairingAgent = true
	}
	if _, ok := s.backend.(deviceController); ok {
		caps.Connect = true
		caps.Profiles = true
	}
	if _, ok := s.backend.(snapshotBackend); ok {
		caps.Battery = true
	}
	return caps, nil
}

func (s *Service) Adapters(ctx context.Context) ([]Adapter, error) {
	if err := s.requireEnabled(); err != nil {
		return nil, err
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return nil, err
	}
	out := make([]Adapter, len(snap.Adapters))
	copy(out, snap.Adapters)
	return out, nil
}

func (s *Service) AdapterSet(ctx context.Context, req AdapterSetRequest) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	if req.Alias == nil && req.Powered == nil && req.Discoverable == nil && req.Pairable == nil && req.Connectable == nil && req.DiscoverableTimeout == nil && req.PairableTimeout == nil {
		return fmt.Errorf("%w: no adapter fields to set", ErrInvalidArgument)
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return err
	}
	ad, err := resolveAdapter(snap, req.Adapter)
	if err != nil {
		return err
	}
	ac, ok := s.backend.(adapterController)
	if !ok {
		return fmt.Errorf("%w: backend %q cannot control adapters", ErrUnsupported, s.backendName())
	}
	return ac.SetAdapter(ctx, ad.ID, req)
}

func (s *Service) DiscoveryFilters(ctx context.Context, adapter string) ([]string, error) {
	if err := s.requireEnabled(); err != nil {
		return nil, err
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return nil, err
	}
	ad, err := resolveAdapter(snap, adapter)
	if err != nil {
		return nil, err
	}
	ac, ok := s.backend.(adapterController)
	if !ok {
		return nil, fmt.Errorf("%w: backend %q cannot control adapters", ErrUnsupported, s.backendName())
	}
	filters, err := ac.DiscoveryFilters(ctx, ad.ID)
	if err != nil {
		return nil, err
	}
	if filters == nil {
		filters = []string{}
	}
	return filters, nil
}

func (s *Service) DiscoveryStart(ctx context.Context, adapter string, filter *DiscoveryFilter) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return err
	}
	ad, err := resolveAdapter(snap, adapter)
	if err != nil {
		return err
	}
	return s.startDiscovery(ctx, ad.ID, filter)
}

func (s *Service) DiscoveryStop(ctx context.Context, adapter string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return err
	}
	ad, err := resolveAdapter(snap, adapter)
	if err != nil {
		return err
	}
	return s.stopDiscovery(ctx, ad.ID)
}

func (s *Service) startDiscovery(ctx context.Context, adapterID string, filter *DiscoveryFilter) error {
	ac, ok := s.backend.(adapterController)
	if !ok {
		return fmt.Errorf("%w: backend %q cannot control adapters", ErrUnsupported, s.backendName())
	}
	s.discMu.Lock()
	defer s.discMu.Unlock()
	if _, busy := s.discoveries[adapterID]; busy {
		return fmt.Errorf("%w: discovery already in progress on adapter %s", ErrInProgress, adapterID)
	}
	if err := ac.StartDiscovery(ctx, adapterID, filter); err != nil {
		return err
	}
	s.discoveries[adapterID] = struct{}{}
	return nil
}

func (s *Service) stopDiscovery(ctx context.Context, adapterID string) error {
	ac, ok := s.backend.(adapterController)
	if !ok {
		return fmt.Errorf("%w: backend %q cannot control adapters", ErrUnsupported, s.backendName())
	}
	s.discMu.Lock()
	if _, tracked := s.discoveries[adapterID]; !tracked {
		s.discMu.Unlock()
		return fmt.Errorf("%w: discovery not started by axctl on adapter %s", ErrInvalidArgument, adapterID)
	}
	delete(s.discoveries, adapterID)
	s.discMu.Unlock()
	return ac.StopDiscovery(ctx, adapterID)
}

func (s *Service) Scan(ctx context.Context, adapter string, duration time.Duration, filter *DiscoveryFilter) ([]Device, error) {
	if err := s.requireEnabled(); err != nil {
		return nil, err
	}
	if duration <= 0 {
		duration = 10 * time.Second
	}
	if duration > 60*time.Second {
		duration = 60 * time.Second
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return nil, err
	}
	ad, err := resolveAdapter(snap, adapter)
	if err != nil {
		return nil, err
	}
	if err := s.startDiscovery(ctx, ad.ID, filter); err != nil {
		return nil, err
	}
	timer := time.NewTimer(duration)
	select {
	case <-timer.C:
	case <-ctx.Done():
		timer.Stop()
		stopCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		_ = s.stopDiscovery(stopCtx, ad.ID)
		cancel()
		return nil, ctx.Err()
	}
	stopCtx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	_ = s.stopDiscovery(stopCtx, ad.ID)
	cancel()
	return s.Devices(ctx, ad.ID)
}

func (s *Service) Devices(ctx context.Context, adapter string) ([]Device, error) {
	if err := s.requireEnabled(); err != nil {
		return nil, err
	}
	snap, err := s.fetchSnapshot(ctx)
	if err != nil {
		return nil, err
	}
	ad, err := resolveAdapter(snap, adapter)
	if err != nil {
		return nil, err
	}
	out := []Device{}
	for _, d := range snap.Devices {
		if d.Adapter == ad.ID {
			out = append(out, d)
		}
	}
	return out, nil
}

func (s *Service) DeviceGet(ctx context.Context, adapter, device string) (Device, error) {
	if err := s.requireEnabled(); err != nil {
		return Device{}, err
	}
	_, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return Device{}, err
	}
	return dev, nil
}

func (s *Service) ensureAgent(ctx context.Context) error {
	ab, ok := s.backend.(agentBackend)
	if !ok {
		return nil
	}
	if err := ab.StartAgent(ctx); err != nil {
		return fmt.Errorf("%w: registering pairing agent: %w", ErrUnavailable, err)
	}
	return nil
}

func (s *Service) deviceController() (deviceController, error) {
	dc, ok := s.backend.(deviceController)
	if !ok {
		return nil, fmt.Errorf("%w: backend %q cannot control devices", ErrUnsupported, s.backendName())
	}
	return dc, nil
}

func (s *Service) Pair(ctx context.Context, adapter, device string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	if err := s.ensureAgent(ctx); err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.Pair(ctx, ad.ID, dev.Address)
}

func (s *Service) CancelPairing(ctx context.Context, adapter, device string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.CancelPairing(ctx, ad.ID, dev.Address)
}

func (s *Service) Connect(ctx context.Context, adapter, device string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.Connect(ctx, ad.ID, dev.Address)
}

func (s *Service) Disconnect(ctx context.Context, adapter, device string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.Disconnect(ctx, ad.ID, dev.Address)
}

func (s *Service) ConnectProfile(ctx context.Context, adapter, device, uuid string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	if strings.TrimSpace(uuid) == "" {
		return fmt.Errorf("%w: uuid is required", ErrInvalidArgument)
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.ConnectProfile(ctx, ad.ID, dev.Address, uuid)
}

func (s *Service) DisconnectProfile(ctx context.Context, adapter, device, uuid string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	if strings.TrimSpace(uuid) == "" {
		return fmt.Errorf("%w: uuid is required", ErrInvalidArgument)
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.DisconnectProfile(ctx, ad.ID, dev.Address, uuid)
}

func (s *Service) RemoveDevice(ctx context.Context, adapter, device string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	ad, dev, err := s.resolveDeviceOp(ctx, adapter, device)
	if err != nil {
		return err
	}
	ac, ok := s.backend.(adapterController)
	if !ok {
		return fmt.Errorf("%w: backend %q cannot control adapters", ErrUnsupported, s.backendName())
	}
	return ac.RemoveDevice(ctx, ad.ID, dev.Address)
}

func (s *Service) DeviceSet(ctx context.Context, req DeviceSetRequest) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	if req.Alias == nil && req.Trusted == nil && req.Blocked == nil && req.WakeAllowed == nil {
		return fmt.Errorf("%w: no device fields to set", ErrInvalidArgument)
	}
	ad, dev, err := s.resolveDeviceOp(ctx, req.Adapter, req.Device)
	if err != nil {
		return err
	}
	dc, err := s.deviceController()
	if err != nil {
		return err
	}
	return dc.SetDevice(ctx, ad.ID, dev.Address, req)
}

func copyPrompt(p PairingPrompt) PairingPrompt {
	if p.Passkey != nil {
		v := *p.Passkey
		p.Passkey = &v
	}
	return p
}

func sortedPending(entries []*pendingPrompt) []*pendingPrompt {
	sort.Slice(entries, func(i, j int) bool { return entries[i].seq < entries[j].seq })
	return entries
}

func (s *Service) takePending(id string) *pendingPrompt {
	s.promptMu.Lock()
	defer s.promptMu.Unlock()
	entry, ok := s.pending[id]
	if !ok {
		return nil
	}
	delete(s.pending, id)
	if entry.key != "" && s.display[entry.key] == id {
		delete(s.display, entry.key)
	}
	if entry.timer != nil {
		entry.timer.Stop()
	}
	return entry
}

func (s *Service) resolvePending(id string, result replyResult) bool {
	entry := s.takePending(id)
	if entry == nil {
		return false
	}
	if entry.reply != nil {
		entry.reply <- result
	}
	return true
}

func (s *Service) failAllPending(reason string, err error) {
	s.promptMu.Lock()
	entries := make([]*pendingPrompt, 0, len(s.pending))
	for _, e := range s.pending {
		entries = append(entries, e)
	}
	s.pending = map[string]*pendingPrompt{}
	s.display = map[string]string{}
	for _, e := range entries {
		if e.timer != nil {
			e.timer.Stop()
		}
		if !e.display && e.reply != nil {
			e.reply <- replyResult{err: err}
		}
	}
	s.promptMu.Unlock()
	sortedPending(entries)
	for _, e := range entries {
		cp := copyPrompt(e.prompt)
		s.emit(Event{Type: "pairing-canceled", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp, Reason: reason})
	}
}

func (s *Service) expireDisplay(id string) {
	s.promptMu.Lock()
	entry, ok := s.pending[id]
	if !ok || !entry.display {
		s.promptMu.Unlock()
		return
	}
	delete(s.pending, id)
	if entry.key != "" && s.display[entry.key] == id {
		delete(s.display, entry.key)
	}
	cp := copyPrompt(entry.prompt)
	s.promptMu.Unlock()
	s.emit(Event{Type: "pairing-canceled", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp, Reason: "timeout"})
}

func (s *Service) lookupDeviceName(devicePath string) string {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	snap, err := s.fetchSnapshot(ctx)
	if err != nil || snap == nil {
		return ""
	}
	for _, d := range snap.Devices {
		if d.Path == devicePath {
			if d.Name != "" {
				return d.Name
			}
			if d.Alias != "" {
				return d.Alias
			}
			return d.Address
		}
	}
	return ""
}

func (s *Service) refreshDisplayLocked(entry *pendingPrompt, fill func(*PairingPrompt)) PairingPrompt {
	if fill != nil {
		fill(&entry.prompt)
	}
	entry.prompt.ExpiresAt = time.Now().Add(pairingTimeout).UnixMilli()
	if entry.timer != nil {
		entry.timer.Reset(pairingTimeout)
	}
	return copyPrompt(entry.prompt)
}

func (s *Service) askPrompt(kind, devicePath string, fill func(*PairingPrompt)) (replyResult, error) {
	name := s.lookupDeviceName(devicePath)
	s.promptMu.Lock()
	if s.promptsClosed {
		s.promptMu.Unlock()
		return replyResult{}, fmt.Errorf("%w: bluetooth service is closed", ErrCanceled)
	}
	s.nextPrompt++
	id := fmt.Sprintf("pairing-%d", s.nextPrompt)
	prompt := PairingPrompt{
		ID:        id,
		Kind:      kind,
		Adapter:   adapterIDFromPath(devicePath),
		Device:    addressFromPath(devicePath),
		Name:      name,
		ExpiresAt: time.Now().Add(pairingTimeout).UnixMilli(),
	}
	if fill != nil {
		fill(&prompt)
	}
	entry := &pendingPrompt{prompt: prompt, reply: make(chan replyResult, 1), seq: s.nextPrompt}
	s.pending[id] = entry
	s.promptMu.Unlock()
	cp := copyPrompt(prompt)
	s.emit(Event{Type: "pairing-prompt", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp})
	timer := time.NewTimer(pairingTimeout)
	defer timer.Stop()
	select {
	case r := <-entry.reply:
		if r.err != nil {
			return replyResult{}, r.err
		}
		return r, nil
	case <-timer.C:
		if s.takePending(id) != nil {
			s.emit(Event{Type: "pairing-canceled", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp, Reason: "timeout"})
			return replyResult{}, fmt.Errorf("%w: pairing timed out after %s", ErrCanceled, pairingTimeout)
		}
		r := <-entry.reply
		if r.err != nil {
			return replyResult{}, r.err
		}
		return r, nil
	}
}

func (s *Service) displayPrompt(kind, devicePath string, fill func(*PairingPrompt)) error {
	key := devicePath + "|" + kind
	s.promptMu.Lock()
	if s.promptsClosed {
		s.promptMu.Unlock()
		return fmt.Errorf("%w: bluetooth service is closed", ErrCanceled)
	}
	if id, ok := s.display[key]; ok {
		if entry, ok2 := s.pending[id]; ok2 {
			cp := s.refreshDisplayLocked(entry, fill)
			s.promptMu.Unlock()
			s.emit(Event{Type: "pairing-prompt", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp})
			return nil
		}
		delete(s.display, key)
	}
	s.promptMu.Unlock()
	name := s.lookupDeviceName(devicePath)
	s.promptMu.Lock()
	if s.promptsClosed {
		s.promptMu.Unlock()
		return fmt.Errorf("%w: bluetooth service is closed", ErrCanceled)
	}
	if id, ok := s.display[key]; ok {
		if entry, ok2 := s.pending[id]; ok2 {
			cp := s.refreshDisplayLocked(entry, fill)
			s.promptMu.Unlock()
			s.emit(Event{Type: "pairing-prompt", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp})
			return nil
		}
		delete(s.display, key)
	}
	s.nextPrompt++
	id := fmt.Sprintf("pairing-%d", s.nextPrompt)
	prompt := PairingPrompt{
		ID:        id,
		Kind:      kind,
		Adapter:   adapterIDFromPath(devicePath),
		Device:    addressFromPath(devicePath),
		Name:      name,
		ExpiresAt: time.Now().Add(pairingTimeout).UnixMilli(),
	}
	if fill != nil {
		fill(&prompt)
	}
	entry := &pendingPrompt{prompt: prompt, reply: make(chan replyResult, 1), seq: s.nextPrompt, display: true, key: key}
	entry.timer = time.AfterFunc(pairingTimeout, func() { s.expireDisplay(id) })
	s.pending[id] = entry
	s.display[key] = id
	s.promptMu.Unlock()
	cp := copyPrompt(prompt)
	s.emit(Event{Type: "pairing-prompt", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp})
	return nil
}

func (s *Service) RequestPinCode(devicePath string) (string, error) {
	r, err := s.askPrompt("pin-code-request", devicePath, nil)
	if err != nil {
		return "", err
	}
	return r.pincode, nil
}

func (s *Service) DisplayPinCode(devicePath, pincode string) error {
	return s.displayPrompt("pin-code-display", devicePath, func(p *PairingPrompt) { p.Pincode = pincode })
}

func (s *Service) RequestPasskey(devicePath string) (uint32, error) {
	r, err := s.askPrompt("passkey-request", devicePath, nil)
	if err != nil {
		return 0, err
	}
	return r.passkey, nil
}

func (s *Service) DisplayPasskey(devicePath string, passkey uint32, entered uint16) error {
	return s.displayPrompt("passkey-display", devicePath, func(p *PairingPrompt) {
		v := passkey
		p.Passkey = &v
		p.Entered = entered
	})
}

func (s *Service) RequestConfirmation(devicePath string, passkey uint32) error {
	r, err := s.askPrompt("confirm-passkey", devicePath, func(p *PairingPrompt) {
		v := passkey
		p.Passkey = &v
	})
	if err != nil {
		return err
	}
	if !r.accept {
		return fmt.Errorf("%w: user rejected pairing confirmation", ErrPermission)
	}
	return nil
}

func (s *Service) RequestAuthorization(devicePath string) error {
	r, err := s.askPrompt("authorize", devicePath, nil)
	if err != nil {
		return err
	}
	if !r.accept {
		return fmt.Errorf("%w: user rejected authorization", ErrPermission)
	}
	return nil
}

func (s *Service) AuthorizeService(devicePath, uuid string) error {
	r, err := s.askPrompt("authorize-service", devicePath, func(p *PairingPrompt) { p.UUID = uuid })
	if err != nil {
		return err
	}
	if !r.accept {
		return fmt.Errorf("%w: user rejected service authorization", ErrPermission)
	}
	return nil
}

func (s *Service) AgentCanceled() {
	s.failAllPending("canceled", fmt.Errorf("%w: pairing canceled", ErrCanceled))
}

func (s *Service) AgentReleased() {
	s.failAllPending("canceled", fmt.Errorf("%w: pairing agent released", ErrCanceled))
	s.emit(Event{Type: "agent-changed", Reason: "released"})
}

func (s *Service) PairingPending(ctx context.Context) ([]PairingPrompt, error) {
	if err := s.requireEnabled(); err != nil {
		return nil, err
	}
	s.promptMu.Lock()
	defer s.promptMu.Unlock()
	entries := make([]*pendingPrompt, 0, len(s.pending))
	for _, e := range s.pending {
		entries = append(entries, e)
	}
	sortedPending(entries)
	out := make([]PairingPrompt, 0, len(entries))
	for _, e := range entries {
		out = append(out, copyPrompt(e.prompt))
	}
	return out, nil
}

func isAlphanumeric(s string) bool {
	for i := 0; i < len(s); i++ {
		c := s[i]
		if (c < '0' || c > '9') && (c < 'A' || c > 'Z') && (c < 'a' || c > 'z') {
			return false
		}
	}
	return len(s) > 0
}

func validateReply(prompt PairingPrompt, req ReplyRequest) error {
	switch prompt.Kind {
	case "pin-code-request":
		if req.Accept != nil || req.Passkey != nil || req.Pincode == "" || len(req.Pincode) > 16 || !isAlphanumeric(req.Pincode) {
			return fmt.Errorf("%w: pin-code-request requires a pincode of 1-16 alphanumeric characters", ErrInvalidArgument)
		}
	case "passkey-request":
		if req.Accept != nil || req.Pincode != "" || req.Passkey == nil || *req.Passkey > 999999 {
			return fmt.Errorf("%w: passkey-request requires a passkey between 0 and 999999", ErrInvalidArgument)
		}
	case "confirm-passkey", "authorize", "authorize-service":
		if req.Accept == nil || req.Pincode != "" || req.Passkey != nil {
			return fmt.Errorf("%w: %s requires an accept reply", ErrInvalidArgument, prompt.Kind)
		}
	case "pin-code-display", "passkey-display":
		return fmt.Errorf("%w: %s prompts are display-only and do not accept replies", ErrInvalidArgument, prompt.Kind)
	default:
		return fmt.Errorf("%w: unknown pairing prompt kind %q", ErrInvalidArgument, prompt.Kind)
	}
	return nil
}

func (s *Service) PairingReply(ctx context.Context, req ReplyRequest) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	s.promptMu.Lock()
	entry, ok := s.pending[req.ID]
	if !ok {
		s.promptMu.Unlock()
		return fmt.Errorf("%w: pairing prompt %q", ErrNotFound, req.ID)
	}
	prompt := copyPrompt(entry.prompt)
	s.promptMu.Unlock()
	if err := validateReply(prompt, req); err != nil {
		return err
	}
	var result replyResult
	switch prompt.Kind {
	case "pin-code-request":
		result.pincode = req.Pincode
	case "passkey-request":
		result.passkey = *req.Passkey
	default:
		result.accept = *req.Accept
	}
	if !s.resolvePending(req.ID, result) {
		return fmt.Errorf("%w: pairing prompt %q", ErrNotFound, req.ID)
	}
	return nil
}

func (s *Service) PairingCancel(ctx context.Context, id string) error {
	if err := s.requireEnabled(); err != nil {
		return err
	}
	entry := s.takePending(id)
	if entry == nil {
		return fmt.Errorf("%w: pairing prompt %q", ErrNotFound, id)
	}
	if !entry.display && entry.reply != nil {
		entry.reply <- replyResult{err: fmt.Errorf("%w: pairing canceled by user", ErrCanceled)}
	}
	cp := copyPrompt(entry.prompt)
	s.emit(Event{Type: "pairing-canceled", Adapter: cp.Adapter, Device: cp.Device, Pairing: &cp, Reason: "canceled"})
	return nil
}
