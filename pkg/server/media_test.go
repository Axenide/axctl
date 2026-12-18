package server

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"path/filepath"
	"reflect"
	"sync"
	"testing"
	"time"

	"axctl/pkg/mpris"
)

type fakeMediaClient struct {
	players []string
	mu      sync.Mutex
	calls   []string
}

func (f *fakeMediaClient) Close() error { return nil }

func (f *fakeMediaClient) List(context.Context) ([]string, error) { return f.players, nil }

func (f *fakeMediaClient) Execute(_ context.Context, player, action string, value *string, key string) (any, error) {
	f.mu.Lock()
	f.calls = append(f.calls, player)
	f.mu.Unlock()
	switch action {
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

func TestStandaloneMediaRPC(t *testing.T) {
	client := &fakeMediaClient{players: []string{"demo", "demo.instance1", "other"}}
	s := &Server{media: client, servicesCtx: context.Background()}
	path := filepath.Join(t.TempDir(), "media.sock")
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	go func() {
		if conn, err := listener.AcceptUnix(); err == nil {
			s.handleConnection(conn)
		}
	}()
	conn, err := net.DialTimeout("unix", path, time.Second)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := conn.SetDeadline(time.Now().Add(3 * time.Second)); err != nil {
		t.Fatal(err)
	}
	encoder, decoder := json.NewEncoder(conn), json.NewDecoder(conn)
	for _, tc := range []struct {
		method, params, result, rpcError string
	}{
		{"List", `{}`, `["demo","demo.instance1","other"]`, ""},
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
	if want := []string{"demo.instance1", "demo", "demo.instance1", "demo", "demo.instance1", "demo"}; !reflect.DeepEqual(client.calls, want) {
		t.Errorf("target calls = %v, want %v", client.calls, want)
	}
}

func TestMediaWithoutPlayers(t *testing.T) {
	s := &Server{servicesCtx: t.Context(), mediaErr: errors.New("test bus failure")}
	if _, err := s.handleMedia("List", nil); err == nil || !errors.Is(err, s.mediaErr) {
		t.Fatalf("unavailable bus error = %v", err)
	}
	s.media = &fakeMediaClient{players: []string{}}
	result, err := s.handleMedia("Metadata", json.RawMessage(`{"all":true}`))
	if err != nil || !reflect.DeepEqual(result, []mediaPlayerResult{}) {
		t.Fatalf("all-player result = %#v, error = %v", result, err)
	}
	if _, err := s.handleMedia("Metadata", nil); err == nil {
		t.Fatal("expected an error when no default player exists")
	}
}
