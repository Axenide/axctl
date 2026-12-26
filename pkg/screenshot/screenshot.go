package screenshot

import (
	"bytes"
	"context"
	"fmt"
	"image"
	"image/png"
	"time"

	"golang.org/x/sys/unix"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/screencopy"
)

type Mode int

const (
	ModeMonitor Mode = iota
	ModeRegion
	ModeAll
	ModeWindow
)

type Rect struct {
	X      int `json:"x"`
	Y      int `json:"y"`
	Width  int `json:"width"`
	Height int `json:"height"`
}

type Request struct {
	Mode          Mode
	Monitor       string
	Region        Rect
	WindowID      string
	WindowTitle   string
	WindowAppID   string
	WindowHidden  bool
	OverlayCursor bool
	MinInterval   time.Duration
}

type Result struct {
	PNG          []byte
	Width        int
	Height       int
	Monitor      string
	Outputs      []string
	WindowSource string
}

const captureTimeout = 15 * time.Second

type Service struct{}

func NewService() *Service {
	return &Service{}
}

type outputFrame struct {
	name      string
	logical   Rect
	scale     int
	transform int32
	img       *image.RGBA
}

func (s *Service) Capture(req Request) (*Result, error) {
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

	windowSource := ""
	if req.Mode == ModeWindow {
		windowSource = "crop"
		img, serr := captureWindowSurface(req.WindowID, req.WindowAppID, req.WindowTitle, req.OverlayCursor)
		if serr == nil {
			return encodeResult(img, "", nil, "surface")
		}
		if err := windowHiddenError(req, serr); err != nil {
			return nil, err
		}
	}

	conn, err := connect(req.OverlayCursor)
	if err != nil {
		return nil, err
	}
	defer conn.close()

	var (
		img     *image.RGBA
		monitor string
		outputs []string
	)
	switch req.Mode {
	case ModeMonitor:
		frame, found := conn.frameByName(req.Monitor)
		if !found {
			return nil, fmt.Errorf("monitor %q not found (available: %v)", req.Monitor, conn.names())
		}
		img, monitor, outputs = frame.img, frame.name, []string{frame.name}
	case ModeAll:
		img, outputs, err = composeAll(conn.frames)
		if err != nil {
			return nil, err
		}
	case ModeRegion, ModeWindow:
		img, outputs, err = composeRegion(conn.frames, req.Region)
		if err != nil {
			return nil, err
		}
	}

	return encodeResult(img, monitor, outputs, windowSource)
}

func windowHiddenError(req Request, surfaceErr error) error {
	if surfaceErr == nil || !req.WindowHidden {
		return nil
	}
	return fmt.Errorf("window is not visible and surface capture unavailable: %w", surfaceErr)
}

func encodeResult(img *image.RGBA, monitor string, outputs []string, windowSource string) (*Result, error) {
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		return nil, fmt.Errorf("encode png: %w", err)
	}
	return &Result{
		PNG:          buf.Bytes(),
		Width:        img.Bounds().Dx(),
		Height:       img.Bounds().Dy(),
		Monitor:      monitor,
		Outputs:      outputs,
		WindowSource: windowSource,
	}, nil
}

type outputState struct {
	proxy     *client.Output
	name      string
	logical   Rect
	scale     int
	transform int32
}

type connection struct {
	display        *client.Display
	shm            *client.Shm
	manager        *screencopy.ZwlrScreencopyManagerV1
	managerVersion uint32
	outputs        []outputState
	frames         []outputFrame
	overlayCursor  int32
}

func (c *connection) close() {
	_ = c.display.Context().Close()
}

func (c *connection) names() []string {
	names := make([]string, len(c.frames))
	for i, f := range c.frames {
		names[i] = f.name
	}
	return names
}

func (c *connection) frameByName(name string) (outputFrame, bool) {
	for _, f := range c.frames {
		if f.name == name {
			return f, true
		}
	}
	return outputFrame{}, false
}

func enumerateConnection(overlayCursor bool) (*connection, error) {
	display, err := client.Connect("")
	if err != nil {
		return nil, fmt.Errorf("wayland connect failed: %v", err)
	}
	conn := &connection{display: display}
	if overlayCursor {
		conn.overlayCursor = 1
	}
	registry, err := display.GetRegistry()
	if err != nil {
		conn.close()
		return nil, fmt.Errorf("get registry failed: %v", err)
	}

	type wlOutputState struct {
		proxy     *client.Output
		frame     *outputFrame
		modeW     int
		modeH     int
		transform int32
		scale     int32
		x, y      int32
		name      string
	}
	var states []*wlOutputState

	registry.SetGlobalHandler(func(e client.RegistryGlobalEvent) {
		switch e.Interface {
		case "wl_shm":
			conn.shm = client.NewShm(display.Context())
			registry.Bind(e.Name, e.Interface, 1, conn.shm)
		case "wl_output":
			ver := e.Version
			if ver > 4 {
				ver = 4
			}
			out := client.NewOutput(display.Context())
			st := &wlOutputState{proxy: out, scale: 1}
			out.SetGeometryHandler(func(ev client.OutputGeometryEvent) {
				st.x, st.y, st.transform = ev.X, ev.Y, ev.Transform
			})
			out.SetModeHandler(func(ev client.OutputModeEvent) {
				if ev.Flags&1 != 0 {
					st.modeW, st.modeH = int(ev.Width), int(ev.Height)
				}
			})
			out.SetScaleHandler(func(ev client.OutputScaleEvent) {
				if ev.Factor > 0 {
					st.scale = ev.Factor
				}
			})
			out.SetNameHandler(func(ev client.OutputNameEvent) {
				st.name = ev.Name
			})
			registry.Bind(e.Name, e.Interface, ver, out)
			states = append(states, st)
		case "zwlr_screencopy_manager_v1":
			ver := e.Version
			if ver > 2 {
				ver = 2
			}
			conn.managerVersion = ver
			conn.manager = screencopy.NewZwlrScreencopyManagerV1(display.Context())
			registry.Bind(e.Name, e.Interface, ver, conn.manager)
		}
	})

	if err := display.Roundtrip(); err != nil {
		conn.close()
		return nil, fmt.Errorf("wayland registry roundtrip: %v", err)
	}
	if conn.manager == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise zwlr_screencopy_manager_v1", ipc.ErrNotSupported)
	}
	if conn.shm == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise wl_shm", ipc.ErrNotSupported)
	}
	if len(states) == 0 {
		conn.close()
		return nil, fmt.Errorf("no outputs advertised by compositor")
	}
	if err := display.Roundtrip(); err != nil {
		conn.close()
		return nil, fmt.Errorf("wayland output roundtrip: %v", err)
	}

	for _, st := range states {
		if st.modeW <= 0 || st.modeH <= 0 {
			conn.close()
			return nil, fmt.Errorf("output %q reported no current mode", st.name)
		}
		scale := int(st.scale)
		if scale <= 0 {
			scale = 1
		}
		conn.outputs = append(conn.outputs, outputState{
			proxy: st.proxy,
			name:  st.name,
			logical: Rect{
				X:      int(st.x),
				Y:      int(st.y),
				Width:  logicalDimension(st.modeW, scale),
				Height: logicalDimension(st.modeH, scale),
			},
			scale:     scale,
			transform: st.transform,
		})
	}
	return conn, nil
}

func connect(overlayCursor bool) (*connection, error) {
	conn, err := enumerateConnection(overlayCursor)
	if err != nil {
		return nil, err
	}
	for _, out := range conn.outputs {
		img, err := conn.captureOutput(context.Background(), out.proxy, out.transform, false)
		if err != nil {
			conn.close()
			return nil, err
		}
		conn.frames = append(conn.frames, outputFrame{
			name:      out.name,
			logical:   out.logical,
			scale:     out.scale,
			transform: out.transform,
			img:       img,
		})
	}
	return conn, nil
}

func logicalDimension(physical, scale int) int {
	return (physical + scale/2) / scale
}

func (c *connection) captureOutput(ctx context.Context, output *client.Output, transform int32, withDamage bool) (*image.RGBA, error) {
	frame, err := c.manager.CaptureOutput(c.overlayCursor, output)
	if err != nil {
		return nil, fmt.Errorf("screencopy capture: %v", err)
	}
	defer func() { _ = frame.Destroy() }()

	var (
		bufInfo *screencopy.ZwlrScreencopyFrameV1BufferEvent
		failed  bool
		ready   bool
		yInvert bool
	)
	frame.SetBufferHandler(func(e screencopy.ZwlrScreencopyFrameV1BufferEvent) {
		info := e
		bufInfo = &info
	})
	frame.SetFlagsHandler(func(e screencopy.ZwlrScreencopyFrameV1FlagsEvent) {
		yInvert = e.Flags&1 != 0
	})
	frame.SetReadyHandler(func(screencopy.ZwlrScreencopyFrameV1ReadyEvent) { ready = true })
	frame.SetFailedHandler(func(screencopy.ZwlrScreencopyFrameV1FailedEvent) { failed = true })

	if err := pumpDisplayCtx(ctx, c.display, func() bool { return bufInfo != nil || failed }); err != nil {
		return nil, err
	}
	if failed {
		return nil, fmt.Errorf("screencopy capture failed")
	}

	size := int64(bufInfo.Stride) * int64(bufInfo.Height)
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
	buffer, err := pool.CreateBuffer(0, int32(bufInfo.Width), int32(bufInfo.Height), int32(bufInfo.Stride), bufInfo.Format)
	if err != nil {
		return nil, fmt.Errorf("shm buffer create failed: %w", err)
	}
	defer func() { _ = buffer.Destroy() }()

	var copyErr error
	if withDamage && c.managerVersion >= 2 {
		copyErr = frame.CopyWithDamage(buffer)
	} else {
		copyErr = frame.Copy(buffer)
	}
	if copyErr != nil {
		return nil, fmt.Errorf("screencopy copy failed: %v", copyErr)
	}
	if err := pumpDisplayCtx(ctx, c.display, func() bool { return ready || failed }); err != nil {
		return nil, err
	}
	if failed {
		return nil, fmt.Errorf("screencopy copy failed")
	}
	return convertFrame(data, bufInfo.Format, int(bufInfo.Width), int(bufInfo.Height), int(bufInfo.Stride), transform, yInvert)
}
