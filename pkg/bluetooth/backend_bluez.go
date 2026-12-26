package bluetooth

import (
	"context"
	"fmt"
	"strings"
	"sync"

	"github.com/godbus/dbus/v5"
)

type bluezBackend struct {
	mu              sync.Mutex
	conn            *dbus.Conn
	handler         AgentHandler
	capability      string
	watchEmit       func(Event)
	agentRegistered bool
	agent           *bluetoothAgent
	exported        bool
	closed          bool
}

func newBluezBackend() *bluezBackend {
	return &bluezBackend{capability: capKeyboardDisplay}
}

func (b *bluezBackend) Name() string { return "bluez" }

func (b *bluezBackend) SetAgentHandler(handler AgentHandler, capability string) {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.handler = handler
	if capability != "" {
		if c, err := sanitizeCapability(capability); err == nil {
			b.capability = c
		} else {
			b.capability = capability
		}
	}
	if b.agent != nil {
		b.agent.handler = handler
	}
}

func (b *bluezBackend) ensureConn(ctx context.Context) (*dbus.Conn, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed {
		return nil, fmt.Errorf("%w: bluez backend closed", ErrUnavailable)
	}
	if b.conn != nil {
		return b.conn, nil
	}
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return nil, fmt.Errorf("%w: connecting to system bus: %v", ErrUnavailable, err)
	}
	b.conn = conn
	return conn, nil
}

func (b *bluezBackend) probeConn(ctx context.Context, conn *dbus.Conn) error {
	var owner string
	call := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, bluezDest)
	if call.Err != nil {
		if name, _, ok := bluezErrorParts(call.Err); ok && name == "org.freedesktop.DBus.Error.NameHasNoOwner" {
			return fmt.Errorf("%w: org.bluez not owned; bluetoothd is not running", ErrUnavailable)
		}
		return fmt.Errorf("%w: bluez unavailable: %v", ErrUnavailable, call.Err)
	}
	if err := call.Store(&owner); err != nil {
		return fmt.Errorf("%w: bluez unavailable: %v", ErrUnavailable, err)
	}
	if owner == "" {
		return fmt.Errorf("%w: org.bluez not owned; bluetoothd is not running", ErrUnavailable)
	}
	return nil
}

func (b *bluezBackend) probe(ctx context.Context) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return err
	}
	return b.probeConn(ctx, conn)
}

func (b *bluezBackend) ensureAgent(ctx context.Context) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return err
	}
	if err := b.probeConn(ctx, conn); err != nil {
		return err
	}
	b.mu.Lock()
	handler := b.handler
	capability := b.capability
	if capability == "" {
		capability = capKeyboardDisplay
	}
	if handler == nil {
		b.mu.Unlock()
		return nil
	}
	if b.agentRegistered {
		b.mu.Unlock()
		return nil
	}
	if !b.exported {
		b.agent = &bluetoothAgent{handler: handler}
		if err := conn.Export(b.agent, agentPath, agentIface); err != nil {
			b.mu.Unlock()
			return mapBluezError(err)
		}
		b.exported = true
	} else if b.agent != nil {
		b.agent.handler = handler
	}
	b.mu.Unlock()
	call := conn.Object(bluezDest, agentMgrPath).CallWithContext(ctx, agentMgrIface+".RegisterAgent", dbus.FlagNoAutoStart, agentPath, capability)
	if call.Err != nil {
		name, _, ok := bluezErrorParts(call.Err)
		if !ok || name != "org.bluez.Error.AlreadyExists" {
			return mapBluezError(call.Err)
		}
	}
	b.mu.Lock()
	b.agentRegistered = true
	emit := b.watchEmit
	b.mu.Unlock()
	if emit != nil {
		emit(Event{Type: "agent-changed", Action: "changed", Reason: "registered"})
	}
	return nil
}

func (b *bluezBackend) StartAgent(ctx context.Context) error {
	return b.ensureAgent(ctx)
}

func (b *bluezBackend) unregisterAgent(ctx context.Context) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return nil
	}
	b.mu.Lock()
	registered := b.agentRegistered
	b.mu.Unlock()
	if !registered {
		return nil
	}
	call := conn.Object(bluezDest, agentMgrPath).CallWithContext(ctx, agentMgrIface+".UnregisterAgent", dbus.FlagNoAutoStart, agentPath)
	b.mu.Lock()
	b.agentRegistered = false
	b.mu.Unlock()
	if call.Err != nil {
		return mapBluezError(call.Err)
	}
	return nil
}

func (b *bluezBackend) StopAgent(ctx context.Context) error {
	_ = b.unregisterAgent(ctx)
	return nil
}

func (b *bluezBackend) AgentRegistered() bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.agentRegistered
}

func (b *bluezBackend) SetAgentCapability(ctx context.Context, capability string) error {
	normalized, err := sanitizeCapability(capability)
	if err != nil {
		return err
	}
	b.mu.Lock()
	b.capability = normalized
	registered := b.agentRegistered
	b.mu.Unlock()
	if !registered {
		return nil
	}
	if err := b.unregisterAgent(ctx); err != nil {
		return err
	}
	return b.ensureAgent(ctx)
}

func (b *bluezBackend) Close() error {
	b.mu.Lock()
	if b.closed {
		b.mu.Unlock()
		return nil
	}
	b.closed = true
	conn := b.conn
	b.conn = nil
	b.agentRegistered = false
	b.mu.Unlock()
	if conn != nil {
		return conn.Close()
	}
	return nil
}

func (b *bluezBackend) managedObjects(ctx context.Context) (map[dbus.ObjectPath]map[string]map[string]dbus.Variant, error) {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return nil, err
	}
	if err := b.probeConn(ctx, conn); err != nil {
		return nil, err
	}
	var out map[dbus.ObjectPath]map[string]map[string]dbus.Variant
	call := conn.Object(bluezDest, dbus.ObjectPath("/")).CallWithContext(ctx, objMgrIface+".GetManagedObjects", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, mapBluezError(call.Err)
	}
	if err := call.Store(&out); err != nil {
		return nil, fmt.Errorf("bluez: parsing managed objects: %w", err)
	}
	return out, nil
}

func (b *bluezBackend) Snapshot(ctx context.Context) (*Snapshot, error) {
	objs, err := b.managedObjects(ctx)
	if err != nil {
		return nil, err
	}
	return parseManagedObjects(objs), nil
}

func (b *bluezBackend) resolveAdapterPath(ctx context.Context, adapterID string) (dbus.ObjectPath, error) {
	snap, err := b.Snapshot(ctx)
	if err != nil {
		return "", err
	}
	for _, a := range snap.Adapters {
		if strings.EqualFold(a.ID, adapterID) {
			return dbus.ObjectPath(a.Path), nil
		}
	}
	return "", fmt.Errorf("%w: bluetooth adapter %q", ErrNotFound, adapterID)
}

func (b *bluezBackend) resolveDevicePath(ctx context.Context, adapterID, address string) (dbus.ObjectPath, error) {
	snap, err := b.Snapshot(ctx)
	if err != nil {
		return "", err
	}
	for _, d := range snap.Devices {
		if strings.EqualFold(d.Adapter, adapterID) && strings.EqualFold(d.Address, address) {
			return dbus.ObjectPath(d.Path), nil
		}
	}
	return "", fmt.Errorf("%w: bluetooth device %q on adapter %q", ErrNotFound, address, adapterID)
}

func (b *bluezBackend) call(ctx context.Context, path dbus.ObjectPath, method string, args ...any) error {
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return err
	}
	call := conn.Object(bluezDest, path).CallWithContext(ctx, method, dbus.FlagNoAutoStart, args...)
	if call.Err != nil {
		return mapBluezError(call.Err)
	}
	return nil
}

func (b *bluezBackend) setProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error {
	return b.call(ctx, path, propsIface+".Set", iface, prop, dbus.MakeVariant(value))
}

func (b *bluezBackend) SetAdapter(ctx context.Context, adapterID string, req AdapterSetRequest) error {
	path, err := b.resolveAdapterPath(ctx, adapterID)
	if err != nil {
		return err
	}
	if req.Alias != nil {
		if err := b.setProperty(ctx, path, adapterIface, "Alias", *req.Alias); err != nil {
			return err
		}
	}
	if req.Powered != nil {
		if err := b.setProperty(ctx, path, adapterIface, "Powered", *req.Powered); err != nil {
			return err
		}
	}
	if req.Discoverable != nil {
		if err := b.setProperty(ctx, path, adapterIface, "Discoverable", *req.Discoverable); err != nil {
			return err
		}
	}
	if req.DiscoverableTimeout != nil {
		if err := b.setProperty(ctx, path, adapterIface, "DiscoverableTimeout", *req.DiscoverableTimeout); err != nil {
			return err
		}
	}
	if req.Pairable != nil {
		if err := b.setProperty(ctx, path, adapterIface, "Pairable", *req.Pairable); err != nil {
			return err
		}
	}
	if req.PairableTimeout != nil {
		if err := b.setProperty(ctx, path, adapterIface, "PairableTimeout", *req.PairableTimeout); err != nil {
			return err
		}
	}
	if req.Connectable != nil {
		if err := b.setProperty(ctx, path, adapterIface, "Connectable", *req.Connectable); err != nil {
			return err
		}
	}
	return nil
}

func (b *bluezBackend) StartDiscovery(ctx context.Context, adapterID string, filter *DiscoveryFilter) error {
	path, err := b.resolveAdapterPath(ctx, adapterID)
	if err != nil {
		return err
	}
	if filter != nil {
		dict := map[string]dbus.Variant{}
		if filter.Transport != "" {
			dict["Transport"] = dbus.MakeVariant(filter.Transport)
		}
		if len(filter.UUIDs) > 0 {
			dict["UUIDs"] = dbus.MakeVariant(filter.UUIDs)
		}
		if filter.RSSI != nil {
			dict["RSSI"] = dbus.MakeVariant(*filter.RSSI)
		}
		if filter.Pathloss != nil {
			dict["Pathloss"] = dbus.MakeVariant(*filter.Pathloss)
		}
		if filter.DuplicateData != nil {
			dict["DuplicateData"] = dbus.MakeVariant(*filter.DuplicateData)
		}
		if filter.Discoverable != nil {
			dict["Discoverable"] = dbus.MakeVariant(*filter.Discoverable)
		}
		if filter.Pattern != "" {
			dict["Pattern"] = dbus.MakeVariant(filter.Pattern)
		}
		if len(dict) > 0 {
			if err := b.call(ctx, path, adapterIface+".SetDiscoveryFilter", dict); err != nil {
				return err
			}
		}
	}
	return b.call(ctx, path, adapterIface+".StartDiscovery")
}

func (b *bluezBackend) StopDiscovery(ctx context.Context, adapterID string) error {
	path, err := b.resolveAdapterPath(ctx, adapterID)
	if err != nil {
		return err
	}
	return b.call(ctx, path, adapterIface+".StopDiscovery")
}

func (b *bluezBackend) DiscoveryFilters(ctx context.Context, adapterID string) ([]string, error) {
	path, err := b.resolveAdapterPath(ctx, adapterID)
	if err != nil {
		return nil, err
	}
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return nil, err
	}
	var filters []string
	call := conn.Object(bluezDest, path).CallWithContext(ctx, adapterIface+".GetDiscoveryFilters", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, mapBluezError(call.Err)
	}
	if err := call.Store(&filters); err != nil {
		return nil, fmt.Errorf("bluez: parsing discovery filters: %w", err)
	}
	if filters == nil {
		filters = []string{}
	}
	return filters, nil
}

func (b *bluezBackend) RemoveDevice(ctx context.Context, adapterID, deviceAddress string) error {
	adapterPath, err := b.resolveAdapterPath(ctx, adapterID)
	if err != nil {
		return err
	}
	devicePath, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, adapterPath, adapterIface+".RemoveDevice", devicePath)
}

func (b *bluezBackend) Pair(ctx context.Context, adapterID, deviceAddress string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".Pair")
}

func (b *bluezBackend) CancelPairing(ctx context.Context, adapterID, deviceAddress string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".CancelPairing")
}

func (b *bluezBackend) Connect(ctx context.Context, adapterID, deviceAddress string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".Connect")
}

func (b *bluezBackend) Disconnect(ctx context.Context, adapterID, deviceAddress string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".Disconnect")
}

func (b *bluezBackend) ConnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".ConnectProfile", uuid)
}

func (b *bluezBackend) DisconnectProfile(ctx context.Context, adapterID, deviceAddress, uuid string) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	return b.call(ctx, path, deviceIface+".DisconnectProfile", uuid)
}

func (b *bluezBackend) SetDevice(ctx context.Context, adapterID, deviceAddress string, req DeviceSetRequest) error {
	path, err := b.resolveDevicePath(ctx, adapterID, deviceAddress)
	if err != nil {
		return err
	}
	if req.Alias != nil {
		if err := b.setProperty(ctx, path, deviceIface, "Alias", *req.Alias); err != nil {
			return err
		}
	}
	if req.Trusted != nil {
		if err := b.setProperty(ctx, path, deviceIface, "Trusted", *req.Trusted); err != nil {
			return err
		}
	}
	if req.Blocked != nil {
		if err := b.setProperty(ctx, path, deviceIface, "Blocked", *req.Blocked); err != nil {
			return err
		}
	}
	if req.WakeAllowed != nil {
		if err := b.setProperty(ctx, path, deviceIface, "WakeAllowed", *req.WakeAllowed); err != nil {
			return err
		}
	}
	return nil
}

func parseNameOwner(sig *dbus.Signal) (name, oldOwner, newOwner string, ok bool) {
	if sig == nil || len(sig.Body) < 3 {
		return "", "", "", false
	}
	name, ok1 := sig.Body[0].(string)
	oldOwner, ok2 := sig.Body[1].(string)
	newOwner, ok3 := sig.Body[2].(string)
	if !ok1 || !ok2 || !ok3 {
		return "", "", "", false
	}
	return name, oldOwner, newOwner, true
}

func signalInterfacesAdded(sig *dbus.Signal) (map[string]map[string]dbus.Variant, bool) {
	if sig == nil || len(sig.Body) < 2 {
		return nil, false
	}
	ifaces, ok := sig.Body[1].(map[string]map[string]dbus.Variant)
	return ifaces, ok
}

func signalInterfacesRemoved(sig *dbus.Signal) (map[string]bool, bool) {
	if sig == nil || len(sig.Body) < 2 {
		return nil, false
	}
	names, ok := sig.Body[1].([]string)
	if !ok {
		return nil, false
	}
	out := make(map[string]bool, len(names))
	for _, n := range names {
		out[n] = true
	}
	return out, true
}

func (b *bluezBackend) waitOwner(ctx context.Context, ch chan *dbus.Signal) bool {
	for {
		select {
		case <-ctx.Done():
			return false
		case sig := <-ch:
			if sig.Name != "org.freedesktop.DBus.NameOwnerChanged" {
				continue
			}
			name, _, newOwner, ok := parseNameOwner(sig)
			if ok && name == bluezDest && newOwner != "" {
				return true
			}
		}
	}
}

func (b *bluezBackend) handleOwnerVanished(ctx context.Context, ch chan *dbus.Signal, emit func(Event)) bool {
	b.mu.Lock()
	wasRegistered := b.agentRegistered
	b.agentRegistered = false
	handler := b.handler
	b.mu.Unlock()
	if wasRegistered && handler != nil {
		handler.AgentCanceled()
	}
	emit(Event{Type: "service-changed", Reason: "bluez-unavailable"})
	for {
		select {
		case <-ctx.Done():
			return true
		case sig := <-ch:
			if sig.Name != "org.freedesktop.DBus.NameOwnerChanged" {
				continue
			}
			name, _, newOwner, ok := parseNameOwner(sig)
			if ok && name == bluezDest && newOwner != "" {
				_ = b.ensureAgent(ctx)
				return false
			}
		}
	}
}

func (b *bluezBackend) handleSignal(ctx context.Context, ch chan *dbus.Signal, sig *dbus.Signal, emit func(Event)) bool {
	switch sig.Name {
	case "org.freedesktop.DBus.ObjectManager.InterfacesAdded":
		if ifaces, ok := signalInterfacesAdded(sig); ok {
			p := string(sig.Path)
			if _, has := ifaces[adapterIface]; has {
				emit(Event{Type: "adapter-changed", Action: "added", Adapter: adapterIDFromPath(p)})
			}
			if _, has := ifaces[deviceIface]; has {
				emit(Event{Type: "device-changed", Action: "added", Adapter: adapterIDFromPath(p), Device: compositeDeviceID(adapterIDFromPath(p), addressFromPath(p))})
			}
		}
	case "org.freedesktop.DBus.ObjectManager.InterfacesRemoved":
		if ifaces, ok := signalInterfacesRemoved(sig); ok {
			p := string(sig.Path)
			if ifaces[adapterIface] {
				emit(Event{Type: "adapter-changed", Action: "removed", Adapter: adapterIDFromPath(p)})
			}
			if ifaces[deviceIface] {
				emit(Event{Type: "device-changed", Action: "removed", Adapter: adapterIDFromPath(p), Device: compositeDeviceID(adapterIDFromPath(p), addressFromPath(p))})
			}
		}
	case "org.freedesktop.DBus.Properties.PropertiesChanged":
		if len(sig.Body) < 1 {
			return false
		}
		iface, _ := sig.Body[0].(string)
		p := string(sig.Path)
		switch iface {
		case adapterIface:
			emit(Event{Type: "adapter-changed", Action: "changed", Adapter: adapterIDFromPath(p)})
		case deviceIface, batteryIface:
			emit(Event{Type: "device-changed", Action: "changed", Adapter: adapterIDFromPath(p), Device: compositeDeviceID(adapterIDFromPath(p), addressFromPath(p))})
		}
	case "org.freedesktop.DBus.NameOwnerChanged":
		name, _, newOwner, ok := parseNameOwner(sig)
		if !ok || name != bluezDest {
			return false
		}
		if newOwner == "" {
			return b.handleOwnerVanished(ctx, ch, emit)
		}
		_ = b.ensureAgent(ctx)
	}
	return false
}

func (b *bluezBackend) Watch(ctx context.Context, emit func(Event)) error {
	b.mu.Lock()
	b.watchEmit = emit
	b.mu.Unlock()
	defer func() {
		b.mu.Lock()
		b.watchEmit = nil
		b.mu.Unlock()
	}()
	conn, err := b.ensureConn(ctx)
	if err != nil {
		return err
	}
	ch := make(chan *dbus.Signal, 64)
	conn.Signal(ch)
	defer conn.RemoveSignal(ch)
	rules := []string{
		"type='signal',sender='org.bluez',interface='org.freedesktop.DBus.ObjectManager'",
		"type='signal',sender='org.bluez',interface='org.freedesktop.DBus.Properties',path_namespace='/org/bluez'",
		"type='signal',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.bluez'",
	}
	for _, rule := range rules {
		_ = conn.BusObject().Call("org.freedesktop.DBus.AddMatch", 0, rule)
	}
	defer func() {
		for _, rule := range rules {
			_ = conn.BusObject().Call("org.freedesktop.DBus.RemoveMatch", 0, rule)
		}
	}()
	for {
		if err := b.probe(ctx); err == nil {
			break
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if !b.waitOwner(ctx, ch) {
			return ctx.Err()
		}
	}
	_ = b.ensureAgent(ctx)
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case sig := <-ch:
			if b.handleSignal(ctx, ch, sig, emit) {
				return ctx.Err()
			}
		}
	}
}
