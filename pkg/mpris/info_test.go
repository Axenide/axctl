package mpris

import (
	"encoding/json"
	"errors"
	"reflect"
	"sync/atomic"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
)

func TestPlayerInfo(t *testing.T) {
	isolatedBus(t)
	client, err := Connect()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = client.Close() })

	first := "browser.instance1"
	second := "browser.instance2"
	var canPlay atomic.Bool
	var playerFailure atomic.Bool
	lookups := make(chan string, 12)
	export := func(player string, getAll func(string) (map[string]dbus.Variant, *dbus.Error)) *dbus.Conn {
		t.Helper()
		conn, err := dbus.ConnectSessionBus()
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = conn.Close() })
		err = conn.ExportMethodTable(map[string]any{
			"GetAll": func(iface string) (map[string]dbus.Variant, *dbus.Error) {
				lookups <- player + ":" + iface
				return getAll(iface)
			},
		}, playerPath, properties)
		if err != nil {
			t.Fatal(err)
		}
		reply, err := conn.RequestName(playerPrefix+player, dbus.NameFlagDoNotQueue)
		if err != nil || reply != dbus.RequestNameReplyPrimaryOwner {
			t.Fatalf("RequestName %q: %v (%v)", player, err, reply)
		}
		return conn
	}
	alpha := export(first, func(iface string) (map[string]dbus.Variant, *dbus.Error) {
		switch iface {
		case rootIface:
			return map[string]dbus.Variant{
				"Identity":     dbus.MakeVariant("Browser"),
				"DesktopEntry": dbus.MakeVariant("org.example.Browser"),
				"CanPause":     dbus.MakeVariant(true),
			}, nil
		case playerIface:
			if playerFailure.Load() {
				return nil, dbus.NewError("org.freedesktop.DBus.Error.AccessDenied", nil)
			}
			return map[string]dbus.Variant{
				"CanControl":    dbus.MakeVariant(true),
				"CanPlay":       dbus.MakeVariant(canPlay.Load()),
				"CanGoNext":     dbus.MakeVariant(false),
				"CanGoPrevious": dbus.MakeVariant(true),
				"CanSeek":       dbus.MakeVariant("wrong type"),
				"Identity":      dbus.MakeVariant("wrong interface"),
			}, nil
		default:
			return nil, dbus.NewError("org.freedesktop.DBus.Error.UnknownInterface", nil)
		}
	})
	beta := export(second, func(iface string) (map[string]dbus.Variant, *dbus.Error) {
		if iface != playerIface {
			return nil, dbus.NewError("org.freedesktop.DBus.Error.UnknownInterface", nil)
		}
		return map[string]dbus.Variant{
			"CanPlay": dbus.MakeVariant(true),
			"CanSeek": dbus.MakeVariant(false),
		}, nil
	})
	if got, err := client.List(t.Context()); err != nil || !reflect.DeepEqual(got, []string{first, second}) {
		t.Fatalf("List = %v (%v); want both exact instances", got, err)
	}

	check := func(player, want string) {
		t.Helper()
		result, err := client.Execute(t.Context(), player, "Info", nil, "")
		if err != nil {
			t.Fatal(err)
		}
		info, ok := result.(PlayerInfo)
		if !ok {
			t.Fatalf("Info value has unexpected type %T", result)
		}
		got, err := json.Marshal(info)
		if err != nil || string(got) != want {
			t.Fatalf("Info = %s (%v); want %s", got, err, want)
		}
		for _, iface := range []string{rootIface, playerIface} {
			select {
			case lookup := <-lookups:
				if lookup != player+":"+iface {
					t.Fatalf("GetAll lookup = %q; want %q", lookup, player+":"+iface)
				}
			default:
				t.Fatalf("missing GetAll for %s", iface)
			}
		}
	}
	check(first, `{"player":"browser.instance1","identity":"Browser","desktopEntry":"org.example.Browser","canControl":true,"canPlay":false,"canGoNext":false,"canGoPrevious":true}`)
	check(second, `{"player":"browser.instance2","canPlay":true,"canSeek":false}`)

	events, err := client.Watch(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	canPlay.Store(true)
	if err := alpha.Emit(playerPath, properties+".PropertiesChanged", playerIface, map[string]dbus.Variant{}, []string{"CanPlay"}); err != nil {
		t.Fatal(err)
	}
	select {
	case event := <-events:
		if event.Kind != "changed" || event.Player != first || !reflect.DeepEqual(event.Invalidated, []string{"CanPlay"}) {
			t.Fatalf("unexpected invalidation event: %#v", event)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("timed out waiting for invalidation")
	}
	check(first, `{"player":"browser.instance1","identity":"Browser","desktopEntry":"org.example.Browser","canControl":true,"canPlay":true,"canGoNext":false,"canGoPrevious":true}`)

	playerFailure.Store(true)
	_, err = client.Execute(t.Context(), first, "Info", nil, "")
	if dbusErr, ok := errors.AsType[dbus.Error](err); !ok || dbusErr.Name != "org.freedesktop.DBus.Error.AccessDenied" {
		t.Fatalf("Info error = %v; want AccessDenied", err)
	}
	if _, err := beta.ReleaseName(playerPrefix + second); err != nil {
		t.Fatal(err)
	}
	_, err = client.Execute(t.Context(), second, "Info", nil, "")
	if dbusErr, ok := errors.AsType[dbus.Error](err); !ok || dbusErr.Name != "org.freedesktop.DBus.Error.NameHasNoOwner" {
		t.Fatalf("disappeared player Info error = %v; want NameHasNoOwner", err)
	}
}
