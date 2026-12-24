package notifications

import (
	"fmt"
	"os"
	"sort"
	"sync"
	"time"
)

func (s *Service) Status() string {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.status
}

func (s *Service) Snapshot() []Notification {
	s.mu.RLock()
	defer s.mu.RUnlock()
	result := make([]Notification, len(s.history))
	copy(result, s.history)
	return result
}

func (s *Service) Active() []Notification {
	s.mu.RLock()
	defer s.mu.RUnlock()
	result := make([]Notification, 0, len(s.active))
	for _, notification := range s.active {
		result = append(result, notification)
	}
	sort.Slice(result, func(i, j int) bool { return result[i].Time < result[j].Time })
	return result
}

func (s *Service) Subscribe() (<-chan Event, func()) {
	ch := make(chan Event, 128)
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
			if _, ok := s.listeners[ch]; ok {
				delete(s.listeners, ch)
				close(ch)
			}
			s.mu.Unlock()
		})
	}
}

func (s *Service) NotifyInternal(input Notification) (uint32, error) {
	if input.Time == 0 {
		input.Time = time.Now().UnixMilli()
	}
	if input.Timeout < 0 {
		input.Timeout = 5000
	}
	replacesID := uint32(0)
	if input.ReplaceKey != "" {
		s.mu.RLock()
		for id, current := range s.active {
			if current.ReplaceKey == input.ReplaceKey {
				replacesID = id
				break
			}
		}
		s.mu.RUnlock()
	}
	return s.insert(replacesID, input, input.Timeout)
}

func (s *Service) Dismiss(id uint32) {
	s.closeNotification(id, 2)
}

func (s *Service) CloseUser(id uint32) {
	s.closeNotification(id, 2)
}

func (s *Service) Pause(id uint32) {
	s.mu.Lock()
	if s.remaining == nil {
		s.remaining = make(map[uint32]time.Duration)
	}
	if s.deadlines == nil {
		s.deadlines = make(map[uint32]time.Time)
	}
	if timer := s.timers[id]; timer != nil {
		if timer.Stop() {
			remaining := time.Until(s.deadlines[id])
			if remaining < 0 {
				remaining = 0
			}
			s.remaining[id] = remaining
		}
		delete(s.timers, id)
		delete(s.deadlines, id)
	}
	s.mu.Unlock()
}

func (s *Service) Resume(id uint32) {
	s.mu.Lock()
	remaining, ok := s.remaining[id]
	if !ok || s.closed {
		s.mu.Unlock()
		return
	}
	delete(s.remaining, id)
	if remaining <= 0 {
		s.mu.Unlock()
		s.closeNotification(id, 1)
		return
	}
	s.scheduleTimerLocked(id, remaining)
	s.mu.Unlock()
}

func (s *Service) Delete(id uint32) {
	s.closeNotification(id, 2)
	s.mu.Lock()
	filtered := s.history[:0]
	for _, notification := range s.history {
		if notification.ID != id {
			filtered = append(filtered, notification)
		}
	}
	s.history = filtered
	err := s.saveLocked()
	s.mu.Unlock()
	s.publish(Event{Type: "deleted", Notification: Notification{ID: id}})
	if err != nil {
		fmt.Fprintf(os.Stderr, "[notifications] persist delete: %v\n", err)
	}
}

func (s *Service) ClearAll() error {
	for _, notification := range s.Active() {
		s.closeNotification(notification.ID, 2)
	}
	return s.ClearHistory()
}

func (s *Service) ClearHistory() error {
	s.mu.Lock()
	s.history = nil
	err := s.saveLocked()
	s.mu.Unlock()
	s.publish(Event{Type: "history-cleared"})
	return err
}

func (s *Service) SetDoNotDisturb(enabled bool) {
	s.mu.Lock()
	s.dnd = enabled
	err := s.saveLocked()
	s.mu.Unlock()
	if err != nil {
		fmt.Fprintf(os.Stderr, "[notifications] persist do-not-disturb: %v\n", err)
	}
	s.publish(Event{Type: "dnd-changed"})
}

func (s *Service) DoNotDisturb() bool {
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.dnd
}
