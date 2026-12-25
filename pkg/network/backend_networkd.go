package network

import (
	"context"
	"fmt"
	"sync"

	"github.com/godbus/dbus/v5"
)

const networkdDest = "org.freedesktop.network1"

type networkdBackend struct {
	mu    sync.Mutex
	conn  *dbus.Conn
	owned bool
}

func newNetworkdBackend(conn *dbus.Conn) *networkdBackend {
	b := &networkdBackend{}
	if conn != nil {
		b.conn = conn
	}
	return b
}

func (b *networkdBackend) Name() string { return BackendSystemdNetworkd }

func (b *networkdBackend) ensureConn(ctx context.Context) (*dbus.Conn, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.conn != nil {
		return b.conn, nil
	}
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return nil, err
	}
	b.conn = conn
	b.owned = true
	return conn, nil
}

func (b *networkdBackend) Close() error {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.owned && b.conn != nil {
		err := b.conn.Close()
		b.conn = nil
		b.owned = false
		return err
	}
	return nil
}

func (b *networkdBackend) Probe(ctx context.Context) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	var owner string
	call := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, networkdDest)
	if call.Err != nil {
		return fmt.Errorf("%w: systemd-networkd has no owner on the system bus", ErrUnavailable)
	}
	if err := call.Store(&owner); err != nil || owner == "" {
		return fmt.Errorf("%w: systemd-networkd has no owner on the system bus", ErrUnavailable)
	}
	return nil
}

func (b *networkdBackend) ListDevices(ctx context.Context) ([]Device, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	return []Device{}, nil
}
