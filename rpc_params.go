package main

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
)

// buildRPCParams translates positional CLI args for method into RPC params.
// The second result is true when validation already printed an error and the
// caller must abort without contacting the daemon (historical CLI behavior).
func buildRPCParams(method string, args []string) (map[string]interface{}, bool) {
	params := make(map[string]interface{})

	switch method {
	case "Window.Focus":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Window.FocusDir":
		if len(args) > 1 {
			params["direction"] = args[1]
		}
	case "Window.Close":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Window.Move":
		if len(args) > 1 {
			params["direction"] = args[1]
		}
		if len(args) > 2 {
			params["id"] = args[2]
		}
	case "Window.Resize":
		if len(args) > 2 {
			var w, h int
			fmt.Sscanf(args[1], "%d", &w)
			fmt.Sscanf(args[2], "%d", &h)
			params["width"] = w
			params["height"] = h
		}
		if len(args) > 3 {
			params["id"] = args[3]
		}
	case "Window.ToggleFloating":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Window.Fullscreen":
		if len(args) > 1 {
			params["state"] = args[1] == "1"
		}
		if len(args) > 2 {
			params["id"] = args[2]
		}
	case "Window.Maximize":
		if len(args) > 1 {
			params["state"] = args[1] == "1"
		}
		if len(args) > 2 {
			params["id"] = args[2]
		}
	case "Window.FakeFullscreen":
		if len(args) > 1 {
			params["state"] = args[1] == "1"
		}
		if len(args) > 2 {
			params["id"] = args[2]
		}
	case "Window.Pin":
		if len(args) > 1 {
			params["state"] = args[1] == "1"
		}
		if len(args) > 2 {
			params["id"] = args[2]
		}
	case "Window.ToggleGroup":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Window.GroupNav":
		if len(args) > 1 {
			params["direction"] = args[1]
		}
	case "Window.LayoutProp":
		if len(args) > 2 {
			params["key"] = args[1]
			params["value"] = args[2]
		}
		if len(args) > 3 {
			params["id"] = args[3]
		}
	case "Window.MovePixel":
		if len(args) > 2 {
			var x, y int
			fmt.Sscanf(args[1], "%d", &x)
			fmt.Sscanf(args[2], "%d", &y)
			params["x"] = x
			params["y"] = y
		}
		if len(args) > 3 {
			params["id"] = args[3]
		}
	case "Window.MoveToWorkspaceSilent":
		if len(args) > 1 {
			params["workspace_id"] = args[1]
		}
		if len(args) > 2 {
			params["window_id"] = args[2]
		}
	case "Workspace.Switch":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Workspace.MoveTo":
		if len(args) > 1 {
			params["workspace_id"] = args[1]
		}
		if len(args) > 2 {
			params["window_id"] = args[2]
		}
	case "Workspace.ToggleSpecial":
		if len(args) > 1 {
			params["name"] = args[1]
		}
	case "Monitor.Focus":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Monitor.MoveTo":
		if len(args) > 1 {
			params["monitor_id"] = args[1]
		}
		if len(args) > 2 {
			params["window_id"] = args[2]
		}
	case "Monitor.SetDpms":
		if len(args) > 1 {
			params["monitor_id"] = args[1]
		}
		if len(args) > 2 {
			params["on"] = args[2] == "1"
		}
	case "Layout.Set":
		if len(args) > 1 {
			params["name"] = args[1]
		}
	case "Layout.List":
		// No args needed
	case "Layout.Current":
	case "Layout.Next":
		if len(args) > 1 {
			params["wrap"] = args[1] == "1" || strings.EqualFold(args[1], "true")
		}
	case "Layout.Prev":
		if len(args) > 1 {
			params["wrap"] = args[1] == "1" || strings.EqualFold(args[1], "true")
		}
	case "Config.Get":
		if len(args) > 1 {
			params["key"] = args[1]
		}
	case "Config.Set":
		if len(args) > 2 {
			params["key"] = args[1]
			params["value"] = args[2]
		}
	case "Config.Apply":
		if len(args) > 1 {
			params["payload"] = args[1]
		}
	case "Config.RawBatch":
		if len(args) > 1 {
			params["command"] = args[1]
		}
	case "Config.Batch":
		if len(args) > 1 {
			var configs map[string]interface{}
			if err := json.Unmarshal([]byte(args[1]), &configs); err == nil {
				params["configs"] = configs
			} else {
				fmt.Printf("Error parsing JSON: %v\n", err)
				return params, true
			}
		}
	case "Config.BindKey":
		if len(args) > 3 {
			params["mods"] = args[1]
			params["key"] = args[2]
			params["command"] = args[3]
		}
	case "Config.UnbindKey":
		if len(args) > 2 {
			params["mods"] = args[1]
			params["key"] = args[2]
		}
	case "Config.KeybindsBatch":
		if len(args) > 1 {
			params["payload"] = args[1]
		}
	case "System.Execute":
		if len(args) > 1 {
			params["command"] = args[1]
		}
	case "System.SwitchKeyboardLayout":
		if len(args) > 1 {
			params["action"] = args[1]
		} else {
			params["action"] = "next"
		}
	case "System.SetKeyboardLayouts":
		if len(args) > 1 {
			params["layouts"] = args[1]
		}
		if len(args) > 2 {
			params["variants"] = args[2]
		}
	case "System.IdleInhibit":
		if len(args) > 1 {
			params["on"] = args[1] == "1"
		}
	case "System.IdleWait", "System.ResumeWait", "System.IsIdle", "System.InputIdleWait", "System.InputResumeWait", "System.IsInputIdle":
		if len(args) > 1 {
			var ms int
			fmt.Sscanf(args[1], "%d", &ms)
			params["timeout_ms"] = ms
		}
	case "System.IsInhibited":
		// No args needed
	case "System.IdleMonitorCreate":
		if len(args) > 1 {
			var ms int
			fmt.Sscanf(args[1], "%d", &ms)
			params["timeout_ms"] = ms
		}
		if len(args) > 2 {
			params["respect_inhibitors"] = args[2] == "1"
		}
		if len(args) > 3 {
			params["enabled"] = args[3] == "1"
		}
	case "System.IdleMonitorUpdate":
		if len(args) > 1 {
			var id int
			fmt.Sscanf(args[1], "%d", &id)
			params["id"] = id
		}
		if len(args) > 2 {
			var ms int
			fmt.Sscanf(args[2], "%d", &ms)
			params["timeout_ms"] = ms
		}
		if len(args) > 3 {
			params["respect_inhibitors"] = args[3] == "1"
		}
		if len(args) > 4 {
			params["enabled"] = args[4] == "1"
		}
	case "System.IdleMonitorGet", "System.IdleMonitorDestroy":
		if len(args) > 1 {
			var id int
			fmt.Sscanf(args[1], "%d", &id)
			params["id"] = id
		}
	case "System.IdleInhibitorCreate":
		if len(args) > 1 {
			params["enabled"] = args[1] == "1"
		}
	case "System.IdleInhibitorSet":
		if len(args) > 2 {
			var id int
			fmt.Sscanf(args[1], "%d", &id)
			params["id"] = id
			params["enabled"] = args[2] == "1"
		}
	case "System.IdleInhibitorGet", "System.IdleInhibitorDestroy":
		if len(args) > 1 {
			var id int
			fmt.Sscanf(args[1], "%d", &id)
			params["id"] = id
		}
	case "System.InhibitSystem":
		if len(args) > 1 {
			params["on"] = args[1] == "1"
		}
	case "System.IsSystemInhibited":
		// No args needed
	case "System.AppInhibitCheck":
		if len(args) > 1 {
			var patterns []string
			for i := 1; i < len(args); i++ {
				patterns = append(patterns, args[i])
			}
			params["patterns"] = patterns
		}
	case "System.MediaInhibitCheck":
		// No args needed - checks PulseAudio/PipeWire sink-inputs
	case "System.Exit":
		// No args needed - exits the compositor
	case "Darkmode.On", "Darkmode.Off", "Darkmode.Toggle", "Darkmode.Status":
		// No args needed
	case "Brightness.List":
		if len(args) > 1 {
			params["monitor"] = args[1]
		}
	case "Brightness.Get":
		if len(args) > 1 {
			params["monitor"] = args[1]
		}
	case "Brightness.Set":
		if len(args) > 2 {
			params["monitor"] = args[1]
			var v float64
			if _, scanErr := fmt.Sscanf(args[2], "%f", &v); scanErr != nil {
				fmt.Printf("Error: invalid brightness value %q (expected 0..1)\n", args[2])
				return params, true
			}
			params["value"] = v
		} else if len(args) > 1 {
			var v float64
			if _, scanErr := fmt.Sscanf(args[1], "%f", &v); scanErr != nil {
				fmt.Printf("Error: invalid brightness value %q (expected 0..1)\n", args[1])
				return params, true
			}
			params["monitor"] = ""
			params["value"] = v
		}
	case "Brightness.Adjust":
		if len(args) > 2 {
			params["monitor"] = args[1]
			var d float64
			if _, scanErr := fmt.Sscanf(args[2], "%f", &d); scanErr != nil {
				fmt.Printf("Error: invalid delta %q\n", args[2])
				return params, true
			}
			params["delta"] = d
		} else if len(args) > 1 {
			var d float64
			if _, scanErr := fmt.Sscanf(args[1], "%f", &d); scanErr != nil {
				fmt.Printf("Error: invalid delta %q\n", args[1])
				return params, true
			}
			params["monitor"] = ""
			params["delta"] = d
		}
	case "Brightness.Save":
		if len(args) > 1 {
			params["monitor"] = args[1]
		}
	case "Brightness.Restore":
		if len(args) > 1 {
			params["monitor"] = args[1]
		}
	case "Brightness.Flush":
		if len(args) > 1 {
			params["monitor"] = args[1]
		}
	case "Application.Search":
		if len(args) > 1 {
			params["query"] = strings.Join(args[1:], " ")
		}
	case "Application.Get":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Application.Launch":
		if len(args) > 1 {
			params["id"] = args[1]
		}
		if len(args) > 2 {
			params["actionId"] = args[2]
		}
	case "Icon.Resolve":
		if len(args) > 1 {
			params["name"] = args[1]
		}
		if len(args) > 2 {
			var size int
			if _, scanErr := fmt.Sscanf(args[2], "%d", &size); scanErr != nil {
				fmt.Printf("Error: invalid icon size %q\n", args[2])
				return params, true
			}
			params["size"] = size
		}
	case "Notification.Dismiss", "Notification.Close", "Notification.Delete":
		if len(args) > 1 {
			var id uint32
			if _, scanErr := fmt.Sscanf(args[1], "%d", &id); scanErr != nil {
				fmt.Printf("Error: invalid notification ID %q\n", args[1])
				return params, true
			}
			params["id"] = id
		}
	case "Network.Status", "Network.Capabilities", "Network.Devices", "Network.Routes", "Network.Profiles", "Network.Radios":
		// No args needed
	case "Network.WifiNetworks", "Network.WifiScan":
		if len(args) > 1 {
			params["device"] = args[1]
		}
	case "Network.WifiConnect":
		if len(args) > 1 {
			params["ssid"] = args[1]
		}
		if len(args) > 2 {
			params["device"] = args[2]
		}
		if len(args) > 3 {
			params["password"] = args[3]
		}
	case "Network.WifiDisconnect":
		if len(args) > 1 {
			params["device"] = args[1]
		}
	case "Network.WifiForget":
		if len(args) > 1 {
			params["ssid"] = args[1]
		}
		if len(args) > 2 {
			params["device"] = args[2]
		}
	case "Network.Activate", "Network.Deactivate":
		if len(args) > 1 {
			params["id"] = args[1]
		}
	case "Network.RadioSet":
		if len(args) > 1 {
			params["kind"] = args[1]
		}
		if len(args) > 2 {
			params["powered"] = args[2] == "1" || strings.EqualFold(args[2], "true") || strings.EqualFold(args[2], "on")
		}
		if len(args) > 3 {
			params["device"] = args[3]
		}
	case "Network.HotspotStart":
		if len(args) > 1 {
			params["ssid"] = args[1]
		}
		if len(args) > 2 {
			params["device"] = args[2]
		}
		if len(args) > 3 {
			params["password"] = args[3]
		}
	case "Network.HotspotStop":
		if len(args) > 1 {
			params["device"] = args[1]
		}
	case "Audio.Status", "Audio.Capabilities", "Audio.Cards":
		// No args needed
	case "Audio.Devices", "Audio.Streams":
		if len(args) > 1 {
			params["kind"] = args[1]
		}
	case "Audio.SinkVolume", "Audio.SourceVolume":
		if len(args) > 1 {
			params["device"] = args[1]
		}
		if len(args) > 2 {
			key, value, ok := parseAudioLevel(args[2])
			if !ok {
				fmt.Printf("Error: invalid volume level %q (use 0..1, percent, or +/-delta)\n", args[2])
				return params, true
			}
			params[key] = value
		}
	case "Audio.SinkMute", "Audio.SourceMute":
		if len(args) > 1 {
			params["device"] = args[1]
		}
		if len(args) > 2 {
			params["muted"] = parseBoolArg(args[2])
		}
	case "Audio.DefaultSink", "Audio.DefaultSource":
		if len(args) > 1 {
			params["device"] = args[1]
		}
	case "Audio.SinkPort", "Audio.SourcePort":
		if len(args) > 1 {
			params["device"] = args[1]
		}
		if len(args) > 2 {
			params["port"] = args[2]
		}
	case "Audio.SuspendSink", "Audio.SuspendSource":
		if len(args) > 1 {
			params["device"] = args[1]
		}
		if len(args) > 2 {
			params["suspended"] = parseBoolArg(args[2])
		}
	case "Audio.StreamVolume":
		if len(args) > 1 {
			index, err := strconv.ParseUint(args[1], 10, 32)
			if err != nil {
				fmt.Printf("Error: invalid stream index %q\n", args[1])
				return params, true
			}
			params["index"] = index
		}
		if len(args) > 2 {
			key, value, ok := parseAudioLevel(args[2])
			if !ok {
				fmt.Printf("Error: invalid volume level %q (use 0..1, percent, or +/-delta)\n", args[2])
				return params, true
			}
			params[key] = value
		}
		if len(args) > 3 {
			params["kind"] = args[3]
		}
	case "Audio.StreamMute":
		if len(args) > 1 {
			index, err := strconv.ParseUint(args[1], 10, 32)
			if err != nil {
				fmt.Printf("Error: invalid stream index %q\n", args[1])
				return params, true
			}
			params["index"] = index
		}
		if len(args) > 2 {
			params["muted"] = parseBoolArg(args[2])
		}
		if len(args) > 3 {
			params["kind"] = args[3]
		}
	case "Audio.StreamMove":
		if len(args) > 1 {
			index, err := strconv.ParseUint(args[1], 10, 32)
			if err != nil {
				fmt.Printf("Error: invalid stream index %q\n", args[1])
				return params, true
			}
			params["index"] = index
		}
		if len(args) > 2 {
			params["device"] = args[2]
		}
		if len(args) > 3 {
			params["kind"] = args[3]
		}
	case "Audio.StreamKill":
		if len(args) > 1 {
			index, err := strconv.ParseUint(args[1], 10, 32)
			if err != nil {
				fmt.Printf("Error: invalid stream index %q\n", args[1])
				return params, true
			}
			params["index"] = index
		}
		if len(args) > 2 {
			params["kind"] = args[2]
		}
	case "Audio.CardProfile":
		if len(args) > 1 {
			params["card"] = args[1]
		}
		if len(args) > 2 {
			params["profile"] = args[2]
		}
	}

	return params, false
}

func parseBoolArg(raw string) bool {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "1", "true", "on", "yes":
		return true
	}
	return false
}

func parseAudioLevel(raw string) (string, float64, bool) {
	if strings.HasPrefix(raw, "+") || strings.HasPrefix(raw, "-") {
		value, err := strconv.ParseFloat(raw, 64)
		if err != nil {
			return "", 0, false
		}
		return "delta", value, true
	}
	value, err := strconv.ParseFloat(strings.TrimSuffix(raw, "%"), 64)
	if err != nil {
		return "", 0, false
	}
	if strings.HasSuffix(raw, "%") || value > 1 {
		value /= 100
	}
	return "volume", value, true
}
