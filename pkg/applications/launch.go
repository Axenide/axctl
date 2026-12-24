package applications

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"time"

	"github.com/fsnotify/fsnotify"
)

func (c *Catalog) Launch(id, actionID string, uris []string) error {
	entry, ok := c.Get(id)
	if !ok {
		entry, ok = c.Resolve(id)
	}
	if !ok {
		return fmt.Errorf("application %q not found", id)
	}
	execLine := entry.Exec
	if actionID != "" {
		found := false
		for _, action := range entry.Actions {
			if action.ID == actionID {
				execLine = action.Exec
				found = true
				break
			}
		}
		if !found {
			return fmt.Errorf("application action %q not found", actionID)
		}
	}
	if entry.DBusActivatable {
		if err := activateDBus(entry, actionID, uris); err == nil {
			return c.RecordUsage(entry.ID)
		} else if execLine == "" {
			return err
		}
	}
	argv, err := expandExec(execLine, entry, uris)
	if err != nil {
		return err
	}
	if len(argv) == 0 {
		return fmt.Errorf("application %q has no executable command", id)
	}
	if entry.Terminal {
		argv, err = terminalCommand(argv)
		if err != nil {
			return err
		}
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if entry.WorkingDirectory != "" {
		cmd.Dir = entry.WorkingDirectory
	}
	cmd.Env = unsetEnv(os.Environ(), "HL_INITIAL_WORKSPACE_TOKEN")
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("launch %s: %w", id, err)
	}
	go cmd.Wait()
	return c.RecordUsage(entry.ID)
}

func (c *Catalog) StartWatching(ctx context.Context, onChange func([]Entry)) error {
	watcher, err := fsnotify.NewWatcher()
	if err != nil {
		return err
	}
	for _, root := range c.dirs {
		_ = filepath.WalkDir(root, func(path string, item fs.DirEntry, walkErr error) error {
			if walkErr != nil || !item.IsDir() {
				return nil
			}
			return watcher.Add(path)
		})
		if _, statErr := os.Stat(root); errors.Is(statErr, os.ErrNotExist) {
			if parent := filepath.Dir(root); parent != root {
				_ = watcher.Add(parent)
			}
		}
	}
	go func() {
		defer watcher.Close()
		var debounce *time.Timer
		var debounceC <-chan time.Time
		refresh := func() {
			if err := c.Refresh(); err == nil && onChange != nil {
				onChange(c.List())
			}
		}
		for {
			select {
			case <-ctx.Done():
				if debounce != nil {
					debounce.Stop()
				}
				return
			case event, ok := <-watcher.Events:
				if !ok {
					return
				}
				if event.Op&fsnotify.Create != 0 {
					if info, statErr := os.Stat(event.Name); statErr == nil && info.IsDir() {
						_ = filepath.WalkDir(event.Name, func(path string, item fs.DirEntry, walkErr error) error {
							if walkErr == nil && item.IsDir() {
								_ = watcher.Add(path)
							}
							return nil
						})
					}
				}
				if debounce == nil {
					debounce = time.NewTimer(150 * time.Millisecond)
				} else {
					if !debounce.Stop() {
						select {
						case <-debounce.C:
						default:
						}
					}
					debounce.Reset(150 * time.Millisecond)
				}
				debounceC = debounce.C
			case <-debounceC:
				debounceC = nil
				refresh()
			case err, ok := <-watcher.Errors:
				if !ok {
					return
				}
				if err != nil {
					fmt.Fprintf(os.Stderr, "[applications] watcher: %v\n", err)
				}
			}
		}
	}()
	return nil
}
