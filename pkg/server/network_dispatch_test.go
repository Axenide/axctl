package server

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"axctl/pkg/ipc"
	"axctl/pkg/network"
)

func startNetworkServer(t *testing.T, svc *network.Service) string {
	t.Helper()
	socketPath := filepath.Join(t.TempDir(), "axctl-network-test.sock")
	srv := NewWithOptions(ipc.Bundle{}, socketPath, &Options{Network: svc})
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

func disabledNetworkService() *network.Service {
	return network.NewService(&network.Options{Disabled: true})
}

func TestNetworkDispatchWithoutCompositor(t *testing.T) {
	if methodRequiresCompositor("Network.Devices") {
		t.Fatal("Network.Devices must work without a compositor")
	}
	socketPath := startNetworkServer(t, disabledNetworkService())
	result, errStr := dispatch(t, socketPath, "Network.Status", map[string]interface{}{})
	if errStr != "" {
		t.Fatalf("Network.Status error: %s", errStr)
	}
	if !strings.Contains(string(result), `"disabled"`) {
		t.Fatalf("Network.Status result = %s, want disabled state", result)
	}
	_, errStr = dispatch(t, socketPath, "Network.Devices", map[string]interface{}{})
	if !strings.Contains(errStr, "unavailable") {
		t.Fatalf("Network.Devices error = %q, want unavailable", errStr)
	}
	_, errStr = dispatch(t, socketPath, "Network.Nope", map[string]interface{}{})
	if errStr != "method not found" {
		t.Fatalf("Network.Nope error = %q, want method not found", errStr)
	}
}
