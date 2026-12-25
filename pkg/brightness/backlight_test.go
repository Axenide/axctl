package brightness

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

func makeFakePanel(t *testing.T, root, name string, cur, max int) {
	t.Helper()
	dir := filepath.Join(root, name)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "brightness"), []byte(strconv.Itoa(cur)+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "max_brightness"), []byte(strconv.Itoa(max)+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func readPanelRaw(t *testing.T, root, name string) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(root, name, "brightness"))
	if err != nil {
		t.Fatal(err)
	}
	return strings.TrimSpace(string(raw))
}

func TestBacklightEnumerateAndRead(t *testing.T) {
	root := t.TempDir()
	makeFakePanel(t, root, "intel_backlight", 128, 256)
	makeFakePanel(t, root, "amdgpu_bl1", 50, 100)
	if err := os.MkdirAll(filepath.Join(root, "not-a-panel"), 0o755); err != nil {
		t.Fatal(err)
	}

	b := newBacklightBackend(root)
	devs, err := b.enumerate()
	if err != nil {
		t.Fatalf("enumerate: %v", err)
	}
	if len(devs) != 2 {
		t.Fatalf("expected 2 panels, got %d (%v)", len(devs), devs)
	}
	if devs[0].Name != "backlight-amdgpu_bl1" || devs[1].Name != "backlight-intel_backlight" {
		t.Fatalf("expected sorted panels, got %v", devs)
	}
	for _, d := range devs {
		if d.Kind != KindBacklight || d.Key != "backlight" {
			t.Errorf("device %+v: kind/key mismatch", d)
		}
	}
	v, err := b.read(devs[1])
	if err != nil {
		t.Fatalf("read: %v", err)
	}
	if v != 0.5 {
		t.Errorf("read = %v, want 0.5", v)
	}
}

func TestBacklightApplyPerDevice(t *testing.T) {
	root := t.TempDir()
	makeFakePanel(t, root, "intel_backlight", 128, 256)
	makeFakePanel(t, root, "amdgpu_bl1", 50, 100)
	b := newBacklightBackend(root)

	intel := Device{Name: "backlight-intel_backlight", Key: "backlight", Kind: KindBacklight}
	if err := b.apply(intel, 0.25); err != nil {
		t.Fatalf("apply: %v", err)
	}
	if got := readPanelRaw(t, root, "intel_backlight"); got != "64" {
		t.Errorf("intel brightness raw = %q, want 64", got)
	}
	if got := readPanelRaw(t, root, "amdgpu_bl1"); got != "50" {
		t.Errorf("amdgpu panel must be untouched, got raw %q", got)
	}

	// Historical floor: 0% maps to 1% of range, never raw 0.
	if err := b.apply(intel, 0); err != nil {
		t.Fatalf("apply 0: %v", err)
	}
	if got := readPanelRaw(t, root, "intel_backlight"); got != "3" {
		t.Errorf("intel raw at 0%% = %q, want 3 (ceil of 1%% of 256)", got)
	}
}

func TestBacklightApplyPermissionErrorHintWithoutTools(t *testing.T) {
	t.Setenv("PATH", t.TempDir())
	root := t.TempDir()
	makeFakePanel(t, root, "intel_backlight", 128, 256)
	panelFile := filepath.Join(root, "intel_backlight", "brightness")
	if err := os.Chmod(panelFile, 0o444); err != nil {
		t.Fatal(err)
	}
	b := newBacklightBackend(root)
	dev := Device{Name: "backlight-intel_backlight", Kind: KindBacklight}
	err := b.apply(dev, 0.5)
	if err == nil {
		t.Fatalf("expected permission error")
	}
	if !strings.Contains(err.Error(), "video group") {
		t.Errorf("error should hint at the video group, got %v", err)
	}
}

func TestBacklightMissingRootEnumeratesEmpty(t *testing.T) {
	b := newBacklightBackend(filepath.Join(t.TempDir(), "nope"))
	devs, err := b.enumerate()
	if err != nil {
		t.Fatalf("enumerate: %v", err)
	}
	if len(devs) != 0 {
		t.Errorf("expected no devices, got %v", devs)
	}
}
