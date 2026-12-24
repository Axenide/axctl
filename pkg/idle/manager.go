package idle

import (
	"context"
	"os/exec"
	"sync"

	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/ext_idle_notify_v1"
	"axctl/pkg/ipc/wayland/idle_inhibit_v1"
	"axctl/pkg/ipc/wayland/layershell"
)

type IdleManager struct {
	display      *client.Display
	compositor   *client.Compositor
	seat         *client.Seat
	notifier     *ext_idle_notify_v1.ExtIdleNotifierV1
	inhibitorMgr *idle_inhibit_v1.ZwpIdleInhibitManagerV1
	layerShell   *layershell.ZwlrLayerShellV1
	shm          *client.Shm

	mu   sync.Mutex
	wlMu sync.Mutex // Protects Wayland socket writes

	legacyInhibitorID uint32

	nextMonitorID uint32
	monitors      map[uint32]*idleMonitor

	nextInhibitorID uint32
	inhibitors      map[uint32]*idleInhibitor

	systemInhibitor systemInhibitor

	onIdleMonitorChanged func(id uint32, isIdle bool)
}

type idleMonitor struct {
	id                uint32
	timeoutMs         uint32
	respectInhibitors bool
	enabled           bool
	isIdle            bool
	deleted           bool
	notification      *ext_idle_notify_v1.ExtIdleNotificationV1
}

type idleInhibitor struct {
	id        uint32
	enabled   bool
	deleted   bool
	inhibitor *idle_inhibit_v1.ZwpIdleInhibitorV1
	surface   *client.Surface

	// Mapped layer-shell surface state. Niri only honors inhibitors of
	// visible surfaces, so the inhibitor surface is mapped as a 1x1
	// transparent overlay layer surface. nil when layer shell is not
	// available and the bare-surface fallback is in use.
	layerSurf *layershell.ZwlrLayerSurfaceV1
	buffer    *client.Buffer
	pool      *client.ShmPool
	region    *client.Region
	shmFd     int
}

type systemInhibitor struct {
	enabled bool
	cmd     *exec.Cmd
	ctx     context.Context
	cancel  context.CancelFunc
}

func NewIdleManager() (*IdleManager, error) {
	im := &IdleManager{
		monitors:   make(map[uint32]*idleMonitor),
		inhibitors: make(map[uint32]*idleInhibitor),
	}

	if err := im.connectWayland(); err != nil {
		return nil, err
	}

	go im.dispatchLoop()

	return im, nil
}

func (im *IdleManager) Close() error {
	im.mu.Lock()
	defer im.mu.Unlock()
	if im.systemInhibitor.cancel != nil {
		im.systemInhibitor.cancel()
	}
	if im.display == nil {
		return nil
	}
	return im.display.Context().Close()
}

// connectWayland opens a fresh Wayland connection and binds the required
// globals (wl_compositor, wl_seat, ext_idle_notifier_v1,
// zwp_idle_inhibit_manager_v1). Used both for initial setup and for
// reconnect after the compositor restarts (Hyprland/Niri/Mango).
