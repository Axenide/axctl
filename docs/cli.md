# CLI reference

## Syntax

```text
axctl [--version|-v|version]
axctl skill
axctl docs [<topic>]
axctl docs find <query>
axctl source [list [directory]|read <path> [start:end]|search <regex> [directory]]
axctl [-c <path>] daemon
axctl subscribe
axctl <category> <action> [arguments...]
```

`-c` only affects the daemon and must appear before `daemon`. Run `axctl` with
no arguments to see the built-in summary. The CLI formats objects and lists as
indented JSON; scalar results are printed without quotes. A normal successful
operation prints `Success`.

## Offline documentation

`axctl skill` prints the complete agent guide, including its YAML front matter.
`axctl docs` prints the index, and `axctl docs <topic>` prints a full Markdown
page. Use `axctl docs --help` to list topics. Topic names are not paths, Markdown
filenames, or section links.

`axctl docs find "Unix socket"` searches for literal text, ignoring case.
Unquoted query words are joined with spaces. Matches are printed as
`topic:line: text`, sorted by topic and then by 1-based line number.

These commands read bundled Markdown without connecting to a daemon. They
write content to stdout and errors to stderr. Their exit codes are `0` for
success or help, `1` for no matches or an output error, and `2` for invalid
usage.

## Bundled source

`axctl source` exposes a read-only snapshot compiled into the executable; it
never reads the current checkout. Use `axctl source --help` for the full forms.

```sh
axctl source list
axctl source list pkg/server
axctl source search 'net\.Listen' pkg/server
axctl source read pkg/server/server.go:1:80
axctl source read docs/cli.md:20:
```

`list` recursively prints bundled files and directories in path order. `read`
prints one regular file or an inclusive 1-based line range; either range bound
may be omitted. `search` treats its first argument as a regular expression and
prints deterministic `path:line: text` hits. Listing, reading, searching, hit
counts, and snippets are bounded; truncation and skipped oversized, binary,
unreadable, or non-regular files are reported on stderr.

Source paths are virtual, relative, and slash-separated. Absolute paths,
backslashes, NUL bytes, empty path components, and `.` or `..` segments other
than the root `.` used by `list` and `search` are invalid. A directory passed
to `read` is rejected; use `list` for it. Source commands use exit `0` for
success or help, `1` for missing paths, no matches, or output/content errors,
and `2` for invalid usage or an invalid regular expression.

## Windows

IDs are opaque strings. If an action accepts an optional ID and it is omitted,
it usually acts on the active window.

```sh
axctl window list
axctl window active
axctl window focus 0x123abc
axctl window focus-dir l             # l, r, u, d
axctl window close [id]
axctl window move r [id]
axctl window resize 1200 800 [id]
axctl window toggle-floating [id]
axctl window fullscreen 1 [id]
axctl window maximize 1 [id]
axctl window fake-fullscreen 1 [id]
axctl window pin 1 [id]
axctl window toggle-group [id]
axctl window group-nav f              # f/next or b/prev depending on backend
axctl window layout-prop scroller_proportion +0.1 [id]
axctl window move-pixel 100 80 [id]
axctl window move-to-workspace-silent 3 [id]
```

`fullscreen`, `maximize`, `fake-fullscreen`, and `pin` accept `1` to enable and
`0` to disable. `move` and `focus-dir` use `l`, `r`, `u`, or `d`. Size and
position are expressed in backend-defined pixels; see [Backends](compositors.md)
for differences. `layout-prop` is currently used only for Mango scroller layout
proportions.

## Workspaces and monitors

```sh
axctl workspace list
axctl workspace active
axctl workspace switch 3
axctl workspace switch r+1
axctl workspace move-to 4 [window-id]
axctl workspace toggle-special [name]

axctl monitor list
axctl monitor focus DP-1
axctl monitor move-to DP-1 [window-id]
axctl monitor set-dpms DP-1 0
```

To move a window silently, use `axctl window
move-to-workspace-silent <workspace> [window-id]`. Workspace IDs and semantics
may vary; Mango uses composite IDs of the form `<monitor>:<tag>`.

## Layouts and overview

```sh
axctl layout list
axctl layout current
axctl layout set scroller
axctl layout next                 # wraps by default
axctl layout prev 0               # does not wrap at the end
axctl overview toggle
```

`layout list` reports `compositor` and `source` (`dynamic` or `static`). niri's
list is static and `set` is not supported. `overview toggle` is implemented on
niri and Mango, but not Hyprland.

## Configuration and keybinds

```sh
axctl config get gaps.inner
axctl config set gaps.inner 8
axctl config batch '{"gaps.inner":8,"gaps.outer":12,"blur.enabled":true}'
axctl config apply '{"appearance":{"gaps":{"inner":8}}}'
axctl config raw-batch 'keyword general:gaps_in 8'
axctl config get-animations
axctl config bind-key SUPER Return 'exec kitty'
axctl config unbind-key SUPER Return
axctl config keybinds-batch '{"binds":[{"modifiers":["SUPER"],"key":"Return","dispatcher":"exec","argument":"kitty","enabled":true}],"unbinds":[]}'
axctl config reload
```

`config set` receives its value as CLI text; for `config batch`, JSON preserves
the value types. `config apply` receives a string containing a `ConfigUniversal`
object, not a file name. `raw-batch` is Hyprland-specific. Interactive changes
are not persisted to TOML: edit the config file to preserve them across daemon
restarts. `config reload` reloads the compositor's root config; it does not
read the TOML file again by itself.

## System and idle

```sh
axctl system execute 'notify-send hello'
axctl system get-cursor-position
axctl system switch-keyboard-layout [next|prev|<index>]
axctl system set-keyboard-layouts 'us,es' 'altgr-intl,'
axctl system get-capabilities
axctl system get-compositor
axctl system keymon-status
axctl system exit

axctl system idle-inhibit 1
axctl system idle-wait 30000
axctl system resume-wait 30000
axctl system is-idle 30000
axctl system input-idle-wait 30000
axctl system input-resume-wait 30000
axctl system is-input-idle 30000
axctl system is-inhibited

axctl system idle-monitor-create [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1]
axctl system idle-monitor-update <id> [timeout_ms] [respect_inhibitors 0|1] [enabled 0|1]
axctl system idle-monitor-get <id>
axctl system idle-monitor-destroy <id>
axctl system idle-inhibitor-create [enabled 0|1]
axctl system idle-inhibitor-set <id> <0|1>
axctl system idle-inhibitor-get <id>
axctl system idle-inhibitor-destroy <id>
axctl system inhibit-system <0|1>
axctl system is-system-inhibited
axctl system app-inhibit-check [pattern...]
axctl system media-inhibit-check
```

Timeouts are in milliseconds. `idle-wait` and `resume-wait` respect idle
protocol inhibitors; `input-*` observes physical input and ignores them.
`idle-inhibit` manages a persistent compatibility Wayland inhibitor.
`inhibit-system` is different: it uses `systemd-inhibit` to block system sleep
or idle. The wait commands are blocking.

## Dark mode and brightness

```sh
axctl darkmode status
axctl darkmode on
axctl darkmode off
axctl darkmode toggle

axctl brightness list [monitor]
axctl brightness get <monitor>
axctl brightness set <monitor> <0..1>
axctl brightness set <0..1>          # all devices
axctl brightness adjust <monitor> <delta>
axctl brightness adjust <delta>      # all devices
axctl brightness save [monitor]
axctl brightness restore [monitor]
axctl brightness flush [monitor]
```

Brightness is normalized to a value between `0` and `1`; `adjust` accepts a
positive or negative delta. Common names include `backlight`,
`backlight-<device>`, and `ddc-<bus>`. No external tools are required
(internal panels use sysfs, external monitors use DDC/CI directly); see
[System services](services.md) for permissions, the optional fallback tools,
write coalescing, and persistence.

## Network

```sh
axctl network status
axctl network capabilities
axctl network devices
axctl network routes

axctl network wifi-networks [device]          # known networks, no new scan
axctl network wifi-scan [device]              # scan, then list
axctl network wifi-connect <ssid> [device] [password]
axctl network wifi-disconnect <device>
axctl network wifi-forget <ssid> [device]

axctl network profiles
axctl network activate <id>
axctl network deactivate <id>

axctl network radios
axctl network radio-set <wifi|bluetooth|wwan> <0|1> [device]

axctl network hotspot-start <ssid> [device] [password]
axctl network hotspot-stop <device>
```

Devices are addressed by interface name (for example `wlan0`) or by the
`id` returned by `axctl network devices`. Connecting to an already-saved
network does not need a password; the optional password is passed to the
owning manager (NetworkManager or wpa_supplicant), not stored by axctl.
Which backend controls each device, permissions, backend selection
(`[network]` config / `AXCTL_NETWORK_*_BACKEND`), and unsupported cases are
documented in [System services](services.md#network). Run
`axctl network status` first to see which backends are available on the
machine.

## Audio

```sh
axctl audio status
axctl audio capabilities
axctl audio devices              # sinks + sources
axctl audio devices sink         # outputs only (source: inputs only)
axctl audio streams              # per-application streams (playback|record)
axctl audio cards                # sound cards, profiles, ports

axctl audio sink-volume <device> <level>     # 0..1, 50%, 50, or +0.1/-0.1 to adjust
axctl audio source-volume <device> <level>
axctl audio sink-mute <device> <0|1>
axctl audio source-mute <device> <0|1>
axctl audio default-sink <device>
axctl audio default-source <device>
axctl audio sink-port <device> <port>
axctl audio source-port <device> <port>
axctl audio suspend-sink <device> <0|1>      # PulseAudio only; unsupported on pipewire-pulse
axctl audio suspend-source <device> <0|1>

axctl audio stream-volume <index> <level> [playback|record]
axctl audio stream-mute <index> <0|1> [playback|record]
axctl audio stream-move <index> <device> [playback|record]
axctl audio stream-kill <index> [playback|record]

axctl audio card-profile <card> <profile>
```

Devices and cards are addressed by the server name returned by
`axctl audio devices`/`cards` (for example
`bluez_output.40_58_99_1E_22_07.1`). Stream indices are ephemeral: list
streams immediately before addressing one. Backend selection, volume
semantics, and unsupported cases are documented in
[System services](services.md#audio). Run `axctl audio status` first to
see whether a PulseAudio-compatible server is reachable.

## Bluetooth

```sh
axctl bluetooth status
axctl bluetooth capabilities
axctl bluetooth adapters

axctl bluetooth adapter-set --adapter hci1 --alias "Desk dongle" --powered \
    --discoverable --discoverable-timeout 300 --pairable --pairable-timeout 300 \
    --connectable
axctl bluetooth power on [--adapter hci1]         # off to power down
axctl bluetooth discoverable on|off [--adapter hci1]
axctl bluetooth pairable on|off [--adapter hci1]

axctl bluetooth scan [--adapter hci0] [--duration SEC] [--transport bredr|le|auto] [--uuid <uuid>]
axctl bluetooth discovery-start [--adapter hci0] [--transport ...] [--uuid ...]
axctl bluetooth discovery-stop [--adapter hci0]
axctl bluetooth discovery-filters

axctl bluetooth devices [--adapter hci0]          # merges all adapters when omitted
axctl bluetooth device <ADDR>                      # MAC, hci0/<MAC>, or object path
axctl bluetooth pair <ADDR>                        # interactive; see below
axctl bluetooth cancel-pairing <ADDR>
axctl bluetooth connect <ADDR>
axctl bluetooth disconnect <ADDR>
axctl bluetooth connect-profile <ADDR> <uuid>
axctl bluetooth disconnect-profile <ADDR> <uuid>
axctl bluetooth remove <ADDR>                      # alias: unpair
axctl bluetooth trust <ADDR> on|off
axctl bluetooth block <ADDR> on|off
axctl bluetooth alias <ADDR> <name>

axctl bluetooth pairing-pending
axctl bluetooth pairing-reply <id> [--pin <code>|--passkey <number>|--accept|--reject]
axctl bluetooth pairing-cancel <id>
```

Run `axctl bluetooth status` first: with no BlueZ on the system bus it
reports `state: "unavailable"` (the daemon still runs and every other
service is unaffected), and with `AXCTL_BLUETOOTH=0` or
`[bluetooth] enabled = false` it reports `"disabled"`. `status` and
`capabilities` also report the registered pairing agent and its capability.

Adapters are addressed by `hciN` id, object path, or adapter MAC
(`--adapter`). When an adapter is omitted, the sole adapter is used; with
several adapters present the command fails and lists the adapter ids —
pass `--adapter` explicitly, never guess. Devices accept a bare MAC
(`AA:BB:CC:DD:EE:FF`), the combined `<adapter>/<MAC>` id returned by
`devices`, or a `/org/bluez/...` path; the same MAC on two adapters needs
an explicit `--adapter` or the combined form. `devices` without
`--adapter` is the one exception: it merges the devices of every adapter.

Typical flow:

```sh
axctl bluetooth status
axctl bluetooth adapters
axctl bluetooth power on
axctl bluetooth scan --duration 10
axctl bluetooth pair AA:BB:CC:DD:EE:FF
axctl bluetooth connect AA:BB:CC:DD:EE:FF
axctl bluetooth trust AA:BB:CC:DD:EE:FF on
```

`pair` is interactive: it subscribes to pairing prompts, polls
`Bluetooth.PairingPending`, and asks on the terminal when the remote device
needs input — a PIN to type, a passkey to type, or a yes/no confirmation:

```text
$ axctl bluetooth pair AA:BB:CC:DD:EE:FF
Enter PIN for AA:BB:CC:DD:EE:FF (Keyboard): 4821
Paired AA:BB:CC:DD:EE:FF
```

Numeric-comparison and numeric-entry devices show their passkey instead;
display-only prompts (a PIN or passkey shown by axctl/the remote device)
need no reply. Prompts expire after 3 minutes. `pairing-pending`,
`pairing-reply`, and `pairing-cancel` operate on a pending prompt from
another terminal or script; the reply flag must match the prompt kind
(`--pin` for `pin-code-request`, `--passkey` for `passkey-request`,
`--accept`/`--reject` for confirmations and authorizations).

Backend requirements (system-bus BlueZ, no auto-start of
`bluetooth.service`), adapter addressing, discovery tracking, the pairing
agent capabilities, errors, and unsupported cases are documented in
[System services](services.md#bluetooth). `connect` connects all of a
device's services; `remove` (alias `unpair`) drops the bonding entirely,
while `disconnect` only ends the current connection.

## Media players

```sh
axctl media list
axctl media info --all
axctl media metadata --all
axctl media --player vlc metadata xesam:title
axctl media --player vlc play-pause
axctl media --player vlc position 15-
axctl media --player vlc volume 0.1+
axctl media --player vlc open ./song.ogg
```

The `media` commands return JSON and work without a compositor. `list` returns
player names, including distinct instance names such as `vlc.instance123`.
Use `--player` (`-p`) to target a name, or `--all` (`-a`) to get a separate
result or error for each matching player. Without `--all`, axctl selects the
first matching player that supports the action. A base name matches its
instances too; an exact name takes precedence.

With `--all`, queries run concurrently and return results in player order.
Commands that change playback or settings run in order.

`info` reads the player's display identity, desktop entry, and transport
capabilities; it omits properties the player doesn't expose. `metadata [KEY]`
returns the full MPRIS track metadata object or one field.
`status` returns `"Playing"`, `"Paused"`, or `"Stopped"`. Playback controls
are `play`, `pause`, `play-pause`, `stop`, `next`, and `previous`.
`position`, `volume`, `loop`, and `shuffle` read the current value when
called without an argument. Position is in seconds; add a trailing `+` or `-`
for a relative seek or volume change. `loop` accepts `None`, `Track`, or
`Playlist`; `shuffle` accepts `On`, `Off`, or `Toggle` and reads as a boolean.
`open` takes a URI or a file path; relative paths are resolved by the CLI.
See [Media IPC](ipc-api.md#media-players) for result shapes and errors.

Use `axctl subscribe` to receive live player, playback, metadata, and seek
notifications. See [Events](events.md#independent-service-events) for the
`Event.Media*` payloads.

## Clipboard

Enable the [clipboard service](configuration.md#clipboard) in the daemon
configuration and restart the daemon. `copy` reads stdin, and `paste` writes
the exact bytes to stdout with no added newline.

```sh
printf '%s' 'Hello' | axctl clipboard copy
axctl clipboard paste
axctl clipboard copy --mime image/png < screenshot.png
axctl clipboard paste --mime image/png > current.png
axctl clipboard types
axctl clipboard status
axctl clipboard history
axctl clipboard history move <id> 1
axctl clipboard history delete <id>
axctl clipboard history clear
axctl clipboard paste --id <id> --mime image/png > saved.png
axctl clipboard restore <id>
axctl clipboard clear
```

`restore` makes all the saved formats the current selection. `paste --id`
reads the item without changing the current selection. `clear` clears only
the active selection. `history clear`, `history delete`, and `history move`
only change history. `history move` takes a 1-based position in the full list;
new captures go to the front without resetting the manual order. See
[Clipboard IPC](ipc-api.md#clipboard) and [System services](services.md#clipboard)
for limits and privacy behavior.

## Screenshot

Capture a PNG screenshot through the daemon's `wlr-screencopy` service (see
[System services](services.md#screenshot) and
[Screenshot IPC](ipc-api.md#screenshot)):

```sh
axctl screenshot capture
axctl screenshot capture --monitor DP-1
axctl screenshot capture --window
axctl screenshot capture --window 0x123abc
axctl screenshot capture --region 0,0,800,600
axctl screenshot capture --all
axctl screenshot capture --output ~/shot.png
axctl screenshot capture --output - > shot.png
axctl screenshot capture --clipboard
axctl screenshot capture --cursor
```

With no mode flag, the focused monitor is captured. `--monitor`, `--window`,
`--region`, and `--all` are mutually exclusive; `--window` without an ID uses
the active window. `--region` takes logical `X,Y,W,H` coordinates with
positive width and height. Flags accept both `--flag value` and `--flag=value`
forms.

By default the PNG is written to `$XDG_PICTURES_DIR`, or `~/Pictures` when
that is unset, as `axctl-<YYYYMMDD-HHMMSS>.png` (with `-1`, `-2`, ... added
when the name is taken), and the result is printed as JSON. `--output PATH`
writes there instead (a leading `~/` is expanded; the directory must already
exist). `--output -` writes only the raw PNG bytes to stdout. `--clipboard`
also copies the PNG as `image/png`, and `--cursor` overlays the cursor.
Window mode captures the window's own surface when the compositor advertises
`ext-image-copy-capture` (reported as `"windowCapture": "surface"`); otherwise
it falls back to an output-region crop of the window's geometry, which can
include occluding windows (`"crop"`). Run `axctl screenshot --help` for the
full flags.

Record video to a file instead of a single PNG:

```sh
axctl screenshot record
axctl screenshot record --monitor DP-1 --output ~/clip.mp4
axctl screenshot record --window --fps 15 --output ~/clip.webm
axctl screenshot record --encoder gpu --codec av1 --output ~/clip.mp4
axctl screenshot record --encoder=cpu --codec=hevc --output ~/clip.mp4
```

`record` accepts the same mutually exclusive target flags as `capture`
(`--monitor`, `--window`, `--region`, `--all`; default focused monitor) plus
`--cursor`, `--output PATH`, `--fps N` (default 30), `--encoder auto|gpu|cpu`
(default `auto`), `--codec h264|hevc|av1|vp9` (default `h264`),
`--source native|portal` (default `native`), and `--bitrate RATE` (for
example `800k`, `12M`, or bits/s as a plain integer). GPU encoders default
to quality-based encoding (NVENC uses VBR with CQ 23; VAAPI uses about
0.1 bit per pixel) unless `--bitrate` is given, in which case the explicit
bitrate overrides that default. With `--source portal`, frames
come from an xdg-desktop-portal ScreenCast session via PipeWire
(`gst-launch-1.0` required): a selection dialog may appear on first use
(later runs reuse the stored restore token where the backend supports it),
only `--monitor`/`--window` are supported, and in window mode the dialog
selection is authoritative. It prints
a message to stderr naming the output path and session, then waits: Ctrl+C
(SIGINT) or SIGTERM stops the recording, the daemon finalizes the file, and
the result is printed as JSON to stdout. `ffmpeg` is required; when it is not
found in `PATH`, the command fails honestly with that error. The container is
derived from the `--output` extension (`.mp4`, `.mov`, `.mkv`, `.webm`):
`vp9` is only supported in webm/mkv output and `hevc` is not supported in
webm output, while `h264` and `av1` work in every supported container; with
no `--output`, an `axctl-record-<YYYYMMDD-HHMMSS>.mp4` file is written to
`$XDG_VIDEOS_DIR`, or `~/Videos` when that is unset. `--encoder auto` prefers
a GPU encoder (NVENC/VAAPI) when ffmpeg offers one and otherwise falls back
to a CPU encoder; `--encoder gpu` errors honestly if no GPU encoder is
available in ffmpeg. Frames are delivered at the compositor's pace and
resampled by ffmpeg's `fps` filter to the requested rate, duplicating or
dropping frames as needed.

Stream continuous preview frames for shells such as Ambxst:

```sh
axctl screenshot stream-start
axctl screenshot stream-stop stream-1
axctl screenshot stream-stop --session stream-1
```

`stream-start` accepts the same target flags as `capture` plus `--cursor`,
`--interval-ms N` (default 100; 0 to 5000), and `--source native|portal`
(default `native`, portal semantics as for `record`). It starts a persistent session
and prints `{ "sessionId": ... }` as JSON. Preview frames arrive as
`Event.ScreenshotFrame` notifications on an `axctl subscribe` connection (see
[Notifications and events](#notifications-and-events)); subscribe first, then
start the stream. `stream-stop` takes the session ID as `--session ID`,
`--session=ID`, or one bare positional argument and prints
`{ "sessionId": ... }` as JSON.

## Applications and icons

```sh
axctl application list
axctl application search firefox
axctl application get org.mozilla.firefox.desktop
axctl application top
axctl application launch org.mozilla.firefox.desktop
axctl application launch org.mozilla.firefox.desktop <action-id>
axctl icon resolve firefox [48]
```

`application top` returns the full usage ranking from the CLI; a limit can
only be specified through IPC. The RPC also supports identity resolution and
explicit usage recording.

## Notifications and events

```sh
axctl notification list
axctl notification history
axctl notification active
axctl notification dismiss <id>
axctl notification close <id>
axctl notification delete <id>
axctl subscribe
```

`close` and `dismiss` remove a notification from the active list but keep it in
history. `delete` also removes it from history. The CLI does not expose every
notification method or any tray methods; they are available through the IPC
API documented in [IPC API](ipc-api.md).
