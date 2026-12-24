package server

import (
	"encoding/json"
	"fmt"
	"os/exec"
	"strings"
)

func preferredColorScheme() (string, error) {
	out, err := exec.Command("gsettings", "get", "org.gnome.desktop.interface", "color-scheme").Output()
	if err != nil {
		return "", fmt.Errorf("gsettings get failed: %v", err)
	}
	return strings.Trim(strings.TrimSpace(string(out)), "'"), nil
}

func IsDarkMode() (bool, error) {
	scheme, err := preferredColorScheme()
	if err != nil {
		return false, err
	}
	return scheme == "prefer-dark", nil
}

func SetDarkMode(on bool) error {
	scheme := "prefer-light"
	if on {
		scheme = "prefer-dark"
	}
	if err := exec.Command("gsettings", "set", "org.gnome.desktop.interface", "color-scheme", scheme).Run(); err != nil {
		return fmt.Errorf("gsettings set failed: %v", err)
	}
	return nil
}

func (s *Server) handleDarkmode(action string, _ json.RawMessage) (any, error) {
	switch action {
	case "On":
		return nil, SetDarkMode(true)
	case "Off":
		return nil, SetDarkMode(false)
	case "Toggle":
		dark, err := IsDarkMode()
		if err != nil {
			return nil, err
		}
		return nil, SetDarkMode(!dark)
	case "Status":
		dark, err := IsDarkMode()
		if err != nil {
			return nil, err
		}
		return map[string]bool{"dark": dark}, nil
	}
	return nil, fmt.Errorf("method not found")
}
