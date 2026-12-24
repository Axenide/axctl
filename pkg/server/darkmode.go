package server

import (
	"encoding/json"
	"fmt"

	"axctl/pkg/darkmode"
)

func (s *Server) handleDarkmode(action string, _ json.RawMessage) (any, error) {
	switch action {
	case "On":
		return nil, darkmode.SetDarkMode(true)
	case "Off":
		return nil, darkmode.SetDarkMode(false)
	case "Toggle":
		dark, err := darkmode.IsDarkMode()
		if err != nil {
			return nil, err
		}
		return nil, darkmode.SetDarkMode(!dark)
	case "Status":
		dark, err := darkmode.IsDarkMode()
		if err != nil {
			return nil, err
		}
		return map[string]bool{"dark": dark}, nil
	}
	return nil, fmt.Errorf("method not found")
}
