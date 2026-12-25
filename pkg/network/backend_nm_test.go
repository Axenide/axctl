package network

import (
	"context"
	"testing"

	"github.com/godbus/dbus/v5"
)

type fakeNM struct {
	activated     string
	addedSettings map[string]map[string]dbus.Variant
	deleted       dbus.ObjectPath
	requestScans  int
}

func (f *fakeNM) HasOwner(ctx context.Context) (bool, error) { return true, nil }
func (f *fakeNM) Devices(ctx context.Context) ([]dbus.ObjectPath, error) {
	return []dbus.ObjectPath{"/org/freedesktop/NetworkManager/Devices/1"}, nil
}
func (f *fakeNM) GetAll(ctx context.Context, path dbus.ObjectPath, iface string) (map[string]dbus.Variant, error) {
	switch iface {
	case nmDeviceIface:
		return map[string]dbus.Variant{
			"Interface":        dbus.MakeVariant("wlan0"),
			"Type":             dbus.MakeVariant(uint32(2)),
			"State":            dbus.MakeVariant(uint32(100)),
			"Managed":          dbus.MakeVariant(true),
			"HwAddress":        dbus.MakeVariant("aa:bb:cc:dd:ee:ff"),
			"Driver":           dbus.MakeVariant("fakewifi"),
			"ActiveConnection": dbus.MakeVariant(dbus.ObjectPath("/active/1")),
		}, nil
	case nmActiveIface:
		return map[string]dbus.Variant{
			"Connection":     dbus.MakeVariant(dbus.ObjectPath("/Settings/1")),
			"SpecificObject": dbus.MakeVariant(dbus.ObjectPath("/AP/1")),
			"Ip4Config":      dbus.MakeVariant(dbus.ObjectPath("/")),
			"Ip6Config":      dbus.MakeVariant(dbus.ObjectPath("/")),
			"Default":        dbus.MakeVariant(true),
		}, nil
	case nmAPIFace:
		return map[string]dbus.Variant{
			"Ssid":      dbus.MakeVariant([]byte("Home")),
			"HwAddress": dbus.MakeVariant("11:22:33:44:55:66"),
			"Frequency": dbus.MakeVariant(uint32(2437)),
			"Strength":  dbus.MakeVariant(uint8(80)),
			"RsnFlags":  dbus.MakeVariant(uint32(1)),
		}, nil
	case nmWirelessIface:
		return map[string]dbus.Variant{}, nil
	case nmManagerIface:
		return map[string]dbus.Variant{
			"WirelessEnabled":   dbus.MakeVariant(true),
			"Connectivity":      dbus.MakeVariant(uint32(4)),
			"ActiveConnections": dbus.MakeVariant([]dbus.ObjectPath{"/active/1"}),
		}, nil
	}
	return map[string]dbus.Variant{}, nil
}
func (f *fakeNM) RequestScan(ctx context.Context, path dbus.ObjectPath) error {
	f.requestScans++
	return nil
}
func (f *fakeNM) AllAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]dbus.ObjectPath, error) {
	return []dbus.ObjectPath{"/AP/1"}, nil
}
func (f *fakeNM) Activate(ctx context.Context, conn, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error) {
	f.activated = string(conn)
	return "/active/1", nil
}
func (f *fakeNM) AddAndActivate(ctx context.Context, settings map[string]map[string]dbus.Variant, dev, specific dbus.ObjectPath) (dbus.ObjectPath, error) {
	f.addedSettings = settings
	return "/active/2", nil
}
func (f *fakeNM) Deactivate(ctx context.Context, active dbus.ObjectPath) error { return nil }
func (f *fakeNM) DeleteConnection(ctx context.Context, path dbus.ObjectPath) error {
	f.deleted = path
	return nil
}
func (f *fakeNM) SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error {
	return nil
}
func (f *fakeNM) ListConnections(ctx context.Context) ([]dbus.ObjectPath, error) {
	return []dbus.ObjectPath{"/Settings/1"}, nil
}
func (f *fakeNM) GetSettings(ctx context.Context, path dbus.ObjectPath) (map[string]map[string]dbus.Variant, error) {
	return map[string]map[string]dbus.Variant{
		"connection": {
			"id":   dbus.MakeVariant("Home"),
			"uuid": dbus.MakeVariant("uuid-home"),
			"type": dbus.MakeVariant("802-11-wireless"),
		},
		"802-11-wireless": {
			"ssid": dbus.MakeVariant([]byte("Home")),
		},
	}, nil
}

func TestNMBackendListAndConnectSaved(t *testing.T) {
	fake := &fakeNM{}
	b := NewNetworkManagerBackend(fake)
	ctx := context.Background()
	devs, err := b.ListDevices(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(devs) != 1 || devs[0].Name != "wlan0" || devs[0].SSID != "Home" || !devs[0].Connected || devs[0].Signal == nil || *devs[0].Signal != 80 {
		t.Fatalf("devices=%+v", devs)
	}
	aps, err := b.AccessPoints(ctx, devs[0], false)
	if err != nil {
		t.Fatal(err)
	}
	if len(aps) != 1 || !aps[0].Saved || aps[0].Security != "wpa2-psk" {
		t.Fatalf("aps=%+v", aps)
	}
	if err := b.ConnectWifi(ctx, devs[0], ConnectRequest{SSID: "Home"}); err != nil {
		t.Fatal(err)
	}
	if fake.activated != "/Settings/1" {
		t.Fatalf("activated=%q want saved connection activated", fake.activated)
	}
}

func TestNMBackendConnectNewOpenNetwork(t *testing.T) {
	fake := &fakeNM{}
	b := NewNetworkManagerBackend(fake)
	ctx := context.Background()
	dev := Device{Name: "wlan0", BackendRef: "/org/freedesktop/NetworkManager/Devices/1"}
	if err := b.ConnectWifi(ctx, dev, ConnectRequest{SSID: "Cafe"}); err != nil {
		t.Fatal(err)
	}
	if fake.addedSettings == nil {
		t.Fatal("expected AddAndActivateConnection for new network")
	}
	ssid := fake.addedSettings["802-11-wireless"]["ssid"].Value().([]byte)
	if string(ssid) != "Cafe" {
		t.Fatalf("settings ssid=%q", ssid)
	}
}
