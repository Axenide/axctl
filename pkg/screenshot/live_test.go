package screenshot

import (
	"bytes"
	"errors"
	"image/png"
	"os"
	"testing"
	"time"

	"axctl/pkg/ipc"
)

func TestScreenshotLive(t *testing.T) {
	if os.Getenv("AXCTL_SCREENSHOT_LIVE") == "" {
		t.Skip("set AXCTL_SCREENSHOT_LIVE=1 to run against the live compositor")
	}
	svc := NewService()
	res, err := svc.Capture(Request{Mode: ModeAll})
	if err != nil {
		t.Fatalf("capture all: %v", err)
	}
	if res.Width <= 0 || res.Height <= 0 || len(res.Outputs) == 0 {
		t.Fatalf("empty result: %+v", res)
	}
	img, err := png.Decode(bytes.NewReader(res.PNG))
	if err != nil {
		t.Fatalf("decode png: %v", err)
	}
	b := img.Bounds()
	if b.Dx() != res.Width || b.Dy() != res.Height {
		t.Fatalf("png size %v != result %dx%d", b, res.Width, res.Height)
	}
	t.Logf("outputs=%v size=%dx%d png=%d bytes", res.Outputs, res.Width, res.Height, len(res.PNG))
}

func TestScreenshotLiveWindowSurface(t *testing.T) {
	if os.Getenv("AXCTL_SCREENSHOT_LIVE") == "" {
		t.Skip("set AXCTL_SCREENSHOT_LIVE=1 to run against the live compositor")
	}
	conn, err := connectSurface()
	if err != nil {
		t.Fatalf("connect surface: %v", err)
	}
	if len(conn.handles) == 0 {
		conn.close()
		t.Skip("compositor advertises no toplevels")
	}
	target := conn.handles[0]
	conn.close()

	res, err := NewService().Capture(Request{
		Mode:        ModeWindow,
		WindowID:    target.identifier,
		WindowAppID: target.appID,
		WindowTitle: target.title,
		Region:      Rect{X: 0, Y: 0, Width: 320, Height: 200},
	})
	if err != nil {
		t.Fatalf("window capture: %v", err)
	}
	img, err := png.Decode(bytes.NewReader(res.PNG))
	if err != nil {
		t.Fatalf("decode png: %v", err)
	}
	if img.Bounds().Dx() != res.Width || img.Bounds().Dy() != res.Height {
		t.Fatalf("png size %v != result %dx%d", img.Bounds(), res.Width, res.Height)
	}
	t.Logf("window %q (%s) source=%s size=%dx%d", target.title, target.appID, res.WindowSource, res.Width, res.Height)
}

func TestScreenshotLiveExportWindow(t *testing.T) {
	if os.Getenv("AXCTL_SCREENSHOT_LIVE") == "" {
		t.Skip("set AXCTL_SCREENSHOT_LIVE=1 to run against the live compositor")
	}
	conn, err := connectExport()
	if errors.Is(err, ipc.ErrNotSupported) {
		t.Skipf("export manager not advertised: %v", err)
	}
	if err != nil {
		t.Fatal(err)
	}
	if len(conn.handles) == 0 {
		conn.close()
		t.Skip("compositor advertises no toplevels")
	}
	target := conn.handles[0]
	conn.close()

	img, err := captureWindowExport(target.appID, target.title, false)
	if err != nil {
		t.Fatalf("export capture: %v", err)
	}
	if img.Bounds().Dx() <= 0 || img.Bounds().Dy() <= 0 {
		t.Fatalf("empty image %v", img.Bounds())
	}
	t.Logf("export window %q (%s) size=%dx%d", target.title, target.appID, img.Bounds().Dx(), img.Bounds().Dy())
}

func TestScreenshotLiveSessionRegion(t *testing.T) {
	if os.Getenv("AXCTL_SCREENSHOT_LIVE") == "" {
		t.Skip("set AXCTL_SCREENSHOT_LIVE=1 to run against the live compositor")
	}
	frames := make(chan Frame, 4)
	sess, err := NewService().StartSession(Request{
		Mode:   ModeRegion,
		Region: Rect{X: 0, Y: 0, Width: 320, Height: 200},
	}, func(f Frame) { frames <- f }, func(error) {})
	if err != nil {
		t.Fatal(err)
	}
	select {
	case f := <-frames:
		if f.Image.Bounds().Dx() != 320 || f.Image.Bounds().Dy() != 200 {
			t.Fatalf("frame size = %v", f.Image.Bounds())
		}
		t.Logf("frame source=%s time=%v", f.Source, f.Time)
	case <-time.After(10 * time.Second):
		t.Fatal("no frame within 10s")
	}
	if err := sess.Stop(); err != nil {
		t.Fatalf("stop: %v", err)
	}
}
