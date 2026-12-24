package server

import (
	"encoding/json"
	"errors"
	"fmt"

	"axctl/pkg/brightness"
)

func (s *Server) handleBrightness(action string, raw json.RawMessage) (any, error) {
	switch action {
	case "List":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Monitor == "" {
			return brightness.ListBrightness()
		}
		targets, err := brightness.ResolveTargets(p.Monitor)
		if err != nil {
			return nil, err
		}
		return targets, nil
	case "Get":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Monitor == "" {
			return nil, errors.New("monitor name is required")
		}
		v, err := brightness.GetBrightness(p.Monitor)
		if err != nil {
			return nil, err
		}
		return map[string]float64{"brightness": v}, nil
	case "Set":
		var p struct {
			Monitor string  `json:"monitor"`
			Value   float64 `json:"value"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if p.Monitor == "" {
			targets, err := brightness.ListBrightness()
			if err != nil {
				return nil, err
			}
			applied := false
			for _, d := range targets {
				if applyErr := brightness.ApplyTo(d, p.Value); applyErr == nil {
					applied = true
					if cur, ok := brightness.ReadBroadcastValue(d); ok {
						s.broadcastBrightnessChange(brightness.MonitorKey(d), cur)
					}
				}
			}
			if !applied {
				return nil, errors.New("no monitors available")
			}
			return "ok", nil
		}
		if err := brightness.SetBrightness(p.Monitor, p.Value); err != nil {
			return nil, err
		}
		targets, _ := brightness.ResolveTargets(p.Monitor)
		for _, d := range targets {
			if cur, ok := brightness.ReadBroadcastValue(d); ok {
				s.broadcastBrightnessChange(brightness.MonitorKey(d), cur)
			}
		}
		return nil, nil
	case "Adjust":
		var p struct {
			Monitor string  `json:"monitor"`
			Delta   float64 `json:"delta"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		if err := brightness.AdjustBrightness(p.Monitor, p.Delta); err != nil {
			return nil, err
		}
		targets, _ := brightness.ResolveTargets(p.Monitor)
		for _, d := range targets {
			if cur, ok := brightness.ReadBroadcastValue(d); ok {
				s.broadcastBrightnessChange(brightness.MonitorKey(d), cur)
			}
		}
		return nil, nil
	case "Save":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, brightness.SaveBrightness(p.Monitor)
	case "Restore":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, brightness.RestoreBrightness(p.Monitor)
	}
	return nil, fmt.Errorf("method not found")
}
