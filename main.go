package main

import (
	"bytes"
	"encoding/json"
	"errors"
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
	"axctl/pkg/transport"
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
	case "screenshot":
		os.Exit(runScreenshotCLI(remainingArgs[1:], os.Stdout, os.Stderr))
	case "bluetooth":
		os.Exit(handleBluetoothCLI(remainingArgs[1:], os.Stdin, os.Stdout, os.Stderr))
	case "window", "workspace", "monitor", "layout", "config", "system", "darkmode", "brightness", "overview", "application", "icon", "notification", "network", "audio":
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
	fmt.Println("  screenshot capture       Capture a monitor, window, region, or all outputs as PNG (see screenshot --help)")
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
	fmt.Println("    flush [monitor]         Apply any coalesced pending brightness now")
	fmt.Println("\n  network <action> [args]")
	fmt.Println("    status                  Show network backends, effective backend per plane, connectivity")
	fmt.Println("    capabilities            Show per-backend capabilities")
	fmt.Println("    devices                 List network devices (merged netlink + manager view)")
	fmt.Println("    routes                  List routes")
	fmt.Println("    wifi-networks [device]  List known/accessible Wi-Fi networks (no new scan)")
	fmt.Println("    wifi-scan [device]      Scan for Wi-Fi networks and list them")
	fmt.Println("    wifi-connect <ssid> [device] [password]  Connect to a Wi-Fi network (saved profile preferred)")
	fmt.Println("    wifi-disconnect <device> Disconnect a Wi-Fi device")
	fmt.Println("    wifi-forget <ssid> [device] Forget a saved Wi-Fi network")
	fmt.Println("    profiles                List saved connection profiles (Wi-Fi, Ethernet, VPN...)")
	fmt.Println("    activate <id>           Activate a saved profile by id/uuid/name")
	fmt.Println("    deactivate <id>         Deactivate an active profile by id/uuid/name")
	fmt.Println("    radios                  List radios (Wi-Fi/Bluetooth/WWAN)")
	fmt.Println("    radio-set <kind> <0|1> [device]  Power a radio kind (wifi, bluetooth, wwan) on/off")
	fmt.Println("    hotspot-start <ssid> [device] [password] Start a Wi-Fi hotspot")
	fmt.Println("    hotspot-stop <device>   Stop a hotspot by disconnecting its device")
	fmt.Println("\n  audio <action> [args]")
	fmt.Println("    status                  Show audio backend and server (default sink/source)")
	fmt.Println("    capabilities            Show audio backend capabilities")
	fmt.Println("    devices [sink|source]   List output (sink) and input (source) devices")
	fmt.Println("    streams [playback|record] List per-application streams")
	fmt.Println("    cards                   List sound cards with profiles and ports")
	fmt.Println("    sink-volume <device> <level>   Set/adjust (+/-) sink volume (0..1, %, or >1 as percent)")
	fmt.Println("    source-volume <device> <level> Set/adjust (+/-) source volume")
	fmt.Println("    sink-mute <device> <0|1>  Mute/unmute a sink")
	fmt.Println("    source-mute <device> <0|1> Mute/unmute a source")
	fmt.Println("    default-sink <device>   Set default output device")
	fmt.Println("    default-source <device> Set default input device")
	fmt.Println("    sink-port <device> <port>    Activate a sink port")
	fmt.Println("    source-port <device> <port>  Activate a source port")
	fmt.Println("    suspend-sink <device> <0|1>  Suspend/resume a sink (PulseAudio only)")
	fmt.Println("    suspend-source <device> <0|1> Suspend/resume a source (PulseAudio only)")
	fmt.Println("    stream-volume <index> <level> [playback|record] Set/adjust stream volume")
	fmt.Println("    stream-mute <index> <0|1> [playback|record] Mute/unmute a stream")
	fmt.Println("    stream-move <index> <device> [playback|record] Move a stream to a device")
	fmt.Println("    stream-kill <index> [playback|record] Kill a stream")
	fmt.Println("    card-profile <card> <profile> Activate a sound-card profile")
	fmt.Println("\n  bluetooth <action> [args] (see bluetooth --help)")
	fmt.Println("    status                  Show Bluetooth backend and adapters")
	fmt.Println("    capabilities            Show Bluetooth backend capabilities")
	fmt.Println("    adapters                List Bluetooth adapters")
	fmt.Println("    adapter-set [--adapter ID] [--alias NAME] [--powered|--unpowered] [--discoverable|--no-discoverable] [--pairable|--no-pairable] [--connectable|--no-connectable] [--discoverable-timeout SEC] [--pairable-timeout SEC]")
	fmt.Println("                            Set adapter properties")
	fmt.Println("    power on|off [--adapter ID]  Power an adapter on or off")
	fmt.Println("    discoverable on|off [--adapter ID] Set adapter discoverable on or off")
	fmt.Println("    pairable on|off [--adapter ID] Set adapter pairable on or off")
	fmt.Println("    scan [--adapter ID] [--duration SEC] [--transport auto|bredr|le] [--uuid UUID] Scan for devices")
	fmt.Println("    discovery-start [--adapter ID] [--transport auto|bredr|le] [--uuid UUID] Start discovery")
	fmt.Println("    discovery-stop [--adapter ID] Stop discovery")
	fmt.Println("    discovery-filters [--adapter ID] List supported discovery filters")
	fmt.Println("    devices [--adapter ID]  List devices (all adapters if ID omitted)")
	fmt.Println("    device <ADDRESS> [--adapter ID] Get one device")
	fmt.Println("    pair <ADDRESS> [--adapter ID] Pair with a device (interactive)")
	fmt.Println("    cancel-pairing <ADDRESS> [--adapter ID] Cancel pairing")
	fmt.Println("    connect <ADDRESS> [--adapter ID] Connect a device")
	fmt.Println("    disconnect <ADDRESS> [--adapter ID] Disconnect a device")
	fmt.Println("    connect-profile <ADDRESS> <UUID> [--adapter ID] Connect a profile")
	fmt.Println("    disconnect-profile <ADDRESS> <UUID> [--adapter ID] Disconnect a profile")
	fmt.Println("    remove <ADDRESS> [--adapter ID] Remove a device (alias: unpair)")
	fmt.Println("    trust <ADDRESS> on|off [--adapter ID] Trust or untrust a device")
	fmt.Println("    block <ADDRESS> on|off [--adapter ID] Block or unblock a device")
	fmt.Println("    alias <ADDRESS> <NAME> [--adapter ID] Set a device alias")
	fmt.Println("    pairing-pending         List pending pairing prompts")
	fmt.Println("    pairing-reply <ID> [--pin PIN|--passkey N|--accept|--reject] Reply to a pairing prompt")
	fmt.Println("    pairing-cancel <ID>     Cancel a pairing prompt")
}

func runDaemon(customConfigPath string) {
	var comp any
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

	socketPath := transport.DefaultSocketPath()

	// Single instance check
	if conn, err := net.Dial("unix", socketPath); err == nil {
		conn.Close()
		fmt.Println("Error: axctl daemon is already running.")
		os.Exit(1)
	}
	if err := os.Remove(socketPath); err != nil && !os.IsNotExist(err) {
		fmt.Printf("Warning: could not remove stale socket %s: %v\n", socketPath, err)
	}

	renderers := config.RendererRegistry{
		"hyprland": &hyprland.Hyprland{},
		"niri":     &niri.Niri{},
		"mango":    &mango.Mango{},
	}
	bundle := ipc.BundleOf(comp)
	srv := server.New(bundle, socketPath)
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
			if options := cfg.Network; options != nil {
				if options.Enabled != nil && !*options.Enabled {
					srv.DisableNetworkService()
				} else {
					srv.ApplyNetworkConfig(options.WifiBackend, options.LinkBackend, options.VpnBackend, options.RadioBackend)
				}
			}
			if options := cfg.Audio; options != nil {
				if options.Enabled != nil && !*options.Enabled {
					srv.DisableAudioService()
				} else {
					srv.ApplyAudioConfig(options.Backend)
				}
			}
			if options := cfg.Bluetooth; options != nil {
				if options.Enabled != nil && !*options.Enabled {
					srv.DisableBluetoothService()
				} else {
					srv.ApplyBluetoothConfig(*options)
				}
			}
			if options := cfg.Clipboard; options != nil && options.Enabled != nil && *options.Enabled {
				if err := srv.StartClipboard(options.History != nil && *options.History); err != nil {
					fmt.Printf("Warning: Failed to start clipboard manager: %v\n", err)
				}
			}
			if comp != nil {
				configDir := filepath.Dir(configPath)
				if applyErr := config.ApplyConfigWithRenderers(cfg, bundle, configDir, renderers); applyErr != nil {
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
					if applyErr := config.ApplyConfigWithRenderers(newCfg, bundle, configDir, renderers); applyErr != nil {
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
	conn, err := dialDaemon(false)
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

	params, abort := buildRPCParams(method, args)
	if abort {
		return
	}

	resp, err := rpcCall(method, params, false)
	if err != nil {
		if errors.Is(err, errRPCDial) {
			fmt.Printf("Error connecting to daemon: %v\n", errors.Unwrap(err))
		} else {
			fmt.Printf("Error: %v\n", err)
		}
		return
	}
	if resp.Error != "" {
		fmt.Printf("Error: %s\n", resp.Error)
		return
	}
	// Scalar string results print bare, without JSON quotes.
	var s string
	if len(resp.Result) > 0 && resp.Result[0] == '"' && json.Unmarshal(resp.Result, &s) == nil {
		if s == "ok" {
			fmt.Println("Success")
		} else {
			fmt.Println(s)
		}
		return
	}
	var buf bytes.Buffer
	if err := json.Indent(&buf, resp.Result, "", "  "); err != nil {
		fmt.Println(string(resp.Result))
		return
	}
	fmt.Println(buf.String())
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
