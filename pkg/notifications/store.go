package notifications

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/godbus/dbus/v5"
)

func (s *Service) insert(replacesID uint32, input Notification, timeout int32) (uint32, error) {
	if input.AppName == "" {
		input.AppName = "Unknown"
	}
	if input.Time == 0 {
		input.Time = time.Now().UnixMilli()
	}
	if input.Actions == nil {
		input.Actions = []Action{}
	}
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return 0, errors.New("notification service is closed")
	}
	id := replacesID
	old, replacing := s.active[id]
	if id == 0 || !replacing {
		id = s.nextID
		if id == 0 {
			id = 1
		}
		if _, exists := s.active[id]; exists {
			for {
				id++
				if id == 0 {
					id = 1
				}
				if _, exists := s.active[id]; !exists {
					break
				}
			}
		}
		s.nextID = id + 1
		if s.nextID == 0 {
			s.nextID = 1
		}
	}
	input.ID = id
	input.Popup = !s.dnd && input.Popup
	input.Timeout = timeout
	s.active[id] = input
	if replacing {
		if timer := s.timers[id]; timer != nil {
			timer.Stop()
			delete(s.timers, id)
		}
		delete(s.deadlines, id)
		delete(s.remaining, id)
		for index := range s.history {
			if s.history[index].ID == old.ID {
				s.history[index] = input
			}
		}
	} else {
		s.history = append(s.history, input)
	}
	if len(s.history) > maxHistory {
		s.history = append([]Notification(nil), s.history[len(s.history)-maxHistory:]...)
	}
	if timeout > 0 {
		s.scheduleTimerLocked(id, time.Duration(timeout)*time.Millisecond)
	}
	err := s.saveLocked()
	s.mu.Unlock()
	s.publish(Event{Type: "received", Notification: input})
	if err != nil {
		fmt.Fprintf(os.Stderr, "[notifications] persist history: %v\n", err)
	}
	return id, nil
}

func (s *Service) closeNotification(id, reason uint32) {
	s.mu.Lock()
	notification, ok := s.active[id]
	if !ok {
		s.mu.Unlock()
		return
	}
	delete(s.active, id)
	if timer := s.timers[id]; timer != nil {
		timer.Stop()
		delete(s.timers, id)
	}
	delete(s.deadlines, id)
	delete(s.remaining, id)
	notification.Popup = false
	for index := range s.history {
		if s.history[index].ID == id {
			s.history[index].Popup = false
			break
		}
	}
	err := s.saveLocked()
	conn := s.conn
	s.mu.Unlock()
	if conn != nil {
		if emitErr := conn.Emit(objectPath, interfaceID+".NotificationClosed", id, reason); emitErr != nil {
			fmt.Fprintf(os.Stderr, "[notifications] emit close signal: %v\n", emitErr)
		}
	}
	s.publish(Event{Type: "closed", Notification: notification, Reason: reason})
	if err != nil {
		fmt.Fprintf(os.Stderr, "[notifications] persist close: %v\n", err)
	}
}

func (s *Service) scheduleTimerLocked(id uint32, duration time.Duration) {
	if s.timers == nil {
		s.timers = make(map[uint32]*time.Timer)
	}
	if s.deadlines == nil {
		s.deadlines = make(map[uint32]time.Time)
	}
	s.deadlines[id] = time.Now().Add(duration)
	s.timers[id] = time.AfterFunc(duration, func() { s.closeNotification(id, 1) })
}

func (s *Service) imageFromHints(hints map[string]dbus.Variant) (string, error) {
	for _, key := range []string{"image-path", "image_path", "imagefile"} {
		if value, ok := hintString(hints[key]); ok && value != "" {
			if strings.HasPrefix(value, "file://") {
				value = strings.TrimPrefix(value, "file://")
			}
			if filepath.IsAbs(value) {
				if info, err := os.Stat(value); err == nil && !info.IsDir() {
					return value, nil
				}
			}
		}
	}
	for _, key := range []string{"image-data", "image_data", "icon-data", "icon_data"} {
		variant, ok := hints[key]
		if !ok {
			continue
		}
		var data imageData
		if err := variant.Store(&data); err != nil {
			return "", err
		}
		return s.saveImageData(data)
	}
	return "", nil
}

func (s *Service) saveImageData(data imageData) (string, error) {
	if data.Width < 1 || data.Height < 1 || data.Width > 4096 || data.Height > 4096 || data.BitsPerSample != 8 || (data.Channels != 3 && data.Channels != 4) {
		return "", fmt.Errorf("invalid notification image dimensions or format")
	}
	rowBytes := int64(data.Width) * int64(data.Channels)
	if int64(data.RowStride) < rowBytes || int64(data.RowStride)*int64(data.Height) > maxImageSize || int64(len(data.Data)) < int64(data.RowStride)*int64(data.Height) {
		return "", fmt.Errorf("notification image data exceeds valid bounds")
	}
	img := image.NewRGBA(image.Rect(0, 0, int(data.Width), int(data.Height)))
	for y := 0; y < int(data.Height); y++ {
		row := data.Data[y*int(data.RowStride) : y*int(data.RowStride)+int(rowBytes)]
		for x := 0; x < int(data.Width); x++ {
			offset := x * int(data.Channels)
			alpha := uint8(255)
			if data.Channels == 4 && data.HasAlpha {
				alpha = row[offset+3]
			}
			img.SetRGBA(x, y, color.RGBA{R: row[offset], G: row[offset+1], B: row[offset+2], A: alpha})
		}
	}
	var encoded bytes.Buffer
	if err := png.Encode(&encoded, img); err != nil {
		return "", err
	}
	content := encoded.Bytes()
	if len(content) > maxImageSize {
		return "", fmt.Errorf("encoded notification image is too large")
	}
	hash := sha256.Sum256(content)
	name := hex.EncodeToString(hash[:]) + ".png"
	if err := os.MkdirAll(s.imageDir, 0o700); err != nil {
		return "", err
	}
	path := filepath.Join(s.imageDir, name)
	if err := os.WriteFile(path, content, 0o600); err != nil {
		return "", err
	}
	return path, nil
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

func (s *Service) load() error {
	data, err := os.ReadFile(s.statePath)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	var persisted struct {
		History []Notification `json:"history"`
		DND     bool           `json:"dnd"`
	}
	if err := json.Unmarshal(data, &persisted); err != nil {
		return fmt.Errorf("parse notification history: %w", err)
	}
	s.history = persisted.History
	s.dnd = persisted.DND
	for index := range s.history {
		s.history[index].Popup = false
	}
	if len(s.history) > maxHistory {
		s.history = s.history[len(s.history)-maxHistory:]
	}
	for _, notification := range s.history {
		if notification.ID >= s.nextID {
			s.nextID = notification.ID + 1
			if s.nextID == 0 {
				s.nextID = 1
			}
		}
	}
	return nil
}

func (s *Service) saveLocked() error {
	if err := os.MkdirAll(filepath.Dir(s.statePath), 0o700); err != nil {
		return err
	}
	data, err := json.MarshalIndent(struct {
		History []Notification `json:"history"`
		DND     bool           `json:"dnd"`
	}{History: s.history, DND: s.dnd}, "", "  ")
	if err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Dir(s.statePath), ".notifications-*")
	if err != nil {
		return err
	}
	tmpPath := tmp.Name()
	defer os.Remove(tmpPath)
	if err := tmp.Chmod(0o600); err != nil {
		tmp.Close()
		return err
	}
	if _, err := tmp.Write(data); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Sync(); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	return os.Rename(tmpPath, s.statePath)
}
