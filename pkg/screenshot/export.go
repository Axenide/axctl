package screenshot

import (
	"context"
	"fmt"
	"image"
	"time"

	"golang.org/x/sys/unix"

	"axctl/pkg/ipc"
	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/foreign_toplevel_v1"
	"axctl/pkg/ipc/wayland/hyprlandexport"
)

type exportHandle struct {
	handle *foreign_toplevel_v1.ForeignToplevelHandleV1
	appID  string
	title  string
}

func matchExportHandle(handles []*exportHandle, appID, title string) (*exportHandle, bool) {
	tiers := []func(*exportHandle) bool{
		func(h *exportHandle) bool { return appID != "" && title != "" && h.appID == appID && h.title == title },
		func(h *exportHandle) bool { return title != "" && h.title == title },
	}
	for _, tier := range tiers {
		var match *exportHandle
		count := 0
		for _, h := range handles {
			if tier(h) {
				match = h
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

type exportConnection struct {
	display   *client.Display
	shm       *client.Shm
	exportMgr *hyprlandexport.HyprlandToplevelExportManagerV1
	handles   []*exportHandle
}

func (c *exportConnection) close() {
	_ = c.display.Context().Close()
}

func connectExport() (*exportConnection, error) {
	display, err := client.Connect("")
	if err != nil {
		return nil, fmt.Errorf("wayland connect failed: %v", err)
	}
	conn := &exportConnection{display: display}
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
		case "zwlr_foreign_toplevel_manager_v1":
			ver := e.Version
			if ver > 3 {
				ver = 3
			}
			mgr := foreign_toplevel_v1.NewForeignToplevelManagerV1(display.Context())
			mgr.SetToplevelHandler(func(ev foreign_toplevel_v1.ForeignToplevelManagerV1ToplevelEvent) {
				st := &exportHandle{handle: ev.Toplevel}
				ev.Toplevel.SetTitleHandler(func(te foreign_toplevel_v1.ForeignToplevelHandleV1TitleEvent) { st.title = te.Title })
				ev.Toplevel.SetAppIdHandler(func(ae foreign_toplevel_v1.ForeignToplevelHandleV1AppIdEvent) { st.appID = ae.AppId })
				conn.handles = append(conn.handles, st)
			})
			registry.Bind(e.Name, e.Interface, ver, mgr)
		case "hyprland_toplevel_export_manager_v1":
			ver := e.Version
			if ver > 2 {
				ver = 2
			}
			conn.exportMgr = hyprlandexport.NewHyprlandToplevelExportManagerV1(display.Context())
			registry.Bind(e.Name, e.Interface, ver, conn.exportMgr)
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
	if conn.exportMgr == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise hyprland_toplevel_export_manager_v1", ipc.ErrNotSupported)
	}
	if conn.shm == nil {
		conn.close()
		return nil, fmt.Errorf("%w: compositor does not advertise wl_shm", ipc.ErrNotSupported)
	}
	return conn, nil
}

func captureWindowExport(appID, title string, overlayCursor bool) (*image.RGBA, error) {
	conn, err := connectExport()
	if err != nil {
		return nil, err
	}
	defer conn.close()
	target, ok := matchExportHandle(conn.handles, appID, title)
	if !ok {
		return nil, fmt.Errorf("no unambiguous toplevel for window %q", title)
	}
	overlay := int32(0)
	if overlayCursor {
		overlay = 1
	}
	return conn.captureFrame(context.Background(), target, overlay, 1, surfaceTimeout)
}

func (c *exportConnection) captureFrame(ctx context.Context, target *exportHandle, overlayCursor int32, ignoreDamage int32, maxDur time.Duration) (*image.RGBA, error) {
	frame, err := c.exportMgr.CaptureToplevelWithWlrToplevelHandle(overlayCursor, target.handle)
	if err != nil {
		return nil, fmt.Errorf("export capture: %v", err)
	}
	defer func() { _ = frame.Destroy() }()

	var (
		bufInfo *hyprlandexport.HyprlandToplevelExportFrameV1BufferEvent
		failed  bool
		ready   bool
		yInvert bool
	)
	frame.SetBufferHandler(func(e hyprlandexport.HyprlandToplevelExportFrameV1BufferEvent) {
		info := e
		bufInfo = &info
	})
	frame.SetFlagsHandler(func(e hyprlandexport.HyprlandToplevelExportFrameV1FlagsEvent) { yInvert = e.Flags&1 != 0 })
	frame.SetReadyHandler(func(hyprlandexport.HyprlandToplevelExportFrameV1ReadyEvent) { ready = true })
	frame.SetFailedHandler(func(hyprlandexport.HyprlandToplevelExportFrameV1FailedEvent) { failed = true })

	if err := pumpDisplayCtxMax(ctx, c.display, func() bool { return bufInfo != nil || failed }, maxDur); err != nil {
		return nil, err
	}
	if failed {
		return nil, fmt.Errorf("export capture failed")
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

	if err := frame.Copy(buffer, ignoreDamage); err != nil {
		return nil, fmt.Errorf("export copy failed: %v", err)
	}
	if err := pumpDisplayCtxMax(ctx, c.display, func() bool { return ready || failed }, maxDur); err != nil {
		return nil, err
	}
	if failed {
		return nil, fmt.Errorf("export copy failed")
	}
	return convertFrame(data, bufInfo.Format, int(bufInfo.Width), int(bufInfo.Height), int(bufInfo.Stride), 0, yInvert)
}

func (s *Service) runExportWindowSession(ctx context.Context, req Request, onFrame FrameFunc, delivered *bool) error {
	conn, err := connectExport()
	if err != nil {
		return err
	}
	defer conn.close()
	target, ok := matchExportHandle(conn.handles, req.WindowAppID, req.WindowTitle)
	if !ok {
		return fmt.Errorf("no unambiguous toplevel for window %q", req.WindowTitle)
	}
	overlay := int32(0)
	if req.OverlayCursor {
		overlay = 1
	}
	var last time.Time
	for {
		if ctx.Err() != nil {
			return nil
		}
		ignoreDamage := int32(0)
		maxDur := time.Duration(0)
		if !*delivered {
			ignoreDamage = 1
			maxDur = surfaceTimeout
		}
		img, err := conn.captureFrame(ctx, target, overlay, ignoreDamage, maxDur)
		if err != nil {
			if ctx.Err() != nil {
				return nil
			}
			return err
		}
		if !waitFrameInterval(ctx, req.MinInterval, last) {
			return nil
		}
		*delivered = true
		onFrame(Frame{Image: img, Time: time.Now(), Source: "hyprland-export"})
		last = time.Now()
	}
}
