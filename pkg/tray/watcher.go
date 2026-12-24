package tray

import (
	"context"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/godbus/dbus/v5"
	"github.com/godbus/dbus/v5/introspect"
	"github.com/godbus/dbus/v5/prop"
)

func (s *Service) exportWatcher(conn *dbus.Conn) (*prop.Properties, error) {
	if err := conn.Export(s, watcherPath, watcherInterface); err != nil {
		return nil, err
	}
	props, err := prop.Export(conn, watcherPath, prop.Map{
		watcherInterface: {
			"RegisteredStatusNotifierItems":  &prop.Prop{Value: []string{}, Emit: prop.EmitTrue},
			"IsStatusNotifierHostRegistered": &prop.Prop{Value: true, Emit: prop.EmitTrue},
			"ProtocolVersion":                &prop.Prop{Value: int32(0), Emit: prop.EmitConst},
		},
	})
	if err != nil {
		s.unexportWatcher(conn)
		return nil, err
	}
	introspection := introspect.NewIntrospectable(&introspect.Node{
		Name: string(watcherPath),
		Interfaces: []introspect.Interface{{
			Name:    watcherInterface,
			Methods: introspect.Methods(s),
			Properties: []introspect.Property{
				{Name: "RegisteredStatusNotifierItems", Type: "as", Access: "read"},
				{Name: "IsStatusNotifierHostRegistered", Type: "b", Access: "read"},
				{Name: "ProtocolVersion", Type: "i", Access: "read"},
			},
			Signals: []introspect.Signal{
				{Name: "StatusNotifierItemRegistered", Args: []introspect.Arg{{Name: "service", Type: "s"}}},
				{Name: "StatusNotifierItemUnregistered", Args: []introspect.Arg{{Name: "service", Type: "s"}}},
				{Name: "StatusNotifierHostRegistered"},
				{Name: "StatusNotifierHostUnregistered"},
			},
		}, prop.IntrospectData},
	})
	if err := conn.Export(introspection, watcherPath, "org.freedesktop.DBus.Introspectable"); err != nil {
		s.unexportWatcher(conn)
		return nil, err
	}
	return props, nil
}

func (s *Service) unexportWatcher(conn *dbus.Conn) {
	conn.Export(nil, watcherPath, watcherInterface)
	conn.Export(nil, watcherPath, "org.freedesktop.DBus.Properties")
	conn.Export(nil, watcherPath, "org.freedesktop.DBus.Introspectable")
}

func (s *Service) nameOwner(name string) (string, error) {
	s.mu.RLock()
	conn := s.conn
	s.mu.RUnlock()
	if conn == nil {
		return "", fmt.Errorf("tray watcher is not connected")
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	call := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", 0, name)
	if call.Err != nil {
		return "", call.Err
	}
	var owner string
	if err := call.Store(&owner); err != nil {
		return "", err
	}
	return owner, nil
}

func (s *Service) watchWatcher(owner string) error {
	s.mu.RLock()
	conn := s.conn
	s.mu.RUnlock()
	if conn == nil {
		return fmt.Errorf("tray watcher is not connected")
	}
	return conn.AddMatchSignal(
		dbus.WithMatchSender(owner),
		dbus.WithMatchObjectPath(watcherPath),
		dbus.WithMatchInterface(watcherInterface),
	)
}

func (s *Service) registerAsHost(destination string) {
	s.mu.RLock()
	conn := s.conn
	s.mu.RUnlock()
	if conn == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	call := conn.Object(destination, watcherPath).CallWithContext(ctx, watcherInterface+".RegisterStatusNotifierHost", 0, string(conn.Names()[0]))
	if call.Err != nil {
		fmt.Fprintf(os.Stderr, "[tray] register host with %s: %v\n", destination, call.Err)
	}
}

func (s *Service) syncWatcherItems(owner string) int {
	s.mu.RLock()
	conn := s.conn
	s.mu.RUnlock()
	if conn == nil {
		return 0
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	var value dbus.Variant
	call := conn.Object(owner, watcherPath).CallWithContext(ctx, "org.freedesktop.DBus.Properties.Get", 0, watcherInterface, "RegisteredStatusNotifierItems")
	if call.Err != nil {
		fmt.Fprintf(os.Stderr, "[tray] read items from watcher %s: %v\n", owner, call.Err)
		return 0
	}
	if err := call.Store(&value); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] decode watcher items from %s: %v\n", owner, err)
		return 0
	}
	var addresses []string
	if err := value.Store(&addresses); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] decode watcher item list from %s: %v\n", owner, err)
		return 0
	}
	registered := 0
	for _, address := range addresses {
		if s.trackExistingItem(address) {
			registered++
		}
	}
	return registered
}

func (s *Service) trackExistingItem(address string) bool {
	ref, err := s.itemRefFromAddress(address)
	if err != nil {
		fmt.Fprintf(os.Stderr, "[tray] invalid item address %q: %v\n", address, err)
		return false
	}
	return s.trackResolvedItem(ref)
}

func (s *Service) trackResolvedItem(ref ItemRef) bool {
	id := itemID(ref)
	s.mu.RLock()
	existingID := ""
	for candidate, existing := range s.refs {
		if candidate == id || existing.Owner == ref.Owner && existing.Path == ref.Path {
			existingID = candidate
			break
		}
	}
	_, loaded := s.items[existingID]
	s.mu.RUnlock()
	if existingID != "" {
		if !loaded {
			s.refreshItemAsync(existingID)
		}
		return false
	}
	if err := s.watchItem(ref); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] watch existing item %s: %v\n", id, err)
	}
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return false
	}
	for candidate, existing := range s.refs {
		if candidate == id || existing.Owner == ref.Owner && existing.Path == ref.Path {
			s.mu.Unlock()
			return false
		}
	}
	s.refs[id] = ref
	s.mu.Unlock()
	s.updateWatcherProperties(s.registeredItems())
	s.mu.RLock()
	conn := s.conn
	ownsWatcher := s.ownsWatcher
	s.mu.RUnlock()
	if ownsWatcher && conn != nil {
		_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierItemRegistered", itemAddress(ref))
	}
	if err := s.persistRefs(); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] persist registrations: %v\n", err)
	}
	s.refreshItemAsync(id)
	return true
}

func (s *Service) itemRefFromAddress(address string) (ItemRef, error) {
	service, path, err := itemAddressParts(address)
	if err != nil {
		return ItemRef{}, err
	}
	owner, err := s.nameOwner(service)
	if err != nil {
		return ItemRef{}, err
	}
	return ItemRef{Service: service, Owner: owner, Path: path}, nil
}

func itemAddressParts(address string) (string, dbus.ObjectPath, error) {
	if strings.HasPrefix(address, "/") {
		return "", "", fmt.Errorf("item address does not include a service")
	}
	service := address
	path := dbus.ObjectPath("/StatusNotifierItem")
	if separator := strings.IndexByte(address, '/'); separator >= 0 {
		service = address[:separator]
		path = dbus.ObjectPath(address[separator:])
	}
	if !dbusNameValid(service) || !path.IsValid() {
		return "", "", fmt.Errorf("invalid service or object path")
	}
	return service, path, nil
}
