package server

import (
	"encoding/json"
	"strings"
	"testing"

	"axctl/pkg/ipc"
	"axctl/pkg/screenshot"
)

type screenshotMonitorManager struct {
	monitors []ipc.Monitor
}

func (f screenshotMonitorManager) ListMonitors() ([]ipc.Monitor, error) { return f.monitors, nil }
func (f screenshotMonitorManager) FocusMonitor(string) error            { return nil }
func (f screenshotMonitorManager) MoveToMonitor(string, string) error   { return nil }
func (f screenshotMonitorManager) SetDpms(string, bool) error           { return nil }

type screenshotWindowManager struct {
	ipc.WindowManager
	windows []ipc.Window
	active  string
}

func (f screenshotWindowManager) ListWindows() ([]ipc.Window, error) { return f.windows, nil }
func (f *screenshotWindowManager) ActiveWindow() (string, error)     { return f.active, nil }

func TestScreenshotUnknownModeErrors(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("Capture", json.RawMessage(`{"mode":"bogus"}`))
	if err == nil || !strings.Contains(err.Error(), "unknown screenshot mode") {
		t.Fatalf("handleScreenshot unknown mode error = %v, want unknown screenshot mode", err)
	}
	if _, err := srv.handleScreenshot("Bogus", json.RawMessage(`{}`)); err == nil {
		t.Fatal("handleScreenshot unknown action should error")
	}
}

func TestScreenshotWindowModeWithZeroBundleErrorsHonestly(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("Capture", json.RawMessage(`{"mode":"window"}`))
	if err == nil || err.Error() != "no supported compositor is available" {
		t.Fatalf("window mode with zero bundle error = %v, want no supported compositor is available", err)
	}
	_, err = srv.handleScreenshot("Capture", json.RawMessage(`{"mode":"monitor"}`))
	if err == nil || err.Error() != "no supported compositor is available" {
		t.Fatalf("focused monitor with zero bundle error = %v, want no supported compositor is available", err)
	}
}

func TestScreenshotCaptureRouteDispatchHandled(t *testing.T) {
	if methodRequiresCompositor("Screenshot.Capture") {
		t.Fatal("Screenshot.Capture must not require a compositor in the dispatch guard")
	}
	srv := &Server{screenshot: screenshot.NewService()}
	_, err, handled, _ := srv.dispatchRequest(Request{
		Method: "Screenshot.Capture",
		Params: json.RawMessage(`{"mode":"bogus"}`),
	})
	if !handled {
		t.Fatal("Screenshot.Capture route should be handled")
	}
	if err == nil || !strings.Contains(err.Error(), "unknown screenshot mode") {
		t.Fatalf("Screenshot.Capture dispatch error = %v, want unknown screenshot mode", err)
	}
	if status := srv.serviceStatus(); status["screenshot"] != true {
		t.Fatalf("serviceStatus screenshot = %v, want true", status["screenshot"])
	}
}

func TestScreenshotRegionValidationWithoutWayland(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	if _, err := srv.handleScreenshot("Capture", json.RawMessage(`{"mode":"region"}`)); err == nil {
		t.Fatal("region mode without region should error")
	}
	if _, err := srv.handleScreenshot("Capture", json.RawMessage(`{"mode":"region","region":{"x":0,"y":0,"width":0,"height":10}}`)); err == nil {
		t.Fatal("region mode with zero width should error")
	}
}

func TestScreenshotMonitorResolution(t *testing.T) {
	zero := &Server{screenshot: screenshot.NewService()}
	got, err := zero.resolveScreenshotMonitor("DP-1")
	if err != nil || got != "DP-1" {
		t.Fatalf("zero bundle literal selector = %q, %v; want DP-1", got, err)
	}

	srv := &Server{
		screenshot: screenshot.NewService(),
		bundle: ipc.Bundle{Monitors: screenshotMonitorManager{monitors: []ipc.Monitor{
			{ID: "1", Name: "DP-1"},
			{ID: "2", Name: "HDMI-A-1", IsFocused: true},
		}}},
	}
	for selector, want := range map[string]string{
		"":         "HDMI-A-1",
		"focused":  "HDMI-A-1",
		"1":        "DP-1",
		"DP-1":     "DP-1",
		"HDMI-A-1": "HDMI-A-1",
		"DP-9":     "DP-9",
	} {
		got, err := srv.resolveScreenshotMonitor(selector)
		if err != nil || got != want {
			t.Errorf("resolveScreenshotMonitor(%q) = %q, %v; want %q", selector, got, err, want)
		}
	}
}

func TestScreenshotWindowHidden(t *testing.T) {
	cases := []struct {
		name   string
		window ipc.Window
		active string
		want   bool
	}{
		{"other workspace", ipc.Window{WorkspaceID: "2"}, "1", true},
		{"active workspace", ipc.Window{WorkspaceID: "1"}, "1", false},
		{"unknown active workspace", ipc.Window{WorkspaceID: "2"}, "", false},
		{"unknown window workspace", ipc.Window{}, "1", false},
		{"hidden flag", ipc.Window{WorkspaceID: "1", IsHidden: true}, "1", true},
	}
	for _, c := range cases {
		if got := screenshotWindowHidden(c.window, c.active); got != c.want {
			t.Errorf("%s: hidden = %v, want %v", c.name, got, c.want)
		}
	}
}

func TestScreenshotWindowResolution(t *testing.T) {
	wm := &screenshotWindowManager{
		active: "w1",
		windows: []ipc.Window{
			{ID: "w1", X: 10, Y: 20, Width: 800, Height: 600, MonitorID: "DP-1", Title: "Term", AppID: "org.term"},
			{ID: "w2", X: 0, Y: 0, Width: 0, Height: 0},
		},
	}
	srv := &Server{screenshot: screenshot.NewService(), bundle: ipc.Bundle{Windows: wm}}
	id, monitorID, title, appID, rect, hidden, err := srv.resolveScreenshotWindow("")
	if err != nil {
		t.Fatalf("resolveScreenshotWindow(active): %v", err)
	}
	if id != "w1" || monitorID != "DP-1" || title != "Term" || appID != "org.term" || hidden || rect != (screenshot.Rect{X: 10, Y: 20, Width: 800, Height: 600}) {
		t.Fatalf("resolveScreenshotWindow(active) = %q, %q, %q, %q, %+v hidden=%v", id, monitorID, title, appID, rect, hidden)
	}
	if _, _, _, _, _, _, err := srv.resolveScreenshotWindow("w2"); err == nil || !strings.Contains(err.Error(), "window w2 has no geometry") {
		t.Fatalf("resolveScreenshotWindow(w2) error = %v, want has no geometry", err)
	}
	if _, _, _, _, _, _, err := srv.resolveScreenshotWindow("missing"); err == nil || !strings.Contains(err.Error(), "not found") {
		t.Fatalf("resolveScreenshotWindow(missing) error = %v, want not found", err)
	}
}
