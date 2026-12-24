package ipc

import (
	"slices"
	"sync"
)

type StateCache struct {
	mu         sync.RWMutex
	windows    []Window
	workspaces []Workspace
	monitors   []Monitor
}

func NewStateCache() *StateCache {
	return &StateCache{
		windows:    []Window{},
		workspaces: []Workspace{},
		monitors:   []Monitor{},
	}
}

func (c *StateCache) AddWindow(w Window) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.windows = append(c.windows, w)
}

func (c *StateCache) RemoveWindow(id string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	newWindows := make([]Window, 0, len(c.windows))
	for _, w := range c.windows {
		if w.ID != id {
			newWindows = append(newWindows, w)
		}
	}
	c.windows = newWindows
}

func (c *StateCache) UpdateWindowTitle(id, title string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, w := range c.windows {
		if w.ID == id {
			c.windows[i].Title = title
			break
		}
	}
}

func (c *StateCache) UpdateWindowWorkspace(id, workspaceID, monitorID string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, w := range c.windows {
		if w.ID == id {
			c.windows[i].WorkspaceID = workspaceID
			if monitorID != "" {
				c.windows[i].MonitorID = monitorID
			}
			break
		}
	}
}

func (c *StateCache) UpdateWindowState(id string, isFullscreen bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, w := range c.windows {
		if w.ID == id {
			c.windows[i].IsFullscreen = isFullscreen
			break
		}
	}
}

func (c *StateCache) SetWindows(w []Window) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.windows = slices.Clone(w)
}

// GetWindows returns a copy: the cache owns its slices, and callers
// (broadcast marshaling, handlers) must not observe or cause races with
// concurrent cache updates.
func (c *StateCache) GetWindows() []Window {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return slices.Clone(c.windows)
}

func (c *StateCache) SetWorkspaces(w []Workspace) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.workspaces = slices.Clone(w)
}

func (c *StateCache) GetWorkspaces() []Workspace {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return slices.Clone(c.workspaces)
}

func (c *StateCache) SetMonitors(m []Monitor) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.monitors = slices.Clone(m)
}

func (c *StateCache) GetMonitors() []Monitor {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return slices.Clone(c.monitors)
}

func (c *StateCache) MarkWindowFocused(id string) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i := range c.windows {
		c.windows[i].IsFocused = (c.windows[i].ID == id)
	}
}

func (c *StateCache) UpdateWindowFloating(id string, floating bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, w := range c.windows {
		if w.ID == id {
			c.windows[i].IsFloating = floating
			break
		}
	}
}

func (c *StateCache) UpdateWindowGeometry(id string, x, y, width, height int) bool {
	c.mu.Lock()
	defer c.mu.Unlock()
	for i, w := range c.windows {
		if w.ID == id {
			c.windows[i].X = x
			c.windows[i].Y = y
			c.windows[i].Width = width
			c.windows[i].Height = height
			return true
		}
	}
	return false
}
