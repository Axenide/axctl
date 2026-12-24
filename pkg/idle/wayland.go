package idle

import (
	"errors"
	"fmt"
	"strings"
	"syscall"
	"time"

	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/ext_idle_notify_v1"
	"axctl/pkg/ipc/wayland/idle_inhibit_v1"
	"axctl/pkg/ipc/wayland/layershell"
)

func (im *IdleManager) connectWayland() error {
	display, err := client.Connect("")
	if err != nil {
		return fmt.Errorf("wayland connect failed: %v", err)
	}
	registry, err := display.GetRegistry()
	if err != nil {
		_ = display.Context().Close()
		return fmt.Errorf("get registry failed: %v", err)
	}

	im.display = display
	im.compositor = nil
	im.seat = nil
	im.notifier = nil
	im.inhibitorMgr = nil
	im.layerShell = nil
	im.shm = nil

	registry.SetGlobalHandler(func(e client.RegistryGlobalEvent) {
		switch e.Interface {
		case "wl_compositor":
			im.compositor = client.NewCompositor(display.Context())
			registry.Bind(e.Name, e.Interface, 1, im.compositor)
		case "wl_seat":
			im.seat = client.NewSeat(display.Context())
			registry.Bind(e.Name, e.Interface, 1, im.seat)
		case "wl_shm":
			im.shm = client.NewShm(display.Context())
			registry.Bind(e.Name, e.Interface, 1, im.shm)
		case "ext_idle_notifier_v1":
			im.notifier = ext_idle_notify_v1.NewExtIdleNotifierV1(display.Context())
			ver := e.Version
			if ver > 2 {
				ver = 2
			}
			registry.Bind(e.Name, e.Interface, ver, im.notifier)
		case "zwp_idle_inhibit_manager_v1":
			im.inhibitorMgr = idle_inhibit_v1.NewZwpIdleInhibitManagerV1(display.Context())
			registry.Bind(e.Name, e.Interface, 1, im.inhibitorMgr)
		case "zwlr_layer_shell_v1":
			ver := e.Version
			if ver > 4 {
				ver = 4
			}
			im.layerShell = layershell.NewZwlrLayerShellV1(display.Context())
			registry.Bind(e.Name, e.Interface, ver, im.layerShell)
		}
	})

	callback, err := display.Sync()
	if err != nil {
		_ = display.Context().Close()
		return err
	}
	done := make(chan struct{})
	callback.SetDoneHandler(func(e client.CallbackDoneEvent) { close(done) })

	for {
		if err := display.Context().GetDispatch()(); err != nil {
			_ = display.Context().Close()
			return err
		}
		select {
		case <-done:
			// Invalidate stale Wayland-bound proxy references. After a
			// reconnect, monitors/inhibitors will be re-bound on next use.
			im.invalidateStaleProxies()
			return nil
		default:
		}
	}
}

// invalidateStaleProxies clears proxy fields that point into a now-dead
// Display. They will be lazily recreated on next use.
func (im *IdleManager) invalidateStaleProxies() {
	im.wlMu.Lock()
	defer im.wlMu.Unlock()
	for _, mon := range im.monitors {
		mon.notification = nil
	}
	for _, inh := range im.inhibitors {
		inh.inhibitor = nil
		inh.surface = nil
		inh.layerSurf = nil
		inh.buffer = nil
		inh.pool = nil
		inh.region = nil
		inh.shmFd = 0
	}
}

// dispatchLoop reads Wayland events. When the read fails (compositor
// closed the socket, e.g. on Hyprland restart), it triggers reconnect
// with exponential backoff and resumes dispatching on the new connection.
func (im *IdleManager) dispatchLoop() {
	for {
		if im.display == nil {
			// No connection; sleep and try to reconnect.
			if !im.tryReconnectWithBackoff() {
				return
			}
			continue
		}
		if err := im.display.Context().Dispatch(); err != nil {
			// Mark display as dead; the next iteration will reconnect.
			im.display = nil
		}
	}
}

// tryReconnectWithBackoff tries connectWayland() with exponential backoff
// capped at 30s. Returns true if reconnected, false if context cancelled.
func (im *IdleManager) tryReconnectWithBackoff() bool {
	backoff := 500 * time.Millisecond
	const maxBackoff = 30 * time.Second
	for {
		if err := im.connectWayland(); err == nil {
			return true
		}
		time.Sleep(backoff)
		backoff *= 2
		if backoff > maxBackoff {
			backoff = maxBackoff
		}
	}
}

// isBrokenPipeErr reports whether err looks like a closed/broken Wayland
// socket (EPIPE / ECONNRESET / use of closed connection).
func isBrokenPipeErr(err error) bool {
	if err == nil {
		return false
	}
	if errors.Is(err, syscall.EPIPE) || errors.Is(err, syscall.ECONNRESET) {
		return true
	}
	s := err.Error()
	return strings.Contains(s, "broken pipe") ||
		strings.Contains(s, "connection reset") ||
		strings.Contains(s, "use of closed network connection")
}

func (im *IdleManager) SetIdleMonitorCallback(cb func(id uint32, isIdle bool)) {
	im.mu.Lock()
	im.onIdleMonitorChanged = cb
	im.mu.Unlock()
}
