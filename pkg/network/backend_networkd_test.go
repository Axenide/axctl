package network

import (
	"context"
	"testing"

	"github.com/godbus/dbus/v5"
)

type fakeNetworkd struct{}

func (f *fakeNetworkd) HasOwner(ctx context.Context) (bool, error) { return true, nil }
func (f *fakeNetworkd) ListLinks(ctx context.Context) ([]networkdLinkEntry, error) {
	return []networkdLinkEntry{{Index: 2, Name: "eth0", Path: "/org/freedesktop/network1/link/_2"}}, nil
}
func (f *fakeNetworkd) GetAll(ctx context.Context, path dbus.ObjectPath) (map[string]dbus.Variant, error) {
	return map[string]dbus.Variant{
		"OperationalState":    dbus.MakeVariant("routable"),
		"OnlineState":         dbus.MakeVariant("online"),
		"AdministrativeState": dbus.MakeVariant("configured"),
	}, nil
}

func TestNetworkdListDevices(t *testing.T) {
	b := newNetworkdBackend(&fakeNetworkd{})
	devs, err := b.ListDevices(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if len(devs) != 1 || devs[0].Name != "eth0" || devs[0].Kind != KindEthernet || !devs[0].Connected || devs[0].Backend != BackendSystemdNetworkd {
		t.Fatalf("devices=%+v", devs)
	}
}
