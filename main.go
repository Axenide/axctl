package main

import (
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/signal"
	"path/filepath"
	"runtime/debug"
	"strings"
	"syscall"

	"axctl/pkg/config"
	"axctl/pkg/ipc"
	"axctl/pkg/ipc/hyprland"
	"axctl/pkg/ipc/mango"
	"axctl/pkg/ipc/niri"
	"axctl/pkg/server"
)

var Version = "dev"

func main() {
	if len(os.Args) >= 2 {
		switch os.Args[1] {
		case "--version", "-v", "version":
			printVersion()
			return
		case "docs", "skill":
			os.Exit(runDocsCommand(os.Args[1], os.Args[2:], os.Stdout, os.Stderr))
		case "source":
			os.Exit(runSourceCommand(os.Args[2:], os.Stdout, os.Stderr))
		}
	}

	if len(os.Args) < 2 {
		usage()
		return
	}

	customConfigPath := ""

	// Parse -c flag before command (only for daemon command)
	i := 1
	for i < len(os.Args) && os.Args[i] != "daemon" {
		if os.Args[i] == "-c" && i+1 < len(os.Args) {
			customConfigPath = os.Args[i+1]
			i += 2
		} else {
			break
		}
	}

	// Shift args to remove parsed flags
	remainingArgs := os.Args[i:]
	switch remainingArgs[0] {
	case "daemon":
		runDaemon(customConfigPath)
	case "subscribe":
		runSubscribe()
	case "media":
		os.Exit(runMediaCLI(remainingArgs[1:], os.Stdout, os.Stderr))
	case "clipboard":
		os.Exit(runClipboardCLI(remainingArgs[1:], os.Stdin, os.Stdout, os.Stderr))
	case "window", "workspace", "monitor", "layout", "config", "system", "darkmode", "brightness", "overview", "application", "icon", "notification":
		if len(remainingArgs) < 2 {
			usage()
			return
		}
		handleRPC(remainingArgs[0], remainingArgs[1:])
	default:
		usage()
	}
}

func printVersion() {
	version := Version
	if version == "dev" {
		if bi, ok := debug.ReadBuildInfo(); ok {
			if bi.Main.Version != "" && bi.Main.Version != "(devel)" {
				version = bi.Main.Version
			}
		}
	}

	fmt.Printf("axctl %s\n", version)
}

func usage() {
	fmt.Println("Usage: axctl [-c <path>] <command> <action> [args]")
	fmt.Println("\nOptions:")
	fmt.Println("  -c <path>                 Use custom config file path (daemon only)")
	fmt.Println("\nCommands:")
	fmt.Println("  docs [topic]              Read or search bundled documentation (see docs --help)")
	fmt.Println("  skill                     Print the bundled agent guide")
	fmt.Println("  source <command> [args]     Read bundled source (see source --help)")
	fmt.Println("  daemon                    Start the IPC daemon")
	fmt.Println("  subscribe                 Stream events from the daemon")
	fmt.Println("\n  window <action> [args]")
	fmt.Println("    list                    List all windows")
	fmt.Println("    active                  Get active window ID")
	fmt.Println("    focus <id>              Focus a window")
	fmt.Println("    focus-dir <l|r|u|d>     Focus in direction")
	fmt.Println("    close [id]              Close a window")
	fmt.Println("    move <dir> [id]         Move window")
	fmt.Println("    resize <w> <h> [id]     Resize window")
	fmt.Println("    toggle-floating [id]    Toggle floating")
	fmt.Println("    fullscreen <0|1> [id]   Set fullscreen")
	fmt.Println("    maximize <0|1> [id]     Set maximized")
	fmt.Println("    fake-fullscreen <0|1> [id] Toggle fake fullscreen")
	fmt.Println("    pin <0|1> [id]          Pin window")
	fmt.Println("    toggle-group [id]       Toggle window group (Hyprland)")
	fmt.Println("    group-nav <f|b>         Navigate group tabs")
	fmt.Println("    layout-prop <k> <v> [id] Set Mango scroller layout property")
	fmt.Println("    move-pixel <x> <y> [id] Move window exactly by pixel")
	fmt.Println("    move-to-workspace-silent <ws> [id] Move window silently")
	fmt.Println("\n  workspace <action> [args]")
	fmt.Println("    list                    List all workspaces")
	fmt.Println("    active                  Get active workspace")
	fmt.Println("    switch <id>             Switch workspace")
	fmt.Println("    move-to <ws_id> [win_id] Move window to workspace")
	fmt.Println("    toggle-special [name]   Toggle special workspace")
	fmt.Println("\n  overview <action>")
	fmt.Println("    toggle                  Toggle the compositor overview (Niri/Mango)")
	fmt.Println("\n  application <action>")
	fmt.Println("    list                    List visible desktop applications")
	fmt.Println("    search <query>          Search desktop applications")
	fmt.Println("    get <id>                Get a desktop application")
	fmt.Println("    launch <id> [action]    Launch an application or desktop action")
	fmt.Println("\n  icon resolve <name> [size]")
	fmt.Println("\n  notification <action> [id]")
	fmt.Println("    list                    List notification history")
	fmt.Println("    active                  List active notifications")
	fmt.Println("    dismiss <id>            Dismiss an active notification")
	fmt.Println("\n  media <action> [args]     List, inspect, and control MPRIS players (see media --help)")
	fmt.Println("  clipboard <action>       Copy, paste, and query clipboard history (see clipboard --help)")
	fmt.Println("\n  monitor <action> [args]")
	fmt.Println("    list                    List all monitors")
	fmt.Println("    focus <id>              Focus monitor")
	fmt.Println("    move-to <mon_id> [win_id] Move window to monitor")
	fmt.Println("    set-dpms <mon_id> <0|1> Set DPMS on/off")
	fmt.Println("\n  layout <action> [args]")
	fmt.Println("    list                    List available layouts (compositor introspection + static fallback)")
	fmt.Println("    current                 Show the active layout")
	fmt.Println("    set <name>              Set layout by name")
	fmt.Println("    next [wrap=0|1]         Cycle to the next layout (wrap by default)")
	fmt.Println("    prev [wrap=0|1]         Cycle to the previous layout (wrap by default)")
	fmt.Println("\n  config <action> [args]")
	fmt.Println("    get <key>               Get config value")
	fmt.Println("    set <key> <value>       Set config key")
	fmt.Println("                            Keys: gaps.inner, gaps.outer, border.width,")
	fmt.Println("                                  border.active_color, border.inactive_color,")
	fmt.Println("                                  opacity.active, opacity.inactive,")
	fmt.Println("                                  border.rounding, blur.enabled, blur.size,")
	fmt.Println("                                  blur.passes, shadow.enabled, shadow.size,")
	fmt.Println("                                  shadow.color, animations.enabled")
	fmt.Println("    batch <json_string>     Batch apply configs")
	fmt.Println("    apply <json_string>     Apply declarative universal config payload")
	fmt.Println("    raw-batch <command>     Send raw compositor batch command")
	fmt.Println("    get-animations          Get animation configs")
	fmt.Println("    bind-key <mods> <key> <cmd> Bind a key")
	fmt.Println("    unbind-key <mods> <key> Unbind a key")
	fmt.Println("    keybinds-batch <json>   Batch bind/unbind keys (structured JSON)")
	fmt.Println("    reload                  Reload config")
	fmt.Println("\n  system <action> [args]")
	fmt.Println("    execute <cmd>           Execute command")
	fmt.Println("    get-cursor-position     Get absolute cursor position")
	fmt.Println("    switch-keyboard-layout [next|prev|index] Switch keyboard layout")
	fmt.Println("    set-keyboard-layouts <layouts> [variants] Set keyboard layouts (e.g. \"us,es\" \"altgr-intl,\")")
	fmt.Println("    idle-inhibit <0|1>      Inhibit or allow compositor session idle")
	fmt.Println("    idle-wait <ms>          Block until session is idle for <ms> milliseconds (honors inhibitors)")
	fmt.Println("    resume-wait <ms>        Block until session activity resumes after idle")
	fmt.Println("    is-idle <ms>            Check if session has been idle for <ms> milliseconds (returns true/false)")
	fmt.Println("    input-idle-wait <ms>    Block until physical input is idle (ignores inhibitors)")
	fmt.Println("    input-resume-wait <ms>  Block until physical input resumes")
	fmt.Println("    is-input-idle <ms>      Check if physical input is idle (returns true/false)")
	fmt.Println("    is-inhibited            Check if axctl has idle inhibited (returns true/false)")
	fmt.Println("    idle-monitor-create [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1] Create an idle monitor")
	fmt.Println("    idle-monitor-update <id> [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1] Update an idle monitor")
	fmt.Println("    idle-monitor-get <id>   Get idle monitor state")
	fmt.Println("    idle-monitor-destroy <id> Destroy an idle monitor")
	fmt.Println("    idle-inhibitor-create [enabled 0|1] Create an idle inhibitor")
	fmt.Println("    idle-inhibitor-set <id> <0|1> Enable/disable an idle inhibitor")
	fmt.Println("    idle-inhibitor-get <id> Get idle inhibitor state")
	fmt.Println("    idle-inhibitor-destroy <id> Destroy an idle inhibitor")
	fmt.Println("    inhibit-system <0|1>    Enable or disable system-wide idle inhibition (systemd)")
	fmt.Println("    is-system-inhibited   Check if system-wide idle inhibition is active")
	fmt.Println("    app-inhibit-check [patterns...] Check matching apps (default: vlc,mpv,firefox,chromium,chrome,brave,vivaldi,steam)")
	fmt.Println("    media-inhibit-check   Check for active audio/media (PulseAudio/PipeWire)")
	fmt.Println("    get-capabilities        Get compositor capabilities")
	fmt.Println("    get-compositor          Get the compositor backend name (hyprland/niri/mango/unknown)")
	fmt.Println("    keymon-status           Show modifier-alone key monitor state (binds, devices, errors)")
	fmt.Println("    exit                    Exit compositor")
	fmt.Println("\n  darkmode <action>")
	fmt.Println("    on                      Set system color-scheme to prefer-dark")
	fmt.Println("    off                     Set system color-scheme to prefer-light")
	fmt.Println("    toggle                  Toggle dark/light color-scheme")
	fmt.Println("    status                  Show current color-scheme state")
	fmt.Println("\n  brightness <action> [args]")
	fmt.Println("    list [monitor]          List brightness devices (0..1 if known)")
	fmt.Println("    get <monitor>           Get current brightness for one device")
	fmt.Println("    set <monitor> <0..1>    Set brightness (0..1) for one device or all")
	fmt.Println("    adjust <monitor> <+/-0..1> Adjust brightness by delta")
	fmt.Println("    save [monitor]          Save current brightness to XDG config")
	fmt.Println("    restore [monitor]       Restore previously saved brightness")
}

func socketExists(path string) bool {
	if stat, err := os.Stat(path); err == nil && !stat.IsDir() {
		return true
	}
	return false
}

// defaultSocketPath returns the conventional per-user socket path.
// XDG_RUNTIME_DIR (/run/user/<uid>, mode 0700) keeps the socket out of the
// shared /tmp namespace, where a second local account could squat the path
// and either block the daemon or impersonate it. Tests and operators can
// override the location with AXCTL_SOCKET.
func defaultSocketPath() string {
	if p := os.Getenv("AXCTL_SOCKET"); p != "" {
		return p
	}
	if runtime := os.Getenv("XDG_RUNTIME_DIR"); runtime != "" {
		return filepath.Join(runtime, "axctl.sock")
	}
	return fmt.Sprintf("/tmp/axctl-%d.sock", os.Getuid())
}

func findLatestSocket(pattern string) string {
	matches, err := filepath.Glob(pattern)
	if err != nil || len(matches) == 0 {
		return ""
	}

	// Filter out lock files
	var filtered []string
	for _, m := range matches {
		if !strings.HasSuffix(m, ".lock") {
			filtered = append(filtered, m)
		}
	}
	matches = filtered
	if len(matches) == 0 {
		return ""
	}

	if len(matches) == 1 {
		return matches[0]
	}

	var latest string
	var latestTime int64
	for _, m := range matches {
		if fi, err := os.Stat(m); err == nil {
			if fi.ModTime().UnixNano() > latestTime {
				latestTime = fi.ModTime().UnixNano()
				latest = m
			}
		}
	}
	if latest == "" {
		return matches[0]
	}
	return latest
}

func runDaemon(customConfigPath string) {
	var comp ipc.Compositor
	var detectErr error
	if mango.SessionDetected() {
		comp, detectErr = mango.New()
	} else if comp, detectErr = hyprland.New(); detectErr != nil {
		if comp, detectErr = niri.New(); detectErr != nil {
			comp, detectErr = mango.New()
		}
	}
	if detectErr == nil {
		fmt.Printf("Detected compositor: %T\n", comp)
	} else {
		comp = nil
		fmt.Printf("No supported compositor detected; starting without compositor-dependent features: %v\n", detectErr)
	}
	fmt.Println("Creating server...")

	socketPath := defaultSocketPath()

	// Single instance check
	if conn, err := net.Dial("unix", socketPath); err == nil {
		conn.Close()
		fmt.Println("Error: axctl daemon is already running.")
		os.Exit(1)
	}
	if err := os.Remove(socketPath); err != nil && !os.IsNotExist(err) {
		fmt.Printf("Warning: could not remove stale socket %s: %v\n", socketPath, err)
	}

	srv := server.New(comp, socketPath)
	srv.StartServices()

	fmt.Printf("Starting axctl daemon on %s\n", socketPath)

	// Load TOML config if it exists
	var cfgWatcher *config.ConfigWatcher
	configPath := customConfigPath
	if configPath == "" {
		configPath = config.DefaultConfigPath()
	}
	if _, statErr := os.Stat(configPath); statErr == nil {
		cfg, cfgErr := config.LoadConfig(configPath)
		if cfgErr != nil {
			fmt.Printf("[axctl-config] Error loading config: %v\n", cfgErr)
		} else {
			fmt.Printf("[axctl-config] Loaded config from %s\n", configPath)
			if options := cfg.Clipboard; options != nil && options.Enabled != nil && *options.Enabled {
				if err := srv.StartClipboard(options.History != nil && *options.History); err != nil {
					fmt.Printf("Warning: Failed to start clipboard manager: %v\n", err)
				}
			}
			if comp != nil {
				configDir := filepath.Dir(configPath)
				if applyErr := config.ApplyConfig(cfg, comp, configDir); applyErr != nil {
					fmt.Printf("[axctl-config] Error applying config: %v\n", applyErr)
				} else {
					srv.SeedConfigState(cfg.ToIPCConfig())
				}
			}
		}

		if comp != nil {
			watcher, watchErr := config.NewConfigWatcher()
			if watchErr != nil {
				fmt.Printf("[axctl-config] Warning: could not start watcher: %v\n", watchErr)
			} else {
				configDir := filepath.Dir(configPath)
				watcher.Start(configPath, func(newCfg *config.TOMLConfig) {
					fmt.Println("[axctl-config] Config changed, reloading...")
					if applyErr := config.ApplyConfig(newCfg, comp, configDir); applyErr != nil {
						fmt.Printf("[axctl-config] Error applying config: %v\n", applyErr)
					} else {
						srv.SeedConfigState(newCfg.ToIPCConfig())
					}
				})
				cfgWatcher = watcher
			}
		}
	} else if comp != nil {
		fmt.Printf("[axctl-config] No config file at %s, skipping\n", configPath)
	} else {
		fmt.Println("[axctl-config] Skipping compositor configuration without a supported compositor")
	}

	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGINT, syscall.SIGTERM)

	go func() {
		if err := srv.Start(); err != nil {
			fmt.Printf("Server error: %v\n", err)
			os.Exit(1)
		}
	}()

	<-sig
	srv.Close()
	if cfgWatcher != nil {
		cfgWatcher.Stop()
	}
	os.Remove(socketPath)
}

func runSubscribe() {
	socketPath := defaultSocketPath()
	conn, err := net.Dial("unix", socketPath)
	if err != nil {
		fmt.Printf("Error connecting to daemon: %v\n", err)
		os.Exit(1)
	}
	defer conn.Close()

	req := map[string]interface{}{
		"id":     1,
		"method": "System.Subscribe",
		"params": map[string]interface{}{},
	}
	json.NewEncoder(conn).Encode(req)

	dec := json.NewDecoder(conn)
	for {
		var msg json.RawMessage
		if err := dec.Decode(&msg); err != nil {
			fmt.Printf("Connection closed or error: %v\n", err)
			os.Exit(1)
		}
		var notif struct {
			JSONRPC string `json:"jsonrpc"`
		}
		if err := json.Unmarshal(msg, &notif); err == nil && notif.JSONRPC == "2.0" {
			fmt.Println(string(msg))
		}
	}
}

func handleRPC(category string, args []string) {
	action := args[0]
	method := fmt.Sprintf("%s.%s", capitalize(category), capitalize(action))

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
				return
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
				return
			}
			params["value"] = v
		} else if len(args) > 1 {
			var v float64
			if _, scanErr := fmt.Sscanf(args[1], "%f", &v); scanErr != nil {
				fmt.Printf("Error: invalid brightness value %q (expected 0..1)\n", args[1])
				return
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
				return
			}
			params["delta"] = d
		} else if len(args) > 1 {
			var d float64
			if _, scanErr := fmt.Sscanf(args[1], "%f", &d); scanErr != nil {
				fmt.Printf("Error: invalid delta %q\n", args[1])
				return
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
				return
			}
			params["size"] = size
		}
	case "Notification.Dismiss", "Notification.Close", "Notification.Delete":
		if len(args) > 1 {
			var id uint32
			if _, scanErr := fmt.Sscanf(args[1], "%d", &id); scanErr != nil {
				fmt.Printf("Error: invalid notification ID %q\n", args[1])
				return
			}
			params["id"] = id
		}
	}

	socketPath := defaultSocketPath()
	conn, err := net.Dial("unix", socketPath)
	if err != nil {
		fmt.Printf("Error connecting to daemon: %v\n", err)
		return
	}
	defer conn.Close()

	req := map[string]interface{}{
		"id":     1,
		"method": method,
		"params": params,
	}
	json.NewEncoder(conn).Encode(req)

	var resp struct {
		Result interface{} `json:"result"`
		Error  string      `json:"error"`
	}
	json.NewDecoder(conn).Decode(&resp)

	if resp.Error != "" {
		fmt.Printf("Error: %s\n", resp.Error)
		return
	}

	if s, ok := resp.Result.(string); ok {
		if s == "ok" {
			fmt.Println("Success")
		} else {
			// Scalar string results print bare, without JSON quotes.
			fmt.Println(s)
		}
		return
	}

	out, _ := json.MarshalIndent(resp.Result, "", "  ")
	fmt.Println(string(out))
}

func capitalize(s string) string {
	if len(s) == 0 {
		return ""
	}
	parts := strings.Split(s, "-")
	for i, p := range parts {
		if len(p) > 0 {
			parts[i] = fmt.Sprintf("%c%s", p[0]-32, p[1:])
		}
	}
	return strings.Join(parts, "")
}
