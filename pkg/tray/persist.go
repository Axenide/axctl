package tray

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"time"

	"github.com/godbus/dbus/v5"
)

func (s *Service) Close() error {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	close(s.stop)
	conn := s.conn
	ownsWatcher := s.ownsWatcher
	listeners := make([]chan Event, 0, len(s.listeners))
	for listener := range s.listeners {
		listeners = append(listeners, listener)
		delete(s.listeners, listener)
	}
	s.mu.Unlock()
	for _, listener := range listeners {
		close(listener)
	}
	if conn == nil {
		return nil
	}
	if err := s.persistRefs(); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] persist registrations: %v\n", err)
	}
	if ownsWatcher {
		_, _ = conn.ReleaseName(watcherName)
	}
	return conn.Close()
}

func (s *Service) restoreItems() {
	data, err := os.ReadFile(s.statePath)
	if err != nil {
		if !os.IsNotExist(err) {
			fmt.Fprintf(os.Stderr, "[tray] read registrations: %v\n", err)
		}
		return
	}
	var refs []ItemRef
	if err := json.Unmarshal(data, &refs); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] decode registrations: %v\n", err)
		return
	}
	for _, ref := range refs {
		s.restoreItem(ref)
	}
	s.updateWatcherProperties(s.registeredItems())
	if err := s.persistRefs(); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] persist registrations: %v\n", err)
	}
}

func (s *Service) restoreItem(ref ItemRef) bool {
	if ref.Service == "" || ref.Owner == "" || !ref.Path.IsValid() || !s.ownerMatches(ref) {
		return false
	}
	id := itemID(ref)
	s.mu.RLock()
	_, exists := s.refs[id]
	s.mu.RUnlock()
	if exists {
		return false
	}
	if err := s.watchItem(ref); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] watch restored item %s: %v\n", id, err)
	}
	s.mu.Lock()
	if _, exists := s.refs[id]; exists {
		s.mu.Unlock()
		return false
	}
	s.refs[id] = ref
	s.mu.Unlock()
	s.updateWatcherProperties(s.registeredItems())
	if conn := s.conn; conn != nil {
		_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierItemRegistered", itemAddress(ref))
	}
	s.refreshItemAsync(id)
	return true
}

func (s *Service) ownerMatches(ref ItemRef) bool {
	conn := s.conn
	if conn == nil {
		return false
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	call := conn.BusObject().CallWithContext(ctx, "org.freedesktop.DBus.GetNameOwner", 0, ref.Service)
	if call.Err != nil {
		return false
	}
	var owner string
	return call.Store(&owner) == nil && owner == ref.Owner
}

func (s *Service) persistRefs() error {
	s.persistMu.Lock()
	defer s.persistMu.Unlock()
	s.mu.RLock()
	refs := make([]ItemRef, 0, len(s.refs))
	for _, ref := range s.refs {
		refs = append(refs, ref)
	}
	s.mu.RUnlock()
	sort.Slice(refs, func(i, j int) bool {
		return itemID(refs[i]) < itemID(refs[j])
	})
	data, err := json.Marshal(refs)
	if err != nil {
		return err
	}
	dir := filepath.Dir(s.statePath)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return err
	}
	temp, err := os.CreateTemp(dir, ".tray-items-*.tmp")
	if err != nil {
		return err
	}
	tempPath := temp.Name()
	defer os.Remove(tempPath)
	if _, err := temp.Write(data); err != nil {
		_ = temp.Close()
		return err
	}
	if err := temp.Sync(); err != nil {
		_ = temp.Close()
		return err
	}
	if err := temp.Close(); err != nil {
		return err
	}
	return os.Rename(tempPath, s.statePath)
}
