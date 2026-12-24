package darkmode

import (
	"fmt"
	"os/exec"
	"strings"
)

// Command seams for tests; production runs gsettings.
var (
	commandOutput = func(name string, args ...string) ([]byte, error) {
		return exec.Command(name, args...).Output()
	}
	commandRun = func(name string, args ...string) error {
		return exec.Command(name, args...).Run()
	}
)

func preferredColorScheme() (string, error) {
	out, err := commandOutput("gsettings", "get", "org.gnome.desktop.interface", "color-scheme")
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
	if err := commandRun("gsettings", "set", "org.gnome.desktop.interface", "color-scheme", scheme); err != nil {
		return fmt.Errorf("gsettings set failed: %v", err)
	}
	return nil
}
