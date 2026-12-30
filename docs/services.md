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
bus. Set `AXCTL_NOTIFICATIONS=0` to disable only that D-Bus server; the IPC
`Notification.*` methods and the in-daemon notification store keep working.
If another process already owns
the D-Bus name, the service enters a conflict state and does not replace the
existing owner. Query `Notification.Status` to distinguish `available`,
`disabled`, `conflict: ...`, and `unavailable: ...`; it reports `stopped` before
the service starts.

Notifications are kept in two overlapping collections:

- **Active**: notifications whose sender session is still open; entries can be
  paused and can have `popup=false` (the sender asked for no popup, or the
  content was replaced). They have an expiration timer when `timeout > 0`, unless
  paused. `Notification.Active` returns them sorted by time. At most 1000
  notifications may be active at once; creating a new one beyond that (other
  than replacing an active one) fails with `too many active notifications`.
- **History**: persistent, limited to 1000 entries in insertion order.
  `Notification.List`/`Notification.History` return this collection, which
  also contains the still-active entries (with their current `popup` value)
  until they are deleted, cleared, or evicted by the cap. On restart, history
  is loaded with `popup=false`, but the active list, timers, and paused state
  are not reconstructed. Transient notifications are
  active normally but are never added to history (see below).

Persistent data:

- History: `$XDG_STATE_HOME/axctl/notifications.json` or
  `~/.local/state/axctl/notifications.json`. With a desktop keyring available,
  the JSON payload is sealed with AES-256-GCM (format `AXN1` version 1) under
  a dedicated Secret Service key (`notification-history-key-v1`); a legacy
  plain-text JSON file is still loaded and is replaced by the encrypted
  format on the first successful save. The directory is kept `0700` and the
  file `0600`: permission bits found looser than that at load are repaired
  with a warning, while a symlinked file, a non-regular file, or a file owned
  by another user is quarantined instead of read. Writes are atomic
  (temporary file, fsync, rename, directory fsync) and, in encrypted mode,
  happen before a mutating operation reports success: an I/O failure returns
  an error, leaves the in-memory state unchanged, and emits no event. A
  payload larger than 64 MiB is rejected the same way, so saving can never
  produce a file the loader would refuse. If the keyring is unavailable or
  locked, persistence degrades to memory-only — history is never written in
  plain text as a fallback — mutations still apply and emit events,
  `Notification.Status` reports `persistence: "degraded"` with a detail
  string, and saving resumes (with a brief retry backoff) once the key
  becomes available. An encrypted file that cannot be unlocked at startup is
  left byte-for-byte untouched (unlock the keyring and restart the daemon to
  load it; garbage collection and image migration stay suspended meanwhile);
  one that fails authentication (tampered, or produced under a different key)
  is quarantined like corruption. Unreadable or unparseable state is
  quarantined to `notifications.json.corrupt` (or `.corrupt-1`, `.corrupt-2`,
  ...), a warning is logged, and the service starts with an empty history
  instead of becoming unavailable. The JSON payload carries a `version`
  field (2 today; legacy files without it load as version 0, and version 1
  files — which may still carry a `dnd` key from when the daemon owned that
  setting — load with the key ignored). The daemon
  holds an exclusive `flock` on `notifications.json.lock` next to the state
  file for its lifetime: a second daemon pointed at the same state stays
  usable in memory but never writes (`persistence: "degraded"`, detail
  `another axctl daemon owns the notification history`) until the first one
  exits and it is restarted. Encryption protects the file at rest
  (copies, backups, other local users); it does not hide history from
  processes running as the same user, which can read it through IPC or the
  unlocked keyring.
- Notification images are cached by the daemon under
  `$XDG_CACHE_HOME/axctl/notifications/images` or `~/.cache/...`, written
  atomically (exclusive temporary file, fsync, rename; `0700` directory,
  `0600` files, with loose modes repaired at startup). When the history key
  is available, cache files are sealed with AES-256-GCM (format `AXI1`
  version 1) under a filename derived from HMAC-SHA256 of the contents;
  legacy plain-text cache files are migrated to the encrypted form at
  startup when the key is available. Clients never see the sealed bytes:
  `List`/`Active` and events resolve a cached image to a decrypted copy
  materialized under `$XDG_RUNTIME_DIR/axctl-notifications/images` (a
  per-session tmpfs directory; copies are deleted when the daemon starts
  and when their last reference goes away), or, for legacy plain-text files,
  to the cache path itself. Raster data from D-Bus `image-data` hints is
  re-encoded as PNG; an existing absolute `image-path` hint, and an IPC
  `Notification.Send` `image` or `appIcon` given as an absolute path to an
  existing image file (PNG, JPEG, GIF, WebP, BMP, ICO, AVIF, TIFF, or SVG,
  at most 32 MiB), is copied byte for byte. The persisted history stores
  only the cache filename, so images survive losing the original file and
  restarting the daemon. Legacy entries that stored absolute cached paths
  are migrated to filenames at startup, and legacy external paths are
  copied into the cache when the file still exists. A missing, non-image,
  or oversized `image-path` hint simply yields no image (the notification
  still succeeds); other `image`/`appIcon` strings (icon names, relative
  paths) are kept raw. When the keyring key is unavailable, no new cache
  copy is written in plain text: an `image-data` hint yields no image and
  an external path is kept as-is. Garbage collection never deletes a cache
  file still referenced by an active or history entry — identical images
  shared by several notifications are kept while any of them references the
  file. Unreferenced files (for example after `Delete`/`Clear`/
  `ClearHistory`) are deleted after a 60-second grace period, and the oldest
  are deleted sooner once more than 512 unreferenced files accumulate.

The D-Bus `expire_timeout` follows the notification spec: `-1` (and any other
negative value) selects the server default and `0` never expires. The default
expiration is 5000 ms; critical notifications do not expire by default. An
explicit positive timeout is the expiration duration and also applies to
critical notifications. Expiry closes the notification with reason 1. Clients
that render popups may pause the timer while a notification is being read or
acted on; pausing is in-memory only and does not survive a restart. Pausing an
active notification without a timer, or resuming one that is not paused, is a
successful no-op. If persisting an expiry close fails, the timer is requeued
and retried every second until the save succeeds, instead of losing the
expiry.

Notification close reasons follow the spec: `1` expired, `2` dismissed by the
user (IPC `Dismiss`/`Close`, the close phase of `Delete`, and the automatic
close after an action on a non-resident notification), and `3` requested
through D-Bus `CloseNotification`. Reason `4` is never emitted. IPC operations
on an unknown or non-active ID return a `notification not found: <id>` error
instead of succeeding silently; D-Bus `CloseNotification` for an unknown ID is
tolerated silently, as the spec defines no error for it. Likewise, a D-Bus
`Notify` with an invalid `image-data`/`icon-data` hint fails instead of
dropping the image silently (with the keyring locked, a well-formed
`image-data` hint instead yields a notification without an image, since no
plain-text cache copy is written). Action lists are validated: an empty or
duplicated action identifier is rejected (`empty action identifier` /
`duplicate action "<id>"`), and a D-Bus `actions` array that is not
identifier/text pairs is rejected with `InvalidArgs` instead of dropping
the trailing string. An action with identifier `default` is treated like
any other; the daemon does not synthesize one.

The daemon has no do-not-disturb mode: whether a notification is shown as a
popup is entirely the consumer's presentation decision. The daemon records
every notification (with the `popup` flag exactly as the sender gave it) and
leaves silencing to clients. A matching `replaceKey` replaces
the active notification with the same ID and updates its history entry in
place; D-Bus `replaces_id` behaves the same way and allocates a new ID when the
given ID is not active. Neither replacement emits a closed event for the old
content. A notification with the `transient` hint (D-Bus) or `transient: true`
(IPC `Send`) is active, expires, and emits events normally, but is never added
to history or persisted; replacing a stored notification with a transient one
removes its history entry, and replacing it back re-adds it. Actions emitted by
axctl produce `Event.NotificationActionInvoked`; non-resident notifications are
then closed with reason 2, while resident notifications stay active and can be
actioned again. `Delete` first closes the notification if it is active
(`closed` event, reason 2) and then removes its history entry (`deleted`
event); `Dismiss`/`Close` only remove it from the active list; `ClearHistory`
empties the history without touching active notifications; `Clear` closes every
active notification and clears the history.

The service advertises the D-Bus capabilities `actions`, `body`, `body-markup`,
`icon-static`, and `persistence`. `body-markup` content is stored and forwarded
raw, without parsing or sanitization, so clients must treat it accordingly.
`persistence` covers only the history described above. The
`x`, `y`, `sound-file`, `sound-name`, and `suppress-sound` hints are ignored,
and the daemon never fetches URLs. It may share the standard name with
another daemon, so check its status before relying on it.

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

## Screenshot

The screenshot service captures outputs over Wayland with
`zwlr_screencopy_manager_v1` (version 2 or older) and transfers frames
through `wl_shm`; the result is encoded as PNG only. It opens its own
Wayland connection for the capture, so monitor, region, and all-outputs
captures work even when axctl detected no compositor; window mode
additionally needs the compositor bundle to resolve the window geometry,
and tries a real surface capture first (see below).

Semantics to know:

- Per-output frames are captured **sequentially**, not as an atomic
  multi-output snapshot: a frame from one output can be newer than a frame
  from another. The same applies across the outputs a region spans.
- `window` mode first tries a **real surface capture** (direct Wayland: no
  portal, no PipeWire, no selection dialog): via
  `hyprland_toplevel_export_manager_v1` where advertised (Hyprland; matched
  by app_id+title, delivers frames even for windows on hidden workspaces),
  else via `ext-image-copy-capture-v1` +
  `ext_foreign_toplevel_image_capture_source_manager_v1` (matched by
  identifier, else app_id+title; damage-driven implementations, including
  niri's, only deliver frames for visible windows — and on Hyprland 0.57.2
  the ext session currently never emits constraints, so the export path is
  the one that serves Hyprland). An ambiguous match falls back. If no
  surface backend delivers a frame, capture falls back to an
  **output-region crop** of the window's logical geometry (including
  occluding windows) — except when the window is known not to be on the
  active workspace (or is hidden), where it fails with an error instead of
  returning a crop of whatever is currently on screen at those coordinates.
  The result's `windowCapture` field reports `surface` or `crop`.
- Rotated and flipped outputs are remapped to their logical orientation on
  a best-effort basis before cropping and stitching.
- When the compositor does not advertise
  `zwlr_screencopy_manager_v1` (or `wl_shm`), capture fails honestly with
  `ipc.ErrNotSupported` (`feature not supported on this compositor: ...`)
  instead of a faked image.
- The cursor is excluded unless `overlayCursor` (CLI: `--cursor`) is set.

By default the PNG is written to `$XDG_PICTURES_DIR`, or `~/Pictures` when
that is unset, as `axctl-<YYYYMMDD-HHMMSS>.png` (with `-1`, `-2`, ... added
when the name is taken; the directory is created if needed). An explicit
output path must be in an existing directory and is written atomically; a
leading `~/` is expanded. `--output -` returns the PNG base64-encoded over
IPC instead of writing a file, and `--clipboard` additionally copies it as
`image/png`. See the [CLI reference](cli.md#screenshot) and
[Screenshot IPC](ipc-api.md#screenshot).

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
as with media players. Not yet supported: ConnMan, direct ModemManager
control, managing OpenVPN/strongSwan daemons directly, and a built-in secret
agent for new secured networks (NetworkManager new-network passwords passed
in the request are supported). Bluetooth radio and device control is not part
of the network service: it is provided by the separate
[Bluetooth](#bluetooth) service below, which is the single writer for BlueZ;
the network service still does not drive BlueZ or ModemManager directly.

## Audio

`Audio.*` controls the session sound server through its native PulseAudio
protocol, spoken directly by axctl (pure Rust, no subprocesses, no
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

## Bluetooth

`Bluetooth.*` controls Bluetooth adapters and devices through BlueZ over the
**system D-Bus**. BlueZ is the sole backend: axctl speaks the `org.bluez`
interfaces (`Adapter1`, `Device1`, `Agent1`, and, implicitly through
`Device1.Connect`, registered profiles) directly and never shells out to
`bluetoothctl`, `systemctl`, or `sudo`. The service works without a
compositor and with no compositor detected.

### Requirements and availability

- BlueZ (`bluetoothd`) must be installed and running on the system bus. The
  kernel driver and firmware for the adapter are a distro requirement, as is
  a running `bluetooth.service` (the unit name varies by distribution).
- Detection is passive: axctl asks whether `org.bluez` has an owner with
  `FlagNoAutoStart` and never auto-starts `bluetooth.service`. If BlueZ is
  absent, or no system bus is reachable, the daemon prints a single startup
  warning, `Bluetooth.Status` reports `state: "unavailable"` with a detail
  string, and Bluetooth operations fail with a `bluetooth unavailable` error.
  The daemon and every other service are unaffected.
- If a machine genuinely has no BlueZ, that warning plus the unavailable
  state is the expected outcome; axctl does not fake Bluetooth control and
  does not fall back to another Bluetooth stack.
- Disable the service with `AXCTL_BLUETOOTH=0` or `[bluetooth] enabled =
  false`; the state is then `"disabled"`. There is no backend-selection key:
  BlueZ is the only backend. See [Configuration](configuration.md#bluetooth).
- Permissions follow BlueZ's system D-Bus policy. On a stock install, local
  unprivileged users may power adapters and pair devices; hardened
  distributions may deny those calls, which surface as a permission error.
  axctl never escalates to `sudo`/`pkexec`.

### Adapters and multi-adapter addressing

Several adapters can be present at once (for example `hci0` and `hci1`), and
each one is addressed explicitly:

- `Bluetooth.Adapters` lists every adapter. An adapter has `id` (`hciN`),
  `path`, `address`, `address_type`, `name`, `alias`, `class`, `powered`,
  optional `power_state`, `discoverable`, `discoverable_timeout`, `pairable`,
  `pairable_timeout`, `connectable`, `discovering`, `uuids`, and optional
  `manufacturer`/`version`.
- The `adapter` parameter accepts an `id` such as `hci1`, an object path
  such as `/org/bluez/hci1`, or the adapter's MAC address. When omitted, the
  sole adapter is used. When more than one adapter exists and none is named,
  the call fails with an error listing the adapter ids: axctl never guesses
  an adapter. `Bluetooth.Devices` is the exception in the CLI
  (`axctl bluetooth devices` without `--adapter` merges all adapters); the
  RPC still requires a resolvable adapter.
- A device parameter accepts a bare MAC, a `<adapter>/<MAC>` id, or a
  `/org/bluez/...` object path. The same MAC can exist on two adapters, so
  pair/connect/remove with an explicit `adapter` (or the combined id) when
  they collide. A device `id` is `"<adapter>/<MAC>"`, e.g.
  `hci0/AA:BB:CC:DD:EE:FF`.

### Discovery and scanning

- `Bluetooth.DiscoveryStart` starts discovery on one adapter. axctl tracks
  which adapters it started discovery on: starting again on the same adapter
  returns an in-progress error (BlueZ error names such as
  `org.bluez.Error.InProgress` are preserved in the error text), and
  `Bluetooth.DiscoveryStop` stops only axctl-started discovery. Stopping an
  adapter axctl did not start fails with an invalid-argument error.
- Optionally, `DiscoveryStart` (and `Bluetooth.Scan`) accept a `filter`:
  `transport` (`bredr`, `le`, or `auto`), `uuids`, `rssi`, `pathloss`,
  `duplicate_data`, `discoverable`, and `pattern`.
- `Bluetooth.Scan` is start, wait, stop, list in one call. `duration_ms`
  defaults to 10000 and is clamped to at most 60000; it returns the devices
  found during the scan.
- `Bluetooth.DiscoveryFilters` reports the `DiscoveryStart` filter shape
  supported by the adapter/backend.

### Devices

`Bluetooth.Devices` (per adapter) and `Bluetooth.DeviceGet` return devices
with: `id`, `address`, `adapter`, `path`, `address_type`, `name`, `alias`,
`icon`, `class`, `appearance`, `paired`, `bonded`, `connected`, `trusted`,
`blocked`, `wake_allowed`, `legacy_pairing`, `services_resolved`,
`connectable`, `uuids`, optional `rssi`, `tx_power`, and battery fields
`battery_percentage`/`battery_source` when the device exposes battery
information (for example through the Battery Service).

- `Bluetooth.Connect`/`Disconnect` connect or disconnect all of a device's
  services. `Bluetooth.ConnectProfile`/`DisconnectProfile` take an
  additional `uuid` and connect or disconnect only that profile.
- `Bluetooth.RemoveDevice` removes the device and its bonding entirely.
  Prefer it over disconnect when the device should forget the pairing;
  disconnect only drops the current connection and keeps the bond.
- `Bluetooth.DeviceSet` sets any of `alias`, `trusted`, `blocked`, and
  `wake_allowed` (at least one field is required). Trusting a device lets
  BlueZ accept connections from it without a fresh pairing prompt;
  blocking prevents it from connecting.
- `Bluetooth.AdapterSet` sets any of `alias`, `powered`, `discoverable`,
  `discoverable_timeout`, `pairable`, `pairable_timeout`, and `connectable`
  on an adapter (pointer fields; at least one is required).

### Pairing and the agent

Pairing is interactive by design. axctl registers an `org.bluez.Agent1`
agent on its own system-bus connection, whose capability is the
`agent_capability` config value:

| Capability | Can display | Can enter |
|---|---|---|
| `DisplayOnly` | PIN/passkey | — |
| `DisplayYesNo` | PIN/passkey | — (yes/no confirmation) |
| `KeyboardOnly` | — | PIN/passkey |
| `NoInputNoOutput` | — | — |
| `KeyboardDisplay` | PIN/passkey | PIN/passkey |

`KeyboardDisplay` (the default) supports every pairing method below.
`Bluetooth.Capabilities` reports `agent_capability`, `pairing_agent`, and
whether the agent is currently registered.

`Bluetooth.Pair` is **blocking** on the calling connection: it runs until
pairing succeeds, times out (3 minutes, see below), or fails. While it runs,
the agent receives prompts from BlueZ and each prompt that needs input is
published as a standalone `Event.BluetoothPairingPrompt` (see
[Events](events.md#independent-service-events)); prompts are not replayed,
so a consumer that may have missed one re-queries
`Bluetooth.PairingPending`.

Which agent method BlueZ invokes depends on the pairing method the two
devices negotiate:

| Pairing method | Agent callback(s) | Reply |
|---|---|---|
| Just Works | `Authorize` (or automatic authorization) | No numeric input; `accept` if asked |
| Numeric Comparison | `RequestConfirmation` (`confirm-passkey`) | `accept: true/false` |
| Passkey Entry | `DisplayPasskey` (`passkey-display`, entered-digit count updated in place) then `RequestPasskey` (`passkey-request`) | `passkey` 0–999999 on the request |
| Legacy PIN (pre-2.1 devices) | `RequestPinCode` (`pin-code-request`) / `DisplayPinCode` (`pin-code-display`) | `pincode` 1–16 alphanumeric characters on the request |

Other prompt kinds are `authorize` and `authorize-service` (the latter
carries a `uuid`); both are answered with `accept`.

Replying: `Bluetooth.PairingReply` takes `{ "id", "accept"?, "pincode"?,
"passkey"? }` and `Bluetooth.PairingCancel` takes `{ "id" }`. The reply
field must match the prompt kind in the table above: answering a
`passkey-request` with `accept`, or a `confirm-passkey` with a `passkey`,
fails with an invalid-argument error, as does an unknown or expired prompt
`id`. Display-only kinds (`pin-code-display`, `passkey-display`) take no
reply; `passkey-display` prompts repeat on the same `id` as the user types
on the remote device, updating the entered count.

Programmatic flow:

1. Subscribe first (`System.Subscribe` on a dedicated connection), then
   query `Bluetooth.Adapters` and `Bluetooth.Devices` for current state.
2. On a **separate** connection call `Bluetooth.Pair`. The call blocks; do
   not send `PairingReply` on the same connection.
3. Wait for `Event.BluetoothPairingPrompt` events. For each prompt that
   needs input, collect the answer from the user and send
   `PairingReply` with the prompt's `id`. If the event was missed, call
   `Bluetooth.PairingPending` to list pending prompts and their kinds.
4. The `Pair` call returns when pairing completes or fails. Re-query
   `Bluetooth.Devices`/`Bluetooth.DeviceGet` for the trusted/paired state;
   `Event.BluetoothPairingCanceled` and `Event.BluetoothDeviceChanged`
   report failures and completions asynchronously.

Prompts expire after 3 minutes; an unanswered prompt fails the pairing with
a timeout/canceled outcome. Two distinct cancellations exist:

- `Bluetooth.PairingCancel { "id" }` fails one pending prompt without
  canceling the underlying `Device1.Pair` call by itself (BlueZ then
  abandons that pairing step).
- `Bluetooth.CancelPairing { "device" }` calls `Device1.CancelPairing` and
  aborts the whole pairing attempt for the device.

The `axctl bluetooth pair <ADDR>` CLI implements this flow itself: it
subscribes, starts pairing, polls `Bluetooth.PairingPending`, and prompts
on stdin for a PIN, passkey, or yes/no confirmation, replying
automatically. Use it when there is no other UI present.

axctl does not register itself as the BlueZ *default* agent. Prompts for
pairings initiated through axctl arrive at axctl's agent; device-initiated
incoming pairing requests may instead go to the system default agent (a
desktop agent or `bluetoothctl agent` in another terminal) when one is
registered. When no agent answers, BlueZ times the request out and the
pairing fails with the BlueZ error preserved in the message text.

### Power, discoverable, and pairable

`Bluetooth.AdapterSet` (and the one-flag CLI shortcuts `power`,
`discoverable`, and `pairable`) control an adapter's state:

- `powered`: turns the radio on or off.
- `discoverable` with `discoverable_timeout`: whether the adapter appears
  in other devices' scans, and for how long (seconds; 0 means no timeout
  in BlueZ semantics — check the adapter snapshot for the effective value).
- `pairable` with `pairable_timeout`: whether the adapter accepts pairing
  requests, and for how long.
- `connectable`: whether the adapter accepts incoming connections.

`powered` is not persistent across a `bluetoothd` restart or an adapter
unplug: the adapter comes back unpowered unless something powers it again.
rfkill can also block the radio (`power_state` reports `off-blocked` when
the kernel blocks it); `pkg/network`'s rfkill radio view and the BlueZ
`Powered` property describe the same hardware from two sides, and the
Bluetooth service does not write rfkill — power the radio through
`Bluetooth.AdapterSet` or the adapter stays blocked at the kernel level.

### Events, errors, and limitations

Bluetooth changes are emitted as independent-service events
(`Event.BluetoothAdapterChanged`, `Event.BluetoothDeviceChanged`,
`Event.BluetoothPairingPrompt`, `Event.BluetoothPairingCanceled`,
`Event.BluetoothAgentChanged`, `Event.BluetoothServiceChanged`, and the
fallback `Event.BluetoothChanged`). They carry standalone params
(`{ "type", "action"?, "adapter"?, "device"?, "pairing"?…, "reason"?,
"backend"? }`), are not part of `State.Dump`, and are not replayed:
subscribe first, then query `Bluetooth.Adapters`/`Bluetooth.Devices` (and
`Bluetooth.PairingPending` during pairing) to resync.

Errors distinguish: unavailable (no BlueZ or no system bus, or no adapter
at all), permission (D-Bus policy denied, e.g. `AccessDenied`/
`NotAuthorized` — never retried through `sudo`), not-found (unknown
adapter, device, or prompt id), invalid-argument (validation failures,
ambiguous adapter, wrong reply field for a prompt), in-progress (discovery
already running, including BlueZ `InProgress`), unsupported (the backend
lacks the operation), and canceled (user rejected, timed out, or canceled
the pairing). BlueZ error names are preserved in the message text.

Out of scope, reported honestly instead of faked: GATT client/server
read/write/notify and advertising (`GattManager1`/`RegisterApplication`),
custom RFCOMM/L2CAP profiles (`ProfileManager1`), PAN/DUN (`Network1`),
BlueZ audio endpoints (PipeWire/WirePlumber owns A2DP/HFP; audio device
control stays in the `audio` service), and experimental ConnectDevice
advertisement-based connection. Connecting a device or profile that BlueZ
knows is supported; creating new GATT services or advertisements is not.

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
