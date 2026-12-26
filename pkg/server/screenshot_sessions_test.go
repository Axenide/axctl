package server

import (
	"bytes"
	"encoding/json"
	"image"
	"image/color"
	"image/jpeg"
	"reflect"
	"strings"
	"testing"

	"axctl/pkg/screenshot"
)

func TestScreenshotRecordStopUnknownSession(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("RecordStop", json.RawMessage(`{"sessionId":"record-999"}`))
	if err == nil || !strings.Contains(err.Error(), "not found") {
		t.Fatalf("RecordStop unknown session error = %v, want not found", err)
	}
}

func TestScreenshotStreamStopUnknownSession(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("StreamStop", json.RawMessage(`{"sessionId":"stream-999"}`))
	if err == nil || !strings.Contains(err.Error(), "not found") {
		t.Fatalf("StreamStop unknown session error = %v, want not found", err)
	}
	_, err = srv.handleScreenshot("StreamStop", json.RawMessage(`{"sessionId":"record-1"}`))
	if err == nil || !strings.Contains(err.Error(), "not found") {
		t.Fatalf("StreamStop wrong-kind session error = %v, want not found", err)
	}
}

func TestScreenshotStreamStartBogusMode(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("StreamStart", json.RawMessage(`{"mode":"bogus"}`))
	if err == nil || !strings.Contains(err.Error(), "unknown screenshot mode") {
		t.Fatalf("StreamStart bogus mode error = %v, want unknown screenshot mode", err)
	}
}

func TestScreenshotRecordStartUnsupportedFormat(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	_, err := srv.handleScreenshot("RecordStart", json.RawMessage(`{"mode":"monitor","monitor":"DP-1","output":"/tmp/clip.avi"}`))
	if err == nil || !strings.Contains(err.Error(), "unsupported recording format") || !strings.Contains(err.Error(), ".avi") {
		t.Fatalf("RecordStart .avi error = %v, want unsupported recording format mentioning .avi", err)
	}
}

func TestScreenshotRecordCodecArgs(t *testing.T) {
	h264 := []string{"-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast"}
	vp9 := []string{"-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}
	for _, tc := range []struct {
		ext  string
		want []string
	}{
		{".mp4", h264},
		{"mp4", h264},
		{".mov", h264},
		{".mkv", h264},
		{".webm", vp9},
		{"webm", vp9},
	} {
		if got := recordCodecArgs(tc.ext); !reflect.DeepEqual(got, tc.want) {
			t.Errorf("recordCodecArgs(%q) = %v; want %v", tc.ext, got, tc.want)
		}
	}
}

func TestScreenshotRecordFFmpegArgs(t *testing.T) {
	for _, tc := range []struct {
		name          string
		width, height int
		fps           int
		path, ext     string
		want          []string
	}{
		{
			"mp4",
			1280, 720, 30, "/tmp/clip.mp4", ".mp4",
			[]string{"-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1280x720", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=30", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "/tmp/clip.mp4"},
		},
		{
			"webm",
			640, 480, 15, "/tmp/clip.webm", ".webm",
			[]string{"-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "640x480", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=15", "-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32", "/tmp/clip.webm"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := recordFFmpegArgs(tc.width, tc.height, tc.fps, tc.path, tc.ext); !reflect.DeepEqual(got, tc.want) {
				t.Fatalf("recordFFmpegArgs = %v; want %v", got, tc.want)
			}
		})
	}
}

func TestScreenshotThumbnailJPEG(t *testing.T) {
	img := image.NewRGBA(image.Rect(0, 0, 8, 4))
	for y := 0; y < 4; y++ {
		for x := 0; x < 8; x++ {
			img.SetRGBA(x, y, color.RGBA{R: uint8(x * 30), G: uint8(y * 60), B: 128, A: 255})
		}
	}
	data, w, h, err := thumbnailJPEG(img, 4)
	if err != nil {
		t.Fatalf("thumbnailJPEG: %v", err)
	}
	if w != 4 || h != 2 {
		t.Fatalf("thumbnailJPEG dims = %dx%d; want 4x2", w, h)
	}
	decoded, err := jpeg.Decode(bytes.NewReader(data))
	if err != nil {
		t.Fatalf("jpeg decode thumbnail: %v", err)
	}
	if decoded.Bounds().Dx() != 4 || decoded.Bounds().Dy() != 2 {
		t.Fatalf("decoded thumbnail dims = %v; want 4x2", decoded.Bounds())
	}

	small := image.NewRGBA(image.Rect(0, 0, 2, 2))
	data, w, h, err = thumbnailJPEG(small, 480)
	if err != nil {
		t.Fatalf("thumbnailJPEG small: %v", err)
	}
	if w != 2 || h != 2 || len(data) == 0 {
		t.Fatalf("thumbnailJPEG small = %dx%d, %d bytes; want 2x2 with data", w, h, len(data))
	}
}
