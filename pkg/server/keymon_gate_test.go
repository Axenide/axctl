package server

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"axctl/pkg/config"
	"axctl/pkg/ipc"
	"axctl/pkg/ipc/mock"
	"axctl/pkg/keymon"
)

type recordingCompositor struct {
	*mock.Compositor

	batchKeybindsPayloads []string
	bindKeyCalls          []string
	unbindKeyCalls        []string
	batchErr              error
	unbindErr             error
	batchEntered          chan struct{}
	batchRelease          chan struct{}
}

// Bundle overrides the promoted mock Bundle so capability extraction sees
// this recorder's overrides, not the embedded mock's.
func (c *recordingCompositor) Bundle() ipc.Bundle { return ipc.BundleOf(c) }

func (c *recordingCompositor) BatchKeybinds(jsonPayload string) error {
	c.batchKeybindsPayloads = append(c.batchKeybindsPayloads, jsonPayload)
	if c.batchEntered != nil {
		c.batchEntered <- struct{}{}
		<-c.batchRelease
	}
	return c.batchErr
}

func (c *recordingCompositor) BindKey(mods, key, command string) error {
	c.bindKeyCalls = append(c.bindKeyCalls, mods+","+key+","+command)
	return nil
}

func (c *recordingCompositor) UnbindKey(mods, key string) error {
	c.unbindKeyCalls = append(c.unbindKeyCalls, mods+","+key)
	return c.unbindErr
}

func modifierSelfPayload() ipc.ConfigUniversal {
	return ipc.ConfigUniversal{
		Keybinds: ipc.ConfigKeybinds{
			Custom: []ipc.Keybind{
				{Modifiers: []string{"SUPER"}, Key: "Super_L", Dispatcher: "exec", Argument: "ambxst run launcher", Enabled: true},
			},
		},
	}
}

func TestSyncKeyMonitorOnlyActiveOnNiri(t *testing.T) {
	srv := &Server{
		bundle:   mock.NewCompositor().Bundle(),
		cfgState: config.NewConfigState(),
		keyMon:   keymon.NewMonitor(),
	}

	srv.SeedConfigState(modifierSelfPayload())

	status := srv.keyMon.Status()
	if status.Open {
		t.Fatalf("keymon must not open devices on non-niri compositors")
	}
	if len(status.Binds) != 0 {
		t.Fatalf("keymon binds must be empty on non-niri compositors, got %v", status.Binds)
	}
}

func TestBindKeyModifierSelfRoutesToBatchOnNonNiri(t *testing.T) {
	rec := &recordingCompositor{Compositor: mock.NewCompositor()}
	socketPath := filepath.Join(t.TempDir(), "axctl-test.sock")
	srv := New(rec.Bundle(), socketPath)
	go srv.Start()
	defer func() {
		_ = os.Remove(socketPath)
	}()

	deadline := time.Now().Add(2 * time.Second)
	for {
		if _, statErr := os.Stat(socketPath); statErr == nil {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("test server did not start")
		}
		time.Sleep(10 * time.Millisecond)
	}

	_, errStr := dispatch(t, socketPath, "Config.BindKey", map[string]interface{}{
		"mods":    "SUPER",
		"key":     "Super_L",
		"command": "ambxst run launcher",
	})
	if errStr != "" {
		t.Fatalf("Config.BindKey error = %q", errStr)
	}

	if len(rec.bindKeyCalls) != 0 {
		t.Fatalf("modifier-self bind must not go through BindKey, got %v", rec.bindKeyCalls)
	}
	if len(rec.batchKeybindsPayloads) != 1 {
		t.Fatalf("modifier-self bind should be routed through BatchKeybinds, got %d calls", len(rec.batchKeybindsPayloads))
	}

	var payload ipc.BatchKeybindsPayload
	if err := json.Unmarshal([]byte(rec.batchKeybindsPayloads[0]), &payload); err != nil {
		t.Fatalf("batch payload unmarshal: %v", err)
	}
	if len(payload.Binds) != 1 || payload.Binds[0].Key != "Super_L" || !payload.Binds[0].Enabled {
		t.Fatalf("batch payload should carry the Super_L bind, got %+v", payload)
	}

	status := srv.keyMon.Status()
	if status.Open || len(status.Binds) != 0 {
		t.Fatalf("keymon must stay inactive on non-niri compositors, got %+v", status)
	}
}

func TestUnbindKeyModifierSelfRoutesToCompositorOnNonNiri(t *testing.T) {
	rec := &recordingCompositor{Compositor: mock.NewCompositor()}
	socketPath := filepath.Join(t.TempDir(), "axctl-test.sock")
	srv := New(rec.Bundle(), socketPath)
	go srv.Start()
	defer func() {
		_ = os.Remove(socketPath)
	}()

	deadline := time.Now().Add(2 * time.Second)
	for {
		if _, statErr := os.Stat(socketPath); statErr == nil {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("test server did not start")
		}
		time.Sleep(10 * time.Millisecond)
	}

	_, errStr := dispatch(t, socketPath, "Config.UnbindKey", map[string]interface{}{
		"mods": "SUPER",
		"key":  "Super_L",
	})
	if errStr != "" {
		t.Fatalf("Config.UnbindKey error = %q", errStr)
	}

	found := false
	for _, call := range rec.unbindKeyCalls {
		if strings.HasPrefix(call, "SUPER,Super_L") {
			found = true
		}
	}
	if !found {
		t.Fatalf("modifier-self unbind should reach the compositor, got %v", rec.unbindKeyCalls)
	}

	status := srv.keyMon.Status()
	if status.Open || len(status.Binds) != 0 {
		t.Fatalf("keymon must stay inactive on non-niri compositors, got %+v", status)
	}
}

// Invariant (ax-quitecture audit): the cached config and keymon projection
// must reflect only mutations the compositor accepted. A rejected
// modifier-self bind/unbind or keybinds batch must not change the cache.

func customBindCount(t *testing.T, srv *Server) int {
	t.Helper()
	cur, ok := srv.cfgState.Current()
	if !ok {
		t.Fatal("expected seeded config state")
	}
	return len(cur.Keybinds.Custom)
}

func TestBindKeyModifierSelfFailureLeavesCacheUnchanged(t *testing.T) {
	rec := &recordingCompositor{Compositor: mock.NewCompositor(), batchErr: errors.New("boom")}
	srv := NewWithOptions(rec.Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	srv.SeedConfigState(ipc.ConfigUniversal{})
	_, err := srv.handleConfig("BindKey", json.RawMessage(`{"mods":"SUPER","key":"Super_L","command":"x"}`))
	if err == nil {
		t.Fatal("expected BatchKeybinds error to propagate")
	}
	if got := customBindCount(t, srv); got != 0 {
		t.Fatalf("failed bind leaked into cache: %d custom binds", got)
	}
}

func TestUnbindKeyModifierSelfFailureLeavesCacheUnchanged(t *testing.T) {
	rec := &recordingCompositor{Compositor: mock.NewCompositor(), unbindErr: errors.New("boom")}
	srv := NewWithOptions(rec.Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	srv.SeedConfigState(modifierSelfPayload())
	_, err := srv.handleConfig("UnbindKey", json.RawMessage(`{"mods":"SUPER","key":"Super_L"}`))
	if err == nil {
		t.Fatal("expected UnbindKey error to propagate")
	}
	if got := customBindCount(t, srv); got != 1 {
		t.Fatalf("failed unbind removed bind from cache: %d custom binds", got)
	}
}

func TestKeybindsBatchFailureLeavesCacheUnchanged(t *testing.T) {
	rec := &recordingCompositor{Compositor: mock.NewCompositor(), batchErr: errors.New("boom")}
	srv := NewWithOptions(rec.Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	srv.SeedConfigState(ipc.ConfigUniversal{})
	payload, _ := json.Marshal(ipc.BatchKeybindsPayload{Binds: []ipc.Keybind{{
		Modifiers: []string{"SUPER"}, Key: "T", Dispatcher: "exec", Argument: "foot", Enabled: true,
	}}})
	raw, _ := json.Marshal(map[string]string{"payload": string(payload)})
	_, err := srv.handleConfig("KeybindsBatch", raw)
	if err == nil {
		t.Fatal("expected BatchKeybinds error to propagate")
	}
	if got := customBindCount(t, srv); got != 0 {
		t.Fatalf("failed batch leaked into cache: %d custom binds", got)
	}
}

func TestConcurrentModifierBindsAreSerialized(t *testing.T) {
	rec := &recordingCompositor{
		Compositor:   mock.NewCompositor(),
		batchEntered: make(chan struct{}, 4),
		batchRelease: make(chan struct{}),
	}
	srv := NewWithOptions(rec.Bundle(), filepath.Join(t.TempDir(), "s.sock"), &Options{DisableIdle: true})
	defer srv.Close()
	srv.SeedConfigState(ipc.ConfigUniversal{})

	bind := func(key string) {
		_, _ = srv.handleConfig("BindKey", json.RawMessage(`{"mods":"SUPER","key":"`+key+`","command":"x"}`))
	}
	// Super_L/Super_R are modifier-self keys on every backend.
	done := make(chan struct{}, 2)
	go func() { bind("Super_L"); done <- struct{}{} }()
	// First bind must reach the compositor and block there.
	select {
	case <-rec.batchEntered:
	case <-time.After(2 * time.Second):
		t.Fatal("first bind never reached BatchKeybinds")
	}
	go func() { bind("Super_R"); done <- struct{}{} }()
	// While the first apply is in flight, the second must not enter the
	// compositor call: plan/commit sections are serialized.
	select {
	case <-rec.batchEntered:
		t.Fatal("second bind entered BatchKeybinds concurrently")
	case <-time.After(150 * time.Millisecond):
	}
	close(rec.batchRelease)
	<-done
	<-done
	if got := customBindCount(t, srv); got != 2 {
		t.Fatalf("expected both binds committed serially, got %d", got)
	}
}
