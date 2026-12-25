package audio

import (
	"context"
	"errors"
	"testing"
)

type fakeBackend struct {
	snap  Snapshot
	calls []string
}

func (f *fakeBackend) Name() string { return "fake" }

func (f *fakeBackend) Snapshot(ctx context.Context) (Snapshot, error) { return f.snap, nil }

func (f *fakeBackend) Watch(ctx context.Context, emit func(Event)) error {
	<-ctx.Done()
	return ctx.Err()
}

func (f *fakeBackend) SetDeviceVolume(ctx context.Context, kind DeviceKind, name string, volume float64) error {
	f.calls = append(f.calls, "device-volume")
	return nil
}

func (f *fakeBackend) SetDeviceMute(ctx context.Context, kind DeviceKind, name string, muted bool) error {
	f.calls = append(f.calls, "device-mute")
	return nil
}

func (f *fakeBackend) SetDefaultDevice(ctx context.Context, kind DeviceKind, name string) error {
	f.calls = append(f.calls, "default")
	return nil
}

func (f *fakeBackend) SetDevicePort(ctx context.Context, kind DeviceKind, name, port string) error {
	f.calls = append(f.calls, "port")
	return nil
}

func (f *fakeBackend) SuspendDevice(ctx context.Context, kind DeviceKind, name string, suspend bool) error {
	f.calls = append(f.calls, "suspend")
	return nil
}

func (f *fakeBackend) SetStreamVolume(ctx context.Context, kind StreamKind, index uint32, volume float64) error {
	f.calls = append(f.calls, "stream-volume")
	return nil
}

func (f *fakeBackend) SetStreamMute(ctx context.Context, kind StreamKind, index uint32, muted bool) error {
	f.calls = append(f.calls, "stream-mute")
	return nil
}

func (f *fakeBackend) MoveStream(ctx context.Context, kind StreamKind, index uint32, device string) error {
	f.calls = append(f.calls, "move")
	return nil
}

func (f *fakeBackend) KillStream(ctx context.Context, kind StreamKind, index uint32) error {
	f.calls = append(f.calls, "kill")
	return nil
}

func (f *fakeBackend) SetCardProfile(ctx context.Context, card, profile string) error {
	f.calls = append(f.calls, "profile")
	return nil
}

type snapshotOnlyBackend struct{ snap Snapshot }

func (f *snapshotOnlyBackend) Name() string { return "observer" }

func (f *snapshotOnlyBackend) Snapshot(ctx context.Context) (Snapshot, error) { return f.snap, nil }

func testSnapshot() Snapshot {
	return Snapshot{
		Server: ServerInfo{Name: "fake-server", DefaultSink: "sink0", DefaultSource: "source0", Backend: "fake"},
		Sinks: []Device{
			{ID: "sink0", Index: 1, Name: "sink0", Kind: DeviceSink, Volume: 0.5, Default: true},
			{ID: "sink1", Index: 2, Name: "sink1", Kind: DeviceSink, Volume: 0.25},
		},
		Sources: []Device{
			{ID: "source0", Index: 3, Name: "source0", Kind: DeviceSource, Volume: 0.75, Default: true},
		},
		Streams: []Stream{
			{Index: 10, Kind: StreamPlayback, DeviceName: "sink0", Volume: 1, HasVolume: true, VolumeWritable: true},
			{Index: 11, Kind: StreamPlayback, DeviceName: "sink0", Volume: 1},
		},
		Cards: []Card{{Index: 5, Name: "card0", ActiveProfile: "hi-fi"}},
	}
}

func TestServiceDevicesAndWrites(t *testing.T) {
	fake := &fakeBackend{snap: testSnapshot()}
	svc := NewService(&Options{Backends: []any{fake}})
	ctx := context.Background()

	devices, err := svc.Devices(ctx, "")
	if err != nil || len(devices) != 3 {
		t.Fatalf("Devices = %v, %v", devices, err)
	}
	sinks, err := svc.Devices(ctx, "sink")
	if err != nil || len(sinks) != 2 {
		t.Fatalf("sinks = %v, %v", sinks, err)
	}
	if err := svc.SetDeviceVolume(ctx, "sink", "sink1", 0.9); err != nil {
		t.Fatal(err)
	}
	if err := svc.AdjustDeviceVolume(ctx, "sink", "sink0", -1); err != nil {
		t.Fatal(err)
	}
	if err := svc.SetDefaultDevice(ctx, "source", "source0"); err != nil {
		t.Fatal(err)
	}
	if err := svc.SetStreamVolume(ctx, "playback", 10, 0.4); err != nil {
		t.Fatal(err)
	}
	if err := svc.MoveStream(ctx, "playback", 10, "sink1"); err != nil {
		t.Fatal(err)
	}
	if err := svc.SetCardProfile(ctx, "card0", "off"); err != nil {
		t.Fatal(err)
	}
	want := []string{"device-volume", "device-volume", "default", "stream-volume", "move", "profile"}
	if len(fake.calls) != len(want) {
		t.Fatalf("calls = %v, want %v", fake.calls, want)
	}
	for i := range want {
		if fake.calls[i] != want[i] {
			t.Fatalf("calls = %v, want %v", fake.calls, want)
		}
	}
}

func TestServiceRejections(t *testing.T) {
	fake := &fakeBackend{snap: testSnapshot()}
	svc := NewService(&Options{Backends: []any{fake}})
	ctx := context.Background()

	if err := svc.SetDeviceVolume(ctx, "sink", "missing", 0.5); !errors.Is(err, ErrNotFound) {
		t.Fatalf("missing device err = %v", err)
	}
	if err := svc.SetDeviceVolume(ctx, "sink", "sink0", -0.1); err == nil {
		t.Fatal("negative volume accepted")
	}
	if err := svc.SetStreamVolume(ctx, "playback", 11, 0.5); !errors.Is(err, ErrUnsupported) {
		t.Fatalf("non-writable stream err = %v", err)
	}
	if err := svc.MoveStream(ctx, "playback", 10, "missing"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("move to missing err = %v", err)
	}
	if err := svc.SetCardProfile(ctx, "missing", "off"); !errors.Is(err, ErrNotFound) {
		t.Fatalf("missing card err = %v", err)
	}
	if len(fake.calls) != 0 {
		t.Fatalf("rejected calls reached backend: %v", fake.calls)
	}
}

func TestServiceUnsupportedAndDisabled(t *testing.T) {
	ctx := context.Background()
	svc := NewService(&Options{Backends: []any{&snapshotOnlyBackend{snap: testSnapshot()}}})
	if err := svc.SetDeviceMute(ctx, "sink", "sink0", true); !errors.Is(err, ErrUnsupported) {
		t.Fatalf("observer-only mute err = %v", err)
	}

	disabled := NewService(&Options{Disabled: true})
	if !disabled.Disabled() {
		t.Fatal("service not disabled")
	}
	if _, err := disabled.Devices(ctx, ""); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("disabled devices err = %v", err)
	}
	status, err := disabled.Status(ctx)
	if err != nil || status.State != "disabled" {
		t.Fatalf("disabled status = %v, %v", status, err)
	}

	unknown := NewService(&Options{Backend: "nope", Backends: []any{&fakeBackend{snap: testSnapshot()}}})
	if _, err := unknown.Devices(ctx, ""); !errors.Is(err, ErrUnavailable) {
		t.Fatalf("unknown backend err = %v", err)
	}
}
