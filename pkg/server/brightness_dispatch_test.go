package server

import (
	"encoding/json"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"axctl/pkg/brightness"
	"axctl/pkg/ipc/mock"
)

func dispatch(t *testing.T, socketPath, method string, params interface{}) (json.RawMessage, string) {
	t.Helper()
	conn, err := net.Dial("unix", socketPath)
	if err != nil {
		t.Fatalf("%s: dial failed: %v", method, err)
	}
	defer conn.Close()
	req := map[string]interface{}{
		"id":     1,
		"method": method,
		"params": params,
	}
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		t.Fatalf("%s: encode failed: %v", method, err)
	}
	var resp struct {
		Result json.RawMessage `json:"result"`
		Error  string          `json:"error"`
	}
	if err := json.NewDecoder(conn).Decode(&resp); err != nil {
		t.Fatalf("%s: decode failed: %v", method, err)
	}
	return resp.Result, resp.Error
}

func startBrightnessServer(t *testing.T, svc *brightness.Service) string {
	t.Helper()
	socketPath := filepath.Join(t.TempDir(), "axctl-test.sock")
	srv := NewWithOptions(mock.NewCompositor().Bundle(), socketPath, &Options{Brightness: svc})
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

func emptyBrightnessService(t *testing.T) *brightness.Service {
	t.Helper()
	// Isolate from the host hardware: empty sysfs and i2c roots, and no
	// external tools on PATH. The native path must simply see no devices.
	t.Setenv("PATH", "/nonexistent-axctl-test-path")
	return brightness.NewService(&brightness.Options{
		BacklightRoot: t.TempDir(),
		I2CDevDir:     t.TempDir(),
	})
}

func TestBrightnessDispatchUnknown(t *testing.T) {
	socketPath := startBrightnessServer(t, emptyBrightnessService(t))

	// With no devices discovered, Brightness.List must still be wired
	// and return an empty array (not the "method not found" error).
	result, errStr := dispatch(t, socketPath, "Brightness.List", map[string]interface{}{})
	if errStr == "method not found" {
		t.Fatalf("Brightness.List should be wired, got 'method not found'")
	}
	if errStr != "" {
		t.Fatalf("Brightness.List should not error on no devices, got %q", errStr)
	}
	if got := string(result); got != "[]" {
		t.Errorf("Brightness.List with no devices should return [], got %q", got)
	}
}

func TestBrightnessGetRequiresMonitor(t *testing.T) {
	socketPath := startBrightnessServer(t, emptyBrightnessService(t))

	_, errStr := dispatch(t, socketPath, "Brightness.Get", map[string]interface{}{})
	if errStr == "" {
		t.Errorf("Brightness.Get without monitor should error")
	}
}

func TestBrightnessDispatchNativeSysfsAndFlush(t *testing.T) {
	// No external tools on PATH: the optional ddcutil fallback must not
	// leak the host's real monitors into this isolated sysfs test.
	t.Setenv("PATH", t.TempDir())
	root := t.TempDir()
	panel := filepath.Join(root, "intel_backlight")
	if err := os.MkdirAll(panel, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(panel, "brightness"), []byte("128\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(panel, "max_brightness"), []byte("256\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	svc := brightness.NewService(&brightness.Options{
		BacklightRoot: root,
		I2CDevDir:     t.TempDir(),
	})
	socketPath := startBrightnessServer(t, svc)

	result, errStr := dispatch(t, socketPath, "Brightness.List", map[string]interface{}{})
	if errStr != "" {
		t.Fatalf("Brightness.List error = %q", errStr)
	}
	var devs []map[string]interface{}
	if err := json.Unmarshal(result, &devs); err != nil {
		t.Fatalf("unmarshal list: %v (%s)", err, result)
	}
	if len(devs) != 1 || devs[0]["name"] != "backlight-intel_backlight" || devs[0]["kind"] != "backlight" {
		t.Fatalf("unexpected devices: %v", devs)
	}
	if got, _ := devs[0]["brightness"].(float64); got != 0.5 {
		t.Errorf("brightness = %v, want 0.5", got)
	}

	if _, errStr := dispatch(t, socketPath, "Brightness.Set", map[string]interface{}{
		"monitor": "backlight-intel_backlight", "value": 0.75,
	}); errStr != "" {
		t.Fatalf("Brightness.Set error = %q", errStr)
	}
	raw, err := os.ReadFile(filepath.Join(panel, "brightness"))
	if err != nil {
		t.Fatal(err)
	}
	if string(raw) != "192\n" {
		t.Errorf("raw brightness after set = %q, want 192", raw)
	}

	for i := 0; i < 3; i++ {
		if _, errStr := dispatch(t, socketPath, "Brightness.Adjust", map[string]interface{}{
			"monitor": "backlight-intel_backlight", "delta": 0.05,
		}); errStr != "" {
			t.Fatalf("Brightness.Adjust error = %q", errStr)
		}
	}
	if _, errStr := dispatch(t, socketPath, "Brightness.Flush", map[string]interface{}{
		"monitor": "backlight-intel_backlight",
	}); errStr != "" {
		t.Fatalf("Brightness.Flush error = %q", errStr)
	}
	raw, err = os.ReadFile(filepath.Join(panel, "brightness"))
	if err != nil {
		t.Fatal(err)
	}
	// Residual quantization: if a coalesced apply lands between adjust
	// calls, the next adjust starts from the panel's raw readback, which
	// can drift the final raw value by ~1 unit per step from 230.
	finalRaw, err := strconv.Atoi(strings.TrimSpace(string(raw)))
	if err != nil {
		t.Fatalf("parse raw brightness %q: %v", raw, err)
	}
	if finalRaw < 227 || finalRaw > 233 {
		t.Errorf("raw brightness after adjusts+flush = %d, want ~230 (90%% of 256)", finalRaw)
	}
}

func TestOverviewToggleDispatch(t *testing.T) {
	mockComp := mock.NewCompositor()
	socketPath := filepath.Join(t.TempDir(), "axctl-test.sock")
	srv := New(mockComp.Bundle(), socketPath)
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

	result, errString := dispatch(t, socketPath, "Overview.Toggle", map[string]interface{}{})
	if errString != "" {
		t.Fatalf("Overview.Toggle error = %q", errString)
	}
	if result != nil && string(result) != "null" && string(result) != `"ok"` {
		t.Fatalf("unexpected result: %s", string(result))
	}
	if got := mockComp.ToggleOverviewCalls(); got != 1 {
		t.Fatalf("ToggleOverviewCalls = %d, want 1", got)
	}
}

func TestSystemGetCompositorDispatch(t *testing.T) {
	mockComp := mock.NewCompositor()
	socketPath := filepath.Join(t.TempDir(), "axctl-test.sock")
	srv := New(mockComp.Bundle(), socketPath)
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

	result, errString := dispatch(t, socketPath, "System.GetCompositor", map[string]interface{}{})
	if errString != "" {
		t.Fatalf("System.GetCompositor error = %q", errString)
	}
	var name string
	if err := json.Unmarshal(result, &name); err != nil {
		t.Fatalf("unmarshal result: %v (%s)", err, string(result))
	}
	if name == "" {
		t.Fatalf("compositor name = %q, want non-empty", name)
	}
}
