package network

import (
	"context"
	"fmt"
	"strings"
	"sync"
	"time"

	"github.com/godbus/dbus/v5"
)

const (
	iwdDest         = "net.connman.iwd"
	iwdRootPath     = dbus.ObjectPath("/net/connman/iwd")
	iwdDeviceIface  = "net.connman.iwd.Device"
	iwdStationIface = "net.connman.iwd.Station"
	iwdNetworkIface = "net.connman.iwd.Network"
	iwdKnownIface   = "net.connman.iwd.KnownNetwork"
	iwdAPIFace      = "net.connman.iwd.AccessPoint"
	iwdAdapterIface = "net.connman.iwd.Adapter"
	objectManager   = "org.freedesktop.DBus.ObjectManager"
)

type iwdOrderedNetwork struct {
	Path   dbus.ObjectPath
	Signal int16
}

type iwdHiddenAP struct {
	Address string
	Signal  int16
	Type    string
}

type iwdAPI interface {
	HasOwner(ctx context.Context) (bool, error)
	ManagedObjects(ctx context.Context) (map[dbus.ObjectPath]map[string]map[string]dbus.Variant, error)
	Scan(ctx context.Context, path dbus.ObjectPath) error
	Disconnect(ctx context.Context, path dbus.ObjectPath) error
	GetOrderedNetworks(ctx context.Context, path dbus.ObjectPath) ([]iwdOrderedNetwork, error)
	GetHiddenAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]iwdHiddenAP, error)
	ConnectNetwork(ctx context.Context, path dbus.ObjectPath) error
	ConnectHidden(ctx context.Context, path dbus.ObjectPath, ssid string) error
	Forget(ctx context.Context, path dbus.ObjectPath) error
	SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error
	StartAP(ctx context.Context, path dbus.ObjectPath, ssid, psk string) error
	StopAP(ctx context.Context, path dbus.ObjectPath) error
}

type godbusIWD struct{ conn *dbus.Conn }

func (g *godbusIWD) HasOwner(ctx context.Context) (bool, error) {
	var owner string
	call := g.conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, iwdDest)
	if call.Err != nil {
		return false, nil
	}
	if err := call.Store(&owner); err != nil {
		return false, nil
	}
	return owner != "", nil
}

func (g *godbusIWD) ManagedObjects(ctx context.Context) (map[dbus.ObjectPath]map[string]map[string]dbus.Variant, error) {
	out := map[dbus.ObjectPath]map[string]map[string]dbus.Variant{}
	call := g.conn.Object(iwdDest, iwdRootPath).CallWithContext(ctx, objectManager+".GetManagedObjects", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

func (g *godbusIWD) simple(ctx context.Context, path dbus.ObjectPath, method string, args ...any) error {
	call := g.conn.Object(iwdDest, path).CallWithContext(ctx, method, dbus.FlagNoAutoStart, args...)
	return call.Err
}

func (g *godbusIWD) Scan(ctx context.Context, path dbus.ObjectPath) error {
	return g.simple(ctx, path, iwdStationIface+".Scan")
}
func (g *godbusIWD) Disconnect(ctx context.Context, path dbus.ObjectPath) error {
	return g.simple(ctx, path, iwdStationIface+".Disconnect")
}
func (g *godbusIWD) ConnectNetwork(ctx context.Context, path dbus.ObjectPath) error {
	return g.simple(ctx, path, iwdNetworkIface+".Connect")
}
func (g *godbusIWD) ConnectHidden(ctx context.Context, path dbus.ObjectPath, ssid string) error {
	return g.simple(ctx, path, iwdStationIface+".ConnectHiddenNetwork", ssid)
}
func (g *godbusIWD) Forget(ctx context.Context, path dbus.ObjectPath) error {
	return g.simple(ctx, path, iwdKnownIface+".Forget")
}
func (g *godbusIWD) StartAP(ctx context.Context, path dbus.ObjectPath, ssid, psk string) error {
	return g.simple(ctx, path, iwdAPIFace+".Start", ssid, psk)
}
func (g *godbusIWD) StopAP(ctx context.Context, path dbus.ObjectPath) error {
	return g.simple(ctx, path, iwdAPIFace+".Stop")
}
func (g *godbusIWD) SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error {
	call := g.conn.Object(iwdDest, path).CallWithContext(ctx, dbusPropsIface+".Set", dbus.FlagNoAutoStart, iface, prop, dbus.MakeVariant(value))
	return call.Err
}
func (g *godbusIWD) GetOrderedNetworks(ctx context.Context, path dbus.ObjectPath) ([]iwdOrderedNetwork, error) {
	var out []iwdOrderedNetwork
	call := g.conn.Object(iwdDest, path).CallWithContext(ctx, iwdStationIface+".GetOrderedNetworks", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}
func (g *godbusIWD) GetHiddenAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]iwdHiddenAP, error) {
	var out []iwdHiddenAP
	call := g.conn.Object(iwdDest, path).CallWithContext(ctx, iwdStationIface+".GetHiddenAccessPoints", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

type iwdBackend struct {
	mu    sync.Mutex
	api   iwdAPI
	conn  *dbus.Conn
	owned bool
}

func NewIWDBackend(api iwdAPI) *iwdBackend { return &iwdBackend{api: api} }

func (b *iwdBackend) Name() string { return BackendIWD }

func (b *iwdBackend) ensureAPI(ctx context.Context) (iwdAPI, error) {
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
	b.api = &godbusIWD{conn: conn}
	return b.api, nil
}

func (b *iwdBackend) Close() error {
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

func (b *iwdBackend) Probe(ctx context.Context) error {
	api, err := b.ensureAPI(ctx)
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	owner, err := api.HasOwner(ctx)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}
	if !owner {
		return fmt.Errorf("%w: iwd has no owner on the system bus", ErrUnavailable)
	}
	return nil
}

func iwdSecurity(t string) string {
	switch strings.ToLower(t) {
	case "open":
		return "open"
	case "psk":
		return "psk"
	case "8021x":
		return "wpa-eap"
	case "wep":
		return "wep"
	default:
		return t
	}
}

func iwdSignalPercent(v int16) int {
	return dbmToPercent(int(v) / 100)
}

func (b *iwdBackend) ListDevices(ctx context.Context) ([]Device, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return nil, err
	}
	var out []Device
	for path, ifaces := range objs {
		devProps, ok := ifaces[iwdDeviceIface]
		if !ok {
			continue
		}
		name := propString(devProps, "Name")
		powered := propBool(devProps, "Powered")
		d := Device{
			ID:         name,
			Name:       name,
			Kind:       KindWiFi,
			Backend:    BackendIWD,
			BackendRef: string(path),
			Managed:    true,
			MAC:        propString(devProps, "Address"),
			Powered:    &powered,
		}
		if d.ID == "" {
			d.ID = string(path)
		}
		if st, ok := ifaces[iwdStationIface]; ok {
			d.State = strings.ToLower(propString(st, "State"))
			d.Connected = d.State == "connected"
			if cn := propPath(st, "ConnectedNetwork"); cn != "/" {
				if netProps, ok := objs[cn][iwdNetworkIface]; ok {
					d.SSID = propString(netProps, "Name")
				}
			}
		} else if ap, ok := ifaces[iwdAPIFace]; ok {
			d.State = "ap"
			d.Connected = propBool(ap, "Started")
			d.SSID = propString(ap, "Name")
			d.Frequency = int(propUint32(ap, "Frequency"))
		}
		out = append(out, d)
	}
	return out, nil
}

func (b *iwdBackend) AccessPoints(ctx context.Context, device Device, scan bool) ([]AccessPoint, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	if scan {
		if err := api.Scan(ctx, devPath); err != nil {
			return nil, wrapIWDNoAgent(err)
		}
		b.waitScanDone(ctx, api, devPath)
	}
	ordered, err := api.GetOrderedNetworks(ctx, devPath)
	if err != nil {
		return nil, err
	}
	objs, _ := api.ManagedObjects(ctx)
	var out []AccessPoint
	for _, rec := range ordered {
		ap := AccessPoint{
			Device:     device.Name,
			Signal:     iwdSignalPercent(rec.Signal),
			BackendRef: string(rec.Path),
		}
		dbm := int(rec.Signal) / 100
		ap.SignalDBm = &dbm
		if props, ok := objs[rec.Path][iwdNetworkIface]; ok {
			ap.SSID = propString(props, "Name")
			ap.Security = iwdSecurity(propString(props, "Type"))
			ap.Connected = propBool(props, "Connected")
			if kp := propPath(props, "KnownNetwork"); kp != "/" && kp != "" {
				ap.Saved = true
			}
		}
		if device.SSID != "" && ap.SSID == device.SSID {
			ap.Connected = true
		}
		out = append(out, ap)
	}
	if hidden, err := api.GetHiddenAccessPoints(ctx, devPath); err == nil {
		for _, h := range hidden {
			dbm := int(h.Signal) / 100
			out = append(out, AccessPoint{
				Device:    device.Name,
				BSSID:     h.Address,
				Signal:    iwdSignalPercent(h.Signal),
				SignalDBm: &dbm,
				Security:  iwdSecurity(h.Type),
				Hidden:    true,
			})
		}
	}
	return out, nil
}

func (b *iwdBackend) waitScanDone(ctx context.Context, api iwdAPI, devPath dbus.ObjectPath) {
	for i := 0; i < 40; i++ {
		objs, err := api.ManagedObjects(ctx)
		if err == nil {
			if st, ok := objs[devPath][iwdStationIface]; ok && !propBool(st, "Scanning") {
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-time.After(250 * time.Millisecond):
		}
	}
}

func wrapIWDNoAgent(err error) error {
	if err == nil {
		return nil
	}
	if strings.Contains(err.Error(), "NoAgent") {
		return fmt.Errorf("%w: iwd needs a passphrase through an agent, which axctl does not provide yet: %v", ErrUnsupported, err)
	}
	return err
}

func (b *iwdBackend) findNetwork(ctx context.Context, api iwdAPI, device Device, ssid string) (dbus.ObjectPath, map[string]dbus.Variant, bool) {
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return "/", nil, false
	}
	for path, ifaces := range objs {
		props, ok := ifaces[iwdNetworkIface]
		if !ok {
			continue
		}
		if propString(props, "Name") != ssid {
			continue
		}
		if dev := propPath(props, "Device"); dev != "/" && device.BackendRef != "" && string(dev) != device.BackendRef {
			continue
		}
		return path, props, true
	}
	return "/", nil, false
}

func (b *iwdBackend) ConnectWifi(ctx context.Context, device Device, req ConnectRequest) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	path, props, ok := b.findNetwork(ctx, api, device, req.SSID)
	if !ok {
		if req.Hidden {
			if req.Password != "" {
				return fmt.Errorf("%w: iwd hidden-network provisioning needs a secret agent, which axctl does not provide yet", ErrUnsupported)
			}
			return wrapIWDNoAgent(api.ConnectHidden(ctx, devPath, req.SSID))
		}
		_ = api.Scan(ctx, devPath)
		b.waitScanDone(ctx, api, devPath)
		path, props, ok = b.findNetwork(ctx, api, device, req.SSID)
		if !ok {
			return fmt.Errorf("%w: network %q not found in iwd scan results", ErrNotFound, req.SSID)
		}
	}
	typ := strings.ToLower(propString(props, "Type"))
	if typ == "wep" {
		return fmt.Errorf("%w: iwd cannot connect to WEP networks", ErrUnsupported)
	}
	known := propPath(props, "KnownNetwork") != "/" && propPath(props, "KnownNetwork") != ""
	if typ != "open" && !known {
		return fmt.Errorf("%w: new iwd %s network %q needs a passphrase through an agent, which axctl does not provide yet", ErrUnsupported, typ, req.SSID)
	}
	return wrapIWDNoAgent(api.ConnectNetwork(ctx, path))
}

func (b *iwdBackend) DisconnectDevice(ctx context.Context, device Device) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	objs, _ := api.ManagedObjects(ctx)
	if _, isAP := objs[devPath][iwdAPIFace]; isAP {
		if err := api.StopAP(ctx, devPath); err != nil {
			return err
		}
		return api.SetProperty(ctx, devPath, iwdDeviceIface, "Mode", "station")
	}
	return api.Disconnect(ctx, devPath)
}

func (b *iwdBackend) ForgetWifi(ctx context.Context, device Device, ssid string) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return err
	}
	for path, ifaces := range objs {
		props, ok := ifaces[iwdKnownIface]
		if !ok {
			continue
		}
		if propString(props, "Name") == ssid || string(path) == ssid {
			return api.Forget(ctx, path)
		}
	}
	for _, ifaces := range objs {
		props, ok := ifaces[iwdNetworkIface]
		if !ok || propString(props, "Name") != ssid {
			continue
		}
		if kp := propPath(props, "KnownNetwork"); kp != "/" {
			return api.Forget(ctx, kp)
		}
	}
	return fmt.Errorf("%w: no iwd known network for %q", ErrNotFound, ssid)
}

func (b *iwdBackend) Profiles(ctx context.Context) ([]ConnectionProfile, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return nil, err
	}
	activeKnown := map[string]bool{}
	for _, ifaces := range objs {
		props, ok := ifaces[iwdNetworkIface]
		if !ok {
			continue
		}
		if propBool(props, "Connected") {
			if kp := propPath(props, "KnownNetwork"); kp != "/" {
				activeKnown[string(kp)] = true
			}
		}
	}
	var out []ConnectionProfile
	for path, ifaces := range objs {
		props, ok := ifaces[iwdKnownIface]
		if !ok {
			continue
		}
		typ := propString(props, "Type")
		profType := "802-11-wireless"
		if typ == "hotspot" {
			profType = "wifi-hotspot"
		}
		out = append(out, ConnectionProfile{
			ID:         string(path),
			Name:       propString(props, "Name"),
			Type:       profType,
			Backend:    BackendIWD,
			BackendRef: string(path),
			Active:     activeKnown[string(path)],
		})
	}
	return out, nil
}

func (b *iwdBackend) ActivateProfile(ctx context.Context, profile ConnectionProfile) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return err
	}
	for path, ifaces := range objs {
		props, ok := ifaces[iwdNetworkIface]
		if !ok {
			continue
		}
		if string(propPath(props, "KnownNetwork")) == profile.BackendRef {
			return wrapIWDNoAgent(api.ConnectNetwork(ctx, path))
		}
	}
	return fmt.Errorf("%w: iwd network for profile %q is not currently in range", ErrNotFound, profile.Name)
}

func (b *iwdBackend) DeactivateProfile(ctx context.Context, profile ConnectionProfile) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	objs, err := api.ManagedObjects(ctx)
	if err != nil {
		return err
	}
	for _, ifaces := range objs {
		props, ok := ifaces[iwdNetworkIface]
		if !ok || !propBool(props, "Connected") {
			continue
		}
		if string(propPath(props, "KnownNetwork")) == profile.BackendRef {
			if dev := propPath(props, "Device"); dev != "/" {
				return api.Disconnect(ctx, dev)
			}
		}
	}
	return fmt.Errorf("%w: iwd profile %q is not active", ErrNotFound, profile.Name)
}

func (b *iwdBackend) Radios(ctx context.Context) ([]Radio, error) {
	devs, err := b.ListDevices(ctx)
	if err != nil {
		return nil, err
	}
	var out []Radio
	for _, d := range devs {
		powered := d.Powered != nil && *d.Powered
		out = append(out, Radio{
			ID:      d.BackendRef,
			Kind:    "wifi",
			Name:    "wifi",
			Device:  d.Name,
			Powered: powered,
			Backend: BackendIWD,
		})
	}
	return out, nil
}

func (b *iwdBackend) SetRadioPower(ctx context.Context, radio Radio, powered bool) error {
	if radio.Kind != "wifi" {
		return fmt.Errorf("%w: iwd radio control only supports wifi, not %s", ErrUnsupported, radio.Kind)
	}
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	path := dbus.ObjectPath(radio.ID)
	if path == "/" || path == "" {
		objs, err := api.ManagedObjects(ctx)
		if err != nil {
			return err
		}
		for p, ifaces := range objs {
			if props, ok := ifaces[iwdDeviceIface]; ok && propString(props, "Name") == radio.Device {
				path = p
				break
			}
		}
	}
	if path == "/" {
		return fmt.Errorf("%w: iwd device %s", ErrNotFound, radio.Device)
	}
	return api.SetProperty(ctx, path, iwdDeviceIface, "Powered", powered)
}

func (b *iwdBackend) StartHotspot(ctx context.Context, device Device, req HotspotRequest) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	if err := api.SetProperty(ctx, devPath, iwdDeviceIface, "Mode", "ap"); err != nil {
		return err
	}
	for i := 0; i < 20; i++ {
		objs, err := api.ManagedObjects(ctx)
		if err == nil {
			if _, ok := objs[devPath][iwdAPIFace]; ok {
				return api.StartAP(ctx, devPath, req.SSID, req.Password)
			}
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(250 * time.Millisecond):
		}
	}
	return fmt.Errorf("%w: iwd AccessPoint interface did not appear after switching mode to ap", ErrUnavailable)
}

func (b *iwdBackend) Watch(ctx context.Context, emit func(Event)) error {
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	defer conn.Close()
	var owner string
	if err := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, iwdDest).Store(&owner); err != nil || owner == "" {
		return fmt.Errorf("%w: iwd has no owner", ErrUnavailable)
	}
	sigCh := make(chan *dbus.Signal, 64)
	conn.Signal(sigCh)
	defer conn.RemoveSignal(sigCh)
	_ = conn.AddMatchSignal(dbus.WithMatchSender(iwdDest))
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case sig := <-sigCh:
			typ := "device-changed"
			if strings.HasSuffix(sig.Name, ".PropertiesChanged") {
				emit(Event{Type: typ, Backend: BackendIWD})
			} else {
				emit(Event{Type: typ, Backend: BackendIWD})
			}
		}
	}
}
