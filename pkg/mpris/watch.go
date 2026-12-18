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
	busInterface = "org.freedesktop.DBus"
	busPath      = dbus.ObjectPath("/org/freedesktop/DBus")
)

type Event struct {
	Kind        string         `json:"-"`
	Player      string         `json:"player"`
	Changed     map[string]any `json:"changed,omitempty"`
	Invalidated []string       `json:"invalidated,omitempty"`
	Position    *float64       `json:"position,omitempty"`
}

func (c *Client) Watch(ctx context.Context) (<-chan Event, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	watchCtx, cancel := context.WithCancel(c.conn.Context())
	stop := context.AfterFunc(ctx, cancel)
	if err := watchCtx.Err(); err != nil {
		stop()
		cancel()
		return nil, err
	}
	conn, err := dbus.ConnectSessionBus(dbus.WithContext(watchCtx), dbus.WithSignalHandler(dbus.NewSequentialSignalHandler()))
	if err != nil {
		stop()
		cancel()
		return nil, err
	}
	cleanup := func() {
		stop()
		cancel()
		_ = conn.Close()
	}
	signals := make(chan *dbus.Signal, 32)
	conn.Signal(signals)
	owners, err := watchOwners(conn)
	if err != nil {
		cleanup()
		return nil, err
	}
	events := make(chan Event)
	go func() {
		defer close(events)
		defer cleanup()
		ctx := conn.Context()
		for {
			select {
			case <-ctx.Done():
				return
			case signal, ok := <-signals:
				if !ok {
					return
				}
				for _, event := range owners.events(signal) {
					select {
					case <-ctx.Done():
						return
					case events <- event:
					}
				}
			}
		}
	}()
	return events, nil
}

type ownership struct {
	owners   map[string]string
	listed   dbus.Sequence
	resolved map[string]dbus.Sequence
	ready    dbus.Sequence
}

func watchOwners(conn *dbus.Conn) (*ownership, error) {
	ctx := conn.Context()
	for _, rule := range [][]dbus.MatchOption{
		{
			dbus.WithMatchObjectPath(playerPath), dbus.WithMatchInterface(properties),
			dbus.WithMatchMember("PropertiesChanged"), dbus.WithMatchArg(0, playerIface),
		},
		{dbus.WithMatchObjectPath(playerPath), dbus.WithMatchInterface(playerIface), dbus.WithMatchMember("Seeked")},
		{
			dbus.WithMatchSender(busInterface), dbus.WithMatchObjectPath(busPath),
			dbus.WithMatchInterface(busInterface), dbus.WithMatchMember("NameOwnerChanged"),
			dbus.WithMatchArg0Namespace(strings.TrimSuffix(playerPrefix, ".")),
		},
	} {
		if err := conn.AddMatchSignalContext(ctx, rule...); err != nil {
			return nil, fmt.Errorf("register MPRIS watch: %w", err)
		}
	}
	bus := conn.BusObject()
	list := bus.CallWithContext(ctx, busInterface+".ListNames", dbus.FlagNoAutoStart)
	var names []string
	if err := list.Store(&names); err != nil {
		return nil, fmt.Errorf("list MPRIS watch owners: %w", err)
	}
	state := &ownership{
		owners: make(map[string]string), listed: list.ResponseSequence,
		resolved: make(map[string]dbus.Sequence), ready: list.ResponseSequence,
	}
	for _, name := range names {
		player, ok := strings.CutPrefix(name, playerPrefix)
		if !ok || player == "" {
			continue
		}
		var owner string
		call := bus.CallWithContext(ctx, busInterface+".GetNameOwner", dbus.FlagNoAutoStart, name)
		if err := call.Store(&owner); err != nil {
			if remote, ok := errors.AsType[dbus.Error](err); !ok || remote.Name != busInterface+".Error.NameHasNoOwner" {
				return nil, fmt.Errorf("resolve MPRIS watch owner for %q: %w", player, err)
			}
		} else {
			state.owners[player] = owner
		}
		state.resolved[player] = call.ResponseSequence
		state.ready = call.ResponseSequence
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	return state, nil
}

func (s *ownership) events(signal *dbus.Signal) []Event {
	if signal.Name == busInterface+".NameOwnerChanged" {
		return s.ownerChanged(signal)
	}
	if signal.Sequence <= s.ready || signal.Path != playerPath || !strings.HasPrefix(signal.Sender, ":") {
		return nil
	}
	var players []string
	for player, owner := range s.owners {
		if owner == signal.Sender {
			players = append(players, player)
		}
	}
	if len(players) == 0 {
		return nil
	}
	var event Event
	switch signal.Name {
	case properties + ".PropertiesChanged":
		if len(signal.Body) != 3 || signal.Body[0] != playerIface {
			return nil
		}
		changed, validChanged := signal.Body[1].(map[string]dbus.Variant)
		invalidated, validInvalidated := signal.Body[2].([]string)
		if !validChanged || !validInvalidated {
			return nil
		}
		event.Kind = "changed"
		event.Changed = make(map[string]any, len(changed))
		event.Invalidated = invalidated
		for name, variant := range changed {
			if value, err := jsonValue(variant); err == nil {
				event.Changed[name] = value
			}
		}
		if len(event.Changed) == 0 && len(event.Invalidated) == 0 {
			return nil
		}
	case playerIface + ".Seeked":
		if len(signal.Body) != 1 {
			return nil
		}
		position, ok := signal.Body[0].(int64)
		if !ok {
			return nil
		}
		seconds := float64(position) / 1e6
		event.Kind = "seeked"
		event.Position = &seconds
	default:
		return nil
	}
	sort.Strings(players)
	events := make([]Event, 0, len(players))
	for _, player := range players {
		event.Player = player
		events = append(events, event)
	}
	return events
}

func (s *ownership) ownerChanged(signal *dbus.Signal) []Event {
	if signal.Sender != busInterface || signal.Path != busPath || len(signal.Body) != 3 {
		return nil
	}
	name, nameOK := signal.Body[0].(string)
	oldOwner, oldOK := signal.Body[1].(string)
	newOwner, newOK := signal.Body[2].(string)
	player, playerOK := strings.CutPrefix(name, playerPrefix)
	if !nameOK || !oldOK || !newOK || !playerOK || player == "" || oldOwner == newOwner {
		return nil
	}
	// Ignore queued changes already reflected by the initial list or owner lookup.
	if signal.Sequence <= s.listed || signal.Sequence <= s.resolved[player] {
		return nil
	}
	if newOwner == "" {
		delete(s.owners, player)
	} else {
		s.owners[player] = newOwner
	}
	if signal.Sequence <= s.ready {
		return nil
	}
	var events []Event
	if oldOwner != "" {
		events = append(events, Event{Kind: "removed", Player: player})
	}
	if newOwner != "" {
		events = append(events, Event{Kind: "added", Player: player})
	}
	return events
}
