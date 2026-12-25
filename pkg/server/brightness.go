package server

import (
	"encoding/json"
	"errors"
	"fmt"
)

func (s *Server) handleBrightness(action string, raw json.RawMessage) (any, error) {
	svc := s.brightness
	if svc == nil {
		return nil, fmt.Errorf("brightness service unavailable")
	}
	switch action {
	case "List":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return svc.ListFiltered(p.Monitor)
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
		v, err := svc.Get(p.Monitor)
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
		return nil, svc.Set(p.Monitor, p.Value)
	case "Adjust":
		var p struct {
			Monitor string  `json:"monitor"`
			Delta   float64 `json:"delta"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, svc.Adjust(p.Monitor, p.Delta)
	case "Save":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, svc.Save(p.Monitor)
	case "Restore":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, svc.Restore(p.Monitor)
	case "Flush":
		var p struct {
			Monitor string `json:"monitor"`
		}
		if err := json.Unmarshal(raw, &p); err != nil {
			return nil, fmt.Errorf("invalid params: %v", err)
		}
		return nil, svc.Flush(p.Monitor)
	}
	return nil, fmt.Errorf("method not found")
}
