package screenshot

import (
	"bytes"
	"image/png"
	"os"
	"testing"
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
