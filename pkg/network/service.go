package network

import (
	"context"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"sync"
	"time"
)

const (
	BackendNetworkManager  = "networkmanager"
	BackendIWD             = "iwd"
	BackendWPASupplicant   = "wpa_supplicant"
	BackendSystemdNetworkd = "systemd-networkd"
	BackendNetlink         = "netlink"
	BackendRfkill          = "rfkill"
)

type Backend interface{ Name() string }

type prober interface {
	Backend
	Probe(ctx context.Context) error
}

type deviceLister interface {
	Backend
	ListDevices(ctx context.Context) ([]Device, error)
}

type observerBackend interface {
	Backend
	Snapshot(ctx context.Context) ([]Device, []Route, error)
	CachedAccessPoints(ctx context.Context, device string) ([]AccessPoint, error)
	ScanAccessPoints(ctx context.Context, device string) error
	Watch(ctx context.Context, emit func(Event)) error
}

type wifiController interface {
	Backend
	AccessPoints(ctx context.Context, device Device, scan bool) ([]AccessPoint, error)
	ConnectWifi(ctx context.Context, device Device, req ConnectRequest) error
	DisconnectDevice(ctx context.Context, device Device) error
	ForgetWifi(ctx context.Context, device Device, ssid string) error
}

type profileController interface {
	Backend
	Profiles(ctx context.Context) ([]ConnectionProfile, error)
	ActivateProfile(ctx context.Context, profile ConnectionProfile) error
	DeactivateProfile(ctx context.Context, profile ConnectionProfile) error
}

type radioController interface {
	Backend
	Radios(ctx context.Context) ([]Radio, error)
	SetRadioPower(ctx context.Context, radio Radio, powered bool) error
}

type hotspotController interface {
	Backend
	StartHotspot(ctx context.Context, device Device, req HotspotRequest) error
}

type connectivityBackend interface {
	Backend
	Connectivity(ctx context.Context) (string, error)
}

type watcher interface {
	Backend
	Watch(ctx context.Context, emit func(Event)) error
}

type Options struct {
	WifiBackend  string
	LinkBackend  string
	VpnBackend   string
	RadioBackend string
	Observer     observerBackend
	Backends     []any
	Disabled     bool
}

type backendEntry struct {
	name string
	impl any
}

type Service struct {
	mu        sync.Mutex
	observer  observerBackend
	backends  []backendEntry
	disabled  bool
	onEvent   func(Event)
	prefs     map[string]string
	startCtx  context.Context
	startStop context.CancelFunc
	started   bool
}

func NewService(opts *Options) *Service {
	if opts == nil {
		opts = &Options{}
	}
	s := &Service{prefs: map[string]string{}}
	if opts.Disabled || envDisabled() {
		s.disabled = true
		return s
	}
	s.prefs["wifi"] = prefValue(opts.WifiBackend, "AXCTL_NETWORK_WIFI_BACKEND")
	s.prefs["link"] = prefValue(opts.LinkBackend, "AXCTL_NETWORK_LINK_BACKEND")
	s.prefs["vpn"] = prefValue(opts.VpnBackend, "AXCTL_NETWORK_VPN_BACKEND")
	s.prefs["radio"] = prefValue(opts.RadioBackend, "AXCTL_NETWORK_RADIO_BACKEND")
	if opts.Observer != nil {
		s.observer = opts.Observer
	} else {
		s.observer = newNetlinkObserver()
	}
	if len(opts.Backends) > 0 {
		for _, b := range opts.Backends {
			if be, ok := b.(Backend); ok {
				s.backends = append(s.backends, backendEntry{name: be.Name(), impl: b})
			}
		}
	} else {
		s.backends = defaultBackends()
	}
	return s
}

func envDisabled() bool {
	switch strings.ToLower(strings.TrimSpace(os.Getenv("AXCTL_NETWORK"))) {
	case "0", "off", "false", "no":
		return true
	}
	return false
}

func prefValue(opt, env string) string {
	if strings.TrimSpace(opt) != "" {
		return strings.ToLower(strings.TrimSpace(opt))
	}
	if v := strings.TrimSpace(os.Getenv(env)); v != "" {
		return strings.ToLower(v)
	}
	return "auto"
}

func defaultBackends() []backendEntry {
	entries := []any{
		NewNetworkManagerBackend(nil),
		NewIWDBackend(nil),
		NewWPASupplicantBackend(WPAOptions{}),
		newNetworkdBackend(nil),
		newRfkillBackend(),
	}
	out := make([]backendEntry, 0, len(entries))
	for _, e := range entries {
		if be, ok := e.(Backend); ok {
			out = append(out, backendEntry{name: be.Name(), impl: e})
		}
	}
	return out
}

func (s *Service) Disabled() bool { return s.disabled }

func (s *Service) SetPreferences(wifi, link, vpn, radio string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if wifi != "" {
		s.prefs["wifi"] = strings.ToLower(wifi)
	}
	if link != "" {
		s.prefs["link"] = strings.ToLower(link)
	}
	if vpn != "" {
		s.prefs["vpn"] = strings.ToLower(vpn)
	}
	if radio != "" {
		s.prefs["radio"] = strings.ToLower(radio)
	}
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
	if fn != nil {
		fn(ev)
	}
}

func (s *Service) Start(ctx context.Context) {
	s.mu.Lock()
	if s.disabled || s.started {
		s.mu.Unlock()
		return
	}
	s.started = true
	child, cancel := context.WithCancel(ctx)
	s.startCtx = child
	s.startStop = cancel
	s.mu.Unlock()
	var watchers []watcher
	if s.observer != nil {
		watchers = append(watchers, s.observer)
	}
	for _, e := range s.backends {
		if w, ok := e.impl.(watcher); ok {
			watchers = append(watchers, w)
		}
	}
	for _, w := range watchers {
		go s.watchLoop(child, w)
	}
}

func (s *Service) watchLoop(ctx context.Context, w watcher) {
	backoff := time.Second
	for {
		err := w.Watch(ctx, s.emit)
		if ctx.Err() != nil {
			return
		}
		_ = err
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
	s.mu.Lock()
	cancel := s.startStop
	s.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	var first error
	if s.observer != nil {
		if c, ok := any(s.observer).(io.Closer); ok {
			if err := c.Close(); err != nil && first == nil {
				first = err
			}
		}
	}
	for _, e := range s.backends {
		if c, ok := e.impl.(io.Closer); ok {
			if err := c.Close(); err != nil && first == nil {
				first = err
			}
		}
	}
	return first
}

func (s *Service) BackendStatusList(ctx context.Context) []BackendStatus {
	out := []BackendStatus{}
	if s.observer != nil {
		avail := false
		detail := ""
		if _, _, err := s.observer.Snapshot(ctx); err == nil {
			avail = true
		} else {
			detail = err.Error()
		}
		out = append(out, BackendStatus{Name: s.observer.Name(), Available: avail, Detail: detail, Observer: true})
	}
	for _, e := range s.backends {
		st := BackendStatus{Name: e.name}
		_, isWifi := e.impl.(wifiController)
		_, isProf := e.impl.(profileController)
		_, isRadio := e.impl.(radioController)
		_, isHot := e.impl.(hotspotController)
		st.WifiControl = isWifi
		st.ProfileCtrl = isProf
		st.RadioControl = isRadio
		st.Hotspot = isHot
		st.Controller = isWifi || isProf || isRadio || isHot
		err := s.probeBackend(ctx, e)
		st.Available = err == nil
		if err != nil {
			st.Detail = err.Error()
		}
		out = append(out, st)
	}
	return out
}

func (s *Service) probeBackend(ctx context.Context, e backendEntry) error {
	if p, ok := e.impl.(prober); ok {
		if err := p.Probe(ctx); err == nil {
			return nil
		}
	}
	if l, ok := e.impl.(deviceLister); ok {
		_, err := l.ListDevices(ctx)
		return err
	}
	if p, ok := e.impl.(prober); ok {
		return p.Probe(ctx)
	}
	return fmt.Errorf("%w: no probe", ErrUnavailable)
}

func (s *Service) availableNames(ctx context.Context) map[string]bool {
	m := map[string]bool{}
	for _, st := range s.BackendStatusList(ctx) {
		if st.Available {
			m[st.Name] = true
		}
	}
	return m
}

func (s *Service) effectivePlanes(ctx context.Context) map[string]string {
	avail := s.availableNames(ctx)
	pick := func(plane string, candidates ...string) string {
		if pref := s.pref(plane); pref != "" && pref != "auto" {
			if avail[pref] {
				return pref
			}
			for _, c := range candidates {
				if c == pref && avail[c] {
					return c
				}
			}
			return pref
		}
		for _, c := range candidates {
			if avail[c] {
				return c
			}
		}
		return ""
	}
	out := map[string]string{}
	if v := pick("wifi", BackendNetworkManager, BackendIWD, BackendWPASupplicant); v != "" {
		out["wifi"] = v
	}
	if v := pick("link", BackendNetworkManager, BackendSystemdNetworkd, BackendNetlink); v != "" {
		out["link"] = v
	}
	if v := pick("vpn", BackendNetworkManager); v != "" {
		out["vpn"] = v
	}
	if v := pick("radio", BackendNetworkManager, BackendIWD, BackendRfkill); v != "" {
		out["radio"] = v
	}
	if avail[BackendNetworkManager] {
		out["wwan"] = BackendNetworkManager
	}
	return out
}

func (s *Service) pref(plane string) string {
	s.mu.Lock()
	defer s.mu.Unlock()
	if v, ok := s.prefs[plane]; ok {
		return v
	}
	return "auto"
}

func (s *Service) preferences() map[string]string {
	s.mu.Lock()
	defer s.mu.Unlock()
	out := map[string]string{}
	for k, v := range s.prefs {
		out[k] = v
	}
	return out
}

func (s *Service) Status(ctx context.Context) (Status, error) {
	if s.disabled {
		return Status{State: "disabled", Disabled: true, Backends: []BackendStatus{}}, nil
	}
	backends := s.BackendStatusList(ctx)
	st := Status{State: "unavailable", Backends: backends, Effective: s.effectivePlanes(ctx), Preferences: s.preferences()}
	for _, b := range backends {
		if b.Available {
			st.State = "available"
			break
		}
	}
	for _, e := range s.orderedEntries("wifi") {
		if c, ok := e.impl.(connectivityBackend); ok {
			if v, err := c.Connectivity(ctx); err == nil && v != "" {
				st.Connectivity = v
				break
			}
		}
	}
	return st, nil
}

func (s *Service) Capabilities(ctx context.Context) (Capabilities, error) {
	st, err := s.Status(ctx)
	if err != nil {
		return Capabilities{}, err
	}
	return Capabilities{Backends: st.Backends, Effective: st.Effective, Preferences: st.Preferences}, nil
}

func (s *Service) orderedEntries(plane string) []backendEntry {
	pref := s.pref(plane)
	out := make([]backendEntry, 0, len(s.backends))
	if pref != "" && pref != "auto" {
		for _, e := range s.backends {
			if e.name == pref {
				out = append(out, e)
			}
		}
	}
	for _, e := range s.backends {
		found := false
		for _, o := range out {
			if o.name == e.name {
				found = true
				break
			}
		}
		if !found {
			out = append(out, e)
		}
	}
	return out
}

func (s *Service) entryByName(name string) (backendEntry, bool) {
	for _, e := range s.backends {
		if e.name == name {
			return e, true
		}
	}
	return backendEntry{}, false
}

func (s *Service) observerEntry() (observerBackend, bool) {
	if s.observer == nil {
		return nil, false
	}
	return s.observer, true
}

func (s *Service) Devices(ctx context.Context) ([]Device, error) {
	if s.disabled {
		return nil, fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	var devices []Device
	var routes []Route
	var firstErr error
	if obs, ok := s.observerEntry(); ok {
		d, r, err := obs.Snapshot(ctx)
		if err == nil {
			devices = d
			routes = r
		} else {
			firstErr = err
		}
	}
	for _, e := range s.orderedEntries("link") {
		l, ok := e.impl.(deviceLister)
		if !ok {
			continue
		}
		ds, err := l.ListDevices(ctx)
		if err != nil {
			continue
		}
		devices = mergeDevices(devices, ds, e.name)
	}
	if len(devices) == 0 && firstErr != nil {
		return nil, firstErr
	}
	applyGateways(devices, routes)
	sort.Slice(devices, func(i, j int) bool { return devices[i].Name < devices[j].Name })
	if devices == nil {
		devices = []Device{}
	}
	return devices, nil
}

func mergeDevices(base, overlay []Device, owner string) []Device {
	for _, d := range overlay {
		idx := findDeviceIndex(base, d)
		if idx < 0 {
			if d.Backend == "" && (d.Managed || d.Connected) {
				d.Backend = owner
			}
			base = append(base, d)
			continue
		}
		b := &base[idx]
		if b.Backend == "" && (d.Managed || d.Connected) {
			b.Backend = owner
			copyControllerFields(b, d)
		}
		if b.State == "" {
			b.State = d.State
		}
		if d.Managed {
			b.Managed = true
		}
		if (b.Kind == "" || b.Kind == KindOther) && d.Kind != "" {
			b.Kind = d.Kind
		}
		if b.MAC == "" {
			b.MAC = d.MAC
		}
		if b.SSID == "" {
			b.SSID = d.SSID
		}
		if len(b.Addresses) == 0 {
			b.Addresses = d.Addresses
		}
		if len(b.DNS) == 0 {
			b.DNS = d.DNS
		}
		if b.Driver == "" {
			b.Driver = d.Driver
		}
		if b.BackendRef == "" {
			b.BackendRef = d.BackendRef
		}
		if b.ID == "" {
			b.ID = d.ID
		}
	}
	return base
}

func copyControllerFields(dst *Device, src Device) {
	dst.State = src.State
	dst.Connected = src.Connected
	dst.SSID = src.SSID
	dst.BSSID = src.BSSID
	dst.Signal = src.Signal
	dst.Frequency = src.Frequency
	dst.Powered = src.Powered
	dst.BackendRef = src.BackendRef
	dst.Driver = src.Driver
	dst.DNS = src.DNS
}

func findDeviceIndex(devices []Device, d Device) int {
	for i, b := range devices {
		if d.Name != "" && b.Name == d.Name {
			return i
		}
		if d.BackendRef != "" && b.BackendRef == d.BackendRef {
			return i
		}
		if d.ID != "" && b.ID == d.ID {
			return i
		}
	}
	return -1
}

func findDevice(devices []Device, id string) (Device, error) {
	if id == "" {
		for _, d := range devices {
			if d.Kind == KindWiFi {
				return d, nil
			}
		}
		return Device{}, fmt.Errorf("%w: no wifi device specified and none found", ErrNotFound)
	}
	for _, d := range devices {
		if d.ID == id || d.Name == id || d.BackendRef == id {
			return d, nil
		}
	}
	return Device{}, fmt.Errorf("%w: device %q", ErrNotFound, id)
}

func applyGateways(devices []Device, routes []Route) {
	for ri := range routes {
		r := routes[ri]
		if r.Gateway == "" || r.Device == "" {
			continue
		}
		if r.Destination != "default" && r.Destination != "0.0.0.0/0" && r.Destination != "::/0" {
			continue
		}
		for i := range devices {
			if devices[i].Name == r.Device && devices[i].Gateway == "" {
				devices[i].Gateway = r.Gateway
			}
		}
	}
}

func (s *Service) Routes(ctx context.Context) ([]Route, error) {
	if s.disabled {
		return nil, fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	obs, ok := s.observerEntry()
	if !ok {
		return nil, fmt.Errorf("%w: no netlink observer", ErrUnavailable)
	}
	_, routes, err := obs.Snapshot(ctx)
	if err != nil {
		return nil, err
	}
	if routes == nil {
		routes = []Route{}
	}
	return routes, nil
}

func (s *Service) AccessPoints(ctx context.Context, deviceID string, scan bool) ([]AccessPoint, error) {
	if s.disabled {
		return nil, fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	dev, err := s.wifiDevice(ctx, deviceID)
	if err != nil {
		return nil, err
	}
	if entry, ok := s.wifiControllerForDevice(dev); ok {
		aps, err := entry.AccessPoints(ctx, dev, scan)
		if err == nil {
			return nonNilAPs(aps), nil
		}
		if !scan {
			return nil, err
		}
		if !errorsIsPermission(err) {
			return nil, err
		}
	}
	if scan {
		if obs, ok := s.observerEntry(); ok {
			if err := obs.ScanAccessPoints(ctx, dev.Name); err != nil {
				return nil, err
			}
		} else if _, hasCtrl := s.wifiControllerForDevice(dev); !hasCtrl {
			return nil, fmt.Errorf("%w: no wifi controller for device %s", ErrUnsupported, dev.Name)
		}
	}
	if obs, ok := s.observerEntry(); ok {
		aps, err := obs.CachedAccessPoints(ctx, dev.Name)
		if err == nil {
			return nonNilAPs(aps), nil
		}
	}
	return nil, fmt.Errorf("%w: no wifi controller for device %s", ErrUnsupported, dev.Name)
}

func nonNilAPs(aps []AccessPoint) []AccessPoint {
	if aps == nil {
		return []AccessPoint{}
	}
	return aps
}

func errorsIsPermission(err error) bool {
	return err != nil && strings.Contains(err.Error(), "permission")
}

func (s *Service) wifiDevice(ctx context.Context, deviceID string) (Device, error) {
	devices, err := s.Devices(ctx)
	if err != nil {
		return Device{}, err
	}
	dev, err := findDevice(devices, deviceID)
	if err != nil {
		return Device{}, err
	}
	if dev.Kind != "" && dev.Kind != KindWiFi && dev.Kind != KindOther {
		return Device{}, fmt.Errorf("%w: device %s is %s, not wifi", ErrUnsupported, dev.Name, dev.Kind)
	}
	return dev, nil
}

func (s *Service) wifiControllerForDevice(dev Device) (wifiController, bool) {
	if dev.Backend != "" {
		if e, ok := s.entryByName(dev.Backend); ok {
			if wc, ok := e.impl.(wifiController); ok {
				return wc, true
			}
		}
	}
	if pref := s.pref("wifi"); pref != "" && pref != "auto" && !dev.Managed {
		if e, ok := s.entryByName(pref); ok {
			if wc, ok := e.impl.(wifiController); ok {
				return wc, true
			}
		}
	}
	return nil, false
}

func (s *Service) ConnectWifi(ctx context.Context, req ConnectRequest) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	if req.SSID == "" && req.BSSID == "" {
		return fmt.Errorf("ssid or bssid is required")
	}
	dev, err := s.wifiDevice(ctx, req.Device)
	if err != nil {
		return err
	}
	wc, ok := s.wifiControllerForDevice(dev)
	if !ok {
		if dev.Backend != "" {
			return fmt.Errorf("%w: backend %s cannot control wifi on %s", ErrUnsupported, dev.Backend, dev.Name)
		}
		return fmt.Errorf("%w: no wifi controller for unmanaged device %s", ErrUnsupported, dev.Name)
	}
	if req.SSID == "" {
		aps, err := wc.AccessPoints(ctx, dev, false)
		if err != nil {
			return err
		}
		for _, ap := range aps {
			if ap.BSSID == req.BSSID {
				req.SSID = ap.SSID
				break
			}
		}
		if req.SSID == "" {
			return fmt.Errorf("%w: access point %s", ErrNotFound, req.BSSID)
		}
	}
	return wc.ConnectWifi(ctx, dev, req)
}

func (s *Service) DisconnectDevice(ctx context.Context, deviceID string) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	devices, err := s.Devices(ctx)
	if err != nil {
		return err
	}
	dev, err := findDevice(devices, deviceID)
	if err != nil {
		return err
	}
	return s.disconnectResolved(ctx, dev)
}

func (s *Service) disconnectResolved(ctx context.Context, dev Device) error {
	if dev.Backend != "" {
		if e, ok := s.entryByName(dev.Backend); ok {
			if wc, ok := e.impl.(wifiController); ok {
				return wc.DisconnectDevice(ctx, dev)
			}
			if pc, ok := e.impl.(profileController); ok {
				profiles, err := pc.Profiles(ctx)
				if err == nil {
					for _, p := range profiles {
						if p.Active && (p.Device == dev.Name || p.Device == dev.ID) {
							return pc.DeactivateProfile(ctx, p)
						}
					}
				}
			}
		}
	}
	if dev.Kind == KindWiFi {
		return fmt.Errorf("%w: no wifi controller for device %s", ErrUnsupported, dev.Name)
	}
	return fmt.Errorf("%w: backend %q cannot disconnect device %s", ErrUnsupported, dev.Backend, dev.Name)
}

func (s *Service) ForgetWifi(ctx context.Context, deviceID, ssid string) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	if ssid == "" {
		return fmt.Errorf("ssid is required")
	}
	dev, err := s.wifiDevice(ctx, deviceID)
	if err != nil {
		return err
	}
	wc, ok := s.wifiControllerForDevice(dev)
	if !ok {
		return fmt.Errorf("%w: no wifi controller for device %s", ErrUnsupported, dev.Name)
	}
	return wc.ForgetWifi(ctx, dev, ssid)
}

func (s *Service) Profiles(ctx context.Context) ([]ConnectionProfile, error) {
	if s.disabled {
		return nil, fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	var out []ConnectionProfile
	seen := map[string]bool{}
	for _, e := range s.orderedEntries("link") {
		pc, ok := e.impl.(profileController)
		if !ok {
			continue
		}
		ps, err := pc.Profiles(ctx)
		if err != nil {
			continue
		}
		for _, p := range ps {
			key := p.Backend + "|" + p.Type + "|" + p.Name + "|" + p.UUID
			if seen[key] {
				continue
			}
			seen[key] = true
			out = append(out, p)
		}
	}
	if out == nil {
		return nil, fmt.Errorf("%w: no connection profile backend available", ErrUnavailable)
	}
	return out, nil
}

func (s *Service) findProfile(ctx context.Context, id string) (profileController, ConnectionProfile, error) {
	profiles, err := s.Profiles(ctx)
	if err != nil {
		return nil, ConnectionProfile{}, err
	}
	for _, p := range profiles {
		if p.ID == id || p.UUID == id || p.Name == id || p.BackendRef == id {
			e, ok := s.entryByName(p.Backend)
			if !ok {
				continue
			}
			if pc, ok := e.impl.(profileController); ok {
				return pc, p, nil
			}
		}
	}
	return nil, ConnectionProfile{}, fmt.Errorf("%w: connection profile %q", ErrNotFound, id)
}

func (s *Service) ActivateProfile(ctx context.Context, id string) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	pc, p, err := s.findProfile(ctx, id)
	if err != nil {
		return err
	}
	return pc.ActivateProfile(ctx, p)
}

func (s *Service) DeactivateProfile(ctx context.Context, id string) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	pc, p, err := s.findProfile(ctx, id)
	if err != nil {
		return err
	}
	return pc.DeactivateProfile(ctx, p)
}

func (s *Service) Radios(ctx context.Context) ([]Radio, error) {
	if s.disabled {
		return nil, fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	var out []Radio
	kindsSeen := map[string]bool{}
	for _, e := range s.orderedEntries("radio") {
		rc, ok := e.impl.(radioController)
		if !ok {
			continue
		}
		rs, err := rc.Radios(ctx)
		if err != nil {
			continue
		}
		for _, r := range rs {
			if r.Backend == BackendRfkill {
				if kindsSeen[r.Kind] {
					continue
				}
			}
			out = append(out, r)
			kindsSeen[r.Kind] = true
		}
	}
	if out == nil {
		out = []Radio{}
	}
	return out, nil
}

func (s *Service) SetRadioPower(ctx context.Context, kind, device string, powered bool) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	radios, err := s.Radios(ctx)
	if err != nil {
		return err
	}
	kind = strings.ToLower(strings.TrimSpace(kind))
	pref := s.pref("radio")
	var fallback *Radio
	var exact []Radio
	var wildcard []Radio
	for i := range radios {
		r := radios[i]
		if kind != "" && r.Kind != kind {
			continue
		}
		isExact := device != "" && (r.Device == device || r.ID == device || r.Name == device)
		isWildcard := device == "" || r.Device == ""
		if !isExact && !isWildcard {
			continue
		}
		if isExact {
			exact = append(exact, r)
		} else {
			wildcard = append(wildcard, r)
		}
	}
	ordered := append(exact, wildcard...)
	for _, r := range ordered {
		if pref != "" && pref != "auto" && r.Backend != pref {
			if fallback == nil {
				cp := r
				fallback = &cp
			}
			continue
		}
		e, ok := s.entryByName(r.Backend)
		if !ok {
			continue
		}
		if rc, ok := e.impl.(radioController); ok {
			return rc.SetRadioPower(ctx, r, powered)
		}
	}
	if fallback != nil {
		if kind == "" {
			kind = fallback.Kind
		}
		return s.setRadioByBackend(ctx, *fallback, powered)
	}
	if kind == "wifi" || kind == "bluetooth" || kind == "wwan" {
		return fmt.Errorf("%w: no radio backend for kind %s", ErrUnsupported, kind)
	}
	return fmt.Errorf("%w: radio not found", ErrNotFound)
}

func (s *Service) setRadioByBackend(ctx context.Context, r Radio, powered bool) error {
	e, ok := s.entryByName(r.Backend)
	if !ok {
		return fmt.Errorf("%w: radio backend %s", ErrNotFound, r.Backend)
	}
	rc, ok := e.impl.(radioController)
	if !ok {
		return fmt.Errorf("%w: backend %s cannot control radios", ErrUnsupported, r.Backend)
	}
	return rc.SetRadioPower(ctx, r, powered)
}

func (s *Service) StartHotspot(ctx context.Context, req HotspotRequest) error {
	if s.disabled {
		return fmt.Errorf("%w: network service disabled", ErrUnavailable)
	}
	if req.SSID == "" {
		return fmt.Errorf("ssid is required")
	}
	dev, err := s.wifiDevice(ctx, req.Device)
	if err != nil {
		return err
	}
	if dev.Backend != "" {
		if e, ok := s.entryByName(dev.Backend); ok {
			if hc, ok := e.impl.(hotspotController); ok {
				return hc.StartHotspot(ctx, dev, req)
			}
		}
	}
	return fmt.Errorf("%w: backend %q cannot start a hotspot on %s", ErrUnsupported, dev.Backend, dev.Name)
}

func (s *Service) StopHotspot(ctx context.Context, deviceID string) error {
	return s.DisconnectDevice(ctx, deviceID)
}
