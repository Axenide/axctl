package applications

import (
	"context"
	"fmt"
	"os"
	"strings"
	"time"

	"github.com/godbus/dbus/v5"
)

func splitExec(value string) ([]string, error) {
	var args []string
	var token strings.Builder
	var quote rune
	escaped := false
	started := false
	for _, r := range value {
		if escaped {
			token.WriteRune(r)
			escaped = false
			started = true
			continue
		}
		if quote == '\'' {
			if r == '\'' {
				quote = 0
				started = true
				continue
			}
			token.WriteRune(r)
			started = true
			continue
		}
		if r == '\\' {
			escaped = true
			started = true
			continue
		}
		if r == '"' && quote == '"' {
			quote = 0
			started = true
			continue
		}
		if (r == '"' || r == '\'') && quote == 0 {
			quote = r
			started = true
			continue
		}
		if (r == ' ' || r == '\t') && quote == 0 {
			if started {
				args = append(args, token.String())
				token.Reset()
				started = false
			}
			continue
		}
		token.WriteRune(r)
		started = true
	}
	if escaped || quote != 0 {
		return nil, fmt.Errorf("invalid desktop Exec value: unmatched quote or escape")
	}
	if started {
		args = append(args, token.String())
	}
	return args, nil
}

func expandExec(value string, entry Entry, uris []string) ([]string, error) {
	args, err := splitExec(value)
	if err != nil {
		return nil, err
	}
	result := make([]string, 0, len(args)+2)
	for _, arg := range args {
		if arg == "%i" {
			if entry.Icon != "" {
				result = append(result, "--icon", entry.Icon)
			}
			continue
		}
		if arg == "%f" || arg == "%u" {
			if len(uris) > 0 {
				result = append(result, uris[0])
			}
			continue
		}
		if arg == "%F" || arg == "%U" {
			result = append(result, uris...)
			continue
		}
		var expanded strings.Builder
		for i := 0; i < len(arg); i++ {
			if arg[i] != '%' || i+1 >= len(arg) {
				expanded.WriteByte(arg[i])
				continue
			}
			i++
			switch arg[i] {
			case 'c':
				expanded.WriteString(entry.Name)
			case 'k':
				expanded.WriteString(entry.Path)
			case '%':
				expanded.WriteByte('%')
			case 'f', 'F', 'u', 'U', 'i':
			default:
				return nil, fmt.Errorf("unsupported desktop Exec field code %%%c", arg[i])
			}
		}
		if expanded.Len() > 0 {
			result = append(result, expanded.String())
		}
	}
	return result, nil
}

func terminalCommand(command []string) ([]string, error) {
	terminal := strings.TrimSpace(os.Getenv("TERMINAL"))
	if terminal == "" {
		return nil, fmt.Errorf("application requires a terminal but TERMINAL is not set")
	}
	args, err := splitExec(terminal)
	if err != nil || len(args) == 0 {
		return nil, fmt.Errorf("invalid TERMINAL value")
	}
	args = append(args, "-e")
	return append(args, command...), nil
}

func activateDBus(entry Entry, actionID string, uris []string) error {
	conn, err := dbus.ConnectSessionBus()
	if err != nil {
		return err
	}
	defer conn.Close()
	appID := strings.TrimSuffix(entry.ID, ".desktop")
	object := strings.ReplaceAll(strings.ReplaceAll(appID, ".", "/"), "-", "_")
	path := dbus.ObjectPath("/" + object)
	if !path.IsValid() {
		return fmt.Errorf("invalid D-Bus application object path for %s", entry.ID)
	}
	busObject := conn.Object(appID, path)
	platformData := map[string]dbus.Variant{}
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	var method string
	var args []any
	switch {
	case actionID != "":
		method = "org.freedesktop.Application.ActivateAction"
		args = []any{actionID, []dbus.Variant{}, platformData}
	case len(uris) > 0:
		method = "org.freedesktop.Application.Open"
		args = []any{uris, platformData}
	default:
		method = "org.freedesktop.Application.Activate"
		args = []any{platformData}
	}
	return busObject.CallWithContext(ctx, method, 0, args...).Err
}

func unsetEnv(environment []string, key string) []string {
	result := make([]string, 0, len(environment))
	prefix := key + "="
	for _, value := range environment {
		if !strings.HasPrefix(value, prefix) {
			result = append(result, value)
		}
	}
	return result
}
