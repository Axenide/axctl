package audio

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"sync"
	"time"

	"axctl/pkg/audio/pulse"
)

const pulseCallTimeout = 15 * time.Second

type pulseBackend struct {
	mu     sync.Mutex
	client *pulse.Client
}

func newPulseBackend() *pulseBackend { return &pulseBackend{} }

func (b *pulseBackend) Name() string { return "pulse" }

func (b *pulseBackend) Close() error {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.client == nil {
		return nil
	}
	err := b.client.Close()
	b.client = nil
	return err
}

func callCtx(ctx context.Context) (context.Context, context.CancelFunc) {
	return context.WithTimeout(ctx, pulseCallTimeout)
}

func (b *pulseBackend) clientFor(ctx context.Context) (*pulse.Client, error) {
	b.mu.Lock()
	defer b.mu.Unlock()

	if b.client != nil {
		select {
		case <-b.client.Done():
			b.client = nil
		default:
			return b.client, nil
		}
	}

	c, err := pulse.Connect(ctx, pulse.Options{Name: "axctl"})
	if err != nil {
		return nil, mapPulseErr(err)
	}

	b.client = c
	return c, nil
}

func mapPulseErr(err error) error {
	if err == nil {
		return nil
	}

	var perr pulse.Error
	if errors.As(err, &perr) {
		switch perr {
		case pulse.ErrNoEntity:
			return fmt.Errorf("%w: %v", ErrNotFound, err)
		case pulse.ErrAccess, pulse.ErrAuthKey:
			return fmt.Errorf("%w: %v", ErrPermission, err)
		case pulse.ErrNotSupported, pulse.ErrNotImplemented, pulse.ErrObsolete, pulse.ErrVersion:
			return fmt.Errorf("%w: %v", ErrUnsupported, err)
		case pulse.ErrConnectionRefused, pulse.ErrConnectionTerminated, pulse.ErrKilled:
			return fmt.Errorf("%w: %v", ErrUnavailable, err)
		}
		return err
	}

	if errors.Is(err, pulse.ErrDisconnected) || errors.Is(err, pulse.ErrClosed) ||
		errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded) {
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}

	return fmt.Errorf("%w: %v", ErrUnavailable, err)
}

func copyProps(p pulse.Proplist) map[string]string {
	if len(p) == 0 {
		return nil
	}
	out := make(map[string]string, len(p))
	for k, v := range p {
		out[k] = v
	}
	return out
}

func channelVolumes(vol pulse.CVolume, cmap pulse.ChannelMap) []ChannelVolume {
	if len(vol) == 0 {
		return nil
	}
	out := make([]ChannelVolume, len(vol))
	for i, v := range vol {
		name := fmt.Sprintf("channel-%d", i+1)
		if i < len(cmap) {
			if s := cmap[i].String(); s != "" {
				name = s
			}
		}
		cv := ChannelVolume{
			Channel: name,
			Value:   uint32(v),
			Percent: float64(uint32(v)) / float64(pulse.VolumeNorm) * 100,
		}
		if v > 0 {
			db := v.DB()
			cv.DB = &db
		}
		out[i] = cv
	}
	return out
}

func deviceChannels(cmap pulse.ChannelMap, vol pulse.CVolume) int {
	if len(cmap) > 0 {
		return len(cmap)
	}
	return len(vol)
}

func cardIndexOrZero(idx uint32) uint32 {
	if idx == pulse.InvalidIndex {
		return 0
	}
	return idx
}

func convertPorts(ports []pulse.Port) []Port {
	if len(ports) == 0 {
		return nil
	}
	out := make([]Port, len(ports))
	for i, p := range ports {
		out[i] = Port{
			Name:        p.Name,
			Description: p.Description,
			Priority:    p.Priority,
			Available:   p.Available != pulse.AvailableNo,
		}
	}
	return out
}

func volumeFraction(vol pulse.CVolume) float64 {
	if len(vol) == 0 {
		return 0
	}
	return float64(uint32(vol.Avg())) / float64(pulse.VolumeNorm)
}

func deviceFromSink(s pulse.Sink, isDefault bool) Device {
	return Device{
		ID:          s.Name,
		Index:       s.Index,
		Name:        s.Name,
		Description: s.Description,
		Kind:        DeviceSink,
		Backend:     "pulse",
		Default:     isDefault,
		Muted:       s.Mute,
		Volume:      volumeFraction(s.Volume),
		Volumes:     channelVolumes(s.Volume, s.ChannelMap),
		Channels:    deviceChannels(s.ChannelMap, s.Volume),
		SampleRate:  s.SampleSpec.Rate,
		State:       s.State.String(),
		Driver:      s.Driver,
		CardIndex:   cardIndexOrZero(s.Card),
		ActivePort:  s.ActivePort,
		Ports:       convertPorts(s.Ports),
		BaseVolume:  s.BaseVolume.Linear(),
		Properties:  copyProps(s.Properties),
	}
}

func deviceFromSource(s pulse.Source, isDefault bool) Device {
	return Device{
		ID:          s.Name,
		Index:       s.Index,
		Name:        s.Name,
		Description: s.Description,
		Kind:        DeviceSource,
		Backend:     "pulse",
		Default:     isDefault,
		Muted:       s.Mute,
		Volume:      volumeFraction(s.Volume),
		Volumes:     channelVolumes(s.Volume, s.ChannelMap),
		Channels:    deviceChannels(s.ChannelMap, s.Volume),
		SampleRate:  s.SampleSpec.Rate,
		State:       s.State.String(),
		Driver:      s.Driver,
		Monitor:     s.MonitorOfName != "" || strings.HasSuffix(s.Name, ".monitor"),
		CardIndex:   cardIndexOrZero(s.Card),
		ActivePort:  s.ActivePort,
		Ports:       convertPorts(s.Ports),
		BaseVolume:  s.BaseVolume.Linear(),
		Properties:  copyProps(s.Properties),
	}
}

func streamApplication(props pulse.Proplist, fallback string) string {
	if props == nil {
		return fallback
	}
	if v := props["application.name"]; v != "" {
		return v
	}
	if v := props["media.name"]; v != "" {
		return v
	}
	return fallback
}

func streamFromSinkInput(s pulse.SinkInput, deviceNames map[uint32]string) Stream {
	return Stream{
		Index:          s.Index,
		Kind:           StreamPlayback,
		Backend:        "pulse",
		Name:           s.Name,
		Application:    streamApplication(s.Properties, s.Name),
		Binary:         s.Properties["application.process.binary"],
		Icon:           s.Properties["application.icon_name"],
		MediaName:      s.Properties["media.name"],
		ClientIndex:    s.Client,
		DeviceIndex:    s.Sink,
		DeviceName:     deviceNames[s.Sink],
		Muted:          s.Mute,
		Corked:         s.Corked,
		HasVolume:      s.HasVolume,
		VolumeWritable: s.VolumeWritable,
		Volume:         volumeFraction(s.Volume),
		Volumes:        channelVolumes(s.Volume, s.ChannelMap),
		Driver:         s.Driver,
		Properties:     copyProps(s.Properties),
	}
}

func streamFromSourceOutput(s pulse.SourceOutput, deviceNames map[uint32]string) Stream {
	return Stream{
		Index:          s.Index,
		Kind:           StreamRecord,
		Backend:        "pulse",
		Name:           s.Name,
		Application:    streamApplication(s.Properties, s.Name),
		Binary:         s.Properties["application.process.binary"],
		Icon:           s.Properties["application.icon_name"],
		MediaName:      s.Properties["media.name"],
		ClientIndex:    s.Client,
		DeviceIndex:    s.Source,
		DeviceName:     deviceNames[s.Source],
		Muted:          s.Mute,
		Corked:         s.Corked,
		HasVolume:      s.HasVolume,
		VolumeWritable: s.VolumeWritable,
		Volume:         volumeFraction(s.Volume),
		Volumes:        channelVolumes(s.Volume, s.ChannelMap),
		Driver:         s.Driver,
		Properties:     copyProps(s.Properties),
	}
}

func cardFromPulse(c pulse.Card) Card {
	out := Card{
		Index:         c.Index,
		Name:          c.Name,
		Backend:       "pulse",
		Driver:        c.Driver,
		ActiveProfile: c.ActiveProfile,
		Properties:    copyProps(c.Properties),
	}
	if out.Properties != nil {
		out.Description = out.Properties["device.description"]
	}
	for _, p := range c.Profiles {
		out.Profiles = append(out.Profiles, Profile{
			Name:        p.Name,
			Description: p.Description,
			Sinks:       p.Sinks,
			Sources:     p.Sources,
			Priority:    p.Priority,
			Available:   p.Available,
		})
	}
	for _, p := range c.Ports {
		direction := ""
		switch p.Direction {
		case pulse.DirectionOutput:
			direction = "output"
		case pulse.DirectionInput:
			direction = "input"
		}
		out.Ports = append(out.Ports, CardPort{
			Name:        p.Name,
			Description: p.Description,
			Direction:   direction,
			Priority:    p.Priority,
			Available:   p.Available != pulse.AvailableNo,
			Profiles:    p.Profiles,
		})
	}
	return out
}

func (b *pulseBackend) Snapshot(ctx context.Context) (Snapshot, error) {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return Snapshot{}, err
	}

	info, err := client.ServerInfo(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}

	snap := Snapshot{
		Server: ServerInfo{
			Name:          info.Name,
			Version:       info.Version,
			Protocol:      client.Version(),
			User:          info.User,
			Host:          info.Host,
			DefaultSink:   info.DefaultSink,
			DefaultSource: info.DefaultSource,
			IsPipeWire:    strings.Contains(info.Name, "PipeWire"),
			Backend:       "pulse",
		},
	}

	sinks, err := client.Sinks(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}
	sinkNames := make(map[uint32]string, len(sinks))
	for _, s := range sinks {
		snap.Sinks = append(snap.Sinks, deviceFromSink(s, s.Name == info.DefaultSink))
		sinkNames[s.Index] = s.Name
	}

	sources, err := client.Sources(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}
	sourceNames := make(map[uint32]string, len(sources))
	for _, s := range sources {
		snap.Sources = append(snap.Sources, deviceFromSource(s, s.Name == info.DefaultSource))
		sourceNames[s.Index] = s.Name
	}

	sinkInputs, err := client.SinkInputs(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}
	for _, s := range sinkInputs {
		snap.Streams = append(snap.Streams, streamFromSinkInput(s, sinkNames))
	}

	sourceOutputs, err := client.SourceOutputs(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}
	for _, s := range sourceOutputs {
		snap.Streams = append(snap.Streams, streamFromSourceOutput(s, sourceNames))
	}

	cards, err := client.Cards(cctx)
	if err != nil {
		return Snapshot{}, mapPulseErr(err)
	}
	for _, c := range cards {
		snap.Cards = append(snap.Cards, cardFromPulse(c))
	}

	return snap, nil
}

func (b *pulseBackend) Watch(ctx context.Context, emit func(Event)) error {
	client, err := b.clientFor(ctx)
	if err != nil {
		return err
	}

	events, err := client.Subscribe(ctx, pulse.MaskAll)
	if err != nil {
		return mapPulseErr(err)
	}

	for ev := range events {
		emit(Event{
			Type:     ev.Type.String(),
			Facility: ev.Facility.String(),
			Index:    ev.Index,
			Backend:  "pulse",
		})
	}

	if ctx.Err() != nil {
		return ctx.Err()
	}

	if err := client.Err(); err != nil {
		return mapPulseErr(err)
	}

	return ErrUnavailable
}

func scaleCVolume(cur pulse.CVolume, target float64) pulse.CVolume {
	targetValue := target * float64(pulse.VolumeNorm)
	if len(cur) == 0 {
		return pulse.CVolume{clampPulseVolume(targetValue)}
	}

	avg := float64(uint32(cur.Avg()))
	out := make(pulse.CVolume, len(cur))
	for i, v := range cur {
		var nv float64
		if avg > 0 {
			nv = float64(uint32(v)) * targetValue / avg
		} else {
			nv = targetValue
		}
		out[i] = clampPulseVolume(nv)
	}
	return out
}

func clampPulseVolume(v float64) pulse.Volume {
	if v <= 0 {
		return 0
	}
	if v >= float64(pulse.VolumeMax) {
		return pulse.VolumeMax
	}
	return pulse.Volume(uint32(v))
}

func (b *pulseBackend) SetDeviceVolume(ctx context.Context, kind DeviceKind, name string, volume float64) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case DeviceSink:
		dev, err := client.Sink(cctx, name)
		if err != nil {
			return mapPulseErr(err)
		}
		return mapPulseErr(client.SetSinkVolume(cctx, name, scaleCVolume(dev.Volume, volume)))
	case DeviceSource:
		dev, err := client.Source(cctx, name)
		if err != nil {
			return mapPulseErr(err)
		}
		return mapPulseErr(client.SetSourceVolume(cctx, name, scaleCVolume(dev.Volume, volume)))
	default:
		return fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (b *pulseBackend) SetDeviceMute(ctx context.Context, kind DeviceKind, name string, muted bool) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case DeviceSink:
		return mapPulseErr(client.SetSinkMute(cctx, name, muted))
	case DeviceSource:
		return mapPulseErr(client.SetSourceMute(cctx, name, muted))
	default:
		return fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (b *pulseBackend) SetDefaultDevice(ctx context.Context, kind DeviceKind, name string) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case DeviceSink:
		return mapPulseErr(client.SetDefaultSink(cctx, name))
	case DeviceSource:
		return mapPulseErr(client.SetDefaultSource(cctx, name))
	default:
		return fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (b *pulseBackend) SetDevicePort(ctx context.Context, kind DeviceKind, name, port string) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case DeviceSink:
		return mapPulseErr(client.SetSinkPort(cctx, name, port))
	case DeviceSource:
		return mapPulseErr(client.SetSourcePort(cctx, name, port))
	default:
		return fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (b *pulseBackend) SuspendDevice(ctx context.Context, kind DeviceKind, name string, suspend bool) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	info, err := client.ServerInfo(cctx)
	if err != nil {
		return mapPulseErr(err)
	}
	if strings.Contains(info.Name, "PipeWire") {
		return fmt.Errorf("%w: suspend/resume is a no-op under pipewire-pulse", ErrUnsupported)
	}

	switch kind {
	case DeviceSink:
		return mapPulseErr(client.SuspendSink(cctx, name, suspend))
	case DeviceSource:
		return mapPulseErr(client.SuspendSource(cctx, name, suspend))
	default:
		return fmt.Errorf("kind must be %q or %q", DeviceSink, DeviceSource)
	}
}

func (b *pulseBackend) SetStreamVolume(ctx context.Context, kind StreamKind, index uint32, volume float64) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case StreamPlayback:
		stream, err := client.SinkInput(cctx, index)
		if err != nil {
			return mapPulseErr(err)
		}
		return mapPulseErr(client.SetSinkInputVolume(cctx, index, scaleCVolume(stream.Volume, volume)))
	case StreamRecord:
		stream, err := client.SourceOutput(cctx, index)
		if err != nil {
			return mapPulseErr(err)
		}
		return mapPulseErr(client.SetSourceOutputVolume(cctx, index, scaleCVolume(stream.Volume, volume)))
	default:
		return fmt.Errorf("kind must be %q or %q", StreamPlayback, StreamRecord)
	}
}

func (b *pulseBackend) SetStreamMute(ctx context.Context, kind StreamKind, index uint32, muted bool) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case StreamPlayback:
		return mapPulseErr(client.SetSinkInputMute(cctx, index, muted))
	case StreamRecord:
		return mapPulseErr(client.SetSourceOutputMute(cctx, index, muted))
	default:
		return fmt.Errorf("kind must be %q or %q", StreamPlayback, StreamRecord)
	}
}

func (b *pulseBackend) MoveStream(ctx context.Context, kind StreamKind, index uint32, device string) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case StreamPlayback:
		return mapPulseErr(client.MoveSinkInput(cctx, index, device))
	case StreamRecord:
		return mapPulseErr(client.MoveSourceOutput(cctx, index, device))
	default:
		return fmt.Errorf("kind must be %q or %q", StreamPlayback, StreamRecord)
	}
}

func (b *pulseBackend) KillStream(ctx context.Context, kind StreamKind, index uint32) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	switch kind {
	case StreamPlayback:
		return mapPulseErr(client.KillSinkInput(cctx, index))
	case StreamRecord:
		return mapPulseErr(client.KillSourceOutput(cctx, index))
	default:
		return fmt.Errorf("kind must be %q or %q", StreamPlayback, StreamRecord)
	}
}

func (b *pulseBackend) SetCardProfile(ctx context.Context, card, profile string) error {
	cctx, cancel := callCtx(ctx)
	defer cancel()

	client, err := b.clientFor(cctx)
	if err != nil {
		return err
	}

	return mapPulseErr(client.SetCardProfile(cctx, card, profile))
}
