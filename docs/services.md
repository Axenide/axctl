# System services

In addition to compositor IPC, the daemon hosts supporting services. Some can
run even when no compositor is detected. Query overall status with
`Service.Status`; notifications and tray also expose `Notification.Status` and
`Tray.Status`.

## Application catalog

The catalog reads `.desktop` entries from:

- `$XDG_DATA_HOME/applications` or, if unset, `~/.local/share/applications`.
- Each `$XDG_DATA_DIRS` directory (default:
  `/usr/local/share:/usr/share`) under `applications`.

The first directory wins when an ID is duplicated. Only `Type=Application`
entries are cataloged. The visible list filters `Hidden`, `NoDisplay`,
`TryExec`, `OnlyShowIn`, and `NotShowIn` according to the current desktop.
Localized names are selected using `LC_ALL`, `LC_MESSAGES`, or `LANG`; desktop
actions (`[Desktop Action ...]`) are also exposed.

An entry includes its ID (relative path converted to a desktop ID), name,
description, icon, executable, parsed arguments, categories, keywords, MIME
types, actions, working directory, `StartupWMClass`, `TryExec`, and flags such
as `Terminal`/`DBusActivatable`.

The `icon` field is usually a theme icon name, though a desktop entry may
provide a path. Pass it to `Icon.Resolve` or `Icon.ResolveMany` to get a
resolved path. These methods resolve requested names; there is no API to
enumerate every icon in an icon theme.

### Search, ranking, and launch

- `Application.Search` matches the name, command, executable, comment,
  generic name, and keywords. Exact/prefix name matches rank highest, followed
  by relevance scores from the other fields.
- `Application.Top` sorts by recorded usage.
- `Application.Get` uses the desktop ID; `Application.Resolve` tries the ID,
  `StartupWMClass`, name, and executable without case sensitivity.
- Usage scores decay over time (with a one-week scale constant) and increase
  with the launch count.
- `Application.Launch` attempts D-Bus activation for `DBusActivatable` entries;
  if that fails and `Exec` is present, it runs that command in a separate
  process session. Directly launched applications can outlive axctl and its
  process group. RPC supports
  desktop actions and URIs. Single- and double-quoted arguments are kept
  together. Common field codes `%c`, `%k`, `%%`, `%f`, `%u`, `%F`, `%U`, and
  `%i` are expanded.
- If an entry requires a terminal (`Terminal=true`), `TERMINAL` must name the
  emulator; axctl adds `-e`. `HL_INITIAL_WORKSPACE_TOKEN` is removed from the
  child process environment before launch.
- A successful launch records usage in
  `$XDG_STATE_HOME/axctl/application-usage.json` or
  `~/.local/state/axctl/application-usage.json`.

The catalog is updated by a file watcher. On changes, it emits
`Event.ApplicationsChanged` with an incremented revision; query the catalog
again to get the updated contents.

## Icon resolution

`Icon.Resolve` searches names in the current icon theme and its inheritance
chain, then `hicolor`, and finally fallback locations such as `pixmaps`. It
supports `.png`, `.svg`, and `.xpm`; an existing absolute path is returned
directly. If there is no match, the `path` result is an empty string.

The default size is 48 and the scale is 1. The theme is selected when the
resolver is created, in this order:

1. `QS_ICON_THEME`.
2. `ICON_THEME`.
3. `gsettings get org.gnome.desktop.interface icon-theme`.
4. `hicolor`.

Icon paths are searched under `$XDG_DATA_HOME/icons` or
`~/.local/share/icons`, `~/.icons`, the `icons` directories in `$XDG_DATA_DIRS`,
and `/usr/share/pixmaps`. The resolver caches both hits and misses.
`Icon.Theme` only reports the theme; the current API has no RPC method to
change it.

## D-Bus notifications

The daemon can act as an `org.freedesktop.Notifications` server on the session
bus. Set `AXCTL_NOTIFICATIONS=0` to disable it. If another process already owns
the D-Bus name, the service enters a conflict state and does not replace the
existing owner. Query `Notification.Status` to distinguish `available`,
`disabled`, `conflict: ...`, and `unavailable: ...`; it reports `stopped` before
the service starts.

Notifications are kept in two collections:

- **Active**: notifications not yet closed or dismissed; entries can have
  `popup=false`. They have an expiration timer when `timeout > 0`.
- **History**: persistent, limited to 1000 entries. On restart, history is
  loaded but the active list is not reconstructed.

Persistent data:

- History and DND: `$XDG_STATE_HOME/axctl/notifications.json` or
  `~/.local/state/axctl/notifications.json`.
- Raster image data received through D-Bus image-data hints is converted to PNG
  and stored under `$XDG_CACHE_HOME/axctl/notifications/images` or
  `~/.cache/...`. An existing absolute path supplied by an image-path hint is
  used directly rather than copied.

When Do Not Disturb is enabled, newly received notifications are still retained
in the active list and history but are stored with `popup=false`; changing DND
does not alter notifications already active. A matching `replaceKey` replaces
the active notification with the same ID and updates its history entry. Actions
emitted by axctl produce
`Event.NotificationActionInvoked`; non-resident notifications are closed when
an action is invoked. `Delete` removes the history entry; `Dismiss`/`Close`
only remove it from the active list; `Clear` closes active notifications and
clears history.

The service advertises the D-Bus capabilities `actions`, `body`, `body-markup`,
`icon-static`, and `persistence`. It may share the standard name with another
daemon, so check its status before relying on it.

## StatusNotifier tray

axctl can host the `org.kde.StatusNotifierWatcher` D-Bus watcher and register
itself as a host. It exports the watcher and reports a host as registered
before claiming the D-Bus name, so applications can register immediately.
`IsStatusNotifierHostRegistered` remains true because axctl handles registered
items itself. If another watcher owns the name, axctl leaves it in place,
registers as an additional host, and imports its registered-item list. If that
watcher rejects additional hosts, axctl still reads its list and listens for
item changes when those interfaces are available. Set `AXCTL_TRAY=0` to disable
the tray service. `Tray.Status` reports `available`, `disabled`, `conflict: ...`,
`unavailable: ...`, or `stopped` before service startup.

`Tray.List` returns StatusNotifierItem metadata: ID, service, object path,
category, title, status, icon, tooltip, and menu reference. The
`Tray.Activate`, `SecondaryActivate`, `ContextMenu`, and `Scroll` actions
forward the operation to the item owner. `Tray.Menu` requests the current
D-BusMenu layout, and `Tray.MenuEvent` sends an interaction. Items are removed
when D-Bus owner changes indicate they have disappeared.

The watcher acknowledges an item registration without waiting for its
properties. axctl loads the item metadata asynchronously and retries temporary
property-read failures, so an item can appear in `Tray.List` shortly after its
application registers it.

If an item advertises an `IconThemePath`, axctl looks for its named icon in
that directory, including common `hicolor` layouts, and returns the file as
`iconPath`. This works with app-bundled icons such as Spotify's without
requiring the client to substitute a themed icon. The original `iconName` is
preserved, and axctl refreshes the item when `NewIconThemePath` is signaled.

Received pixmaps are decoded from the specification's network-order ARGB32
format, converted to PNG, and cached in `$XDG_CACHE_HOME/axctl/tray` or
`~/.cache/axctl/tray`. Registered D-Bus item references are cached in
`$XDG_RUNTIME_DIR/axctl/tray-items.json`, or, when `XDG_RUNTIME_DIR` is unset,
`$XDG_CACHE_HOME/axctl/tray/registrations.json` (defaulting to
`~/.cache/axctl/tray/registrations.json`). A daemon restart can re-query items
whose owning applications are still running; stale references are discarded.
At startup, axctl also scans live session-bus objects for StatusNotifierItems
that are still published but are not registered with the active watcher.
`Tray.Rescan` repeats this scan and reports the number of newly tracked items.
The tray RPC API has no CLI subcommands; use the methods described in the
[IPC API](ipc-api.md).

## Media players (MPRIS)

The daemon discovers running MPRIS players on the session D-Bus and reads or
controls each instance directly. No compositor or `playerctl` process is
required. The daemon must run on the same session bus as the players; if D-Bus
is unavailable, media requests fail without preventing the daemon from
serving other requests.

Players determine the metadata and controls they expose. For example, album
art is normally a URI from `mpris:artUrl`, not an image returned by axctl.
Use `axctl subscribe` for live media events and `Media.Info` with `all: true`
for the initial player list, identity, and capabilities; `State.Dump` does
not include players. See
[Events](events.md#independent-service-events), [Media CLI](cli.md#media-players),
and [Media IPC](ipc-api.md#media-players).

## Clipboard

Axctl can manage the regular Wayland clipboard on one seat. The daemon uses
`ext-data-control-v1` or falls back to `wlr-data-control` when offered by the
compositor. It does not require `wl-copy` or `wl-paste`. There is no X11 or
primary-selection backend. Use only one clipboard manager at a time to avoid
competing for ownership.

After capturing an offer, the daemon re-offers its MIME representations from
memory. They remain available after the source exits if axctl finished
capturing them in time. The protocols cannot make this handoff atomic. Axctl
does not replace oversized, failed, obsolete, or KDE password-marked offers.
An item can contain at most 16 formats and 16 MiB total. Formats that the
manager cannot capture are not available through `axctl clipboard paste`.

History is separately opt-in. Both payloads and the metadata index are
encrypted and authenticated under a per-user key from the running desktop
Secret Service. Axctl does not unlock the keyring or fall back to plaintext.
Copy and paste still work in memory while it is locked or unavailable.
History can contain sensitive data from applications that do not mark their
selections. Encryption protects stored history, not a selection offered to
other apps in your session.

The history stores up to 100 items or 128 MiB of payloads under
`$XDG_STATE_HOME/axctl/clipboard` (default `~/.local/state/axctl/clipboard`).
If its writer is busy or unavailable, a copy can succeed without being
archived. History and its manual ordering survive daemon restarts; the active
selection is not automatically restored. Use `axctl clipboard history delete ID`
or `axctl clipboard history clear` to discard past entries while the history is
unlocked. Neither command clears the active clipboard or guarantees forensic
erasure. See [Configuration](configuration.md#clipboard) and the
[CLI reference](cli.md#clipboard).

## Brightness

Brightness is native-first and needs no external tools:

- Internal panels are read and written directly through sysfs
  (`/sys/class/backlight/<device>/brightness` together with
  `max_brightness`). Each panel is addressed individually, so multiple
  internal panels are fully supported.
- External displays are controlled by speaking DDC/CI directly over
  `/dev/i2c-*` (VCP code `0x10` for brightness). Enumeration probes the I²C
  buses in parallel for a valid EDID and/or a valid brightness reply,
  validates reply checksums, scales values against the maximum the monitor
  itself reports, follows the spec inter-message waits (40 ms get / 50 ms
  set), tolerates leading garbage or null replies, retries transient bus
  failures with backoff, and bounds bus transactions with an I²C timeout.
- `brightnessctl` and `ddcutil` are only optional fallbacks: they are
  consulted for an operation when the native path fails (or when native
  DDC enumeration found no display), and only when installed. Their
  absence is the normal, supported case — the daemon works with an empty
  `PATH`, which the tests pin.

Common IDs:

| ID | Meaning |
|---|---|
| `backlight-<kernel-device>` | A specific internal panel, for example `backlight-amdgpu_bl1`. |
| `backlight` | Resolves to all enumerated internal panels in list/set/adjust/save operations; `get` resolves to the first panel (sorted by kernel name) and reads that panel. |
| `ddc-<bus>` | External display associated with the bus, for example `ddc-3`. |
| `all` or an empty string | All devices for list/set/adjust/save/restore. |

The `kind` field of a device is `"backlight"` or `"ddc"` (changed from the
historical `"brightnessctl"`/`"ddcutil"` values; device names are unchanged,
so saved values and scripts addressing devices by name keep working).
External devices also carry a `model` parsed from EDID when available
(for example `GSM:59A9`).

Permissions are the kernel's usual ones and are not bypassed: writing a
backlight usually requires the `video` group, and opening `/dev/i2c-*`
requires the `i2c` group. Permission errors say so explicitly. The installers
(`make install` and `install.sh`, when run with sudo on non-NixOS systems)
add the invoking user to both groups — creating them if missing — and fix
the current device nodes' groups; log out and back in for the membership to
take effect. On NixOS, add `video` and `i2c` to
`users.users.<name>.extraGroups` and set `hardware.i2c.enable = true`.

Exposed values are fractions from 0 to 1. A 0% request to an internal panel
maps to the smallest nonzero step (ceil of 1% of its range, at least one raw
unit) so panels dim to their minimum instead of switching off, while DDC
supports 0%. `adjust` clamps the result to 0.05..1. Saved values persist as
percentages in `$XDG_CONFIG_HOME/axctl/brightness.tsv` or
`~/.config/axctl/brightness.tsv`. Restoring an ID requires that it was
previously saved; restoring with `all` (or an omitted monitor) restores every
saved entry, while `restore backlight` is not a group restore.

### Coalescing, caching, and events under load

The daemon coalesces rapid writes per device, so shells can drive sliders at
full rate without hammering the hardware:

- A `set`/`adjust` made while the device is idle applies synchronously and
  returns the real hardware result.
- Submissions made during an apply or inside the coalescing interval
  (25 ms for backlight, 60 ms for DDC — just above the 50 ms DDC/CI
  inter-transaction gap the client paces) collapse to the latest pending value,
  which is written once the interval elapses. An accepted coalesced write
  returns success before the hardware apply; use `Brightness.Flush` to force
  the pending value now and observe its real result. `adjust` accumulates on
  the logical latest value, so no delta is lost to coalescing.
- `get`/`list` answer with the logical latest value while a write is pending
  or in flight. Enumeration is cached for 5 s and DDC readbacks for 2 s
  (backlight sysfs reads are cheap and always fresh), so polling stays cheap;
  a failed apply invalidates the enumeration cache. A hot-plugged display can
  therefore take up to the enumeration TTL to appear.

Enumeration cost is bounded so a slow bus cannot stall the first request:
the daemon warms the cache in the background at startup, buses DRM maps to
connectors are probed first when available (full scan otherwise), each bus
probe is abandoned after 350 ms (some GPU adapters block ~1 s per write on
non-display pins), and `list` serves the stale cache while refreshing in the
background once the TTL expires. Targeting a known device never re-probes
the buses. On the hardware side, the DDC/CI inter-transaction gap is paced
*before* the next transaction instead of sleeping after a `set`, so a single
write returns as soon as it is on the bus. Measured on a real DDC monitor:
cold `list` dropped from ~3.1 s to ~0.33 s, and a `set` issued after several
idle seconds from ~3.1 s to ~6 ms.
- `Event.BrightnessChanged` is emitted once per successful hardware apply
  with the absolute value (read back from sysfs for backlight, the accepted
  value for DDC), not per RPC. Closing the daemon flushes pending values
  best-effort.

## Network

The network service is a universal, backend-agnostic view of the machine's
connectivity. You are not forced into one networking stack: axctl observes
through the kernel and, when present, talks to whichever manager already owns
each device. The daemon starts and answers queries even when no manager is
running; only the operations that need a controller are then reported as
unsupported or unavailable.

Design rules:

- **Observation is universal and needs no privileges.** Interfaces, addresses,
  routes, and cached Wi-Fi scan results are read natively over rtnetlink and
  nl80211. This works with no NetworkManager, iwd, or wpa_supplicant running,
  and with an empty `PATH` (no `ip`/`iw`/`nmcli` binaries are required).
- **One writer per resource.** The service first resolves which backend owns
  a device (for example, NetworkManager `Managed=yes`, or a matching
  systemd-networkd unit) and only then writes through that owner. It never
  drives two managers against the same interface at once: if NetworkManager
  manages a Wi-Fi device, axctl uses NetworkManager and does not also talk to
  iwd or wpa_supplicant underneath it.
- **Capabilities are narrow and honest.** Each backend implements only the
  planes it can really perform (Wi-Fi control, saved profiles, radios,
  hotspot, device listing). `Network.Status` and `Network.Capabilities`
  report availability, per-backend capabilities, the effective backend per
  plane, and any configured preference. Unsupported operations return an
  explicit error instead of fake success.

Supported backends:

| Backend | Transport | Can do | Notes |
|---|---|---|---|
| Kernel netlink (`netlink`) | rtnetlink / nl80211 sockets | List devices, addresses, routes; cached Wi-Fi access points; link/address change events | Read-only for an unprivileged daemon: writes need `CAP_NET_ADMIN`, which axctl does not assume and never escalates to (no sudo/pkexec). nl80211 alone cannot join WPA/WPA2/WPA3/EAP networks. |
| NetworkManager (`networkmanager`) | System D-Bus | Devices, Wi-Fi scan/connect/disconnect/forget, saved profiles (Ethernet, Wi-Fi, VPN, WireGuard), activation, Wi-Fi radios, hotspot (shared connection), connectivity state | Primary controller when present. Permissions follow NetworkManager's Polkit policy for the active session; a headless daemon without a Polkit agent may be denied some actions. If NetworkManager drives iwd as its Wi-Fi backend, axctl still talks to NetworkManager. |
| iwd (`iwd`) | System D-Bus | Wi-Fi devices, scan, connect to open or already-known networks, forget known networks, device power, access-point (hotspot) mode | Standalone Wi-Fi controller when NetworkManager is absent. Access is by iwd's D-Bus group policy (commonly `wheel`/`netdev`), not Polkit. Connecting to a *new* secured network needs a passphrase agent, which axctl does not provide yet (see below). |
| wpa_supplicant (`wpa_supplicant`) | Control socket (`/run/wpa_supplicant/<iface>`, configurable) | Wi-Fi scan/connect/disconnect/forget at layer 2 | Only used when no manager above it owns the device and the socket is accessible (often root-only on stock installs). It does not configure IP addresses; pair it with systemd-networkd or another L3 provider. |
| systemd-networkd (`systemd-networkd`) | System D-Bus | Read-only: managed links and their operational/administrative state | networkd configuration is declarative (`.network`/`.netdev` files); axctl does not scan for or join Wi-Fi and does not edit those files. |
| rfkill (`rfkill`) | `/sys/class/rfkill` + `/dev/rfkill` | List radios; power Wi-Fi/Bluetooth/WWAN radios when the device node ACL allows it | Fallback radio control when no manager reports the radio. |

What you can do through the `Network.*` methods (see the
[IPC API](ipc-api.md) and [CLI reference](cli.md)): list devices and routes,
list or scan Wi-Fi networks, connect/disconnect/forget Wi-Fi, list and
activate/deactivate saved profiles (including VPN and WireGuard connections
managed by NetworkManager), list radios and set their power, and start/stop a
Wi-Fi hotspot. WWAN/cellular and Bluetooth PAN devices appear in device
lists when a manager exposes them (NetworkManager via ModemManager/BlueZ);
axctl does not drive ModemManager or BlueZ directly while another manager
owns the device.

Secrets and permissions:

- axctl runs as your normal user. Network writes go through the owning
  manager's own authorization (Polkit for NetworkManager, D-Bus group policy
  for iwd, socket permissions for wpa_supplicant). If that authorization
  fails, the error says so; axctl never invokes sudo or pkexec.
- Wi-Fi passwords are optional parameters. Connecting to an already-saved
  network never needs one. A password given for a new network is handed to
  the owning backend over D-Bus (NetworkManager) or its local control socket
  (wpa_supplicant) — never through a command-line tool's argv — and axctl
  does not store it. With iwd, a new secured network currently fails with an
  explicit "needs a secret agent" error because axctl does not register an
  iwd agent yet; use NetworkManager or wpa_supplicant, or provision the
  network with `iwctl` first.
- The axctl socket itself is same-UID only (see
  [Architecture](architecture.md)); it is not a security boundary between
  hostile processes of the same user. Treat Wi-Fi passwords sent over IPC
  accordingly and prefer saved profiles.

Backend selection: by default the effective backend per plane is resolved
automatically (NetworkManager first, then iwd, wpa_supplicant,
systemd-networkd, and finally kernel/rfkill fallbacks). You can override the
preference per plane in the `[network]` TOML section or with the
`AXCTL_NETWORK_WIFI_BACKEND`, `AXCTL_NETWORK_LINK_BACKEND`,
`AXCTL_NETWORK_VPN_BACKEND`, and `AXCTL_NETWORK_RADIO_BACKEND` environment
variables (`auto` is the default). An override never overrides ownership: a
device managed by another backend is still controlled by its owner.

Disable the service completely with `AXCTL_NETWORK=0` or `[network]
enabled = false`. Network changes are emitted as independent-service events
(`Event.NetworkDeviceChanged`, `Event.NetworkConnectionChanged`,
`Event.NetworkWifiScanDone`, `Event.NetworkRadioChanged`); subscribe first
and then query `Network.Devices`/`Network.WifiNetworks` for current state,
as with media players. Not yet supported: ConnMan, direct ModemManager/BlueZ
control, managing OpenVPN/strongSwan daemons directly, and a built-in secret
agent for new secured networks (NetworkManager new-network passwords passed
in the request are supported).

## Audio

`Audio.*` controls the session sound server through its native PulseAudio
protocol, spoken directly by axctl (pure Go, no subprocesses, no
`pactl`/`wpctl` dependency; cookie authentication follows the same
same-user session rules as other Pulse clients). The same protocol is
implemented by classic PulseAudio and by PipeWire's `pipewire-pulse`, so
both are covered by the single `pulse` backend. WirePlumber exposes no
D-Bus control API (its D-Bus modules only cover device reservation,
logind, portals, notifications, and MPRIS), so axctl never talks to it
directly; PipeWire sessions without `pipewire-pulse` have no Pulse server
and report the service as unavailable rather than faking control.

Semantics to know:

- Device identity is the stable server name (`Device.id` equals the name,
  e.g. `alsa_output.pci-…` or `bluez_output.…`). Stream indices are
  server-ephemeral: always take them from a fresh `Audio.Streams` result.
- Volume is a fraction of normal volume: `1.0` is 100% (the `pactl`
  percent divided by 100; the per-channel `volumes` list also
  carries the raw value, percent, and dB). Values above `1.0` request
  server-side boost where the server allows it. Setting a device volume
  scales its channels proportionally, preserving balance.
- `default: true` marks the effective default sink/source (the
  `default.audio.*` metadata under PipeWire). Setting the default writes
  the user's configured preference (`default.configured.audio.*`), which
  WirePlumber may then apply asynchronously; re-query to confirm.
- Sources include sink monitors (names ending in `.monitor`, flagged
  `"monitor": true`). They can be volume-controlled but are not offered
  as the default recording source unless explicitly set.
- Per-application streams (`playback` = sink inputs, `record` =
  source outputs) support volume, mute, moving to another device, and
  kill. Moving a stream to the current default sink under
  `pipewire-pulse` clears its preferred target instead of pinning it.
- Cards expose profiles (for example Bluetooth A2DP vs HSP) and ports.
  WirePlumber policies can override a profile asynchronously (for
  example Bluetooth headset-profile autoswitch when recording starts);
  the subscription events make the daemon state converge again.
- Suspend/resume is reported as unsupported under `pipewire-pulse`
  (its suspend command is a no-op in that direction) and is only
  honoured by a classic PulseAudio server.
- One backend owns the whole graph (as with the single-writer rule for
  network devices): axctl never drives two audio stacks at once.
  Backend preference is `auto` by default; select with `[audio]`,
  `AXCTL_AUDIO_BACKEND`, or disable the service with
  `AXCTL_AUDIO=0` / `[audio] enabled = false`.

Audio changes are emitted as independent-service events (`Event.AudioDeviceChanged`,
`Event.AudioStreamChanged`, `Event.AudioCardChanged`, `Event.AudioChanged`);
subscribe first and then query `Audio.Devices`/`Audio.Streams`/`Audio.Cards`
for current state, as with media players and network.

## Dark mode

`Darkmode.*` runs `gsettings` on `org.gnome.desktop.interface color-scheme`,
using the values `prefer-dark` and `prefer-light`. `gsettings` and that schema
must be available in the session. This does not directly change each
application's internal preferences.

## Idle, inhibition, and application/media detection

The idle manager uses its own Wayland connection and the
`ext_idle_notifier_v1` and `zwp_idle_inhibit_manager_v1` extensions when
available. niri honors only inhibitors attached to visible surfaces; axctl
creates a transparent layer-shell surface for this when layer-shell is
available.

- `IdleWait`/`ResumeWait`/`IsIdle` and monitors with
  `respect_inhibitors=true` observe session idle and respect application
  inhibitors.
- `InputIdleWait`/`InputResumeWait`/`IsInputIdle` and monitors with
  `respect_inhibitors=false` observe physical input and ignore inhibitors.
- `IdleMonitorCreate` is stateful and emits `Event.IdleMonitorChanged` when the
  threshold is crossed.
- The legacy `System.IdleInhibit` method and `IdleInhibitorCreate` resources are
  Wayland inhibitors; `System.InhibitSystem` is different and keeps a
  `systemd-inhibit --what=sleep:idle` process running.
- `AppInhibitCheck` uses Hyprland/niri clients when possible and falls back to
  process inspection. Default patterns include VLC, mpv, Firefox, Chromium,
  Chrome, Brave, Vivaldi, and Steam. On Mango it also checks cached windows.
- `MediaInhibitCheck` inspects `pactl list sink-inputs`, excludes muted/corked
  streams and some audio services, and returns distinct matching application
  names in `apps`; `count` is the number of those names, not the number of
  streams. If `pactl` fails or there are no matches, it returns `count: 0` and
  `apps: null`.

If opening the Wayland connection for idle management fails, the daemon still
starts and logs a warning; idle-manager RPCs, including the app/media checks and
`System.InhibitSystem`, then return an unavailable error. If the connection
works but an individual Wayland extension is absent, only methods requiring
that extension fail.

## Modifier-alone binds

An entry such as `SUPER + Super_L` means to run the command when **releasing**
Super, provided no other key or button was pressed while it was held. The
recognized modifier groups are Super, Alt, Ctrl, and Shift.

- **Hyprland and Mango**: the generator writes a native release bind.
- **niri**: the compositor has no release action. axctl reads events from
  `/dev/input/event*` in read-only mode (no grab or uinput) and runs the
  command when the modifier is released without other interaction. The command
  runs in a separate process session so it can outlive axctl.

For niri, the daemon user must belong to the `input` group and must log in
again for the new group membership to take effect. The installer attempts to
add the group on non-NixOS distributions; on NixOS, configure
`users.users.<name>.extraGroups`. Verify with:

```sh
id | tr ',' '\n' | grep -w input
axctl system keymon-status
```

The monitor starts when the first bind is registered and opens devices present
at that time. Keyboards added later require a daemon restart. Any key, mouse
button, or wheel input cancels the candidate; pointer movement does not. If no
device can be read, the binds remain disabled and a warning is logged.
