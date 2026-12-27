# Data model

axctl's common types are defined in `crates/axctl-ipc/src/types.rs`. The `metadata` fields
preserve compositor-specific information without imposing false semantics on
all backends.

## Window

```json
{
  "id": "0xabc",
  "title": "Editor",
  "app_id": "org.example.Editor",
  "workspace_id": "2",
  "monitor_id": "DP-1",
  "pid": 1234,
  "is_urgent": false,
  "x": 0,
  "y": 0,
  "width": 1280,
  "height": 720,
  "is_focused": true,
  "is_floating": false,
  "is_fullscreen": false,
  "is_hidden": false,
  "metadata": {}
}
```

| Field | Meaning |
|---|---|
| `id` | Opaque window ID. Always a string; it may contain a hexadecimal or decimal value. |
| `title` | Current title, which may be empty. |
| `app_id` | Wayland app ID, X11 class, or another backend-specific identifier. |
| `workspace_id` | Workspace ID axctl treats as the window's primary workspace. |
| `monitor_id` | Monitor/output the window is on, when the backend can derive it. Omitempty: absent when unknown. |
| `pid` | Owning process ID when reported. Omitempty. |
| `is_urgent` | Urgency flag when reported. Omitempty. |
| `x`/`y`/`width`/`height` | Geometry when reported (niri has no absolute window position, so `x`/`y` stay absent there). Omitempty. |
| `is_focused` | Whether the window has keyboard focus. |
| `is_floating` | Whether the window is outside the tiling layout. |
| `is_fullscreen` | Real fullscreen state as interpreted by the backend; it is not necessarily the same as maximized or fake-fullscreen. |
| `is_hidden` | A hidden state the backend can identify, such as minimized/scratchpad in Mango. |
| `metadata` | Compositor-specific extensions with no universal typed field. Universal data (monitor, pid, urgency, geometry) lives in the typed fields above and is **not** duplicated here. May be omitted. |

Do not convert generic IDs to integers or assume `workspace_id` is globally
unique across all backends. Preserve the strings as received.

## Workspace

```json
{
  "id": "2",
  "name": "2",
  "monitor_id": "DP-1",
  "active_window_id": "42",
  "is_active": true,
  "is_empty": false,
  "metadata": {}
}
```

`is_active` identifies the selected or visible workspace/tag according to the
backend. `is_empty` may be approximate or unavailable; for example, Hyprland
and niri currently report `false` in their common records. Do not infer that an
empty workspace does not exist.

Mango has independent tags per monitor. Their IDs are
`<monitor-name>:<tag>`, for example `DP-1:3`; tag `0` represents the special
tag. In a Mango command, a numeric ID without a prefix targets the selected
monitor.

## Monitor

```json
{
  "id": "DP-1",
  "name": "DP-1",
  "description": "",
  "width": 2560,
  "height": 1440,
  "logical_width": 1707,
  "logical_height": 960,
  "refresh_rate": 144,
  "scale": 1.5,
  "x": 0,
  "y": 0,
  "active_workspace": "2",
  "is_focused": true,
  "metadata": {}
}
```

`width`/`height` describe the size reported by the backend; compositors do not
all use the same coordinate space. `logical_width` and `logical_height` are
included when available. Hyprland reports physical mode dimensions and axctl
derives the logical extent from the scale; niri reports the logical size when
it exposes it.

## Layouts and capabilities

`Layout` contains `name`, optional `current`, and optional `source` (`dynamic`
or `static`). A `Layout.List` response has this shape:

```json
{
  "items": [{"name":"scroller","current":true,"source":"dynamic"}],
  "active": "scroller",
  "compositor": "mango",
  "source": "dynamic"
}
```

`source=static` means the list comes from a fallback list rather than live
introspection. `Capabilities` reports general flags for blur, shadows,
animations, rounded corners, windows, and workspaces. It is not an exhaustive
matrix of methods; check the backend before assuming a specific action is
available.

## Per-compositor metadata

The set of keys may grow in future versions. These are extensions, not
requirements of the common model.

### Hyprland

- Window: `pinned`. (Monitor, geometry now typed fields.)
- Workspace: `focused`.
- Monitor: `visible_workspace`, `transform`.
- In Hyprland 0.57 or later, a workspace ID may be the string address exposed
  by the compositor; in earlier versions it is the numeric ID converted to a
  string.

### niri

- Window: no remaining metadata keys (monitor, urgency, pid and layout size
  are typed fields).
- Workspace: `focused`, `index`, `is_urgent`.
- Monitor: `make`, `model`, `serial`, `is_custom_mode`,
  `vrr_supported`, `vrr_enabled`, `max_bpc`, `physical_size`,
  `transform`.
- niri does not provide absolute window coordinates through this interface, so
  axctl does not synthesize window `x` and `y` values.

### Mango

- Window: `is_visible`, `foreign_toplevel_id`, `tags`, `maximized`, `global`,
  `overlay`, `fake_fullscreen`, `is_group`, `is_group_focus`, `scratchpad`,
  `named_scratchpad`, `xwayland`, and `scroller_proportion`. (Monitor, pid,
  urgency and geometry are typed fields now.)
- Workspace: `index`, `urgent`, `focused`, `layout`, `layout_symbol`; tag 0
  has `special: true`.
- Monitor: `index`, `active`, `layout_index`, `layout_symbol`,
  `overview_open`, `active_tags`, `is_hdr`, `is_vrr`.
- A window may belong to multiple tags. The common `workspace_id` corresponds
  to the primary tag selected by axctl; `metadata.tags` preserves the complete
  assignment.

## Schema

`wayland_schema.json` validates the `StateDump` payload at its root and defines
shared types (including layouts and capabilities) for reuse from `definitions`.
The `metadata` fields are open-ended. This is not an OpenAPI document and does
not contain the contract for each method, argument, error, or event. See the
[IPC API](ipc-api.md) for those contracts.
