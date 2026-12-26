package server

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"axctl/pkg/bluetooth"
	"axctl/pkg/ipc"
)

func startBluetoothServer(t *testing.T, svc *bluetooth.Service) string {
	t.Helper()
	socketPath := filepath.Join(t.TempDir(), "axctl-bluetooth-test.sock")
	srv := NewWithOptions(ipc.Bundle{}, socketPath, &Options{Bluetooth: svc})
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

func TestBluetoothDispatchWithoutCompositor(t *testing.T) {
	if methodRequiresCompositor("Bluetooth.Adapters") {
		t.Fatal("Bluetooth.Adapters must work without a compositor")
	}
	svc := bluetooth.NewService(&bluetooth.Options{Disabled: true})
	socketPath := startBluetoothServer(t, svc)
	result, errStr := dispatch(t, socketPath, "Bluetooth.Status", map[string]interface{}{})
	if errStr != "" {
		t.Fatalf("Bluetooth.Status error: %s", errStr)
	}
	if !strings.Contains(string(result), `"state":"disabled"`) {
		t.Fatalf("Bluetooth.Status result = %s, want disabled state", result)
	}
	_, errStr = dispatch(t, socketPath, "Bluetooth.Adapters", map[string]interface{}{})
	if !strings.Contains(errStr, "unavailable") {
		t.Fatalf("Bluetooth.Adapters error = %q, want unavailable", errStr)
	}
	_, errStr = dispatch(t, socketPath, "Bluetooth.Bogus", map[string]interface{}{})
	if errStr != "method not found" {
		t.Fatalf("Bluetooth.Bogus error = %q, want method not found", errStr)
	}
}
