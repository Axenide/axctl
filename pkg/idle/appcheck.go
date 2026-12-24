package idle

import (
	"encoding/json"
	"os"
	"os/exec"
	"strings"
)

func (im *IdleManager) AppInhibitorCheck(patterns []string) (map[string]bool, error) {
	result := make(map[string]bool)

	if len(patterns) == 0 {
		patterns = []string{"vlc", "mpv", "firefox", "chromium", "chrome", "brave", "vivaldi", "steam"}
	}

	if os.Getenv("HYPRLAND_INSTANCE_SIGNATURE") != "" {
		count, apps := checkHyprlandApps(patterns)
		for _, app := range apps {
			result[app] = true
		}
		if count > 0 {
			return result, nil
		}
	}

	if os.Getenv("NIRI_SOCKET") != "" || os.Getenv("XDG_CURRENT_DESKTOP") == "niri" {
		count, apps := checkNiriApps(patterns)
		for _, app := range apps {
			result[app] = true
		}
		if count > 0 {
			return result, nil
		}
	}

	count, apps := checkProcApps(patterns)
	for _, app := range apps {
		result[app] = true
	}
	if count > 0 {
		return result, nil
	}

	return result, nil
}

func checkHyprlandApps(patterns []string) (int, []string) {
	cmd := exec.Command("hyprctl", "clients", "-j")
	out, err := cmd.Output()
	if err != nil {
		return 0, nil
	}

	var windows []struct {
		Class string `json:"class"`
	}
	if err := json.Unmarshal(out, &windows); err != nil {
		return 0, nil
	}

	var matches []string
	seen := make(map[string]bool)
	for _, w := range windows {
		if w.Class == "" {
			continue
		}
		lcClass := toLower(w.Class)
		for _, p := range patterns {
			if stringsContains(lcClass, toLower(p)) {
				if !seen[w.Class] {
					seen[w.Class] = true
					matches = append(matches, w.Class)
				}
				break
			}
		}
	}

	return len(matches), matches
}

// checkNiriApps checks app patterns against Niri windows using niri msg
func checkNiriApps(patterns []string) (int, []string) {
	cmd := exec.Command("niri", "msg", "windows")
	out, err := cmd.Output()
	if err != nil {
		return 0, nil
	}

	text := string(out)
	var matches []string
	seen := make(map[string]bool)

	for _, line := range strings.Split(text, "\n") {
		if strings.HasPrefix(line, "  App ID: ") {
			appID := strings.Trim(strings.TrimPrefix(line, "  App ID: "), `"`)
			if appID == "" {
				continue
			}
			lcAppID := toLower(appID)
			for _, p := range patterns {
				if stringsContains(lcAppID, toLower(p)) {
					if !seen[appID] {
						seen[appID] = true
						matches = append(matches, appID)
					}
					break
				}
			}
		}
	}

	return len(matches), matches
}

// checkProcApps checks app patterns against running processes via /proc
func checkProcApps(patterns []string) (int, []string) {
	entries, err := os.ReadDir("/proc")
	if err != nil {
		return 0, nil
	}

	var matches []string
	seen := make(map[string]bool)

	for _, e := range entries {
		if !e.IsDir() {
			continue
		}

		// Check if it's a PID (numeric directory)
		name := e.Name()
		if len(name) > 0 && name[0] >= '0' && name[0] <= '9' {
			// Try to read comm and exe
			commPath := "/proc/" + name + "/comm"
			if comm, err := os.ReadFile(commPath); err == nil {
				commStr := strings.TrimSpace(string(comm))
				lcComm := toLower(commStr)
				for _, p := range patterns {
					if stringsContains(lcComm, toLower(p)) {
						if !seen[commStr] {
							seen[commStr] = true
							matches = append(matches, commStr)
						}
						break
					}
				}
			}
		}
	}

	return len(matches), matches
}

// Helper functions
func toLower(s string) string {
	var result []byte
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c >= 'A' && c <= 'Z' {
			c += 32
		}
		result = append(result, c)
	}
	return string(result)
}

func stringsContains(haystack, needle string) bool {
	return len(haystack) >= len(needle) &&
		(len(needle) == 0 ||
			strings.Contains(haystack, needle) ||
			strings.HasPrefix(haystack, needle) ||
			strings.HasSuffix(haystack, needle))
}
