package audio

import "context"

type Backend interface {
	Name() string
}

type snapshotBackend interface {
	Backend
	Snapshot(ctx context.Context) (Snapshot, error)
}

type watchBackend interface {
	Backend
	Watch(ctx context.Context, emit func(Event)) error
}

type deviceController interface {
	Backend
	SetDeviceVolume(ctx context.Context, kind DeviceKind, name string, volume float64) error
	SetDeviceMute(ctx context.Context, kind DeviceKind, name string, muted bool) error
	SetDefaultDevice(ctx context.Context, kind DeviceKind, name string) error
	SetDevicePort(ctx context.Context, kind DeviceKind, name, port string) error
	SuspendDevice(ctx context.Context, kind DeviceKind, name string, suspend bool) error
}

type streamController interface {
	Backend
	SetStreamVolume(ctx context.Context, kind StreamKind, index uint32, volume float64) error
	SetStreamMute(ctx context.Context, kind StreamKind, index uint32, muted bool) error
	MoveStream(ctx context.Context, kind StreamKind, index uint32, device string) error
	KillStream(ctx context.Context, kind StreamKind, index uint32) error
}

type cardController interface {
	Backend
	SetCardProfile(ctx context.Context, card, profile string) error
}
