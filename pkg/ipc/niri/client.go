package niri

import (
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"time"

	"axctl/pkg/ipc"
)

type Niri struct {
	socketPath string
	mu         sync.Mutex

	fsMu        sync.Mutex
	fsSizes     map[uint64][2]int
	fsOutputs   map[string][2]int
	fsOutputsAt time.Time

	wsOutputs   map[string]string
	wsOutputsAt time.Time

	mapsRefreshing atomic.Bool
}

const outputSizeCacheTTL = 5 * time.Second

func (n *Niri) BackendName() string { return "niri" }

func (n *Niri) ConfigGenerators() (ipc.ConfigGenerator, ipc.LuaConfigGenerator) {
	return NewGenerator(), nil
}

var _ ipc.BackendDescriptor = (*Niri)(nil)

func New() (*Niri, error) {
	path := os.Getenv("NIRI_SOCKET")
	if path == "" {
		// niri may not export NIRI_SOCKET to processes started outside its
		// session (systemd units, daemons). Discover the running instance's
		// socket by globbing the runtime dir; real sockets are named
		// niri.<wayland-display>.<pid>.sock.
		matches, err := filepath.Glob(filepath.Join(os.Getenv("XDG_RUNTIME_DIR"), "niri*.sock"))
		if err != nil || len(matches) == 0 {
			return nil, fmt.Errorf("NIRI_SOCKET not set and no niri socket found in XDG_RUNTIME_DIR")
		}
		path = matches[0]
	}
	return &Niri{socketPath: path, fsSizes: make(map[uint64][2]int)}, nil
}
