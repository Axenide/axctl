package server

import (
	"context"
	"fmt"
	"time"
)

func (s *Server) Close() {
	s.stopAllScreenshotSessions()
	if s.servicesStop != nil {
		s.servicesStop()
	}
	if s.idleMgr != nil {
		_ = s.idleMgr.Close()
	}
	if s.notifications != nil {
		_ = s.notifications.Close()
	}
	if s.tray != nil {
		_ = s.tray.Close()
	}
	if s.media != nil {
		_ = s.media.Close()
	}
	if s.clipboard != nil {
		s.clipboard.close()
	}
	if s.brightness != nil {
		s.brightness.Close()
	}
	if s.network != nil {
		_ = s.network.Close()
	}
	if s.audio != nil {
		_ = s.audio.Close()
	}
	if s.bluetooth != nil {
		_ = s.bluetooth.Close()
	}
}

func (s *Server) StartServices() {
	if s.network != nil {
		s.network.Start(s.servicesCtx)
	}
	if s.audio != nil {
		s.audio.Start(s.servicesCtx)
	}
	if s.bluetooth != nil {
		s.bluetooth.Start(s.servicesCtx)
		if !s.bluetooth.Disabled() {
			ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
			if st, err := s.bluetooth.Status(ctx); err == nil && st.State == "unavailable" {
				fmt.Printf("Warning: Bluetooth service unavailable: %s (BlueZ bluetooth.service is required on the system bus; other services are unaffected)\n", st.Detail)
			}
			cancel()
		}
	}
	if s.brightness != nil {
		s.brightness.Warm()
	}
	if s.notifications != nil {
		events, cancel := s.notifications.Subscribe()
		if err := s.notifications.Start(); err != nil {
			fmt.Printf("Warning: Notification D-Bus service: %v\n", err)
		}
		go func() {
			defer cancel()
			for {
				select {
				case <-s.servicesCtx.Done():
					return
				case event, ok := <-events:
					if !ok {
						return
					}
					method := map[string]string{
						"received":        "Event.NotificationReceived",
						"action-invoked":  "Event.NotificationActionInvoked",
						"closed":          "Event.NotificationClosed",
						"deleted":         "Event.NotificationDeleted",
						"history-cleared": "Event.NotificationHistoryCleared",
						"dnd-changed":     "Event.NotificationDNDChanged",
					}[event.Type]
					if method != "" {
						s.broadcastStandaloneEvent(method, event)
					}
				}
			}
		}()
	}
	if s.tray != nil {
		events, cancel := s.tray.Subscribe()
		if err := s.tray.Start(); err != nil {
			fmt.Printf("Warning: StatusNotifier tray service: %v\n", err)
		}
		go func() {
			defer cancel()
			for {
				select {
				case <-s.servicesCtx.Done():
					return
				case event, ok := <-events:
					if !ok {
						return
					}
					method := "Event.TrayChanged"
					if event.Type == "removed" {
						method = "Event.TrayItemRemoved"
					}
					s.broadcastStandaloneEvent(method, event)
				}
			}
		}()
	}
	s.startMediaEvents()
}
