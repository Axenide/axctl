package idle

import (
	"os/exec"
	"strings"
)

// commandOutput is the seam for tests; production runs real commands.
var commandOutput = func(name string, args ...string) ([]byte, error) {
	return exec.Command(name, args...).Output()
}

// runPactlListSinkInputs is the seam for tests; production runs pactl.
var runPactlListSinkInputs = func() ([]byte, error) {
	return commandOutput("pactl", "list", "sink-inputs")
}

func checkMediaApps() (int, []string) {
	out, err := runPactlListSinkInputs()
	if err != nil {
		return 0, nil
	}

	text := string(out)
	if strings.TrimSpace(text) == "" {
		return 0, nil
	}

	mediaBlacklist := []string{
		"speech-dispatcher",
		"speech-dispatcher-dummy",
		"sndio",
		"pipewire",
		"wireplumber",
		"galene",
	}

	var count int
	var block strings.Builder
	seen := make(map[string]bool)

	for _, line := range strings.Split(text, "\n") {
		trimmed := strings.TrimLeft(line, " ")
		isHeader := strings.HasPrefix(trimmed, "Sink Input #") || strings.HasPrefix(trimmed, "SinkInput #")

		if isHeader {
			if block.Len() > 0 && sinkInputCounts(block.String()) {
				if app := extractAppName(block.String()); app != "" && !seen[app] {
					if !isBlacklisted(app, mediaBlacklist) {
						seen[app] = true
						count++
					}
				}
			}
			block.Reset()
		}

		block.WriteString(line)
		block.WriteString("\n")
	}

	if block.Len() > 0 && sinkInputCounts(block.String()) {
		if app := extractAppName(block.String()); app != "" && !seen[app] {
			if !isBlacklisted(app, mediaBlacklist) {
				seen[app] = true
				count++
			}
		}
	}

	var apps []string
	for app := range seen {
		apps = append(apps, app)
	}

	return count, apps
}

func isBlacklisted(app string, blacklist []string) bool {
	lcApp := strings.ToLower(app)
	for _, b := range blacklist {
		if strings.Contains(lcApp, strings.ToLower(b)) {
			return true
		}
	}
	return false
}

func sinkInputCounts(block string) bool {
	lines := strings.Split(block, "\n")
	for _, line := range lines {
		t := strings.TrimSpace(line)
		if strings.EqualFold(t, "Corked: yes") {
			return false
		}
		if strings.EqualFold(t, "Mute: yes") {
			return false
		}
	}
	return true
}

func extractAppName(block string) string {
	lines := strings.Split(block, "\n")
	var inProps bool

	for _, line := range lines {
		trimmed := strings.TrimSpace(line)

		if trimmed == "Properties:" {
			inProps = true
			continue
		}

		if !inProps {
			continue
		}

		if trimmed == "" {
			continue
		}

		if !strings.HasPrefix(line, "\t") && !strings.HasPrefix(line, " ") {
			break
		}

		if strings.HasPrefix(trimmed, "application.name = ") {
			name := strings.Trim(strings.TrimPrefix(trimmed, "application.name = "), `"`)
			return name
		}
		if strings.HasPrefix(trimmed, "application.process.binary = ") {
			name := strings.Trim(strings.TrimPrefix(trimmed, "application.process.binary = "), `"`)
			return name
		}
		if strings.HasPrefix(trimmed, "media.name = ") {
			name := strings.Trim(strings.TrimPrefix(trimmed, "media.name = "), `"`)
			return name
		}
	}

	return ""
}
