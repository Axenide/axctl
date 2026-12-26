package server

import (
	"bytes"
	"encoding/base64"
	"errors"
	"fmt"
	"image"
	"image/jpeg"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"axctl/pkg/screenshot"
)

type activeScreenshotSession struct {
	id       string
	kind     string
	windowID string
	monitor  string

	mu           sync.Mutex
	session      *screenshot.Session
	sessionReady chan struct{}
	readyOnce    sync.Once
	failErr      error

	cmd    *exec.Cmd
	stdin  io.WriteCloser
	stderr *bytes.Buffer
	path   string
	format string
	width  int
	height int
	fps    int
	frames atomic.Int64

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

func (a *activeScreenshotSession) setSession(sess *screenshot.Session) {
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

func (a *activeScreenshotSession) finalizeRecording(causeErr error) {
	a.finalizeOnce.Do(func() {
		defer close(a.ended)
		if causeErr == nil {
			causeErr = a.failure()
		}
		if a.stdin != nil {
			_ = a.stdin.Close()
		}
		var waitErr error
		if a.cmd != nil {
			waitErr = a.cmd.Wait()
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

func recordCodecArgs(ext string) []string {
	switch strings.ToLower(strings.TrimPrefix(ext, ".")) {
	case "webm":
		return []string{"-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "0", "-crf", "32"}
	default:
		return []string{"-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast"}
	}
}

func recordFFmpegArgs(width, height, fps int, path, ext string) []string {
	args := []string{
		"-hide_banner", "-loglevel", "error", "-y",
		"-f", "rawvideo", "-pix_fmt", "rgba",
		"-s", fmt.Sprintf("%dx%d", width, height),
		"-use_wallclock_as_timestamps", "1",
		"-i", "-",
		"-an",
		"-vf", fmt.Sprintf("fps=%d", fps),
	}
	args = append(args, recordCodecArgs(ext)...)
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
	req, windowID, monitor, err := s.resolveScreenshotRequest(p)
	if err != nil {
		return nil, err
	}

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

	fps := 30
	if p.FPS != nil {
		fps = *p.FPS
	}
	if fps < 1 || fps > 120 {
		return nil, fmt.Errorf("invalid fps %d (must be between 1 and 120)", fps)
	}

	probeReq := req
	probeReq.MinInterval = 0
	probe, err := s.screenshot.Capture(probeReq)
	if err != nil {
		return nil, err
	}
	if probe == nil {
		return nil, errors.New("screenshot capture returned no result")
	}
	width, height := probe.Width, probe.Height

	ffmpegPath, err := exec.LookPath("ffmpeg")
	if err != nil {
		return nil, errors.New("ffmpeg not found in PATH")
	}

	path, err := expandRecordOutputPath(p.Output, ext)
	if err != nil {
		return nil, err
	}

	entry := &activeScreenshotSession{
		kind:         "record",
		windowID:     windowID,
		monitor:      monitor,
		path:         path,
		format:       format,
		width:        width,
		height:       height,
		fps:          fps,
		stderr:       &bytes.Buffer{},
		ended:        make(chan struct{}),
		sessionReady: make(chan struct{}),
	}
	id := s.registerScreenshotSession(entry)

	cmd := exec.Command(ffmpegPath, recordFFmpegArgs(width, height, fps, path, ext)...)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		return nil, fmt.Errorf("ffmpeg stdin pipe: %w", err)
	}
	cmd.Stderr = entry.stderr
	entry.cmd = cmd
	entry.stdin = stdin
	if err := cmd.Start(); err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		return nil, fmt.Errorf("start ffmpeg: %w", err)
	}

	req.MinInterval = time.Second / time.Duration(fps)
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
		for y := bounds.Min.Y; y < bounds.Max.Y; y++ {
			start := img.PixOffset(bounds.Min.X, y)
			end := start + bounds.Dx()*4
			if start < 0 || end < start || end > len(img.Pix) {
				entry.recordFailure(fmt.Errorf("recording frame pixel data out of range"))
				go entry.stopAfterFailure()
				return
			}
			if _, err := entry.stdin.Write(img.Pix[start:end]); err != nil {
				entry.recordFailure(fmt.Errorf("write recording frame: %w", err))
				go entry.stopAfterFailure()
				return
			}
		}
		entry.frames.Add(1)
	}
	onError := func(err error) {
		entry.finalizeRecording(err)
	}

	sess, err := s.screenshot.StartSession(req, onFrame, onError)
	if err != nil {
		entry.markSessionReady()
		entry.finalizeRecording(err)
		s.removeScreenshotSession(id)
		return nil, err
	}
	entry.setSession(sess)

	return map[string]any{
		"sessionId": id,
		"path":      path,
		"width":     width,
		"height":    height,
		"fps":       fps,
		"format":    format,
	}, nil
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

	req, windowID, monitor, err := s.resolveScreenshotRequest(p)
	if err != nil {
		return nil, err
	}
	req.MinInterval = time.Duration(intervalMs) * time.Millisecond

	entry := &activeScreenshotSession{
		kind:         "stream",
		windowID:     windowID,
		monitor:      monitor,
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

	sess, err := s.screenshot.StartSession(req, onFrame, onError)
	if err != nil {
		entry.markSessionReady()
		s.removeScreenshotSession(id)
		return nil, err
	}
	entry.setSession(sess)
	return map[string]any{"sessionId": id}, nil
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
