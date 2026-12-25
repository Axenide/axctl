package brightness

import (
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestParseDDCDetect(t *testing.T) {
	input := `Display 1
   I2C bus:          /dev/i2c-3
   DRM connector:    card1-HDMI-A-1
   Monitor:          GSM:23EA53:

Display 2
   I2C bus:          /dev/i2c-4
   DRM connector:    card1-DP-1
`
	got := parseDDCDetect(input)
	if len(got) != 2 {
		t.Fatalf("expected 2 displays, got %d", len(got))
	}
	want := []Device{
		{Name: "ddc-3", Key: "ddc-3", Kind: KindDDC, Bus: "3", Model: "GSM:23EA53:"},
		{Name: "ddc-4", Key: "ddc-4", Kind: "ddcutil", Bus: "4"},
	}
	want[1].Kind = KindDDC
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("device[%d]: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestParseDDCDetectIgnoresJunk(t *testing.T) {
	input := `Invalid header
   Some other text

Display 1
   I2C bus:          /dev/i2c-7
`
	got := parseDDCDetect(input)
	if len(got) != 1 {
		t.Fatalf("expected 1 display, got %d", len(got))
	}
	if got[0].Bus != "7" {
		t.Errorf("expected bus 7, got %q", got[0].Bus)
	}
}

func TestParseVCPGet(t *testing.T) {
	cases := []struct {
		in      string
		wantCur float64
		wantMax float64
		wantOK  bool
	}{
		{"VCP code 0x10 (Brightness)\ncurrent value = 60, max value = 100\n", 0.60, 100, true},
		{"current value = 12, max value = 1500\n", 12.0 / 1500.0, 1500, true},
		{"  current   value=80 max value=200\n", 0.40, 200, true},
		{"nothing useful here\n", 0, 0, false},
		{"current value = 5, max value = 0\n", 0, 0, false},
	}
	for _, tc := range cases {
		cur, mx, ok := parseVCPGet(tc.in)
		if ok != tc.wantOK {
			t.Errorf("input %q: ok=%v want %v", tc.in, ok, tc.wantOK)
			continue
		}
		if !ok {
			continue
		}
		if math.Abs(cur-tc.wantCur) > 1e-6 {
			t.Errorf("input %q: cur=%v want %v", tc.in, cur, tc.wantCur)
		}
		if mx != tc.wantMax {
			t.Errorf("input %q: max=%v want %v", tc.in, mx, tc.wantMax)
		}
	}
}

func TestSaveAndReadBrightnessFile(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	want := map[string]float64{
		"backlight-amdgpu_bl1": 60,
		"ddc-3":                75,
	}
	if err := writeSavedBrightness(want); err != nil {
		t.Fatalf("writeSavedBrightness: %v", err)
	}
	got, err := readSavedBrightness()
	if err != nil {
		t.Fatalf("readSavedBrightness: %v", err)
	}
	if len(got) != len(want) {
		t.Fatalf("len=%d want %d", len(got), len(want))
	}
	for k, v := range want {
		if math.Abs(got[k]-v) > 1e-6 {
			t.Errorf("%s: got %v want %v", k, got[k], v)
		}
	}
}

func TestReadSavedBrightnessMissing(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	got, err := readSavedBrightness()
	if err != nil {
		t.Fatalf("readSavedBrightness: %v", err)
	}
	if len(got) != 0 {
		t.Errorf("expected empty map, got %v", got)
	}
}

func TestReadSavedBrightnessSkipsMalformed(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)
	if err := os.MkdirAll(filepath.Join(dir, "axctl"), 0o755); err != nil {
		t.Fatal(err)
	}
	body := "backlight-x\t50\nmalformed line no tab\nbroken-value\tabc\nbacklight-y\t80\n"
	if err := os.WriteFile(filepath.Join(dir, "axctl", "brightness.tsv"), []byte(body), 0o644); err != nil {
		t.Fatalf("write brightness.tsv: %v", err)
	}
	got, err := readSavedBrightness()
	if err != nil {
		t.Fatalf("readSavedBrightness: %v", err)
	}
	want := map[string]float64{"backlight-x": 50, "backlight-y": 80}
	if len(got) != len(want) {
		t.Fatalf("len=%d want %d (%v)", len(got), len(want), got)
	}
	for k, v := range want {
		if math.Abs(got[k]-v) > 1e-6 {
			t.Errorf("%s: got %v want %v", k, got[k], v)
		}
	}
}

func installFakeTool(t *testing.T, dir, name, script string) string {
	t.Helper()
	bin := filepath.Join(dir, name)
	if err := os.WriteFile(bin, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	return bin
}

func TestFallbackApplyBacklightArgs(t *testing.T) {
	dir := t.TempDir()
	installFakeTool(t, dir, "brightnessctl", "#!/bin/sh\nIFS=' '\necho \"$*\" > \"$TMPDIR/called.txt\"\nexit 0\n")
	called := filepath.Join(dir, "called.txt")
	t.Setenv("PATH", dir)
	t.Setenv("TMPDIR", dir)

	if err := fallbackApplyBacklight("amdgpu_bl1", 0.6); err != nil {
		t.Fatalf("fallbackApplyBacklight: %v", err)
	}
	got, err := os.ReadFile(called)
	if err != nil {
		t.Fatalf("read called args: %v", err)
	}
	want := "-d amdgpu_bl1 --class backlight s 60% --quiet\n"
	if string(got) != want {
		t.Errorf("got %q, want %q", string(got), want)
	}

	if err := fallbackApplyBacklight("amdgpu_bl1", -0.5); err != nil {
		t.Fatal(err)
	}
	got, _ = os.ReadFile(called)
	if !strings.Contains(string(got), " s 1% ") {
		t.Errorf("negative value should clamp to 1%%, got %q", string(got))
	}
	if err := fallbackApplyBacklight("amdgpu_bl1", 1.5); err != nil {
		t.Fatal(err)
	}
	got, _ = os.ReadFile(called)
	if !strings.Contains(string(got), " s 100% ") {
		t.Errorf("over-1 value should clamp to 100%%, got %q", string(got))
	}
}

func TestFallbackApplyDDC(t *testing.T) {
	dir := t.TempDir()
	installFakeTool(t, dir, "ddcutil", "#!/bin/sh\nIFS=' '\necho \"$*\" > \"$TMPDIR/called.txt\"\nexit 0\n")
	called := filepath.Join(dir, "called.txt")
	t.Setenv("PATH", dir)
	t.Setenv("TMPDIR", dir)

	if err := fallbackApplyDDC("7", 42); err != nil {
		t.Fatalf("fallbackApplyDDC: %v", err)
	}
	got, err := os.ReadFile(called)
	if err != nil {
		t.Fatalf("read called args: %v", err)
	}
	want := "-b 7 setvcp 10 42\n"
	if string(got) != want {
		t.Errorf("got %q, want %q", string(got), want)
	}
}

func TestFallbackToolsAbsentIsHonestError(t *testing.T) {
	t.Setenv("PATH", t.TempDir())
	if err := fallbackApplyBacklight("x", 0.5); err == nil {
		t.Errorf("expected error when brightnessctl is absent")
	}
	if err := fallbackApplyDDC("3", 50); err == nil {
		t.Errorf("expected error when ddcutil is absent")
	}
	if _, err := fallbackReadBacklight("x"); err == nil {
		t.Errorf("expected error when brightnessctl is absent")
	}
	if _, err := fallbackReadDDC("3"); err == nil {
		t.Errorf("expected error when ddcutil is absent")
	}
}

func TestFallbackReadBacklightViaCommandSeam(t *testing.T) {
	origOut, origLook := commandOutput, lookPath
	defer func() { commandOutput, lookPath = origOut, origLook }()
	lookPath = func(string) (string, error) { return "/usr/bin/brightnessctl", nil }
	commandOutput = func(name string, args ...string) ([]byte, error) {
		if name != "brightnessctl" {
			t.Fatalf("unexpected command %q %v", name, args)
		}
		last := args[len(args)-1]
		switch last {
		case "g":
			return []byte("128\n"), nil
		case "m":
			return []byte("256\n"), nil
		default:
			t.Fatalf("unexpected args %v", args)
			return nil, nil
		}
	}
	v, err := fallbackReadBacklight("intel_backlight")
	if err != nil {
		t.Fatalf("fallbackReadBacklight: %v", err)
	}
	if v != 0.5 {
		t.Fatalf("got %v want 0.5", v)
	}
}

func TestServiceWithNoDevicesAndNoTools(t *testing.T) {
	t.Setenv("PATH", t.TempDir())
	svc := NewService(&Options{
		BacklightRoot: filepath.Join(t.TempDir(), "does-not-exist"),
		I2CDevDir:     t.TempDir(),
	})
	if _, err := svc.ResolveTargets("does-not-exist"); err == nil {
		t.Errorf("expected error for unknown monitor")
	}
	devs, err := svc.List()
	if err != nil {
		t.Fatalf("List: %v", err)
	}
	if len(devs) != 0 {
		t.Errorf("expected no devices, got %d", len(devs))
	}
	if err := svc.Set("", 0.5); err == nil {
		t.Errorf("expected error when no monitors are available")
	}
}
