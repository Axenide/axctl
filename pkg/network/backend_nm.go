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
	nmDest          = "org.freedesktop.NetworkManager"
	nmManagerPath   = dbus.ObjectPath("/org/freedesktop/NetworkManager")
	nmManagerIface  = "org.freedesktop.NetworkManager"
	nmDeviceIface   = "org.freedesktop.NetworkManager.Device"
	nmWirelessIface = "org.freedesktop.NetworkManager.Device.Wireless"
	nmAPIFace       = "org.freedesktop.NetworkManager.AccessPoint"
	nmSettingsIface = "org.freedesktop.NetworkManager.Settings"
	nmConnIface     = "org.freedesktop.NetworkManager.Settings.Connection"
	nmActiveIface   = "org.freedesktop.NetworkManager.Connection.Active"
	nmIP4Iface      = "org.freedesktop.NetworkManager.IP4Config"
	nmIP6Iface      = "org.freedesktop.NetworkManager.IP6Config"
	dbusPropsIface  = "org.freedesktop.DBus.Properties"
)

type nmAPI interface {
	HasOwner(ctx context.Context) (bool, error)
	Devices(ctx context.Context) ([]dbus.ObjectPath, error)
	GetAll(ctx context.Context, path dbus.ObjectPath, iface string) (map[string]dbus.Variant, error)
	RequestScan(ctx context.Context, path dbus.ObjectPath) error
	AllAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]dbus.ObjectPath, error)
	Activate(ctx context.Context, conn, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error)
	AddAndActivate(ctx context.Context, settings map[string]map[string]dbus.Variant, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error)
	Deactivate(ctx context.Context, active dbus.ObjectPath) error
	DeleteConnection(ctx context.Context, path dbus.ObjectPath) error
	SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error
	ListConnections(ctx context.Context) ([]dbus.ObjectPath, error)
	GetSettings(ctx context.Context, path dbus.ObjectPath) (map[string]map[string]dbus.Variant, error)
}

type godbusNM struct {
	conn *dbus.Conn
}

func (g *godbusNM) HasOwner(ctx context.Context) (bool, error) {
	var owner string
	call := g.conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, nmDest)
	if call.Err != nil {
		if err, ok := call.Err.(dbus.Error); ok && err.Name == "org.freedesktop.DBus.Error.NameHasNoOwner" {
			return false, nil
		}
		return false, nil
	}
	if err := call.Store(&owner); err != nil {
		return false, nil
	}
	return owner != "", nil
}

func (g *godbusNM) Devices(ctx context.Context) ([]dbus.ObjectPath, error) {
	var paths []dbus.ObjectPath
	call := g.conn.Object(nmDest, nmManagerPath).CallWithContext(ctx, nmManagerIface+".GetDevices", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&paths); err != nil {
		return nil, err
	}
	return paths, nil
}

func (g *godbusNM) GetAll(ctx context.Context, path dbus.ObjectPath, iface string) (map[string]dbus.Variant, error) {
	out := map[string]dbus.Variant{}
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, dbusPropsIface+".GetAll", dbus.FlagNoAutoStart, iface)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

func (g *godbusNM) RequestScan(ctx context.Context, path dbus.ObjectPath) error {
	opts := map[string]dbus.Variant{}
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, nmWirelessIface+".RequestScan", dbus.FlagNoAutoStart, opts)
	return call.Err
}

func (g *godbusNM) AllAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]dbus.ObjectPath, error) {
	var paths []dbus.ObjectPath
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, nmWirelessIface+".GetAllAccessPoints", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&paths); err != nil {
		return nil, err
	}
	return paths, nil
}

func (g *godbusNM) Activate(ctx context.Context, connPath, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error) {
	var active dbus.ObjectPath
	call := g.conn.Object(nmDest, nmManagerPath).CallWithContext(ctx, nmManagerIface+".ActivateConnection", dbus.FlagNoAutoStart, connPath, dev, specific)
	if call.Err != nil {
		return "/", call.Err
	}
	if err := call.Store(&active); err != nil {
		return "/", err
	}
	return active, nil
}

func (g *godbusNM) AddAndActivate(ctx context.Context, settings map[string]map[string]dbus.Variant, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error) {
	var active dbus.ObjectPath
	var connPath dbus.ObjectPath
	call := g.conn.Object(nmDest, nmManagerPath).CallWithContext(ctx, nmManagerIface+".AddAndActivateConnection", dbus.FlagNoAutoStart, settings, dev, specific)
	if call.Err != nil {
		return "/", call.Err
	}
	if err := call.Store(&active, &connPath); err != nil {
		return "/", err
	}
	return active, nil
}

func (g *godbusNM) Deactivate(ctx context.Context, active dbus.ObjectPath) error {
	call := g.conn.Object(nmDest, nmManagerPath).CallWithContext(ctx, nmManagerIface+".DeactivateConnection", dbus.FlagNoAutoStart, active)
	return call.Err
}

func (g *godbusNM) DeleteConnection(ctx context.Context, path dbus.ObjectPath) error {
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, nmConnIface+".Delete", dbus.FlagNoAutoStart)
	return call.Err
}

func (g *godbusNM) SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error {
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, dbusPropsIface+".Set", dbus.FlagNoAutoStart, iface, prop, dbus.MakeVariant(value))
	return call.Err
}

func (g *godbusNM) ListConnections(ctx context.Context) ([]dbus.ObjectPath, error) {
	settingsPath := dbus.ObjectPath("/org/freedesktop/NetworkManager/Settings")
	var paths []dbus.ObjectPath
	call := g.conn.Object(nmDest, settingsPath).CallWithContext(ctx, nmSettingsIface+".ListConnections", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&paths); err != nil {
		return nil, err
	}
	return paths, nil
}

func (g *godbusNM) GetSettings(ctx context.Context, path dbus.ObjectPath) (map[string]map[string]dbus.Variant, error) {
	out := map[string]map[string]dbus.Variant{}
	call := g.conn.Object(nmDest, path).CallWithContext(ctx, nmConnIface+".GetSettings", dbus.FlagNoAutoStart)
	if call.Err != nil {
		return nil, call.Err
	}
	if err := call.Store(&out); err != nil {
		return nil, err
	}
	return out, nil
}

type nmBackend struct {
	mu    sync.Mutex
	api   nmAPI
	conn  *dbus.Conn
	owned bool
}

func NewNetworkManagerBackend(api nmAPI) *nmBackend {
	return &nmBackend{api: api}
}

func (b *nmBackend) Name() string { return BackendNetworkManager }

func (b *nmBackend) ensureAPI(ctx context.Context) (nmAPI, error) {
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
	b.api = &godbusNM{conn: conn}
	return b.api, nil
}

func (b *nmBackend) Close() error {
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

func (b *nmBackend) Probe(ctx context.Context) error {
	api, err := b.ensureAPI(ctx)
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	owner, err := api.HasOwner(ctx)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrUnavailable, err)
	}
	if !owner {
		return fmt.Errorf("%w: %s has no owner on the system bus", ErrUnavailable, nmDest)
	}
	return nil
}

func (b *nmBackend) ListDevices(ctx context.Context) ([]Device, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	paths, err := api.Devices(ctx)
	if err != nil {
		return nil, err
	}
	var out []Device
	for _, path := range paths {
		props, err := api.GetAll(ctx, path, nmDeviceIface)
		if err != nil {
			continue
		}
		iface := propString(props, "Interface")
		typ := propUint32(props, "Type")
		state := propUint32(props, "State")
		d := Device{
			ID:         iface,
			Name:       iface,
			Kind:       nmDeviceKind(typ),
			Backend:    BackendNetworkManager,
			BackendRef: string(path),
			Managed:    propBool(props, "Managed"),
			State:      nmDeviceStateName(state),
			MAC:        propString(props, "HwAddress"),
			Driver:     propString(props, "Driver"),
			Connected:  state == 100,
		}
		if d.ID == "" {
			d.ID = string(path)
		}
		if strings.Contains(strings.ToLower(d.Driver), "bluez") {
			d.Kind = KindBluetooth
		}
		activePath := propPath(props, "ActiveConnection")
		if activePath != "/" && activePath != "" {
			b.enrichActive(ctx, api, activePath, &d)
		}
		if d.Kind == KindWiFi {
			b.enrichWireless(ctx, api, path, &d)
		}
		out = append(out, d)
	}
	return out, nil
}

func (b *nmBackend) enrichActive(ctx context.Context, api nmAPI, activePath dbus.ObjectPath, d *Device) {
	props, err := api.GetAll(ctx, activePath, nmActiveIface)
	if err != nil {
		return
	}
	if v := propPath(props, "SpecificObject"); v != "/" {
		if apProps, err := api.GetAll(ctx, v, nmAPIFace); err == nil {
			d.SSID = strings.TrimRight(string(propBytes(apProps, "Ssid")), "\x00")
			d.BSSID = propString(apProps, "HwAddress")
			d.Frequency = int(propUint32(apProps, "Frequency"))
			s := int(propUint8(apProps, "Strength"))
			d.Signal = &s
		}
	}
	if ip4 := propPath(props, "Ip4Config"); ip4 != "/" {
		cfg, err := api.GetAll(ctx, ip4, nmIP4Iface)
		if err == nil {
			d.Addresses = append(d.Addresses, parseNMAddresses(cfg)...)
			d.DNS = append(d.DNS, parseNMNameservers(cfg)...)
		}
	}
	if ip6 := propPath(props, "Ip6Config"); ip6 != "/" {
		cfg, err := api.GetAll(ctx, ip6, nmIP6Iface)
		if err == nil {
			d.Addresses = append(d.Addresses, parseNMAddresses(cfg)...)
		}
	}
}

func parseNMAddresses(cfg map[string]dbus.Variant) []string {
	var out []string
	if v, ok := cfg["AddressData"]; ok {
		if list, ok := v.Value().([]map[string]dbus.Variant); ok {
			for _, m := range list {
				ip := propString(m, "ip")
				prefix := propUint32(m, "prefix")
				if ip != "" && prefix != 0 {
					out = append(out, fmt.Sprintf("%s/%d", ip, prefix))
				} else if ip != "" {
					out = append(out, ip)
				}
			}
			return out
		}
	}
	if v, ok := cfg["Addresses"]; ok {
		switch t := v.Value().(type) {
		case [][]uint32:
			for _, a := range t {
				if len(a) >= 2 {
					out = append(out, fmt.Sprintf("%s/%d", uint32IPv4(a[0]), a[1]))
				}
			}
		}
	}
	return out
}

func parseNMNameservers(cfg map[string]dbus.Variant) []string {
	var out []string
	if v, ok := cfg["Nameservers"]; ok {
		switch t := v.Value().(type) {
		case []uint32:
			for _, n := range t {
				out = append(out, uint32IPv4(n))
			}
		}
	}
	return out
}

func (b *nmBackend) enrichWireless(ctx context.Context, api nmAPI, path dbus.ObjectPath, d *Device) {
	props, err := api.GetAll(ctx, path, nmWirelessIface)
	if err != nil {
		return
	}
	if ap := propPath(props, "ActiveAccessPoint"); ap != "/" && d.SSID == "" {
		if apProps, err := api.GetAll(ctx, ap, nmAPIFace); err == nil {
			d.SSID = strings.TrimRight(string(propBytes(apProps, "Ssid")), "\x00")
			d.BSSID = propString(apProps, "HwAddress")
			d.Frequency = int(propUint32(apProps, "Frequency"))
			s := int(propUint8(apProps, "Strength"))
			d.Signal = &s
		}
	}
	if d.Frequency == 0 {
		if f := propUint32(props, "Bitrate"); f != 0 {
		}
	}
}

func (b *nmBackend) AccessPoints(ctx context.Context, device Device, scan bool) ([]AccessPoint, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	var apPaths []dbus.ObjectPath
	if scan {
		if err := api.RequestScan(ctx, devPath); err != nil {
			return nil, err
		}
		apPaths = b.pollAPs(ctx, api, devPath)
	} else {
		var err error
		apPaths, err = api.AllAccessPoints(ctx, devPath)
		if err != nil {
			return nil, err
		}
	}
	saved := b.savedSSIDs(ctx, api)
	var out []AccessPoint
	for _, p := range apPaths {
		props, err := api.GetAll(ctx, p, nmAPIFace)
		if err != nil {
			continue
		}
		ssid := strings.TrimRight(string(propBytes(props, "Ssid")), "\x00")
		ap := AccessPoint{
			Device:     device.Name,
			SSID:       ssid,
			BSSID:      propString(props, "HwAddress"),
			Signal:     int(propUint8(props, "Strength")),
			Frequency:  int(propUint32(props, "Frequency")),
			Security:   nmAPSecurity(props),
			Saved:      saved[ssid],
			Hidden:     ssid == "",
			BackendRef: string(p),
		}
		if device.BSSID != "" && ap.BSSID == device.BSSID {
			ap.Connected = true
		}
		out = append(out, ap)
	}
	return out, nil
}

func (b *nmBackend) pollAPs(ctx context.Context, api nmAPI, devPath dbus.ObjectPath) []dbus.ObjectPath {
	var last []dbus.ObjectPath
	stable := 0
	for i := 0; i < 16; i++ {
		paths, err := api.AllAccessPoints(ctx, devPath)
		if err == nil {
			if len(paths) == len(last) {
				stable++
				if stable >= 2 {
					return paths
				}
			} else {
				stable = 0
			}
			last = paths
		}
		select {
		case <-ctx.Done():
			return last
		case <-time.After(400 * time.Millisecond):
		}
	}
	return last
}

func nmAPSecurity(props map[string]dbus.Variant) string {
	rsn := propUint32(props, "RsnFlags")
	wpa := propUint32(props, "WpaFlags")
	if rsn != 0 {
		return "wpa2-psk"
	}
	if wpa != 0 {
		return "wpa-psk"
	}
	return "open"
}

func (b *nmBackend) savedSSIDs(ctx context.Context, api nmAPI) map[string]bool {
	out := map[string]bool{}
	paths, err := api.ListConnections(ctx)
	if err != nil {
		return out
	}
	for _, p := range paths {
		settings, err := api.GetSettings(ctx, p)
		if err != nil {
			continue
		}
		if conn, ok := settings["connection"]; ok && propString(conn, "type") != "802-11-wireless" {
			continue
		}
		if w, ok := settings["802-11-wireless"]; ok {
			ssid := strings.TrimRight(string(propBytes(w, "ssid")), "\x00")
			if ssid != "" {
				out[ssid] = true
			}
		}
	}
	return out
}

func (b *nmBackend) findSavedConnection(ctx context.Context, api nmAPI, ssid string) (dbus.ObjectPath, bool) {
	paths, err := api.ListConnections(ctx)
	if err != nil {
		return "/", false
	}
	for _, p := range paths {
		settings, err := api.GetSettings(ctx, p)
		if err != nil {
			continue
		}
		conn := settings["connection"]
		if propString(conn, "type") != "802-11-wireless" {
			continue
		}
		if propString(conn, "uuid") == ssid || propString(conn, "id") == ssid {
			return p, true
		}
		if w, ok := settings["802-11-wireless"]; ok {
			if strings.TrimRight(string(propBytes(w, "ssid")), "\x00") == ssid {
				return p, true
			}
		}
	}
	return "/", false
}

func (b *nmBackend) apPathForSSID(ctx context.Context, api nmAPI, dev Device, ssid, bssid string) dbus.ObjectPath {
	aps, err := b.AccessPoints(ctx, dev, false)
	if err != nil {
		return "/"
	}
	for _, ap := range aps {
		if bssid != "" && ap.BSSID == bssid {
			return dbus.ObjectPath(ap.BackendRef)
		}
		if ap.SSID == ssid {
			return dbus.ObjectPath(ap.BackendRef)
		}
	}
	return "/"
}

func (b *nmBackend) ConnectWifi(ctx context.Context, device Device, req ConnectRequest) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath(device.BackendRef)
	if saved, ok := b.findSavedConnection(ctx, api, req.SSID); ok {
		specific := b.apPathForSSID(ctx, api, device, req.SSID, req.BSSID)
		_, err := api.Activate(ctx, saved, devPath, specific)
		return err
	}
	aps, _ := b.AccessPoints(ctx, device, false)
	security := "open"
	found := false
	for _, ap := range aps {
		if ap.SSID == req.SSID || (req.BSSID != "" && ap.BSSID == req.BSSID) {
			security = ap.Security
			found = true
			break
		}
	}
	if req.Password == "" && security != "open" {
		if found {
			return fmt.Errorf("%w: no saved connection for %q and a password is required", ErrUnsupported, req.SSID)
		}
		if !req.Hidden {
			return fmt.Errorf("%w: network %q not found; run a scan first", ErrNotFound, req.SSID)
		}
		return fmt.Errorf("%w: hidden network %q needs a password when it is not saved", ErrUnsupported, req.SSID)
	}
	settings := nmWifiSettings(req.SSID, req.Password)
	specific := b.apPathForSSID(ctx, api, device, req.SSID, req.BSSID)
	_, err := api.AddAndActivate(ctx, settings, devPath, specific)
	return err
}

func nmWifiSettings(ssid, password string) map[string]map[string]dbus.Variant {
	settings := map[string]map[string]dbus.Variant{
		"connection": {
			"id":          dbus.MakeVariant(ssid),
			"type":        dbus.MakeVariant("802-11-wireless"),
			"autoconnect": dbus.MakeVariant(true),
		},
		"802-11-wireless": {
			"ssid": dbus.MakeVariant([]byte(ssid)),
			"mode": dbus.MakeVariant("infrastructure"),
		},
		"ipv4": {"method": dbus.MakeVariant("auto")},
		"ipv6": {"method": dbus.MakeVariant("auto")},
	}
	if password != "" {
		settings["802-11-wireless-security"] = map[string]dbus.Variant{
			"key-mgmt": dbus.MakeVariant("wpa-psk"),
			"psk":      dbus.MakeVariant(password),
		}
	}
	return settings
}

func (b *nmBackend) DisconnectDevice(ctx context.Context, device Device) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	props, err := api.GetAll(ctx, dbus.ObjectPath(device.BackendRef), nmDeviceIface)
	if err != nil {
		return err
	}
	active := propPath(props, "ActiveConnection")
	if active == "/" {
		return fmt.Errorf("%w: device %s is not connected", ErrNotFound, device.Name)
	}
	return api.Deactivate(ctx, active)
}

func (b *nmBackend) ForgetWifi(ctx context.Context, device Device, ssid string) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	if saved, ok := b.findSavedConnection(ctx, api, ssid); ok {
		return api.DeleteConnection(ctx, saved)
	}
	return fmt.Errorf("%w: no saved connection for %q", ErrNotFound, ssid)
}

func (b *nmBackend) Profiles(ctx context.Context) ([]ConnectionProfile, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	paths, err := api.ListConnections(ctx)
	if err != nil {
		return nil, err
	}
	activeByConn := map[string]string{}
	if actives, err := b.activeConnections(ctx, api); err == nil {
		for connPath, devName := range actives {
			activeByConn[connPath] = devName
		}
	}
	var out []ConnectionProfile
	for _, p := range paths {
		settings, err := api.GetSettings(ctx, p)
		if err != nil {
			continue
		}
		conn := settings["connection"]
		name := propString(conn, "id")
		uuid := propString(conn, "uuid")
		typ := propString(conn, "type")
		id := uuid
		if id == "" {
			id = name
		}
		prof := ConnectionProfile{
			ID:         id,
			UUID:       uuid,
			Name:       name,
			Type:       typ,
			Backend:    BackendNetworkManager,
			BackendRef: string(p),
		}
		if devName, ok := activeByConn[string(p)]; ok {
			prof.Active = true
			prof.Device = devName
		}
		out = append(out, prof)
	}
	return out, nil
}

func (b *nmBackend) activeConnections(ctx context.Context, api nmAPI) (map[string]string, error) {
	manager, err := api.GetAll(ctx, nmManagerPath, nmManagerIface)
	if err != nil {
		return nil, err
	}
	out := map[string]string{}
	for _, activePath := range propPaths(manager, "ActiveConnections") {
		props, err := api.GetAll(ctx, activePath, nmActiveIface)
		if err != nil {
			continue
		}
		connPath := propPath(props, "Connection")
		devName := ""
		if devs := propPaths(props, "Devices"); len(devs) > 0 {
			if dp, err := api.GetAll(ctx, devs[0], nmDeviceIface); err == nil {
				devName = propString(dp, "Interface")
			}
		}
		out[string(connPath)] = devName
	}
	return out, nil
}

func (b *nmBackend) devicePathByName(ctx context.Context, api nmAPI, name string) dbus.ObjectPath {
	if name == "" {
		return "/"
	}
	paths, err := api.Devices(ctx)
	if err != nil {
		return "/"
	}
	for _, p := range paths {
		props, err := api.GetAll(ctx, p, nmDeviceIface)
		if err != nil {
			continue
		}
		if propString(props, "Interface") == name {
			return p
		}
	}
	return "/"
}

func (b *nmBackend) ActivateProfile(ctx context.Context, profile ConnectionProfile) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	devPath := dbus.ObjectPath("/")
	if profile.Device != "" {
		devPath = b.devicePathByName(ctx, api, profile.Device)
	}
	_, err := api.Activate(ctx, dbus.ObjectPath(profile.BackendRef), devPath, "/")
	return err
}

func (b *nmBackend) DeactivateProfile(ctx context.Context, profile ConnectionProfile) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	manager, err := api.GetAll(ctx, nmManagerPath, nmManagerIface)
	if err != nil {
		return err
	}
	for _, activePath := range propPaths(manager, "ActiveConnections") {
		props, err := api.GetAll(ctx, activePath, nmActiveIface)
		if err != nil {
			continue
		}
		if string(propPath(props, "Connection")) == profile.BackendRef {
			return api.Deactivate(ctx, activePath)
		}
	}
	return fmt.Errorf("%w: connection %q is not active", ErrNotFound, profile.Name)
}

func (b *nmBackend) Radios(ctx context.Context) ([]Radio, error) {
	if err := b.Probe(ctx); err != nil {
		return nil, err
	}
	api, _ := b.ensureAPI(ctx)
	props, err := api.GetAll(ctx, nmManagerPath, nmManagerIface)
	if err != nil {
		return nil, err
	}
	return []Radio{{
		Kind:    "wifi",
		Name:    "wifi",
		Powered: propBool(props, "WirelessEnabled"),
		Backend: BackendNetworkManager,
	}}, nil
}

func (b *nmBackend) SetRadioPower(ctx context.Context, radio Radio, powered bool) error {
	if radio.Kind != "wifi" {
		return fmt.Errorf("%w: NetworkManager radio control only supports wifi, not %s", ErrUnsupported, radio.Kind)
	}
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	return api.SetProperty(ctx, nmManagerPath, nmManagerIface, "WirelessEnabled", powered)
}

func (b *nmBackend) Connectivity(ctx context.Context) (string, error) {
	api, err := b.ensureAPI(ctx)
	if err != nil {
		return "", err
	}
	if herr := b.Probe(ctx); herr != nil {
		return "", herr
	}
	props, err := api.GetAll(ctx, nmManagerPath, nmManagerIface)
	if err != nil {
		return "", err
	}
	switch propUint32(props, "Connectivity") {
	case 1:
		return "none", nil
	case 2:
		return "portal", nil
	case 3:
		return "limited", nil
	case 4:
		return "full", nil
	default:
		return "unknown", nil
	}
}

func (b *nmBackend) StartHotspot(ctx context.Context, device Device, req HotspotRequest) error {
	if err := b.Probe(ctx); err != nil {
		return err
	}
	api, _ := b.ensureAPI(ctx)
	settings := map[string]map[string]dbus.Variant{
		"connection": {
			"id":          dbus.MakeVariant(req.SSID),
			"type":        dbus.MakeVariant("802-11-wireless"),
			"autoconnect": dbus.MakeVariant(false),
		},
		"802-11-wireless": {
			"ssid": dbus.MakeVariant([]byte(req.SSID)),
			"mode": dbus.MakeVariant("ap"),
		},
		"ipv4": {"method": dbus.MakeVariant("shared")},
		"ipv6": {"method": dbus.MakeVariant("ignore")},
	}
	if req.Password != "" {
		settings["802-11-wireless-security"] = map[string]dbus.Variant{
			"key-mgmt": dbus.MakeVariant("wpa-psk"),
			"psk":      dbus.MakeVariant(req.Password),
		}
	}
	_, err := api.AddAndActivate(ctx, settings, dbus.ObjectPath(device.BackendRef), "/")
	return err
}

func (b *nmBackend) Watch(ctx context.Context, emit func(Event)) error {
	if emit == nil {
		return fmt.Errorf("%w: NetworkManager watch requires an emit callback", ErrUnavailable)
	}
	conn, err := dbus.ConnectSystemBus()
	if err != nil {
		return fmt.Errorf("%w: system bus: %v", ErrUnavailable, err)
	}
	defer conn.Close()
	var owner string
	if err := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", dbus.FlagNoAutoStart, nmDest).Store(&owner); err != nil || owner == "" {
		return fmt.Errorf("%w: %s has no owner", ErrUnavailable, nmDest)
	}
	sigCh := make(chan *dbus.Signal, 64)
	conn.Signal(sigCh)
	defer conn.RemoveSignal(sigCh)
	matchDevice := dbus.WithMatchInterface("org.freedesktop.NetworkManager.Device")
	matchManager := dbus.WithMatchSender(nmDest)
	if err := conn.AddMatchSignal(matchDevice, matchManager); err != nil {
		return err
	}
	matchActive := dbus.WithMatchInterface(nmActiveIface)
	_ = conn.AddMatchSignal(matchActive, matchManager)
	matchProp := dbus.WithMatchInterface(dbusPropsIface)
	_ = conn.AddMatchSignal(matchProp, matchManager)
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case sig := <-sigCh:
			typ := "device-changed"
			if sig.Name == nmActiveIface+".StateChanged" {
				typ = "connection-changed"
			}
			emit(Event{Type: typ, Backend: BackendNetworkManager})
		}
	}
}
