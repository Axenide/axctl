package server

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unicode/utf8"

	"axctl/pkg/clipboard"
	waylandclipboard "axctl/pkg/ipc/wayland/clipboard"

	"golang.org/x/sys/unix"
)

const (
	clipboardSizeLimit = 16 << 20
	clipboardTimeout   = 5 * time.Second
)

type clipboardSelection interface {
	Copy(context.Context, map[string][]byte) error
	Snapshot() map[string][]byte
	Types() []string
	Err() error
	Close() error
}

type clipboardHistory interface {
	List(context.Context) ([]clipboard.Entry, error)
	Read(context.Context, string) (map[string][]byte, error)
	Add(context.Context, map[string][]byte, time.Time) error
	Clear(context.Context) error
	Delete(context.Context, string) error
	Move(context.Context, string, int) error
	Close() error
}

type clipboardCapture struct {
	formats map[string][]byte
	date    time.Time
	epoch   uint64
}

type clipboardService struct {
	selection    clipboardSelection
	history      clipboardHistory
	historyErr   error
	lock         *os.File
	captures     chan clipboardCapture
	historyStop  context.CancelFunc
	historyMu    sync.Mutex
	historyEpoch atomic.Uint64
	dropped      atomic.Uint64
	worker       sync.WaitGroup
}

func (s *Server) StartClipboard(withHistory bool) error {
	runtimeDir := os.Getenv("XDG_RUNTIME_DIR")
	if runtimeDir == "" {
		s.clipboardErr = errors.New("XDG_RUNTIME_DIR is required for the clipboard service")
		return s.clipboardErr
	}
	file, err := os.OpenFile(filepath.Join(runtimeDir, "axctl-clipboard.lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		s.clipboardErr = fmt.Errorf("open clipboard manager lock: %w", err)
		return s.clipboardErr
	}
	if err := unix.Flock(int(file.Fd()), unix.LOCK_EX|unix.LOCK_NB); err != nil {
		_ = file.Close()
		s.clipboardErr = fmt.Errorf("lock clipboard manager: %w", err)
		return s.clipboardErr
	}
	service := &clipboardService{lock: file}
	if withHistory {
		service.startHistory(s.servicesCtx)
	}
	ctx, cancel := context.WithTimeout(s.servicesCtx, clipboardTimeout)
	defer cancel()
	selection, err := waylandclipboard.Open(ctx, service.record)
	if err != nil {
		service.close()
		s.clipboardErr = err
		return err
	}
	service.selection = selection
	s.clipboard = service
	return nil
}

func (c *clipboardService) startHistory(ctx context.Context) {
	dir := os.Getenv("XDG_STATE_HOME")
	if dir == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			c.historyErr = err
			return
		}
		dir = filepath.Join(home, ".local", "state")
	}
	history, err := clipboard.OpenHistory(filepath.Join(dir, "axctl", "clipboard"), clipboard.SecretKey)
	if err != nil {
		c.historyErr = err
		return
	}
	c.history = history
	c.captures = make(chan clipboardCapture)
	ctx, c.historyStop = context.WithCancel(ctx)
	c.worker.Go(func() {
		for {
			select {
			case <-ctx.Done():
				return
			case capture := <-c.captures:
				writeCtx, cancel := context.WithTimeout(ctx, clipboardTimeout)
				c.archive(writeCtx, capture)
				cancel()
			}
		}
	})
}

func (c *clipboardService) record(formats map[string][]byte) {
	if c.captures == nil || len(formats) == 0 {
		return
	}
	for mimeType := range formats {
		if waylandclipboard.IsSensitiveMIME(mimeType) {
			return
		}
	}
	select {
	case c.captures <- clipboardCapture{formats: formats, date: time.Now().UTC(), epoch: c.historyEpoch.Load()}:
	default:
		c.dropped.Add(1)
	}
}

func (c *clipboardService) archive(ctx context.Context, capture clipboardCapture) {
	c.historyMu.Lock()
	defer c.historyMu.Unlock()
	if capture.epoch != c.historyEpoch.Load() {
		return
	}
	if err := c.history.Add(ctx, capture.formats, capture.date); err != nil {
		c.dropped.Add(1)
	}
}

func (c *clipboardService) clearHistory(ctx context.Context) error {
	c.historyMu.Lock()
	defer c.historyMu.Unlock()
	err := c.history.Clear(ctx)
	c.historyEpoch.Add(1)
	return err
}

func (c *clipboardService) close() {
	if c.selection != nil {
		_ = c.selection.Close()
	}
	if c.historyStop != nil {
		c.historyStop()
		c.worker.Wait()
	}
	if c.history != nil {
		_ = c.history.Close()
	}
	if c.lock != nil {
		_ = c.lock.Close()
	}
}

func (s *Server) handleClipboard(action string, raw json.RawMessage) (any, error) {
	var p struct {
		ID       string  `json:"id"`
		MIMEType string  `json:"mimeType"`
		Data     *string `json:"data"`
		Position *int    `json:"position"`
	}
	if len(raw) > 0 && json.Unmarshal(raw, &p) != nil {
		return nil, errors.New("invalid clipboard params")
	}
	switch action {
	case "Restore", "HistoryDelete", "HistoryMove":
		if p.ID == "" {
			return nil, errors.New("clipboard history ID is required")
		}
	case "Paste":
	default:
		if p.ID != "" {
			return nil, errors.New("unexpected clipboard history ID")
		}
	}
	if action == "HistoryMove" {
		if p.Position == nil || *p.Position < 1 {
			return nil, errors.New("clipboard history position must be a positive integer")
		}
	} else if p.Position != nil {
		return nil, errors.New("clipboard position is only supported by HistoryMove")
	}
	if p.MIMEType != "" && (action != "Copy" && action != "Paste") {
		return nil, errors.New("clipboard mimeType is only supported by Copy and Paste")
	}
	if len(p.MIMEType) > 255 || !utf8.ValidString(p.MIMEType) || strings.ContainsRune(p.MIMEType, 0) {
		return nil, errors.New("invalid clipboard MIME type")
	}
	if p.Data != nil && action != "Copy" {
		return nil, errors.New("clipboard data is only supported by Copy")
	}
	ctx, cancel := context.WithTimeout(s.servicesCtx, clipboardTimeout)
	defer cancel()
	if action == "Status" {
		return s.clipboardStatus(ctx), nil
	}
	c := s.clipboard
	if c == nil {
		if s.clipboardErr != nil {
			return nil, s.clipboardErr
		}
		return nil, errors.New("clipboard manager is disabled")
	}
	if strings.HasPrefix(action, "History") || p.ID != "" {
		if c.history == nil {
			if c.historyErr != nil {
				return nil, c.historyErr
			}
			return nil, errors.New("clipboard history is disabled")
		}
		switch action {
		case "History":
			return c.history.List(ctx)
		case "HistoryClear":
			err := c.clearHistory(ctx)
			return err == nil, err
		case "HistoryDelete":
			err := c.history.Delete(ctx, p.ID)
			return err == nil, err
		case "HistoryMove":
			err := c.history.Move(ctx, p.ID, *p.Position)
			return err == nil, err
		}
	}
	if p.ID == "" || action == "Restore" {
		if err := c.selection.Err(); err != nil {
			return nil, err
		}
	}
	switch action {
	case "Types":
		return c.selection.Types(), nil
	case "Clear":
		err := c.selection.Copy(ctx, nil)
		return err == nil, err
	case "Copy":
		if p.Data == nil || p.MIMEType == "" {
			return nil, errors.New("clipboard copy requires mimeType and base64 data")
		}
		if len(*p.Data) > base64.StdEncoding.EncodedLen(clipboardSizeLimit) {
			return nil, errors.New("clipboard data exceeds 16 MiB")
		}
		bytes, err := base64.StdEncoding.DecodeString(*p.Data)
		if err != nil {
			return nil, errors.New("invalid base64 clipboard data")
		}
		if len(bytes) > clipboardSizeLimit {
			return nil, errors.New("clipboard data exceeds 16 MiB")
		}
		formats := map[string][]byte{p.MIMEType: bytes}
		if err := c.selection.Copy(ctx, formats); err != nil {
			return nil, err
		}
		c.record(formats)
		return true, nil
	case "Restore":
		formats, err := c.history.Read(ctx, p.ID)
		if err != nil {
			return nil, err
		}
		err = c.selection.Copy(ctx, formats)
		return err == nil, err
	case "Paste":
		var formats map[string][]byte
		if p.ID != "" {
			var err error
			formats, err = c.history.Read(ctx, p.ID)
			if err != nil {
				return nil, err
			}
		} else {
			formats = c.selection.Snapshot()
		}
		return selectClipboardFormat(formats, p.MIMEType)
	default:
		return nil, errors.New("unknown clipboard action")
	}
}

func clipboardTypes(formats map[string][]byte) []string {
	types := make([]string, 0, len(formats))
	for mimeType := range formats {
		types = append(types, mimeType)
	}
	slices.Sort(types)
	return types
}

func selectClipboardFormat(formats map[string][]byte, mimeType string) (any, error) {
	if len(formats) == 0 {
		return nil, errors.New("clipboard has no available selection")
	}
	if mimeType == "" {
		mimeType = clipboardTypes(formats)[0]
		for _, preferred := range []string{"text/plain;charset=utf-8", "text/plain", "UTF8_STRING"} {
			if _, ok := formats[preferred]; ok {
				mimeType = preferred
				break
			}
		}
	}
	data, ok := formats[mimeType]
	if !ok {
		return nil, errors.New("requested clipboard MIME type is unavailable")
	}
	return map[string]string{"mimeType": mimeType, "data": base64.StdEncoding.EncodeToString(data)}, nil
}

func (s *Server) clipboardStatus(ctx context.Context) map[string]any {
	status := map[string]any{"available": false, "mimeTypes": []string{}, "history": "disabled"}
	c := s.clipboard
	if c == nil {
		if s.clipboardErr != nil {
			status["error"] = s.clipboardErr.Error()
		}
		return status
	}
	if err := c.selection.Err(); err != nil {
		status["error"] = err.Error()
	} else {
		status["available"] = true
		status["mimeTypes"] = c.selection.Types()
	}
	if c.historyErr != nil {
		status["history"] = "unavailable"
		status["historyError"] = c.historyErr.Error()
	}
	if c.history != nil {
		status["history"] = "ready"
		if _, err := c.history.List(ctx); err != nil {
			if errors.Is(err, clipboard.ErrKeyringLocked) {
				status["history"] = "locked"
			} else {
				status["history"] = "unavailable"
			}
			status["historyError"] = err.Error()
		}
		status["historyDropped"] = c.dropped.Load()
	}
	return status
}
