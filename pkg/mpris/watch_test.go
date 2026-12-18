package mpris

import (
	"context"
	"errors"
	"math"
	"reflect"
	"testing"
	"time"

	"github.com/godbus/dbus/v5"
)

func TestWatch(t *testing.T) {
	isolatedBus(t)
	alpha, _ := mockPlayer(t, "alpha.instance1", "A")
	zeta, _ := mockPlayer(t, "zeta", "Z")
	const alias = "alias"
	request := func(conn *dbus.Conn, suffix string, flags dbus.RequestNameFlags) {
		t.Helper()
		reply, err := conn.RequestName(playerPrefix+suffix, flags)
		if err != nil || reply != dbus.RequestNameReplyPrimaryOwner {
			t.Fatalf("RequestName %q: %v (%v)", suffix, err, reply)
		}
	}
	request(alpha, alias, dbus.NameFlagAllowReplacement)
	client, err := Connect()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = client.Close() })
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	events, err := client.Watch(ctx)
	if err != nil {
		t.Fatal(err)
	}
	emit := func(conn *dbus.Conn, path dbus.ObjectPath, name string, args ...any) {
		t.Helper()
		if err := conn.Emit(path, name, args...); err != nil {
			t.Fatal(err)
		}
	}
	expect := func(want Event) {
		t.Helper()
		select {
		case event, ok := <-events:
			if !ok || !reflect.DeepEqual(event, want) {
				t.Fatalf("event = %#v (open=%v); want %#v", event, ok, want)
			}
		case <-time.After(3 * time.Second):
			t.Fatalf("timed out waiting for %#v", want)
		}
	}
	expectClosed := func(events <-chan Event) {
		t.Helper()
		select {
		case event, ok := <-events:
			if ok {
				t.Fatalf("unexpected event instead of closing: %#v", event)
			}
		case <-time.After(3 * time.Second):
			t.Fatal("watch did not close")
		}
	}
	noise, err := dbus.ConnectSessionBus()
	if err != nil {
		t.Fatal(err)
	}
	defer noise.Close()
	emit(noise, playerPath, playerIface+".Seeked", int64(100))
	emit(noise, busPath, busInterface+".NameOwnerChanged", playerPrefix+"fake", "", noise.Names()[0])
	emit(alpha, "/wrong/path", playerIface+".Seeked", int64(200))
	emit(alpha, playerPath, properties+".PropertiesChanged", "org.mpris.MediaPlayer2", map[string]dbus.Variant{
		"Identity": dbus.MakeVariant("ignore me"),
	}, []string{})
	emit(alpha, playerPath, playerIface+".Seeked", "invalid")
	emit(alpha, playerPath, properties+".PropertiesChanged", playerIface, map[string]dbus.Variant{
		"Metadata": dbus.MakeVariant(map[string]dbus.Variant{
			"mpris:trackid": dbus.MakeVariant(dbus.ObjectPath("/test/track")),
			"xesam:artist":  dbus.MakeVariant([]string{"A", "B"}),
		}),
		"Volume": dbus.MakeVariant(math.Inf(1)),
	}, []string{"Position"})
	emit(alpha, playerPath, playerIface+".Seeked", int64(1250000))
	for _, player := range []string{alias, "alpha.instance1"} {
		expect(Event{Kind: "changed", Player: player, Changed: map[string]any{
			"Metadata": map[string]any{"mpris:trackid": "/test/track", "xesam:artist": []any{"A", "B"}},
		}, Invalidated: []string{"Position"}})
	}
	for _, player := range []string{alias, "alpha.instance1"} {
		expect(Event{Kind: "seeked", Player: player, Position: new(1.25)})
	}
	request(zeta, alias, dbus.NameFlagReplaceExisting|dbus.NameFlagDoNotQueue)
	expect(Event{Kind: "removed", Player: alias})
	expect(Event{Kind: "added", Player: alias})
	emit(zeta, playerPath, playerIface+".Seeked", int64(0))
	expect(Event{Kind: "seeked", Player: alias, Position: new(0.0)})
	expect(Event{Kind: "seeked", Player: "zeta", Position: new(0.0)})
	request(noise, "new", dbus.NameFlagDoNotQueue)
	expect(Event{Kind: "added", Player: "new"})
	if _, err := noise.ReleaseName(playerPrefix + "new"); err != nil {
		t.Fatal(err)
	}
	expect(Event{Kind: "removed", Player: "new"})
	emit(noise, playerPath, playerIface+".Seeked", int64(200))
	emit(alpha, playerPath, playerIface+".Seeked", int64(4000000))
	expect(Event{Kind: "seeked", Player: "alpha.instance1", Position: new(4.0)})

	cancel()
	expectClosed(events)
	if _, err := client.List(t.Context()); err != nil {
		t.Fatalf("client after watch cancellation: %v", err)
	}
	if events, err := client.Watch(ctx); events != nil || !errors.Is(err, context.Canceled) {
		t.Fatalf("Watch on canceled context = %v, %v", events, err)
	}
	events, err = client.Watch(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	if err := client.Close(); err != nil {
		t.Fatal(err)
	}
	expectClosed(events)
	if events, err := client.Watch(t.Context()); events != nil || !errors.Is(err, context.Canceled) {
		t.Fatalf("Watch on closed client = %v, %v", events, err)
	}
}
