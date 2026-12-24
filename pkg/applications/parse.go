package applications

import (
	"bufio"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

func parseEntry(path, id, locale string) (Entry, error) {
	file, err := os.Open(path)
	if err != nil {
		return Entry{}, err
	}
	defer file.Close()
	sections := map[string]map[string]string{}
	section := ""
	scanner := bufio.NewScanner(file)
	scanner.Buffer(make([]byte, 4096), 1024*1024)
	for scanner.Scan() {
		line := strings.TrimSpace(strings.TrimSuffix(scanner.Text(), "\r"))
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		if strings.HasPrefix(line, "[") && strings.HasSuffix(line, "]") {
			section = strings.TrimSpace(line[1 : len(line)-1])
			if sections[section] == nil {
				sections[section] = make(map[string]string)
			}
			continue
		}
		key, value, ok := strings.Cut(line, "=")
		if ok && section != "" {
			sections[section][strings.TrimSpace(key)] = strings.TrimSpace(value)
		}
	}
	if err := scanner.Err(); err != nil {
		return Entry{}, err
	}
	main := sections["Desktop Entry"]
	if main["Type"] != "Application" {
		return Entry{}, fmt.Errorf("not an application entry")
	}
	entry := Entry{
		ID:               id,
		Path:             path,
		Name:             localized(main, "Name", locale),
		GenericName:      localized(main, "GenericName", locale),
		Comment:          localized(main, "Comment", locale),
		Icon:             unescape(main["Icon"]),
		Exec:             unescape(main["Exec"]),
		Categories:       parseStringList(main["Categories"]),
		Keywords:         parseStringList(localized(main, "Keywords", locale)),
		MimeTypes:        parseStringList(main["MimeType"]),
		WorkingDirectory: unescape(main["Path"]),
		StartupWMClass:   unescape(main["StartupWMClass"]),
		TryExec:          unescape(main["TryExec"]),
		DBusActivatable:  parseBool(main["DBusActivatable"]),
		NoDisplay:        parseBool(main["NoDisplay"]),
		Hidden:           parseBool(main["Hidden"]),
		Terminal:         parseBool(main["Terminal"]),
		OnlyShowIn:       parseStringList(main["OnlyShowIn"]),
		NotShowIn:        parseStringList(main["NotShowIn"]),
	}
	entry.Command, _ = splitExec(entry.Exec)
	for _, actionID := range parseStringList(main["Actions"]) {
		actionGroup := sections["Desktop Action "+actionID]
		if actionGroup == nil {
			continue
		}
		entry.Actions = append(entry.Actions, Action{
			ID:   actionID,
			Name: localized(actionGroup, "Name", locale),
			Exec: unescape(actionGroup["Exec"]),
		})
	}
	return entry, nil
}

func applicationDirs() []string {
	home, _ := os.UserHomeDir()
	dataHome := os.Getenv("XDG_DATA_HOME")
	if dataHome == "" {
		dataHome = filepath.Join(home, ".local", "share")
	}
	dataDirs := os.Getenv("XDG_DATA_DIRS")
	if dataDirs == "" {
		dataDirs = "/usr/local/share:/usr/share"
	}
	result := make([]string, 0)
	seen := make(map[string]bool)
	add := func(base string) {
		if base == "" {
			return
		}
		path, err := filepath.Abs(filepath.Join(base, "applications"))
		if err != nil {
			return
		}
		if !seen[path] {
			seen[path] = true
			result = append(result, path)
		}
	}
	add(dataHome)
	for _, base := range strings.Split(dataDirs, ":") {
		add(strings.TrimSpace(base))
	}
	return result
}

func localeName() string {
	for _, key := range []string{"LC_ALL", "LC_MESSAGES", "LANG"} {
		if value := os.Getenv(key); value != "" {
			value = strings.SplitN(value, ".", 2)[0]
			value = strings.SplitN(value, "@", 2)[0]
			return value
		}
	}
	return "C"
}

func localized(values map[string]string, key, locale string) string {
	if locale != "" && locale != "C" && locale != "POSIX" {
		parts := strings.Split(locale, "_")
		for end := len(parts); end > 0; end-- {
			candidate := key + "[" + strings.Join(parts[:end], "_") + "]"
			if value, ok := values[candidate]; ok {
				return unescape(value)
			}
		}
		if value, ok := values[key+"["+locale+"]"]; ok {
			return unescape(value)
		}
	}
	return unescape(values[key])
}

func parseStringList(value string) []string {
	value = strings.TrimSpace(value)
	if value == "" {
		return []string{}
	}
	result := make([]string, 0)
	for _, item := range strings.Split(value, ";") {
		if item = unescape(strings.TrimSpace(item)); item != "" {
			result = append(result, item)
		}
	}
	return result
}

func unescape(value string) string {
	replacer := strings.NewReplacer(`\s`, " ", `\n`, "\n", `\t`, "\t", `\r`, "\r", `\\`, `\`)
	return replacer.Replace(value)
}

func parseBool(value string) bool {
	return strings.EqualFold(strings.TrimSpace(value), "true")
}

func entryAllowed(entry Entry) bool {
	current := make(map[string]bool)
	for _, desktop := range strings.Split(os.Getenv("XDG_CURRENT_DESKTOP"), ":") {
		if desktop = strings.TrimSpace(desktop); desktop != "" {
			current[desktop] = true
		}
	}
	if len(entry.OnlyShowIn) > 0 {
		allowed := false
		for _, desktop := range entry.OnlyShowIn {
			allowed = allowed || current[desktop]
		}
		if !allowed {
			return false
		}
	}
	for _, desktop := range entry.NotShowIn {
		if current[desktop] {
			return false
		}
	}
	return true
}

func tryExecAvailable(command string) bool {
	if command == "" {
		return true
	}
	if strings.ContainsRune(command, filepath.Separator) {
		info, err := os.Stat(command)
		return err == nil && !info.IsDir() && info.Mode()&0o111 != 0
	}
	_, err := exec.LookPath(command)
	return err == nil
}

func scoreEntry(entry Entry, query string) int {
	name := strings.ToLower(entry.Name)
	command := strings.ToLower(strings.Join(entry.Command, " "))
	executable := ""
	if len(entry.Command) > 0 {
		executable = strings.ToLower(filepath.Base(entry.Command[0]))
	}
	comment := strings.ToLower(entry.Comment)
	generic := strings.ToLower(entry.GenericName)
	score := 0
	if name == query {
		score += 100
	} else if strings.HasPrefix(name, query) {
		score += 80
	} else if strings.Contains(name, query) {
		score += 60
	}
	if strings.Contains(command, query) {
		score += 40
	}
	if strings.Contains(executable, query) {
		score += 50
	}
	if strings.Contains(comment, query) {
		score += 30
	}
	if strings.Contains(generic, query) {
		score += 25
	}
	for _, keyword := range entry.Keywords {
		if strings.Contains(strings.ToLower(keyword), query) {
			score += 20
			break
		}
	}
	return score
}
