package audio

import (
	"context"
	"fmt"
	"io"
	"math"
	"os"
	"strings"
	"sync"
	"time"
)

type Options struct {
	Backend  string
	Backends []any
	Disabled bool
}

type backendEntry struct {
	name string
	impl any
}

type Service struct {
	mu        sync.Mutex
	backends  []backendEntry
	disabled  bool
	pref      string
	onEvent   func(Event)
	startCtx  context.Context
	startStop context.CancelFunc
	started   bool
	closed    bool
}

func NewService(opts *Options) *Service {
	if opts == nil {
		opts = &Options{}
	}
	s := &Service{pref: prefValue(opts.Backend)}
	if opts.Disabled || envDisabled() {
		s.disabled = true
		return s
	}
	if len(opts.Backends) > 0 {
		for _, b := range opts.Backends {
			if be, ok := b.(Backend); ok {
				s.backends = append(s.backends, backendEntry{name: be.Name(), impl: b})
			}
		}
	} else {
		s.backends = []backendEntry{{name: "pulse", impl: newPulseBackend()}}
	}
	return s
}

func envDisabled() bool {
	switch strings.ToLower(strings.TrimSpace(os.Getenv("AXCTL_AUDIO"))) {
	case "0", "off", "false", "no":
		return true
	}
	return false
}

func prefValue(opt string) string {
	if strings.TrimSpace(opt) != "" {
		return strings.ToLower(strings.TrimSpace(opt))
	}
	if v := strings.TrimSpace(os.Getenv("AXCTL_AUDIO_BACKEND")); v != "" {
		return strings.ToLower(v)
	}
	return "auto"
}

func (s *Service) Disabled() bool {
	return s.disabled
}

func (s *Service) SetPreferences(backend string) {
	if strings.TrimSpace(backend) == "" {
		return
	}
	s.mu.Lock()
	s.pref = strings.ToLower(strings.TrimSpace(backend))
	s.mu.Unlock()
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

func (s *Service) orderedBackends() ([]backendEntry, bool) {
	s.mu.Lock()
	pref := s.pref
	entries := make([]backendEntry, len(s.backends))
	copy(entries, s.backends)
	s.mu.Unlock()
	if pref == "" || pref == "auto" {
		return entries, true
	}
	for i, e := range entries {
		if strings.EqualFold(e.name, pref) {
			return append([]backendEntry{e}, append(entries[:i:i], entries[i+1:]...)...), true
		}
	}
	return entries, false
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
	entries := make([]backendEntry, len(s.backends))
	copy(entries, s.backends)
	s.mu.Unlock()
	for _, e := range entries {
		if wb, ok := e.impl.(watchBackend); ok {
			go s.watchLoop(child, e.name, wb)
		}
	}
}

func (s *Service) watchLoop(ctx context.Context, name string, wb watchBackend) {
	backoff := time.Second
	for {
		_ = wb.Watch(ctx, func(ev Event) {
			if ev.Backend == "" {
				ev.Backend = name
			}
			s.emit(ev)
		})
		if ctx.Err() != nil {
			return
		}
		s.emit(Event{Type: "changed", Facility: "server", Backend: name})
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
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	stop := s.startStop
	entries := make([]backendEntry, len(s.backends))
	copy(entries, s.backends)
	s.mu.Unlock()
	if stop != nil {
		stop()
	}
	var firstErr error
	for _, e := range entries {
		if c, ok := e.impl.(io.Closer); ok {
			if err := c.Close(); err != nil && firstErr == nil {
				firstErr = err
			}
		}
	}
	return firstErr
}

func (s *Service) backendStatuses() []BackendStatus {
	_, known := s.orderedBackends()
	out := make([]BackendStatus, 0, len(s.backends))
	for _, e := range s.backends {
		st := BackendStatus{Name: e.name, Available: known}
		if _, ok := e.impl.(snapshotBackend); ok {
			st.Observer = true
		}
		if _, ok := e.impl.(watchBackend); ok {
			st.Watch = true
		}
		if _, ok := e.impl.(deviceController); ok {
			st.DeviceControl = true
			st.SuspendControl = true
		}
		if _, ok := e.impl.(streamController); ok {
			st.StreamControl = true
		}
		if _, ok := e.impl.(cardController); ok {
			st.CardControl = true
		}
		out = append(out, st)
	}
	return out
}

func (s *Service) Snapshot(ctx context.Context) (Snapshot, error) {
	if s.disabled {
		return Snapshot{}, fmt.Errorf("%w: audio service disabled", ErrUnavailable)
	}
	entries, known := s.orderedBackends()
	if !known {
		return Snapshot{}, fmt.Errorf("%w: unknown audio backend %q", ErrUnavailable, s.pref)
	}
	var merged Snapshot
	var firstErr error
	anyOK := false
	seenDevices := map[string]bool{}
	seenStreams := map[string]bool{}
	seenCards := map[string]bool{}
	for _, e := range entries {
		sb, ok := e.impl.(snapshotBackend)
		if !ok {
			continue
		}
		snap, err := sb.Snapshot(ctx)
		if err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		if !anyOK {
			merged.Server = snap.Server
			anyOK = true
		}
		for _, d := range snap.Sinks {
			key := string(d.Kind) + "/" + d.Name
			if !seenDevices[key] {
				seenDevices[key] = true
				merged.Sinks = append(merged.Sinks, d)
			}
		}
		for _, d := range snap.Sources {
			key := string(d.Kind) + "/" + d.Name
			if !seenDevices[key] {
				seenDevices[key] = true
				merged.Sources = append(merged.Sources, d)
			}
		}
		for _, st := range snap.Streams {
			key := e.name + "/" + string(st.Kind) + "/" + fmt.Sprint(st.Index)
			if !seenStreams[key] {
				seenStreams[key] = true
				merged.Streams = append(merged.Streams, st)
			}
		}
		for _, c := range snap.Cards {
			key := e.name + "/" + c.Name
			if !seenCards[key] {
				seenCards[key] = true
				merged.Cards = append(merged.Cards, c)
			}
		}
	}
	if !anyOK {
		if firstErr != nil {
			return Snapshot{}, firstErr
		}
		return Snapshot{}, ErrUnavailable
	}
	return merged, nil
}

func (s *Service) Status(ctx context.Context) (Status, error) {
	st := Status{
		Disabled:    s.disabled,
		Backends:    s.backendStatuses(),
		Preferences: map[string]string{"backend": s.pref},
	}
	if s.disabled {
		st.State = "disabled"
		return st, nil
	}
	snap, err := s.Snapshot(ctx)
	if err != nil {
		st.State = "unavailable"
		return st, nil
	}
	st.State = "available"
	server := snap.Server
	st.Server = &server
	st.Backend = server.Backend
	return st, nil
}

func (s *Service) Capabilities(ctx context.Context) (Capabilities, error) {
	caps := Capabilities{
		Backends:    s.backendStatuses(),
		Preferences: map[string]string{"backend": s.pref},
		Effective:   map[string]string{},
	}
	if s.disabled {
		return caps, nil
	}
	if snap, err := s.Snapshot(ctx); err == nil {
		caps.Effective["backend"] = snap.Server.Backend
	}
	return caps, nil
}

func parseDeviceKind(kind string) (DeviceKind, error) {
	switch DeviceKind(kind) {
	case DeviceSink:
		return DeviceSink, nil
	case DeviceSource:
		return DeviceSource, nil
	default:
		return "", fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func parseStreamKind(kind string) (StreamKind, error) {
	switch StreamKind(kind) {
	case StreamPlayback:
		return StreamPlayback, nil
	case StreamRecord:
		return StreamRecord, nil
	default:
		return "", fmt.Errorf("kind must be %q or %q", StreamPlayback, StreamRecord)
	}
}

func (s *Service) Devices(ctx context.Context, kind string) ([]Device, error) {
	snap, err := s.Snapshot(ctx)
	if err != nil {
		return nil, err
	}
	switch kind {
	case "", "sink":
		out := snap.Sinks
		if kind == "sink" {
			return out, nil
		}
		return append(out, snap.Sources...), nil
	case "source":
		return snap.Sources, nil
	default:
		return nil, fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (s *Service) Streams(ctx context.Context, kind string) ([]Stream, error) {
	snap, err := s.Snapshot(ctx)
	if err != nil {
		return nil, err
	}
	if kind == "" {
		return snap.Streams, nil
	}
	sk, err := parseStreamKind(kind)
	if err != nil {
		return nil, err
	}
	var out []Stream
	for _, st := range snap.Streams {
		if st.Kind == sk {
			out = append(out, st)
		}
	}
	return out, nil
}

func (s *Service) Cards(ctx context.Context) ([]Card, error) {
	snap, err := s.Snapshot(ctx)
	if err != nil {
		return nil, err
	}
	return snap.Cards, nil
}

func validateVolume(v float64) error {
	if math.IsNaN(v) || math.IsInf(v, 0) || v < 0 {
		return fmt.Errorf("volume must be a finite number >= 0")
	}
	return nil
}

func (s *Service) resolveDevice(ctx context.Context, kind DeviceKind, name string) (backendEntry, *Device, error) {
	entries, known := s.orderedBackends()
	if !known {
		return backendEntry{}, nil, fmt.Errorf("%w: unknown audio backend %q", ErrUnavailable, s.pref)
	}
	var firstErr error
	anyOK := false
	for _, e := range entries {
		sb, ok := e.impl.(snapshotBackend)
		if !ok {
			continue
		}
		snap, err := sb.Snapshot(ctx)
		if err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		anyOK = true
		list := snap.Sources
		if kind == DeviceSink {
			list = snap.Sinks
		}
		for i := range list {
			if list[i].Name == name {
				return e, &list[i], nil
			}
		}
	}
	if anyOK {
		return backendEntry{}, nil, fmt.Errorf("%w: %s %q", ErrNotFound, kind, name)
	}
	if firstErr != nil {
		return backendEntry{}, nil, firstErr
	}
	return backendEntry{}, nil, ErrUnavailable
}

func (s *Service) deviceControllerFor(ctx context.Context, kindStr, name string) (backendEntry, deviceController, *Device, DeviceKind, error) {
	kind, err := parseDeviceKind(kindStr)
	if err != nil {
		return backendEntry{}, nil, nil, "", err
	}
	if name == "" {
		return backendEntry{}, nil, nil, "", fmt.Errorf("device is required")
	}
	entry, dev, err := s.resolveDevice(ctx, kind, name)
	if err != nil {
		return backendEntry{}, nil, nil, "", err
	}
	dc, ok := entry.impl.(deviceController)
	if !ok {
		return backendEntry{}, nil, nil, "", fmt.Errorf("%w: backend %q cannot control devices", ErrUnsupported, entry.name)
	}
	return entry, dc, dev, kind, nil
}

func (s *Service) SetDeviceVolume(ctx context.Context, kind, name string, volume float64) error {
	if err := validateVolume(volume); err != nil {
		return err
	}
	_, dc, _, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	return dc.SetDeviceVolume(ctx, k, name, volume)
}

func (s *Service) AdjustDeviceVolume(ctx context.Context, kind, name string, delta float64) error {
	if math.IsNaN(delta) || math.IsInf(delta, 0) {
		return fmt.Errorf("delta must be a finite number")
	}
	_, dc, dev, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	target := dev.Volume + delta
	if target < 0 {
		target = 0
	}
	return dc.SetDeviceVolume(ctx, k, name, target)
}

func (s *Service) SetDeviceMute(ctx context.Context, kind, name string, muted bool) error {
	_, dc, _, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	return dc.SetDeviceMute(ctx, k, name, muted)
}

func (s *Service) SetDefaultDevice(ctx context.Context, kind, name string) error {
	_, dc, _, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	return dc.SetDefaultDevice(ctx, k, name)
}

func (s *Service) SetDevicePort(ctx context.Context, kind, name, port string) error {
	if port == "" {
		return fmt.Errorf("port is required")
	}
	_, dc, _, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	return dc.SetDevicePort(ctx, k, name, port)
}

func (s *Service) SuspendDevice(ctx context.Context, kind, name string, suspend bool) error {
	_, dc, _, k, err := s.deviceControllerFor(ctx, kind, name)
	if err != nil {
		return err
	}
	return dc.SuspendDevice(ctx, k, name, suspend)
}

func (s *Service) resolveStream(ctx context.Context, kind StreamKind, index uint32) (backendEntry, *Stream, Snapshot, error) {
	entries, known := s.orderedBackends()
	if !known {
		return backendEntry{}, nil, Snapshot{}, fmt.Errorf("%w: unknown audio backend %q", ErrUnavailable, s.pref)
	}
	var firstErr error
	anyOK := false
	for _, e := range entries {
		sb, ok := e.impl.(snapshotBackend)
		if !ok {
			continue
		}
		snap, err := sb.Snapshot(ctx)
		if err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		anyOK = true
		for i := range snap.Streams {
			if snap.Streams[i].Kind == kind && snap.Streams[i].Index == index {
				return e, &snap.Streams[i], snap, nil
			}
		}
	}
	if anyOK {
		return backendEntry{}, nil, Snapshot{}, fmt.Errorf("%w: %s stream %d", ErrNotFound, kind, index)
	}
	if firstErr != nil {
		return backendEntry{}, nil, Snapshot{}, firstErr
	}
	return backendEntry{}, nil, Snapshot{}, ErrUnavailable
}

func (s *Service) streamControllerFor(ctx context.Context, kindStr string, index uint32) (backendEntry, streamController, *Stream, Snapshot, StreamKind, error) {
	kind := StreamPlayback
	if kindStr != "" {
		k, err := parseStreamKind(kindStr)
		if err != nil {
			return backendEntry{}, nil, nil, Snapshot{}, "", err
		}
		kind = k
	}
	entry, stream, snap, err := s.resolveStream(ctx, kind, index)
	if err != nil {
		return backendEntry{}, nil, nil, Snapshot{}, "", err
	}
	sc, ok := entry.impl.(streamController)
	if !ok {
		return backendEntry{}, nil, nil, Snapshot{}, "", fmt.Errorf("%w: backend %q cannot control streams", ErrUnsupported, entry.name)
	}
	return entry, sc, stream, snap, kind, nil
}

func (s *Service) SetStreamVolume(ctx context.Context, kind string, index uint32, volume float64) error {
	if err := validateVolume(volume); err != nil {
		return err
	}
	_, sc, stream, _, k, err := s.streamControllerFor(ctx, kind, index)
	if err != nil {
		return err
	}
	if !stream.HasVolume || !stream.VolumeWritable {
		return fmt.Errorf("%w: stream %d volume is not writable", ErrUnsupported, index)
	}
	return sc.SetStreamVolume(ctx, k, index, volume)
}

func (s *Service) AdjustStreamVolume(ctx context.Context, kind string, index uint32, delta float64) error {
	if math.IsNaN(delta) || math.IsInf(delta, 0) {
		return fmt.Errorf("delta must be a finite number")
	}
	_, sc, stream, _, k, err := s.streamControllerFor(ctx, kind, index)
	if err != nil {
		return err
	}
	if !stream.HasVolume || !stream.VolumeWritable {
		return fmt.Errorf("%w: stream %d volume is not writable", ErrUnsupported, index)
	}
	target := stream.Volume + delta
	if target < 0 {
		target = 0
	}
	return sc.SetStreamVolume(ctx, k, index, target)
}

func (s *Service) SetStreamMute(ctx context.Context, kind string, index uint32, muted bool) error {
	_, sc, _, _, k, err := s.streamControllerFor(ctx, kind, index)
	if err != nil {
		return err
	}
	return sc.SetStreamMute(ctx, k, index, muted)
}

func (s *Service) MoveStream(ctx context.Context, kind string, index uint32, device string) error {
	if device == "" {
		return fmt.Errorf("device is required")
	}
	_, sc, _, snap, k, err := s.streamControllerFor(ctx, kind, index)
	if err != nil {
		return err
	}
	list := snap.Sinks
	if k == StreamRecord {
		list = snap.Sources
	}
	found := false
	for _, d := range list {
		if d.Name == device {
			found = true
			break
		}
	}
	if !found {
		return fmt.Errorf("%w: device %q", ErrNotFound, device)
	}
	return sc.MoveStream(ctx, k, index, device)
}

func (s *Service) KillStream(ctx context.Context, kind string, index uint32) error {
	_, sc, _, _, k, err := s.streamControllerFor(ctx, kind, index)
	if err != nil {
		return err
	}
	return sc.KillStream(ctx, k, index)
}

func (s *Service) SetCardProfile(ctx context.Context, card, profile string) error {
	if card == "" {
		return fmt.Errorf("card is required")
	}
	if profile == "" {
		return fmt.Errorf("profile is required")
	}
	entries, known := s.orderedBackends()
	if !known {
		return fmt.Errorf("%w: unknown audio backend %q", ErrUnavailable, s.pref)
	}
	var firstErr error
	anyOK := false
	for _, e := range entries {
		sb, ok := e.impl.(snapshotBackend)
		if !ok {
			continue
		}
		snap, err := sb.Snapshot(ctx)
		if err != nil {
			if firstErr == nil {
				firstErr = err
			}
			continue
		}
		anyOK = true
		for _, c := range snap.Cards {
			if c.Name != card {
				continue
			}
			cc, ok := e.impl.(cardController)
			if !ok {
				return fmt.Errorf("%w: backend %q cannot control cards", ErrUnsupported, e.name)
			}
			return cc.SetCardProfile(ctx, card, profile)
		}
	}
	if anyOK {
		return fmt.Errorf("%w: card %q", ErrNotFound, card)
	}
	if firstErr != nil {
		return firstErr
	}
	return ErrUnavailable
}
