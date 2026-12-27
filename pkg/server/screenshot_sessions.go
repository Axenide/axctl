package server

import (
	"bytes"
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"axctl/pkg/screenshot"
)

type sessionStopper interface {
	Stop() error
}

type activeScreenshotSession struct {
	id       string
	kind     string
	windowID string
	monitor  string
	source   string

	mu           sync.Mutex
	session      sessionStopper
	sessionReady chan struct{}
	readyOnce    sync.Once
	failErr      error

	cmd        *exec.Cmd
	stdin      io.WriteCloser
	stderr     *bytes.Buffer
	frameCh    chan []byte
	writerDone chan struct{}
	path       string
	format     string
	codec      string
	encoder    string
	bitrate    string
	width      int
	height     int
	fps        int
	frames     atomic.Int64

	finalizeOnce sync.Once
	finalizeErr  error
	ended        chan struct{}

	stopOnce sync.Once
	stopErr  error
}

func (s *Server) registerScreenshotSession(entry *activeScreenshotSession) string {
	s.screenshotMu.Lock()
	defer s.screenshotMu.Unlock()
	if s.screenshotSessions == nil {
		s.screenshotSessions = make(map[string]*activeScreenshotSession)
	}
	s.screenshotCounter++
	entry.id = fmt.Sprintf("%s-%d", entry.kind, s.screenshotCounter)
	s.screenshotSessions[entry.id] = entry
	return entry.id
}

func (s *Server) lookupScreenshotSession(id, kind string) (*activeScreenshotSession, bool) {
	s.screenshotMu.Lock()
	defer s.screenshotMu.Unlock()
	entry, ok := s.screenshotSessions[id]
	if !ok || entry.kind != kind {
		return nil, false
	}
	return entry, true
}

func (s *Server) removeScreenshotSession(id string) {
	s.screenshotMu.Lock()
	defer s.screenshotMu.Unlock()
	delete(s.screenshotSessions, id)
}

func (a *activeScreenshotSession) markSessionReady() {
	a.readyOnce.Do(func() {
		if a.sessionReady != nil {
			close(a.sessionReady)
		}
	})
}

func (a *activeScreenshotSession) setSession(sess sessionStopper) {
	a.mu.Lock()
	a.session = sess
	a.mu.Unlock()
	a.markSessionReady()
}

func (a *activeScreenshotSession) stopSession() error {
	a.stopOnce.Do(func() {
		a.mu.Lock()
		sess := a.session
		a.mu.Unlock()
		if sess == nil && a.sessionReady != nil {
			<-a.sessionReady
			a.mu.Lock()
			sess = a.session
			a.mu.Unlock()
		}
		if sess != nil {
			a.stopErr = sess.Stop()
		}
	})
	return a.stopErr
}

func (a *activeScreenshotSession) recordFailure(err error) {
	if err == nil {
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.failErr == nil {
		a.failErr = err
	}
}

func (a *activeScreenshotSession) failure() error {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.failErr
}

func (a *activeScreenshotSession) stopAfterFailure() {
	stopErr := a.stopSession()
	cause := a.failure()
	if cause == nil {
		cause = stopErr
	}
	a.finalizeRecording(cause)
}

func (a *activeScreenshotSession) recordWriterLoop() {
	defer close(a.writerDone)
	for frame := range a.frameCh {
		if _, err := a.stdin.Write(frame); err != nil {
			a.recordFailure(fmt.Errorf("write recording frame: %w", err))
			go a.stopAfterFailure()
			return
		}
		a.frames.Add(1)
	}
}

func (a *activeScreenshotSession) finalizeRecording(causeErr error) {
	a.finalizeOnce.Do(func() {
		defer close(a.ended)
		if causeErr == nil {
			causeErr = a.failure()
		}
		if a.frameCh != nil {
			close(a.frameCh)
		}
		if a.writerDone != nil {
			select {
			case <-a.writerDone:
			case <-time.After(5 * time.Second):
			}
		}
		if a.stdin != nil {
			_ = a.stdin.Close()
		}
		var waitErr error
		if a.cmd != nil {
			waitCh := make(chan error, 1)
			go func() { waitCh <- a.cmd.Wait() }()
			select {
			case waitErr = <-waitCh:
			case <-time.After(10 * time.Second):
				if a.cmd.Process != nil {
					_ = a.cmd.Process.Kill()
				}
				waitErr = <-waitCh
			}
		}
		stderrText := ""
		if a.stderr != nil {
			stderrText = strings.TrimSpace(a.stderr.String())
		}
		switch {
		case causeErr != nil && stderrText != "":
			a.finalizeErr = fmt.Errorf("%w: ffmpeg: %s", causeErr, stderrText)
		case causeErr != nil:
			a.finalizeErr = causeErr
		case waitErr != nil && stderrText != "":
			a.finalizeErr = fmt.Errorf("ffmpeg: %w: %s", waitErr, stderrText)
		case waitErr != nil:
			a.finalizeErr = fmt.Errorf("ffmpeg: %w", waitErr)
		}
	})
}

func normalizeScreenshotSource(v string) (string, error) {
	v = strings.ToLower(strings.TrimSpace(v))
	switch v {
	case "":
		return "native", nil
	case "native", "portal":
		return v, nil
	default:
		return "", fmt.Errorf("unsupported screenshot source %q (supported: native, portal)", v)
	}
}

func portalSourceTypes(mode screenshot.Mode) (uint32, error) {
	switch mode {
	case screenshot.ModeMonitor:
		return portalSourceMonitor, nil
	case screenshot.ModeWindow:
		return portalSourceWindow, nil
	default:
		return 0, errors.New("portal source supports only monitor and window modes")
	}
}

func vaapiRenderNodeIn(dir string) string {
	matches, _ := filepath.Glob(filepath.Join(dir, "renderD*"))
	sort.Strings(matches)
	if len(matches) > 0 {
		return matches[0]
	}
	return filepath.Join(dir, "renderD128")
}

func vaapiRenderNode() string {
	return vaapiRenderNodeIn("/dev/dri")
}

func normalizeBitrate(v string) (string, error) {
	v = strings.TrimSpace(v)
	if v == "" {
		return "", nil
	}
	i := 0
	for i < len(v) && v[i] >= '0' && v[i] <= '9' {
		i++
	}
	if i == 0 {
		return "", fmt.Errorf("invalid bitrate %q (expected e.g. 800k, 12M, or bits/s)", v)
	}
	if i == len(v) {
		return v, nil
	}
	if i == len(v)-1 {
		switch v[i] {
		case 'k', 'K':
			return v[:i] + "K", nil
		case 'm', 'M':
			return v[:i] + "M", nil
		case 'g', 'G':
			return v[:i] + "G", nil
		}
	}
	return "", fmt.Errorf("invalid bitrate %q (expected e.g. 800k, 12M, or bits/s)", v)
}

func probeVideoEncoder(name string) bool {
	var args []string
	if strings.HasSuffix(name, "_vaapi") {
		args = []string{"-hide_banner", "-loglevel", "error", "-vaapi_device", vaapiRenderNode(), "-f", "lavfi", "-i", "color=c=black:s=256x256:d=1", "-frames:v", "1", "-vf", "format=nv12,hwupload", "-c:v", name, "-f", "null", "-"}
	} else {
		args = []string{"-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x256:d=1", "-frames:v", "1", "-c:v", name, "-pix_fmt", "yuv420p", "-f", "null", "-"}
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	return exec.CommandContext(ctx, "ffmpeg", args...).Run() == nil
}

func parseFFmpegEncoders(output string) map[string]bool {
	encoders := make(map[string]bool)
	for _, line := range strings.Split(output, "\n") {
		fields := strings.Fields(line)
		if len(fields) < 2 || fields[1] == "=" {
			continue
		}
		encoders[fields[1]] = true
	}
	return encoders
}

func selectVideoEncoder(codec, pref string, available map[string]bool) (string, bool, error) {
	return chooseVideoEncoder(codec, pref, available, nil)
}

func chooseVideoEncoder(codec, pref string, available map[string]bool, probe func(string) bool) (string, bool, error) {
	codec = strings.ToLower(strings.TrimSpace(codec))
	if codec == "" {
		codec = "h264"
	}
	pref = strings.ToLower(strings.TrimSpace(pref))
	if pref == "" {
		pref = "auto"
	}
	gpuCandidates := map[string][]string{
		"h264": {"h264_nvenc", "h264_vaapi"},
		"hevc": {"hevc_nvenc", "hevc_vaapi"},
		"av1":  {"av1_nvenc", "av1_vaapi"},
		"vp9":  {"vp9_vaapi"},
	}
	cpuCandidates := map[string][]string{
		"h264": {"libx264"},
		"hevc": {"libx265"},
		"av1":  {"libsvtav1", "libaom-av1"},
		"vp9":  {"libvpx-vp9"},
	}
	pick := func(candidates []string) (string, bool) {
		for _, name := range candidates {
			if available[name] && (probe == nil || probe(name)) {
				return name, true
			}
		}
		return "", false
	}
	switch pref {
	case "gpu":
		if name, ok := pick(gpuCandidates[codec]); ok {
			return name, true, nil
		}
		return "", false, fmt.Errorf("no GPU encoder available for %s in ffmpeg (nvenc/vaapi not found)", codec)
	case "cpu":
		if name, ok := pick(cpuCandidates[codec]); ok {
			return name, false, nil
		}
		return "", false, fmt.Errorf("no CPU encoder available for %s in ffmpeg", codec)
	case "auto":
		if name, ok := pick(gpuCandidates[codec]); ok {
			return name, true, nil
		}
		if name, ok := pick(cpuCandidates[codec]); ok {
			return name, false, nil
		}
		return "", false, fmt.Errorf("no encoder available for %s in ffmpeg", codec)
	default:
		return "", false, fmt.Errorf("unsupported recording encoder %q (supported: auto, gpu, cpu)", pref)
	}
}

func recordCodecArgs(codec, encoderName, bitrate string, width, height, fps int) []string {
	switch encoderName {
	case "h264_nvenc", "hevc_nvenc", "av1_nvenc":
		if bitrate != "" {
			return []string{"-c:v", encoderName, "-pix_fmt", "yuv420p", "-preset", "p4", "-b:v", bitrate}
		}
		return []string{"-c:v", encoderName, "-pix_fmt", "yuv420p", "-preset", "p4", "-rc", "vbr", "-cq", "23"}
	case "libx264":
		args := []string{"-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast"}
		if bitrate != "" {
			args = append(args, "-b:v", bitrate)
		}
		return args
	case "libx265":
		args := []string{"-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-tag:v", "hvc1"}
		if bitrate != "" {
			args = append(args, "-b:v", bitrate)
		}
		return args
	case "libsvtav1":
		if bitrate != "" {
			return []string{"-c:v", "libsvtav1", "-pix_fmt", "yuv420p", "-b:v", bitrate}
		}
		return []string{"-c:v", "libsvtav1", "-pix_fmt", "yuv420p", "-crf", "32"}
	case "libaom-av1":
		if bitrate != "" {
			return []string{"-c:v", "libaom-av1", "-pix_fmt", "yuv420p", "-b:v", bitrate}
		}
		return []string{"-c:v", "libaom-av1", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}
	case "libvpx-vp9":
		if bitrate != "" {
			return []string{"-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", bitrate}
		}
		return []string{"-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}
	default:
		if strings.HasSuffix(encoderName, "_vaapi") {
			if bitrate != "" {
				return []string{"-c:v", encoderName, "-b:v", bitrate}
			}
			return []string{"-c:v", encoderName, "-b:v", strconv.Itoa(width * height * fps / 10)}
		}
		if strings.HasSuffix(encoderName, "_nvenc") {
			if bitrate != "" {
				return []string{"-c:v", encoderName, "-pix_fmt", "yuv420p", "-preset", "p4", "-b:v", bitrate}
			}
			return []string{"-c:v", encoderName, "-pix_fmt", "yuv420p", "-preset", "p4", "-rc", "vbr", "-cq", "23"}
		}
		args := []string{"-c:v", encoderName, "-pix_fmt", "yuv420p"}
		if bitrate != "" {
			args = append(args, "-b:v", bitrate)
		}
		return args
	}
}

func recordFFmpegArgs(width, height, fps int, path, codec, encoderName, bitrate string) []string {
	isVAAPI := strings.HasSuffix(encoderName, "_vaapi")
	args := []string{"-hide_banner", "-loglevel", "error", "-nostdin", "-y"}
	if isVAAPI {
		args = append(args, "-vaapi_device", vaapiRenderNode())
	}
	filter := fmt.Sprintf("fps=%d", fps)
	if isVAAPI {
		filter = fmt.Sprintf("fps=%d,format=nv12,hwupload", fps)
	}
	args = append(args,
		"-f", "rawvideo", "-pix_fmt", "rgba",
		"-s", fmt.Sprintf("%dx%d", width, height),
		"-use_wallclock_as_timestamps", "1",
		"-i", "-",
		"-an",
		"-vf", filter,
	)
	args = append(args, recordCodecArgs(codec, encoderName, bitrate, width, height, fps)...)
	args = append(args, path)
	return args
}

func thumbnailJPEG(img *image.RGBA, maxDim int) ([]byte, int, int, error) {
	if img == nil {
		return nil, 0, 0, errors.New("frame image is nil")
	}
	bounds := img.Bounds()
	w, h := bounds.Dx(), bounds.Dy()
	if w <= 0 || h <= 0 {
		return nil, 0, 0, fmt.Errorf("frame image has invalid size %dx%d", w, h)
	}
	thumbW, thumbH := w, h
	if maxDim > 0 && (w > maxDim || h > maxDim) {
		if w >= h {
			thumbW = maxDim
			thumbH = h * maxDim / w
		} else {
			thumbH = maxDim
			thumbW = w * maxDim / h
		}
		if thumbW < 1 {
			thumbW = 1
		}
		if thumbH < 1 {
			thumbH = 1
		}
	}
	var src image.Image = img
	if thumbW != w || thumbH != h {
		dst := image.NewRGBA(image.Rect(0, 0, thumbW, thumbH))
		for y := 0; y < thumbH; y++ {
			srcY := bounds.Min.Y + y*h/thumbH
			for x := 0; x < thumbW; x++ {
				srcX := bounds.Min.X + x*w/thumbW
				dst.SetRGBA(x, y, img.RGBAAt(srcX, srcY))
			}
		}
		src = dst
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, src, &jpeg.Options{Quality: 70}); err != nil {
		return nil, 0, 0, fmt.Errorf("encode jpeg thumbnail: %w", err)
	}
	return buf.Bytes(), thumbW, thumbH, nil
}

func (s *Server) handleScreenshotRecordStart(p screenshotParams) (any, error) {
	ext := ".mp4"
	if p.Output != "" {
		ext = strings.ToLower(filepath.Ext(p.Output))
	}
	switch ext {
	case ".mp4", ".mov", ".mkv", ".webm":
	default:
		return nil, fmt.Errorf("unsupported recording format %q (supported: .mp4, .mov, .mkv, .webm)", ext)
	}
	format := strings.TrimPrefix(ext, ".")

	codec := strings.ToLower(strings.TrimSpace(p.Codec))
	if codec == "" {
		codec = "h264"
	}
	switch codec {
	case "h264", "hevc", "av1", "vp9":
	default:
		return nil, fmt.Errorf("unsupported recording codec %q (supported: h264, hevc, av1, vp9)", codec)
	}
	encoderPref := strings.ToLower(strings.TrimSpace(p.Encoder))
	if encoderPref == "" {
		encoderPref = "auto"
	}
	switch encoderPref {
	case "auto", "gpu", "cpu":
	default:
		return nil, fmt.Errorf("unsupported recording encoder %q (supported: auto, gpu, cpu)", encoderPref)
	}
	bitrate, err := normalizeBitrate(p.Bitrate)
	if err != nil {
		return nil, err
	}
	if codec == "vp9" && format != "webm" && format != "mkv" {
		return nil, errors.New("codec vp9 requires webm or mkv output")
	}
	if codec == "hevc" && format == "webm" {
		return nil, errors.New("codec hevc is not supported in webm output")
	}

	fps := 30
	if p.FPS != nil {
		fps = *p.FPS
	}
	if fps < 1 || fps > 120 {
		return nil, fmt.Errorf("invalid fps %d (must be between 1 and 120)", fps)
	}

	source, err := normalizeScreenshotSource(p.Source)
	if err != nil {
		return nil, err
	}
	req, windowID, monitor, err := s.resolveScreenshotRequest(p)
	if err != nil {
		return nil, err
	}
	var portalTypes uint32
	if source == "portal" {
		if portalTypes, err = portalSourceTypes(req.Mode); err != nil {
			return nil, err
		}
	}
	req.MinInterval = time.Second / time.Duration(fps)

	ffmpegPath, err := exec.LookPath("ffmpeg")
	if err != nil {
		return nil, errors.New("ffmpeg not found in PATH")
	}

	encodersOut, err := exec.Command(ffmpegPath, "-hide_banner", "-encoders").Output()
	if err != nil {
		return nil, fmt.Errorf("ffmpeg encoders: %w", err)
	}
	encoderName, _, err := chooseVideoEncoder(codec, encoderPref, parseFFmpegEncoders(string(encodersOut)), probeVideoEncoder)
	if err != nil {
		return nil, err
	}

	var width, height int
	var pc *portalCapture
	if source == "portal" {
		pc, err = startPortalCapture(portalTypes)
		if err != nil {
			return nil, err
		}
		width, height = pc.width, pc.height
	} else {
		probeReq := req
		probeReq.MinInterval = 0
		probe, err := s.screenshot.Capture(probeReq)
		if err != nil {
			return nil, err
		}
		if probe == nil {
			return nil, errors.New("screenshot capture returned no result")
		}
		width, height = probe.Width, probe.Height
	}

	path, err := expandRecordOutputPath(p.Output, ext)
	if err != nil {
		if pc != nil {
			_ = pc.Stop()
		}
		return nil, err
	}

	entry := &activeScreenshotSession{
		kind:         "record",
		windowID:     windowID,
		monitor:      monitor,
		source:       source,
		path:         path,
		format:       format,
		codec:        codec,
		encoder:      encoderName,
		bitrate:      bitrate,
		width:        width,
		height:       height,
		fps:          fps,
		stderr:       &bytes.Buffer{},
		ended:        make(chan struct{}),
		sessionReady: make(chan struct{}),
	}
	id := s.registerScreenshotSession(entry)

	cmd := exec.Command(ffmpegPath, recordFFmpegArgs(width, height, fps, path, codec, encoderName, bitrate)...)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		if pc != nil {
			_ = pc.Stop()
		}
		return nil, fmt.Errorf("ffmpeg stdin pipe: %w", err)
	}
	cmd.Stderr = entry.stderr
	entry.cmd = cmd
	entry.stdin = stdin
	if err := cmd.Start(); err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		if pc != nil {
			_ = pc.Stop()
		}
		return nil, fmt.Errorf("start ffmpeg: %w", err)
	}
	entry.frameCh = make(chan []byte, 4)
	entry.writerDone = make(chan struct{})
	go entry.recordWriterLoop()
	onFrame := func(frame screenshot.Frame) {
		img := frame.Image
		if img == nil {
			entry.recordFailure(errors.New("recording frame has no image"))
			go entry.stopAfterFailure()
			return
		}
		bounds := img.Bounds()
		if bounds.Dx() != width || bounds.Dy() != height {
			entry.recordFailure(fmt.Errorf("recording frame size mismatch: got %dx%d, want %dx%d", bounds.Dx(), bounds.Dy(), width, height))
			go entry.stopAfterFailure()
			return
		}
		owned := make([]byte, 0, bounds.Dx()*bounds.Dy()*4)
		for y := bounds.Min.Y; y < bounds.Max.Y; y++ {
			start := img.PixOffset(bounds.Min.X, y)
			end := start + bounds.Dx()*4
			if start < 0 || end < start || end > len(img.Pix) {
				entry.recordFailure(fmt.Errorf("recording frame pixel data out of range"))
				go entry.stopAfterFailure()
				return
			}
			owned = append(owned, img.Pix[start:end]...)
		}
		select {
		case entry.frameCh <- owned:
		default:
			// Drop instead of wedging the capture loop behind ffmpeg.
		}
	}
	onError := func(err error) {
		entry.finalizeRecording(err)
	}

	var stopper sessionStopper
	if pc != nil {
		stopper, err = pc.startFrames(onFrame, onError, req.MinInterval)
	} else {
		var sess *screenshot.Session
		sess, err = s.screenshot.StartSession(req, onFrame, onError)
		stopper = sess
	}
	if err != nil {
		entry.markSessionReady()
		entry.finalizeRecording(err)
		s.removeScreenshotSession(id)
		if pc != nil {
			_ = pc.Stop()
		}
		return nil, err
	}
	entry.setSession(stopper)

	result := map[string]any{
		"sessionId": id,
		"path":      path,
		"width":     width,
		"height":    height,
		"fps":       fps,
		"format":    format,
		"codec":     codec,
		"encoder":   encoderName,
		"bitrate":   bitrate,
		"source":    source,
	}
	if pc != nil && pc.frameRate > 0 {
		result["frameRate"] = pc.frameRate
	}
	return result, nil
}

func expandRecordOutputPath(output, ext string) (string, error) {
	if output != "" {
		return expandScreenshotPath(output)
	}
	dir := os.Getenv("XDG_VIDEOS_DIR")
	if dir == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("recording output directory: %w", err)
		}
		dir = filepath.Join(home, "Videos")
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", fmt.Errorf("recording output directory: %w", err)
	}
	base := "axctl-record-" + time.Now().Format("20060102-150405")
	path := filepath.Join(dir, base+ext)
	for i := 1; ; i++ {
		if _, err := os.Stat(path); err == nil {
			path = filepath.Join(dir, fmt.Sprintf("%s-%d%s", base, i, ext))
			continue
		} else if !os.IsNotExist(err) {
			return "", fmt.Errorf("recording output path: %w", err)
		}
		break
	}
	return path, nil
}

func (s *Server) handleScreenshotRecordStop(p screenshotParams) (any, error) {
	entry, ok := s.lookupScreenshotSession(p.SessionID, "record")
	if !ok {
		return nil, fmt.Errorf("recording session %q not found", p.SessionID)
	}
	stopErr := entry.stopSession()
	cause := stopErr
	if cause == nil {
		cause = entry.failure()
	}
	entry.finalizeRecording(cause)
	<-entry.ended
	s.removeScreenshotSession(entry.id)

	var size int64
	if info, err := os.Stat(entry.path); err == nil {
		size = info.Size()
	}
	result := map[string]any{
		"sessionId": entry.id,
		"path":      entry.path,
		"width":     entry.width,
		"height":    entry.height,
		"frames":    entry.frames.Load(),
		"bytes":     size,
		"format":    entry.format,
		"encoder":   entry.encoder,
		"bitrate":   entry.bitrate,
		"source":    entry.source,
	}
	if entry.finalizeErr != nil {
		return nil, entry.finalizeErr
	}
	return result, nil
}

func (s *Server) handleScreenshotStreamStart(p screenshotParams) (any, error) {
	intervalMs := 100
	if p.IntervalMs != nil {
		intervalMs = *p.IntervalMs
	}
	if intervalMs < 0 || intervalMs > 5000 {
		return nil, fmt.Errorf("invalid intervalMs %d (must be between 0 and 5000)", intervalMs)
	}

	source, err := normalizeScreenshotSource(p.Source)
	if err != nil {
		return nil, err
	}
	req, windowID, monitor, err := s.resolveScreenshotRequest(p)
	if err != nil {
		return nil, err
	}
	var portalTypes uint32
	if source == "portal" {
		if portalTypes, err = portalSourceTypes(req.Mode); err != nil {
			return nil, err
		}
	}
	req.MinInterval = time.Duration(intervalMs) * time.Millisecond

	entry := &activeScreenshotSession{
		kind:         "stream",
		windowID:     windowID,
		monitor:      monitor,
		source:       source,
		sessionReady: make(chan struct{}),
	}
	id := s.registerScreenshotSession(entry)

	effectiveMonitor := monitor
	onFrame := func(frame screenshot.Frame) {
		jpegBytes, thumbW, thumbH, err := thumbnailJPEG(frame.Image, 480)
		if err != nil {
			return
		}
		s.broadcastStandaloneEvent("Event.ScreenshotFrame", map[string]any{
			"sessionId": id,
			"windowId":  windowID,
			"monitor":   effectiveMonitor,
			"width":     thumbW,
			"height":    thumbH,
			"format":    "jpeg",
			"source":    frame.Source,
			"time":      frame.Time.UnixMilli(),
			"data":      base64.StdEncoding.EncodeToString(jpegBytes),
		})
	}
	onError := func(err error) {
		s.broadcastStandaloneEvent("Event.ScreenshotStreamEnded", map[string]any{
			"sessionId": id,
			"error":     err.Error(),
		})
		s.removeScreenshotSession(id)
	}

	var stopper sessionStopper
	var pc *portalCapture
	if source == "portal" {
		pc, err = startPortalCapture(portalTypes)
		if err == nil {
			stopper, err = pc.startFrames(onFrame, onError, req.MinInterval)
		}
	} else {
		var sess *screenshot.Session
		sess, err = s.screenshot.StartSession(req, onFrame, onError)
		stopper = sess
	}
	if err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		if pc != nil {
			_ = pc.Stop()
		}
		return nil, err
	}
	entry.setSession(stopper)
	result := map[string]any{"sessionId": id, "source": source}
	if pc != nil {
		result["width"] = pc.width
		result["height"] = pc.height
		if pc.frameRate > 0 {
			result["frameRate"] = pc.frameRate
		}
	}
	return result, nil
}

func (s *Server) handleScreenshotStreamStop(p screenshotParams) (any, error) {
	entry, ok := s.lookupScreenshotSession(p.SessionID, "stream")
	if !ok {
		return nil, fmt.Errorf("stream session %q not found", p.SessionID)
	}
	_ = entry.stopSession()
	s.removeScreenshotSession(entry.id)
	return map[string]any{"sessionId": entry.id}, nil
}

func (s *Server) stopAllScreenshotSessions() {
	s.screenshotMu.Lock()
	entries := make([]*activeScreenshotSession, 0, len(s.screenshotSessions))
	for _, entry := range s.screenshotSessions {
		entries = append(entries, entry)
	}
	s.screenshotMu.Unlock()

	for _, entry := range entries {
		stopErr := entry.stopSession()
		if entry.kind == "record" {
			cause := stopErr
			if cause == nil {
				cause = entry.failure()
			}
			entry.finalizeRecording(cause)
			<-entry.ended
		}
		s.removeScreenshotSession(entry.id)
	}
}
