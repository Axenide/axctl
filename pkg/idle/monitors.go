package idle

import (
	"fmt"

	"axctl/pkg/ipc/wayland/ext_idle_notify_v1"
)

type IdleMonitorState struct {
	ID                uint32 `json:"id"`
	Enabled           bool   `json:"enabled"`
	TimeoutMs         uint32 `json:"timeout_ms"`
	RespectInhibitors bool   `json:"respect_inhibitors"`
	IsIdle            bool   `json:"is_idle"`
}

type IdleInhibitorState struct {
	ID      uint32 `json:"id"`
	Enabled bool   `json:"enabled"`
}

func (im *IdleManager) CreateIdleMonitor(timeoutMs uint32, respectInhibitors bool, enabled bool) (IdleMonitorState, error) {
	im.mu.Lock()
	im.nextMonitorID++
	id := im.nextMonitorID
	mon := &idleMonitor{
		id:                id,
		timeoutMs:         timeoutMs,
		respectInhibitors: respectInhibitors,
		enabled:           enabled,
	}
	im.monitors[id] = mon
	im.mu.Unlock()

	if err := im.refreshMonitor(mon); err != nil {
		im.mu.Lock()
		delete(im.monitors, id)
		im.mu.Unlock()
		return IdleMonitorState{}, err
	}

	return im.getMonitorState(mon), nil
}

func (im *IdleManager) UpdateIdleMonitor(id uint32, timeoutMs uint32, respectInhibitors bool, enabled bool) (IdleMonitorState, error) {
	im.mu.Lock()
	mon := im.monitors[id]
	if mon == nil || mon.deleted {
		im.mu.Unlock()
		return IdleMonitorState{}, fmt.Errorf("idle monitor not found")
	}
	mon.timeoutMs = timeoutMs
	mon.respectInhibitors = respectInhibitors
	mon.enabled = enabled
	im.mu.Unlock()

	if err := im.refreshMonitor(mon); err != nil {
		return IdleMonitorState{}, err
	}

	return im.getMonitorState(mon), nil
}

func (im *IdleManager) DestroyIdleMonitor(id uint32) error {
	im.mu.Lock()
	mon := im.monitors[id]
	if mon == nil || mon.deleted {
		im.mu.Unlock()
		return fmt.Errorf("idle monitor not found")
	}
	mon.deleted = true
	delete(im.monitors, id)
	notif := mon.notification
	mon.notification = nil
	im.mu.Unlock()

	if notif != nil {
		im.wlMu.Lock()
		notif.Destroy()
		im.wlMu.Unlock()
	}
	return nil
}

func (im *IdleManager) GetIdleMonitor(id uint32) (IdleMonitorState, error) {
	im.mu.Lock()
	mon := im.monitors[id]
	if mon == nil || mon.deleted {
		im.mu.Unlock()
		return IdleMonitorState{}, fmt.Errorf("idle monitor not found")
	}
	state := im.getMonitorStateLocked(mon)
	im.mu.Unlock()
	return state, nil
}

func (im *IdleManager) getMonitorState(mon *idleMonitor) IdleMonitorState {
	im.mu.Lock()
	state := im.getMonitorStateLocked(mon)
	im.mu.Unlock()
	return state
}

func (im *IdleManager) getMonitorStateLocked(mon *idleMonitor) IdleMonitorState {
	return IdleMonitorState{
		ID:                mon.id,
		Enabled:           mon.enabled,
		TimeoutMs:         mon.timeoutMs,
		RespectInhibitors: mon.respectInhibitors,
		IsIdle:            mon.isIdle,
	}
}

func (im *IdleManager) refreshMonitor(mon *idleMonitor) error {
	im.mu.Lock()
	if mon.deleted {
		im.mu.Unlock()
		return fmt.Errorf("idle monitor destroyed")
	}
	oldNotif := mon.notification
	mon.notification = nil
	enabled := mon.enabled
	timeoutMs := mon.timeoutMs
	respectInhibitors := mon.respectInhibitors
	im.mu.Unlock()

	if oldNotif != nil {
		im.wlMu.Lock()
		oldNotif.Destroy()
		im.wlMu.Unlock()
	}

	im.setMonitorIdle(mon, false)

	if !enabled {
		return nil
	}

	if im.notifier == nil || im.seat == nil {
		return fmt.Errorf("idle_notify not supported by compositor")
	}

	var notif *ext_idle_notify_v1.ExtIdleNotificationV1
	var err error
	for attempt := 0; attempt < 2; attempt++ {
		if im.notifier == nil || im.seat == nil {
			err = fmt.Errorf("idle_notify not supported by compositor")
			break
		}
		im.wlMu.Lock()
		if respectInhibitors {
			notif, err = im.notifier.GetIdleNotification(timeoutMs, im.seat)
		} else {
			notif, err = im.notifier.GetInputIdleNotification(timeoutMs, im.seat)
		}
		if err == nil {
			notif.SetIdledHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1IdledEvent) {
				im.setMonitorIdle(mon, true)
			})
			notif.SetResumedHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1ResumedEvent) {
				im.setMonitorIdle(mon, false)
			})
		}
		im.wlMu.Unlock()
		if err == nil {
			break
		}
		if !isBrokenPipeErr(err) || attempt == 1 {
			break
		}
		if rerr := im.connectWayland(); rerr != nil {
			err = fmt.Errorf("wayland reconnect failed: %w (original: %v)", rerr, err)
			break
		}
	}
	if err != nil {
		return err
	}

	im.mu.Lock()
	if mon.deleted {
		im.mu.Unlock()
		im.wlMu.Lock()
		notif.Destroy()
		im.wlMu.Unlock()
		return fmt.Errorf("idle monitor destroyed")
	}
	mon.notification = notif
	im.mu.Unlock()
	return nil
}

func (im *IdleManager) setMonitorIdle(mon *idleMonitor, isIdle bool) {
	im.mu.Lock()
	if mon.deleted {
		im.mu.Unlock()
		return
	}
	if mon.isIdle == isIdle {
		im.mu.Unlock()
		return
	}
	mon.isIdle = isIdle
	cb := im.onIdleMonitorChanged
	id := mon.id
	im.mu.Unlock()

	if cb != nil {
		cb(id, isIdle)
	}
}

func (im *IdleManager) CreateIdleInhibitor(enabled bool) (IdleInhibitorState, error) {
	im.mu.Lock()
	im.nextInhibitorID++
	id := im.nextInhibitorID
	inh := &idleInhibitor{id: id}
	im.inhibitors[id] = inh
	if enabled {
		if err := im.setInhibitorEnabledLocked(inh, true); err != nil {
			delete(im.inhibitors, id)
			im.mu.Unlock()
			return IdleInhibitorState{}, err
		}
		inh.enabled = true
	}
	state := IdleInhibitorState{ID: id, Enabled: inh.enabled}
	im.mu.Unlock()
	return state, nil
}

func (im *IdleManager) SetIdleInhibitorEnabled(id uint32, enabled bool) (IdleInhibitorState, error) {
	im.mu.Lock()
	inh := im.inhibitors[id]
	if inh == nil || inh.deleted {
		im.mu.Unlock()
		return IdleInhibitorState{}, fmt.Errorf("idle inhibitor not found")
	}
	if inh.enabled == enabled {
		state := IdleInhibitorState{ID: id, Enabled: inh.enabled}
		im.mu.Unlock()
		return state, nil
	}
	if err := im.setInhibitorEnabledLocked(inh, enabled); err != nil {
		im.mu.Unlock()
		return IdleInhibitorState{}, err
	}
	inh.enabled = enabled
	state := IdleInhibitorState{ID: id, Enabled: inh.enabled}
	im.mu.Unlock()
	return state, nil
}

func (im *IdleManager) GetIdleInhibitor(id uint32) (IdleInhibitorState, error) {
	im.mu.Lock()
	inh := im.inhibitors[id]
	if inh == nil || inh.deleted {
		im.mu.Unlock()
		return IdleInhibitorState{}, fmt.Errorf("idle inhibitor not found")
	}
	state := IdleInhibitorState{ID: id, Enabled: inh.enabled}
	im.mu.Unlock()
	return state, nil
}

func (im *IdleManager) DestroyIdleInhibitor(id uint32) error {
	im.mu.Lock()
	inh := im.inhibitors[id]
	if inh == nil || inh.deleted {
		im.mu.Unlock()
		return fmt.Errorf("idle inhibitor not found")
	}
	inh.deleted = true
	delete(im.inhibitors, id)
	if im.legacyInhibitorID == id {
		im.legacyInhibitorID = 0
	}
	if err := im.setInhibitorEnabledLocked(inh, false); err != nil {
		im.mu.Unlock()
		return err
	}
	im.mu.Unlock()
	return nil
}

// destroyInhibitorSurfaceState tears down the visible surface state
// attached to an inhibitor. Callers must hold im.wlMu.
