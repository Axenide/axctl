pub const USAGE_TEXT: &str = r##"Usage: axctl [-c <path>] <command> <action> [args]

Options:
  -c <path>                 Use custom config file path (daemon only)

Commands:
  docs [topic]              Read or search bundled documentation (see docs --help)
  skill                     Print the bundled agent guide
  source <command> [args]     Read bundled source (see source --help)
  daemon                    Start the IPC daemon
  subscribe                 Stream events from the daemon

  window <action> [args]
    list                    List all windows
    active                  Get active window ID
    focus <id>              Focus a window
    focus-dir <l|r|u|d>     Focus in direction
    close [id]              Close a window
    move <dir> [id]         Move window
    resize <w> <h> [id]     Resize window
    toggle-floating [id]    Toggle floating
    fullscreen <0|1> [id]   Set fullscreen
    maximize <0|1> [id]     Set maximized
    fake-fullscreen <0|1> [id] Toggle fake fullscreen
    pin <0|1> [id]          Pin window
    toggle-group [id]       Toggle window group (Hyprland)
    group-nav <f|b>         Navigate group tabs
    layout-prop <k> <v> [id] Set Mango scroller layout property
    move-pixel <x> <y> [id] Move window exactly by pixel
    move-to-workspace-silent <ws> [id] Move window silently

  workspace <action> [args]
    list                    List all workspaces
    active                  Get active workspace
    switch <id>             Switch workspace
    move-to <ws_id> [win_id] Move window to workspace
    toggle-special [name]   Toggle special workspace

  overview <action>
    toggle                  Toggle the compositor overview (Niri/Mango)

  application <action>
    list                    List visible desktop applications
    search <query>          Search desktop applications
    get <id>                Get a desktop application
    launch <id> [action]    Launch an application or desktop action

  icon resolve <name> [size]

  notification <action> [args]
    list                    List notification history
    history                 List notification history
    active                  List active notifications
    status                  Show notification service status
    dismiss <id>            Dismiss an active notification
    close <id>              Close an active notification
    delete <id>             Delete an active or historical notification
    pause <id>              Pause an active notification expiry timer
    resume <id>             Resume an active notification expiry timer
    action <id> <actionId>  Invoke an action on an active notification
    set-dnd <on|off|true|false> Set do-not-disturb mode
    dnd                     Show do-not-disturb mode
    clear-history           Clear notification history
    clear                   Dismiss active notifications and clear history

  media <action> [args]     List, inspect, and control MPRIS players (see media --help)
  clipboard <action>       Copy, paste, and query clipboard history (see clipboard --help)
  screenshot capture       Capture a monitor, window, region, or all outputs as PNG (see screenshot --help)

  monitor <action> [args]
    list                    List all monitors
    focus <id>              Focus monitor
    move-to <mon_id> [win_id] Move window to monitor
    set-dpms <mon_id> <0|1> Set DPMS on/off

  layout <action> [args]
    list                    List available layouts (compositor introspection + static fallback)
    current                 Show the active layout
    set <name>              Set layout by name
    next [wrap=0|1]         Cycle to the next layout (wrap by default)
    prev [wrap=0|1]         Cycle to the previous layout (wrap by default)

  config <action> [args]
    get <key>               Get config value
    set <key> <value>       Set config key
                            Keys: gaps.inner, gaps.outer, border.width,
                                  border.active_color, border.inactive_color,
                                  opacity.active, opacity.inactive,
                                  border.rounding, blur.enabled, blur.size,
                                  blur.passes, shadow.enabled, shadow.size,
                                  shadow.color, animations.enabled
    batch <json_string>     Batch apply configs
    apply <json_string>     Apply declarative universal config payload
    raw-batch <command>     Send raw compositor batch command
    get-animations          Get animation configs
    bind-key <mods> <key> <cmd> Bind a key
    unbind-key <mods> <key> Unbind a key
    keybinds-batch <json>   Batch bind/unbind keys (structured JSON)
    reload                  Reload config

  system <action> [args]
    execute <cmd>           Execute command
    get-cursor-position     Get absolute cursor position
    switch-keyboard-layout [next|prev|index] Switch keyboard layout
    set-keyboard-layouts <layouts> [variants] Set keyboard layouts (e.g. "us,es" "altgr-intl,")
    idle-inhibit <0|1>      Inhibit or allow compositor session idle
    idle-wait <ms>          Block until session is idle for <ms> milliseconds (honors inhibitors)
    resume-wait <ms>        Block until session activity resumes after idle
    is-idle <ms>            Check if session has been idle for <ms> milliseconds (returns true/false)
    input-idle-wait <ms>    Block until physical input is idle (ignores inhibitors)
    input-resume-wait <ms>  Block until physical input resumes
    is-input-idle <ms>      Check if physical input is idle (returns true/false)
    is-inhibited            Check if axctl has idle inhibited (returns true/false)
    idle-monitor-create [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1] Create an idle monitor
    idle-monitor-update <id> [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1] Update an idle monitor
    idle-monitor-get <id>   Get idle monitor state
    idle-monitor-destroy <id> Destroy an idle monitor
    idle-inhibitor-create [enabled 0|1] Create an idle inhibitor
    idle-inhibitor-set <id> <0|1> Enable/disable an idle inhibitor
    idle-inhibitor-get <id> Get idle inhibitor state
    idle-inhibitor-destroy <id> Destroy an idle inhibitor
    inhibit-system <0|1>    Enable or disable system-wide idle inhibition (systemd)
    is-system-inhibited   Check if system-wide idle inhibition is active
    app-inhibit-check [patterns...] Check matching apps (default: vlc,mpv,firefox,chromium,chrome,brave,vivaldi,steam)
    media-inhibit-check   Check for active audio/media (PulseAudio/PipeWire)
    get-capabilities        Get compositor capabilities
    get-compositor          Get the compositor backend name (hyprland/niri/mango/unknown)
    keymon-status           Show modifier-alone key monitor state (binds, devices, errors)
    exit                    Exit compositor

  darkmode <action>
    on                      Set system color-scheme to prefer-dark
    off                     Set system color-scheme to prefer-light
    toggle                  Toggle dark/light color-scheme
    status                  Show current color-scheme state

  brightness <action> [args]
    list [monitor]          List brightness devices (0..1 if known)
    get <monitor>           Get current brightness for one device
    set <monitor> <0..1>    Set brightness (0..1) for one device or all
    adjust <monitor> <+/-0..1> Adjust brightness by delta
    save [monitor]          Save current brightness to XDG config
    restore [monitor]       Restore previously saved brightness
    flush [monitor]         Apply any coalesced pending brightness now

  network <action> [args]
    status                  Show network backends, effective backend per plane, connectivity
    capabilities            Show per-backend capabilities
    devices                 List network devices (merged netlink + manager view)
    routes                  List routes
    wifi-networks [device]  List known/accessible Wi-Fi networks (no new scan)
    wifi-scan [device]      Scan for Wi-Fi networks and list them
    wifi-connect <ssid> [device] [password]  Connect to a Wi-Fi network (saved profile preferred)
    wifi-disconnect <device> Disconnect a Wi-Fi device
    wifi-forget <ssid> [device] Forget a saved Wi-Fi network
    profiles                List saved connection profiles (Wi-Fi, Ethernet, VPN...)
    activate <id>           Activate a saved profile by id/uuid/name
    deactivate <id>         Deactivate an active profile by id/uuid/name
    radios                  List radios (Wi-Fi/Bluetooth/WWAN)
    radio-set <kind> <0|1> [device]  Power a radio kind (wifi, bluetooth, wwan) on/off
    hotspot-start <ssid> [device] [password] Start a Wi-Fi hotspot
    hotspot-stop <device>   Stop a hotspot by disconnecting its device

  audio <action> [args]
    status                  Show audio backend and server (default sink/source)
    capabilities            Show audio backend capabilities
    devices [sink|source]   List output (sink) and input (source) devices
    streams [playback|record] List per-application streams
    cards                   List sound cards with profiles and ports
    sink-volume <device> <level>   Set/adjust (+/-) sink volume (0..1, %, or >1 as percent)
    source-volume <device> <level> Set/adjust (+/-) source volume
    sink-mute <device> <0|1>  Mute/unmute a sink
    source-mute <device> <0|1> Mute/unmute a source
    default-sink <device>   Set default output device
    default-source <device> Set default input device
    sink-port <device> <port>    Activate a sink port
    source-port <device> <port>  Activate a source port
    suspend-sink <device> <0|1>  Suspend/resume a sink (PulseAudio only)
    suspend-source <device> <0|1> Suspend/resume a source (PulseAudio only)
    stream-volume <index> <level> [playback|record] Set/adjust stream volume
    stream-mute <index> <0|1> [playback|record] Mute/unmute a stream
    stream-move <index> <device> [playback|record] Move a stream to a device
    stream-kill <index> [playback|record] Kill a stream
    card-profile <card> <profile> Activate a sound-card profile

  bluetooth <action> [args] (see bluetooth --help)
    status                  Show Bluetooth backend and adapters
    capabilities            Show Bluetooth backend capabilities
    adapters                List Bluetooth adapters
    adapter-set [--adapter ID] [--alias NAME] [--powered|--unpowered] [--discoverable|--no-discoverable] [--pairable|--no-pairable] [--connectable|--no-connectable] [--discoverable-timeout SEC] [--pairable-timeout SEC]
                            Set adapter properties
    power on|off [--adapter ID]  Power an adapter on or off
    discoverable on|off [--adapter ID] Set adapter discoverable on or off
    pairable on|off [--adapter ID] Set adapter pairable on or off
    scan [--adapter ID] [--duration SEC] [--transport auto|bredr|le] [--uuid UUID] Scan for devices
    discovery-start [--adapter ID] [--transport auto|bredr|le] [--uuid UUID] Start discovery
    discovery-stop [--adapter ID] Stop discovery
    discovery-filters [--adapter ID] List supported discovery filters
    devices [--adapter ID]  List devices (all adapters if ID omitted)
    device <ADDRESS> [--adapter ID] Get one device
    pair <ADDRESS> [--adapter ID] Pair with a device (interactive)
    cancel-pairing <ADDRESS> [--adapter ID] Cancel pairing
    connect <ADDRESS> [--adapter ID] Connect a device
    disconnect <ADDRESS> [--adapter ID] Disconnect a device
    connect-profile <ADDRESS> <UUID> [--adapter ID] Connect a profile
    disconnect-profile <ADDRESS> <UUID> [--adapter ID] Disconnect a profile
    remove <ADDRESS> [--adapter ID] Remove a device (alias: unpair)
    trust <ADDRESS> on|off [--adapter ID] Trust or untrust a device
    block <ADDRESS> on|off [--adapter ID] Block or unblock a device
    alias <ADDRESS> <NAME> [--adapter ID] Set a device alias
    pairing-pending         List pending pairing prompts
    pairing-reply <ID> [--pin PIN|--passkey N|--accept|--reject] Reply to a pairing prompt
    pairing-cancel <ID>     Cancel a pairing prompt
"##;
