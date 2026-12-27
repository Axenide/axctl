# IPC API

axctl uses a local Unix socket. This document describes the API implemented by
`pkg/server.Server`; it is not the native IPC protocol of Hyprland, niri, or
Mango.

## Framing and format

Each request is a JSON object sent to the socket. One newline-terminated
request per line is recommended:

```json
{"id":1,"method":"Window.List","params":{}}
```

`jsonrpc` is not required in a request. The fields are:

| Field | Type | Purpose |
|---|---|---|
| `id` | any JSON value | Copied to the response. |
| `method` | string | Exact, case-sensitive method name, such as `Window.List`. |
| `params` | object | Method arguments; use `{}` when there are none. |

A successful response looks like this:

```json
{"id":1,"result":[{"id":"42","title":"Editor"}]}
```

Mutations without a payload usually return `{"id":1,"result":"ok"}`.
Errors are strings, not standard JSON-RPC error objects:

```json
{"id":1,"error":"feature not supported on this compositor"}
```

The server accepts multiple sequential requests on the same connection. After
starting a subscription (`System.Subscribe`), that connection is dedicated to
receiving notifications; use another connection for new requests. Requests
are limited to 24 MiB of JSON before decoding; the daemon closes a connection
that exceeds this limit.

## Compositor state

`Window.List`, `Workspace.List`, and `Monitor.List` read from the daemon cache.
`Window.Active` and `Workspace.Active` query the backend directly. The monitor,
window, and workspace lists are initialized at startup and reconciled with
compositor events. Returned objects and their fields are described in the
[Data model](data-model.md).

| Method | Parameters | Result/semantics |
|---|---|---|
| `Window.List` | `{}` | `Window[]` from the cache. |
| `Window.Active` | `{}` | `{ "id": string }`. |
| `Window.Focus` | `{ "id": string }` | Focus the specified ID. |
| `Window.FocusDir` | `{ "direction": "l"\|"r"\|"u"\|"d" }` | Focus in that direction. |
| `Window.Close` | `{ "id"?: string }` | Close a window; an empty or omitted ID resolves to the active window. |
| `Window.Move` | `{ "direction": string, "id"?: string }` | Move in a direction. Valid CLI directions: `l/r/u/d`. |
| `Window.Resize` | `{ "width": int, "height": int, "id"?: string }` | Request a size; units and interpretation depend on the backend. |
| `Window.ToggleFloating` | `{ "id"?: string }` | Toggle floating mode. |
| `Window.Fullscreen` | `{ "state": bool, "id"?: string }` | Request real fullscreen. |
| `Window.Maximize` | `{ "state": bool, "id"?: string }` | Request maximized state; niri implements a blind toggle. |
| `Window.FakeFullscreen` | `{ "state": bool, "id"?: string }` | Report fullscreen state to the client without occupying the output; niri uses a blind toggle. |
| `Window.Pin` | `{ "state": bool, "id"?: string }` | Pin/global state depending on the backend; niri does not support it. |
| `Window.ToggleGroup` | `{ "id"?: string }` | Toggle window groups when supported. |
| `Window.GroupNav` | `{ "direction": string }` | Navigate within a group; use `f`/`b` or backend aliases. |
| `Window.LayoutProp` | `{ "key": string, "value": string, "id"?: string }` | Set a layout property; Mango supports scroller proportions. |
| `Window.MovePixel` | `{ "x": int, "y": int, "id"?: string }` | Move to an absolute position where implemented by the backend. On niri, this applies to floating windows. |
| `Window.MoveToWorkspaceSilent` | `{ "workspace_id": string, "window_id"?: string }` | Move without switching to the workspace when supported. |

If a window `id` is omitted in methods that resolve one, axctl calls
`ActiveWindow`. Unknown IDs, invalid parameters, and compositor limitations are
reported in `error`.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Workspace.List` | `{}` | `Workspace[]` from the cache. |
| `Workspace.Active` | `{}` | Active workspace, or an error if it cannot be determined. |
| `Workspace.Switch` | `{ "id": string }` | Switch workspace/tag; some backends accept `+1`, `r+1`, `-1`, and `r-1`. |
| `Workspace.MoveTo` | `{ "workspace_id": string, "window_id"?: string }` | Move a window (active by default); behavior depends on the backend. |
| `Workspace.ToggleSpecial` | `{ "name"?: string }` | Toggle a special workspace when available. |
| `Monitor.List` | `{}` | `Monitor[]` from the cache. |
| `Monitor.Focus` | `{ "id": string }` | Focus a monitor. |
| `Monitor.MoveTo` | `{ "monitor_id": string, "window_id"?: string }` | Move a window to a monitor. |
| `Monitor.SetDpms` | `{ "monitor_id"?: string, "on": bool }` | Turn DPMS on/off; an empty ID may refer to all monitors on Hyprland. |
| `Overview.Toggle` | `{}` | Toggle overview on niri and Mango. |

## Layouts

| Method | Parameters | Result |
|---|---|---|
| `Layout.List` | `{}` | `{items: Layout[], active?: string, compositor: string, source: string}`. |
| `Layout.Current` | `{}` | Current `Layout` object. |
| `Layout.Set` | `{ "name": string }` | Set the layout if the backend supports it. |
| `Layout.Next` | `{ "wrap"?: bool }` | Advance; `wrap` defaults to `true`. Returns the new `Layout`. |
| `Layout.Prev` | `{ "wrap"?: bool }` | Go back; `wrap` defaults to `true`. Returns the new `Layout`. |

If `wrap=false` and the end of the list is reached, the layout is not changed
and the current layout is returned. A backend may use a static list; check
`source` before assuming all names come from the compositor.

## Configuration and keybinds

| Method | Parameters | Result/semantics |
|---|---|---|
| `Config.Get` | `{ "key": string }` | Returns key-specific JSON with no common schema: Hyprland forwards its raw `j/getoption` object; niri and Mango return cached appearance-key values. Unsupported keys fail. |
| `Config.Set` | `{ "key": string, "value": any }` | Change an option or regenerate config, depending on the backend. |
| `Config.Batch` | `{ "configs": { "key": value, ... } }` | Apply multiple options. niri applies universal appearance settings through its cached generated config. Mango splits universal appearance settings (cached/generated config) from other settings (native runtime batch). Hyprland sends the batch to its runtime API. |
| `Config.Apply` | `{ "payload": string }` | `payload` is a JSON string containing `ConfigUniversal`; writes generated files and reloads. |
| `Config.KeybindsBatch` | `{ "payload": string }` | JSON string containing `{ "binds": Keybind[], "unbinds": KeybindTarget[] }`. |
| `Config.BindKey` | `{ "mods": string, "key": string, "command": string }` | Add a keybind incrementally. Mango writes it to generated config; niri only handles modifier-alone binds through axctl's key monitor. |
| `Config.UnbindKey` | `{ "mods": string, "key": string }` | Remove the keybind if supported. Mango updates generated config; niri only handles modifier-alone binds through axctl's key monitor. |
| `Config.RawBatch` | `{ "command": string }` | Native text batch; Hyprland only. |
| `Config.Reload` | `{}` | Reload the compositor root config; does not reread TOML. |
| `Config.GetAnimations` | `{}` | Raw JSON from Hyprland's `j/animations` endpoint; backend-native and not normalized. Unsupported on niri and Mango. |

A `Keybind` contains `modifiers: string[]`, `key`, `dispatcher`, `argument`,
`enabled: bool`, and optional `flags`. `KeybindTarget` contains `modifiers` and
`key`. Unbinds are processed before binds. Generator behavior and persistence
are described in [TOML configuration](configuration.md).

## `System` methods

### Compositor and input

| Method | Parameters | Result/semantics |
|---|---|---|
| `System.Execute` | `{ "command": string }` | Execute a command through the compositor. |
| `System.GetCursorPosition` | `{}` | `{ "x": int, "y": int }`; not supported by every backend. |
| `System.GetCapabilities` | `{}` | `{ "blur": bool, "shadows": bool, "animations": bool, "rounded_corners": bool, "workspaces_supported": bool, "windows_supported": bool, "layout_introspection": bool, "layout_set_supported": bool, "blind_state_toggles": bool, "live_config_get": bool }` Behavioral fields: layout enumeration introspected vs static, `layout set` supported, maximize/fake-fullscreen are blind toggles (niri), and live `Config.Get` (hyprland only)`. |
| `System.GetCompositor` | `{}` | String: `hyprland`, `niri`, `mango`, or `unknown`. |
| `System.KeymonStatus` | `{}` | `{ "open": bool, "binds": map<string, string>, "devices": string[], "errors": map<string, string> }` for the modifier-alone bind monitor. |
| `System.SwitchKeyboardLayout` | `{ "action"?: string }` | `next`, `prev`, or an index when supported by the backend; omitted means `next`. |
| `System.SetKeyboardLayouts` | `{ "layouts": string, "variants"?: string }` | Set comma-separated XKB layout lists when supported. |
| `System.Exit` | `{}` | Request compositor exit. |

### Idle monitors and inhibitors

All timeouts are in milliseconds. `IdleWait`, `ResumeWait`, `IsIdle`, the
`Input*` methods, and enabling an idle monitor require the Wayland
idle-notifier extension; enabling a Wayland inhibitor requires the idle-inhibit
extension. Calls may fail with `Idle management not supported on this
session`, `idle_notify not supported by compositor`, or
`idle_inhibit not supported by compositor`. `System.InhibitSystem` uses
`systemd-inhibit`, while the app/media checks use compositor, process, or audio
data; all of these RPCs are also unavailable if the daemon could not initialize
its Wayland idle manager.

| Method | Parameters | Result/semantics |
|---|---|---|
| `System.IdleInhibit` | `{ "on": bool }` | Enable/disable the compatibility Wayland inhibitor. |
| `System.IdleWait` | `{ "timeout_ms": uint }` | Block until the session has been idle for this interval; respects inhibitors. |
| `System.ResumeWait` | `{ "timeout_ms": uint }` | Wait for the idle threshold to be crossed, then wait for activity to resume. |
| `System.IsIdle` | `{ "timeout_ms": uint }` | Returns the string `"true"` or `"false"`. |
| `System.InputIdleWait` | `{ "timeout_ms": uint }` | Wait for physical input to become idle, ignoring inhibitors. |
| `System.InputResumeWait` | `{ "timeout_ms": uint }` | Wait for physical activity to resume after idle. |
| `System.IsInputIdle` | `{ "timeout_ms": uint }` | Returns the string `"true"` or `"false"`. |
| `System.IsInhibited` | `{}` | Compatibility Wayland inhibitor state as a boolean string. |
| `System.IdleMonitorCreate` | `{ "timeout_ms"?: uint, "respect_inhibitors"?: bool, "enabled"?: bool }` | Create and return `IdleMonitorState`. Defaults: `0`, `true`, `true`. |
| `System.IdleMonitorUpdate` | `{ "id": uint, "timeout_ms"?: uint, "respect_inhibitors"?: bool, "enabled"?: bool }` | Update the specified fields and return full `IdleMonitorState`. |
| `System.IdleMonitorGet` | `{ "id": uint }` | Return `IdleMonitorState`. |
| `System.IdleMonitorDestroy` | `{ "id": uint }` | Destroy the monitor. |
| `System.IdleInhibitorCreate` | `{ "enabled"?: bool }` | Create a Wayland inhibitor; defaults to `false`; returns `IdleInhibitorState`. |
| `System.IdleInhibitorSet` | `{ "id": uint, "enabled": bool }` | Enable/disable and return `IdleInhibitorState`. |
| `System.IdleInhibitorGet` | `{ "id": uint }` | Return `IdleInhibitorState`. |
| `System.IdleInhibitorDestroy` | `{ "id": uint }` | Destroy the inhibitor. |
| `System.InhibitSystem` | `{ "on": bool }` | Start/stop `systemd-inhibit` to block system sleep/idle. |
| `System.IsSystemInhibited` | `{}` | Returns the string `"true"` or `"false"`. |
| `System.AppInhibitCheck` | `{ "patterns"?: string[] }` | `map<string, true>` from matching application identifiers to `true`; see [Services](services.md). |
| `System.MediaInhibitCheck` | `{}` | `{ "count": int, "apps": string[] (nullable) }` with distinct nonempty application names from sink inputs not marked muted/corked; `count` is the number of names, not streams. |

`IdleMonitorState` is
`{ "id": uint, "enabled": bool, "timeout_ms": uint, "respect_inhibitors": bool, "is_idle": bool }`.
`IdleInhibitorState` is
`{ "id": uint, "enabled": bool }`. `KeymonStatus.binds` maps modifier groups to
commands; `devices` contains device paths and `errors` maps device paths to
error strings.

Monitors and inhibitors live in daemon memory. Their IDs do not survive a
process restart.

## Dark mode and brightness

| Method | Parameters | Result/semantics |
|---|---|---|
| `Darkmode.On` / `Darkmode.Off` | `{}` | Set `prefer-dark` or `prefer-light` using `gsettings`. |
| `Darkmode.Toggle` | `{}` | Toggle the current color scheme. |
| `Darkmode.Status` | `{}` | `{ "dark": bool }`. |
| `Brightness.List` | `{ "monitor"?: string }` | `BrightnessDevice[]`, optionally filtered by ID/name. |
| `Brightness.Get` | `{ "monitor": string }` | `{ "brightness": number }`, normalized to 0..1. |
| `Brightness.Set` | `{ "monitor"?: string, "value": number }` | Absolute value; applies to all devices if monitor is omitted. |
| `Brightness.Adjust` | `{ "monitor"?: string, "delta": number }` | Relative delta; applies to all devices if monitor is omitted. |
| `Brightness.Save` | `{ "monitor"?: string }` | Save the current value; saves all devices if monitor is omitted. |
| `Brightness.Restore` | `{ "monitor"?: string }` | Restore the saved value; restores all saved devices if monitor is omitted. |
| `Brightness.Flush` | `{ "monitor"?: string }` | Force any coalesced pending write to the hardware now and return its real result; no-op when nothing is pending. |

Each `BrightnessDevice` is `{ "name": string, "key"?: string, "kind":
"backlight" | "ddc", "bus"?: string, "model"?: string, "brightness"?: number }`.
`brightness` is normalized to 0..1 and is omitted when the current value cannot
be read; `key` is the canonical monitor identifier used by
`Event.BrightnessChanged`, and `model` carries the EDID manufacturer/product
for external displays when available.

`Brightness.Set` and `Brightness.Adjust` are coalesced per device inside the
daemon under rapid succession (see [System services](services.md)):
`Event.BrightnessChanged` is emitted once per successful hardware apply, and
`Brightness.Flush` forces a pending value to apply immediately. Internal
panels are addressed per kernel device, so multiple panels are supported.

## Network

`Network.*` works without a compositor. Devices are merged from the kernel
observer (netlink) and any manager that reports them; each device's
`backend` field names the backend that *controls* it (empty when no manager
owns it), and `managed` mirrors the owner's claim. See
[System services](services.md#network) for backend semantics, ownership, and
permissions.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Network.Status` | `{}` | `{ "state": "available"\|"unavailable"\|"disabled", "backends": BackendStatus[], "connectivity"?: string, "effective"?: {plane: backend}, "preferences"?: {plane: string} }`. |
| `Network.Capabilities` | `{}` | `{ "backends": BackendStatus[], "effective"?, "preferences"? }` — same backend view as `Status` without the connectivity probe. |
| `Network.Devices` | `{}` | `Device[]` sorted by name: `{ "id", "name", "kind": "wifi"\|"ethernet"\|"bluetooth"\|"wwan"\|"bond"\|"bridge"\|"tunnel"\|"loopback"\|"other", "backend"?, "managed", "state"?, "connected", "up", "carrier", "mac"?, "mtu"?, "addresses"?, "gateway"?, "dns"?, "ssid"?, "bssid"?, "signal"?, "frequency_mhz"?, "powered"?, "driver"? }`. `signal` is 0–100 when known. |
| `Network.Routes` | `{}` | `Route[]`: `{ "destination": string ("default" or CIDR), "gateway"?, "device"?, "metric"? }` from the kernel. |
| `Network.WifiNetworks` | `{ "device"?: string }` | `AccessPoint[]` known without a new scan: `{ "device", "ssid", "bssid"?, "signal", "signal_dbm"?, "frequency_mhz"?, "security"?, "saved", "connected", "hidden" }` (`security` is coarse, e.g. `open`, `wpa-psk`, `wpa2-psk`, `psk`, `wpa-eap`, `wep`, `unknown`). |
| `Network.WifiScan` | `{ "device"?: string }` | Triggers a scan through the device's controller (or nl80211 where permitted) and returns the resulting `AccessPoint[]`. Permission failures are reported as errors. |
| `Network.WifiConnect` | `{ "device"?, "ssid"?, "bssid"?, "password"?, "hidden"? }` | Connects through the owning backend. Saved profiles are activated without a password; a password creates/uses a new connection and is passed to the backend, never stored by axctl. `ssid` or `bssid` is required. Returns once the backend accepts the activation — association/DHCP then proceed asynchronously, so poll `Network.Devices` until the device reports `connected` (this can take several seconds). |
| `Network.WifiDisconnect` | `{ "device": string }` | Disconnects the device through its owner. |
| `Network.WifiForget` | `{ "device"?: string, "ssid": string }` | Removes the saved network (`ssid` may also be a saved profile id/uuid where the backend supports it). |
| `Network.Profiles` | `{}` | Saved connection profiles from profile backends: `{ "id", "uuid"?, "name", "type", "backend", "device"?, "active" }` (Wi-Fi, Ethernet, VPN, WireGuard, …). |
| `Network.Activate` | `{ "id": string }` | Activates a profile by `id`, `uuid`, or `name` (for example a VPN). |
| `Network.Deactivate` | `{ "id": string }` | Deactivates an active profile by `id`, `uuid`, or `name`. |
| `Network.Radios` | `{}` | `Radio[]`: `{ "kind": "wifi"\|"bluetooth"\|"wwan"\|…, "name"?, "device"?, "powered", "hard_blocked"?, "backend" }`. |
| `Network.RadioSet` | `{ "kind"?: string, "device"?: string, "powered": bool }` | Powers the matching radio (kind and/or device) through its controlling backend. |
| `Network.HotspotStart` | `{ "device"?, "ssid", "password"? }` | Starts a Wi-Fi access point on the device through its owner (NetworkManager shared connection or iwd AP mode). |
| `Network.HotspotStop` | `{ "device": string }` | Stops the hotspot by disconnecting the device. |

Notes:

- Device parameters (`device`) accept a device `id`, interface name (for
  example `wlan0`), or backend reference. Omitting `device` in Wi-Fi calls
  selects the (single) Wi-Fi device when one exists.
- `BackendStatus` is `{ "name", "available", "detail"?, "observer",
  "controller", "wifi_control", "profile_control", "radio_control",
  "hotspot" }` with backend names `netlink`, `networkmanager`, `iwd`,
  `wpa_supplicant`, `systemd-networkd`, and `rfkill`.
- Errors distinguish unsupported (`… not supported by the available network
  backends` / backend cannot control this device), unavailable (service or
  backend absent/disabled), not found, and permission failures. A device
  owned by systemd-networkd or by the kernel observer alone cannot be used
  for Wi-Fi connect/scan control; that is reported, not faked.
- Changes arrive as `Event.NetworkDeviceChanged`,
  `Event.NetworkConnectionChanged`, `Event.NetworkWifiScanDone`, or
  `Event.NetworkRadioChanged` with `{ "type", "device"?, "backend"? }`
  params and no state snapshot. Subscribe first, then query
  `Network.Devices` or `Network.WifiNetworks` to resync (see
  [Events](events.md)).

## Audio

`Audio.*` works without a compositor. The `pulse` backend speaks the
native PulseAudio protocol directly (classic PulseAudio and
`pipewire-pulse`); see [System services](services.md#audio) for
semantics, monitor sources, profile overrides, and the suspend limit.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Audio.Status` | `{}` | `{ "state": "available"\|"unavailable"\|"disabled", "disabled": bool, "backend"?, "server"?: ServerInfo, "backends": BackendStatus[], "preferences"? }`. |
| `Audio.Capabilities` | `{}` | `{ "backends": BackendStatus[], "effective"?, "preferences"? }`. |
| `Audio.Devices` | `{ "kind"?: "sink"\|"source" }` | `Device[]`: `{ "id", "index", "name", "description"?, "kind": "sink"\|"source", "backend"?, "default", "muted", "volume", "volumes"?: ChannelVolume[], "channels"?, "sample_rate"?, "state"?, "driver"?, "monitor"?, "card_index"?, "active_port"?, "ports"?: Port[], "base_volume"?, "properties"? }`. `id` equals the stable server `name`; omitted `kind` returns sinks followed by sources. `volume` is a fraction of normal volume (`1.0` = 100%, the `pactl` percent divided by 100). |
| `Audio.Streams` | `{ "kind"?: "playback"\|"record" }` | `Stream[]`: `{ "index", "kind": "playback"\|"record", "backend"?, "name"?, "application"?, "binary"?, "icon"?, "media_name"?, "client_index"?, "device_index"?, "device_name"?, "muted", "corked"?, "has_volume"?, "volume_writable"?, "volume", "volumes"?, "driver"?, "properties"? }`. Indices are server-ephemeral. |
| `Audio.Cards` | `{}` | `Card[]`: `{ "index", "name", "description"?, "backend"?, "driver"?, "active_profile"?, "profiles"?: Profile[], "ports"?: CardPort[], "properties"? }`. |
| `Audio.SinkVolume` / `Audio.SourceVolume` | `{ "device": string, "volume"?: number, "delta"?: number }` | Sets the volume fraction (scaling channels proportionally) or adjusts it by `delta`. Exactly one of `volume`/`delta`. |
| `Audio.SinkMute` / `Audio.SourceMute` | `{ "device": string, "muted": bool }` | Mutes/unmutes the device. |
| `Audio.DefaultSink` / `Audio.DefaultSource` | `{ "device": string }` | Sets the default sink/source (the user's configured preference under PipeWire; applied asynchronously). |
| `Audio.SinkPort` / `Audio.SourcePort` | `{ "device": string, "port": string }` | Activates a device port. |
| `Audio.SuspendSink` / `Audio.SuspendSource` | `{ "device": string, "suspended": bool }` | Suspends/resumes the device; unsupported under `pipewire-pulse` (reported, not faked). |
| `Audio.StreamVolume` | `{ "kind"?: "playback"\|"record", "index": uint, "volume"?: number, "delta"?: number }` | Sets/adjusts a stream's volume; requires a volume-writable stream. |
| `Audio.StreamMute` | `{ "kind"?, "index": uint, "muted": bool }` | Mutes/unmutes a stream. |
| `Audio.StreamMove` | `{ "kind"?, "index": uint, "device": string }` | Moves a playback stream to a sink (or recording stream to a source). |
| `Audio.StreamKill` | `{ "kind"?, "index": uint }` | Kills a stream. |
| `Audio.CardProfile` | `{ "card": string, "profile": string }` | Activates a sound-card profile. |

Notes:

- `ServerInfo` is `{ "name", "version"?, "protocol"?, "user"?, "host"?,
  "default_sink"?, "default_source"?, "is_pipewire"?, "backend"? }`.
- `BackendStatus` is `{ "name", "available", "detail"?, "observer",
  "watch", "device_control", "stream_control", "card_control",
  "suspend_control" }` with the single backend name `pulse`.
- Errors distinguish unsupported (operation or stream volume not
  writable), unavailable (no server, disabled, unknown backend), not
  found (device/stream/card target), and permission failures.
- Changes arrive as `Event.AudioDeviceChanged`,
  `Event.AudioStreamChanged`, `Event.AudioCardChanged`, or
  `Event.AudioChanged` with `{ "type", "facility"?, "index"?,
  "backend"? }` params and no state snapshot. Subscribe first, then
  query `Audio.Devices`/`Audio.Streams`/`Audio.Cards` to resync (see
  [Events](events.md)).

## Bluetooth

`Bluetooth.*` works without a compositor, including when no compositor was
detected (zero bundle). The sole backend is BlueZ over the system D-Bus,
detected passively (`GetNameOwner` with `FlagNoAutoStart`); axctl never
auto-starts `bluetooth.service` and never runs `bluetoothctl`/`systemctl`/
`sudo`. With no BlueZ or no system bus, `Bluetooth.Status` reports
`state: "unavailable"` and operations fail with a `bluetooth unavailable`
error instead of faked success; `AXCTL_BLUETOOTH=0` or `[bluetooth]
enabled = false` reports `"disabled"`. Bluetooth events are standalone —
they are not part of `State.Dump` and are not replayed (see
[Events](events.md#independent-service-events)). See
[System services](services.md#bluetooth) for requirements, adapter
addressing, the pairing agent, permissions, and limitations.

An adapter is addressed by `hciN` id, object path (`/org/bluez/hci1`), or
adapter MAC. Omitting `adapter` uses the sole adapter; with several
adapters it fails and lists the adapter ids (never guessed). A device is
addressed by bare MAC, `<adapter>/<MAC>` id, or `/org/bluez/...` path; the
same MAC on two adapters needs an explicit `adapter` or the combined id.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Bluetooth.Status` | `{}` | `{ "state": "available"\|"unavailable"\|"disabled", "disabled": bool, "detail"?: string, "backend": "bluez", "agent_registered": bool, "agent_capability"?: string, "adapters": Adapter[], "backends": BackendStatus[] }`. `BackendStatus` is `{ "name", "available", "detail"? }` with the single backend name `bluez`. |
| `Bluetooth.Capabilities` | `{}` | `{ "backend": "bluez", "backends": BackendStatus[], "agent_capability"?: string, "multi_adapter", "discovery", "pairing_agent", "connect", "profiles", "battery" }` — booleans report what the detected backend really supports. |
| `Bluetooth.Adapters` | `{}` | `Adapter[]` (see below). |
| `Bluetooth.AdapterSet` | `{ "adapter"?, "alias"?, "powered"?, "discoverable"?, "discoverable_timeout"?, "pairable"?, "pairable_timeout"?, "connectable"? }` | Sets the given pointer fields on one adapter; at least one field is required. Returns the updated `Adapter`. |
| `Bluetooth.DiscoveryFilters` | `{ "adapter"? }` | Reports the discovery filter shape (`transport` `bredr`\|`le`\|`auto`, `uuids`, `rssi`, `pathloss`, `duplicate_data`, `discoverable`, `pattern`) supported for the adapter. |
| `Bluetooth.DiscoveryStart` | `{ "adapter"?, "filter"? }` | Starts discovery on one adapter; axctl tracks adapters it started. A second start on the same adapter fails as in-progress (BlueZ error names preserved). Returns the updated `Adapter`. |
| `Bluetooth.DiscoveryStop` | `{ "adapter"? }` | Stops axctl-started discovery only. Stopping an adapter axctl did not start fails with an invalid-argument error. |
| `Bluetooth.Scan` | `{ "adapter"?, "duration_ms"?, "filter"? }` | Start + wait + stop + list. `duration_ms` defaults to 10000 and is clamped to at most 60000. Returns `Device[]` found during the scan. |
| `Bluetooth.Devices` | `{ "adapter"? }` | `Device[]` for one adapter (resolvable as above). Use `Bluetooth.Adapters` first when several adapters exist. |
| `Bluetooth.DeviceGet` | `{ "adapter"?, "device": string }` | One `Device` by MAC, `<adapter>/<MAC>` id, or object path. |
| `Bluetooth.Pair` | `{ "adapter"?, "device": string }` | Blocking on the calling connection until pairing completes, times out (3 minutes), or fails. Prompts arrive as `Event.BluetoothPairingPrompt`; reply from a separate connection (see below). Returns the paired `Device`. |
| `Bluetooth.CancelPairing` | `{ "adapter"?, "device": string }` | Calls `Device1.CancelPairing` and aborts the pairing attempt for the device. |
| `Bluetooth.Connect` | `{ "adapter"?, "device": string }` | Connects all of the device's services. Returns the updated `Device`. |
| `Bluetooth.Disconnect` | `{ "adapter"?, "device": string }` | Disconnects the device; the bonding is kept. |
| `Bluetooth.ConnectProfile` | `{ "adapter"?, "device": string, "uuid": string }` | Connects only the given profile/UUID. |
| `Bluetooth.DisconnectProfile` | `{ "adapter"?, "device": string, "uuid": string }` | Disconnects only the given profile/UUID. |
| `Bluetooth.RemoveDevice` | `{ "adapter"?, "device": string }` | Removes the device and its bonding entirely. |
| `Bluetooth.DeviceSet` | `{ "adapter"?, "device": string, "alias"?, "trusted"?, "blocked"?, "wake_allowed"? }` | Sets the given fields on a device; at least one field is required. Returns the updated `Device`. |
| `Bluetooth.PairingPending` | `{}` | Pending pairing prompts (resync source after missed prompt events). Each entry has at least `{ "id", "kind", "device"? }` plus kind fields (see below). |
| `Bluetooth.PairingReply` | `{ "id": string, "accept"?: bool, "pincode"?: string, "passkey"?: uint }` | Answers one pending prompt; the field must match the prompt kind. |
| `Bluetooth.PairingCancel` | `{ "id": string }` | Fails one pending prompt without itself canceling `Device1.Pair`. An unknown/expired `id` fails as not-found. |

`Adapter` is `{ "id" (hciN), "path", "address", "address_type", "name",
"alias", "class", "powered", "power_state"?, "discoverable",
"discoverable_timeout", "pairable", "pairable_timeout", "connectable",
"discovering", "uuids", "manufacturer"?, "version"? }`.

`Device` is `{ "id" ("<adapter>/<MAC>"), "address", "adapter", "path",
"address_type", "name", "alias", "icon", "class", "appearance", "paired",
"bonded", "connected", "trusted", "blocked", "wake_allowed",
"legacy_pairing", "services_resolved", "connectable", "uuids", "rssi"?,
"tx_power"?, "battery_percentage"?, "battery_source" }`. Battery fields are
present only when the device exposes battery information.

Pairing prompts (`Bluetooth.PairingPending` entries and
`Event.BluetoothPairingPrompt` params `pairing` object) carry `{ "id",
"kind", "adapter"?, "device"?, "address"?, "uuid"?, "passkey"?, "entered"?,
"digits"? }` as applicable; `id` is stable for a prompt's lifetime, and
`passkey-display` repeats on the same `id` with an updated entered-digit
count. Kinds and replies:

| Kind | Meaning | `PairingReply` field |
|---|---|---|
| `pin-code-request` | Legacy pairing asks the user to type a PIN on this side. | `pincode` (1–16 alphanumeric) |
| `pin-code-display` | Show this PIN on the remote device. | none (display-only) |
| `passkey-request` | Passkey Entry: type the passkey shown remotely. | `passkey` (0–999999) |
| `passkey-display` | Typed-digit progress on the remote device (`entered`/`digits`). | none (display-only) |
| `confirm-passkey` | Numeric Comparison: the passkeys match. | `accept` |
| `authorize` | Incoming service authorization (consent). | `accept` |
| `authorize-service` | Authorize one service (`uuid` present). | `accept` |

A reply whose field does not match the kind (for example `accept` on a
`passkey-request`), a missing required field, or an unknown/expired `id`
(including prompts older than 3 minutes) fails with an invalid-argument or
not-found error and leaves the prompt pending until it expires or is
canceled. axctl registers its agent with the configured capability
(`DisplayOnly`, `DisplayYesNo`, `KeyboardOnly`, `NoInputNoOutput`, or
`KeyboardDisplay`; default `KeyboardDisplay`) and is not the system default
agent: device-initiated incoming pairing may go to another registered
default agent instead.

Notes:

- Errors distinguish unavailable (`bluetooth unavailable`: no BlueZ, no
  system bus, or no adapter), permission (D-Bus policy `AccessDenied`/
  `NotAuthorized`; never escalated with `sudo`), not-found (unknown
  adapter/device/prompt id), invalid-argument (validation, ambiguous
  adapter, wrong reply field), in-progress (discovery already started;
  BlueZ `org.bluez.Error.InProgress` text is preserved), unsupported
  (backend lacks the operation), and canceled (user rejection, prompt
  timeout, or cancel; BlueZ error names are preserved in the message text).
- Changes arrive as `Event.BluetoothAdapterChanged`,
  `Event.BluetoothDeviceChanged`, `Event.BluetoothPairingPrompt`,
  `Event.BluetoothPairingCanceled`, `Event.BluetoothAgentChanged`,
  `Event.BluetoothServiceChanged`, or the fallback `Event.BluetoothChanged`
  with `{ "type", "action"?, "adapter"?, "device"?, "pairing"?…, "reason"?,
  "backend"? }` params and no state snapshot. Subscribe first, then query
  `Bluetooth.Adapters`/`Bluetooth.Devices` to resync, and
  `Bluetooth.PairingPending` while pairing (see [Events](events.md)).
- GATT client/server read/write/notify, advertising, custom RFCOMM/L2CAP
  profiles, PAN/DUN, BlueZ audio endpoints, and experimental
  advertisement-based connection are out of scope and reported as
  unsupported, not faked.

## Media players

`Media.List` takes `{}` and returns an array of session-bus MPRIS player names
in lexical order. Names omit `org.mpris.MediaPlayer2.` and keep instance
suffixes. An empty session returns `[]`.

All other `Media.*` methods accept optional `"player": string` and
`"all": boolean`. A player selector matches the exact name and any instances
with that base name, with an exact match first. Without `all`, axctl returns
the first result from a matching player that supports the operation. Other
errors are reported immediately instead of retrying a control on a different
player.

| Method | Additional params | Result |
| --- | --- | --- |
| `Media.Info` | None | Read-only `PlayerInfo` for the selected instance, or per-player entries with `all: true`. |
| `Media.Metadata` | `{ "key"?: string }` | Metadata object with native MPRIS keys (`xesam:title`, `mpris:artUrl`, etc.), or the selected field's JSON value. Common aliases include `title`, `artist`, and `album`. `mpris:length` is in microseconds. |
| `Media.Status` | None | `"Playing"`, `"Paused"`, or `"Stopped"`. |
| `Media.Play`, `Media.Pause`, `Media.PlayPause`, `Media.Stop`, `Media.Next`, `Media.Previous` | None | `true` if the player accepted the command. |
| `Media.Position` | `{ "value"?: string }` | Position in seconds, or `true` when seeking. Use `"45"` for absolute or `"5-"`/`"5+"` for relative. |
| `Media.Volume` | `{ "value"?: string }` | Volume as a number (`1` is 100%), or `true` when set. Use a trailing `+` or `-` for a relative change. |
| `Media.Loop` | `{ "value"?: string }` | `"None"`, `"Track"`, or `"Playlist"`; supply one of these to set it and get `true`. |
| `Media.Shuffle` | `{ "value"?: string }` | Current boolean, or `true` when set to `On`, `Off`, or `Toggle`. |
| `Media.Open` | `{ "value": string }` | `true` if the player accepted the URI or absolute file path. |

Absolute seeks accept valid track object paths even when a player such as
Spotify reports them as plain strings in metadata.

With `all: true`, each matching player has its own entry, either
`{ "player": string, "result": ... }` or `{ "player": string, "error": string }`.
An unfiltered all-player operation returns `[]` when no players are running.
An explicit selector that matches no players returns a request error.

All-player queries run concurrently (up to eight at a time), with up to two
seconds per player within the five-second request deadline. Axctl sends one
response after the batch finishes, in selected player order, with errors for
timed-out players alongside successful results. All-player commands that
change playback or player properties still run in order, since multiple
names can refer to the same player.

`Media.Info` reads the player's current properties, not track metadata:

```ts
type PlayerInfo = {
  player: string;
  identity?: string;
  desktopEntry?: string;
  canControl?: boolean;
  canPlay?: boolean;
  canPause?: boolean;
  canGoNext?: boolean;
  canGoPrevious?: boolean;
  canSeek?: boolean;
};
```

`player` is the exact name returned by `Media.List`. `identity` is the display
name; `desktopEntry` is the advertised desktop entry name without the
`.desktop` suffix. Missing or unusable properties are omitted. A boolean
reported as `false` is included: the player explicitly says it does not
support that operation right now. With `{"all":true}`, each successful entry
has a `PlayerInfo` as its `result`; the outer `player` also identifies entries
that contain an `error`.

`System.Subscribe` streams live `Event.Media*` notifications without adding
players to `State.Dump`. Subscribe before querying `Media.Info` with
`{"all":true}` to initialize or reconnect. See
[Events](events.md#independent-service-events) for handling changes.

## Clipboard

The clipboard service is opt-in and independent of axctl's compositor IPC.
Bytes in clipboard RPC messages are base64-encoded. The empty string
represents a valid zero-byte payload. Copy, clear, and restore return `true`
on success.

| Method | Parameters | Result |
| --- | --- | --- |
| `Clipboard.Copy` | `{ "mimeType": string, "data": string }` | Advertise a single representation as the current selection. |
| `Clipboard.Paste` | `{ "mimeType"?: string, "id"?: string }` | `{ "mimeType": string, "data": string }`. With `id`, reads a history item without changing the selection. Without `mimeType`, prefers common text types and otherwise uses the first MIME type in lexical order. |
| `Clipboard.Types` | `{}` | Sorted array of available MIME types for the current selection. |
| `Clipboard.Clear` | `{}` | Clear only the current selection, not the history. |
| `Clipboard.History` | `{}` | Ordered array of `{ "id": string, "date": string, "formats": [{ "mimeType": string, "size": number, "checksum": string }] }`. New copies are inserted first; dates are UTC RFC 3339; sizes are bytes; checksums are SHA-256 hex over each representation's exact bytes. |
| `Clipboard.HistoryClear` | `{}` | `true` on success. Remove all history entries; keep the key and active selection. |
| `Clipboard.HistoryDelete` | `{ "id": string }` | `true` on success. Remove one entry without changing the active selection. |
| `Clipboard.HistoryMove` | `{ "id": string, "position": int }` | `true` on success. Move an entry to a 1-based position in the full list without changing its timestamp or data. |
| `Clipboard.Restore` | `{ "id": string }` | Set the current selection to all stored formats without adding a duplicate history entry. |
| `Clipboard.Status` | `{}` | `{ "available": bool, "mimeTypes": string[], "history": string, "error"?: string, "historyError"?: string, "historyDropped"?: number }`. `history` can be `disabled`, `ready`, `locked`, or `unavailable`. |

Copy acknowledgement is independent of history persistence. A slow or
unavailable keyring or storage write does not block ownership of the selection.
The optional `historyDropped` counts selections the daemon did not archive
because the history writer was busy or a write failed.

History mutations require access to the unlocked history. The manual order
survives restart and new copies; retention removes entries from the end.
If file cleanup fails after a deletion is recorded, the method reports an
error even though the removed entries no longer appear in the list.

## Screenshot

`Screenshot.Capture` captures a PNG through the `wlr-screencopy` service
(see [System services](services.md#screenshot)). It works without a
compositor bundle for monitor, region, and all-outputs modes; window mode
needs the bundle to resolve window geometry and fails honestly without one.

| Method | Parameters | Result |
| --- | --- | --- |
| `Screenshot.Capture` | `{ "mode"?: "monitor"\|"window"\|"region"\|"all", "monitor"?: string, "windowId"?: string, "region"?: { "x": int, "y": int, "width": int, "height": int }, "output"?: string, "overlayCursor"?: bool, "clipboard"?: bool }` | `{ "width": int, "height": int, "format": "png", "monitor": string, "outputs": string[], "path"?: string, "data"?: string, "windowId"?: string, "windowCapture"?: "surface"\|"crop", "clipboard"?: bool }`. |
| `Screenshot.RecordStart` | `{ "mode"?: "monitor"\|"window"\|"region"\|"all", "monitor"?: string, "windowId"?: string, "region"?: { "x": int, "y": int, "width": int, "height": int }, "output"?: string, "overlayCursor"?: bool, "fps"?: int, "encoder"?: "auto"\|"gpu"\|"cpu", "codec"?: "h264"\|"hevc"\|"av1"\|"vp9", "bitrate"?: string, "source"?: "native"\|"portal" }` | `{ "sessionId": string, "path": string, "width": int, "height": int, "fps": int, "format": string, "codec": string, "encoder": string, "bitrate": string, "source": string, "frameRate"?: number }` (`frameRate` only for portal when reported; `bitrate` is `""` when unset). |
| `Screenshot.RecordStop` | `{ "sessionId": string }` | `{ "sessionId": string, "path": string, "width": int, "height": int, "frames": int, "bytes": int, "format": string, "encoder": string, "bitrate": string }`. |
| `Screenshot.StreamStart` | `{ "mode"?: "monitor"\|"window"\|"region"\|"all", "monitor"?: string, "windowId"?: string, "region"?: { "x": int, "y": int, "width": int, "height": int }, "overlayCursor"?: bool, "intervalMs"?: int, "source"?: "native"\|"portal" }` | `{ "sessionId": string, "source": string, "width"?: int, "height"?: int, "frameRate"?: number }` (`width`/`height`/`frameRate` only for portal, when reported). |
| `Screenshot.StreamStop` | `{ "sessionId": string }` | `{ "sessionId": string }`. |

`mode` defaults to `"monitor"`. In monitor mode, `monitor` is `""` or
`"focused"` for the focused monitor (resolved through the compositor
monitor list; without a compositor this fails with `no supported compositor
is available`), or a monitor ID or name; with no compositor bundle a literal
selector is passed through to the capture service unchanged. In window
mode, `windowId` defaults to the active window; the capture is the window's
own surface when the compositor offers ext image capture
(`windowCapture: "surface"`), otherwise a crop of the window's logical
geometry including occluding windows (`windowCapture: "crop"`). The result
carries `windowId`, and `monitor` is the window's monitor. Region mode
requires a nested `region` object with positive `width`/`height`; the
region is intersected with the outputs. All-outputs mode stitches every
output (frames are captured sequentially, not atomically).

`output` is `"-"` to return the PNG base64-encoded in `data` without
writing a file, `""` (the default) to write to `$XDG_PICTURES_DIR` or
`~/Pictures` as `axctl-<YYYYMMDD-HHMMSS>.png` (with `-1`, `-2`, ... on
collision), or an explicit path (a leading `~/` is expanded; the directory
must exist; the write is atomic) — the chosen file is reported as `path`.
With `"clipboard": true`, the PNG is also copied as `image/png` and the
result carries `"clipboard": true`; a clipboard failure after a successful
capture is an error. When the compositor does not advertise
`zwlr_screencopy_manager_v1`, the call fails with `ErrNotSupported` instead
of a faked image.

The target fields (`mode`, `monitor`, `windowId`, `region`,
`overlayCursor`) mean the same for `Screenshot.RecordStart` and
`Screenshot.StreamStart` as for `Screenshot.Capture`.

`Screenshot.RecordStart` starts a persistent recording session and encodes
with an `ffmpeg` subprocess (required; its absence is reported as
`ffmpeg not found in PATH`). The output format is validated from the
`output` extension before any capture (`.mp4`, `.mov`, `.mkv`, `.webm`;
other extensions fail with an unsupported-format error, and an empty
`output` defaults to an `axctl-record-<YYYYMMDD-HHMMSS>.mp4` file under
`$XDG_VIDEOS_DIR` or `~/Videos`). `fps` defaults to 30 and must be between
1 and 120. `codec` defaults to `"h264"` (also `"hevc"`, `"av1"`, `"vp9"`):
`vp9` requires webm/mkv output and `hevc` is not supported in webm output,
while `h264` and `av1` work in every supported container. `bitrate` is an
optional string of digits with an optional `k`/`m`/`g` suffix (or a plain
bits/s integer); invalid values fail before any capture. Without
`bitrate`, NVENC encodes in quality mode (VBR, CQ 23) and VAAPI defaults
to about 0.1 bit per pixel; an explicit `bitrate` overrides those defaults
for every encoder. `encoder`
defaults to `"auto"` (also `"gpu"`, `"cpu"`): after capturing the target
once to validate it and learn its dimensions, the daemon probes
`ffmpeg -hide_banner -encoders` and selects an encoder ffmpeg actually
offers — `auto` prefers GPU (NVENC/VAAPI), otherwise CPU; `gpu` fails
honestly when no GPU encoder is available; `cpu` uses the first available
CPU encoder. Continuous frames are then piped as raw RGBA to ffmpeg and
resampled with its `fps` filter (VAAPI uses `-vaapi_device` with the first
`/dev/dri/renderD*` node and an `fps=<n>,format=nv12,hwupload` filter). The
result carries the `sessionId`, the final `path`, the validated
`width`/`height`, the effective `fps`, the `format` (extension without
dot), the `codec`, the selected `encoder` name, and the normalized
`bitrate` (`""` when unset).

`Screenshot.RecordStop` stops the recording session, finalizes the file
with ffmpeg, and returns its `path`, dimensions, `frames` written, `bytes`
on disk, `format`, `encoder`, `bitrate`, and `source`. If finalization failed (for example a
frame-size
mismatch stopped the session, or ffmpeg reported an error), the call
returns that error after cleanup instead of a result. An unknown session
ID — including an ID belonging to a stream — fails with a not-found error.

`Screenshot.StreamStart` starts a persistent streaming session.
`intervalMs` defaults to 100 and must be between 0 and 5000; frames are
delivered at most once per interval in addition to the compositor's
damage-driven delivery. The result carries the `sessionId` and `source`
(plus `width`/`height` for portal sessions).
`Screenshot.StreamStop` stops the session and echoes its `sessionId`; an
unknown session ID — including an ID belonging to a recording — fails with
a not-found error.

`source` defaults to `"native"` (direct Wayland capture as above). With
`"portal"` (RecordStart/StreamStart, monitor and window modes only), frames
come from an xdg-desktop-portal ScreenCast session via PipeWire, consumed
through a `gst-launch-1.0 pipewiresrc` subprocess (`gst-launch-1.0` absence
fails honestly). A portal selection dialog may appear on first use; a
restore token is stored under `$XDG_DATA_HOME/axctl/` and reused when the
backend supports it, after which no dialog appears. In window mode the
dialog selection is authoritative — the requested `windowId` is not
preselected. Portal dimensions come from the stream size reported at
start; a later size change ends the session with an error.

Stream frames arrive as `Event.ScreenshotFrame` standalone notifications
(no state snapshot) with params `{ "sessionId": string, "windowId": string,
"monitor": string, "width": int, "height": int, "format": "jpeg",
"source": string, "time": int, "data": string }`, where `width`/`height`
are the thumbnail dimensions (the frame downscaled to fit 480px on its
longest side), `time` is the frame time in Unix milliseconds, and `data` is
the base64-encoded JPEG thumbnail. `windowId` is set in window mode and
`monitor` carries the resolved monitor (the window's monitor in window
mode); both are empty strings when not applicable. A fatal session error
(including a known-hidden window that cannot be captured) ends the stream
with an `Event.ScreenshotStreamEnded` standalone notification carrying
`{ "sessionId": string, "error": string }` and removes the session, so a
later `Screenshot.StreamStop` for it reports not found. Subscribe first,
then start the stream (see [Events](events.md)).

## Applications, icons, and service status

| Method | Parameters | Result/semantics |
|---|---|---|
| `Application.List` | `{}` | `Entry[]` of visible `.desktop` catalog entries. |
| `Application.Top` | `{ "limit"?: int }` | `SearchResult[]` ranked by usage; an omitted or non-positive limit returns all entries. |
| `Application.Get` | `{ "id": string }` | `Entry` by desktop ID. |
| `Application.Resolve` | `{ "identity": string }` | `Entry` found by ID, `StartupWMClass`, name, or executable. |
| `Application.Search` | `{ "query": string, "limit"?: int }` | `SearchResult[]` ranked by relevance and usage; an omitted or non-positive limit defaults to 10. |
| `Application.Launch` | `{ "id": string, "actionId"?: string, "uris"?: string[] }` | Launch a desktop entry or action. Directly launched processes run in a separate process session and can outlive axctl. |
| `Application.RecordUsage` | `{ "id": string }` | Increment the persistent usage record. |
| `Application.Revision` | `{}` | `{ "revision": uint }`; increases when catalog changes are detected. |
| `Icon.Resolve` | `{ "name": string, "size"?: int, "scale"?: int }` | `{ "path": string }`; empty if not found. |
| `Icon.ResolveMany` | `{ "names": string[], "size"?: int, "scale"?: int }` | Map of icon names to paths (missing icons map to an empty string). |
| `Icon.Theme` | `{}` | `{ "name": string }`, the theme detected when the resolver was created. |
| `Service.Status` | `{}` | `{ "apiVersion": 1, "compositor": string, "applications": bool, "icons": bool, "media": bool, "notifications": bool, "tray": bool, "network": bool, "audio": bool, "bluetooth": bool, "screenshot": bool }`; `applications`/`icons`/`media` report initialization, while `notifications`/`tray` are true only when available and `network`/`audio`/`bluetooth` are true when the service exists and is not disabled (`AXCTL_NETWORK=0`/`[network] enabled = false`, `AXCTL_AUDIO=0`/`[audio] enabled = false`, `AXCTL_BLUETOOTH=0`/`[bluetooth] enabled = false` respectively). A true `bluetooth` flag does not by itself mean BlueZ is reachable; check `Bluetooth.Status` for availability. |

`Entry` has this JSON shape; optional fields are omitted when empty, and false
boolean fields are omitted:

```ts
type Entry = {
  id: string
  path: string
  name: string
  genericName?: string
  comment?: string
  icon?: string
  exec?: string
  command?: string[]
  categories?: string[]
  keywords?: string[]
  mimeTypes?: string[]
  actions?: ApplicationAction[]
  workingDirectory?: string
  startupWMClass?: string
  tryExec?: string
  dbusActivatable?: boolean
  noDisplay?: boolean
  hidden?: boolean
  terminal?: boolean
  onlyShowIn?: string[]
  notShowIn?: string[]
}

type ApplicationAction = { id: string; name: string; exec: string }
type SearchResult = Entry & { score: number; usageScore: number; totalScore: number }
```

`path` is the desktop-file path.

`categories` is an array parsed from the `.desktop` `Categories` value, whose
entries are separated by semicolons; empty entries are discarded. It is omitted
when there are no categories. `SearchResult` is a flattened `Entry` with three
additional integer fields: `score` (text relevance), `usageScore` (the decaying
usage component), and `totalScore` (the sum used for ranking). `Top` sets
`score` to `0` and `totalScore` equal to `usageScore`.

## Notifications

These methods use the `org.freedesktop.Notifications` D-Bus service hosted by
the daemon. It may be disabled, unavailable, or in conflict with another
notification daemon.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Notification.List` / `Notification.History` | `{}` | `Notification[]` containing persistent history, up to 1000 entries. |
| `Notification.Active` | `{}` | `Notification[]` of active notifications sorted by time. |
| `Notification.Status` | `{}` | `{ "status": string }`; values are `available`, `disabled`, `conflict: <reason>`, `unavailable: <reason>`, or `stopped` before service startup. If the service is absent, the result is `unavailable`. |
| `Notification.Send` | `NotificationSendParams` | `{ "id": uint }`. |
| `Notification.Close` | `{ "id": uint }` | Close as requested by the user; retain history. |
| `Notification.Dismiss` | `{ "id": uint }` | Remove from active notifications; retain history. |
| `Notification.Delete` | `{ "id": uint }` | Close and remove from history. |
| `Notification.Action` | `{ "id": uint, "actionId": string }` | Emit the D-Bus action; a non-resident notification is closed afterward. |
| `Notification.Pause` / `Notification.Resume` | `{ "id": uint }` | Pause/resume its timeout. |
| `Notification.ClearHistory` | `{}` | Clear the history. |
| `Notification.Clear` | `{}` | Close active notifications and clear the history. |
| `Notification.SetDND` | `{ "enabled": bool }` | Persist the Do Not Disturb setting. |
| `Notification.DND` | `{}` | `{ "enabled": bool }`. |

`Notification.Send` accepts:

```ts
type NotificationSendParams = {
  appName?: string
  appIcon?: string
  summary?: string
  body?: string
  image?: string
  urgency?: string
  expireTimeout?: number
  historyPriority?: number
  replaceKey?: string
  ownerToken?: string
  popup?: boolean
  actions?: { identifier: string; text: string }[]
}
```

For `Notification.Send`, urgency accepts `low`/`0`, `normal` (the default), and
`critical`/`2`; other strings are normalized to `normal`. `popup` defaults to
true. A timeout of `0` disables expiration for this IPC method; a negative
value is normalized to 5000 ms. Do not confuse this with the special timeout
value of the standard D-Bus `Notify` method, which has its own defaults.
`historyPriority` and `ownerToken` are stored as metadata but do not currently
affect history ordering, eviction, or ownership behavior.

Notification list entries have this JSON shape. Optional fields are omitted
when empty, or false/zero for booleans/numbers:

```ts
type Notification = {
  id: number
  appName: string
  appIcon?: string
  summary: string
  body: string
  image?: string
  actions?: NotificationAction[]
  urgency: number
  category?: string
  desktopEntry?: string
  replaceKey?: string
  ownerToken?: string
  historyPriority?: number
  time: number
  timeout: number
  resident?: boolean
  transient?: boolean
  popup: boolean
}

type NotificationAction = { identifier: string; text: string }
```

`time` is a Unix timestamp in milliseconds; `timeout` is a duration in
milliseconds. The `urgency` field is a byte; standard values are `0` (low), `1`
(normal), and `2` (critical). `Notification.Send` normalizes urgency to one of
those three values.

## StatusNotifier tray

Item IDs come from `Tray.List`; they are opaque identifiers combining the
service and D-Bus object path.

| Method | Parameters | Result/semantics |
|---|---|---|
| `Tray.List` | `{}` | `TrayItem[]` of registered StatusNotifier items. |
| `Tray.Rescan` | `{}` | `{ "registered": number }`; scans live session-bus objects and tracks StatusNotifierItems not already known. |
| `Tray.Status` | `{}` | `{ "status": string }`; values include `available`, `disabled`, `conflict: <reason>`, `unavailable: <reason>`, and `stopped` before service startup. If the service is absent, the result is `unavailable`. |
| `Tray.Activate` / `Tray.SecondaryActivate` / `Tray.ContextMenu` | `{ "id": string, "x"?: int, "y"?: int }` | Invoke the item's native method. |
| `Tray.Scroll` | `{ "id": string, "delta": int, "orientation"?: string }` | `orientation` is `horizontal` or, by default, `vertical`. |
| `Tray.Menu` | `{ "id": string }` | `{ "revision": uint, "items": MenuItem[] }`. |
| `Tray.MenuEvent` | `{ "id": string, "menuId": int, "event"?: string }` | Send a menu event; defaults to `clicked`. |

```ts
type TrayItem = {
  id: string
  service: string
  objectPath: string
  category: string
  title: string
  status: string
  iconName?: string
  iconPath?: string
  overlayIcon?: string
  toolTipTitle?: string
  toolTip?: string
  menu?: string
  itemIsMenu: boolean
}

type MenuItem = {
  id: number
  label?: string
  enabled: boolean
  visible: boolean
  iconName?: string
  iconData?: string
  type?: string
  toggleType?: string
  toggleState?: number
  children?: MenuItem[]
}
```

Optional tray fields are omitted when empty (or when `toggleState` is zero).
`iconPath` can point to the item's own file resolved through `IconThemePath`,
an absolute icon supplied by the item, or a cached PNG from a pixmap.
`iconName` remains available when reported. The same fields are used in
`Event.TrayChanged`. Invisible menu items are omitted. When available,
`iconData` is returned as a data URI.

## Event subscription

Send `System.Subscribe` and keep the connection open:

```json
{"id":1,"method":"System.Subscribe","params":{}}
```

The normal response (`result: "subscribed"`) is followed by a `State.Dump`
notification. Subsequent messages contain `jsonrpc: "2.0"`, `method`, and
`params`. Events on the regular state-bearing path (compositor, idle-monitor,
and brightness events) also include `state`; standalone application,
notification, and tray events do not. See [Events and state](events.md) for the
event catalog and lifecycle.
