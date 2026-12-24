package tray

import (
	"context"
	"fmt"
	"os"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/godbus/dbus/v5"
)

func (s *Service) Status() string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.status
}

func (s *Service) List() []Item {
	s.mu.RLock()
	defer s.mu.RUnlock()
	result := make([]Item, 0, len(s.items))
	for _, item := range s.items {
		result = append(result, item)
	}
	sort.Slice(result, func(i, j int) bool {
		if result[i].Category != result[j].Category {
			return result[i].Category < result[j].Category
		}
		return result[i].ID < result[j].ID
	})
	return result
}

func (s *Service) registeredItems() []string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.registeredItemsLocked()
}

func (s *Service) Subscribe() (<-chan Event, func()) {
	ch := make(chan Event, 64)
	s.mu.Lock()
	if s.closed {
		close(ch)
		s.mu.Unlock()
		return ch, func() {}
	}
	s.listeners[ch] = struct{}{}
	s.mu.Unlock()
	var once sync.Once
	return ch, func() {
		once.Do(func() {
			s.mu.Lock()
			if _, exists := s.listeners[ch]; exists {
				delete(s.listeners, ch)
				close(ch)
			}
			s.mu.Unlock()
		})
	}
}

func (s *Service) RegisterStatusNotifierItem(sender dbus.Sender, service string) *dbus.Error {
	address := service
	path := dbus.ObjectPath("/StatusNotifierItem")
	if address == "" {
		service = string(sender)
	} else if strings.HasPrefix(address, "/") {
		service = string(sender)
		path = dbus.ObjectPath(address)
	} else if strings.Contains(address, "/") {
		parts := strings.SplitN(address, "/", 2)
		service = parts[0]
		path = dbus.ObjectPath("/" + parts[1])
	}
	if !path.IsValid() || !strings.HasPrefix(service, ":") && !dbusNameValid(service) {
		return dbus.MakeFailedError(fmt.Errorf("invalid status notifier item address"))
	}
	ref := ItemRef{Service: service, Owner: string(sender), Path: path}
	id := itemID(ref)
	s.mu.Lock()
	if _, exists := s.refs[id]; exists {
		s.mu.Unlock()
		return nil
	}
	s.refs[id] = ref
	s.mu.Unlock()
	if err := s.watchItem(ref); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] watch item %s: %v\n", id, err)
	}
	s.updateWatcherProperties(s.registeredItems())
	s.mu.RLock()
	conn := s.conn
	s.mu.RUnlock()
	if conn != nil {
		_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierItemRegistered", itemAddress(ref))
	}
	if err := s.persistRefs(); err != nil {
		fmt.Fprintf(os.Stderr, "[tray] persist registrations: %v\n", err)
	}
	s.refreshItemAsync(id)
	return nil
}

func (s *Service) refreshItemAsync(id string) {
	go func() {
		for attempt := 0; attempt < 3; attempt++ {
			if err := s.refreshItem(id); err == nil {
				s.publish(Event{Type: "changed", Items: s.List()})
				return
			} else if attempt == 2 {
				fmt.Fprintf(os.Stderr, "[tray] read item %s: %v\n", id, err)
				return
			} else {
				time.Sleep(time.Duration(attempt+1) * 100 * time.Millisecond)
			}
		}
	}()
}

func (s *Service) RegisterStatusNotifierHost(sender dbus.Sender, service string) *dbus.Error {
	name := service
	if name == "" {
		name = string(sender)
	}
	s.mu.Lock()
	s.hosts[name] = struct{}{}
	first := len(s.hosts) == 1
	conn := s.conn
	s.mu.Unlock()
	s.updateHostRegisteredProperty()
	if first && conn != nil {
		_ = conn.Emit(watcherPath, watcherInterface+".StatusNotifierHostRegistered")
	}
	return nil
}

func (s *Service) IsStatusNotifierHostRegistered() (bool, *dbus.Error) {
	return true, nil
}

func (s *Service) RegisteredStatusNotifierItems() ([]string, *dbus.Error) {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.registeredItemsLocked(), nil
}

func (s *Service) ProtocolVersion() (int32, *dbus.Error) {
	return 0, nil
}

func (s *Service) Activate(id string, x, y int32) error {
	return s.callItem(id, "Activate", x, y)
}

func (s *Service) SecondaryActivate(id string, x, y int32) error {
	return s.callItem(id, "SecondaryActivate", x, y)
}

func (s *Service) ContextMenu(id string, x, y int32) error {
	return s.callItem(id, "ContextMenu", x, y)
}

func (s *Service) Scroll(id string, delta int32, orientation string) error {
	if orientation != "horizontal" {
		orientation = "vertical"
	}
	return s.callItem(id, "Scroll", delta, orientation)
}

func (s *Service) Menu(id string) (uint32, []MenuItem, error) {
	s.mu.RLock()
	item, exists := s.items[id]
	ref := s.refs[id]
	s.mu.RUnlock()
	if !exists || item.Menu == "" {
		return 0, nil, fmt.Errorf("tray item %q has no menu", id)
	}
	path := dbus.ObjectPath(item.Menu)
	if !path.IsValid() {
		return 0, nil, fmt.Errorf("tray item %q has invalid menu path", id)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	obj := s.conn.Object(ref.Service, path)
	_ = obj.CallWithContext(ctx, menuInterface+".AboutToShow", 0, int32(0))
	var revision uint32
	var layout menuNode
	call := obj.CallWithContext(ctx, menuInterface+".GetLayout", 0, int32(0), int32(-1), []string{})
	if call.Err != nil {
		return 0, nil, call.Err
	}
	if err := call.Store(&revision, &layout); err != nil {
		return 0, nil, err
	}
	return revision, s.menuChildren(layout.Children), nil
}

func (s *Service) MenuEvent(id string, menuID int32, event string) error {
	s.mu.RLock()
	item, exists := s.items[id]
	ref := s.refs[id]
	s.mu.RUnlock()
	if !exists || item.Menu == "" {
		return fmt.Errorf("tray item %q has no menu", id)
	}
	path := dbus.ObjectPath(item.Menu)
	if !path.IsValid() {
		return fmt.Errorf("tray item %q has invalid menu path", id)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	obj := s.conn.Object(ref.Service, path)
	return obj.CallWithContext(ctx, menuInterface+".Event", 0, menuID, event, dbus.MakeVariant(int32(0)), uint32(time.Now().UnixMilli())).Err
}

func (s *Service) callItem(id, method string, args ...any) error {
	s.mu.RLock()
	ref, exists := s.refs[id]
	s.mu.RUnlock()
	if !exists {
		return fmt.Errorf("tray item %q not found", id)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	return s.conn.Object(ref.Service, ref.Path).CallWithContext(ctx, itemInterface+"."+method, 0, args...).Err
}
