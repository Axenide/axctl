package server

import (
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"time"

	"axctl/pkg/ipc"
	"axctl/pkg/screenshot"
)

type screenshotParams struct {
	Mode          string           `json:"mode"`
	Monitor       string           `json:"monitor"`
	WindowID      string           `json:"windowId"`
	Region        *screenshot.Rect `json:"region"`
	Output        string           `json:"output"`
	OverlayCursor bool             `json:"overlayCursor"`
	Clipboard     bool             `json:"clipboard"`
	FPS           *int             `json:"fps"`
	IntervalMs    *int             `json:"intervalMs"`
	Encoder       string           `json:"encoder"`
	Codec         string           `json:"codec"`
	Bitrate       string           `json:"bitrate"`
	Source        string           `json:"source"`
	SessionID     string           `json:"sessionId"`
}

func parseScreenshotParams(raw json.RawMessage) (screenshotParams, error) {
	var p screenshotParams
	if len(raw) > 0 {
		if err := json.Unmarshal(raw, &p); err != nil {
			return p, fmt.Errorf("invalid params: %v", err)
		}
	}
	return p, nil
}

func (s *Server) resolveScreenshotRequest(p screenshotParams) (screenshot.Request, string, string, error) {
	var req screenshot.Request
	req.OverlayCursor = p.OverlayCursor
	var windowID, windowMonitorID string

	switch p.Mode {
	case "", "monitor":
		monitor, err := s.resolveScreenshotMonitor(p.Monitor)
		if err != nil {
			return req, "", "", err
		}
		req.Mode = screenshot.ModeMonitor
		req.Monitor = monitor
		windowMonitorID = monitor
	case "window":
		id, monitorID, title, appID, region, hidden, err := s.resolveScreenshotWindow(p.WindowID)
		if err != nil {
			return req, "", "", err
		}
		windowID = id
		windowMonitorID = monitorID
		req.Mode = screenshot.ModeWindow
		req.WindowID = id
		req.WindowTitle = title
		req.WindowAppID = appID
		req.WindowHidden = hidden
		req.Region = region
	case "region":
		if p.Region == nil {
			return req, "", "", errors.New("region is required for region mode")
		}
		if p.Region.Width <= 0 || p.Region.Height <= 0 {
			return req, "", "", errors.New("region width and height must be positive")
		}
		req.Mode = screenshot.ModeRegion
		req.Region = *p.Region
	case "all":
		req.Mode = screenshot.ModeAll
	default:
		return req, "", "", fmt.Errorf("unknown screenshot mode %q", p.Mode)
	}
	return req, windowID, windowMonitorID, nil
}

func (s *Server) handleScreenshot(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "Capture", "RecordStart", "RecordStop", "StreamStart", "StreamStop":
	default:
		return nil, fmt.Errorf("method not found")
	}
	p, err := parseScreenshotParams(raw)
	if err != nil {
		return nil, err
	}
	switch action {
	case "RecordStop":
		return s.handleScreenshotRecordStop(p)
	case "StreamStop":
		return s.handleScreenshotStreamStop(p)
	}
	if s.screenshot == nil {
		return nil, fmt.Errorf("screenshot service unavailable")
	}
	switch action {
	case "RecordStart":
		return s.handleScreenshotRecordStart(p)
	case "StreamStart":
		return s.handleScreenshotStreamStart(p)
	}

	req, windowID, windowMonitorID, err := s.resolveScreenshotRequest(p)
	if err != nil {
		return nil, err
	}

	result, err := s.screenshot.Capture(req)
	if err != nil {
		return nil, err
	}
	if result == nil {
		return nil, errors.New("screenshot capture returned no result")
	}

	if p.Clipboard {
		if err := s.copyScreenshotToClipboard(result.PNG); err != nil {
			return nil, fmt.Errorf("capture succeeded but clipboard copy failed: %w", err)
		}
	}

	outputs := result.Outputs
	if outputs == nil {
		outputs = []string{}
	}
	monitor := result.Monitor
	if p.Mode == "window" && windowMonitorID != "" {
		monitor = windowMonitorID
	}
	out := map[string]any{
		"width":   result.Width,
		"height":  result.Height,
		"format":  "png",
		"monitor": monitor,
		"outputs": outputs,
	}
	if p.Mode == "window" {
		out["windowId"] = windowID
		source := result.WindowSource
		if source == "" {
			source = "crop"
		}
		out["windowCapture"] = source
	}
	if p.Clipboard {
		out["clipboard"] = true
	}

	switch p.Output {
	case "-":
		out["data"] = base64.StdEncoding.EncodeToString(result.PNG)
	case "":
		path, err := s.writeDefaultScreenshot(result.PNG)
		if err != nil {
			return nil, err
		}
		out["path"] = path
	default:
		path, err := expandScreenshotPath(p.Output)
		if err != nil {
			return nil, err
		}
		if err := writeScreenshotFile(path, result.PNG); err != nil {
			return nil, err
		}
		out["path"] = path
	}
	return out, nil
}

func (s *Server) resolveScreenshotMonitor(selector string) (string, error) {
	if selector == "" || selector == "focused" {
		if s.bundle.IsZero() || s.bundle.Monitors == nil {
			return "", errors.New("no supported compositor is available")
		}
		monitors, err := s.bundle.Monitors.ListMonitors()
		if err != nil {
			return "", err
		}
		for _, m := range monitors {
			if m.IsFocused {
				if m.Name != "" {
					return m.Name, nil
				}
				if m.ID != "" {
					return m.ID, nil
				}
				return "", errors.New("focused monitor has no name or id")
			}
		}
		return "", errors.New("no focused monitor is available")
	}
	if s.bundle.IsZero() || s.bundle.Monitors == nil {
		return selector, nil
	}
	monitors, err := s.bundle.Monitors.ListMonitors()
	if err != nil {
		return "", err
	}
	for _, m := range monitors {
		if m.ID == selector || m.Name == selector {
			if m.Name != "" {
				return m.Name, nil
			}
			return m.ID, nil
		}
	}
	return selector, nil
}

func screenshotWindowHidden(w ipc.Window, activeWorkspaceID string) bool {
	if w.IsHidden {
		return true
	}
	return activeWorkspaceID != "" && w.WorkspaceID != "" && w.WorkspaceID != activeWorkspaceID
}

func (s *Server) resolveScreenshotWindow(id string) (string, string, string, string, screenshot.Rect, bool, error) {
	if s.bundle.IsZero() || s.bundle.Windows == nil {
		return "", "", "", "", screenshot.Rect{}, false, errors.New("no supported compositor is available")
	}
	windowID := id
	if windowID == "" {
		active, err := s.bundle.Windows.ActiveWindow()
		if err != nil {
			return "", "", "", "", screenshot.Rect{}, false, err
		}
		windowID = active
	}
	windows, err := s.bundle.Windows.ListWindows()
	if err != nil {
		return "", "", "", "", screenshot.Rect{}, false, err
	}
	activeWorkspaceID := ""
	if s.bundle.Workspaces != nil {
		if ws, werr := s.bundle.Workspaces.ActiveWorkspace(); werr == nil && ws != nil {
			activeWorkspaceID = ws.ID
		}
	}
	for _, w := range windows {
		if w.ID != windowID {
			continue
		}
		if w.Width <= 0 || w.Height <= 0 {
			return "", "", "", "", screenshot.Rect{}, false, fmt.Errorf("window %s has no geometry", windowID)
		}
		return windowID, w.MonitorID, w.Title, w.AppID, screenshot.Rect{X: w.X, Y: w.Y, Width: w.Width, Height: w.Height}, screenshotWindowHidden(w, activeWorkspaceID), nil
	}
	return "", "", "", "", screenshot.Rect{}, false, fmt.Errorf("window %s not found", windowID)
}

func (s *Server) copyScreenshotToClipboard(png []byte) error {
	if s.clipboard == nil {
		if s.clipboardErr != nil {
			return s.clipboardErr
		}
		return errors.New("clipboard manager is disabled")
	}
	raw, err := json.Marshal(map[string]any{
		"mimeType": "image/png",
		"data":     base64.StdEncoding.EncodeToString(png),
	})
	if err != nil {
		return err
	}
	_, err = s.handleClipboard("Copy", raw)
	return err
}

func (s *Server) writeDefaultScreenshot(png []byte) (string, error) {
	dir := os.Getenv("XDG_PICTURES_DIR")
	if dir == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("screenshot output directory: %w", err)
		}
		dir = filepath.Join(home, "Pictures")
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", fmt.Errorf("screenshot output directory: %w", err)
	}
	base := time.Now().Format("axctl-20060102-150405")
	path := filepath.Join(dir, base+".png")
	for i := 1; ; i++ {
		if _, err := os.Stat(path); err == nil {
			path = filepath.Join(dir, fmt.Sprintf("%s-%d.png", base, i))
			continue
		} else if !os.IsNotExist(err) {
			return "", fmt.Errorf("screenshot output path: %w", err)
		}
		break
	}
	if err := writeScreenshotFile(path, png); err != nil {
		return "", err
	}
	return path, nil
}

func expandScreenshotPath(path string) (string, error) {
	if path == "~" {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("screenshot output path: %w", err)
		}
		return home, nil
	}
	if strings.HasPrefix(path, "~/") {
		home, err := os.UserHomeDir()
		if err != nil {
			return "", fmt.Errorf("screenshot output path: %w", err)
		}
		return filepath.Join(home, path[2:]), nil
	}
	return path, nil
}

func writeScreenshotFile(path string, data []byte) error {
	dir := filepath.Dir(path)
	tmp, err := os.CreateTemp(dir, ".axctl-screenshot-*")
	if err != nil {
		return fmt.Errorf("write screenshot to %s: %w", path, err)
	}
	tmpName := tmp.Name()
	defer os.Remove(tmpName)
	if err := tmp.Chmod(0o644); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("write screenshot to %s: %w", path, err)
	}
	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return fmt.Errorf("write screenshot to %s: %w", path, err)
	}
	if err := tmp.Close(); err != nil {
		return fmt.Errorf("write screenshot to %s: %w", path, err)
	}
	if err := os.Rename(tmpName, path); err != nil {
		return fmt.Errorf("write screenshot to %s: %w", path, err)
	}
	return nil
}
