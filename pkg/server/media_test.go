package server

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"path/filepath"
	"reflect"
	"sort"
	"sync"
	"testing"
	"time"

	"axctl/pkg/ipc"
	"axctl/pkg/mpris"
)

type fakeMediaClient struct {
	players      []string
	events       chan mpris.Event
	mu           sync.Mutex
	calls        []string
	controlCalls []string
	execute      func(context.Context, string, string, *string, string) (any, error)
}

func (f *fakeMediaClient) Close() error { return nil }

func (f *fakeMediaClient) Watch(context.Context) (<-chan mpris.Event, error) {
	return f.events, nil
}

func (f *fakeMediaClient) List(context.Context) ([]string, error) { return f.players, nil }

func (f *fakeMediaClient) Execute(ctx context.Context, player, action string, value *string, key string) (any, error) {
	f.mu.Lock()
	f.calls = append(f.calls, player)
	if action == "PlayPause" {
		f.controlCalls = append(f.controlCalls, player)
	}
	f.mu.Unlock()
	if f.execute != nil {
		return f.execute(ctx, player, action, value, key)
	}
	switch action {
	case "Info":
		info := map[string]any{"player": player}
		if player == "demo" {
			info["identity"] = "Demo"
			info["canSeek"] = false
		}
		return info, nil
	case "PlayPause":
		if player == "demo" {
			return nil, mpris.ErrUnsupported
		}
		return true, nil
	case "Metadata":
		if key == "failed" && player == "demo" {
			return nil, errors.New("player disconnected")
		}
		return map[string]any{"xesam:title": player}, nil
	case "Position":
		return *value, nil
	default:
		return nil, errors.New("unexpected action")
	}
}

func connectMediaTestRPC(t *testing.T, s *Server) (*json.Encoder, *json.Decoder) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "media.sock")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	go func() {
		if conn, err := listener.AcceptUnix(); err == nil {
			s.handleConnection(conn)
		}
	}()
	conn, err := net.DialTimeout("unix", path, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = conn.Close() })
	if err := conn.SetDeadline(time.Now().Add(3 * time.Second)); err != nil {
		t.Fatal(err)
	}
	return json.NewEncoder(conn), json.NewDecoder(conn)
}

func TestStandaloneMediaRPC(t *testing.T) {
	client := &fakeMediaClient{players: []string{"demo", "demo.instance1", "other"}}
	s := &Server{media: client, servicesCtx: t.Context()}
	encoder, decoder := connectMediaTestRPC(t, s)
	for _, tc := range []struct {
		method, params, result, rpcError string
	}{
		{"List", `{}`, `["demo","demo.instance1","other"]`, ""},
		{"Info", `{"player":"demo.instance1"}`, `{"player":"demo.instance1"}`, ""},
		{"Info", `{"player":"demo","all":true}`, `[{"player":"demo","result":{"canSeek":false,"identity":"Demo","player":"demo"}},{"player":"demo.instance1","result":{"player":"demo.instance1"}}]`, ""},
		{"Metadata", `{"player":"demo.instance1"}`, `{"xesam:title":"demo.instance1"}`, ""},
		{"PlayPause", `{"player":"demo"}`, `true`, ""},
		{"Metadata", `{"player":"demo","all":true,"key":"failed"}`, `[{"player":"demo","error":"player disconnected"},{"player":"demo.instance1","result":{"xesam:title":"demo.instance1"}}]`, ""},
		{"Position", `{"value":"3.5-"}`, `"3.5-"`, ""},
		{"Play", `{"player":"missing"}`, `"ok"`, `no MPRIS player matches "missing"`},
		{"Open", `{}`, `"ok"`, "Media.Open requires a URI or absolute file path"},
	} {
		req := Request{ID: 1, Method: "Media." + tc.method, Params: json.RawMessage(tc.params)}
		if err := encoder.Encode(req); err != nil {
			t.Fatal(err)
		}
		var response struct {
			Result json.RawMessage
			Error  string
		}
		if err := decoder.Decode(&response); err != nil {
			t.Fatal(err)
		}
		if response.Error != tc.rpcError || (tc.rpcError == "" && string(response.Result) != tc.result) {
			t.Errorf("%s %s: result = %s, error = %q", tc.method, tc.params, response.Result, response.Error)
		}
	}
	client.mu.Lock()
	defer client.mu.Unlock()
	sort.Strings(client.calls)
	if want := []string{"demo", "demo", "demo", "demo", "demo.instance1", "demo.instance1", "demo.instance1", "demo.instance1", "demo.instance1"}; !reflect.DeepEqual(client.calls, want) {
		t.Errorf("target calls = %v, want %v", client.calls, want)
	}
	if want := []string{"demo", "demo.instance1"}; !reflect.DeepEqual(client.controlCalls, want) {
		t.Errorf("control fallback calls = %v, want %v", client.controlCalls, want)
	}
}

func TestMediaSubscription(t *testing.T) {
	client := &fakeMediaClient{events: make(chan mpris.Event, 4)}
	s := &Server{
		media:       client,
		servicesCtx: t.Context(),
		cache:       ipc.NewStateCache(),
	}
	s.hub = newEventHub(s.cache, func() *bool { return nil })
	s.StartServices()
	encoder, decoder := connectMediaTestRPC(t, s)
	if err := encoder.Encode(Request{ID: 1, Method: "System.Subscribe"}); err != nil {
		t.Fatal(err)
	}
	var response Response
	if err := decoder.Decode(&response); err != nil {
		t.Fatal(err)
	}
	if response.Result != "subscribed" {
		t.Fatalf("subscription response: %+v", response)
	}
	var dump Notification
	if err := decoder.Decode(&dump); err != nil {
		t.Fatal(err)
	}
	if dump.Method != "State.Dump" || dump.State == nil {
		t.Fatalf("first notification: %+v", dump)
	}

	const player = "demo.instance1"
	tests := []struct {
		event  mpris.Event
		method string
		params string
	}{
		{mpris.Event{Kind: "added", Player: player}, "Event.MediaPlayerAdded", `{"player":"demo.instance1"}`},
		{mpris.Event{Kind: "changed", Player: player, Changed: map[string]any{"PlaybackStatus": "Playing"}, Invalidated: []string{"Metadata"}},
			"Event.MediaPlayerChanged", `{"player":"demo.instance1","changed":{"PlaybackStatus":"Playing"},"invalidated":["Metadata"]}`},
		{mpris.Event{Kind: "seeked", Player: player, Position: new(0.0)}, "Event.MediaSeeked", `{"player":"demo.instance1","position":0}`},
		{mpris.Event{Kind: "removed", Player: player}, "Event.MediaPlayerRemoved", `{"player":"demo.instance1"}`},
	}
	for _, tc := range tests {
		client.events <- tc.event
	}
	for _, tc := range tests {
		var notification struct {
			JSONRPC string
			Method  string
			Params  json.RawMessage
			State   json.RawMessage
		}
		if err := decoder.Decode(&notification); err != nil {
			t.Fatal(err)
		}
		if notification.JSONRPC != "2.0" || notification.Method != tc.method || string(notification.Params) != tc.params || notification.State != nil {
			t.Errorf("wanted %s %s without state, got %+v", tc.method, tc.params, notification)
		}
	}
}

func TestMediaWithoutPlayers(t *testing.T) {
	s := &Server{servicesCtx: t.Context(), mediaErr: errors.New("test bus failure")}
	if _, err := s.handleMedia("List", nil); err == nil || !errors.Is(err, s.mediaErr) {
		t.Fatalf("unavailable bus error = %v", err)
	}
	s.media = &fakeMediaClient{players: []string{}}
	for _, action := range []string{"Info", "Metadata"} {
		result, err := s.handleMedia(action, json.RawMessage(`{"all":true}`))
		if err != nil || !reflect.DeepEqual(result, []mediaPlayerResult{}) {
			t.Errorf("%s all-player result = %#v, error = %v", action, result, err)
		}
		if _, err := s.handleMedia(action, nil); err == nil {
			t.Errorf("%s: expected an error when no default player exists", action)
		}
	}
}
