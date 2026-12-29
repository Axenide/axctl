# Events and state

## Subscription lifecycle

Open a Unix connection to the axctl socket and send:

```json
{"id":1,"method":"System.Subscribe","params":{}}
```

The server returns `result: "subscribed"` and switches that connection to
streaming mode. The first event message is a `State.Dump`:

```json
{
  "jsonrpc": "2.0",
  "method": "State.Dump",
  "state": {
    "windows": [],
    "workspaces": [],
    "monitors": []
  }
}
```

After that, newline-delimited JSON notifications arrive with `jsonrpc: "2.0"`,
`method`, optional `params`, and, when related to compositor state, `state`.
There is no event history: the snapshot received on connection is the starting
point. Keep the connection open; close it to cancel the subscription. The same
connection can no longer be used for regular RPC requests.

`state` contains the normalized window, workspace, and monitor lists. Events on
the regular state-bearing path may also include `overview_open`; it is optional
and is not included in the initial `State.Dump`. This path includes compositor
events and the current idle-monitor and brightness events. Standalone
application, notification, tray, and media events do not include `state`.

## Compositor events

The `Event.*` names are notification methods sent by the daemon. `params`
uses one canonical, backend-independent key set built from typed event
fields: `window_id`, `title`, `app_id`, `workspace_id`, `workspace_name`,
`monitor_id`, `floating`, `fullscreen`, `urgent`, `focused`, `failed`,
`action`, `active_window_id`, `is_open`, `monitors`, `active`,
`workspaces`. Only keys with values are present; events without any listed
field omit `params`. Do not rely on fields that are not listed in the table.

| Event method | Common parameters | When it is emitted |
|---|---|---|
| `Event.WindowCreated` | `Window` object | A new window appears. |
| `Event.WindowClosed` | `{ "window_id": string }` | A window closes. |
| `Event.WindowFocused` | Canonical keys (`window_id`, plus `title`/`app_id`/`workspace_id`/`monitor_id` when known) | Window focus changes. |
| `Event.WindowTitleChanged` | Canonical keys (`window_id`, `title`) | The title changes. The legacy Hyprland title event carries no new title string (only the window ID); the refreshed `state` has it. The v2 event includes `title` in `params`. |
| `Event.WindowMoved` | Canonical keys (`window_id`, `workspace_id`) | A window moves to another workspace. |
| `Event.FloatingChanged` | `{ "window_id": string, "floating": bool }` | Floating state changes in a backend event that reports floating state. |
| `Event.WorkspaceChanged` | Canonical keys (`workspace_name`, `workspace_id`, `active_window_id`, `urgent`, `focused`, and/or `workspaces` on Mango) | Workspace/tag changes. |
| `Event.MonitorChanged` | Canonical keys (`monitor_id`, `action` (`added`/`removed` on Hyprland), `monitors`, `active` on Mango) | A monitor is added, removed, or changed. |
| `Event.FocusedMonitorChanged` | Canonical keys (`monitor_id`, `workspace_name`) | The focused monitor changes. |
| `Event.FullscreenChanged` | Canonical keys (`window_id` when resolvable, `fullscreen`) | Fullscreen changes; the cache is queried again. |
| `Event.OverviewChanged` | `{ "is_open": bool }` when known | Overview state changes. |
| `Event.ConfigReloaded` | `{ "failed": bool }` on niri when reported; otherwise omitted | The compositor config is reloaded. |
| `Event.CacheRefreshed` | `params` may be omitted | Axctl refreshed the cache after an event without a dedicated translation (for example, Hyprland pin/group/layer/workspace-assignment events), after a niri layout change that is not a fullscreen transition, or after a Hyprland geometry-only change detected by the adapter's periodic window-list diff (see freshness below). |
| `Event.IdleMonitorChanged` | `{ "id": uint, "is_idle": bool }` | An RPC-created idle monitor changes state. |
| `Event.BrightnessChanged` | `{ "monitor": string, "value": number }` | Brightness is applied; `value` is the absolute normalized value from 0 to 1. |

For events that trigger a full cache refresh, the daemon re-queries the
backend before broadcasting, so the attached `state` is as fresh as that
query. Handlers for targeted changes patch only the named fields before
broadcasting; every other field in the attached `state` is the cached
snapshot at broadcast time, not an atomic compositor snapshot, and failed
backend queries can leave cached fields stale.

How fresh each field is depends on the event and backend:

- Targeted patches (focus, title when the event carries it, floating): the
  patched field and the attached `state` copy are current at broadcast time;
  other fields may lag until the next refresh.
- Full-refresh events (workspace, monitor, fullscreen, window created/moved
  on Hyprland, config reload, `Event.CacheRefreshed`): all `state` fields
  come from a backend re-query made for that broadcast.
- Window geometry (`x`, `y`, `width`, `height`) per backend:
  - Mango: live. Window geometry changes are detected by snapshot diffs and
    trigger a refresh.
  - Hyprland: socket2 emits no geometry events (not during a drag and not
    when it ends), so the adapter polls the window list every 500 ms, diffs
    it, and patches the cache when geometry or workspace assignment changed,
    broadcasting `Event.CacheRefreshed` with the fresh `state`. Geometry in
    `state` therefore lags real geometry by at most ~500 ms, including the
    settled position after a drag ends. Discrete Hyprland events that change
    geometry or assignment without coordinates (pin, minimized, group
    changes, layer mapping, workspace create/destroy/move/rename) trigger a
    full refresh instead of being dropped.
  - niri: the model has no absolute `x`/`y`, so those fields stay absent.
    Layout changes that are not fullscreen transitions trigger a full
    refresh (`Event.CacheRefreshed`), keeping enumeration order current.

`Window.List`, `Workspace.List`, `Monitor.List`, and `State.Dump` read the
same cache, so querying them does not by itself force a backend re-query;
their freshness is bounded by the rules above. Query a list API after an
event only to re-read the cache, not to bypass it.

## Independent service events

These methods are emitted without a `state` snapshot:

| Method | `params` |
|---|---|
| `Event.ApplicationsChanged` | `{ "revision": uint }`; query `Application.List` or `Application.Search` again. |
| `Event.NotificationReceived` | Event with `type: "received"` and a `notification` object. |
| `Event.NotificationActionInvoked` | Event with a notification and `actionId`. For a non-resident notification this is followed by `Event.NotificationClosed` with `reason: 2`. |
| `Event.NotificationClosed` | Event with a notification and `reason` (`1` expired, `2` dismissed by the user, `3` D-Bus `CloseNotification`). Deleting an active notification emits this (`reason: 2`) before `Event.NotificationDeleted`. |
| `Event.NotificationDeleted` | `deleted` event; its `notification` object carries the deleted `id` (other fields are default/empty). Only emitted when the ID actually existed. |
| `Event.NotificationHistoryCleared` | `history-cleared` event with a default (empty) `notification` object. |
| `Event.NotificationDNDChanged` | `dnd-changed` event with a default (empty) `notification` object; query `Notification.DND` for the value. |
| `Event.TrayChanged` | Event with `type: "changed"` and an `items` list. |
| `Event.TrayItemRemoved` | `removed` event with `id`. |
| `Event.MediaPlayerAdded` | `{ "player": string }` when a player name appears on session D-Bus. |
| `Event.MediaPlayerRemoved` | `{ "player": string }` when a player name disappears. If a name changes owner, axctl emits removed then added. |
| `Event.MediaPlayerChanged` | `{ "player": string, "changed"?: object, "invalidated"?: string[] }`, with MPRIS Player property names. |
| `Event.MediaSeeked` | `{ "player": string, "position": number }` when a player emits `Seeked`; `position` is in seconds. |
| `Event.NetworkDeviceChanged` | `{ "type": "device-changed", "device"?: string, "backend"?: string }`; query `Network.Devices` or `Network.Routes` again. Emitted on netlink link/address changes and manager device/property changes. |
| `Event.NetworkConnectionChanged` | `{ "type": "connection-changed", ... }`; query `Network.Devices` or `Network.Profiles` again. |
| `Event.NetworkWifiScanDone` | `{ "type": "wifi-scan-done", ... }`; query `Network.WifiNetworks` for the fresh list. |
| `Event.NetworkRadioChanged` | `{ "type": "radio-changed", ... }`; query `Network.Radios` again. |
| `Event.AudioDeviceChanged` | `{ "type": "new"\|"change"\|"remove", "facility": "sink"\|"source"\|"server", "index"?: uint, "backend"?: string }`; query `Audio.Devices` again. A `server` change may be a default sink/source change. |
| `Event.AudioStreamChanged` | `{ "type": ..., "facility": "sink-input"\|"source-output", "index"?: uint, ... }`; query `Audio.Streams` again. |
| `Event.AudioCardChanged` | `{ "type": ..., "facility": "card", "index"?: uint, ... }`; query `Audio.Cards` again. |
| `Event.AudioChanged` | `{ "type": ..., "facility"?: string (for example "client"), ... }`; query `Audio.Status`/`Audio.Devices` again. |
| `Event.BluetoothAdapterChanged` | `{ "type": ..., "action"?, "adapter"?: string, "backend"?: string }`; query `Bluetooth.Adapters` again. |
| `Event.BluetoothDeviceChanged` | `{ "type": ..., "action"?, "adapter"?: string, "device"?: string, "backend"?: string }`; query `Bluetooth.Devices` or `Bluetooth.DeviceGet` again. |
| `Event.BluetoothPairingPrompt` | `{ "type": ..., "adapter"?, "device"?, "pairing": { "id", "kind", ... } }`; answer with `Bluetooth.PairingReply` on a separate connection, or re-query `Bluetooth.PairingPending` if missed. Kinds: `pin-code-request`, `pin-code-display`, `passkey-request`, `passkey-display`, `confirm-passkey`, `authorize`, `authorize-service`. |
| `Event.BluetoothPairingCanceled` | `{ "type": ..., "adapter"?, "device"?, "reason"?, ... }`; the pairing attempt failed or was canceled; re-query `Bluetooth.PairingPending` and `Bluetooth.Devices`. |
| `Event.BluetoothAgentChanged` | `{ "type": ..., "action"?, "backend"?: string }`; query `Bluetooth.Status` or `Bluetooth.Capabilities` for the agent registration/capability. |
| `Event.BluetoothServiceChanged` | `{ "type": ..., "action"?, "device"?: string, "reason"?, ... }`; query `Bluetooth.Devices` or `Bluetooth.DeviceGet` again. |
| `Event.BluetoothChanged` | Fallback Bluetooth change event with `{ "type", "action"?, "adapter"?, "device"?, "pairing"?, "reason"?, "backend"? }`; re-query `Bluetooth.Adapters`, `Bluetooth.Devices`, and (during pairing) `Bluetooth.PairingPending`. |

The notification object includes fields such as `id`, `appName`, `summary`,
`body`, `actions`, `urgency`, `time`, `timeout`, `category`, `desktopEntry`,
`replaceKey`, `ownerToken`, `historyPriority`, `resident`, `transient`, `image`,
and `popup`; some fields are optional, and `actionId`/`reason` are omitted when
empty/zero. `popup` means the notification is currently eligible to be shown as
a popup by a client; it is not the daemon hiding anything, and paused
notifications keep `popup: true`. Events are emitted only after the change has
been persisted, so a failed operation (unknown ID, persistence error) produces
no event. See the [IPC API](ipc-api.md) for more details about the methods and
the notification JSON shape.

Media events identify the exact instance name returned by `Media.List`.
`changed` contains the new values the player sent, such as `Metadata`,
`PlaybackStatus`, `Volume`, `LoopStatus`, `Shuffle`, and capabilities such as
`CanSeek`. Event keys keep their D-Bus spelling (`CanSeek` corresponds to
`canSeek` in `Media.Info`). If a property appears in `invalidated`, query the
relevant `Media.*` method for its current value. Use `Media.Info` for
capabilities. There are no periodic playback-position updates.

Network events likewise carry no state snapshot and are not replayed.
Subscribe first, then query `Network.Devices` (and
`Network.WifiNetworks`/`Network.Profiles` as needed) for current state, and
re-query after each network event.

Audio events likewise carry no state snapshot and are not replayed.
Subscribe first, then query `Audio.Devices`, `Audio.Streams`, or
`Audio.Cards` for current state, and re-query after each audio event.

Bluetooth events likewise carry no state snapshot, are not part of
`State.Dump`, and are not replayed. Subscribe first, then query
`Bluetooth.Adapters` and `Bluetooth.Devices` for current state, and
re-query after each Bluetooth event. Pairing prompts are delivered only
as `Event.BluetoothPairingPrompt`; after a pairing or service event (and
whenever a prompt may have been missed), re-query
`Bluetooth.PairingPending` together with `Bluetooth.Adapters` and
`Bluetooth.Devices` to resync.

`State.Dump` does not contain players and the subscription does not replay
prior media events. To initialize or resync:

1. Open `System.Subscribe` and wait for `State.Dump`.
2. On a separate connection, query `Media.Info` with `{"all":true}` for the
   player list, identities, and capabilities. Query `Media.Metadata` and
   `Media.Status` separately if needed.
3. Track changes by exact `player` name. Read `Media.Info` for added players,
   remove entries on `Event.MediaPlayerRemoved`, and apply capability values
   in `changed` or re-read invalidated ones. If events arrive during the
   initial queries, re-read the affected players to reconcile the result.

## Ordering and slow consumers

Each subscriber has a serialized output queue to preserve message order. The
queue is finite (256 messages). If it fills because the consumer is not reading
quickly enough, axctl closes the connection instead of blocking the daemon or
silently dropping messages. The client must reconnect and receive a new
`State.Dump`.

Not all events have replay guarantees or a global ordering with independent
services. If a UI requires current state, query the state APIs after receiving
an event.
