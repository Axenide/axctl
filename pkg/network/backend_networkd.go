package network

import (
	"context"
	"fmt"
	"strings"
	"sync"

	"github.com/godbus/dbus/v5"
)

const networkdDest = "org.freedesktop.network1"

var networkdManagerPath = dbus.ObjectPath("/org/freedesktop/network1")

const networkdLinkIface = "org.freedesktop.network1.Link"
const networkdManagerIface = "org.freedesktop.network1.Manager"

type networkdLinkEntry struct {
	Index int32
	Name  string
	Path  dbus.ObjectPath
}

type networkdAPI interface {
	HasOwner(ctx context.Context) (bool, error)
	ListLinks(ctx context.Context) ([]networkdLinkEntry, error)
	GetAll(ctx context.Context, path dbus.ObjectPath) (map[string]dbus.Variant, error)
}

type godbusNetworkd struct{ conn *dbus.Conn }

func (g *godbusNetworkd) HasOwner(ctx context.Context) (bool, error) {
	var owner string
	call := g.conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, networkdDest)
	if call.Err != nil {
		return false, nil
	}
	if err := call.Store(&owner); err != nil {
		return false, nil
	}
	return owner != "", nil
}

func (g *godbusNetworkd) ListLinks(ctx context.Context) ([]networkdLinkEntry, error) {
	var out []networkdLinkEntry
	call := g.conn.Object(networkdDest, networkdManagerPath).CallWithContext(ctx, networkdManagerIface+".ListLinks", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

func (g *godbusNetworkd) GetAll(ctx context.Context, path dbus.ObjectPath) (map[string]dbus.Variant, error) {
	out := map[string]dbus.Variant{}
	call := g.conn.Object(networkdDest, path).CallWithContext(ctx, dbusPropsIface+".GetAll", dbus.FlagNoAutoStart, networkdLinkIface)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

type networkdBackend struct {
	mu    sync.Mutex
	api   networkdAPI
	conn  *dbus.Conn
	owned bool
}

func newNetworkdBackend(api networkdAPI) *networkdBackend {
	return &networkdBackend{api: api}
}

func (b *networkdBackend) Name() string { return BackendSystemdNetworkd }

func (b *networkdBackend) ensureAPI(ctx context.Context) (networkdAPI, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.api != nil {
		return b.api, nil
	}
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return nil, err
	}
	b.conn = conn
	b.owned = true
	b.api = &godbusNetworkd{conn: conn}
	return b.api, nil
}

func (b *networkdBackend) Close() error {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.owned && b.conn != nil {
		err := b.conn.Close()
		b.conn = nil
		b.api = nil
		b.owned = false
		return err
	}
	return nil
}

func (b *networkdBackend) Probe(ctx context.Context) error {
	api, err := b.ensureAPI(ctx)
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	owner, err := api.HasOwner(ctx)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}
	if !owner {
		return fmt.Errorf("%w: systemd-networkd has no owner on the system bus", ErrUnavailable)
	}
	return nil
}

func (b *networkdBackend) ListDevices(ctx context.Context) ([]Device, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	links, err := api.ListLinks(ctx)
	if err != nil {
		return nil, err
	}
	var out []Device
	for _, l := range links {
		d := Device{
			ID:         l.Name,
			Index:      int(l.Index),
			Name:       l.Name,
			Kind:       inferKind(l.Name, "", 0, false),
			Backend:    BackendSystemdNetworkd,
			BackendRef: string(l.Path),
			Managed:    true,
		}
		if props, err := api.GetAll(ctx, l.Path); err == nil {
			op := strings.ToLower(propString(props, "OperationalState"))
			admin := strings.ToLower(propString(props, "AdministrativeState"))
			d.State = op
			if admin == "off" || admin == "disabled" {
				d.State = "down"
			}
			d.Connected = op == "online" || op == "routable"
			d.Up = admin == "on" || admin == "up" || admin == "unmanaged" || admin != "off"
			if admin == "on" {
				d.Up = true
			}
		}
		out = append(out, d)
	}
	return out, nil
}

func (b *networkdBackend) Watch(ctx context.Context, emit func(Event)) error {
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	defer conn.Close()
	var owner string
	if err := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, networkdDest).Store(&owner); err != nil || owner == "" {
		return fmt.Errorf("%w: systemd-networkd has no owner", ErrUnavailable)
	}
	sigCh := make(chan *dbus.Signal, 64)
	conn.Signal(sigCh)
	defer conn.RemoveSignal(sigCh)
	_ = conn.AddMatchSignal(dbus.WithMatchSender(networkdDest), dbus.WithMatchInterface(dbusPropsIface))
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-sigCh:
			emit(Event{Type: "device-changed", Backend: BackendSystemdNetworkd})
		}
	}
}
