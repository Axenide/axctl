package tray

import (
	"bytes"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"os"
	"path/filepath"
	"sort"
	"strings"

	"github.com/godbus/dbus/v5"
)

func (s *Service) savePixmapVariant(value dbus.Variant) (string, error) {
	var pixmaps []IconPixmap
	if err := value.Store(&pixmaps); err != nil {
		return "", err
	}
	return s.savePixmap(pixmaps)
}

func (s *Service) savePixmap(pixmaps []IconPixmap) (string, error) {
	if len(pixmaps) == 0 {
		return "", fmt.Errorf("no icon pixmaps")
	}
	sort.SliceStable(pixmaps, func(i, j int) bool {
		return pixmaps[i].Width*pixmaps[i].Height > pixmaps[j].Width*pixmaps[j].Height
	})
	pixmap := pixmaps[0]
	if pixmap.Width < 1 || pixmap.Height < 1 || pixmap.Width > 2048 || pixmap.Height > 2048 || int64(pixmap.Width)*int64(pixmap.Height)*4 > 16*1024*1024 || len(pixmap.Data) < int(pixmap.Width*pixmap.Height*4) {
		return "", fmt.Errorf("invalid icon pixmap dimensions")
	}
	img := image.NewNRGBA(image.Rect(0, 0, int(pixmap.Width), int(pixmap.Height)))
	for y := 0; y < int(pixmap.Height); y++ {
		for x := 0; x < int(pixmap.Width); x++ {
			offset := (y*int(pixmap.Width) + x) * 4
			img.SetNRGBA(x, y, color.NRGBA{A: pixmap.Data[offset], R: pixmap.Data[offset+1], G: pixmap.Data[offset+2], B: pixmap.Data[offset+3]})
		}
	}
	var buffer bytes.Buffer
	if err := png.Encode(&buffer, img); err != nil {
		return "", err
	}
	content := buffer.Bytes()
	hash := sha256.Sum256(content)
	if err := os.MkdirAll(s.cacheDir, 0o700); err != nil {
		return "", err
	}
	path := filepath.Join(s.cacheDir, hex.EncodeToString(hash[:])+".png")
	if err := os.WriteFile(path, content, 0o600); err != nil {
		return "", err
	}
	return path, nil
}

func (s *Service) menuChildren(children []dbus.Variant) []MenuItem {
	result := make([]MenuItem, 0, len(children))
	for _, childVariant := range children {
		var child menuNode
		if err := childVariant.Store(&child); err != nil {
			continue
		}
		item := menuNodeToItem(child)
		item.Children = s.menuChildren(child.Children)
		if item.Visible {
			result = append(result, item)
		}
	}
	return result
}

func menuNodeToItem(node menuNode) MenuItem {
	item := MenuItem{ID: node.ID, Enabled: true, Visible: true}
	item.Label = variantString(node.Properties["label"], "")
	item.Enabled = variantBoolDefault(node.Properties["enabled"], true)
	item.Visible = variantBoolDefault(node.Properties["visible"], true)
	item.IconName = variantString(node.Properties["icon-name"], "")
	item.IconData, _ = variantBytes(node.Properties["icon-data"])
	item.Type = variantString(node.Properties["type"], "")
	item.ToggleType = variantString(node.Properties["toggle-type"], "")
	item.ToggleState = variantInt32(node.Properties["toggle-state"])
	return item
}

func (s *Service) removeItem(id string, emit bool) {
	s.mu.Lock()
	ref, exists := s.refs[id]
	if !exists {
		s.mu.Unlock()
		return
	}
	delete(s.refs, id)
	delete(s.items, id)
	conn := s.conn
	items := s.registeredItemsLocked()
	s.mu.Unlock()
	if conn != nil {
		_ = conn.RemoveMatchSignal(dbus.WithMatchSender(ref.Owner), dbus.WithMatchObjectPath(ref.Path), dbus.WithMatchInterface(itemInterface))
		if emit {
			_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierItemUnregistered", itemAddress(ref))
		}
	}
	s.updateWatcherProperties(items)
	if emit {
		s.publish(Event{Type: "removed", ID: id})
		if err := s.persistRefs(); err != nil {
			fmt.Fprintf(os.Stderr, "[tray] persist registrations: %v\n", err)
		}
	}
}

func (s *Service) removeOwner(owner string) {
	s.mu.RLock()
	ids := make([]string, 0)
	for id, ref := range s.refs {
		if ref.Owner == owner {
			ids = append(ids, id)
		}
	}
	s.mu.RUnlock()
	for _, id := range ids {
		s.removeItem(id, true)
	}
	s.mu.Lock()
	delete(s.hosts, owner)
	last := len(s.hosts) == 0
	conn := s.conn
	s.mu.Unlock()
	s.updateHostRegisteredProperty()
	if last && conn != nil {
		_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierHostUnregistered")
	}
}

func (s *Service) registeredItemsLocked() []string {
	items := make([]string, 0, len(s.refs))
	for _, ref := range s.refs {
		items = append(items, itemAddress(ref))
	}
	sort.Strings(items)
	return items
}

func (s *Service) updateWatcherProperties(items []string) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if props := s.properties; props != nil && !s.closed {
		props.SetMust(watcherInterface, "RegisteredStatusNotifierItems", items)
	}
}

func (s *Service) updateHostRegisteredProperty() {
	s.mu.RLock()
	defer s.mu.RUnlock()
	if props := s.properties; props != nil && !s.closed {
		props.SetMust(watcherInterface, "IsStatusNotifierHostRegistered", true)
	}
}

func (s *Service) publish(event Event) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for listener := range s.listeners {
		select {
		case listener <- event:
		default:
			close(listener)
			delete(s.listeners, listener)
		}
	}
}

func (s *Service) setStatus(status string) {
	s.mu.Lock()
	s.status = status
	s.mu.Unlock()
}

func itemID(ref ItemRef) string {
	return string(ref.Service) + string(ref.Path)
}

func itemAddress(ref ItemRef) string {
	return ref.Service + string(ref.Path)
}

func dbusNameValid(name string) bool {
	if strings.HasPrefix(name, ":") {
		name = strings.TrimPrefix(name, ":")
	}
	parts := strings.Split(name, ".")
	if len(parts) < 2 {
		return false
	}
	for _, part := range parts {
		if part == "" {
			return false
		}
		for _, char := range part {
			if !(char >= 'a' && char <= 'z' || char >= 'A' && char <= 'Z' || char >= '0' && char <= '9' || char == '_' || char == '-') {
				return false
			}
		}
	}
	return true
}

func variantString(value dbus.Variant, fallback string) string {
	if result, ok := value.Value().(string); ok {
		return result
	}
	return fallback
}

func variantObjectPath(value dbus.Variant) string {
	if result, ok := value.Value().(dbus.ObjectPath); ok {
		return string(result)
	}
	return ""
}

func variantBool(value dbus.Variant) bool {
	result, _ := value.Value().(bool)
	return result
}

func variantBoolDefault(value dbus.Variant, fallback bool) bool {
	result, ok := value.Value().(bool)
	if !ok {
		return fallback
	}
	return result
}

func variantInt32(value dbus.Variant) int32 {
	if result, ok := value.Value().(int32); ok {
		return result
	}
	return 0
}

func variantBytes(value dbus.Variant) (string, error) {
	data, ok := value.Value().([]byte)
	if !ok {
		return "", fmt.Errorf("invalid menu icon data")
	}
	if len(data) == 0 || len(data) > 4*1024*1024 {
		return "", fmt.Errorf("invalid menu icon size")
	}
	return "data:image/png;base64," + base64.StdEncoding.EncodeToString(data), nil
}
