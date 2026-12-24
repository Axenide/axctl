package niri

import (
	"encoding/json"
	"fmt"
	"time"
)

func (n *Niri) SetFullscreen(id string, state bool) error {
	targetID := id
	if targetID == "" {
		var err error
		targetID, err = n.ActiveWindow()
		if err != nil {
			return err
		}
		if targetID == "" {
			return nil
		}
	}

	current, err := n.windowIsFullscreen(targetID)
	if err != nil {
		return err
	}
	if current == state {
		return nil
	}

	v, err := parseUint64ID(targetID)
	if err != nil {
		return err
	}
	return n.requestAction(map[string]interface{}{
		"FullscreenWindow": map[string]interface{}{"id": v},
	})
}

func (n *Niri) windowIsFullscreen(id string) (bool, error) {
	target, err := parseUint64ID(id)
	if err != nil {
		return false, err
	}
	windows, err := n.rawWindows()
	if err != nil {
		return false, err
	}
	for _, w := range windows {
		if w.ID != target {
			continue
		}
		wsOutput := make(map[string]string)
		if workspaces, werr := n.rawWorkspaces(); werr == nil {
			for _, ws := range workspaces {
				if ws.Output != nil {
					wsOutput[fmt.Sprintf("%d", ws.ID)] = *ws.Output
				}
			}
		}
		return niriWindowIsFullscreen(w, wsOutput, n.outputLogicalSizes()), nil
	}
	return false, fmt.Errorf("window %s not found", id)
}

func niriWindowIsFullscreen(w niriWindow, wsOutput map[string]string, sizes map[string][2]int) bool {
	if w.Layout == nil || w.Layout.WindowSize == nil {
		return false
	}
	wsID := ""
	if w.WorkspaceID != nil {
		wsID = fmt.Sprintf("%d", *w.WorkspaceID)
	}
	output, ok := wsOutput[wsID]
	if !ok {
		return false
	}
	size, ok := sizes[output]
	if !ok {
		return false
	}
	return (*w.Layout.WindowSize)[0] == size[0] && (*w.Layout.WindowSize)[1] == size[1]
}

func (n *Niri) rememberWindowSizes(windows []niriWindow) {
	n.fsMu.Lock()
	defer n.fsMu.Unlock()
	for _, w := range windows {
		if w.Layout != nil && w.Layout.WindowSize != nil {
			n.fsSizes[w.ID] = *w.Layout.WindowSize
		}
	}
}

func (n *Niri) forgetWindowSize(id uint64) {
	n.fsMu.Lock()
	delete(n.fsSizes, id)
	n.fsMu.Unlock()
}

// detectFullscreenTransition reports whether a window just entered or left
// fullscreen, inferred from its layout size crossing the logical size of any
// output. Only transitions emit events so routine resizes and scrolling do
// not trigger cache refreshes.
func (n *Niri) detectFullscreenTransition(id uint64, size [2]int) bool {
	outputs := n.eventOutputSizes()
	n.fsMu.Lock()
	defer n.fsMu.Unlock()
	prev, known := n.fsSizes[id]
	n.fsSizes[id] = size
	if !known || prev == size || len(outputs) == 0 {
		return false
	}
	return sizeMatchesAnyOutput(prev, outputs) != sizeMatchesAnyOutput(size, outputs)
}

func sizeMatchesAnyOutput(size [2]int, outputs map[string][2]int) bool {
	for _, o := range outputs {
		if size == o {
			return true
		}
	}
	return false
}

func (n *Niri) cachedOutputSizes() map[string][2]int {
	n.fsMu.Lock()
	fresh := n.fsOutputs != nil && time.Since(n.fsOutputsAt) < outputSizeCacheTTL
	outputs := n.fsOutputs
	n.fsMu.Unlock()
	if fresh {
		return outputs
	}
	sizes := n.outputLogicalSizes()
	n.storeOutputSizes(sizes)
	if sizes == nil {
		return outputs
	}
	return sizes
}

func (n *Niri) storeOutputSizes(sizes map[string][2]int) {
	if sizes == nil {
		return
	}
	n.fsMu.Lock()
	n.fsOutputs = sizes
	n.fsOutputsAt = time.Now()
	n.fsMu.Unlock()
}

// eventOutputSizes is the non-blocking variant for event handlers: it only
// reads the cache (kicking off a background refresh when stale) so the
// event stream goroutine never waits on a socket round-trip.
func (n *Niri) eventOutputSizes() map[string][2]int {
	n.fsMu.Lock()
	fresh := n.fsOutputs != nil && time.Since(n.fsOutputsAt) < outputSizeCacheTTL
	outputs := n.fsOutputs
	n.fsMu.Unlock()
	if !fresh {
		n.refreshStateMapsAsync()
	}
	return outputs
}

// eventWorkspaceOutputMap is the non-blocking workspace->output variant of
// workspaceOutputMap for use inside event handlers.
func (n *Niri) eventWorkspaceOutputMap() map[string]string {
	n.fsMu.Lock()
	fresh := n.wsOutputs != nil && time.Since(n.wsOutputsAt) < outputSizeCacheTTL
	outputs := n.wsOutputs
	n.fsMu.Unlock()
	if !fresh {
		n.refreshStateMapsAsync()
	}
	return outputs
}

// refreshStateMapsAsync refreshes the workspace->output map and the output
// logical sizes in the background, deduplicated with a flag so event
// bursts cannot pile up goroutines.
func (n *Niri) refreshStateMapsAsync() {
	if !n.mapsRefreshing.CompareAndSwap(false, true) {
		return
	}
	go func() {
		defer n.mapsRefreshing.Store(false)
		workspaces, err := n.rawWorkspaces()
		sizes := n.outputLogicalSizes()
		n.fsMu.Lock()
		if err == nil {
			m := make(map[string]string, len(workspaces))
			for _, ws := range workspaces {
				if ws.Output != nil {
					m[fmt.Sprintf("%d", ws.ID)] = *ws.Output
				}
			}
			n.wsOutputs = m
			n.wsOutputsAt = time.Now()
		}
		if sizes != nil {
			n.fsOutputs = sizes
			n.fsOutputsAt = time.Now()
		}
		n.fsMu.Unlock()
	}()
}

// workspaceOutputMap maps workspace id -> output name, TTL-cached so event
// handlers can enrich windows with monitor metadata without a request per
// event. Stale on failure; refreshed on the next successful call.
func (n *Niri) workspaceOutputMap() map[string]string {
	n.fsMu.Lock()
	fresh := n.wsOutputs != nil && time.Since(n.wsOutputsAt) < outputSizeCacheTTL
	outputs := n.wsOutputs
	n.fsMu.Unlock()
	if fresh {
		return outputs
	}
	workspaces, err := n.rawWorkspaces()
	if err != nil {
		return outputs
	}
	m := make(map[string]string, len(workspaces))
	for _, ws := range workspaces {
		if ws.Output != nil {
			m[fmt.Sprintf("%d", ws.ID)] = *ws.Output
		}
	}
	n.fsMu.Lock()
	n.wsOutputs = m
	n.wsOutputsAt = time.Now()
	n.fsMu.Unlock()
	return m
}

// outputLogicalSizes returns output name -> [width, height] in logical
// pixels. Failures degrade gracefully to an empty map (no window is then
// considered fullscreen).
func (n *Niri) outputLogicalSizes() map[string][2]int {
	raw, err := n.requestRaw("Outputs")
	if err != nil {
		return nil
	}
	variant, err := unwrapVariant(raw, "Outputs")
	if err != nil {
		return nil
	}
	var outputs map[string]niriOutput
	if err := json.Unmarshal(variant, &outputs); err != nil {
		return nil
	}
	sizes := make(map[string][2]int, len(outputs))
	for name, o := range outputs {
		if o.Logical == nil {
			continue
		}
		sizes[name] = [2]int{int(o.Logical.Width), int(o.Logical.Height)}
	}
	return sizes
}

func (n *Niri) rawWindows() ([]niriWindow, error) {
	raw, err := n.requestRaw("Windows")
	if err != nil {
		return nil, err
	}
	variant, err := unwrapVariant(raw, "Windows")
	if err != nil {
		return nil, err
	}
	var windows []niriWindow
	if err := json.Unmarshal(variant, &windows); err != nil {
		return nil, err
	}
	return windows, nil
}

// SetMaximized toggles niri's MaximizeWindowToEdges action. niri provides no
// IPC flag to query the maximized state, so the request is a blind toggle,
// mirroring how the compositor exposes the action itself.
func (n *Niri) SetMaximized(id string, state bool) error {
	targetID := id
	if targetID == "" {
		var err error
		targetID, err = n.ActiveWindow()
		if err != nil {
			return err
		}
		if targetID == "" {
			return nil
		}
	}

	v, err := parseUint64ID(targetID)
	if err != nil {
		return err
	}
	return n.requestAction(map[string]interface{}{
		"MaximizeWindowToEdges": map[string]interface{}{"id": v},
	})
}

// SetFakeFullscreen toggles niri's ToggleWindowedFullscreen action: the
// client believes it is fullscreen while the window keeps its current size.
// There is no IPC flag to query the windowed-fullscreen state, so the
// request is a blind toggle.
func (n *Niri) SetFakeFullscreen(id string, state bool) error {
	targetID := id
	if targetID == "" {
		var err error
		targetID, err = n.ActiveWindow()
		if err != nil {
			return err
		}
		if targetID == "" {
			return nil
		}
	}

	v, err := parseUint64ID(targetID)
	if err != nil {
		return err
	}
	return n.requestAction(map[string]interface{}{
		"ToggleWindowedFullscreen": map[string]interface{}{"id": v},
	})
}
