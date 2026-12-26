package bluetooth

import (
	"errors"
	"strings"
	"testing"

	"github.com/godbus/dbus/v5"
)

func TestParseManagedObjects(t *testing.T) {
	objs := map[dbus.ObjectPath]map[string]map[string]dbus.Variant{
		"/org/bluez/hci1": {
			adapterIface: {
				"Address": dbus.MakeVariant("11:22:33:44:55:66"),
				"Name":    dbus.MakeVariant("BT1"),
				"Powered": dbus.MakeVariant(true),
				"UUIDs":   dbus.MakeVariant([]string{"1800"}),
			},
		},
		"/org/bluez/hci0": {
			adapterIface: {
				"Address":             dbus.MakeVariant("00:11:22:33:44:55"),
				"Name":                dbus.MakeVariant("BT0"),
				"Powered":             dbus.MakeVariant(true),
				"Discovering":         dbus.MakeVariant(true),
				"DiscoverableTimeout": dbus.MakeVariant(uint32(180)),
				"PairableTimeout":     dbus.MakeVariant(uint32(0)),
			},
		},
		"/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF": {
			deviceIface: {
				"Address":   dbus.MakeVariant("AA:BB:CC:DD:EE:FF"),
				"Adapter":   dbus.MakeVariant(dbus.ObjectPath("/org/bluez/hci0")),
				"Name":      dbus.MakeVariant("Mouse"),
				"Paired":    dbus.MakeVariant(true),
				"Connected": dbus.MakeVariant(true),
				"RSSI":      dbus.MakeVariant(int16(-55)),
				"TxPower":   dbus.MakeVariant(int16(-10)),
				"UUIDs":     dbus.MakeVariant([]string{"110A", "110B"}),
			},
			batteryIface: {
				"Percentage": dbus.MakeVariant(uint8(87)),
				"Source":     dbus.MakeVariant("Battery"),
			},
		},
		"/org/bluez/hci1/dev_11_22_33_44_55_66": {
			deviceIface: {
				"Address": dbus.MakeVariant("11:22:33:44:55:66"),
				"Adapter": dbus.MakeVariant(dbus.ObjectPath("/org/bluez/hci1")),
				"Name":    dbus.MakeVariant("Keyboard"),
			},
		},
	}
	snap := parseManagedObjects(objs)
	if len(snap.Adapters) != 2 || snap.Adapters[0].ID != "hci0" || snap.Adapters[1].ID != "hci1" {
		t.Fatalf("adapters: %+v", snap.Adapters)
	}
	if snap.Adapters[0].DiscoverableTimeout != 180 || !snap.Adapters[0].Discovering {
		t.Fatalf("hci0 props: %+v", snap.Adapters[0])
	}
	if len(snap.Devices) != 2 {
		t.Fatalf("devices: %+v", snap.Devices)
	}
	if snap.Devices[0].ID != "hci0/AA:BB:CC:DD:EE:FF" {
		t.Fatalf("device[0] ID want hci0/AA:BB:CC:DD:EE:FF got %q", snap.Devices[0].ID)
	}
	d := snap.Devices[0]
	if d.BatteryPercentage == nil || *d.BatteryPercentage != 87 || d.BatterySource != "Battery" {
		t.Fatalf("battery: %v %q", d.BatteryPercentage, d.BatterySource)
	}
	if d.RSSI == nil || *d.RSSI != -55 {
		t.Fatalf("rssi: %v", d.RSSI)
	}
	if d.TxPower == nil || *d.TxPower != -10 {
		t.Fatalf("txpower: %v", d.TxPower)
	}
	if !d.Paired || !d.Connected || d.Adapter != "hci0" {
		t.Fatalf("device flags: %+v", d)
	}
	if snap.Devices[1].RSSI != nil || snap.Devices[1].BatteryPercentage != nil {
		t.Fatalf("device[1] should have no RSSI/battery: %+v", snap.Devices[1])
	}
}

func TestPaths(t *testing.T) {
	if got := addressFromPath("/org/bluez/hci0/dev_aa_bb_cc_dd_ee_ff"); got != "AA:BB:CC:DD:EE:FF" {
		t.Fatalf("addressFromPath: %q", got)
	}
	if got := adapterIDFromPath("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"); got != "hci0" {
		t.Fatalf("adapterIDFromPath device: %q", got)
	}
	if got := adapterIDFromPath("/org/bluez/hci2"); got != "hci2" {
		t.Fatalf("adapterIDFromPath adapter: %q", got)
	}
	if got := adapterIDFromPath("hci3"); got != "hci3" {
		t.Fatalf("adapterIDFromPath bare: %q", got)
	}
}

func TestMapBluezError(t *testing.T) {
	cases := []struct {
		name string
		want error
	}{
		{"org.bluez.Error.NotReady", ErrUnavailable},
		{"org.bluez.Error.Failed", ErrUnavailable},
		{"org.bluez.Error.ConnectionAttemptFailed", ErrUnavailable},
		{"org.bluez.Error.InProgress", ErrInProgress},
		{"org.bluez.Error.DoesNotExist", ErrNotFound},
		{"org.freedesktop.DBus.Error.UnknownObject", ErrNotFound},
		{"org.bluez.Error.NotConnected", ErrNotFound},
		{"org.bluez.Error.NotSupported", ErrUnsupported},
		{"org.bluez.Error.AccessDenied", ErrPermission},
		{"org.bluez.Error.NotAuthorized", ErrPermission},
		{"org.bluez.Error.AuthenticationRejected", ErrPermission},
		{"org.bluez.Error.AuthenticationFailed", ErrPermission},
		{"org.bluez.Error.Rejected", ErrPermission},
		{"org.bluez.Error.AuthenticationCanceled", ErrCanceled},
		{"org.bluez.Error.Canceled", ErrCanceled},
		{"org.bluez.Error.InvalidArguments", ErrInvalidArgument},
		{"org.bluez.Error.AuthenticationTimeout", ErrCanceled},
		{"org.bluez.Error.BREDR.ProfileUnavailable", ErrUnavailable},
	}
	for _, tc := range cases {
		err := mapBluezError(&dbus.Error{Name: tc.name, Body: []any{"boom"}})
		if !errors.Is(err, tc.want) {
			t.Errorf("%s: want %v, got %v", tc.name, tc.want, err)
		}
		if !strings.Contains(err.Error(), tc.name) {
			t.Errorf("%s: message should contain name: %v", tc.name, err)
		}
	}
	timeoutErr := mapBluezError(&dbus.Error{Name: "org.bluez.Error.AuthenticationTimeout", Body: []any{"timed out"}})
	if !strings.Contains(timeoutErr.Error(), "timed out") {
		t.Fatalf("timeout text missing: %v", timeoutErr)
	}
	unknown := mapBluezError(&dbus.Error{Name: "org.example.Error.Wat", Body: []any{"nope"}})
	for _, sentinel := range []error{ErrUnavailable, ErrUnsupported, ErrNotFound, ErrPermission, ErrInvalidArgument, ErrInProgress, ErrCanceled} {
		if errors.Is(unknown, sentinel) {
			t.Fatalf("unknown should have no sentinel, got %v wrapping %v", unknown, sentinel)
		}
	}
	if !strings.Contains(unknown.Error(), "org.example.Error.Wat") || !strings.Contains(unknown.Error(), "nope") {
		t.Fatalf("unknown message: %v", unknown)
	}
}

func TestSanitizeCapability(t *testing.T) {
	if got, err := sanitizeCapability(""); err != nil || got != "KeyboardDisplay" {
		t.Fatalf("empty: %q %v", got, err)
	}
	if got, err := sanitizeCapability("DisplayOnly"); err != nil || got != "DisplayOnly" {
		t.Fatalf("DisplayOnly: %q %v", got, err)
	}
	if got, err := sanitizeCapability("keyboardonly"); err != nil || got != "KeyboardOnly" {
		t.Fatalf("case-insensitive: %q %v", got, err)
	}
	if _, err := sanitizeCapability("bogus"); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("bogus: %v", err)
	}
}
