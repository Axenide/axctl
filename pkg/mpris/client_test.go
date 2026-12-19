package mpris

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"math"
	"os/exec"
	"reflect"
	"sync"
	"testing"

	"github.com/godbus/dbus/v5"
)

func isolatedBus(t *testing.T) {
	t.Helper()
	daemon, err := exec.LookPath("dbus-daemon")
	if err != nil {
		t.Skip("dbus-daemon unavailable")
	}
	cmd := exec.Command(daemon, "--session", "--nofork", "--print-address=1")
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
	})
	address, err := bufio.NewReader(stdout).ReadString('\n')
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("DBUS_SESSION_BUS_ADDRESS", address[:len(address)-1])
}

func mockPlayer(t *testing.T, suffix, title string) (*dbus.Conn, <-chan []any) {
	t.Helper()
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	var mu sync.Mutex
	track := dbus.ObjectPath("/test/track")
	props := map[string]any{
		"CanControl": true, "CanPlay": true, "CanPause": true, "CanSeek": true, "CanGoNext": true, "CanGoPrevious": false,
		"PlaybackStatus": "Paused", "Position": int64(2500000), "Volume": 0.5, "LoopStatus": "None", "Shuffle": false,
		"Metadata": map[string]dbus.Variant{
			"mpris:trackid": dbus.MakeVariant(track),
			"xesam:title":   dbus.MakeVariant(title),
			"xesam:artist":  dbus.MakeVariant([]string{"A", "B"}),
			"vendor:nested": dbus.MakeVariant(map[string]dbus.Variant{"path": dbus.MakeVariant(track)}),
		},
	}
	if suffix == "zeta" {
		props["Volume"] = math.Inf(1)
	}
	calls := make(chan []any, 16)
	if err := conn.ExportMethodTable(map[string]any{
		"Get": func(_ string, name string) (dbus.Variant, *dbus.Error) {
			mu.Lock()
			defer mu.Unlock()
			value, ok := props[name]
			if !ok {
				return dbus.Variant{}, dbus.NewError("org.freedesktop.DBus.Error.UnknownProperty", []any{name})
			}
			return dbus.MakeVariant(value), nil
		},
		"Set": func(_ string, name string, value dbus.Variant) *dbus.Error {
			mu.Lock()
			defer mu.Unlock()
			props[name] = value.Value()
			return nil
		},
	}, playerPath, properties); err != nil {
		t.Fatal(err)
	}
	methods := map[string]any{
		"Play":      func() *dbus.Error { calls <- []any{"Play"}; return nil },
		"Pause":     func() *dbus.Error { calls <- []any{"Pause"}; return nil },
		"PlayPause": func() *dbus.Error { calls <- []any{"PlayPause"}; return nil },
		"Stop":      func() *dbus.Error { return dbus.NewError("com.example.Failed", []any{"stop failed"}) },
		"SetPosition": func(id dbus.ObjectPath, position int64) *dbus.Error {
			calls <- []any{"SetPosition", id, position}
			return nil
		},
		"Seek":    func(offset int64) *dbus.Error { calls <- []any{"Seek", offset}; return nil },
		"OpenUri": func(uri string) *dbus.Error { calls <- []any{"OpenUri", uri}; return nil },
	}
	if suffix == "alpha.instance1" {
		methods["Next"] = func() *dbus.Error { calls <- []any{"Next"}; return nil }
	}
	if err := conn.ExportMethodTable(methods, playerPath, playerIface); err != nil {
		t.Fatal(err)
	}
	reply, err := conn.RequestName(playerPrefix+suffix, dbus.NameFlagDoNotQueue)
	if err != nil || reply != dbus.RequestNameReplyPrimaryOwner {
		t.Fatalf("RequestName %q: %v (%v)", suffix, err, reply)
	}
	return conn, calls
}

func TestAbsolutePositionTrackID(t *testing.T) {
	isolatedBus(t)
	const player = "seek-fixture"
	_, calls := mockPlayer(t, player, "Track")
	client, err := Connect()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = client.Close() })
	ctx := t.Context()
	target := client.conn.Object(playerPrefix+player, playerPath)
	const path = "/com/spotify/track/test"
	const noTrack = "/org/mpris/MediaPlayer2/TrackList/NoTrack"
	for _, test := range []struct {
		name  string
		value any
		valid bool
	}{
		{"object path", dbus.ObjectPath(path), true},
		{"Spotify string", path, true},
		{"missing", nil, false},
		{"wrong type", int64(42), false},
		{"invalid string", "spotify:track:test", false},
		{"NoTrack string", noTrack, false},
		{"NoTrack object path", dbus.ObjectPath(noTrack), false},
	} {
		t.Run(test.name, func(t *testing.T) {
			metadata := map[string]dbus.Variant{}
			if test.value != nil {
				metadata["mpris:trackid"] = dbus.MakeVariant(test.value)
			}
			if err := target.CallWithContext(ctx, properties+".Set", 0, playerIface, "Metadata", dbus.MakeVariant(metadata)).Err; err != nil {
				t.Fatal(err)
			}
			result, err := client.Execute(ctx, player, "Position", new("10.25"), "")
			if !test.valid {
				if !errors.Is(err, ErrUnsupported) {
					t.Fatalf("absolute seek = %v, %v; expected ErrUnsupported", result, err)
				}
				select {
				case call := <-calls:
					t.Fatalf("unexpected transport call: %#v", call)
				default:
				}
				return
			}
			if err != nil || result != true {
				t.Fatalf("absolute seek = %v, %v; expected success", result, err)
			}
			select {
			case call := <-calls:
				want := []any{"SetPosition", dbus.ObjectPath(path), int64(10250000)}
				if !reflect.DeepEqual(call, want) {
					t.Fatalf("transport call = %#v; expected %#v", call, want)
				}
			default:
				t.Fatal("player did not receive SetPosition")
			}
		})
	}
}

func TestClient(t *testing.T) {
	isolatedBus(t)
	client, err := Connect()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = client.Close() })
	ctx := t.Context()
	list := func(want []string) {
		t.Helper()
		got, err := client.List(ctx)
		if err != nil || !reflect.DeepEqual(got, want) {
			t.Fatalf("List = %v, %v; want %#v", got, err, want)
		}
	}
	list([]string{})
	_, _ = mockPlayer(t, "zeta", "Z")
	alpha, calls := mockPlayer(t, "alpha.instance1", "A")
	list([]string{"alpha.instance1", "zeta"})
	check := func(player, action string, value *string, key string, want any) {
		t.Helper()
		got, err := client.Execute(ctx, player, action, value, key)
		if err != nil || !reflect.DeepEqual(got, want) {
			t.Fatalf("%s %s = %#v, %v; want %#v", player, action, got, err, want)
		}
	}
	const player = "alpha.instance1"
	checkCall := func(action, value string, want ...any) {
		t.Helper()
		var arg *string
		if value != "" {
			arg = &value
		}
		check(player, action, arg, "", true)
		select {
		case got := <-calls:
			if !reflect.DeepEqual(got, want) {
				t.Fatalf("call = %#v; want %#v", got, want)
			}
		default:
			t.Fatalf("no call for %s", action)
		}
	}
	check("zeta", "Metadata", nil, "title", "Z")
	check(player, "Metadata", nil, "xesam:title", "A")
	check(player, "Metadata", nil, "artist", []any{"A", "B"})
	got, err := client.Execute(ctx, player, "Metadata", nil, "")
	if err != nil {
		t.Fatal(err)
	}
	data, err := json.Marshal(got)
	if err != nil || string(data) != `{"mpris:trackid":"/test/track","vendor:nested":{"path":"/test/track"},"xesam:artist":["A","B"],"xesam:title":"A"}` {
		t.Fatalf("metadata JSON = %s, %v", data, err)
	}
	check(player, "Status", nil, "", "Paused")
	checkCall("Play", "", "Play")
	checkCall("Pause", "", "Pause")
	checkCall("PlayPause", "", "PlayPause")
	checkCall("Next", "", "Next")
	check(player, "Position", nil, "", 2.5)
	checkCall("Position", "2", "SetPosition", dbus.ObjectPath("/test/track"), int64(2000000))
	checkCall("Position", "0.25+", "Seek", int64(250000))
	checkCall("Position", "2-", "Seek", int64(-2000000))
	checkCall("Open", "/tmp/a b#.ogg", "OpenUri", "file:///tmp/a%20b%23.ogg")
	checkCall("Open", "https://example.org/a.ogg", "OpenUri", "https://example.org/a.ogg")
	check(player, "Volume", new("0.25+"), "", true)
	check(player, "Volume", nil, "", 0.75)
	check(player, "Volume", new("1-"), "", true)
	check(player, "Volume", nil, "", 0.0)
	check(player, "Volume", new("1.25"), "", true)
	check(player, "Volume", nil, "", 1.25)
	got, err = client.Execute(ctx, "zeta", "Volume", nil, "")
	if err == nil || errors.Is(err, ErrUnsupported) {
		t.Fatalf("non-finite Volume = %v, %v; want a non-unsupported error", got, err)
	}
	if _, err := json.Marshal(got); err != nil {
		t.Fatalf("non-finite Volume response is not JSON-encodable: %v", err)
	}
	check(player, "Loop", new("pLaYlIsT"), "", true)
	check(player, "Loop", nil, "", "Playlist")
	for _, step := range []struct {
		arg  string
		want bool
	}{{"toggle", true}, {"Off", false}, {"ON", true}} {
		check(player, "Shuffle", &step.arg, "", true)
		check(player, "Shuffle", nil, "", step.want)
	}
	for _, action := range []string{"Previous", "Metadata"} {
		_, err := client.Execute(ctx, player, action, nil, "missing")
		if !errors.Is(err, ErrUnsupported) {
			t.Fatalf("%s error = %v; want ErrUnsupported", action, err)
		}
	}
	_, err = client.Execute(ctx, "zeta", "Next", nil, "")
	if dbusErr, ok := errors.AsType[dbus.Error](err); !ok || dbusErr.Name != "org.freedesktop.DBus.Error.UnknownMethod" || !errors.Is(err, ErrUnsupported) {
		t.Fatalf("missing Next error = %v; want UnknownMethod wrapped as ErrUnsupported", err)
	}
	for _, invalid := range []struct{ action, value string }{
		{"Open", "relative/file"}, {"Position", "1e30"}, {"Position", "NaN"},
		{"Volume", "-1"}, {"Loop", "yes"}, {"Shuffle", "random"},
	} {
		_, err := client.Execute(ctx, player, invalid.action, &invalid.value, "")
		if err == nil || errors.Is(err, ErrUnsupported) {
			t.Fatalf("%s %q error = %v; want validation error", invalid.action, invalid.value, err)
		}
	}
	_, err = client.Execute(ctx, player, "Stop", nil, "")
	if dbusErr, ok := errors.AsType[dbus.Error](err); !ok || dbusErr.Name != "com.example.Failed" || errors.Is(err, ErrUnsupported) {
		t.Fatalf("Stop error = %v; want preserved D-Bus failure", err)
	}
	if _, err := alpha.ReleaseName(playerPrefix + player); err != nil {
		t.Fatal(err)
	}
	list([]string{"zeta"})
	_, err = client.Execute(ctx, player, "Status", nil, "")
	if dbusErr, ok := errors.AsType[dbus.Error](err); !ok || dbusErr.Name != "org.freedesktop.DBus.Error.NameHasNoOwner" || errors.Is(err, ErrUnsupported) {
		t.Fatalf("disappeared player error = %v; want NameHasNoOwner", err)
	}
	cancelled, cancel := context.WithCancel(ctx)
	cancel()
	if _, err := client.List(cancelled); !errors.Is(err, context.Canceled) {
		t.Fatalf("cancelled List error = %v", err)
	}
}
