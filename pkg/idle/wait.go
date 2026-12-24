package idle

import (
	"fmt"
	"time"

	"axctl/pkg/ipc/wayland/client"
	"axctl/pkg/ipc/wayland/ext_idle_notify_v1"
)

func (im *IdleManager) Inhibit(on bool) error {
	im.mu.Lock()
	defer im.mu.Unlock()

	if im.legacyInhibitorID == 0 {
		im.nextInhibitorID++
		im.legacyInhibitorID = im.nextInhibitorID
		im.inhibitors[im.legacyInhibitorID] = &idleInhibitor{id: im.legacyInhibitorID}
	}

	inh := im.inhibitors[im.legacyInhibitorID]
	if inh == nil {
		return fmt.Errorf("idle inhibitor not initialized")
	}

	if inh.enabled == on {
		return nil
	}

	if err := im.setInhibitorEnabledLocked(inh, on); err != nil {
		return err
	}
	inh.enabled = on
	return nil
}

func (im *IdleManager) waitIdleInternal(timeoutMs uint32, inputOnly bool) error {
	if im.notifier == nil || im.seat == nil {
		return fmt.Errorf("idle_notify not supported by compositor")
	}

	ch := make(chan struct{}, 1)

	im.wlMu.Lock()
	var notif *ext_idle_notify_v1.ExtIdleNotificationV1
	var err error
	if inputOnly {
		notif, err = im.notifier.GetInputIdleNotification(timeoutMs, im.seat)
	} else {
		notif, err = im.notifier.GetIdleNotification(timeoutMs, im.seat)
	}

	if err == nil {
		notif.SetIdledHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1IdledEvent) {
			select {
			case ch <- struct{}{}:
			default:
			}
		})
	}
	im.wlMu.Unlock()

	if err != nil {
		return err
	}

	defer func() {
		im.wlMu.Lock()
		notif.Destroy()
		im.wlMu.Unlock()
	}()

	<-ch
	return nil
}

func (im *IdleManager) WaitIdle(timeoutMs uint32) error {
	return im.waitIdleInternal(timeoutMs, false)
}

func (im *IdleManager) waitResumeInternal(timeoutMs uint32, inputOnly bool) error {
	if im.notifier == nil || im.seat == nil {
		return fmt.Errorf("idle_notify not supported by compositor")
	}

	ch := make(chan struct{}, 1)

	im.wlMu.Lock()
	var notif *ext_idle_notify_v1.ExtIdleNotificationV1
	var err error
	if inputOnly {
		notif, err = im.notifier.GetInputIdleNotification(timeoutMs, im.seat)
	} else {
		notif, err = im.notifier.GetIdleNotification(timeoutMs, im.seat)
	}

	if err != nil {
		im.wlMu.Unlock()
		return err
	}

	var hasIdled bool
	notif.SetIdledHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1IdledEvent) {
		im.mu.Lock()
		hasIdled = true
		im.mu.Unlock()
	})

	notif.SetResumedHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1ResumedEvent) {
		im.mu.Lock()
		ready := hasIdled
		im.mu.Unlock()
		if ready {
			select {
			case ch <- struct{}{}:
			default:
			}
		}
	})

	callback, err := im.display.Sync()
	if err != nil {
		notif.Destroy()
		im.wlMu.Unlock()
		return err
	}
	done := make(chan struct{})
	callback.SetDoneHandler(func(e client.CallbackDoneEvent) { close(done) })
	im.wlMu.Unlock()

	select {
	case <-done:
	case <-time.After(2 * time.Second):
	}

	defer func() {
		im.wlMu.Lock()
		notif.Destroy()
		im.wlMu.Unlock()
	}()

	<-ch
	return nil
}

func (im *IdleManager) isIdleInternal(timeoutMs uint32, inputOnly bool) (bool, error) {
	if im.notifier == nil || im.seat == nil {
		return false, fmt.Errorf("idle_notify not supported by compositor")
	}

	isIdle := false
	done := make(chan struct{})

	im.wlMu.Lock()
	var notif *ext_idle_notify_v1.ExtIdleNotificationV1
	var err error
	if inputOnly {
		notif, err = im.notifier.GetInputIdleNotification(timeoutMs, im.seat)
	} else {
		notif, err = im.notifier.GetIdleNotification(timeoutMs, im.seat)
	}
	if err != nil {
		im.wlMu.Unlock()
		return false, err
	}

	// ALWAYS set the handler BEFORE unlocking wlMu, because the background
	// dispatcher might receive the event immediately!
	notif.SetIdledHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1IdledEvent) {
		isIdle = true
	})
	notif.SetResumedHandler(func(e ext_idle_notify_v1.ExtIdleNotificationV1ResumedEvent) {
	})

	// To avoid blocking forever if something goes wrong with Wayland sync
	// we will use a timeout fallback. But normally Sync is instant.
	callback, err := im.display.Sync()
	if err != nil {
		notif.Destroy()
		im.wlMu.Unlock()
		return false, err
	}
	callback.SetDoneHandler(func(e client.CallbackDoneEvent) {
		close(done)
	})
	im.wlMu.Unlock()

	// Wait for the sync callback to finish, or timeout if it deadlocks
	// The background dispatch loop handles events. It will close 'done' when Sync finishes.
	// If the socket was closed, the background loop might exit WITHOUT dispatching our callback!
	select {
	case <-done:
		// Normal completion
	case <-time.After(2 * time.Second):
		// Timeout - the compositor is unresponsive or connection died
		return false, fmt.Errorf("timeout waiting for idle sync callback")
	}

	im.wlMu.Lock()
	notif.Destroy()
	im.wlMu.Unlock()

	return isIdle, nil
}

func (im *IdleManager) IsIdle(timeoutMs uint32) (bool, error) {
	return im.isIdleInternal(timeoutMs, false)
}

func (im *IdleManager) IsInhibited() bool {
	im.mu.Lock()
	defer im.mu.Unlock()
	if im.legacyInhibitorID == 0 {
		return false
	}
	inh := im.inhibitors[im.legacyInhibitorID]
	if inh == nil {
		return false
	}
	return inh.enabled
}

func (im *IdleManager) WaitInputIdle(timeoutMs uint32) error {
	return im.waitIdleInternal(timeoutMs, true)
}

func (im *IdleManager) WaitInputResume(timeoutMs uint32) error {
	return im.waitResumeInternal(timeoutMs, true)
}

func (im *IdleManager) IsInputIdle(timeoutMs uint32) (bool, error) {
	return im.isIdleInternal(timeoutMs, true)
}

func (im *IdleManager) WaitResume(timeoutMs uint32) error {
	return im.waitResumeInternal(timeoutMs, false)
}
