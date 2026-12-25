package network

import (
	"context"
	"errors"
	"testing"

	"github.com/godbus/dbus/v5"
)

type fakeIWD struct {
	connected string
	forgot    string
	scanCalls int
	modeAP    bool
	startedAP bool
	apSSID    string
}

func (f *fakeIWD) HasOwner(ctx context.Context) (bool, error) { return true, nil }
func (f *fakeIWD) ManagedObjects(ctx context.Context) (map[dbus.ObjectPath]map[string]map[string]dbus.Variant, error) {
	dev := dbus.ObjectPath("/net/connman/iwd/phy0/1")
	ifaces := map[string]map[string]dbus.Variant{
		iwdDeviceIface: {
			"Name":    dbus.MakeVariant("wlan0"),
			"Address": dbus.MakeVariant("aa:bb:cc:dd:ee:ff"),
			"Powered": dbus.MakeVariant(true),
			"Mode":    dbus.MakeVariant("station"),
		},
		iwdStationIface: {
			"State":            dbus.MakeVariant("connected"),
			"Scanning":         dbus.MakeVariant(false),
			"ConnectedNetwork": dbus.MakeVariant(dbus.ObjectPath("/net/connman/iwd/phy0/1/Home")),
		},
	}
	if f.modeAP {
		ifaces[iwdAPIFace] = map[string]dbus.Variant{"Started": dbus.MakeVariant(f.startedAP)}
	}
	return map[dbus.ObjectPath]map[string]map[string]dbus.Variant{
		dev: ifaces,
		"/net/connman/iwd/phy0/1/Home": {
			iwdNetworkIface: {
				"Name":         dbus.MakeVariant("Home"),
				"Type":         dbus.MakeVariant("psk"),
				"Connected":    dbus.MakeVariant(true),
				"Device":       dbus.MakeVariant(dev),
				"KnownNetwork": dbus.MakeVariant(dbus.ObjectPath("/net/connman/iwd/known/1")),
			},
		},
		"/net/connman/iwd/phy0/1/Cafe": {
			iwdNetworkIface: {
				"Name":      dbus.MakeVariant("Cafe"),
				"Type":      dbus.MakeVariant("psk"),
				"Connected": dbus.MakeVariant(false),
				"Device":    dbus.MakeVariant(dev),
			},
		},
		"/net/connman/iwd/known/1": {
			iwdKnownIface: {
				"Name":        dbus.MakeVariant("Home"),
				"Type":        dbus.MakeVariant("psk"),
				"Hidden":      dbus.MakeVariant(false),
				"AutoConnect": dbus.MakeVariant(true),
			},
		},
	}, nil
}
func (f *fakeIWD) Scan(ctx context.Context, path dbus.ObjectPath) error { f.scanCalls++; return nil }
func (f *fakeIWD) Disconnect(ctx context.Context, path dbus.ObjectPath) error {
	return nil
}
func (f *fakeIWD) GetOrderedNetworks(ctx context.Context, path dbus.ObjectPath) ([]iwdOrderedNetwork, error) {
	return []iwdOrderedNetwork{
		{Path: "/net/connman/iwd/phy0/1/Home", Signal: -7000},
		{Path: "/net/connman/iwd/phy0/1/Cafe", Signal: -8500},
	}, nil
}
func (f *fakeIWD) GetHiddenAccessPoints(ctx context.Context, path dbus.ObjectPath) ([]iwdHiddenAP, error) {
	return nil, nil
}
func (f *fakeIWD) ConnectNetwork(ctx context.Context, path dbus.ObjectPath) error {
	f.connected = string(path)
	return nil
}
func (f *fakeIWD) ConnectHidden(ctx context.Context, path dbus.ObjectPath, ssid string) error {
	f.connected = "hidden:" + ssid
	return nil
}
func (f *fakeIWD) Forget(ctx context.Context, path dbus.ObjectPath) error {
	f.forgot = string(path)
	return nil
}
func (f *fakeIWD) SetProperty(ctx context.Context, path dbus.ObjectPath, iface, prop string, value any) error {
	if prop == "Mode" && value == "ap" {
		f.modeAP = true
	}
	return nil
}
func (f *fakeIWD) StartAP(ctx context.Context, path dbus.ObjectPath, ssid, psk string) error {
	f.startedAP = true
	f.apSSID = ssid
	return nil
}
func (f *fakeIWD) StopAP(ctx context.Context, path dbus.ObjectPath) error {
	f.startedAP = false
	return nil
}

func TestIWDBackendListConnectForget(t *testing.T) {
	fake := &fakeIWD{}
	b := NewIWDBackend(fake)
	ctx := context.Background()
	devs, err := b.ListDevices(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if len(devs) != 1 || devs[0].SSID != "Home" || !devs[0].Connected {
		t.Fatalf("devices=%+v", devs)
	}
	aps, err := b.AccessPoints(ctx, devs[0], false)
	if err != nil {
		t.Fatal(err)
	}
	if len(aps) != 2 || !aps[0].Saved || aps[0].Signal != 60 {
		t.Fatalf("aps=%+v", aps)
	}
	if err := b.ConnectWifi(ctx, devs[0], ConnectRequest{SSID: "Home"}); err != nil {
		t.Fatal(err)
	}
	if fake.connected != "/net/connman/iwd/phy0/1/Home" {
		t.Fatalf("connected=%q", fake.connected)
	}
	if err := b.ForgetWifi(ctx, devs[0], "Home"); err != nil {
		t.Fatal(err)
	}
	if fake.forgot != "/net/connman/iwd/known/1" {
		t.Fatalf("forgot=%q", fake.forgot)
	}
}

func TestIWDBackendNewPSKNeedsAgent(t *testing.T) {
	b := NewIWDBackend(&fakeIWD{})
	dev := Device{Name: "wlan0", BackendRef: "/net/connman/iwd/phy0/1"}
	err := b.ConnectWifi(context.Background(), dev, ConnectRequest{SSID: "Cafe", Password: "secret123"})
	if !errors.Is(err, ErrUnsupported) {
		t.Fatalf("err=%v want ErrUnsupported (agent deferred)", err)
	}
}

func TestIWDBackendHotspotSwitchesMode(t *testing.T) {
	fake := &fakeIWD{}
	b := NewIWDBackend(fake)
	dev := Device{Name: "wlan0", BackendRef: "/net/connman/iwd/phy0/1"}
	if err := b.StartHotspot(context.Background(), dev, HotspotRequest{SSID: "MyHotspot", Password: "secret123"}); err != nil {
		t.Fatal(err)
	}
	if !fake.modeAP || !fake.startedAP || fake.apSSID != "MyHotspot" {
		t.Fatalf("modeAP=%v started=%v ssid=%q", fake.modeAP, fake.startedAP, fake.apSSID)
	}
}
