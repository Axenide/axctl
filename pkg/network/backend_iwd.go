package network

import (
	"context"
	"fmt"
	"sync"

	"github.com/godbus/dbus/v5"
)

type iwdBackend struct {
	mu    sync.Mutex
	conn  *dbus.Conn
	owned bool
}

func NewIWDBackend(conn *dbus.Conn) *iwdBackend {
	b := &iwdBackend{}
	if conn != nil {
		b.conn = conn
	}
	return b
}

func (b *iwdBackend) Name() string { return BackendIWD }

func (b *iwdBackend) ensureConn(ctx context.Context) (*dbus.Conn, error) {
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

func (b *iwdBackend) Close() error {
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

func (b *iwdBackend) Probe(ctx context.Context) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	var owner string
	call := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, "net.connman.iwd")
	if call.Err != nil {
		return fmt.Errorf("%w: iwd has no owner on the system bus", ErrUnavailable)
	}
	if err := call.Store(&owner); err != nil || owner == "" {
		return fmt.Errorf("%w: iwd has no owner on the system bus", ErrUnavailable)
	}
	return nil
}
