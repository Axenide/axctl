package screenshot

import (
	"context"
	"errors"
	"fmt"
	"image"
	"os"
	"strings"
	"sync"
	"time"

	"golang.org/x/sys/unix"

	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/extimagecopycapture"
)

type Frame struct {
	Image  *image.RGBA
	Time   time.Time
	Source string
}

type FrameFunc func(Frame)
type ErrorFunc func(error)

var errPumpTimeout = errors.New("timed out waiting for compositor frame")

func isTimeoutErr(err error) bool {
	if errors.Is(err, os.ErrDeadlineExceeded) {
		return true
	}
	msg := strings.ToLower(err.Error())
	return strings.Contains(msg, "i/o timeout") || strings.Contains(msg, "would block") || strings.Contains(msg, "temporarily unavailable")
}

func pumpDisplayCtx(ctx context.Context, display *client.Display, cond func() bool) error {
	return pumpDisplayCtxMax(ctx, display, cond, 0)
}

func pumpDisplayCtxMax(ctx context.Context, display *client.Display, cond func() bool, maxDur time.Duration) error {
	var deadline time.Time
	if maxDur > 0 {
		deadline = time.Now().Add(maxDur)
	}
	for !cond() {
		if err := ctx.Err(); err != nil {
			return err
		}
		if maxDur > 0 && time.Now().After(deadline) {
			return errPumpTimeout
		}
		_ = display.Context().SetReadDeadline(time.Now().Add(250 * time.Millisecond))
		err := display.Context().GetDispatch()()
		_ = display.Context().SetReadDeadline(time.Time{})
		if err != nil {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if isTimeoutErr(err) {
				continue
			}
			return err
		}
	}
	return nil
}

type Session struct {
	cancel context.CancelFunc
	done   chan struct{}
	mu     sync.Mutex
	err    error
}

func (sess *Session) Stop() error {
	sess.cancel()
	<-sess.done
	sess.mu.Lock()
	defer sess.mu.Unlock()
	return sess.err
}

func (sess *Session) Done() <-chan struct{} { return sess.done }

func (sess *Session) Err() error {
	sess.mu.Lock()
	defer sess.mu.Unlock()
	return sess.err
}

func (s *Service) StartSession(req Request, onFrame FrameFunc, onError ErrorFunc) (*Session, error) {
	switch req.Mode {
	case ModeMonitor:
		if req.Monitor == "" {
			return nil, fmt.Errorf("monitor name is required")
		}
	case ModeRegion, ModeWindow:
		if req.Region.Width <= 0 || req.Region.Height <= 0 {
			return nil, fmt.Errorf("region width and height must be positive")
		}
	case ModeAll:
	default:
		return nil, fmt.Errorf("unknown capture mode %d", req.Mode)
	}
	if onFrame == nil {
		return nil, fmt.Errorf("frame callback is required")
	}
	ctx, cancel := context.WithCancel(context.Background())
	sess := &Session{cancel: cancel, done: make(chan struct{})}
	go func() {
		err := s.runSession(ctx, req, onFrame)
		if ctx.Err() != nil {
			err = nil
		}
		sess.mu.Lock()
		sess.err = err
		sess.mu.Unlock()
		close(sess.done)
		if err != nil && onError != nil {
			onError(err)
		}
	}()
	return sess, nil
}

func waitFrameInterval(ctx context.Context, minInterval time.Duration, last time.Time) bool {
	if minInterval <= 0 || last.IsZero() {
		return true
	}
	remaining := minInterval - time.Since(last)
	if remaining <= 0 {
		return true
	}
	select {
	case <-ctx.Done():
		return false
	case <-time.After(remaining):
		return true
	}
}

func (s *Service) runSession(ctx context.Context, req Request, onFrame FrameFunc) error {
	if req.Mode != ModeWindow {
		return s.runWlrSession(ctx, req, onFrame)
	}
	delivered := false
	err := s.runExportWindowSession(ctx, req, onFrame, &delivered)
	if ctx.Err() != nil {
		return nil
	}
	if err == nil {
		return nil
	}
	if delivered {
		return err
	}
	err = s.runExtWindowSession(ctx, req, onFrame, &delivered)
	if ctx.Err() != nil {
		return nil
	}
	if err == nil {
		return nil
	}
	if delivered {
		return err
	}
	if herr := windowHiddenError(req, err); herr != nil {
		return herr
	}
	return s.runWlrSession(ctx, req, onFrame)
}

func (s *Service) runWlrSession(ctx context.Context, req Request, onFrame FrameFunc) error {
	conn, err := enumerateConnection(req.OverlayCursor)
	if err != nil {
		return err
	}
	defer conn.close()

	var wanted []outputState
	switch req.Mode {
	case ModeMonitor:
		for _, out := range conn.outputs {
			if out.name == req.Monitor {
				wanted = append(wanted, out)
				break
			}
		}
		if len(wanted) == 0 {
			names := make([]string, len(conn.outputs))
			for i, out := range conn.outputs {
				names[i] = out.name
			}
			return fmt.Errorf("monitor %q not found (available: %v)", req.Monitor, names)
		}
	case ModeAll:
		wanted = conn.outputs
	default:
		for _, out := range conn.outputs {
			if _, ok := intersect(out.logical, req.Region); ok {
				wanted = append(wanted, out)
			}
		}
		if len(wanted) == 0 {
			return fmt.Errorf("region %v does not intersect any output", req.Region)
		}
	}

	first := true
	var lastDeliver time.Time
	for {
		if ctx.Err() != nil {
			return nil
		}
		frames := make([]outputFrame, 0, len(wanted))
		for _, out := range wanted {
			img, err := conn.captureOutput(ctx, out.proxy, out.transform, !first)
			if err != nil {
				if ctx.Err() != nil {
					return nil
				}
				return err
			}
			frames = append(frames, outputFrame{name: out.name, logical: out.logical, scale: out.scale, transform: out.transform, img: img})
		}
		first = false

		var img *image.RGBA
		switch req.Mode {
		case ModeMonitor:
			img = frames[0].img
		case ModeAll:
			img, _, err = composeAll(frames)
			if err != nil {
				return err
			}
		default:
			img, _, err = composeRegion(frames, req.Region)
			if err != nil {
				return err
			}
		}

		if req.MinInterval > 0 && !lastDeliver.IsZero() {
			remaining := req.MinInterval - time.Since(lastDeliver)
			if remaining > 0 {
				select {
				case <-ctx.Done():
					return nil
				case <-time.After(remaining):
				}
			}
		}
		onFrame(Frame{Image: img, Time: time.Now(), Source: "wlr-screencopy"})
		lastDeliver = time.Now()
	}
}

func (s *Service) runExtWindowSession(ctx context.Context, req Request, onFrame FrameFunc, delivered *bool) error {
	conn, err := connectSurface()
	if err != nil {
		return err
	}
	defer conn.close()

	target, ok := matchToplevel(conn.handles, req.WindowID, req.WindowAppID, req.WindowTitle)
	if !ok {
		return fmt.Errorf("no unambiguous toplevel for window %q", req.WindowID)
	}
	source, err := conn.ftMgr.CreateSource(target.handle)
	if err != nil {
		return fmt.Errorf("create capture source: %v", err)
	}
	defer func() { _ = source.Destroy() }()

	options := uint32(0)
	if req.OverlayCursor {
		options = 1
	}
	session, err := conn.copyMgr.CreateSession(source, options)
	if err != nil {
		return fmt.Errorf("create capture session: %v", err)
	}
	defer func() { _ = session.Destroy() }()

	var (
		width, height uint32
		formats       []uint32
		constraintsOk bool
		stopped       bool
	)
	session.SetBufferSizeHandler(func(e extimagecopycapture.ExtImageCopyCaptureSessionV1BufferSizeEvent) {
		width, height = e.Width, e.Height
	})
	session.SetShmFormatHandler(func(e extimagecopycapture.ExtImageCopyCaptureSessionV1ShmFormatEvent) {
		formats = append(formats, e.Format)
	})
	session.SetDoneHandler(func(extimagecopycapture.ExtImageCopyCaptureSessionV1DoneEvent) { constraintsOk = true })
	session.SetStoppedHandler(func(extimagecopycapture.ExtImageCopyCaptureSessionV1StoppedEvent) { stopped = true })

	if err := pumpDisplayCtxMax(ctx, conn.display, func() bool { return constraintsOk || stopped }, surfaceTimeout); err != nil {
		return err
	}
	if stopped {
		return fmt.Errorf("capture session stopped")
	}
	format := uint32(1)
	found := false
	for _, f := range formats {
		if f == 0 || f == 1 {
			format, found = f, true
			break
		}
	}
	if !found {
		return fmt.Errorf("no supported shm format in %v", formats)
	}
	if width == 0 || height == 0 {
		return fmt.Errorf("capture session reported size 0")
	}

	var last time.Time
	for {
		if ctx.Err() != nil {
			return nil
		}
		img, err := conn.captureSessionFrame(ctx, session, format, int(width), int(height), &stopped, !*delivered)
		if err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return err
		}
		if stopped {
			return fmt.Errorf("capture session stopped")
		}
		if !waitFrameInterval(ctx, req.MinInterval, last) {
			return nil
		}
		*delivered = true
		onFrame(Frame{Image: img, Time: time.Now(), Source: "ext-image-copy"})
		last = time.Now()
	}
}

func (c *surfaceConnection) captureSessionFrame(ctx context.Context, session *extimagecopycapture.ExtImageCopyCaptureSessionV1, format uint32, width, height int, stopped *bool, firstFrame bool) (*image.RGBA, error) {
	stride := width * 4
	size := int64(stride) * int64(height)
	fd, err := unix.MemfdCreate("axctl-screenshot", 0)
	if err != nil {
		return nil, fmt.Errorf("memfd create failed: %w", err)
	}
	defer unix.Close(fd)
	if err := unix.Ftruncate(fd, size); err != nil {
		return nil, fmt.Errorf("memfd resize failed: %w", err)
	}
	data, err := unix.Mmap(fd, 0, int(size), unix.PROT_READ|unix.PROT_WRITE, unix.MAP_SHARED)
	if err != nil {
		return nil, fmt.Errorf("mmap frame buffer failed: %w", err)
	}
	defer unix.Munmap(data)
	pool, err := c.shm.CreatePool(fd, int32(size))
	if err != nil {
		return nil, fmt.Errorf("shm pool create failed: %w", err)
	}
	defer func() { _ = pool.Destroy() }()
	buffer, err := pool.CreateBuffer(0, int32(width), int32(height), int32(stride), format)
	if err != nil {
		return nil, fmt.Errorf("shm buffer create failed: %w", err)
	}
	defer func() { _ = buffer.Destroy() }()

	frame, err := session.CreateFrame()
	if err != nil {
		return nil, fmt.Errorf("create capture frame: %v", err)
	}
	defer func() { _ = frame.Destroy() }()
	var ready, failed bool
	var transform uint32
	frame.SetReadyHandler(func(extimagecopycapture.ExtImageCopyCaptureFrameV1ReadyEvent) { ready = true })
	frame.SetFailedHandler(func(extimagecopycapture.ExtImageCopyCaptureFrameV1FailedEvent) { failed = true })
	frame.SetTransformHandler(func(e extimagecopycapture.ExtImageCopyCaptureFrameV1TransformEvent) { transform = e.Transform })
	if err := frame.AttachBuffer(buffer); err != nil {
		return nil, fmt.Errorf("attach capture buffer: %v", err)
	}
	if err := frame.Capture(); err != nil {
		return nil, fmt.Errorf("capture frame: %v", err)
	}
	maxDur := time.Duration(0)
	if firstFrame {
		maxDur = surfaceTimeout
	}
	if err := pumpDisplayCtxMax(ctx, c.display, func() bool { return ready || failed || *stopped }, maxDur); err != nil {
		return nil, err
	}
	if failed {
		return nil, fmt.Errorf("window capture failed")
	}
	if *stopped {
		return nil, nil
	}
	return convertFrame(data, format, width, height, stride, int32(transform), false)
}
