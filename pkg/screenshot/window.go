package screenshot

import (
	"context"
	"errors"
	"fmt"
	"image"
	"os"
	"strings"
	"time"

	"golang.org/x/sys/unix"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/extforeigntoplevel"
	"axctl/pkg/ipc/wayland/extimagecapturesource"
	"axctl/pkg/ipc/wayland/extimagecopycapture"
)

const surfaceTimeout = 5 * time.Second

type toplevelList struct {
	client.BaseProxy
	onToplevel func(*extforeigntoplevel.ExtForeignToplevelHandleV1)
}

func (l *toplevelList) Dispatch(opcode uint32, fd int, data []byte) {
	if opcode == 0 && l.onToplevel != nil {
		h := extforeigntoplevel.NewExtForeignToplevelHandleV1(l.Context())
		l.Context().RegisterWithID(h, client.Uint32(data[:4]))
		l.onToplevel(h)
	}
}

type toplevelInfo struct {
	handle     *extforeigntoplevel.ExtForeignToplevelHandleV1
	identifier string
	appID      string
	title      string
}

func matchToplevel(cands []*toplevelInfo, windowID, appID, title string) (*toplevelInfo, bool) {
	tiers := []func(*toplevelInfo) bool{
		func(c *toplevelInfo) bool { return windowID != "" && c.identifier == windowID },
		func(c *toplevelInfo) bool { return appID != "" && title != "" && c.appID == appID && c.title == title },
		func(c *toplevelInfo) bool { return title != "" && c.title == title },
	}
	for _, tier := range tiers {
		var match *toplevelInfo
		count := 0
		for i := range cands {
			if tier(cands[i]) {
				match = cands[i]
				count++
			}
		}
		if count == 1 {
			return match, true
		}
		if count > 1 {
			return nil, false
		}
	}
	return nil, false
}

type surfaceConnection struct {
	display *client.Display
	shm     *client.Shm
	ftMgr   *extimagecapturesource.ExtForeignToplevelImageCaptureSourceManagerV1
	copyMgr *extimagecopycapture.ExtImageCopyCaptureManagerV1
	handles []*toplevelInfo
}

func (c *surfaceConnection) close() {
	_ = c.display.Context().Close()
}

func connectSurface() (*surfaceConnection, error) {
	display, err := client.Connect("")
	if err != nil {
		return nil, fmt.Errorf("wayland connect failed: %v", err)
	}
	conn := &surfaceConnection{display: display}
	registry, err := display.GetRegistry()
	if err != nil {
		conn.close()
		return nil, fmt.Errorf("get registry failed: %v", err)
	}
	registry.SetGlobalHandler(func(e client.RegistryGlobalEvent) {
		switch e.Interface {
		case "wl_shm":
			conn.shm = client.NewShm(display.Context())
			registry.Bind(e.Name, e.Interface, 1, conn.shm)
		case "ext_foreign_toplevel_list_v1":
			list := &toplevelList{}
			display.Context().Register(list)
			list.onToplevel = func(h *extforeigntoplevel.ExtForeignToplevelHandleV1) {
				info := &toplevelInfo{handle: h}
				h.SetTitleHandler(func(te extforeigntoplevel.ExtForeignToplevelHandleV1TitleEvent) { info.title = te.Title })
				h.SetAppIdHandler(func(ae extforeigntoplevel.ExtForeignToplevelHandleV1AppIdEvent) { info.appID = ae.AppId })
				h.SetIdentifierHandler(func(ie extforeigntoplevel.ExtForeignToplevelHandleV1IdentifierEvent) { info.identifier = ie.Identifier })
				conn.handles = append(conn.handles, info)
			}
			registry.Bind(e.Name, e.Interface, 1, list)
		case "ext_foreign_toplevel_image_capture_source_manager_v1":
			conn.ftMgr = extimagecapturesource.NewExtForeignToplevelImageCaptureSourceManagerV1(display.Context())
			registry.Bind(e.Name, e.Interface, 1, conn.ftMgr)
		case "ext_image_copy_capture_manager_v1":
			conn.copyMgr = extimagecopycapture.NewExtImageCopyCaptureManagerV1(display.Context())
			registry.Bind(e.Name, e.Interface, 1, conn.copyMgr)
		}
	})
	if err := display.Roundtrip(); err != nil {
		conn.close()
		return nil, fmt.Errorf("wayland registry roundtrip: %v", err)
	}
	if err := display.Roundtrip(); err != nil {
		conn.close()
		return nil, fmt.Errorf("wayland toplevel roundtrip: %v", err)
	}
	if conn.ftMgr == nil || conn.copyMgr == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise ext image capture", ipc.ErrNotSupported)
	}
	if conn.shm == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise wl_shm", ipc.ErrNotSupported)
	}
	return conn, nil
}

func pumpDisplay(display *client.Display, cond func() bool, timeout time.Duration) error {
	_ = display.Context().SetReadDeadline(time.Now().Add(timeout))
	defer func() { _ = display.Context().SetReadDeadline(time.Time{}) }()
	for !cond() {
		if err := display.Context().GetDispatch()(); err != nil {
			return fmt.Errorf("wayland dispatch: %v", err)
		}
	}
	return nil
}

func captureWindowSurface(windowID, appID, title string, overlayCursor bool) (*image.RGBA, error) {
	if img, err := captureWindowExport(appID, title, overlayCursor); err == nil {
		return img, nil
	}
	return captureWindowSurfaceExt(windowID, appID, title, overlayCursor)
}

func captureWindowSurfaceExt(windowID, appID, title string, overlayCursor bool) (*image.RGBA, error) {
	conn, err := connectSurface()
	if err != nil {
		return nil, err
	}
	defer conn.close()
	target, ok := matchToplevel(conn.handles, windowID, appID, title)
	if !ok {
		return nil, fmt.Errorf("no unambiguous toplevel for window %q", windowID)
	}
	return conn.capture(target, overlayCursor)
}

func (c *surfaceConnection) capture(target *toplevelInfo, overlayCursor bool) (*image.RGBA, error) {
	source, err := c.ftMgr.CreateSource(target.handle)
	if err != nil {
		return nil, fmt.Errorf("create capture source: %v", err)
	}
	defer func() { _ = source.Destroy() }()

	options := uint32(0)
	if overlayCursor {
		options = 1
	}
	session, err := c.copyMgr.CreateSession(source, options)
	if err != nil {
		return nil, fmt.Errorf("create capture session: %v", err)
	}
	defer func() { _ = session.Destroy() }()

	var (
		width, height uint32
		formats       []uint32
		done, stopped bool
	)
	session.SetBufferSizeHandler(func(e extimagecopycapture.ExtImageCopyCaptureSessionV1BufferSizeEvent) {
		width, height = e.Width, e.Height
	})
	session.SetShmFormatHandler(func(e extimagecopycapture.ExtImageCopyCaptureSessionV1ShmFormatEvent) {
		formats = append(formats, e.Format)
	})
	session.SetDoneHandler(func(extimagecopycapture.ExtImageCopyCaptureSessionV1DoneEvent) { done = true })
	session.SetStoppedHandler(func(extimagecopycapture.ExtImageCopyCaptureSessionV1StoppedEvent) { stopped = true })

	if err := pumpDisplay(c.display, func() bool { return done || stopped }, surfaceTimeout); err != nil {
		return nil, err
	}
	if stopped {
		return nil, fmt.Errorf("capture session stopped")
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
		return nil, fmt.Errorf("no supported shm format in %v", formats)
	}
	if width == 0 || height == 0 {
		return nil, fmt.Errorf("capture session reported size 0")
	}

	stride := int(width) * 4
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
	if err := pumpDisplay(c.display, func() bool { return ready || failed || stopped }, surfaceTimeout); err != nil {
		return nil, err
	}
	if failed || stopped {
		return nil, fmt.Errorf("window capture failed")
	}
	return convertFrame(data, format, int(width), int(height), stride, int32(transform), false)
}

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
