package transport

import (
	"fmt"
	"os"
	"path/filepath"
)

// DefaultSocketPath returns the conventional per-user socket path.
// XDG_RUNTIME_DIR (/run/user/<uid>, mode 0700) keeps the socket out of the
// shared /tmp namespace, where a second local account could squat the path
// and either block the daemon or impersonate it. Tests and operators can
// override the location with AXCTL_SOCKET.
func DefaultSocketPath() string {
	if p := os.Getenv("AXCTL_SOCKET"); p != "" {
		return p
	}
	if runtime := os.Getenv("XDG_RUNTIME_DIR"); runtime != "" {
		return filepath.Join(runtime, "axctl.sock")
	}
	return fmt.Sprintf("/tmp/axctl-%d.sock", os.Getuid())
}
