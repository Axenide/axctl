<p align="center">
<img src="./assets/axctl.png" alt="axctl banner" style="width: 50%;" align="center" />
</p>

**axctl** is a universal IPC daemon and CLI for Wayland compositors. It normalizes
window, workspace, monitor, layout, config, and system operations across
Hyprland, Niri, and Mango via a JSON-RPC API over a Unix socket.

## What it does

- Runs a compositor-aware daemon that auto-detects Hyprland, Niri, or Mango
- Exposes a single JSON-RPC interface over a local Unix socket
- Provides a CLI for window and workspace management, configuration, and system
  helpers
- Provides a universal network interface (`axctl network ...`): devices,
  routes, Wi-Fi scan/connect/forget, saved profiles incl. VPN, radios, and
  hotspots — through whichever manager owns each device (NetworkManager,
  iwd, wpa_supplicant, systemd-networkd, or the kernel via netlink), with no
  required stack
- Provides a universal audio interface (`axctl audio ...`): sinks,
  sources, per-application streams, cards/profiles/ports, volume, mute,
  and default devices — through axctl's own native PulseAudio-protocol
  client (PulseAudio and PipeWire's `pipewire-pulse`)
- Provides a Bluetooth interface (`axctl bluetooth ...`): adapters
  (multiple simultaneously), discovery/scanning, PIN/passkey pairing via
  axctl's own agent, connect/profiles, trust/block, and device battery —
  through BlueZ over the system D-Bus, with no `bluetoothctl` dependency
  (reports `unavailable` honestly when BlueZ is absent)
- Watches a TOML config file and applies changes live when possible

## Supported compositors

- Hyprland
- Niri
- Mango

## Documentation

See the [axctl documentation](docs/README.md) for the CLI, IPC API, TOML
configuration, data model, compositor differences, and system services.

The same guide is bundled in the executable and works offline without a
running daemon:

```sh
axctl docs                         # Open the documentation index
axctl docs --help                  # List available topics
axctl docs ipc-api                  # Read a topic
axctl docs find "Unix socket"       # Search the bundled Markdown
axctl skill                        # Print the agent guide (crates/axctl/SKILL.md)
axctl source list crates/axctl-server       # Browse the bundled source snapshot
axctl source search 'UnixListener' crates/axctl-server
axctl source read crates/axctl/src/main.rs:1:80     # Read a 1-based line range
```

## Architecture overview

- `axctl daemon` detects the active compositor and starts a JSON-RPC server
- `axctl <category> <action>` sends JSON-RPC requests to the daemon
- The socket defaults to `$XDG_RUNTIME_DIR/axctl.sock`; see
  [Architecture](docs/architecture.md#axctl-socket-and-authorization) for
  overrides and the fallback path.

## Install

### One-line install

```bash
curl -L get.axeni.de/axctl | sh
```

On NixOS, the installer uses `nix profile add github:Axenide/axctl` instead of
writing to `/usr/local/bin`. On other distros it also adds your user to the
`input` group (needed for modifier-alone binds on niri — see
[Modifier-alone binds](#modifier-alone-binds)).

### Build from source

Requires a stable Rust toolchain.

```bash
make build
./axctl --version
```

### Nix

```bash
nix profile add github:Axenide/axctl

nix build
./result/bin/axctl --version

nix run
```

## Quick start

```bash
# Start the daemon (keep it running)
./axctl daemon

# Query state
./axctl window list

# Stream events
./axctl subscribe
```

> **Modifier-alone binds** (e.g. Super alone opens the launcher) are emitted
> as native release binds on Hyprland and MangoWC, and handled by axctl's
> evdev monitor on niri — the latter needs the `input` group, which the
> installer adds automatically; see
> [Modifier-alone binds](#modifier-alone-binds).

## Usage guide

General form:

```bash
axctl <command> <action> [args]
```

Run `axctl` with no arguments to print the full built-in command list.

### Window

```bash
axctl window list
axctl window active
axctl window focus <id>
axctl window move <l|r|u|d> [id]
axctl window resize <w> <h> [id]
axctl window fullscreen <0|1> [id]
axctl window toggle-floating [id]
```

### Workspace

```bash
axctl workspace list
axctl workspace active
axctl workspace switch <id>
axctl workspace move-to <workspace_id> [window_id]
```

### Overview

```bash
axctl overview toggle
```

Toggles the compositor's overview. Niri and Mango implement it; Hyprland
returns "feature not supported".

### Monitor

```bash
axctl monitor list
axctl monitor focus <id>
axctl monitor set-dpms <monitor_id> <0|1>
```

### Layout

```bash
axctl layout set <name>
```

### Config

```bash
axctl config get <key>
axctl config set <key> <value>
axctl config batch '{"gaps.inner": 8, "gaps.outer": 12}'
axctl config reload
```

Supported config keys include:

`gaps.inner`, `gaps.outer`, `border.width`, `border.rounding`,
`border.active_color`, `border.inactive_color`, `opacity.active`,
`opacity.inactive`, `blur.enabled`, `blur.size`, `blur.passes`, `shadow.enabled`,
`shadow.size`, `shadow.color`, `animations.enabled`.

### System

```bash
axctl system get-cursor-position
axctl system switch-keyboard-layout [next|prev|<index>]
axctl system set-keyboard-layouts "us,es" "altgr-intl,"
axctl system idle-wait <ms>
axctl system is-idle <ms>
axctl system get-capabilities
axctl system get-compositor
```

### Brightness

Manage backlight (internal panels directly via sysfs) and external monitors
(directly via DDC/CI over I²C) — no external tools required. Values are always
in the normalized 0..1 range unless otherwise noted.

```bash
axctl brightness list                  # all devices, with current 0..1
axctl brightness get <monitor>         # read one device's brightness
axctl brightness set <monitor> <0..1>  # set one device, or omit for all
axctl brightness adjust <monitor> <+/-0..1>
axctl brightness save [monitor]        # snapshot under XDG config dir
axctl brightness restore [monitor]     # reapply saved values
axctl brightness flush [monitor]       # apply any coalesced pending value now
```

Device names follow the convention `backlight-<kernel-dev>` for internal
laptop panels (e.g. `backlight-intel_backlight`, `backlight-amdgpu_bl1`) and
`ddc-<bus>` for external displays (e.g. `ddc-3` for `/dev/i2c-3`). Pass
`backlight` as the internal-panel group selector for list, set, adjust, and
save. To restore saved values, omit the monitor (or pass `all`) to restore all
saved devices, or use a specific device ID. Saved values persist across reboots
in `$XDG_CONFIG_HOME/axctl/brightness.tsv`. Rapid `set`/`adjust` calls are
coalesced per device inside the daemon (see the services reference); each
successful hardware apply emits an `Event.BrightnessChanged` notification on
the subscribe channel with `{monitor, value}`. Brightness needs the `video`
group (internal panels) and the `i2c` group (external monitors): the
installers add both automatically on non-NixOS systems — log out and back in
afterwards. On NixOS, add them to `users.users.<name>.extraGroups` (and set
`hardware.i2c.enable = true`).

### Notes on IDs

Window, workspace, and monitor IDs are compositor-defined. Treat them as
strings in scripts because Hyprland can use hexadecimal IDs while Niri and
Mango use numeric window IDs. Mango workspace IDs include the monitor, for
example `DP-1:3`, because each monitor has its own tag 3. Numeric workspace
arguments such as `3` continue to target the currently selected monitor. Mango
window metadata includes every assigned tag because a window can belong to
multiple tags.

## Configuration

The preferred TOML path is:

`$XDG_CONFIG_HOME/axctl/config.toml` (or `~/.config/axctl/config.toml` when
`XDG_CONFIG_HOME` is unset). If it does not exist, axctl checks the compatibility
path `~/.local/share/ambxst/axctl.toml`. See the
[configuration reference](docs/configuration.md) for details.

When the file exists and a compositor is available, the daemon loads it and
watches it and its `include` files for changes, applying updates live when
supported. Without a compositor, it skips TOML application and the config
watcher.

Example snippet:

```toml
[appearance]

  [appearance.gaps]
  inner = 5
  outer = 10

  [appearance.border]
  width = 2
  active_color = "#ff5555"
  inactive_color = "#333333"

[input]

  [input.keyboard]
  layouts = "us,es"
  variants = "altgr-intl,"

[[keybinds]]
modifiers = ["SUPER"]
key = "Return"
dispatcher = "exec"
argument = "kitty"
enabled = true
```

See `pkg/config/example.toml` for the full configuration reference.

## Environment and sockets

The daemon uses these environment variables to detect sockets:

- `XDG_RUNTIME_DIR` for Wayland sockets
- `NIRI_SOCKET` for Niri (optional; auto-discovered from `$XDG_RUNTIME_DIR/niri*.sock` when unset)
- `HYPRLAND_INSTANCE_SIGNATURE` for Hyprland
- `MANGO_INSTANCE_SIGNATURE` for Mango's native IPC socket (normally an
  absolute path such as `$XDG_RUNTIME_DIR/mango-<pid>.sock`). When unset,
  axctl detects `XDG_CURRENT_DESKTOP=mango` and discovers a live Mango socket.

The daemon and CLI resolve the socket path in this order: `AXCTL_SOCKET` when
set, `$XDG_RUNTIME_DIR/axctl.sock` when `XDG_RUNTIME_DIR` is set, and otherwise
`/tmp/axctl-<uid>.sock`.

## Modifier-alone binds

A bind on the modifier key itself (e.g. `Super_L` with modifiers `[SUPER]`
for a Super-alone app launcher) means "fire when the modifier is released
without any other key press in between".

How it is implemented depends on the compositor:

- **Hyprland / MangoWC** — emitted as a native release bind
  (`bindr = SUPER, Super_L, ...`). Both compositors suppress the trigger
  when another key was pressed while the modifier was held, so the bind
  behaves like a plain config bind: it can be unbound or overridden later
  in the user's own config, and it keeps working for keyboards connected
  after the daemon starts.
- **niri** — niri only fires binds on key press and has no release-based
  trigger, so such binds are skipped in the generated config and the axctl
  daemon implements the behavior itself by observing `/dev/input` events
  (read-only; no grab, no uinput), running the bound command when the
  modifier is released alone.

Niri requirements:

- **The daemon user must be in the `input` group** to read
  `/dev/input/event*`. The installer adds the group automatically; for
  manual or NixOS installs:

  ```sh
  sudo usermod -aG input "$USER"
  ```

  On NixOS, add `input` to `users.users.<name>.extraGroups` instead. Then
  log out and back in (the change does not apply to running sessions).
  Verify with: `id | tr ',' '\n' | grep -w input`.
- Declare the bind normally in the config (key `Super_L` with modifiers
  `[SUPER]`); it is skipped in the generated niri config and handled by the
  monitor instead. Without the group, the daemon logs a warning and
  modifier-alone binds stay disabled.
- Keyboards connected after the daemon starts are not monitored; restart
  the daemon to pick them up.
- Check the live state with `axctl system keymon-status`.

## Troubleshooting

- `Error: axctl daemon is already running.`
  - Stop the existing daemon or remove the stale socket at the effective path
    (`AXCTL_SOCKET`, `$XDG_RUNTIME_DIR/axctl.sock`, or the `/tmp` fallback),
    then restart.
- `No supported compositor detected; starting application and icon services only`
  - This is a nonfatal startup message. The daemon continues without
    compositor-dependent methods; compositor-independent services may still
    be available. Check `Service.Status` for service availability. If you need
    compositor features, check that your compositor is running and the expected
    socket variables are set (see Environment and sockets).
- `Error connecting to daemon`
  - Start the daemon with `axctl daemon` and verify the socket exists.
- Super-alone binds do nothing (niri)
  - The user must be in the `input` group (log back in after adding it).
    Check `axctl system keymon-status`: it lists the registered binds, the
    opened `/dev/input` devices, and any per-device errors.
- Super-alone binds do nothing (Hyprland / MangoWC)
  - These are plain release binds (`bindr`); check the generated config and
    `hyprctl binds` (or the MangoWC equivalent) for the `Super_L` entry, and
    make sure no later bind or user config overrides it.

### Mango IPC notes

Mango uses one Unix-socket connection per query or dispatch and one connection
per event watch. Axctl follows that protocol directly; it does not invoke
`mmsg` as a subprocess. Workspaces are Mango tags, including the special tag 0.
Named special workspaces and silent moves to another monitor have no equivalent
in Mango and return "feature not supported". The monitor's `active_tags: [0]`
is Mango's native overview marker; the special tag's client visibility is
reported separately from the active normal tagset.
Mango can switch keyboard layouts to the next layout or to a numeric index;
the IPC does not expose a reliable previous-layout action.
Mango stores layouts per tag. Switch to a workspace and use `axctl layout set`
to change just that workspace's active layout; `workspace list` exposes each
tag's normalized layout name in its metadata. Ambxst persists those selections
and generates a default `tag_rule` followed by monitor-specific tag overrides.
For standalone configs, Mango's native `tag_rule` entries can also set a
different layout for each tag.

The Mango keybind generator maps `layoutmsg colresize +conf` to Mango's native
next-proportion preset action. Relative `colresize ±N` bindings call
`axctl window layout-prop scroller_proportion ±N` through the daemon, so Mango
must be able to find `axctl` in `PATH`. Mango's native preset dispatcher has no
previous-preset action. In a horizontal `scroller`, `resizewin` on the X axis
changes a window's width proportion, while the Y axis adjusts stack proportion.

The generated Mango config uses the current `.conf` option names. Include the
generated file from your Mango root config, for example:

```ini
source=~/.config/mango/axctl.generated.conf
```

Generated keybind changes are applied by reloading Mango's root config.
Mango's IPC has no runtime unbind operation; a keybind that also exists in the
root config may therefore conflict with the generated bind.

From a Mango session, run the optional live checks with:

```bash
cargo test -p axctl-mango
```

They query the active session, validate a temporary generated config with
`mango -p`, toggle overview twice when its state is unambiguous, and change the
layout on an empty tag temporarily to verify that another tag's layout is
preserved before restoring the original workspace state.

## Development

```bash
cargo test --workspace
```

## License

See `LICENSE`.
