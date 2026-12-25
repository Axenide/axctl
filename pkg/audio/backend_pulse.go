package audio

import (
	"context"
	"fmt"
)

// pulseBackend will become the adapter over axctl's own PulseAudio native
// protocol client. Until that client lands it reports unavailable honestly.
type pulseBackend struct{}

func newPulseBackend() *pulseBackend { return &pulseBackend{} }

func (b *pulseBackend) Name() string { return "pulse" }

func errPulseNotWired() error {
	return fmt.Errorf("%w: native pulse client not wired yet", ErrUnavailable)
}

func (b *pulseBackend) Snapshot(ctx context.Context) (Snapshot, error) {
	return Snapshot{}, errPulseNotWired()
}

func (b *pulseBackend) Watch(ctx context.Context, emit func(Event)) error {
	<-ctx.Done()
	return ctx.Err()
}

func (b *pulseBackend) SetDeviceVolume(ctx context.Context, kind DeviceKind, name string, volume float64) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetDeviceMute(ctx context.Context, kind DeviceKind, name string, muted bool) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetDefaultDevice(ctx context.Context, kind DeviceKind, name string) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetDevicePort(ctx context.Context, kind DeviceKind, name, port string) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SuspendDevice(ctx context.Context, kind DeviceKind, name string, suspend bool) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetStreamVolume(ctx context.Context, kind StreamKind, index uint32, volume float64) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetStreamMute(ctx context.Context, kind StreamKind, index uint32, muted bool) error {
	return errPulseNotWired()
}

func (b *pulseBackend) MoveStream(ctx context.Context, kind StreamKind, index uint32, device string) error {
	return errPulseNotWired()
}

func (b *pulseBackend) KillStream(ctx context.Context, kind StreamKind, index uint32) error {
	return errPulseNotWired()
}

func (b *pulseBackend) SetCardProfile(ctx context.Context, card, profile string) error {
	return errPulseNotWired()
}
