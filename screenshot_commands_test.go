package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"net"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"
)

func TestScreenshotCLIParseModes(t *testing.T) {
	for _, tc := range []struct {
		name string
		args []string
		want map[string]any
	}{
		{"default focused monitor", []string{"capture"}, map[string]any{"mode": "monitor"}},
		{"monitor space form", []string{"capture", "--monitor", "DP-1"},
			map[string]any{"mode": "monitor", "monitor": "DP-1"}},
		{"monitor equals form", []string{"capture", "--monitor=DP-1"},
			map[string]any{"mode": "monitor", "monitor": "DP-1"}},
		{"window without id", []string{"capture", "--window"}, map[string]any{"mode": "window"}},
		{"window with id", []string{"capture", "--window", "0x123"},
			map[string]any{"mode": "window", "windowId": "0x123"}},
		{"window equals form", []string{"capture", "--window=0x123"},
			map[string]any{"mode": "window", "windowId": "0x123"}},
		{"window before boolean flag", []string{"capture", "--window", "--clipboard"},
			map[string]any{"mode": "window", "clipboard": true}},
		{"region", []string{"capture", "--region", "10,20,800,600"},
			map[string]any{"mode": "region", "region": map[string]any{"x": 10, "y": 20, "width": 800, "height": 600}}},
		{"region equals form", []string{"capture", "--region=-5,0,100,50"},
			map[string]any{"mode": "region", "region": map[string]any{"x": -5, "y": 0, "width": 100, "height": 50}}},
		{"all", []string{"capture", "--all"}, map[string]any{"mode": "all"}},
		{"output path", []string{"capture", "--output", "/tmp/shot.png"},
			map[string]any{"mode": "monitor", "output": "/tmp/shot.png"}},
		{"output equals form", []string{"capture", "--output=/tmp/shot.png"},
			map[string]any{"mode": "monitor", "output": "/tmp/shot.png"}},
		{"output stdout dash", []string{"capture", "--output", "-"},
			map[string]any{"mode": "monitor", "output": "-"}},
		{"output stdout equals form", []string{"capture", "--output=-"},
			map[string]any{"mode": "monitor", "output": "-"}},
		{"clipboard and cursor", []string{"capture", "--clipboard", "--cursor"},
			map[string]any{"mode": "monitor", "clipboard": true, "overlayCursor": true}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := parseScreenshotArgs(tc.args)
			if err != nil {
				t.Fatalf("parseScreenshotArgs(%v): %v", tc.args, err)
			}
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("parseScreenshotArgs(%v) = %#v; want %#v", tc.args, got, tc.want)
			}
		})
	}
}

func TestScreenshotCLIArgumentErrors(t *testing.T) {
	t.Setenv("AXCTL_SOCKET", filepath.Join(t.TempDir(), "absent.sock"))
	for _, args := range [][]string{
		{"bogus"},
		{"capture", "--bogus"},
		{"capture", "--monitor"},
		{"capture", "--monitor=DP-1", "--all"},
		{"capture", "--window", "--region", "0,0,10,10"},
		{"capture", "--all", "--all"},
		{"capture", "--region", "0,0,10"},
		{"capture", "--region", "0,0,0,10"},
		{"capture", "--region", "0,0,10,0"},
		{"capture", "--region", "a,b,c,d"},
		{"capture", "--output"},
		{"capture", "extra"},
		{"record", "--clipboard"},
		{"record", "--interval-ms", "100"},
		{"record", "--monitor", "DP-1", "--all"},
		{"record", "--fps"},
		{"record", "--fps=abc"},
		{"record", "--codec", "bogus"},
		{"record", "--codec=bogus"},
		{"record", "--codec"},
		{"record", "--encoder", "bogus"},
		{"record", "--encoder=bogus"},
		{"record", "--encoder"},
		{"record", "--encoder", "gpu", "--encoder", "cpu"},
		{"record", "--codec", "av1", "--codec", "h264"},
		{"record", "--bitrate=bogus"},
		{"record", "--bitrate", "12M", "--bitrate", "8M"},
		{"record", "--bitrate"},
		{"capture", "--bitrate", "12M"},
		{"capture", "--encoder", "gpu"},
		{"capture", "--codec", "av1"},
		{"stream-start", "--output", "/tmp/x.png"},
		{"stream-start", "--interval-ms"},
		{"stream-start", "--interval-ms=abc"},
		{"stream-stop"},
		{"stream-stop", "stream-1", "stream-2"},
		{"stream-stop", "--session"},
		{"stream-stop", "--bogus", "stream-1"},
	} {
		var stdout, stderr bytes.Buffer
		if code := runScreenshotCLI(args, &stdout, &stderr); code != 2 || stdout.Len() != 0 || stderr.Len() == 0 {
			t.Errorf("%v: exit %d, stdout %q, stderr %q; want exit 2 with usage error", args, code, &stdout, &stderr)
		}
	}
}

func TestScreenshotCLIHelp(t *testing.T) {
	t.Setenv("AXCTL_SOCKET", filepath.Join(t.TempDir(), "absent.sock"))
	for _, args := range [][]string{{}, {"--help"}, {"-h"}, {"capture", "--help"}} {
		var stdout, stderr bytes.Buffer
		if code := runScreenshotCLI(args, &stdout, &stderr); code != 0 || stderr.Len() != 0 ||
			!strings.Contains(stdout.String(), "--output -") ||
			!strings.Contains(stdout.String(), "focused monitor") ||
			!strings.Contains(stdout.String(), "XDG_PICTURES_DIR") {
			t.Fatalf("%v: exit %d, stdout %q, stderr %q", args, code, &stdout, &stderr)
		}
	}
}

func TestScreenshotCLIOutputToStdoutAndJSON(t *testing.T) {
	payload := []byte{0x89, 'P', 'N', 'G', 0x0d, 0x0a, 0x00, 0xff}
	encoded := base64.StdEncoding.EncodeToString(payload)
	for _, tc := range []struct {
		name   string
		args   []string
		params map[string]any
		result any
		want   []byte
	}{
		{"stdout png", []string{"capture", "--output", "-"},
			map[string]any{"mode": "monitor", "output": "-"},
			map[string]any{"data": encoded, "width": 2, "height": 3, "format": "png", "monitor": "DP-1", "outputs": []string{"DP-1"}},
			payload},
		{"json result", []string{"capture", "--monitor=DP-1"},
			map[string]any{"mode": "monitor", "monitor": "DP-1"},
			map[string]any{"path": "/tmp/shot.png", "width": 2, "height": 3, "format": "png", "monitor": "DP-1", "outputs": []string{"DP-1"}},
			[]byte("{\n  \"format\": \"png\",\n  \"height\": 3,\n  \"monitor\": \"DP-1\",\n  \"outputs\": [\n    \"DP-1\"\n  ],\n  \"path\": \"/tmp/shot.png\",\n  \"width\": 2\n}\n")},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "screenshot.sock")
			t.Setenv("AXCTL_SOCKET", path)
			listener, err := net.Listen("unix", path)
			if err != nil {
				t.Fatal(err)
			}
			defer listener.Close()
			type request struct {
				ID     int            `json:"id"`
				Method string         `json:"method"`
				Params map[string]any `json:"params"`
			}
			var received request
			done := make(chan error, 1)
			go func() {
				conn, err := listener.Accept()
				if err != nil {
					done <- err
					return
				}
				defer conn.Close()
				if err := conn.SetDeadline(time.Now().Add(5 * time.Second)); err != nil {
					done <- err
					return
				}
				if err := json.NewDecoder(conn).Decode(&received); err != nil {
					done <- err
					return
				}
				done <- json.NewEncoder(conn).Encode(map[string]any{"id": received.ID, "result": tc.result})
			}()
			var stdout, stderr bytes.Buffer
			if code := runScreenshotCLI(tc.args, &stdout, &stderr); code != 0 {
				t.Fatalf("exit %d: %s", code, &stderr)
			}
			if err := <-done; err != nil {
				t.Fatal(err)
			}
			want := request{ID: 1, Method: "Screenshot.Capture", Params: tc.params}
			if !reflect.DeepEqual(received, want) {
				t.Fatalf("request = %#v; want %#v", received, want)
			}
			if !bytes.Equal(stdout.Bytes(), tc.want) || stderr.Len() != 0 {
				t.Fatalf("stdout = %q, stderr = %q; want stdout %q and no stderr", &stdout, &stderr, tc.want)
			}
		})
	}
}

func TestScreenshotCLIRecordParse(t *testing.T) {
	for _, tc := range []struct {
		name string
		args []string
		want map[string]any
	}{
		{"default fps", []string{"record"}, map[string]any{"mode": "monitor", "fps": 30, "encoder": "auto", "codec": "h264"}},
		{"fps space form", []string{"record", "--fps", "15"}, map[string]any{"mode": "monitor", "fps": 15, "encoder": "auto", "codec": "h264"}},
		{"fps equals form", []string{"record", "--fps=15"}, map[string]any{"mode": "monitor", "fps": 15, "encoder": "auto", "codec": "h264"}},
		{"monitor output cursor", []string{"record", "--monitor", "DP-1", "--output", "/tmp/clip.webm", "--fps=15", "--cursor"},
			map[string]any{"mode": "monitor", "monitor": "DP-1", "output": "/tmp/clip.webm", "fps": 15, "overlayCursor": true, "encoder": "auto", "codec": "h264"}},
		{"window", []string{"record", "--window", "0x123"},
			map[string]any{"mode": "window", "windowId": "0x123", "fps": 30, "encoder": "auto", "codec": "h264"}},
		{"region", []string{"record", "--region", "0,0,800,600"},
			map[string]any{"mode": "region", "region": map[string]any{"x": 0, "y": 0, "width": 800, "height": 600}, "fps": 30, "encoder": "auto", "codec": "h264"}},
		{"all", []string{"record", "--all"}, map[string]any{"mode": "all", "fps": 30, "encoder": "auto", "codec": "h264"}},
		{"encoder gpu codec av1 space form", []string{"record", "--encoder", "gpu", "--codec", "av1"},
			map[string]any{"mode": "monitor", "fps": 30, "encoder": "gpu", "codec": "av1"}},
		{"encoder cpu codec hevc equals form", []string{"record", "--encoder=cpu", "--codec=hevc"},
			map[string]any{"mode": "monitor", "fps": 30, "encoder": "cpu", "codec": "hevc"}},
		{"encoder auto codec vp9 with fps", []string{"record", "--fps", "24", "--encoder=auto", "--codec=vp9", "--output", "/tmp/clip.webm"},
			map[string]any{"mode": "monitor", "output": "/tmp/clip.webm", "fps": 24, "encoder": "auto", "codec": "vp9"}},
		{"source portal", []string{"record", "--window", "--source", "portal"},
			map[string]any{"mode": "window", "fps": 30, "encoder": "auto", "codec": "h264", "source": "portal"}},
		{"source native equals form", []string{"record", "--source=native"},
			map[string]any{"mode": "monitor", "fps": 30, "encoder": "auto", "codec": "h264", "source": "native"}},
		{"bitrate space form", []string{"record", "--bitrate", "12M"},
			map[string]any{"mode": "monitor", "fps": 30, "encoder": "auto", "codec": "h264", "bitrate": "12M"}},
		{"bitrate equals form", []string{"record", "--bitrate=800k"},
			map[string]any{"mode": "monitor", "fps": 30, "encoder": "auto", "codec": "h264", "bitrate": "800K"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := parseScreenshotArgs(tc.args)
			if err != nil {
				t.Fatalf("parseScreenshotArgs(%v): %v", tc.args, err)
			}
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("parseScreenshotArgs(%v) = %#v; want %#v", tc.args, got, tc.want)
			}
		})
	}
}

func TestScreenshotCLIStreamStartParse(t *testing.T) {
	for _, tc := range []struct {
		name string
		args []string
		want map[string]any
	}{
		{"default interval", []string{"stream-start"}, map[string]any{"mode": "monitor", "intervalMs": 100}},
		{"interval space form", []string{"stream-start", "--interval-ms", "50"}, map[string]any{"mode": "monitor", "intervalMs": 50}},
		{"interval equals form", []string{"stream-start", "--interval-ms=50"}, map[string]any{"mode": "monitor", "intervalMs": 50}},
		{"monitor cursor", []string{"stream-start", "--monitor=DP-1", "--cursor"},
			map[string]any{"mode": "monitor", "monitor": "DP-1", "intervalMs": 100, "overlayCursor": true}},
		{"source portal window", []string{"stream-start", "--window", "--source=portal"},
			map[string]any{"mode": "window", "intervalMs": 100, "source": "portal"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := parseScreenshotArgs(tc.args)
			if err != nil {
				t.Fatalf("parseScreenshotArgs(%v): %v", tc.args, err)
			}
			if !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("parseScreenshotArgs(%v) = %#v; want %#v", tc.args, got, tc.want)
			}
		})
	}
}

func TestScreenshotCLISourceErrors(t *testing.T) {
	for _, args := range [][]string{
		{"record", "--source", "bogus"},
		{"record", "--source=portal", "--source", "native"},
		{"record", "--source"},
		{"capture", "--source", "portal"},
		{"stream-start", "--source="},
	} {
		if _, err := parseScreenshotArgs(args); err == nil {
			t.Errorf("parseScreenshotArgs(%v) should fail", args)
		}
	}
}

func TestScreenshotCLIStreamStopParse(t *testing.T) {
	for _, tc := range []struct {
		name string
		args []string
	}{
		{"positional", []string{"stream-stop", "stream-3"}},
		{"session space form", []string{"stream-stop", "--session", "stream-3"}},
		{"session equals form", []string{"stream-stop", "--session=stream-3"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got, err := parseScreenshotArgs(tc.args)
			if err != nil {
				t.Fatalf("parseScreenshotArgs(%v): %v", tc.args, err)
			}
			want := map[string]any{"sessionId": "stream-3"}
			if !reflect.DeepEqual(got, want) {
				t.Fatalf("parseScreenshotArgs(%v) = %#v; want %#v", tc.args, got, want)
			}
		})
	}
}
