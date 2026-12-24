package idle

import (
	"context"
	"fmt"
	"os/exec"
)

func (im *IdleManager) InhibitSystem(on bool) error {
	im.mu.Lock()
	defer im.mu.Unlock()

	if im.systemInhibitor.enabled == on {
		return nil
	}

	if on {
		if im.systemInhibitor.cmd != nil {
			return nil
		}

		ctx, cancel := context.WithCancel(context.Background())
		cmd := exec.CommandContext(ctx, "systemd-inhibit",
			"--what=sleep:idle",
			"--who=axctl",
			"--why=IPC daemon running",
			"--mode=block",
			"sleep",
			"infinity",
		)
		cmd.Stdout = nil
		cmd.Stderr = nil

		if err := cmd.Start(); err != nil {
			cancel()
			return fmt.Errorf("failed to start systemd-inhibit: %w", err)
		}

		im.systemInhibitor.cmd = cmd
		im.systemInhibitor.ctx = ctx
		im.systemInhibitor.cancel = cancel
		im.systemInhibitor.enabled = true
		return nil
	}

	if im.systemInhibitor.cancel != nil {
		im.systemInhibitor.cancel()
		im.systemInhibitor.cancel = nil
	}
	if im.systemInhibitor.cmd != nil {
		im.systemInhibitor.cmd.Process.Kill()
		im.systemInhibitor.cmd.Wait()
		im.systemInhibitor.cmd = nil
	}
	im.systemInhibitor.ctx = nil
	im.systemInhibitor.enabled = false
	return nil
}

func (im *IdleManager) IsSystemInhibited() bool {
	im.mu.Lock()
	defer im.mu.Unlock()
	return im.systemInhibitor.enabled
}

// MediaInhibitorCheck checks for active audio/sink-inputs via PulseAudio/PipeWire.
// Returns a map with media info and count of active media streams.
func (im *IdleManager) MediaInhibitorCheck() (map[string]interface{}, error) {
	result := make(map[string]interface{})

	count, apps := checkMediaApps()
	result["count"] = count
	result["apps"] = apps

	return result, nil
}
