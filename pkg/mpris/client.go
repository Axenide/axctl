package mpris

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"strings"

	"github.com/godbus/dbus/v5"
)

const (
	playerPrefix = "org.mpris.MediaPlayer2."
	playerPath   = dbus.ObjectPath("/org/mpris/MediaPlayer2")
	rootIface    = "org.mpris.MediaPlayer2"
	playerIface  = "org.mpris.MediaPlayer2.Player"
	properties   = "org.freedesktop.DBus.Properties"
)

var ErrUnsupported = errors.New("MPRIS operation not supported")

type Client struct {
	conn *dbus.Conn
}

func Connect() (*Client, error) {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return nil, err
	}
	return &Client{conn: conn}, nil
}

func (c *Client) Close() error {
	return c.conn.Close()
}

func (c *Client) List(ctx context.Context) ([]string, error) {
	var names []string
	if err := c.conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.ListNames", dbus.FlagNoAutoStart).Store(&names); err != nil {
		return nil, err
	}
	players := make([]string, 0)
	for _, name := range names {
		if suffix, ok := strings.CutPrefix(name, playerPrefix); ok && suffix != "" {
			players = append(players, suffix)
		}
	}
	sort.Strings(players)
	return players, nil
}

func (c *Client) Execute(ctx context.Context, player, action string, value *string, key string) (any, error) {
	if player == "" {
		return nil, errors.New("MPRIS player name is required")
	}
	var owner string
	if err := c.conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, playerPrefix+player).Store(&owner); err != nil {
		return nil, err
	}
	p := endpoint{ctx: ctx, object: c.conn.Object(owner, playerPath)}
	if action == "Info" {
		return p.info(player)
	}
	return p.execute(action, value, key)
}

type endpoint struct {
	ctx    context.Context
	object dbus.BusObject
}

func (p endpoint) call(method string, args ...any) *dbus.Call {
	call := p.object.CallWithContext(p.ctx, method, dbus.FlagNoAutoStart, args...)
	if err, ok := errors.AsType[dbus.Error](call.Err); ok {
		switch err.Name {
		case "org.freedesktop.DBus.Error.UnknownMethod", "org.freedesktop.DBus.Error.UnknownInterface", "org.freedesktop.DBus.Error.UnknownObject",
			"org.freedesktop.DBus.Error.UnknownProperty", "org.freedesktop.DBus.Error.PropertyReadOnly",
			"org.freedesktop.DBus.Properties.Error.InterfaceNotFound", "org.freedesktop.DBus.Properties.Error.PropertyNotFound",
			"org.freedesktop.DBus.Properties.Error.ReadOnly",
			"org.freedesktop.DBus.Error.NotSupported":
			call.Err = fmt.Errorf("%w: %w", ErrUnsupported, call.Err)
		}
	}
	return call
}

func property[T any](p endpoint, name string) (T, error) {
	var value T
	var variant dbus.Variant
	if err := p.call(properties+".Get", playerIface, name).Store(&variant); err != nil {
		return value, err
	}
	if v, ok := variant.Value().(T); ok {
		return v, nil
	}
	return value, fmt.Errorf("invalid MPRIS %s property type: %T", name, variant.Value())
}

func (p endpoint) require(names ...string) error {
	for _, name := range names {
		ok, err := property[bool](p, name)
		if err != nil {
			return err
		}
		if !ok {
			return fmt.Errorf("%w: %s is false", ErrUnsupported, name)
		}
	}
	return nil
}

func (p endpoint) mutate(method string, args ...any) (any, error) {
	if err := p.call(method, args...).Err; err != nil {
		return nil, err
	}
	return true, nil
}

func (p endpoint) set(name string, value any) (any, error) {
	return p.mutate(properties+".Set", playerIface, name, dbus.MakeVariant(value))
}
