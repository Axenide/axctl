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
	for _, tc := range []struct {
		codec, encoder string
		want           []string
	}{
		{"h264", "libx264", []string{"-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast"}},
		{"h264", "h264_nvenc", []string{"-c:v", "h264_nvenc", "-pix_fmt", "yuv420p", "-preset", "p4"}},
		{"hevc", "hevc_nvenc", []string{"-c:v", "hevc_nvenc", "-pix_fmt", "yuv420p", "-preset", "p4"}},
		{"av1", "av1_nvenc", []string{"-c:v", "av1_nvenc", "-pix_fmt", "yuv420p", "-preset", "p4"}},
		{"hevc", "libx265", []string{"-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-tag:v", "hvc1"}},
		{"av1", "libsvtav1", []string{"-c:v", "libsvtav1", "-pix_fmt", "yuv420p", "-crf", "32"}},
		{"av1", "libaom-av1", []string{"-c:v", "libaom-av1", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}},
		{"vp9", "libvpx-vp9", []string{"-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}},
		{"h264", "h264_vaapi", []string{"-c:v", "h264_vaapi"}},
		{"hevc", "hevc_vaapi", []string{"-c:v", "hevc_vaapi"}},
		{"av1", "av1_vaapi", []string{"-c:v", "av1_vaapi"}},
		{"vp9", "vp9_vaapi", []string{"-c:v", "vp9_vaapi"}},
		{"h264", "some_encoder", []string{"-c:v", "some_encoder", "-pix_fmt", "yuv420p"}},
	} {
		if got := recordCodecArgs(tc.codec, tc.encoder); !reflect.DeepEqual(got, tc.want) {
			t.Errorf("recordCodecArgs(%q, %q) = %v; want %v", tc.codec, tc.encoder, got, tc.want)
		}
	}
}

func TestScreenshotParseFFmpegEncoders(t *testing.T) {
	output := "Encoders:\n" +
		" V..... = Video\n" +
		" A..... = Audio\n" +
		" ------\n" +
		" V....D h264_nvenc   NVIDIA NVENC H.264 encoder (codec h264)\n" +
		" V..... libx264       libx264 H.264 / AVC / MPEG-4 AVC (codec h264)\n" +
		" V....D av1_vaapi      AV1 (VAAPI) (codec av1)\n" +
		" A..... aac            AAC (codec aac)\n"
	got := parseFFmpegEncoders(output)
	want := map[string]bool{"h264_nvenc": true, "libx264": true, "av1_vaapi": true, "aac": true}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("parseFFmpegEncoders = %v; want %v", got, want)
	}
}

func TestScreenshotSelectVideoEncoder(t *testing.T) {
	for _, tc := range []struct {
		name      string
		codec     string
		pref      string
		available map[string]bool
		want      string
		gpu       bool
		wantErr   string
	}{
		{"auto picks nvenc", "h264", "auto", map[string]bool{"h264_nvenc": true, "libx264": true}, "h264_nvenc", true, ""},
		{"auto falls back to vaapi", "h264", "auto", map[string]bool{"h264_vaapi": true, "libx264": true}, "h264_vaapi", true, ""},
		{"auto falls back to cpu", "h264", "auto", map[string]bool{"libx264": true}, "libx264", false, ""},
		{"gpu picks vaapi", "hevc", "gpu", map[string]bool{"hevc_vaapi": true, "libx265": true}, "hevc_vaapi", true, ""},
		{"gpu vp9 picks vaapi", "vp9", "gpu", map[string]bool{"vp9_vaapi": true, "libvpx-vp9": true}, "vp9_vaapi", true, ""},
		{"gpu errors when absent", "h264", "gpu", map[string]bool{"libx264": true}, "", false, "no GPU encoder available for h264 in ffmpeg (nvenc/vaapi not found)"},
		{"cpu picks libx264", "h264", "cpu", map[string]bool{"h264_nvenc": true, "libx264": true}, "libx264", false, ""},
		{"cpu av1 picks libsvtav1 over libaom", "av1", "cpu", map[string]bool{"libsvtav1": true, "libaom-av1": true}, "libsvtav1", false, ""},
		{"cpu av1 falls back to libaom", "av1", "cpu", map[string]bool{"libaom-av1": true}, "libaom-av1", false, ""},
		{"cpu hevc picks libx265", "hevc", "cpu", map[string]bool{"libx265": true}, "libx265", false, ""},
		{"cpu vp9 picks libvpx-vp9", "vp9", "cpu", map[string]bool{"libvpx-vp9": true}, "libvpx-vp9", false, ""},
		{"cpu errors when absent", "h264", "cpu", map[string]bool{"h264_nvenc": true}, "", false, "no CPU encoder available for h264 in ffmpeg"},
		{"auto errors when absent", "av1", "auto", map[string]bool{}, "", false, "no encoder available for av1 in ffmpeg"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			name, gpu, err := selectVideoEncoder(tc.codec, tc.pref, tc.available)
			if tc.wantErr != "" {
				if err == nil || err.Error() != tc.wantErr {
					t.Fatalf("selectVideoEncoder error = %v; want %q", err, tc.wantErr)
				}
				return
			}
			if err != nil {
				t.Fatalf("selectVideoEncoder: %v", err)
			}
			if name != tc.want || gpu != tc.gpu {
				t.Fatalf("selectVideoEncoder = %q, gpu=%v; want %q, gpu=%v", name, gpu, tc.want, tc.gpu)
			}
		})
	}
}

func TestScreenshotChooseVideoEncoderProbes(t *testing.T) {
	avail := map[string]bool{"h264_nvenc": true, "h264_vaapi": true, "libx264": true}
	broken := map[string]bool{"h264_nvenc": true}
	probe := func(name string) bool { return !broken[name] }

	name, gpu, err := chooseVideoEncoder("h264", "auto", avail, probe)
	if err != nil || name != "h264_vaapi" || !gpu {
		t.Fatalf("auto with broken nvenc = %q gpu=%v err=%v; want h264_vaapi", name, gpu, err)
	}
	broken["h264_vaapi"] = true
	name, gpu, err = chooseVideoEncoder("h264", "auto", avail, probe)
	if err != nil || name != "libx264" || gpu {
		t.Fatalf("auto with broken gpu = %q gpu=%v err=%v; want libx264", name, gpu, err)
	}
	if _, _, err := chooseVideoEncoder("h264", "gpu", avail, probe); err == nil || !strings.Contains(err.Error(), "no GPU encoder available") {
		t.Fatalf("gpu with all broken err = %v", err)
	}
}

func TestScreenshotRecordStartValidationBeforeCapture(t *testing.T) {
	srv := &Server{screenshot: screenshot.NewService()}
	for _, tc := range []struct {
		name    string
		params  string
		wantSub string
	}{
		{"hevc in webm", `{"mode":"monitor","monitor":"DP-1","output":"/tmp/clip.webm","codec":"hevc"}`, "hevc"},
		{"vp9 in mp4", `{"mode":"monitor","monitor":"DP-1","output":"/tmp/clip.mp4","codec":"vp9"}`, "codec vp9 requires webm or mkv output"},
		{"bogus codec", `{"mode":"monitor","monitor":"DP-1","output":"/tmp/clip.mp4","codec":"bogus"}`, `unsupported recording codec "bogus"`},
		{"bogus encoder", `{"mode":"monitor","monitor":"DP-1","output":"/tmp/clip.mp4","encoder":"bogus"}`, `unsupported recording encoder "bogus"`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			_, err := srv.handleScreenshot("RecordStart", json.RawMessage(tc.params))
			if err == nil || !strings.Contains(err.Error(), tc.wantSub) {
				t.Fatalf("RecordStart error = %v; want containing %q", err, tc.wantSub)
			}
		})
	}
}

func TestScreenshotRecordFFmpegArgs(t *testing.T) {
	for _, tc := range []struct {
		name          string
		width, height int
		fps           int
		path          string
		codec         string
		encoder       string
		want          []string
	}{
		{
			"mp4 libx264",
			1280, 720, 30, "/tmp/clip.mp4", "h264", "libx264",
			[]string{"-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1280x720", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=30", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "/tmp/clip.mp4"},
		},
		{
			"webm vp9",
			640, 480, 15, "/tmp/clip.webm", "vp9", "libvpx-vp9",
			[]string{"-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "640x480", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=15", "-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32", "/tmp/clip.webm"},
		},
		{
			"vaapi",
			1280, 720, 30, "/tmp/clip.mp4", "h264", "h264_vaapi",
			[]string{"-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-vaapi_device", "/dev/dri/renderD128", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1280x720", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=30,format=nv12,hwupload", "-c:v", "h264_vaapi", "/tmp/clip.mp4"},
		},
		{
			"nvenc",
			1920, 1080, 30, "/tmp/clip.mp4", "hevc", "hevc_nvenc",
			[]string{"-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "1920x1080", "-use_wallclock_as_timestamps", "1", "-i", "-", "-an", "-vf", "fps=30", "-c:v", "hevc_nvenc", "-pix_fmt", "yuv420p", "-preset", "p4", "/tmp/clip.mp4"},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := recordFFmpegArgs(tc.width, tc.height, tc.fps, tc.path, tc.codec, tc.encoder); !reflect.DeepEqual(got, tc.want) {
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
