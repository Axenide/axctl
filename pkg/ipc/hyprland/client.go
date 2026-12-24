package hyprland

import (
	"fmt"
	"os"
	"sync"

	"axctl/pkg/ipc"
)

type Hyprland struct {
	signature         string
	mu                sync.Mutex
	versionMu         sync.Mutex
	versionKnown      bool
	useLuaDispatch    bool
	addressWorkspaces bool
}

func (h *Hyprland) BackendName() string { return "hyprland" }

func (h *Hyprland) ConfigGenerators() (ipc.ConfigGenerator, ipc.LuaConfigGenerator) {
	return NewGenerator(), NewLuaGenerator()
}

var _ ipc.BackendDescriptor = (*Hyprland)(nil)

func New() (*Hyprland, error) {
	sig := os.Getenv("HYPRLAND_INSTANCE_SIGNATURE")
	if sig == "" {
		return nil, fmt.Errorf("HYPRLAND_INSTANCE_SIGNATURE not set")
	}
	return &Hyprland{signature: sig}, nil
}
