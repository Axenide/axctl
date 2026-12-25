package server

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"axctl/pkg/audio"
	"axctl/pkg/ipc"
)

func startAudioServer(t *testing.T, svc *audio.Service) string {
	t.Helper()
	socketPath := filepath.Join(t.TempDir(), "axctl-audio-test.sock")
	srv := NewWithOptions(ipc.Bundle{}, socketPath, &Options{Audio: svc})
	go srv.Start()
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
	t.Cleanup(func() { _ = os.Remove(socketPath) })
	return socketPath
}

func TestAudioDispatchWithoutCompositor(t *testing.T) {
	if methodRequiresCompositor("Audio.Devices") {
		t.Fatal("Audio.Devices must work without a compositor")
	}
	svc := audio.NewService(&audio.Options{Disabled: true})
	socketPath := startAudioServer(t, svc)
	result, errStr := dispatch(t, socketPath, "Audio.Status", map[string]interface{}{})
	if errStr != "" {
		t.Fatalf("Audio.Status error: %s", errStr)
	}
	if !strings.Contains(string(result), `"disabled"`) {
		t.Fatalf("Audio.Status result = %s, want disabled state", result)
	}
	_, errStr = dispatch(t, socketPath, "Audio.Devices", map[string]interface{}{})
	if !strings.Contains(errStr, "unavailable") {
		t.Fatalf("Audio.Devices error = %q, want unavailable", errStr)
	}
	_, errStr = dispatch(t, socketPath, "Audio.Nope", map[string]interface{}{})
	if errStr != "method not found" {
		t.Fatalf("Audio.Nope error = %q, want method not found", errStr)
	}
}
