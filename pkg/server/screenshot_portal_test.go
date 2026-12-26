package server

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/godbus/dbus/v5"

	"axctl/pkg/screenshot"
)

func TestPortalGstArgs(t *testing.T) {
	args := portalGstArgs(42, 1920, 1080)
	joined := strings.Join(args, " ")
	for _, want := range []string{"pipewiresrc", "path=42", "videoconvert", "video/x-raw,format=RGBA,width=1920,height=1080", "fdsink"} {
		if !strings.Contains(joined, want) {
			t.Fatalf("portalGstArgs missing %q in %q", want, joined)
		}
	}
}

func TestParsePortalStreams(t *testing.T) {
	props := map[string]dbus.Variant{
		"size":      dbus.MakeVariant([]dbus.Variant{dbus.MakeVariant(int32(1920)), dbus.MakeVariant(int32(1080))}),
		"transform": dbus.MakeVariant(uint32(1)),
	}
	stream := dbus.MakeVariant([]dbus.Variant{dbus.MakeVariant(uint32(42)), dbus.MakeVariant(props)})
	got, err := parsePortalStreams(dbus.MakeVariant([]dbus.Variant{stream}))
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got[0].nodeID != 42 || got[0].width != 1920 || got[0].height != 1080 || got[0].transform != 1 {
		t.Fatalf("parsePortalStreams = %+v", got)
	}

	// godbus also decodes a(ia{sv}) as [][]interface{} depending on the path.
	rawProps := map[string]dbus.Variant{
		"size":      dbus.MakeVariant([]interface{}{int32(800), int32(600)}),
		"transform": dbus.MakeVariant(uint32(0)),
	}
	raw := [][]interface{}{{uint32(7), rawProps}}
	got, err = parsePortalStreams(dbus.MakeVariant(raw))
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 1 || got[0].nodeID != 7 || got[0].width != 800 || got[0].height != 600 {
		t.Fatalf("parsePortalStreams(raw) = %+v", got)
	}
}

func TestPortalRestoreTokenRoundtrip(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_DATA_HOME", dir)
	if loadPortalRestoreToken() != "" {
		t.Fatal("expected empty token initially")
	}
	if err := savePortalRestoreToken("tok-123"); err != nil {
		t.Fatal(err)
	}
	if got := loadPortalRestoreToken(); got != "tok-123" {
		t.Fatalf("token = %q", got)
	}
	info, err := os.Stat(filepath.Join(dir, "axctl", "portal-screencast-token"))
	if err != nil {
		t.Fatal(err)
	}
	if perm := info.Mode().Perm(); perm != 0o600 {
		t.Fatalf("token file perm = %o, want 600", perm)
	}
}

func TestScreenshotPortalValidationBeforeSession(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	cases := []struct {
		action  string
		params  string
		wantSub string
	}{
		{"StreamStart", `{"mode":"region","region":{"x":0,"y":0,"width":10,"height":10},"source":"portal"}`, "portal source supports only"},
		{"StreamStart", `{"mode":"all","source":"portal"}`, "portal source supports only"},
		{"StreamStart", `{"mode":"monitor","source":"bogus"}`, "unsupported screenshot source"},
		{"RecordStart", `{"mode":"region","region":{"x":0,"y":0,"width":10,"height":10},"source":"portal","output":"/tmp/x.mp4"}`, "portal source supports only"},
		{"RecordStart", `{"mode":"monitor","source":"bogus","output":"/tmp/x.mp4"}`, "unsupported screenshot source"},
	}
	for _, tc := range cases {
		_, err := srv.handleScreenshot(tc.action, json.RawMessage(tc.params))
		if err == nil || !strings.Contains(err.Error(), tc.wantSub) {
			t.Errorf("%s %s: err = %v, want substring %q", tc.action, tc.params, err, tc.wantSub)
		}
	}
}
