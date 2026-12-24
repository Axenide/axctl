package tray

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/godbus/dbus/v5"
)

func (s *Service) watchItem(ref ItemRef) error {
	conn := s.conn
	if conn == nil {
		return fmt.Errorf("tray watcher is not connected")
	}
	return conn.AddMatchSignal(
		dbus.WithMatchSender(ref.Owner),
		dbus.WithMatchObjectPath(ref.Path),
		dbus.WithMatchInterface(itemInterface),
	)
}

func (s *Service) signalLoop(ch chan *dbus.Signal) {
	for {
		select {
		case <-s.stop:
			return
		case signal, ok := <-ch:
			if !ok {
				return
			}
			if signal == nil {
				continue
			}
			if signal.Name == "org.freedesktop.DBus.NameOwnerChanged" && len(signal.Body) >= 3 {
				name, _ := signal.Body[0].(string)
				owner, _ := signal.Body[1].(string)
				newOwner, _ := signal.Body[2].(string)
				if name == watcherName {
					s.handleWatcherOwnerChanged(newOwner)
					continue
				}
				if strings.HasPrefix(name, ":") && owner != "" && newOwner == "" {
					s.removeOwner(name)
				}
				continue
			}
			if signal.Name == watcherInterface+".StatusNotifierItemRegistered" && len(signal.Body) > 0 {
				address, _ := signal.Body[0].(string)
				if s.isExistingWatcherSignal(signal.Sender) {
					s.trackExistingItem(address)
				}
				continue
			}
			if signal.Name == watcherInterface+".StatusNotifierItemUnregistered" && len(signal.Body) > 0 {
				address, _ := signal.Body[0].(string)
				if s.isExistingWatcherSignal(signal.Sender) {
					s.removeExistingItem(address)
				}
				continue
			}
			switch signal.Name {
			case itemInterface + ".NewTitle", itemInterface + ".NewIcon", itemInterface + ".NewIconThemePath",
				itemInterface + ".NewAttentionIcon", itemInterface + ".NewOverlayIcon", itemInterface + ".NewToolTip",
				itemInterface + ".NewStatus", itemInterface + ".NewMenu", itemInterface + ".NewItemIsMenu":
				id := itemID(ItemRef{Service: signal.Sender, Path: signal.Path})
				s.mu.RLock()
				if _, exists := s.refs[id]; !exists {
					id = ""
					for candidate, ref := range s.refs {
						if ref.Path == signal.Path && ref.Owner == signal.Sender {
							id = candidate
							break
						}
					}
				}
				s.mu.RUnlock()
				if id != "" {
					_ = s.refreshItem(id)
					s.publish(Event{Type: "changed", Items: s.List()})
				}
			}
		}
	}
}

func (s *Service) isExistingWatcherSignal(sender string) bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return !s.ownsWatcher && sender != "" && sender == s.watcherOwner
}

func (s *Service) handleWatcherOwnerChanged(newOwner string) {
	s.mu.RLock()
	conn := s.conn
	currentOwner := s.watcherOwner
	ownsWatcher := s.ownsWatcher
	closed := s.closed
	s.mu.RUnlock()
	if conn == nil || closed {
		return
	}
	self := string(conn.Names()[0])
	if newOwner == self {
		if ownsWatcher && currentOwner == self {
			return
		}
		if currentOwner != "" && currentOwner != self {
			_ = conn.RemoveMatchSignal(
				dbus.WithMatchSender(currentOwner),
				dbus.WithMatchObjectPath(watcherPath),
				dbus.WithMatchInterface(watcherInterface),
			)
		}
		s.mu.Lock()
		s.ownsWatcher = true
		s.watcherOwner = self
		s.status = "available"
		s.mu.Unlock()
		s.registerAsHost(watcherName)
		s.updateWatcherProperties(s.registeredItems())
		for _, address := range s.registeredItems() {
			_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierItemRegistered", address)
		}
		s.restoreItems()
		return
	}
	if newOwner == "" {
		reply, err := conn.RequestName(watcherName, dbus.NameFlagDoNotQueue)
		if err == nil && reply == dbus.RequestNameReplyPrimaryOwner {
			s.handleWatcherOwnerChanged(self)
			return
		}
		if err != nil {
			fmt.Fprintf(os.Stderr, "[tray] acquire watcher name: %v\n", err)
		}
		newOwner, err = s.nameOwner(watcherName)
		if err != nil {
			return
		}
	}
	if newOwner == "" {
		return
	}
	if currentOwner != "" && currentOwner != self && currentOwner != newOwner {
		_ = conn.RemoveMatchSignal(
			dbus.WithMatchSender(currentOwner),
			dbus.WithMatchObjectPath(watcherPath),
			dbus.WithMatchInterface(watcherInterface),
		)
	}
	if err := s.watchWatcher(newOwner); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] watch existing watcher: %v\n", err)
	}
	s.mu.Lock()
	s.ownsWatcher = false
	s.watcherOwner = newOwner
	s.status = "available"
	s.mu.Unlock()
	s.registerAsHost(newOwner)
	s.syncWatcherItems(newOwner)
}

func (s *Service) removeExistingItem(address string) {
	service, path, err := itemAddressParts(address)
	if err != nil {
		return
	}
	id := service + string(path)
	s.mu.RLock()
	if _, exists := s.refs[id]; !exists {
		for candidate, ref := range s.refs {
			if ref.Path == path && (ref.Service == service || ref.Owner == service) {
				id = candidate
				break
			}
		}
	}
	_, exists := s.refs[id]
	s.mu.RUnlock()
	if exists {
		s.removeItem(id, true)
	}
}

func (s *Service) refreshItem(id string) error {
	s.mu.RLock()
	ref, exists := s.refs[id]
	conn := s.conn
	s.mu.RUnlock()
	if !exists || conn == nil {
		return fmt.Errorf("tray item %q not found", id)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	var values map[string]dbus.Variant
	if err := conn.Object(ref.Service, ref.Path).CallWithContext(ctx, "org.freedesktop.DBus.Properties.GetAll", 0, itemInterface).Store(&values); err != nil {
		return err
	}
	item := Item{
		ID:         id,
		Service:    ref.Service,
		ObjectPath: string(ref.Path),
		Category:   variantString(values["Category"], "ApplicationStatus"),
		Title:      variantString(values["Title"], ""),
		Status:     variantString(values["Status"], "Active"),
		IconName:   variantString(values["IconName"], ""),
		Menu:       variantObjectPath(values["Menu"]),
		ItemIsMenu: variantBool(values["ItemIsMenu"]),
	}
	if filepath.IsAbs(item.IconName) {
		item.IconPath = item.IconName
	} else {
		item.IconPath = resolveThemeIcon(variantString(values["IconThemePath"], ""), item.IconName)
	}
	if tooltipValue, ok := values["ToolTip"]; ok {
		var tip tooltip
		if tooltipValue.Store(&tip) == nil {
			item.ToolTipTitle = tip.Title
			item.ToolTip = tip.Text
			if item.IconName == "" {
				item.IconName = tip.IconName
			}
			if item.IconName == "" && len(tip.IconData) > 0 {
				item.IconPath, _ = s.savePixmap(tip.IconData)
			}
		}
	}
	if item.IconName == "" {
		if path, err := s.savePixmapVariant(values["IconPixmap"]); err == nil {
			item.IconPath = path
		}
	}
	if item.IconPath == "" && item.IconName != "" && filepath.IsAbs(item.IconName) {
		item.IconPath = item.IconName
	}
	if item.Title == "" {
		item.Title = variantString(values["Id"], id)
	}
	s.mu.Lock()
	if _, exists := s.refs[id]; !exists {
		s.mu.Unlock()
		return fmt.Errorf("tray item %q was removed", id)
	}
	s.items[id] = item
	s.mu.Unlock()
	return nil
}
